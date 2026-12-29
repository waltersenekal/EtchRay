//! Finding G-code laser controllers on serial ports ("Find My Laser"): open a port, wake the board,
//! and recognise its firmware from what it says.
//!
//! The TCP probe safety rules (status-only while running, never a soft reset, `$I`/`$$` only when
//! idle or alarmed) and xTool recognition follow KizamuBeam's discovery probe (GPL-3.0-or-later,
//! https://github.com/KizamuBeam/kizamubeam); see NOTICE. The xTool wire behaviour comes from
//! OpenBurn (MIT, https://github.com/SJLS27/openburn) as credited by KizamuBeam.

use crate::gcode::{CustomGcode, Dialect};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// A controller found on a port.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub port: String,
    pub baud: u32,
    pub dialect: Dialect,
    /// What the board called itself, e.g. "Grbl 1.1h".
    pub info: String,
    /// The work area in mm from the board's own settings (`$130` × `$131`), when it reports them.
    pub bed: Option<(f64, f64)>,
}

/// Speeds tried, most common first (460800 for LaserPecker and some ESP32 boards).
pub const PROBE_BAUDS: [u32; 5] = [115_200, 460_800, 250_000, 921_600, 57_600];

/// How long to listen at each speed.
const LISTEN: Duration = Duration::from_millis(1600);

/// The firmware a board's replies show, with the line that showed it.
pub fn identify(text: &str) -> Option<(Dialect, String)> {
    // xTool identifies itself in its `$I` reply as `[XTool …]`; check all lines first, since
    // it may also send a GRBL greeting before that reply.
    for line in text.lines().map(str::trim) {
        if line.to_ascii_lowercase().starts_with("[xtool") {
            return Some((Dialect::XTool, line.to_string()));
        }
    }
    for line in text.lines().map(str::trim) {
        let lower = line.to_ascii_lowercase();
        // GRBL greets with "Grbl 1.1h ['$' for help]"; grblHAL and FluidNC also speak GRBL.
        if lower.starts_with("grbl") || lower.contains("grblhal") || lower.contains("fluidnc") {
            let info = line.split(" [").next().unwrap_or(line).trim().to_string();
            return Some((Dialect::Grbl, info));
        }
        if let Some(ver) = line.strip_prefix("[VER:") {
            let ver = ver.split(']').next().unwrap_or(ver).trim();
            return Some((Dialect::Grbl, format!("GRBL {ver}").trim().to_string()));
        }
        if let Some(rest) = line.find("FIRMWARE_NAME:").map(|i| &line[i + "FIRMWARE_NAME:".len()..]) {
            if rest.to_ascii_lowercase().starts_with("marlin") {
                let info = rest.split(" SOURCE_CODE_URL").next().unwrap_or(rest).trim().to_string();
                return Some((Dialect::Marlin, info));
            }
            if rest.to_ascii_lowercase().contains("smoothie") {
                return Some((Dialect::Smoothieware, "Smoothieware".into()));
            }
        }
        if lower.contains("smoothie") {
            return Some((Dialect::Smoothieware, line.to_string()));
        }
    }
    None
}

fn grbl_state(line: &str) -> Option<&str> {
    let body = line.trim().strip_prefix('<')?.strip_suffix('>')?;
    let (state, rest) = body.split_once('|')?;
    rest.contains("Pos:").then(|| state.split(':').next().unwrap_or(state))
}

fn looks_like_controller(text: &str) -> bool {
    text.lines().map(str::trim).any(|l| {
        let low = l.to_ascii_lowercase();
        grbl_state(l).is_some()
            || low.starts_with("grbl")
            || low.contains("grblhal")
            || low.contains("fluidnc")
            || l.starts_with("[VER:")
            || l.starts_with("[XTool")
            || l.contains("FIRMWARE_NAME:")
            || low.contains("smoothie")
    })
}

