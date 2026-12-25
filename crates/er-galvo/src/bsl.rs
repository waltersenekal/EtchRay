//! BSL/SeaCAD DBK2JP backend, built on the vendored CtrlBSL driver (`er-bsl`).

use crate::controller::{GalvoStatus, Result};
use crate::job::{GalvoLayer, GalvoSettings, MarkSettings, Source};
use crate::usb::UsbError;
use er_bsl::job::Job;
use er_bsl::protocol::{cmd, CMD_JUMP, CMD_MARK};
use er_bsl::{Board, BoardError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Commands per EP 0x02 write. Smaller than CtrlBSL's streaming maximum so
/// progress updates and Stop checks stay responsive.
const CHUNK: usize = 256;
/// Keep the board's queue about this far ahead of the host's pacing.
const LEAD_US: f64 = 150_000.0;

pub struct BslController {
    job: Job,
    settings: GalvoSettings,
    /// Last galvo position in board counts, when known.
    at: Option<(u16, u16)>,
    /// The pilot pointer is on.
    pointer: bool,
}

impl BslController {
    pub fn connect(settings: GalvoSettings) -> Result<Self> {
        let board = Board::open(0).map_err(|e| match e {
            BoardError::NotFound(_) => UsbError::NotFound,
            other => UsbError::Usb(format!("BSL: {other}")),
        })?;
        let field = settings.field();
        let mut job = Job::new(board, kind(&settings), Some(field)).map_err(bsl_err)?;
        // Start from a quiet board, then make sure the unlock LED is green.
        job.laser_off();
        if !job.ensure_unlocked(2) {
            return Err(UsbError::Usb("BSL: the board did not unlock; reconnect it and try again".into()));
        }
        // The reset/unlock exchange can leave an output latched; silence it again before use.
        job.laser_off();
        Ok(Self { job, settings, at: None, pointer: false })
    }

    pub fn status(&mut self) -> Result<GalvoStatus> {
        let st = self.job.status().ok_or_else(|| UsbError::Usb("BSL: the board did not reply".into()))?;
        let armed = st.len() > 2 && st[2] & 0x20 != 0;
        Ok(GalvoStatus { busy: !armed, ready: armed, paused: false })
    }

    /// Applies changed settings (calibration, timings, red pointer) to the running connection.
    pub fn update_settings(&mut self, settings: GalvoSettings) {
        self.job.field = settings.field();
        self.settings = settings;
    }

    /// Input bits from the board: bit 0..2 = IN0..IN2, bit 3 = REMARK trigger.
    pub fn input_bits(&mut self) -> Result<u16> {
        self.job
            .inputs()
            .map(u16::from)
            .ok_or_else(|| UsbError::Usb("BSL: the board did not reply".into()))
    }

    fn distance_mm(&self, a: (u16, u16), b: (u16, u16)) -> f64 {
        let (ax, ay) = self.settings.to_mm(a.0 as f64, a.1 as f64);
        let (bx, by) = self.settings.to_mm(b.0 as f64, b.1 as f64);
        (bx - ax).hypot(by - ay)
    }

    fn duration_us(&self, a: (u16, u16), b: (u16, u16), speed_mm_s: f64) -> u16 {
        let us = self.distance_mm(a, b) / speed_mm_s.max(1.0) * 1e6;
        us.round().clamp(1.0, 65535.0) as u16
    }

    fn full_field_us(&self) -> u16 {
        let sx = self.settings.scale.0.max(1.0) / 100.0;
        let sy = self.settings.scale.1.max(1.0) / 100.0;
        let span = self.settings.lens_size.max(1.0) / (sx * sy).sqrt();
        let us = span / self.settings.jump_speed.max(1.0) * 1e6;
        us.round().clamp(1.0, 65535.0) as u16
    }

    fn jump_delay(&self, a: (u16, u16), b: (u16, u16)) -> u16 {
        let mm = self.distance_mm(a, b);
        let us = if mm > self.settings.jump_distance_long { self.settings.jump_delay_long } else { self.settings.jump_delay_short };
        us.round().clamp(0.0, 65535.0) as u16
    }

    /// Resets the job's laser parameters to a quiet, zero-power state for moves.
    fn quiet(&mut self) -> Result<()> {
        self.job.select(kind(&self.settings)).map_err(bsl_err)?;
        let power_byte = (self.settings.source == Source::Fiber).then_some(0);
        self.job.configure(None, Some(0.0), power_byte, None, Some(false), Some(false)).map_err(bsl_err)
    }

    fn configure_layer(&mut self, m: &MarkSettings) -> Result<()> {
        self.job.select(kind(&self.settings)).map_err(bsl_err)?;
        let power = m.power.clamp(0.0, 100.0);
        let fiber = self.settings.source == Source::Fiber;
        let pulse = if fiber && self.settings.pulse_width > 0 { Some(u32::from(self.settings.pulse_width)) } else { None };
        let mut power_byte = fiber.then(|| ((power * 255.0) / 100.0) as u8);
        if pulse.is_some() {
            // P1 and P2 carry the MOPA pulse-width SPI clock/data too; keeping those
            // two power bits clear avoids corrupting every frame after the first.
            power_byte = power_byte.map(|b| b & !0x06);
        }
        let tickle = self.settings.source == Source::Co2;
        self.job
            .configure(Some(m.frequency.max(1.0)), Some(power), power_byte, pulse, Some(fiber), Some(tickle))
            .map_err(bsl_err)
    }

    fn map_layers(&self, layers: &[GalvoLayer]) -> (Vec<MappedLayer>, usize) {
        let mut skipped = 0;
        let mapped = layers
            .iter()
            .map(|layer| {
                let paths = layer
                    .paths
                    .iter()
                    .filter(|(p, _)| p.len() >= 2)
                    .filter_map(|(points, laser)| {
                        let mut out = Vec::with_capacity(points.len());
                        for &p in points {
                            if let Some(g) = self.settings.to_galvo(p) {
                                out.push(g);
                            } else {
                                skipped += 1;
                            }
                        }
                        (out.len() >= 2).then_some((out, *laser))
                    })
                    .collect();
                MappedLayer { settings: layer.settings, paths }
            })
            .collect();
        (mapped, skipped)
    }

    pub fn run_job(
        &mut self,
        layers: &[GalvoLayer],
        mut progress: impl FnMut(usize, usize),
        cancel: &AtomicBool,
    ) -> Result<usize> {
        let (layers, skipped) = self.map_layers(layers);
        let total: usize = layers.iter().flat_map(|l| l.paths.iter().map(|(p, _)| p.len())).sum();
        if total == 0 {
            return Err(UsbError::Usb("the job is empty".into()));
        }
        let mut sent = 0usize;
        let result = self.stream_layers(&layers, total, &mut sent, &mut progress, cancel);
        match result {
            Ok(()) => {
                self.job.laser_off();
                self.pointer = false;
                Ok(skipped)
            }
            Err(e) => {
                self.job.abort();
                self.job.laser_off();
                self.at = None;
                self.pointer = false;
                Err(e)
            }
        }
    }

    fn stream_layers(
        &mut self,
        layers: &[MappedLayer],
        total: usize,
        sent: &mut usize,
        progress: &mut dyn FnMut(usize, usize),
        cancel: &AtomicBool,
    ) -> Result<()> {
        for layer in layers.iter().filter(|l| !l.paths.is_empty()) {
            if cancel.load(Ordering::SeqCst) {
                return Err(UsbError::Usb("stopped".into()));
            }
            self.configure_layer(&layer.settings)?;
            let first = layer.paths[0].0[0];
            let start_us = match self.at {
                Some(a) => self.duration_us(a, first, self.settings.jump_speed),
                None => self.full_field_us(),
            };
            self.job.begin(first, start_us).map_err(bsl_err)?;
            self.at = Some(first);

            let mut cmds: Vec<([u8; 12], u32)> = Vec::new();
            for (points, laser) in &layer.paths {
                let p0 = points[0];
                if self.at != Some(p0) {
                    let from = self.at.unwrap_or(p0);
                    let us = self.duration_us(from, p0, self.settings.jump_speed);
                    let delay = self.jump_delay(from, p0);
                    cmds.push((cmd(CMD_JUMP, us, p0.0, p0.1, 0, delay), u32::from(us) + u32::from(delay)));
                    self.at = Some(p0);
                }
                for (i, w) in points.windows(2).enumerate() {
                    let (a, b) = (w[0], w[1]);
                    let end = i + 2 == points.len();
                    let (c, total_us) = if *laser {
                        let us = self.duration_us(a, b, layer.settings.speed);
                        let delay = if end { self.settings.laser_off_delay.round().clamp(0.0, 65535.0) as u16 } else { 0 };
                        let c = cmd(CMD_MARK, us, b.0, b.1, 0, delay);
                        (c, u32::from(us) + u32::from(delay))
                    } else {
                        let us = self.duration_us(a, b, self.settings.jump_speed);
                        let delay = self.jump_delay(a, b);
                        let c = cmd(CMD_JUMP, us, b.0, b.1, 0, delay);
                        (c, u32::from(us) + u32::from(delay))
                    };
                    cmds.push((c, total_us));
                    self.at = Some(b);
                }
            }
            self.stream_commands(&cmds, sent, total, progress, cancel, u32::from(start_us))?;
        }
        Ok(())
    }

    fn stream_commands(
        &mut self,
        cmds: &[([u8; 12], u32)],
        sent: &mut usize,
        total: usize,
        progress: &mut dyn FnMut(usize, usize),
        cancel: &AtomicBool,
        extra_us: u32,
    ) -> Result<()> {
        if cmds.is_empty() && extra_us == 0 {
            return Ok(());
        }
        let start = Instant::now();
        let mut queued_us = f64::from(extra_us);
        let mut extra = extra_us;
        for chunk in cmds.chunks(CHUNK) {
            if cancel.load(Ordering::SeqCst) {
                return Err(UsbError::Usb("stopped".into()));
            }
            let mut blob = Vec::with_capacity(chunk.len() * 12);
            let mut us = 0u32;
            for (c, d) in chunk {
                blob.extend_from_slice(c);
                us = us.saturating_add(*d);
            }
            self.job.board.write_data(&blob).map_err(bsl_err)?;
            *sent += chunk.len();
            progress((*sent).min(total), total);
            queued_us += f64::from(us);
            extra = 0;
            let target = Duration::from_micros((queued_us - LEAD_US.min(queued_us * 0.25)).max(0.0) as u64);
            sleep_until(start + target, cancel)?;
        }
        if extra > 0 {
            queued_us += f64::from(extra);
        }
        let finish = Duration::from_micros(queued_us as u64) + Duration::from_millis(20);
        sleep_until(start + finish, cancel)
    }

    pub fn goto(&mut self, p: (f64, f64)) -> Result<()> {
        let g = self.settings.to_galvo(p).ok_or_else(|| UsbError::Usb("point outside the field".into()))?;
        let us = match self.at {
            Some(a) => self.duration_us(a, g, self.settings.jump_speed),
            None => self.full_field_us(),
        };
        self.quiet()?;
        self.job.begin(g, us).map_err(bsl_err)?;
        // Let the opening jump finish before resetting the board and silencing it.
        sleep(Duration::from_micros(u64::from(us)) + Duration::from_millis(5));
        self.job.laser_off();
        self.pointer = false;
        self.at = Some(g);
        Ok(())
    }

    pub fn red_pointer(&mut self, on: bool) -> Result<()> {
        if on {
            self.quiet()?;
            self.job.red_light(true).map_err(bsl_err)?;
            self.pointer = true;
        } else {
            self.job.red_light(false).map_err(bsl_err)?;
            self.job.laser_off();
            self.pointer = false;
        }
        Ok(())
    }

    pub fn light(&mut self, outline: &[(f64, f64)], loops: usize, cancel: &AtomicBool) -> Result<()> {
        let pts: Vec<(u16, u16)> = outline.iter().filter_map(|&p| self.settings.to_galvo(p)).collect();
        if pts.len() < 2 {
            return Err(UsbError::Usb("outline is outside the lens field".into()));
        }
        self.quiet()?;
        self.job.red_light(true).map_err(bsl_err)?;
        self.pointer = true;
        let mut cmds: Vec<([u8; 12], u32)> = Vec::new();
        for _ in 0..loops.max(1) {
            for &p in &pts {
                if self.at == Some(p) {
                    continue;
                }
                let from = self.at.unwrap_or(p);
                let us = if self.at.is_some() { self.duration_us(from, p, self.settings.light_speed) } else { self.full_field_us() };
                let delay = self.jump_delay(from, p);
                cmds.push((cmd(CMD_JUMP, us, p.0, p.1, 0, delay), u32::from(us) + u32::from(delay)));
                self.at = Some(p);
            }
        }
        let mut sent = 0;
        let mut no_progress = |_: usize, _: usize| {};
        let r = self.stream_commands(&cmds, &mut sent, cmds.len(), &mut no_progress, cancel, 0);
        match r {
            Ok(()) => {
                self.job.laser_off();
                self.pointer = false;
                Ok(())
            }
            Err(e) => {
                self.job.abort();
                self.job.laser_off();
                self.pointer = false;
                self.at = None;
                Err(e)
            }
        }
    }

    /// BSL jobs stream in real time and silence the laser before returning, so there is no
    /// background job left to poll. Kept for the shared controller interface.
    pub fn poll(&mut self) -> Result<bool> {
        Ok(false)
    }

    pub fn abort(&mut self) -> Result<()> {
        self.job.abort();
        self.job.laser_off();
        self.pointer = false;
        self.at = None;
        Ok(())
    }
}

impl Drop for BslController {
    fn drop(&mut self) {
        if self.pointer || self.job.is_live() {
            self.job.abort();
            self.job.laser_off();
        }
    }
}

struct MappedLayer {
    settings: MarkSettings,
    paths: Vec<(Vec<(u16, u16)>, bool)>,
}

fn kind(s: &GalvoSettings) -> &'static str {
    match s.source {
        Source::Fiber => "fiber",
        Source::Co2 => "co2",
        Source::Uv => "uv",
    }
}

