//! EtchRay-facing K40 controller wrapper around the vendored Tlaku Lihuiyu session.

use crate::encode::{HomeCorner, Program};
use crate::session::{LhySession, SessionConfig, StopOutcome};
use crate::speed::Board;
use crate::usb::{UsbTimeouts, UsbTransport};
use er_k40_core::Point;
use er_k40_core::toolpath::{Move, Toolpath, ToolpathBlock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The M2 Nano has no software power control; CO2 power is set on the machine's knob.
pub const MAX_SPEED_MM_S: f64 = 140.0;

#[derive(Debug, Clone, PartialEq)]
pub struct K40Status {
    pub x: f64,
    pub y: f64,
    pub homed: bool,
    pub state: &'static str,
}

/// One marking layer in machine mm (origin top-left, Y down, matching K40 home).
#[derive(Debug, Clone)]
pub struct Layer {
    pub speed_mm_s: f64,
    pub paths: Vec<(Vec<(f64, f64)>, bool)>,
}

pub struct Controller {
    session: LhySession<UsbTransport>,
    bed: (f64, f64),
}

impl Controller {
    pub fn connect(bed: (f64, f64)) -> Result<Self, String> {
        if !(bed.0.is_finite() && bed.1.is_finite()) || bed.0 <= 0.0 || bed.1 <= 0.0 {
            return Err(format!("invalid K40 bed size {} x {} mm", bed.0, bed.1));
        }
        let transport = UsbTransport::open(0, UsbTimeouts::default()).map_err(|e| e.to_string())?;
        let cfg = SessionConfig {
            board: Board::M2,
            bed_mm: [bed.0, bed.1],
            home: HomeCorner::TopLeft,
            max_speed_mm_s: MAX_SPEED_MM_S,
            ..SessionConfig::default()
        };
        let mut session = LhySession::new(transport, cfg);
        session.probe().map_err(|e| format!("{e}"))?;
        Ok(Self { session, bed })
    }

    pub fn status(&mut self) -> K40Status {
        let (x, y) = match self.session.position_mm() {
            Some(p) => (p.x, self.bed.1 - p.y),
            None => (0.0, 0.0),
        };
        let homed = self.session.position_mil().is_some();
        K40Status { x, y, homed, state: if homed { "Idle" } else { "Needs home" } }
    }

    pub fn bed(&self) -> (f64, f64) {
        self.bed
    }

    pub fn is_homed(&self) -> bool {
        self.session.position_mil().is_some()
    }

    fn remap(&self, e: impl std::fmt::Display) -> String {
        let text = e.to_string();
        if text.contains("unknown position") || text.contains("posición") {
            if self.session.position_mil().is_none() {
                return "Home the K40 first (click Home)".into();
            }
        }
        text
    }

    pub fn home(&mut self) -> Result<(), String> {
        self.session.home().map_err(|e| self.remap(e))
    }

    pub fn jog_to(&mut self, x: f64, y: f64) -> Result<(), String> {
        if self.session.position_mil().is_none() {
            return Err("Home the K40 first (click Home)".into());
        }
        let p = Point::new(x, self.bed.1 - y);
        self.session.jog_to(p).map_err(|e| self.remap(e))
    }

    pub fn jog_by(&mut self, dx: f64, dy: f64) -> Result<(), String> {
        if self.session.position_mil().is_none() {
            return Err("Home the K40 first (click Home)".into());
        }
        // Machine coordinates grow downward in Y; Tlaku's toolpath system grows upward.
        self.session.jog_by(dx, -dy).map_err(|e| self.remap(e))
    }

    pub fn frame(&mut self, min: (f64, f64), max: (f64, f64)) -> Result<(), String> {
        if self.session.position_mil().is_none() {
            return Err("Home the K40 first (click Home)".into());
        }
        let a = Point::new(min.0, self.bed.1 - max.1);
        let b = Point::new(max.0, self.bed.1 - min.1);
        self.session.frame(a, b).map_err(|e| self.remap(e))
    }

    fn toolpath(&self, layers: &[Layer]) -> Toolpath {
        toolpath_for(layers, self.bed)
    }

    /// Encodes and streams a job. `cancel` stops and silences the laser promptly; `pause`
    /// toggles pause/resume through the board's realtime command. Blocks until the board has
    /// drained the job.
    pub fn run_job(
        &mut self,
        layers: &[Layer],
        mut progress: impl FnMut(usize, usize),
        cancel: &AtomicBool,
        pause: &AtomicBool,
    ) -> Result<(), String> {
        if cancel.load(Ordering::SeqCst) {
            return Err("stopped".into());
        }
        if self.session.position_mil().is_none() {
            return Err("Home the K40 first (click Home)".into());
        }
        let toolpath = self.toolpath(layers);
        if toolpath.blocks.is_empty() {
            return Err("the job is empty".into());
        }
        let program: Program = self.session.encode(&toolpath).map_err(|e| self.remap(e))?;
        let control = self.session.control();
        let done = AtomicBool::new(false);
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    if cancel.load(Ordering::SeqCst) {
                        control.request_stop();
                        break;
                    }
                    if pause.load(Ordering::SeqCst) {
                        control.request_pause();
                    } else {
                        control.request_resume();
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
            let r = self.session.send_job(&program, &mut |p| progress(p.packet, p.packets));
            done.store(true, Ordering::SeqCst);
            r
        });
        match result {
            Ok(_) => Ok(()),
            Err(e) => {
                if cancel.load(Ordering::SeqCst) {
                    Err("stopped".into())
                } else {
                    Err(format!("{e}"))
                }
            }
        }
    }

    pub fn pause(&mut self) {
        self.session.control().request_pause();
    }

    pub fn resume(&mut self) {
        self.session.control().request_resume();
    }

    pub fn stop(&mut self) -> Result<(), String> {
        match self.session.stop() {
            StopOutcome::Acked => Ok(()),
            StopOutcome::Unconfirmed => Err("the K40 did not confirm the stop; switch the machine off or open the lid".into()),
        }
    }
}