fn listen_tcp(stream: &mut TcpStream, heard: &mut Vec<u8>, wait: Duration, done: impl Fn(&str) -> bool) {
    let until = Instant::now() + wait;
    let mut buf = [0u8; 512];
    while Instant::now() < until && heard.len() < 8192 {
        match stream.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => {
                heard.extend_from_slice(&buf[..n]);
                if done(&String::from_utf8_lossy(heard)) {
                    return;
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => {}
            Err(_) => return,
        }
    }
}

fn ok_lines(text: &str) -> usize {
    text.lines().filter(|l| l.trim() == "ok").count()
}

/// Tries each speed on `port` and returns the controller found, if any. Opening a port resets
/// most Arduino-style boards, which then greet; others are asked who they are. A GRBL board is
/// also asked for its settings, so its work area (`$130` × `$131`) comes back with it. An error
/// means the port couldn't be opened at all (busy, gone, or no permission).
pub fn probe(port: &str) -> Result<Option<Found>, String> {
    for baud in PROBE_BAUDS {
        let mut serial = match serialport::new(port, baud).timeout(Duration::from_millis(50)).open() {
            Ok(s) => s,
            // Busy, gone or not allowed: no point trying other speeds.
            Err(e) => return Err(open_error(&e)),
        };
        let _ = serial.write_data_terminal_ready(true);
        let start = Instant::now();
        let mut heard = Vec::new();
        let mut asked_at: Option<Instant> = None;
        let mut early: Option<(Dialect, String)> = None;
        while start.elapsed() < LISTEN {
            if asked_at.is_none() && start.elapsed() > Duration::from_millis(400) {
                // Soft-reset (GRBL), then ask for firmware names. Each firmware ignores or
                // rejects the others' requests harmlessly over an already reset serial port.
                let _ = serial.write_all(b"\r\n\x18");
                let _ = serial.write_all(b"$I\nM115\nversion\n");
                let _ = serial.flush();
                asked_at = Some(Instant::now());
            }
            let mut buf = [0u8; 256];
            match serial.read(&mut buf) {
                Ok(n) if n > 0 => {
                    heard.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&heard);
                    if let Some(found) = identify(&text) {
                        let waited_after_ask = asked_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(180));
                        if found.0 != Dialect::Grbl || asked_at.is_none() {
                            // Non-GRBL replies only arrive after our prompt; an unsolicited
                            // GRBL greeting may still be followed by xTool's `[XTool …]` reply
                            // to `$I`, so wait for the prompt cycle before settling on GRBL.
                            early = Some(found);
                            if early.as_ref().is_some_and(|(d, _)| *d != Dialect::Grbl) {
                                let (dialect, info) = early.take().unwrap();
                                let bed = if dialect.is_grbl() { read_work_area(serial, dialect) } else { None };
                                return Ok(Some(Found { port: port.to_string(), baud, dialect, info, bed }));
                            }
                        } else if waited_after_ask {
                            let (dialect, info) = found;
                            let bed = if dialect.is_grbl() { read_work_area(serial, dialect) } else { None };
                            return Ok(Some(Found { port: port.to_string(), baud, dialect, info, bed }));
                        }
                    }
                }
                _ => crate::stream::nothing_read(),
            }
        }
        if let Some((dialect, info)) = early {
            let bed = if dialect.is_grbl() { read_work_area(serial, dialect) } else { None };
            return Ok(Some(Found { port: port.to_string(), baud, dialect, info, bed }));
        }
    }
    Ok(None)
}

