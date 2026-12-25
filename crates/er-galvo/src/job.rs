//! Galvo settings, field coordinates and marking-list encoding.

use crate::protocol::*;
use er_bsl::Field;
use serde::{Deserialize, Serialize};

/// The laser source type changes how power and frequency are sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Source {
    #[default]
    Fiber,
    Co2,
    Uv,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Fiber => "Fiber",
            Source::Co2 => "CO2 (galvo)",
            Source::Uv => "UV",
        }
    }
}

/// Which USB controller board the galvo uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GalvoBoard {
    /// Use BJJCZ/EZCad2 when present, otherwise BSL/DBK2JP.
    #[default]
    Auto,
    /// BJJCZ / EZCad2 (USB 9588:9899).
    EzCad2,
    /// BSL / SeaCAD DBK2JP (USB 04b4:1004), via CtrlBSL.
    Bsl,
}

impl GalvoBoard {
    pub const ALL: [GalvoBoard; 3] = [GalvoBoard::Auto, GalvoBoard::EzCad2, GalvoBoard::Bsl];

    pub fn label(self) -> &'static str {
        match self {
            GalvoBoard::Auto => "Auto (BJJCZ/EZCad2 or BSL/DBK2JP)",
            GalvoBoard::EzCad2 => "BJJCZ / EZCad2",
            GalvoBoard::Bsl => "BSL / SeaCAD DBK2JP (CtrlBSL)",
        }
    }
}

/// Device settings for a galvo laser. Defaults follow common EZCad2 values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GalvoSettings {
    pub board: GalvoBoard,
    pub source: Source,
    /// Width (and height) of the marking field, in mm.
    pub lens_size: f64,
    /// Per-axis scale correction in percent (100 = nominal lens field).
    pub scale: (f64, f64),
    /// Field centre offset in mm.
    pub offset: (f64, f64),
    /// Barrel/pincushion correction, 1.0 = none (GALVODISTOR).
    pub distor: (f64, f64),
    /// Horizontal/vertical ratio, 1.0 = none (GALVOHORVER).
    pub horver: (f64, f64),
    /// Trapezoid/keystone correction, 1.0 = none (GALVOTRAPEDISTOR).
    pub trapezoid: (f64, f64),
    pub flip_x: bool,
    pub flip_y: bool,
    pub swap_xy: bool,
    /// EZCad2 output port bit for the red pointer, None disables it.
    pub red_pointer_port: Option<u8>,
    /// The red pointer output is active-low on this machine.
    pub red_pointer_active_low: bool,
    /// EZCad2 input port bit for a foot pedal / start signal, None disables it.
    pub start_input_port: Option<u8>,
    /// The start input is active-low on this machine.
    pub start_input_active_low: bool,
    /// Travel (jump) speed in mm/s.
    pub jump_speed: f64,
    /// Red-light framing speed in mm/s.
    pub light_speed: f64,
    /// Delays in µs.
    pub laser_on_delay: f64,
    pub laser_off_delay: f64,
    pub polygon_delay: f64,
    pub jump_delay_long: f64,
    pub jump_delay_short: f64,
    /// Jumps longer than this (mm) use the long delay.
    pub jump_distance_long: f64,
    /// Fiber MO (master oscillator) warm-up delay, in ms.
    pub open_mo_delay: f64,
    /// Fiber MOPA pulse width in ns (0 = don't send).
    pub pulse_width: u16,
    // Board initialisation values.
    pub first_pulse_killer: u16,
    pub pwm_half_period: u16,
    pub pwm_pulse_width: u16,
    pub standby_1: u16,
    pub standby_2: u16,
    pub timing_mode: u16,
    pub delay_mode: u16,
    pub laser_mode: u16,
    pub control_mode: u16,
    pub fpk2: [u16; 4],
    pub fly_res: [u16; 4],
}

impl Default for GalvoSettings {
    fn default() -> Self {
        Self {
            board: GalvoBoard::Auto,
            source: Source::Fiber,
            lens_size: 110.0,
            scale: (100.0, 100.0),
            offset: (0.0, 0.0),
            distor: (1.0, 1.0),
            horver: (1.0, 1.0),
            trapezoid: (1.0, 1.0),
            flip_x: false,
            flip_y: true,
            swap_xy: true,
            red_pointer_port: Some(8),
            red_pointer_active_low: false,
            start_input_port: None,
            start_input_active_low: false,
            jump_speed: 2000.0,
            light_speed: 3000.0,
            laser_on_delay: 100.0,
            laser_off_delay: 100.0,
            polygon_delay: 100.0,
            jump_delay_long: 200.0,
            jump_delay_short: 8.0,
            jump_distance_long: 10.0,
            open_mo_delay: 8.0,
            pulse_width: 0,
            first_pulse_killer: 200,
            pwm_half_period: 125,
            pwm_pulse_width: 125,
            standby_1: 2000,
            standby_2: 20,
            timing_mode: 1,
            delay_mode: 1,
            laser_mode: 1,
            control_mode: 0,
            fpk2: [0xFFB, 1, 409, 100],
            fly_res: [0, 99, 1000, 25],
        }
    }
}

