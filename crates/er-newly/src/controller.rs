//! Newly controller wrapper for EtchRay.

use crate::protocol::{self, Settings};
use crate::usb::{self, UsbLink};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A connected Newly device transport. Implemented by the real USB link and by fakes in tests.
pub trait Link: Send {
    fn send_packet(&mut self, packet: &[u8]) -> Result<(), String>;
}

impl Link for UsbLink {
    fn send_packet(&mut self, packet: &[u8]) -> Result<(), String> {
        usb::write_packet(self, packet)
    }
}

/// One marking layer in machine mm (top-left origin, Y down).
#[derive(Debug, Clone)]
pub struct Layer {
    pub speed_mm_s: f64,
    /// Path points and layer power percentage (0..=100).
    pub paths: Vec<(Vec<(f64, f64)>, f64)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewlyStatus {
    pub x: f64,
    pub y: f64,
    pub state: String,
}

pub struct Controller {
    link: Box<dyn Link>,
    bed: (f64, f64),
    settings: Settings,
    /// Last commanded position in machine mm; the board reports no live position.
    at: Option<(f64, f64)>,
}

impl Controller {
    pub fn connect(bed: (f64, f64), settings: Settings) -> Result<Self, String> {
        if !(bed.0.is_finite() && bed.1.is_finite()) || bed.0 <= 0.0 || bed.1 <= 0.0 {
            return Err(format!("invalid Newly bed size {} x {} mm", bed.0, bed.1));
        }
        settings.validate()?;
        let link = UsbLink::open().map_err(|e| format!("Newly on USB: {e}"))?;
        Ok(Self { link: Box::new(link), bed, settings, at: None })
    }

