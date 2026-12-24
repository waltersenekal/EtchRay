//! Galvo machine control: initialisation, jobs, red-light framing, pause/resume/stop.

use crate::bsl::BslController;
use crate::job::{encode_job, encode_light, GalvoBoard, GalvoLayer, GalvoSettings, Source};
use crate::protocol::*;
use crate::usb::{RusbIo, UsbError, UsbIo};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Port bit that enables the laser output, and the one that turns on the red pointer.
const PORT_LASER: u16 = 0x0001;
const PORT_LIGHT: u16 = 0x0100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GalvoStatus {
    pub busy: bool,
    pub ready: bool,
    pub paused: bool,
}

enum Backend {
    EzCad2 { io: Box<dyn UsbIo>, port: u16, running: bool },
    Bsl(Box<BslController>),
}

pub struct Controller {
    backend: Backend,
    pub settings: GalvoSettings,
    pub serial: Option<[u16; 4]>,
}

pub type Result<T> = std::result::Result<T, UsbError>;

impl Controller {
    /// Opens the first galvo board (BJJCZ/EZCad2 or BSL/DBK2JP, depending on the settings) and
    /// initialises it.
    pub fn connect(settings: GalvoSettings) -> Result<Self> {
        match settings.board {
            GalvoBoard::EzCad2 => Self::with_io(Box::new(RusbIo::open(0)?), settings),
            GalvoBoard::Bsl => Self::connect_bsl(settings),
            GalvoBoard::Auto => match RusbIo::open(0) {
                Ok(io) => Self::with_io(Box::new(io), settings),
                Err(ez) => match Self::connect_bsl(settings.clone()) {
                    Ok(c) => Ok(c),
                    // No BSL board either: report the usual "no controller" message.
                    Err(UsbError::NotFound) => Err(ez),
                    Err(e) => Err(e),
                },
            },
        }
    }

    fn connect_bsl(settings: GalvoSettings) -> Result<Self> {
        let bsl = BslController::connect(settings.clone())?;
        Ok(Self { backend: Backend::Bsl(Box::new(bsl)), settings, serial: None })
    }

    /// Builds a controller on an already-open BJJCZ transport (used by tests).
    pub fn with_io(io: Box<dyn UsbIo>, settings: GalvoSettings) -> Result<Self> {
        let mut c = Self { backend: Backend::EzCad2 { io, port: 0, running: false }, settings, serial: None };
        c.init()?;
        Ok(c)
    }

    fn init(&mut self) -> Result<()> {
        let serial = {
            let Backend::EzCad2 { io, port, .. } = &mut self.backend else { return Ok(()) };
            let serial = single(&mut **io, GET_SERIAL_NO, &[])?;
            single(&mut **io, GET_VERSION, &[])?;
            single(&mut **io, RESET, &[1])?;
            // Identity correction table (65 × 65 zero offsets). WRITE_COR_LINE has no reply.
            single(&mut **io, WRITE_COR_TABLE, &[1])?;
            for i in 0..65 * 65 {
                send(&mut **io, WRITE_COR_LINE, &[0, 0, if i == 0 { 0 } else { 1 }])?;
            }
            let s = self.settings.clone();
            single(&mut **io, ENABLE_LASER, &[])?;
            single(&mut **io, SET_CONTROL_MODE, &[s.control_mode])?;
            single(&mut **io, SET_LASER_MODE, &[s.laser_mode])?;
            single(&mut **io, SET_DELAY_MODE, &[s.delay_mode])?;
            single(&mut **io, SET_TIMING, &[s.timing_mode])?;
            single(&mut **io, SET_STANDBY, &[s.standby_1, s.standby_2])?;
            single(&mut **io, SET_FIRST_PULSE_KILLER, &[s.first_pulse_killer])?;
            single(&mut **io, SET_PWM_HALF_PERIOD, &[s.pwm_half_period])?;
            single(&mut **io, SET_PWM_PULSE_WIDTH, &[s.pwm_pulse_width])?;
            single(&mut **io, FIBER_SET_MO, &[0])?;
            single(&mut **io, SET_FPK_PARAM_2, &s.fpk2)?;
            single(&mut **io, SET_FLY_RES, &s.fly_res)?;
            single(&mut **io, ENABLE_Z, &[])?;
            single(&mut **io, WRITE_ANALOG_PORT_1, &[0x07FF])?;
            single(&mut **io, ENABLE_Z, &[])?;
            *port = 0;
            single(&mut **io, WRITE_PORT, &[*port])?;
            Some(serial)
        };
        self.serial = serial;
        Ok(())
    }