impl GalvoSettings {
    /// The optical field calibration as an `er-bsl` field, used for both backends so millimetre
    /// scale, offset and distortion behave the same on BJJCZ/EZCad2 and BSL boards.
    pub fn field(&self) -> Field {
        Field {
            size_mm: self.lens_size.max(1.0),
            offset_mm: self.offset,
            aspect: self.scale,
            negate: (self.flip_x, self.flip_y),
            swap_xy: self.swap_xy,
            distor: self.distor,
            horver: self.horver,
            trapezoid: self.trapezoid,
            path: None,
            created: false,
        }
    }

    /// Galvo steps per mm of calibrated (design) length.
    pub fn units_per_mm(&self) -> f64 {
        let sx = self.scale.0.max(1.0) / 100.0;
        let sy = self.scale.1.max(1.0) / 100.0;
        65535.0 / self.lens_size.max(1.0) * (sx * sy).sqrt()
    }

    /// Field mm (origin top-left of the field, Y down) to galvo units, or `None` outside the field.
    pub fn to_galvo(&self, (x, y): (f64, f64)) -> Option<(u16, u16)> {
        let half = self.lens_size / 2.0;
        self.field().to_counts(x - half, y - half, false).ok()
    }

    /// Galvo counts back to field mm (origin top-left, Y down).
    pub fn to_mm(&self, x: f64, y: f64) -> (f64, f64) {
        let half = self.lens_size / 2.0;
        let (x, y) = self.field().to_mm(x, y);
        (x + half, y + half)
    }

    /// mm/s to the board's speed units.
    pub fn speed(&self, mm_s: f64) -> u16 {
        (mm_s * self.units_per_mm() / 1000.0).abs().min(65535.0) as u16
    }

    /// Output port bit for the red pointer (0 when disabled).
    pub fn red_pointer_mask(&self) -> u16 {
        self.red_pointer_port.map_or(0, |p| 1u16 << p.min(15))
    }

    /// Port bits that turn the red pointer off.
    pub fn red_pointer_off_bits(&self) -> u16 {
        if self.red_pointer_active_low { self.red_pointer_mask() } else { 0 }
    }

    /// Port bits that turn the red pointer on.
    pub fn red_pointer_on_bits(&self) -> u16 {
        if self.red_pointer_active_low { 0 } else { self.red_pointer_mask() }
    }
}

/// A layer's marking parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkSettings {
    /// mm/s
    pub speed: f64,
    /// Percent.
    pub power: f64,
    /// Pulse frequency, kHz.
    pub frequency: f64,
}

/// A layer to mark: settings and polylines in field mm (laser off along paths with `laser == false`).
#[derive(Debug, Clone, PartialEq)]
pub struct GalvoLayer {
    pub settings: MarkSettings,
    pub paths: Vec<(Vec<(f64, f64)>, bool)>,
}

/// Commands that set a layer's speed, power, frequency and delays.
fn layer_settings(s: &GalvoSettings, m: &MarkSettings, out: &mut Vec<Command>) {
    let f = m.frequency.max(1.0);
    match s.source {
        Source::Fiber => {
            out.push(command(LIST_QSWITCH_PERIOD, &[((20000.0 / f).round() as u32 & 0xFFFF) as u16]));
            out.push(command(LIST_MARK_CURRENT, &[(m.power.clamp(0.0, 100.0) * 4095.0 / 100.0).round() as u16]));
            if s.pulse_width > 0 {
                out.push(command(LIST_FIBER_YLPM_PULSE_WIDTH, &[s.pulse_width]));
            }
        }
        Source::Co2 | Source::Uv => {
            out.push(command(LIST_MARK_FREQ, &[((10000.0 / f).round() as u32 & 0xFFFF) as u16]));
            out.push(command(LIST_MARK_POWER_RATIO, &[(200.0 * m.power.clamp(0.0, 100.0) / f).round().min(65535.0) as u16]));
        }
    }
    out.push(command(LIST_MARK_SPEED, &[s.speed(m.speed)]));
    out.push(command(LIST_LASER_ON_DELAY, &signed_delay(s.laser_on_delay)));
    out.push(command(LIST_LASER_OFF_DELAY, &signed_delay(s.laser_off_delay)));
    out.push(command(LIST_POLYGON_DELAY, &[(s.polygon_delay / 10.0).clamp(0.0, 65535.0) as u16]));
}

/// Tracks the current point and emits jumps/marks with distances and jump delays.
struct Pen<'a> {
    s: &'a GalvoSettings,
    at: Option<(u16, u16)>,
    jump_delay: Option<u16>,
    skipped: usize,
}

