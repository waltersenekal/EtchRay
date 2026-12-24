//! Newly HPGL-style command builder, following MeerK40t's `NewlyController` state machine.

use serde::{Deserialize, Serialize};

const MIL_PER_MM: f64 = 1000.0 / 25.4;

/// Newly machine settings, exposed in Devices and the farm console.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Highest laser power (%) the tube should be driven at; layer power scales below it.
    pub max_power: f64,
    /// Power (%) used for pulse/dwell commands.
    pub max_pulse_power: f64,
    /// Enable PWM power modulation (PL command).
    pub pwm_enabled: bool,
    /// PWM frequency in kHz.
    pub pwm_frequency: u32,
    /// Cutting current (VP command).
    pub cut_dc: u32,
    /// Rapid/moving current (VK command).
    pub move_dc: u32,
    /// Travel speed in mm/s (used for rapid moves and framing).
    pub moving_speed: f64,
    pub flip_x: bool,
    pub flip_y: bool,
    pub swap_xy: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_power: 20.0,
            max_pulse_power: 65.0,
            pwm_enabled: false,
            pwm_frequency: 2,
            cut_dc: 100,
            move_dc: 100,
            moving_speed: 100.0,
            flip_x: false,
            flip_y: false,
            swap_xy: false,
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<(), String> {
        if !(self.max_power.is_finite() && self.max_power > 0.0 && self.max_power <= 100.0) {
            return Err("Newly max power must be between 0 and 100 %".into());
        }
        if !(self.max_pulse_power.is_finite() && self.max_pulse_power > 0.0 && self.max_pulse_power <= 100.0) {
            return Err("Newly pulse power must be between 0 and 100 %".into());
        }
        if self.pwm_frequency == 0 || self.pwm_frequency > 255 {
            return Err("Newly PWM frequency must be between 1 and 255 kHz".into());
        }
        if self.cut_dc > 255 || self.move_dc > 255 {
            return Err("Newly currents must be between 0 and 255".into());
        }
        if !(self.moving_speed.is_finite() && self.moving_speed > 0.0) {
            return Err("Newly moving speed must be positive".into());
        }
        Ok(())
    }
}

/// Map a speed in mm/s to the device's piecewise vector speed value (VS).
pub fn map_vector_speed(speed: f64) -> u32 {
    let s = speed.max(0.0);
    if s >= 93.0 {
        (s * 0.1).round() as u32
    } else if s >= 15.0 {
        162 + s.round() as u32
    } else if s >= 5.0 {
        147 + (s * 2.0).round() as u32
    } else if s >= 1.0 {
        127 + (s * 5.0).round() as u32
    } else {
        127 + (s * 10.0).round() as u32
    }
}

/// Map a speed in mm/s to the raster/moving VS value.
pub fn map_raster_speed(speed: f64) -> u32 {
    let v = (speed / 10.0).round() as u32;
    v.max(1)
}

fn clamp_u8(value: f64) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

/// Map power in internal MeerK40t units (0..=1000, i.e. percent * 10) to DA.
fn map_power(settings: &Settings, power_internal: f64) -> u8 {
    let percent = (power_internal / 1000.0).clamp(0.0, 1.0);
    clamp_u8(percent * settings.max_power * 2.55)
}

/// Default speed chart: (speed threshold, acceleration length, corner speed, backlash).
const SPEED_CHART: [(f64, u32, u32, u32); 5] =
    [(100.0, 8, 20, 0), (200.0, 10, 20, 0), (300.0, 14, 20, 0), (400.0, 16, 20, 0), (500.0, 18, 20, 0)];

/// MeerK40t's chart lookup: first entry whose speed is strictly above the requested speed,
/// or the last entry if none is.
fn chart_for_speed(speed: f64) -> (u32, u32) {
    for &(threshold, accel, corner, _) in &SPEED_CHART {
        if threshold > speed {
            return (corner, accel);
        }
    }
    let (_, accel, corner, _) = SPEED_CHART[SPEED_CHART.len() - 1];
    (corner, accel)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Move,
    Frame,
    Vector,
}

struct State {
    data: Vec<u8>,
    settings: Settings,
    last_x: f64,
    last_y: f64,
    relative: Option<bool>,
    mode: Option<Mode>,
    cut_dc: Option<u32>,
    move_dc: Option<u32>,
    pen: Option<u32>,
    power: Option<u8>,
    pwm: Option<u32>,
    speed_raw: Option<f64>,
    corner: Option<u32>,
    accel: Option<u32>,
}