/// Probes a TCP endpoint for a G-code controller. Only real replies identify firmware, so an open
/// port alone is not reported. It never sends a soft reset: first only the `?` status query; a
/// controller that reports it is running/holding/jogging/homing is asked nothing more, while an
/// idle or alarmed one is asked for `$I`/`$$` (version and work area). Other services are only
/// asked `M115` when nothing controller-like answered.
pub fn probe_tcp(host: &str, port: u16, connect_timeout: Duration, listen: Duration) -> Option<Found> {
    let addr = (host, port).to_socket_addrs().ok()?.next()?;
    let mut stream = TcpStream::connect_timeout(&addr, connect_timeout).ok()?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(60)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let mut heard = Vec::new();
    // Greetings (FluidNC, grblHAL and some serial bridges send one).
    listen_tcp(&mut stream, &mut heard, Duration::from_millis(150), |_| false);
    let _ = stream.write_all(b"?");
    listen_tcp(&mut stream, &mut heard, listen.min(Duration::from_millis(700)), |t| t.lines().any(|l| grbl_state(l).is_some()));
    let text = String::from_utf8_lossy(&heard).into_owned();
    let state = text.lines().find_map(grbl_state).map(str::to_owned);
    let identified = identify(&text);
    match state.as_deref() {
        Some("Idle") | Some("Alarm") => {
            let oks = ok_lines(&String::from_utf8_lossy(&heard));
            let _ = stream.write_all(b"$I\n");
            listen_tcp(&mut stream, &mut heard, listen.min(Duration::from_millis(700)), |t| {
                (t.contains("[VER:") || t.contains("[XTool")) && t.trim_end().ends_with("ok")
            });
            // Ask for settings (work area) only from a GRBL-family controller that is not xTool.
            let current = String::from_utf8_lossy(&heard).into_owned();
            if identify(&current).map(|(d, _)| d.is_grbl()).unwrap_or(false) {
                let _ = stream.write_all(b"$$\n");
                listen_tcp(&mut stream, &mut heard, listen.min(Duration::from_millis(900)), |t| ok_lines(t) > oks);
            }
        }
        Some(_) => {}
        None if identified.is_none() && !looks_like_controller(&text) => {
            let _ = stream.write_all(b"\nM115\n");
            listen_tcp(&mut stream, &mut heard, listen.min(Duration::from_millis(700)), |t| {
                t.contains("FIRMWARE_NAME:")
            });
        }
        None => {}
    }
    let text = String::from_utf8_lossy(&heard).into_owned();
    if !looks_like_controller(&text) {
        return None;
    }
    // A status report with a position is already a GRBL-family answer even if the controller
    // sent no greeting or `$I` reply.
    let (dialect, info) = identify(&text).unwrap_or_else(|| (Dialect::Grbl, "GRBL".into()));
    let bed = if dialect.is_grbl() {
        let settings = crate::settings::parse(&text);
        crate::settings::work_area(&settings)
    } else {
        None
    };
    Some(Found { port: format!("{host}:{port}"), baud: 0, dialect, info, bed })
}

/// Reads the board's settings over the port already open in `serial` and returns its work area.
fn read_work_area(serial: Box<dyn serialport::SerialPort>, dialect: Dialect) -> Option<(f64, f64)> {
    let mut grbl = crate::stream::Grbl::with_link(Box::new(serial)).with_dialect(dialect, CustomGcode::default());
    let (settings, _) = grbl.read_settings();
    crate::settings::work_area(&settings.ok()?)
}