    pub fn status(&mut self) -> Result<GalvoStatus> {
        match &mut self.backend {
            Backend::EzCad2 { io, .. } => {
                let v = single(&mut **io, GET_VERSION, &[])?;
                let l = single(&mut **io, GET_LIST_STATUS, &[])?;
                Ok(GalvoStatus { busy: v[3] & STATUS_BUSY != 0, ready: v[3] & STATUS_READY != 0, paused: l[3] & 0x08 != 0 })
            }
            Backend::Bsl(b) => b.status(),
        }
    }

    /// Sends a job and starts it. Returns how many points were outside the field and skipped.
    /// Call [`Controller::poll`] afterwards to detect the end of the job.
    pub fn run_job(&mut self, layers: &[GalvoLayer], progress: impl FnMut(usize, usize)) -> Result<usize> {
        self.run_job_cancellable(layers, progress, &AtomicBool::new(false))
    }

    /// Like [`Controller::run_job`], stopping promptly when `cancel` is set (used by BSL boards,
    /// which stream in real time; BJJCZ boards run the list from their own memory).
    pub fn run_job_cancellable(&mut self, layers: &[GalvoLayer], mut progress: impl FnMut(usize, usize), cancel: &AtomicBool) -> Result<usize> {
        let settings = self.settings.clone();
        match &mut self.backend {
            Backend::Bsl(b) => b.run_job(layers, progress, cancel),
            Backend::EzCad2 { io, port, running } => {
                let port_bits = (*port | PORT_LASER) & !PORT_LIGHT;
                let (commands, skipped) = encode_job(&settings, port_bits, layers);
                if !commands.iter().any(|c| c[0] == LIST_MARK_TO) {
                    return Err(UsbError::Usb("the job is empty".into()));
                }
                if *running {
                    abort_ezcad(&mut **io, port, running)?;
                    *running = false;
                }
                if settings.source == Source::Fiber {
                    // Master oscillator on; `poll` turns it off when the job ends.
                    single(&mut **io, FIBER_SET_MO, &[1])?;
                }
                *port = port_bits;
                run_list(&mut **io, port, running, &commands, &mut progress, cancel)?;
                Ok(skipped)
            }
        }
    }

    /// Traces `outline` (field mm) with the red pointer `loops` times.
    pub fn light(&mut self, outline: &[(f64, f64)], loops: usize) -> Result<()> {
        self.light_cancellable(outline, loops, &AtomicBool::new(false))
    }

    /// Like [`Controller::light`], with a prompt Stop for boards that stream in real time.
    pub fn light_cancellable(&mut self, outline: &[(f64, f64)], loops: usize, cancel: &AtomicBool) -> Result<()> {
        let settings = self.settings.clone();
        match &mut self.backend {
            Backend::Bsl(b) => b.light(outline, loops, cancel),
            Backend::EzCad2 { io, port, running } => {
                let port_bits = (*port & !PORT_LASER) | PORT_LIGHT;
                let commands = encode_light(&settings, port_bits, outline, loops.max(1));
                if *running {
                    abort_ezcad(&mut **io, port, running)?;
                    *running = false;
                }
                *port = port_bits;
                run_list(&mut **io, port, running, &commands, &mut |_, _| {}, cancel)
            }
        }
    }

