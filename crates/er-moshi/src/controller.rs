//! Moshiboard controller wrapper for EtchRay.

use crate::protocol::{self, Builder, Status};
use er_k40::transport::{Transport, TransportError};
use er_k40::usb::{UsbTimeouts, UsbTransport};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MIL_PER_MM: f64 = 1000.0 / 25.4;
const MAX_SPEED_MM_S: f64 = 256.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub flip_x: bool,
    pub flip_y: bool,
    pub swap_xy: bool,
    pub travel_speed: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { flip_x: false, flip_y: false, swap_xy: false, travel_speed: 40.0 }
    }
}

#[derive(Debug, Clone)]
pub struct Program {
    pub bytes: Vec<u8>,
    pub speed_mm_s: f64,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MoshiStatus {
    pub x: f64,
    pub y: f64,
    pub state: String,
    pub board: Option<Status>,
}

pub struct Controller {
    transport: Box<dyn Transport>,
    bed: (f64, f64),
    settings: Settings,
    at: Option<(f64, f64)>,
    program_count: usize,
}

impl Controller {
    pub fn connect(bed: (f64, f64), settings: Settings) -> Result<Self, String> {
        if !(bed.0.is_finite() && bed.1.is_finite()) || bed.0 <= 0.0 || bed.1 <= 0.0 {
            return Err(format!("invalid Moshiboard bed size {} x {} mm", bed.0, bed.1));
        }
        let transport = UsbTransport::open(0, UsbTimeouts::default()).map_err(|e| e.to_string())?;
        Ok(Self { transport: Box::new(transport), bed, settings, at: None, program_count: 0 })
    }

