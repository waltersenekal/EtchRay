//! EtchRay-facing K40 controller wrapper around the vendored Tlaku Lihuiyu session.

use crate::encode::{HomeCorner, Program};
use crate::session::{JobControl, LhySession, Progress, SessionConfig, StopOutcome};
use crate::speed::Board;
use crate::usb::{UsbTimeouts, UsbTransport};
use er_k40_core::Point;
use er_k40_core::toolpath::{Move, Toolpath, ToolpathBlock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Maximum cutting speed EtchRay sends to the K40 (`er-k40` limit).
pub const MAX_SPEED_MM_S: f64 = 140.0;

/// Board and hardware-PWM options for the K40 / Lihuiyu driver.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Board variant used for speed codes. M3 Nano additionally supports hardware PWM.
    pub board: Board,
    /// Send the M3 Nano's `AT1 m n` hardware-PWM command before each layer.
    pub pwm_enabled: bool,
    /// Maximum laser power (%) the PWM command is scaled to (MeerK40t's `power_scale`).
    pub power_scale: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { board: Board::M2, pwm_enabled: false, power_scale: 30.0 }
    }
}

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
    /// Layer power percentage (0..=100), used by M3 Nano hardware PWM.
    pub power_pct: f64,
}

pub struct Controller {
    session: LhySession<UsbTransport>,
    bed: (f64, f64),
    settings: Settings,
}

impl Controller {
    pub fn connect(bed: (f64, f64)) -> Result<Self, String> {
        Self::connect_with_settings(bed, Settings::default())
    }

    pub fn connect_with_settings(bed: (f64, f64), settings: Settings) -> Result<Self, String> {
        if !(bed.0.is_finite() && bed.1.is_finite()) || bed.0 <= 0.0 || bed.1 <= 0.0 {
            return Err(format!("invalid K40 bed size {} x {} mm", bed.0, bed.1));
        }
        if settings.pwm_enabled && settings.board != Board::M3 {
            return Err("hardware PWM is only available on the M3 Nano board".into());
        }
        if !(settings.power_scale.is_finite() && (0.0..=100.0).contains(&settings.power_scale)) {
            return Err("K40 PWM power scale must be between 0 and 100 %".into());
        }
        let transport = UsbTransport::open(0, UsbTimeouts::default()).map_err(|e| e.to_string())?;
        let cfg = SessionConfig {
            board: settings.board,
            bed_mm: [bed.0, bed.1],
            home: HomeCorner::TopLeft,
            max_speed_mm_s: MAX_SPEED_MM_S,
            hardware_power: settings.pwm_enabled,
            ..SessionConfig::default()
        };
        let mut session = LhySession::new(transport, cfg);
        session.probe().map_err(|e| format!("{e}"))?;
        Ok(Self { session, bed, settings })
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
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
        if (text.contains("unknown position") || text.contains("posición"))
            && self.session.position_mil().is_none()
        {
            return "Home the K40 first (click Home)".into();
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
        if self.settings.pwm_enabled {
            return self.run_pwm_job(layers, &mut progress, cancel, pause);
        }
        let program: Program = self.session.encode(&toolpath).map_err(|e| self.remap(e))?;
        self.send_program(&program, &mut |p| progress(p.packet, p.packets), cancel, pause)
    }

    /// Sends one encoded program while servicing pause/cancel requests from another thread.
    fn send_program(
        &mut self,
        program: &Program,
        progress: &mut dyn FnMut(Progress),
        cancel: &AtomicBool,
        pause: &AtomicBool,
    ) -> Result<(), String> {
        let control: JobControl = self.session.control();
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
            let r = self.session.send_job(program, progress);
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

    /// M3 hardware PWM: set the board's power before each layer, then stream that layer.
    fn run_pwm_job(
        &mut self,
        layers: &[Layer],
        progress: &mut dyn FnMut(usize, usize),
        cancel: &AtomicBool,
        pause: &AtomicBool,
    ) -> Result<(), String> {
        let active: Vec<&Layer> = layers.iter().filter(|l| l.paths.iter().any(|(pts, _)| pts.len() >= 2)).collect();
        if active.is_empty() {
            return Err("the job is empty".into());
        }
        let total_layers = active.len();
        for (i, layer) in active.iter().enumerate() {
            if cancel.load(Ordering::SeqCst) {
                return Err("stopped".into());
            }
            let Some(block) = layer_block(layer, self.bed) else { continue };
            let toolpath = Toolpath { blocks: vec![block] };
            let program = self.session.encode(&toolpath).map_err(|e| self.remap(e))?;
            self.session
                .set_pwm_power(self.settings.power_scale, layer.power_pct)
                .map_err(|e| format!("could not set M3 hardware PWM power: {e}"))?;
            let base = i * 1000;
            let total = total_layers * 1000;
            let mut layer_progress = |p: Progress| {
                let within = if p.packets > 0 { p.packet * 1000 / p.packets } else { 0 };
                progress(base + within, total);
            };
            self.send_program(&program, &mut layer_progress, cancel, pause)?;
        }
        Ok(())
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

fn layer_block(layer: &Layer, bed: (f64, f64)) -> Option<ToolpathBlock> {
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
                moves.push(Move::Cut { to, power_pct: layer.power_pct });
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
}

/// Machine-space paths (top-left, Y down) to the bottom-left Y-up toolpath the board expects.
fn toolpath_for(layers: &[Layer], bed: (f64, f64)) -> Toolpath {
    Toolpath { blocks: layers.iter().filter_map(|layer| layer_block(layer, bed)).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_paths_map_to_the_board_y_up_toolpath() {
        let layers = vec![Layer {
            speed_mm_s: 20.0,
            power_pct: 100.0,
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
        // M3 power is carried from the layer into the toolpath.
        let pwm = vec![Layer { speed_mm_s: 20.0, power_pct: 40.0, paths: layers[0].paths.clone() }];
        let tp2 = toolpath_for(&pwm, (300.0, 200.0));
        assert_eq!(tp2.blocks[0].moves[1], Move::Cut { to: Point::new(30.0, 180.0), power_pct: 40.0 });
        assert_eq!(b.moves[2], Move::Travel { to: Point::new(30.0, 180.0) });
        assert_eq!(b.moves[3], Move::Travel { to: Point::new(30.0, 150.0) });
    }
}