impl State {
    fn new(settings: Settings) -> Self {
        Self {
            data: Vec::new(),
            settings,
            last_x: 0.0,
            last_y: 0.0,
            relative: None,
            mode: None,
            cut_dc: None,
            move_dc: None,
            pen: None,
            power: None,
            pwm: None,
            speed_raw: None,
            corner: None,
            accel: None,
        }
    }

    fn clear(&mut self) {
        self.relative = None;
        self.mode = None;
        self.cut_dc = None;
        self.move_dc = None;
        self.pen = None;
        self.power = None;
        self.pwm = None;
        self.speed_raw = None;
        self.corner = None;
        self.accel = None;
    }

    fn push(&mut self, text: &str) {
        self.data.extend_from_slice(text.as_bytes());
    }

    fn cmd(&mut self, name: &str, value: impl std::fmt::Display) {
        self.push(name);
        self.push(&value.to_string());
        self.push(";");
    }

    /// Commit the settings for a marking/move operation, mirroring MeerK40t's `_commit_settings`.
    fn commit(&mut self, mode: Mode, pen: u32, power_internal: Option<f64>, speed: Option<f64>, relative: bool) {
        // Mode change clears speed/power/chart values in MeerK40t.
        if self.mode != Some(mode) {
            self.mode = Some(mode);
            self.speed_raw = None;
            self.power = None;
            self.corner = None;
            self.accel = None;
        }
        // PWM frequency (only emitted when PWM is on).
        if self.settings.pwm_enabled {
            let freq = self.settings.pwm_frequency;
            if self.pwm != Some(freq) {
                self.pwm = Some(freq);
                self.cmd("PL", freq);
            }
        }
        // Currents.
        let cut = self.settings.cut_dc;
        if self.cut_dc != Some(cut) {
            self.cut_dc = Some(cut);
            self.cmd("VP", cut);
        }
        let mov = self.settings.move_dc;
        if self.move_dc != Some(mov) {
            self.move_dc = Some(mov);
            self.cmd("VK", mov);
        }
        // Pen.
        if self.pen != Some(pen) {
            self.pen = Some(pen);
            self.cmd("SP", pen);
        }
        // Power.
        if let Some(power) = power_internal {
            let mapped = map_power(&self.settings, power);
            if self.power != Some(mapped) {
                self.power = Some(mapped);
                self.cmd("DA", mapped);
            }
        }
        // Chart values are not emitted in vector mode.
        if mode != Mode::Vector
            && let Some(speed) = speed
        {
            let (corner, accel) = chart_for_speed(speed);
            if self.corner != Some(corner) {
                self.corner = Some(corner);
                self.cmd("VQ", corner);
            }
            if self.accel != Some(accel) {
                self.accel = Some(accel);
                self.cmd("VJ", accel);
            }
        }
        // Speed.
        if let Some(speed) = speed
            && self.speed_raw != Some(speed)
        {
            self.speed_raw = Some(speed);
            let mapped = if mode == Mode::Vector { map_vector_speed(speed) } else { map_raster_speed(speed) };
            self.cmd("VS", mapped);
        }
        // Relative/absolute mode.
        if self.relative != Some(relative) {
            self.relative = Some(relative);
            if relative {
                self.push("PR;");
            } else {
                self.push("PA;");
            }
        }
    }

    fn move_commit(&mut self, target_x: f64, target_y: f64) {
        let speed = self.settings.moving_speed;
        self.commit(Mode::Move, 2, None, Some(speed), true);
        let dx = (target_x - self.last_x).round() as i64;
        let dy = (target_y - self.last_y).round() as i64;
        if dx != 0 || dy != 0 {
            // Newly sends Y then X.
            self.push("PU");
            self.push(&dy.to_string());
            self.push(",");
            self.push(&dx.to_string());
            self.push(";");
            self.last_x += dx as f64;
            self.last_y += dy as f64;
        }
    }

    fn goto(&mut self, target_x: f64, target_y: f64) {
        let dx = (target_x - self.last_x).round() as i64;
        let dy = (target_y - self.last_y).round() as i64;
        if dx == 0 && dy == 0 {
            return;
        }
        self.move_commit(target_x, target_y);
    }

    fn mark_commit(&mut self, pen: u32, power_internal: f64, speed: f64, target_x: f64, target_y: f64) {
        self.commit(Mode::Vector, pen, Some(power_internal), Some(speed), true);
        let dx = (target_x - self.last_x).round() as i64;
        let dy = (target_y - self.last_y).round() as i64;
        if dx != 0 || dy != 0 {
            self.push("PD");
            self.push(&dy.to_string());
            self.push(",");
            self.push(&dx.to_string());
            self.push(";");
            self.last_x += dx as f64;
            self.last_y += dy as f64;
        }
    }

