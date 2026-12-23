//! Finding G-code laser controllers on serial ports ("Find My Laser"): open a port, wake the board,
//! and recognise its firmware from what it says.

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
    for line in text.lines().map(str::trim) {
        let lower = line.to_ascii_lowercase();
        // GRBL greets with "Grbl 1.1h ['$' for help]"; grblHAL and FluidNC also speak GRBL.
        if lower.starts_with("grbl") || lower.contains("grblhal") || lower.contains("fluidnc") {
            let info = line.split(" [").next().unwrap_or(line).trim().to_string();
            return Some((Dialect::Grbl, info));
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
        let mut asked = false;
        while start.elapsed() < LISTEN {
            if !asked && start.elapsed() > Duration::from_millis(400) {
                // Soft-reset (GRBL), then ask Marlin and Smoothieware for their names. Each
                // firmware ignores or rejects the others' requests harmlessly.
                let _ = serial.write_all(b"\r\n\x18");
                let _ = serial.write_all(b"M115\nversion\n");
                let _ = serial.flush();
                asked = true;
            }
            let mut buf = [0u8; 256];
            match serial.read(&mut buf) {
                Ok(n) if n > 0 => {
                    heard.extend_from_slice(&buf[..n]);
                    if let Some((dialect, info)) = identify(&String::from_utf8_lossy(&heard)) {
                        // GRBL can also say how big its work area is; other firmware uses
                        // different settings commands, so they keep the guessed size.
                        let bed = if dialect.is_grbl() { read_work_area(serial, dialect) } else { None };
                        return Ok(Some(Found { port: port.to_string(), baud, dialect, info, bed }));
                    }
                }
                _ => crate::stream::nothing_read(),
            }
        }
    }
    Ok(None)
}

/// Probes a TCP endpoint for a G-code controller. Connects, asks who it is, and only returns a
/// result when the answer identifies real firmware (so an open port alone is not reported as a
/// laser). The GRBL work area is read when the board reports it.
pub fn probe_tcp(host: &str, port: u16, connect_timeout: Duration, listen: Duration) -> Option<Found> {
    let addr = (host, port).to_socket_addrs().ok()?.next()?;
    let mut stream = TcpStream::connect_timeout(&addr, connect_timeout).ok()?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(60)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let start = Instant::now();
    let mut heard = Vec::new();
    let mut asked = false;
    let mut found = None;
    'listen: while start.elapsed() < listen {
        if !asked && start.elapsed() > Duration::from_millis(120) {
            // Wake GRBL and ask Marlin / Smoothieware who they are, as on a serial port.
            let _ = stream.write_all(b"\r\n\x18");
            let _ = stream.write_all(b"M115\n?\n");
            let _ = stream.flush();
            asked = true;
        }
        let mut buf = [0u8; 256];
        match stream.read(&mut buf) {
            Ok(n) if n > 0 => {
                heard.extend_from_slice(&buf[..n]);
                if let Some((dialect, info)) = identify(&String::from_utf8_lossy(&heard)) {
                    found = Some((dialect, info));
                    break 'listen;
                }
            }
            Ok(_) => crate::stream::nothing_read(),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => crate::stream::nothing_read(),
            Err(_) => break,
        }
    }
    let (dialect, info) = found?;
    let bed = if dialect.is_grbl() {
        let mut grbl = crate::stream::Grbl::with_link(Box::new(stream)).with_dialect(dialect, CustomGcode::default());
        let (settings, _) = grbl.read_settings();
        crate::settings::work_area(&settings.ok()?)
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

    #[test]
    fn tcp_probe_requires_a_real_grbl_reply_and_reads_its_work_area() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
            let until = Instant::now() + Duration::from_secs(4);
            let mut buf = [0u8; 256];
            let mut greeted = false;
            while Instant::now() < until {
                if let Ok(n) = stream.read(&mut buf)
                    && n > 0
                {
                    let text = String::from_utf8_lossy(&buf[..n]);
                    if !greeted && (text.contains('?') || text.contains("M115")) {
                        let _ = stream.write_all(b"Grbl 1.1h ['$' for help]\r\n");
                        let _ = stream.flush();
                        greeted = true;
                    }
                    if text.contains("$$") {
                        let _ = stream.write_all(b"$130=300.000\r\n$131=200.000\r\nok\r\n");
                        let _ = stream.flush();
                        break;
                    }
                }
            }
        });
        let found = probe_tcp("127.0.0.1", port, Duration::from_millis(500), Duration::from_millis(1500)).expect("GRBL");
        assert_eq!(found.info, "Grbl 1.1h");
        assert_eq!(found.dialect, Dialect::Grbl);
        assert_eq!(found.bed, Some((300.0, 200.0)));
        server.join().unwrap();
    }
}