/// Machine-space paths (top-left, Y down) to the bottom-left Y-up toolpath the board expects.
fn toolpath_for(layers: &[Layer], bed: (f64, f64)) -> Toolpath {
    let blocks = layers
        .iter()
        .filter_map(|layer| {
            let mut moves = Vec::new();
            for (points, laser) in &layer.paths {
                if points.len() < 2 {
                    continue;
                }
                let to_pt = |p: &(f64, f64)| Point::new(p.0, bed.1 - p.1);
                moves.push(Move::Travel { to: to_pt(&points[0]) });
                for p in &points[1..] {
                    let to = to_pt(p);
                    if *laser {
                        moves.push(Move::Cut { to, power_pct: 100.0 });
                    } else {
                        moves.push(Move::Travel { to });
                    }
                }
            }
            (!moves.is_empty()).then(|| ToolpathBlock {
                label: String::new(),
                speed_mm_min: layer.speed_mm_s * 60.0,
                air_assist: false,
                power_mode: Default::default(),
                moves,
                z_mm: None,
            })
        })
        .collect();
    Toolpath { blocks }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_paths_map_to_the_board_y_up_toolpath() {
        let layers = vec![Layer {
            speed_mm_s: 20.0,
            paths: vec![
                (vec![(10.0, 20.0), (30.0, 20.0)], true),
                (vec![(30.0, 20.0), (30.0, 50.0)], false),
            ],
        }];
        let tp = toolpath_for(&layers, (300.0, 200.0));
        assert_eq!(tp.blocks.len(), 1);
        let b = &tp.blocks[0];
        assert_eq!(b.speed_mm_min, 1200.0);
        assert_eq!(b.moves[0], Move::Travel { to: Point::new(10.0, 180.0) });
        assert_eq!(b.moves[1], Move::Cut { to: Point::new(30.0, 180.0), power_pct: 100.0 });
        assert_eq!(b.moves[2], Move::Travel { to: Point::new(30.0, 180.0) });
        assert_eq!(b.moves[3], Move::Travel { to: Point::new(30.0, 150.0) });
    }
}