fn bsl_err(e: impl std::fmt::Display) -> UsbError {
    UsbError::Usb(format!("BSL: {e}"))
}

/// Sleeps until `deadline`, checking `cancel` often so Stop takes effect promptly.
fn sleep_until(deadline: Instant, cancel: &AtomicBool) -> Result<()> {
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(UsbError::Usb("stopped".into()));
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(());
        }
        sleep((deadline - now).min(Duration::from_millis(5)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::GalvoLayer;
    use er_bsl::usb::{Result as BslResult, Transport, Xfer};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct FakeState {
        writes: Vec<(u8, Vec<u8>)>,
        /// Last control command written on EP 0x06, echoed by the fake reply.
        last_cmd: Vec<u8>,
    }

    struct FakeTransport {
        state: Arc<Mutex<FakeState>>,
    }

    impl Transport for FakeTransport {
        fn path(&self) -> String {
            "fake".into()
        }

        fn xfer(&mut self, ep: u8, payload: &[u8], read_len: usize, _t: u32) -> BslResult<Xfer> {
            let mut st = self.state.lock().unwrap();
            if read_len > 0 {
                let mut r = vec![0u8; 12];
                if st.last_cmd.len() >= 2 {
                    r[0] = st.last_cmd[0];
                    r[1] = st.last_cmd[1];
                }
                // Status byte: armed/idle; encryption state: authenticated.
                r[2] = 0x2E;
                r[7] = 2;
                Ok(Xfer { nt: 0, usbd: 0, data: r, moved: read_len })
            } else {
                if ep == 0x06 && payload.len() >= 2 {
                    st.last_cmd = payload[..2].to_vec();
                }
                st.writes.push((ep, payload.to_vec()));
                Ok(Xfer { nt: 0, usbd: 0, data: Vec::new(), moved: payload.len() })
            }
        }
        fn abort_pipe(&mut self, _ep: u8) -> bool {
            false
        }
        fn reset_pipe(&mut self, _ep: u8) -> bool {
            false
        }
        fn close(&mut self) {}
    }

    fn bsl_with_fake(settings: GalvoSettings) -> (BslController, Arc<Mutex<FakeState>>) {
        let state = Arc::new(Mutex::new(FakeState::default()));
        let board = Board::with_transport(Box::new(FakeTransport { state: Arc::clone(&state) }));
        let job = Job::new(board, kind(&settings), Some(settings.field())).unwrap();
        (BslController { job, settings, at: None, pointer: false }, state)
    }

    #[test]
    fn job_streams_jumps_and_marks_to_the_data_endpoint() {
        let settings = GalvoSettings { source: Source::Co2, ..GalvoSettings::default() };
        let (mut c, state) = bsl_with_fake(settings);
        let layers = vec![GalvoLayer {
            settings: MarkSettings { speed: 10_000.0, power: 50.0, frequency: 20.0 },
            paths: vec![(vec![(10.0, 10.0), (20.0, 10.0)], true)],
        }];
        let cancel = AtomicBool::new(false);
        let skipped = c.run_job(&layers, |_, _| {}, &cancel).unwrap();
        assert_eq!(skipped, 0);
        let st = state.lock().unwrap();
        let data: Vec<[u16; 6]> = st
            .writes
            .iter()
            .filter(|(ep, _)| *ep == 0x02)
            .flat_map(|(_, blob)| blob.chunks(12).map(|chunk| er_bsl::parse(chunk).unwrap()))
            .collect();
        assert!(data.iter().any(|c| c[0] == CMD_MARK), "should send a mark command");
        assert!(data.iter().any(|c| c[0] == CMD_JUMP), "should send the opening jump");
        // Last data write is the laser-off sequence (power/type/tickle/gate zeroed).
        assert!(data.iter().any(|c| c[0] == 0x0208));
    }

    #[test]
    fn points_outside_the_field_are_skipped() {
        let settings = GalvoSettings::default();
        let (mut c, _) = bsl_with_fake(settings);
        let layers = vec![GalvoLayer {
            settings: MarkSettings { speed: 10_000.0, power: 50.0, frequency: 20.0 },
            paths: vec![(vec![(-100.0, 10.0), (20.0, 10.0), (30.0, 10.0)], true)],
        }];
        let skipped = c.run_job(&layers, |_, _| {}, &AtomicBool::new(false)).unwrap();
        assert_eq!(skipped, 1);
    }

    #[test]
    fn cancellation_stops_and_silences_the_laser() {
        let settings = GalvoSettings { source: Source::Co2, ..GalvoSettings::default() };
        let (mut c, state) = bsl_with_fake(settings);
        let layers = vec![GalvoLayer {
            settings: MarkSettings { speed: 1.0, power: 50.0, frequency: 20.0 },
            paths: vec![(vec![(10.0, 10.0), (100.0, 10.0)], true)],
        }];
        let cancel = AtomicBool::new(true);
        let err = c.run_job(&layers, |_, _| {}, &cancel).unwrap_err();
        assert!(err.to_string().contains("stopped"));
        let st = state.lock().unwrap();
        let data: Vec<[u16; 6]> = st
            .writes
            .iter()
            .filter(|(ep, _)| *ep == 0x02)
            .flat_map(|(_, blob)| blob.chunks(12).map(|chunk| er_bsl::parse(chunk).unwrap()))
            .collect();
        // Abort + laser_off must have written a zeroed laser gate.
        assert!(data.iter().any(|c| c[0] == 0x0208 && c[1] == 0));
    }

    #[test]
    fn field_mapping_matches_the_shared_galvo_settings() {
        let settings = GalvoSettings { lens_size: 110.0, flip_x: true, swap_xy: false, ..GalvoSettings::default() };
        let (c, _) = bsl_with_fake(settings.clone());
        let (mapped, skipped) = c.map_layers(&[GalvoLayer {
            settings: MarkSettings { speed: 1000.0, power: 50.0, frequency: 30.0 },
            paths: vec![(vec![(10.0, 20.0), (50.0, 20.0)], true)],
        }]);
        assert_eq!(skipped, 0);
        assert_eq!(mapped[0].paths[0].0[0], settings.to_galvo((10.0, 20.0)).unwrap());
        assert_eq!(mapped[0].paths[0].0[1], settings.to_galvo((50.0, 20.0)).unwrap());
    }
}