    pub fn with_link(link: Box<dyn Link>, bed: (f64, f64), settings: Settings) -> Self {
        Self { link, bed, settings, at: None }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn bed(&self) -> (f64, f64) {
        self.bed
    }

    fn send_bytes(&mut self, bytes: &[u8]) -> Result<(), String> {
        for packet in bytes.chunks(usb::MAX_PACKET) {
            self.link.send_packet(packet)?;
        }
        Ok(())
    }

    fn send_realtime(&mut self, command: &str) -> Result<(), String> {
        let bytes = format!("ZZZFile0;{command};ZED;");
        self.send_bytes(bytes.as_bytes())
    }

    /// Stream a marking job. Progress is reported in bytes sent; the board has no pause/stop
    /// status back-channel, so completion is reported once the transfer is accepted.
    pub fn run_job(
        &mut self,
        layers: &[Layer],
        mut progress: impl FnMut(usize, usize),
        cancel: &AtomicBool,
        pause: &AtomicBool,
    ) -> Result<(), String> {
        let input: Vec<protocol::InputLayer> = layers
            .iter()
            .map(|l| protocol::InputLayer { speed_mm_s: l.speed_mm_s, paths: l.paths.clone() })
            .collect();
        let bytes = protocol::build_job(&self.settings, self.bed, &input)?;
        let total = bytes.len();
        let mut sent = 0usize;
        progress(0, total);
        for packet in bytes.chunks(usb::MAX_PACKET) {
            if cancel.load(Ordering::SeqCst) {
                let _ = self.stop();
                return Err("stopped".into());
            }
            while pause.load(Ordering::SeqCst) {
                if cancel.load(Ordering::SeqCst) {
                    let _ = self.stop();
                    return Err("stopped".into());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            self.link.send_packet(packet)?;
            sent += packet.len();
            progress(sent, total);
        }
        if let Some(last) = layers.iter().rev().flat_map(|l| l.paths.iter()).find_map(|(points, _)| points.last().copied()) {
            self.at = Some(last);
        }
        Ok(())
    }

    fn validate_target(&self, x: f64, y: f64) -> Result<(), String> {
        if !(x.is_finite() && y.is_finite()) || x < -0.001 || y < -0.001 || x > self.bed.0 + 0.001 || y > self.bed.1 + 0.001 {
            return Err(format!("point ({x:.3}, {y:.3}) mm is outside the {:.1} x {:.1} mm bed", self.bed.0, self.bed.1));
        }
        Ok(())
    }

    pub fn home(&mut self) -> Result<(), String> {
        self.send_realtime("RS")?;
        self.at = Some((0.0, 0.0));
        Ok(())
    }

    pub fn goto(&mut self, x: f64, y: f64) -> Result<(), String> {
        self.validate_target(x, y)?;
        let from = self.at.unwrap_or((0.0, 0.0));
        let bytes = protocol::build_rapid_move(&self.settings, self.bed, from, (x, y))?;
        self.send_bytes(&bytes)?;
        self.at = Some((x, y));
        Ok(())
    }

    pub fn jog_by(&mut self, dx: f64, dy: f64) -> Result<(), String> {
        let (x, y) = self.at.unwrap_or((0.0, 0.0));
        self.goto((x + dx).clamp(0.0, self.bed.0), (y + dy).clamp(0.0, self.bed.1))
    }

    pub fn frame(&mut self, min: (f64, f64), max: (f64, f64)) -> Result<(), String> {
        let origin = self.at;
        let from = origin.unwrap_or((0.0, 0.0));
        let bytes = protocol::build_frame(&self.settings, self.bed, from, min, max)?;
        self.send_bytes(&bytes)?;
        self.at = Some(min);
        if let Some((x, y)) = origin {
            self.goto(x, y)?;
        }
        Ok(())
    }

    pub fn pause(&mut self) -> Result<(), String> {
        self.send_realtime("ZT")
    }

    pub fn resume(&mut self) -> Result<(), String> {
        self.send_realtime("ZG")
    }

    pub fn stop(&mut self) -> Result<(), String> {
        self.send_realtime("ZQ")
    }

    pub fn status(&mut self) -> Result<NewlyStatus, String> {
        let (x, y) = self.at.unwrap_or((0.0, 0.0));
        Ok(NewlyStatus { x, y, state: "Idle".into() })
    }

    pub fn poll(&mut self) -> Result<bool, String> {
        Ok(false)
    }

    pub fn red_pointer(&mut self, _on: bool) -> Result<(), String> {
        Err("Newly boards have no red pointer controlled by EtchRay".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct FakeLink {
        packets: Arc<Mutex<Vec<Vec<u8>>>>,
        fail: bool,
    }

    impl Link for FakeLink {
        fn send_packet(&mut self, packet: &[u8]) -> Result<(), String> {
            if self.fail {
                return Err("link failed".into());
            }
            self.packets.lock().unwrap().push(packet.to_vec());
            Ok(())
        }
    }

    const HPGL_RECT: &str = "ZZZFile0;VP100;VK100;SP2;VQ20;VJ10;VS10;PR;PU787,787;ZED;ZZZFile0;DW;VP100;VK100;SP0;DA0;VQ20;VJ10;VS10;PR;PD0,394;PD394,0;PD0,-394;PD-394,0;ZED;GZ;VP100;VK100;SP1;DA51;VS177;PR;PD0,394;PD394,0;PD0,-394;PD-394,0;ZED;ZZZFile0;ZG0;ZED;";

    fn rect_layer() -> Layer {
        Layer {
            speed_mm_s: 15.0,
            paths: vec![(
                vec![(20.0, 20.0), (30.0, 20.0), (30.0, 30.0), (20.0, 30.0), (20.0, 20.0)],
                100.0,
            )],
        }
    }

    #[test]
    fn job_sends_the_meerk40t_rectangle_stream() {
        let packets = Arc::new(Mutex::new(Vec::new()));
        let mut c = Controller::with_link(
            Box::new(FakeLink { packets: Arc::clone(&packets), fail: false }),
            (310.0, 220.0),
            Settings::default(),
        );
        let mut progress = Vec::new();
        c.run_job(&[rect_layer()], |done, total| progress.push((done, total)), &AtomicBool::new(false), &AtomicBool::new(false)).unwrap();
        let joined: Vec<u8> = packets.lock().unwrap().iter().flatten().copied().collect();
        assert_eq!(String::from_utf8(joined).unwrap(), HPGL_RECT);
        assert_eq!(progress.first().copied(), Some((0, HPGL_RECT.len())));
        assert_eq!(progress.last().copied(), Some((HPGL_RECT.len(), HPGL_RECT.len())));
        assert_eq!(c.status().unwrap().x, 20.0);
        assert_eq!(c.status().unwrap().y, 20.0);
    }

    #[test]
    fn large_jobs_are_split_into_4096_byte_packets() {
        let packets = Arc::new(Mutex::new(Vec::new()));
        let mut c = Controller::with_link(
            Box::new(FakeLink { packets: Arc::clone(&packets), fail: false }),
            (310.0, 220.0),
            Settings::default(),
        );
        let points: Vec<(f64, f64)> = (0..3000).map(|i| (10.0 + (i % 2) as f64, 10.0 + i as f64 * 0.05)).collect();
        let layer = Layer { speed_mm_s: 20.0, paths: vec![(points, 50.0)] };
        c.run_job(&[layer], |_, _| {}, &AtomicBool::new(false), &AtomicBool::new(false)).unwrap();
        let packets = packets.lock().unwrap();
        assert!(packets.len() > 1);
        assert!(packets[..packets.len() - 1].iter().all(|p| p.len() == 4096));
        assert!(packets.last().unwrap().len() <= 4096);
        // Verify the stream is intact and has the replay block at the end.
        let joined: Vec<u8> = packets.iter().flatten().copied().collect();
        assert!(joined.ends_with(b"ZZZFile0;ZG0;ZED;"));
    }

    #[test]
    fn cancelled_or_failed_transfers_return_errors() {
        let packets = Arc::new(Mutex::new(Vec::new()));
        let mut c = Controller::with_link(
            Box::new(FakeLink { packets: Arc::clone(&packets), fail: false }),
            (310.0, 220.0),
            Settings::default(),
        );
        let cancel = AtomicBool::new(true);
        assert_eq!(
            c.run_job(&[rect_layer()], |_, _| {}, &cancel, &AtomicBool::new(false)).unwrap_err(),
            "stopped"
        );

        let mut c = Controller::with_link(
            Box::new(FakeLink { packets: Arc::new(Mutex::new(Vec::new())), fail: true }),
            (310.0, 220.0),
            Settings::default(),
        );
        assert!(c.run_job(&[rect_layer()], |_, _| {}, &AtomicBool::new(false), &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn home_pause_resume_stop_send_realtime_commands() {
        let packets = Arc::new(Mutex::new(Vec::new()));
        let mut c = Controller::with_link(
            Box::new(FakeLink { packets: Arc::clone(&packets), fail: false }),
            (310.0, 220.0),
            Settings::default(),
        );
        c.home().unwrap();
        c.pause().unwrap();
        c.resume().unwrap();
        c.stop().unwrap();
        let packets = packets.lock().unwrap();
        let strings: Vec<String> = packets.iter().map(|p| String::from_utf8(p.clone()).unwrap()).collect();
        assert_eq!(strings, vec!["ZZZFile0;RS;ZED;", "ZZZFile0;ZT;ZED;", "ZZZFile0;ZG;ZED;", "ZZZFile0;ZQ;ZED;"]);
        assert_eq!(c.status().unwrap().x, 0.0);
    }

    #[test]
    fn out_of_bed_move_is_rejected() {
        let packets = Arc::new(Mutex::new(Vec::new()));
        let mut c = Controller::with_link(
            Box::new(FakeLink { packets, fail: false }),
            (100.0, 100.0),
            Settings::default(),
        );
        assert!(c.goto(150.0, 10.0).unwrap_err().contains("outside"));
    }
}