    /// Checks on a running job; when it has finished, turns the source off. Returns `true` while running.
    pub fn poll(&mut self) -> Result<bool> {
        match &mut self.backend {
            Backend::Bsl(b) => b.poll(),
            Backend::EzCad2 { io, port, running } => {
                if !*running {
                    return Ok(false);
                }
                let v = single(&mut **io, GET_VERSION, &[])?;
                let l = single(&mut **io, GET_LIST_STATUS, &[])?;
                let busy = v[3] & STATUS_BUSY != 0;
                let paused = l[3] & 0x08 != 0;
                if busy || paused {
                    return Ok(true);
                }
                finish_ezcad(&mut **io, port, running)?;
                Ok(false)
            }
        }
    }

    pub fn pause(&mut self) -> Result<()> {
        match &mut self.backend {
            Backend::Bsl(_) => Err(UsbError::Usb("pause is not supported on BSL / DBK2JP boards yet".into())),
            Backend::EzCad2 { io, .. } => single(&mut **io, STOP_LIST, &[]).map(|_| ()),
        }
    }

    pub fn resume(&mut self) -> Result<()> {
        match &mut self.backend {
            Backend::Bsl(_) => Err(UsbError::Usb("resume is not supported on BSL / DBK2JP boards yet".into())),
            Backend::EzCad2 { io, .. } => single(&mut **io, RESTART_LIST, &[]).map(|_| ()),
        }
    }

    /// Stops immediately and turns the source and pointer off.
    pub fn abort(&mut self) -> Result<()> {
        match &mut self.backend {
            Backend::Bsl(b) => b.abort(),
            Backend::EzCad2 { io, port, running } => {
                abort_ezcad(&mut **io, port, running)?;
                *running = false;
                Ok(())
            }
        }
    }

    /// Points the galvo at (x, y) field mm with the laser off.
    pub fn goto(&mut self, p: (f64, f64)) -> Result<()> {
        match &mut self.backend {
            Backend::Bsl(b) => b.goto(p),
            Backend::EzCad2 { io, .. } => {
                let (x, y) = self.settings.to_galvo(p).ok_or_else(|| UsbError::Usb("point outside the field".into()))?;
                single(&mut **io, GOTO_XY, &[x, y]).map(|_| ())
            }
        }
    }

    pub fn red_pointer(&mut self, on: bool) -> Result<()> {
        match &mut self.backend {
            Backend::Bsl(b) => b.red_pointer(on),
            Backend::EzCad2 { io, port, .. } => {
                if on {
                    *port |= PORT_LIGHT;
                } else {
                    *port &= !PORT_LIGHT;
                }
                single(&mut **io, WRITE_PORT, &[*port]).map(|_| ())
            }
        }
    }
}

fn send(io: &mut dyn UsbIo, op: u16, params: &[u16]) -> Result<()> {
    io.write(&encode(&command(op, params)))
}

fn single(io: &mut dyn UsbIo, op: u16, params: &[u16]) -> Result<[u16; 4]> {
    send(io, op, params)?;
    let r = io.read()?;
    Ok([0, 1, 2, 3].map(|i| u16::from_le_bytes([r[i * 2], r[i * 2 + 1]])))
}