    pub fn with_transport(transport: Box<dyn Transport>, bed: (f64, f64), settings: Settings) -> Self {
        Self { transport, bed, settings, at: None, program_count: 0 }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn bed(&self) -> (f64, f64) {
        self.bed
    }

    /// Map machine mm (top-left, Y down) to board mils, applying orientation.
    fn to_mils(&self, (x, y): (f64, f64)) -> (i32, i32) {
        let (mut x, mut y) = (x, y);
        if self.settings.flip_x {
            x = self.bed.0 - x;
        }
        if self.settings.flip_y {
            y = self.bed.1 - y;
        }
        if self.settings.swap_xy {
            std::mem::swap(&mut x, &mut y);
        }
        ((x * MIL_PER_MM).round() as i32, (y * MIL_PER_MM).round() as i32)
    }

    fn query_status(&mut self) -> Result<Status, String> {
        self.transport.write(&[0xA0]).map_err(|e| format!("Moshi: {e}"))?;
        let buf = match self.transport.read(6) {
            Ok(r) => r,
            Err(TransportError::Timeout) => self.transport.read(6).map_err(|e| format!("Moshi: {e}"))?,
            Err(e) => return Err(format!("Moshi: {e}")),
        };
        if buf.len() < 2 {
            return Ok(Status::NoReply);
        }
        Ok(Status::from_code(buf[1]))
    }

    fn epp_write(&mut self, data: &[u8], address: bool) -> Result<(), String> {
        let prefix = if address { 0xA7 } else { 0xA6 };
        for chunk in data.chunks(31) {
            let mut out = Vec::with_capacity(chunk.len() + 1);
            out.push(prefix);
            out.extend_from_slice(chunk);
            self.transport.write(&out).map_err(|e| format!("Moshi: {e}"))?;
        }
        Ok(())
    }

    fn write_addr(&mut self, byte: u8) -> Result<(), String> {
        self.epp_write(&[byte], true)
    }

    fn wait_ok(&mut self, timeout: Duration, cancel: &AtomicBool, what: &str) -> Result<(), String> {
        let start = Instant::now();
        loop {
            if cancel.load(Ordering::SeqCst) {
                let _ = self.stop();
                return Err("stopped".into());
            }
            match self.query_status()? {
                Status::Ok => return Ok(()),
                Status::Processing => {}
                Status::Error | Status::Reset => return Err(format!("Moshi: board reported {what}: {}", self.status_text())),
                Status::NoReply | Status::Unknown(_) => {}
            }
            if start.elapsed() > timeout {
                return Err(format!("Moshi: timed out waiting for {what}"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn status_text(&mut self) -> String {
        match self.query_status() {
            Ok(Status::Ok) => "OK (205)".into(),
            Ok(Status::Processing) => "processing (207)".into(),
            Ok(Status::Error) => "error (237)".into(),
            Ok(Status::Reset) => "resetting (239)".into(),
            Ok(Status::NoReply) => "no reply".into(),
            Ok(Status::Unknown(c)) => format!("unknown ({c})"),
            Err(e) => e,
        }
    }

    fn send_program(&mut self, program: &Program, progress: &mut dyn FnMut(usize, usize), bytes_done: &mut usize, bytes_total: usize, cancel: &AtomicBool) -> Result<(), String> {
        if cancel.load(Ordering::SeqCst) {
            return Err("stopped".into());
        }
        self.wait_ok(Duration::from_secs(10), cancel, "board ready")?;
        self.write_addr(protocol::prologue_byte())?;
        for chunk in program.bytes.chunks(32) {
            if cancel.load(Ordering::SeqCst) {
                let _ = self.stop();
                return Err("stopped".into());
            }
            self.epp_write(chunk, false)?;
            *bytes_done += chunk.len();
            progress((*bytes_done).min(bytes_total), bytes_total);
        }
        // Update status before the epilogue, as MeerK40t does.
        let _ = self.query_status();
        self.write_addr(protocol::epilogue_byte())?;
        self.wait_ok(Duration::from_secs(600), cancel, "job to finish")?;
        self.program_count += 1;
        Ok(())
    }

    /// Build and send Moshiboard programs for the layers (machine mm, top-left origin).
    pub fn run_job(&mut self, layers: &[Layer], progress: impl FnMut(usize, usize), cancel: &AtomicBool, _pause: &AtomicBool) -> Result<(), String> {
        let programs = self.build_programs(layers)?;
        if programs.is_empty() {
            return Err("the job is empty".into());
        }
        let total_bytes: usize = programs.iter().map(|p| p.bytes.len()).sum();
        let mut done = 0usize;
        let mut progress = progress;
        for p in &programs {
            if cancel.load(Ordering::SeqCst) {
                let _ = self.stop();
                return Err("stopped".into());
            }
            self.send_program(p, &mut progress, &mut done, total_bytes, cancel)?;
        }
        if let Some(last) = layers.iter().rev().flat_map(|l| l.paths.iter()).find_map(|(points, _)| points.last().copied()) {
            self.at = Some(last);
        }
        Ok(())
    }

    pub fn build_programs(&self, layers: &[Layer]) -> Result<Vec<Program>, String> {
        let mut programs = Vec::new();
        for layer in layers {
            let mut mapped: Vec<(Vec<(i32, i32)>, bool)> = Vec::new();
            for (points, laser) in &layer.paths {
                if points.len() < 2 {
                    continue;
                }
                let pts: Vec<(i32, i32)> = points
                    .iter()
                    .map(|&p| {
                        if !(p.0.is_finite() && p.1.is_finite()) || p.0 < -0.001 || p.1 < -0.001 || p.0 > self.bed.0 + 0.001 || p.1 > self.bed.1 + 0.001 {
                            return Err(format!("point ({:.3}, {:.3}) mm is outside the {:.1} x {:.1} mm bed", p.0, p.1, self.bed.0, self.bed.1));
                        }
                        Ok(self.to_mils(p))
                    })
                    .collect::<Result<_, _>>()?;
                mapped.push((pts, *laser));
            }
            if mapped.is_empty() {
                continue;
            }
            let (min_x, min_y) = mapped
                .iter()
                .flat_map(|(pts, _)| pts.iter())
                .fold((i32::MAX, i32::MAX), |(mx, my), &(x, y)| (mx.min(x), my.min(y)));
            let (offset_x, offset_y) = (min_x.max(0), min_y.max(0));
            let speed = layer.speed_mm_s.clamp(1.0, MAX_SPEED_MM_S);
            let mut b = Builder::new();
            b.vector_speed(speed, self.settings.travel_speed.clamp(1.0, MAX_SPEED_MM_S));
            b.set_offset(0, offset_x, offset_y);
            let mut at: Option<(i32, i32)> = None;
            for (pts, laser) in &mapped {
                let first = pts[0];
                if at != Some(first) {
                    b.move_abs(first.0, first.1);
                    at = Some(first);
                }
                for &p in &pts[1..] {
                    if at == Some(p) {
                        continue;
                    }
                    if *laser {
                        b.cut_abs(p.0, p.1);
                    } else {
                        b.move_abs(p.0, p.1);
                    }
                    at = Some(p);
                }
            }
            b.termination();
            programs.push(Program { bytes: b.into_bytes(), speed_mm_s: speed, label: format!("layer {:.0} mm/s", speed) });
        }
        Ok(programs)
    }

    fn build_move(&self, target: (i32, i32), travel_speed: f64) -> Program {
        let mut b = Builder::new();
        let speed = travel_speed.clamp(1.0, MAX_SPEED_MM_S);
        b.vector_speed(speed, speed);
        let (ox, oy) = (target.0.min(0).abs(), target.1.min(0).abs());
        b.set_offset(0, ox, oy);
        b.move_abs(target.0.max(0), target.1.max(0));
        b.termination();
        Program { bytes: b.into_bytes(), speed_mm_s: speed, label: "move".into() }
    }

    pub fn home(&mut self) -> Result<(), String> {
        self.goto(0.0, 0.0)
    }

    pub fn goto(&mut self, x: f64, y: f64) -> Result<(), String> {
        if !(x.is_finite() && y.is_finite()) || x < -0.001 || y < -0.001 || x > self.bed.0 + 0.001 || y > self.bed.1 + 0.001 {
            return Err(format!("point ({x:.3}, {y:.3}) mm is outside the {:.1} x {:.1} mm bed", self.bed.0, self.bed.1));
        }
        let target = self.to_mils((x, y));
        let p = self.build_move(target, self.settings.travel_speed);
        let cancel = AtomicBool::new(false);
        let mut done = 0;
        let mut noop = |_: usize, _: usize| {};
        self.send_program(&p, &mut noop, &mut done, p.bytes.len(), &cancel)?;
        self.at = Some((x, y));
        Ok(())
    }

    pub fn jog_by(&mut self, dx: f64, dy: f64) -> Result<(), String> {
        let (x, y) = self.at.unwrap_or((0.0, 0.0));
        self.goto((x + dx).clamp(0.0, self.bed.0), (y + dy).clamp(0.0, self.bed.1))
    }

    pub fn frame(&mut self, min: (f64, f64), max: (f64, f64)) -> Result<(), String> {
        let corners = [(min.0, min.1), (max.0, min.1), (max.0, max.1), (min.0, max.1), (min.0, min.1)];
        let origin = self.at;
        let mut b = Builder::new();
        b.vector_speed(self.settings.travel_speed.clamp(1.0, MAX_SPEED_MM_S), self.settings.travel_speed.clamp(1.0, MAX_SPEED_MM_S));
        let mut mapped: Vec<(i32, i32)> = corners.iter().map(|&p| self.to_mils(p)).collect();
        if let Some(origin) = origin {
            mapped.push(self.to_mils(origin));
        }
        let (ox, oy) = mapped.iter().fold((i32::MAX, i32::MAX), |(mx, my), &(x, y)| (mx.min(x), my.min(y)));
        b.set_offset(0, ox.max(0), oy.max(0));
        for &(x, y) in &mapped {
            b.move_abs(x, y);
        }
        b.termination();
        let p = Program { bytes: b.into_bytes(), speed_mm_s: self.settings.travel_speed, label: "frame".into() };
        let cancel = AtomicBool::new(false);
        let mut done = 0;
        let mut noop = |_: usize, _: usize| {};
        self.send_program(&p, &mut noop, &mut done, p.bytes.len(), &cancel)?;
        self.at = Some(origin.unwrap_or(min));
        Ok(())
    }

    pub fn stop(&mut self) -> Result<(), String> {
        self.write_addr(protocol::stop_byte())
    }

    pub fn pause(&mut self) -> Result<(), String> {
        Err("pause is not supported on Moshiboard yet".into())
    }

    pub fn resume(&mut self) -> Result<(), String> {
        Err("resume is not supported on Moshiboard yet".into())
    }

    pub fn status(&mut self) -> Result<MoshiStatus, String> {
        let board = self.query_status().ok();
        let (x, y) = self.at.unwrap_or((0.0, 0.0));
        Ok(MoshiStatus { x, y, state: "Idle".into(), board })
    }

    pub fn poll(&mut self) -> Result<bool, String> {
        Ok(false)
    }

    pub fn red_pointer(&mut self, _on: bool) -> Result<(), String> {
        Err("Moshi boards have no red pointer controlled by EtchRay".into())
    }
}

/// A Moshiboard marking layer in machine mm (top-left, Y down).
#[derive(Debug, Clone)]
pub struct Layer {
    pub speed_mm_s: f64,
    pub paths: Vec<(Vec<(f64, f64)>, bool)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct FakeState {
        writes: Vec<Vec<u8>>,
        status: u8,
    }

    struct FakeTransport {
        state: Arc<Mutex<FakeState>>,
    }

    impl Transport for FakeTransport {
        fn write(&mut self, data: &[u8]) -> Result<(), TransportError> {
            let mut st = self.state.lock().unwrap();
            st.writes.push(data.to_vec());
            if data == [0xA0] {
                st.status = 205;
            }
            Ok(())
        }
        fn read(&mut self, _len: usize) -> Result<Vec<u8>, TransportError> {
            let st = self.state.lock().unwrap();
            Ok(vec![0xFF, st.status, 0, 0, 0, 1])
        }
        fn info(&self) -> er_k40::transport::TransportInfo {
            Default::default()
        }
    }

    #[test]
    fn epp_packets_are_prefixed_and_written_in_order() {
        let state = Arc::new(Mutex::new(FakeState { status: 205, ..Default::default() }));
        let mut c = Controller::with_transport(Box::new(FakeTransport { state: Arc::clone(&state) }), (330.0, 210.0), Settings::default());
        c.epp_write(&[1, 2, 3], false).unwrap();
        c.epp_write(&[0x82], true).unwrap();
        let writes = &state.lock().unwrap().writes;
        assert_eq!(writes[0], vec![0xA6, 1, 2, 3]);
        assert_eq!(writes[1], vec![0xA7, 0x82]);
    }

    #[test]
    fn job_builds_moshi_program_with_offset_and_layers() {
        let state = Arc::new(Mutex::new(FakeState { status: 205, ..Default::default() }));
        let settings = Settings { travel_speed: 15.0, ..Settings::default() };
        let c = Controller::with_transport(Box::new(FakeTransport { state }), (330.0, 210.0), settings);
        let layers = vec![Layer {
            speed_mm_s: 15.0,
            paths: vec![(vec![(20.0, 20.0), (30.0, 20.0), (30.0, 30.0), (20.0, 30.0), (20.0, 20.0)], true)],
        }];
        let programs = c.build_programs(&layers).unwrap();
        assert_eq!(programs.len(), 1);
        assert_eq!(programs[0].speed_mm_s, 15.0);
        // Header speed bytes 0x0e 0x0e and termination of seven 0x80.
        assert_eq!(&programs[0].bytes[..3], &[0x0a, 0x0e, 0x0e]);
        assert_eq!(&programs[0].bytes[programs[0].bytes.len() - 7..], &[0x80; 7]);
        // The first cut/move bytes are present.
        assert!(programs[0].bytes.contains(&0x8a));
        assert!(programs[0].bytes.contains(&0xd5));
    }

    #[test]
    fn job_sends_prologue_data_epilogue_and_waits_for_ok() {
        let state = Arc::new(Mutex::new(FakeState { status: 205, ..Default::default() }));
        let mut c = Controller::with_transport(Box::new(FakeTransport { state: Arc::clone(&state) }), (330.0, 210.0), Settings::default());
        let layers = vec![Layer {
            speed_mm_s: 15.0,
            paths: vec![(vec![(20.0, 20.0), (30.0, 20.0)], true)],
        }];
        let mut progress = |done: usize, total: usize| assert!(done <= total);
        c.run_job(&layers, &mut progress, &AtomicBool::new(false), &AtomicBool::new(false)).unwrap();
        let writes = &state.lock().unwrap().writes;
        assert!(writes.iter().any(|w| w == &vec![0xA7, 0x82]));
        assert!(writes.iter().any(|w| w[0] == 0xA6));
        assert!(writes.iter().any(|w| w == &vec![0xA7, 0x80]));
    }

    #[test]
    fn out_of_bed_paths_are_rejected_before_sending() {
        let state = Arc::new(Mutex::new(FakeState { status: 205, ..Default::default() }));
        let c = Controller::with_transport(Box::new(FakeTransport { state }), (100.0, 100.0), Settings::default());
        let layers = vec![Layer { speed_mm_s: 10.0, paths: vec![(vec![(80.0, 80.0), (150.0, 80.0)], true)] }];
        assert!(c.build_programs(&layers).unwrap_err().contains("outside"));
    }
}