impl Pen<'_> {
    fn distance(&self, to: (u16, u16)) -> f64 {
        self.at.map(|(x, y)| ((to.0 as f64 - x as f64).powi(2) + (to.1 as f64 - y as f64).powi(2)).sqrt()).unwrap_or(65535.0)
    }

    fn jump(&mut self, p: (f64, f64), out: &mut Vec<Command>) {
        let Some(g) = self.s.to_galvo(p) else {
            self.skipped += 1;
            return;
        };
        if self.at == Some(g) {
            return;
        }
        let d = self.distance(g);
        let long = d > self.s.jump_distance_long * self.s.units_per_mm();
        let delay = (if long { self.s.jump_delay_long } else { self.s.jump_delay_short }).round().clamp(0.0, 65535.0) as u16;
        if self.jump_delay != Some(delay) {
            out.push(command(LIST_JUMP_DELAY, &[delay, 0]));
            self.jump_delay = Some(delay);
        }
        out.push(command(LIST_JUMP_TO, &[g.0, g.1, 0, d.min(65535.0) as u16]));
        self.at = Some(g);
    }

    fn mark(&mut self, p: (f64, f64), out: &mut Vec<Command>) {
        let Some(g) = self.s.to_galvo(p) else {
            self.skipped += 1;
            return;
        };
        if self.at == Some(g) {
            return;
        }
        let d = self.distance(g);
        out.push(command(LIST_MARK_TO, &[g.0, g.1, 0, d.min(65535.0) as u16]));
        self.at = Some(g);
    }
}

/// The program-mode list for a job: ready, (fiber MO delay), port, jump speed, then each layer.
/// Returns the commands and how many points fell outside the field (and were left out).
pub fn encode_job(s: &GalvoSettings, port_bits: u16, layers: &[GalvoLayer]) -> (Vec<Command>, usize) {
    let mut out = vec![command(LIST_READY_MARK, &[])];
    if s.source == Source::Fiber {
        out.push(command(LIST_DELAY_TIME, &[(s.open_mo_delay * 100.0).round().clamp(0.0, 65535.0) as u16]));
    }
    out.push(command(LIST_WRITE_PORT, &[port_bits]));
    out.push(command(LIST_JUMP_SPEED, &[s.speed(s.jump_speed)]));
    let mut pen = Pen { s, at: None, jump_delay: None, skipped: 0 };
    for layer in layers {
        layer_settings(s, &layer.settings, &mut out);
        for (points, laser) in layer.paths.iter().filter(|(p, _)| p.len() >= 2) {
            pen.jump(points[0], &mut out);
            for &p in &points[1..] {
                if *laser {
                    pen.mark(p, &mut out);
                } else {
                    pen.jump(p, &mut out);
                }
            }
        }
    }
    out.push(command(LIST_END_OF_LIST, &[]));
    (out, pen.skipped)
}

/// A red-light list tracing `outline` (field mm) `loops` times.
pub fn encode_light(s: &GalvoSettings, port_bits: u16, outline: &[(f64, f64)], loops: usize) -> Vec<Command> {
    let mut out = vec![command(LIST_READY_MARK, &[]), command(LIST_WRITE_PORT, &[port_bits]), command(LIST_JUMP_SPEED, &[s.speed(s.light_speed)])];
    let mut pen = Pen { s, at: None, jump_delay: None, skipped: 0 };
    for _ in 0..loops {
        for &p in outline {
            pen.jump(p, &mut out);
        }
    }
    out.push(command(LIST_END_OF_LIST, &[]));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_calibration_matches_the_original_mapping() {
        let s = GalvoSettings::default();
        let (gx, gy) = s.to_galvo((10.0, 20.0)).unwrap();
        assert!((gx as i32 - 53620).abs() <= 1, "x was {gx}");
        assert!((gy as i32 - 5959).abs() <= 1, "y was {gy}");
    }

    #[test]
    fn scale_corrects_a_measured_square() {
        let mut s = GalvoSettings { lens_size: 110.0, flip_x: false, flip_y: false, swap_xy: false, ..GalvoSettings::default() };
        let span = |s: &GalvoSettings| {
            let a = s.to_galvo((45.0, 55.0)).unwrap();
            let b = s.to_galvo((65.0, 55.0)).unwrap();
            (b.0 as f64 - a.0 as f64).abs()
        };
        let nominal = span(&s);
        let k = 20.0 / 21.7 * 100.0;
        s.scale = (k, k);
        let corrected = span(&s);
        assert!((corrected / nominal - 20.0 / 21.7).abs() < 0.001, "ratio was {}", corrected / nominal);
        let (x, _) = s.to_mm(s.to_galvo((65.0, 55.0)).unwrap().0 as f64, s.to_galvo((65.0, 55.0)).unwrap().1 as f64);
        assert!((x - 65.0).abs() < 0.01, "x round trip was {x}");
    }

    #[test]
    fn red_pointer_port_and_polarity_bits() {
        let mut s = GalvoSettings::default();
        assert_eq!(s.red_pointer_mask(), 0x0100);
        assert_eq!((s.red_pointer_on_bits(), s.red_pointer_off_bits()), (0x0100, 0));
        s.red_pointer_port = Some(4);
        assert_eq!((s.red_pointer_on_bits(), s.red_pointer_off_bits()), (0x0010, 0));
        s.red_pointer_active_low = true;
        assert_eq!((s.red_pointer_on_bits(), s.red_pointer_off_bits()), (0, 0x0010));
        s.red_pointer_port = None;
        assert_eq!((s.red_pointer_mask(), s.red_pointer_off_bits()), (0, 0));
    }
}