/// Waits (up to a minute) until the board can take another list packet.
fn wait_ready(io: &mut dyn UsbIo) -> Result<()> {
    let start = Instant::now();
    loop {
        let v = single(io, GET_VERSION, &[])?;
        if v[3] & STATUS_READY != 0 {
            return Ok(());
        }
        if start.elapsed() > Duration::from_secs(60) {
            return Err(UsbError::Usb("controller not ready".into()));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Uploads a list and starts it. Execution begins once more than two packets are queued,
/// or after the last one, so the board never runs dry while we're still sending.
fn run_list(
    io: &mut dyn UsbIo,
    port: &mut u16,
    running: &mut bool,
    commands: &[Command],
    progress: &mut dyn FnMut(usize, usize),
    cancel: &AtomicBool,
) -> Result<()> {
    single(io, RESET_LIST, &[])?;
    single(io, WRITE_PORT, &[*port])?;
    let packets = list_packets(commands);
    let mut executing = false;
    for (i, p) in packets.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            return Err(UsbError::Usb("stopped".into()));
        }
        wait_ready(io)?;
        io.write(p)?;
        progress(i + 1, packets.len());
        if i + 1 > 2 && !executing {
            single(io, EXECUTE_LIST, &[])?;
            executing = true;
        }
    }
    single(io, SET_END_OF_LIST, &[0])?;
    if !executing {
        single(io, EXECUTE_LIST, &[])?;
    }
    *running = true;
    Ok(())
}

fn finish_ezcad(io: &mut dyn UsbIo, port: &mut u16, running: &mut bool) -> Result<()> {
    *running = false;
    single(io, FIBER_SET_MO, &[0])?;
    *port &= !(PORT_LASER | PORT_LIGHT);
    single(io, WRITE_PORT, &[*port])?;
    Ok(())
}

fn abort_ezcad(io: &mut dyn UsbIo, port: &mut u16, running: &mut bool) -> Result<()> {
    single(io, STOP_EXECUTE, &[])?;
    single(io, RESET_LIST, &[])?;
    finish_ezcad(io, port, running)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct FakeState {
        writes: Vec<Command>,
        /// Whether the board answered the last command with a reply.
        awaiting_reply: bool,
    }

    /// A board that only replies to commands that have a reply; reading after a
    /// write-only command times out, as it does on real hardware.
    struct FakeBoard {
        state: Arc<Mutex<FakeState>>,
    }

    impl UsbIo for FakeBoard {
        fn write(&mut self, data: &[u8]) -> std::result::Result<(), UsbError> {
            assert_eq!(data.len(), 12);
            let mut c = [0u16; 6];
            for (i, slot) in c.iter_mut().enumerate() {
                *slot = u16::from_le_bytes([data[i * 2], data[i * 2 + 1]]);
            }
            let mut st = self.state.lock().unwrap();
            st.awaiting_reply = c[0] != WRITE_COR_LINE;
            st.writes.push(c);
            Ok(())
        }

        fn read(&mut self) -> std::result::Result<[u8; 8], UsbError> {
            let st = self.state.lock().unwrap();
            if !st.awaiting_reply {
                return Err(UsbError::Usb("Operation timed out".into()));
            }
            let mut r = [0u8; 8];
            r[6..8].copy_from_slice(&STATUS_READY.to_le_bytes());
            Ok(r)
        }
    }

    #[test]
    fn init_sends_correction_lines_without_reading_replies() {
        let state = Arc::new(Mutex::new(FakeState::default()));
        let c = Controller::with_io(Box::new(FakeBoard { state: Arc::clone(&state) }), GalvoSettings::default())
            .expect("init must not wait for replies to write-only correction lines");
        assert!(c.serial.is_some());

        let st = state.lock().unwrap();
        let table = st.writes.iter().position(|c| c[0] == WRITE_COR_TABLE).expect("WRITE_COR_TABLE sent");
        assert_eq!(st.writes[table][1], 1);
        let lines: Vec<_> = st.writes.iter().filter(|c| c[0] == WRITE_COR_LINE).collect();
        assert_eq!(lines.len(), 65 * 65);
        assert_eq!(lines[0][3], 0);
        assert!(lines[1..].iter().all(|c| c[3] == 1));
        // Commands after the correction table still use the command/reply exchange.
        let last = st.writes.last().expect("initialisation writes commands");
        assert_eq!(last[0], WRITE_PORT);
        assert_eq!(last[1], 0);
    }
}