    fn frame_mark(&mut self, target_x: f64, target_y: f64) {
        let dx = (target_x - self.last_x).round() as i64;
        let dy = (target_y - self.last_y).round() as i64;
        if dx == 0 && dy == 0 {
            return;
        }
        let speed = self.settings.moving_speed;
        self.commit(Mode::Frame, 0, Some(0.0), Some(speed), true);
        if dx != 0 || dy != 0 {
            self.push("PD");
            self.push(&dy.to_string());
            self.push(",");
            self.push(&dx.to_string());
            self.push(";");
            self.last_x += dx as f64;
            self.last_y += dy as f64;
        }
    }
}

/// One marking layer in machine mm (top-left origin, Y down).
#[derive(Debug, Clone)]
pub struct InputLayer {
    pub speed_mm_s: f64,
    /// Paths and their layer power percentage (0..=100).
    pub paths: Vec<(Vec<(f64, f64)>, f64)>,
}

fn to_mils(settings: &Settings, bed: (f64, f64), (x, y): (f64, f64)) -> (f64, f64) {
    let (mut x, mut y) = (x, y);
    if settings.flip_x {
        x = bed.0 - x;
    }
    if settings.flip_y {
        y = bed.1 - y;
    }
    if settings.swap_xy {
        std::mem::swap(&mut x, &mut y);
    }
    (x * MIL_PER_MM, y * MIL_PER_MM)
}

/// Build a complete Newly job command stream.
pub fn build_job(settings: &Settings, bed: (f64, f64), layers: &[InputLayer]) -> Result<Vec<u8>, String> {
    settings.validate()?;
    if !(bed.0.is_finite() && bed.1.is_finite()) || bed.0 <= 0.0 || bed.1 <= 0.0 {
        return Err(format!("invalid Newly bed size {} x {} mm", bed.0, bed.1));
    }
    let mut converted: Vec<(f64, Vec<(Vec<(f64, f64)>, f64)>)> = Vec::new();
    let mut min = (f64::INFINITY, f64::INFINITY);
    let mut max = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for layer in layers {
        let mut paths = Vec::new();
        for (points, power) in &layer.paths {
            if points.len() < 2 {
                continue;
            }
            let mut pts = Vec::with_capacity(points.len());
            for &(x, y) in points {
                if !(x.is_finite() && y.is_finite()) || x < -0.001 || y < -0.001 || x > bed.0 + 0.001 || y > bed.1 + 0.001 {
                    return Err(format!("point ({x:.3}, {y:.3}) mm is outside the {:.1} x {:.1} mm bed", bed.0, bed.1));
                }
                let p = to_mils(settings, bed, (x, y));
                min = (min.0.min(p.0), min.1.min(p.1));
                max = (max.0.max(p.0), max.1.max(p.1));
                pts.push(p);
            }
            paths.push((pts, power.clamp(0.0, 100.0)));
        }
        if !paths.is_empty() {
            converted.push((layer.speed_mm_s, paths));
        }
    }
    if converted.is_empty() {
        return Err("the job is empty".into());
    }

    let outline = [(min.0, min.1), (max.0, min.1), (max.0, max.1), (min.0, max.1)];
    let mut s = State::new(settings.clone());

    // Initial rapid move to the outline start, in its own realtime file.
    let start = outline[0];
    let dx = (start.0 - 0.0).round() as i64;
    let dy = (start.1 - 0.0).round() as i64;
    if dx != 0 || dy != 0 {
        s.push("ZZZFile0;");
        s.move_commit(start.0, start.1);
        s.push("ZED;");
        s.clear();
    }

    // Draw the outline frame with the laser off.
    s.push("ZZZFile0;DW;");
    for &(x, y) in &outline {
        s.frame_mark(x, y);
    }
    s.frame_mark(outline[0].0, outline[0].1);
    s.goto(start.0, start.1);
    s.push("ZED;GZ;");
    s.clear();

    // Vector layers: rapid moves between paths, marks within paths.
    for (speed, paths) in &converted {
        let speed = speed.clamp(0.1, 1000.0);
        for (pts, power_percent) in paths {
            if pts.is_empty() {
                continue;
            }
            s.goto(pts[0].0, pts[0].1);
            let power_internal = power_percent * 10.0;
            for &(x, y) in &pts[1..] {
                s.mark_commit(1, power_internal, speed, x, y);
            }
        }
    }
    s.push("ZED;");
    // Autoplay the job file, as MeerK40t does by default.
    s.push("ZZZFile0;ZG0;ZED;");
    Ok(s.data)
}