/// Why a port couldn't be opened, in plain words.
pub fn open_error(e: &serialport::Error) -> String {
    let text = e.to_string();
    let lower = text.to_ascii_lowercase();
    if lower.contains("permission denied") || lower.contains("eacces") {
        "no permission to open it (on Linux, add yourself to the dialout group: sudo usermod -aG dialout $USER, then log out and in)".into()
    } else if lower.contains("busy") || lower.contains("access is denied") {
        "in use by another program".into()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// Runs a tiny TCP peer; `reply` receives each chunk and returns what to send back.
    fn fake_tcp(reply: impl Fn(&str) -> Vec<u8> + Send + 'static) -> (u16, Arc<Mutex<Vec<u8>>>, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
        let port = listener.local_addr().unwrap().port();
        let received = Arc::new(Mutex::new(Vec::new()));
        let log = received.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let _ = stream.set_read_timeout(Some(Duration::from_millis(150)));
            let until = Instant::now() + Duration::from_secs(4);
            let mut buf = [0u8; 512];
            while Instant::now() < until {
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                        log.lock().unwrap().extend_from_slice(&buf[..n]);
                        let out = reply(&text);
                        if !out.is_empty() {
                            let _ = stream.write_all(&out);
                            let _ = stream.flush();
                        }
                    }
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => {}
                    Err(_) => break,
                }
            }
        });
        (port, received, server)
    }

    #[test]
    fn tcp_probe_reads_version_and_work_area_only_when_idle() {
        let (port, received, server) = fake_tcp(|text| {
            if text.contains("$$") {
                b"$130=300.000\r\n$131=200.000\r\nok\r\n".to_vec()
            } else if text.contains("$I") {
                b"[VER:1.1h.20190825:]\r\nok\r\n".to_vec()
            } else if text.contains('?') {
                b"<Idle|MPos:0.000,0.000,0.000>\r\n".to_vec()
            } else {
                Vec::new()
            }
        });
        let found = probe_tcp("127.0.0.1", port, Duration::from_millis(500), Duration::from_millis(1500)).expect("GRBL");
        assert_eq!(found.dialect, Dialect::Grbl);
        assert!(found.info.contains("1.1h"), "{}", found.info);
        assert_eq!(found.bed, Some((300.0, 200.0)));
        server.join().unwrap();
        let got = String::from_utf8_lossy(&received.lock().unwrap()).into_owned();
        assert!(got.contains("$I"), "{got:?}");
        assert!(!got.contains('\u{18}'), "never send a soft reset");
        assert!(!got.contains("M115"), "{got:?}");
    }

    #[test]
    fn tcp_probe_only_asks_status_while_running() {
        let (port, received, server) = fake_tcp(|text| {
            if text.contains('?') {
                b"Grbl 1.1h ['$' for help]\r\n<Run|MPos:1.000,2.000,0.000>\r\n".to_vec()
            } else {
                Vec::new()
            }
        });
        let found = probe_tcp("127.0.0.1", port, Duration::from_millis(500), Duration::from_millis(1200)).expect("controller");
        assert_eq!(found.dialect, Dialect::Grbl);
        assert_eq!(found.bed, None);
        server.join().unwrap();
        let got = String::from_utf8_lossy(&received.lock().unwrap()).into_owned();
        assert_eq!(got, "?");
        assert!(!got.contains("$I") && !got.contains("$$") && !got.contains("M115"));
    }

    #[test]
    fn tcp_probe_recognises_xtool_without_asking_for_settings() {
        let (port, received, server) = fake_tcp(|text| {
            if text.contains("$I") {
                b"[XTool D1 Pro]\r\nok\r\n".to_vec()
            } else if text.contains('?') {
                b"<Idle|MPos:0.000,0.000,0.000>\r\n".to_vec()
            } else {
                Vec::new()
            }
        });
        let found = probe_tcp("127.0.0.1", port, Duration::from_millis(500), Duration::from_millis(1200)).expect("xTool");
        assert_eq!(found.dialect, Dialect::XTool);
        assert!(found.info.contains("XTool"), "{}", found.info);
        assert_eq!(found.bed, None);
        server.join().unwrap();
        let got = String::from_utf8_lossy(&received.lock().unwrap()).into_owned();
        assert!(got.contains("$I"), "{got:?}");
        assert!(!got.contains("$$"), "{got:?}");
        assert!(!got.contains('\u{18}'), "never send a soft reset");
    }

    #[test]
    fn tcp_probe_ignores_other_services_without_a_reset() {
        let (port, received, server) = fake_tcp(|text| {
            if text.contains("M115") {
                b"SSH-2.0-OpenSSH_9.6\r\n".to_vec()
            } else {
                Vec::new()
            }
        });
        assert_eq!(probe_tcp("127.0.0.1", port, Duration::from_millis(400), Duration::from_millis(500)), None);
        server.join().unwrap();
        let got = String::from_utf8_lossy(&received.lock().unwrap()).into_owned();
        assert!(!got.contains('\u{18}'));
    }

    #[test]
    fn identify_prefers_xtool_even_with_a_grbl_greeting() {
        let (d, info) = identify("Grbl 1.1h ['$' for help]\r\n[XTool D1 Pro]\r\nok\r\n").unwrap();
        assert_eq!(d, Dialect::XTool);
        assert!(info.contains("XTool"));
    }
}