fn point_in_bed(bed: (f64, f64), (x, y): (f64, f64)) -> Result<(), String> {
    if !(x.is_finite() && y.is_finite()) || x < -0.001 || y < -0.001 || x > bed.0 + 0.001 || y > bed.1 + 0.001 {
        return Err(format!("point ({x:.3}, {y:.3}) mm is outside the {:.1} x {:.1} mm bed", bed.0, bed.1));
    }
    Ok(())
}

/// Build a rapid move to `to` (for jog/home), starting from `from`.
pub fn build_rapid_move(settings: &Settings, bed: (f64, f64), from: (f64, f64), to: (f64, f64)) -> Result<Vec<u8>, String> {
    settings.validate()?;
    point_in_bed(bed, to)?;
    let start = to_mils(settings, bed, from);
    let target = to_mils(settings, bed, to);
    let mut s = State::new(settings.clone());
    s.last_x = start.0;
    s.last_y = start.1;
    s.push("ZZZFile0;");
    s.move_commit(target.0, target.1);
    s.push("ZED;");
    Ok(s.data)
}

/// Build a laser-off frame around `min..max`, moving from `from`.
pub fn build_frame(settings: &Settings, bed: (f64, f64), from: (f64, f64), min: (f64, f64), max: (f64, f64)) -> Result<Vec<u8>, String> {
    settings.validate()?;
    point_in_bed(bed, min)?;
    point_in_bed(bed, max)?;
    if min.0 > max.0 || min.1 > max.1 {
        return Err("frame minimum is beyond its maximum".into());
    }
    let corners_mm = [min, (max.0, min.1), max, (min.0, max.1)];
    let corners: Vec<(f64, f64)> = corners_mm.iter().map(|&p| to_mils(settings, bed, p)).collect();
    let start = to_mils(settings, bed, from);
    let mut s = State::new(settings.clone());
    s.last_x = start.0;
    s.last_y = start.1;
    s.push("ZZZFile0;");
    s.move_commit(corners[0].0, corners[0].1);
    s.push("ZED;");
    s.clear();
    s.push("ZZZFile0;DW;");
    for &(x, y) in &corners {
        s.frame_mark(x, y);
    }
    s.frame_mark(corners[0].0, corners[0].1);
    s.push("ZED;");
    Ok(s.data)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HPGL_RECT: &str = "ZZZFile0;VP100;VK100;SP2;VQ20;VJ10;VS10;PR;PU787,787;ZED;ZZZFile0;DW;VP100;VK100;SP0;DA0;VQ20;VJ10;VS10;PR;PD0,394;PD394,0;PD0,-394;PD-394,0;ZED;GZ;VP100;VK100;SP1;DA51;VS177;PR;PD0,394;PD394,0;PD0,-394;PD-394,0;ZED;ZZZFile0;ZG0;ZED;";

    #[test]
    fn rectangle_job_matches_meerk40t_fixture() {
        let layers = vec![InputLayer {
            speed_mm_s: 15.0,
            paths: vec![(
                vec![(20.0, 20.0), (30.0, 20.0), (30.0, 30.0), (20.0, 30.0), (20.0, 20.0)],
                100.0,
            )],
        }];
        let bytes = build_job(&Settings::default(), (310.0, 220.0), &layers).unwrap();
        assert_eq!(String::from_utf8(bytes).unwrap(), HPGL_RECT);
    }

    #[test]
    fn vector_and_raster_speed_mapping_matches_thresholds() {
        assert_eq!(map_vector_speed(15.0), 177);
        assert_eq!(map_vector_speed(100.0), 10);
        assert_eq!(map_vector_speed(5.0), 157);
        assert_eq!(map_vector_speed(1.0), 132);
        assert_eq!(map_vector_speed(0.5), 132);
        assert_eq!(map_raster_speed(100.0), 10);
        assert_eq!(map_raster_speed(15.0), 2);
        assert_eq!(map_raster_speed(1.0), 1);
    }

    #[test]
    fn power_scaling_uses_max_power_setting() {
        let mut settings = Settings::default();
        settings.max_power = 20.0;
        assert_eq!(map_power(&settings, 1000.0), 51);
        assert_eq!(map_power(&settings, 500.0), 26);
        assert_eq!(map_power(&settings, 0.0), 0);
        settings.max_power = 100.0;
        assert_eq!(map_power(&settings, 1000.0), 255);
    }

    #[test]
    fn out_of_bed_paths_are_rejected() {
        let layers = vec![InputLayer {
            speed_mm_s: 10.0,
            paths: vec![(vec![(10.0, 10.0), (400.0, 10.0)], 100.0)],
        }];
        assert!(build_job(&Settings::default(), (310.0, 220.0), &layers).unwrap_err().contains("outside"));
    }
}
