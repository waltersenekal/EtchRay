//! G-code generation for laser controllers: GRBL (M4 or M3), Smoothieware, Marlin and a custom dialect.

use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

/// A polyline in machine mm, with a power fraction of the layer's range (0 = laser off).
#[derive(Debug, Clone, PartialEq)]
pub struct GrblPath {
    pub points: Vec<(f64, f64)>,
    pub power: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GrblLayer {
    /// mm/s
    pub speed: f64,
    /// Percent of full power.
    pub min_power: f64,
    pub max_power: f64,
    pub air_assist: bool,
    /// How many times `paths` repeats the layer (one pass after another), so Z can step down
    /// between passes.
    pub passes: u32,
    /// Z axis: the layer's offset (positive raises the head), and how far to lower it after each
    /// pass, in mm. Only written when [`GcodeOptions::z`] is set.
    pub z_offset: f64,
    pub z_step: f64,
    /// Hold the laser on this long (ms) at the start of each burn before moving, and at its end
    /// before turning off (piercing thick material).
    pub delay_on: f64,
    pub delay_off: f64,
    pub paths: Vec<GrblPath>,
}

/// Which axis drives a rotary attachment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RotaryAxis {
    /// The rotary replaces Y (the usual wiring).
    #[default]
    Y,
    /// The rotary is a 4th (A) axis on the controller.
    A,
    /// The rotary is wired to the controller's Z output, so Z turns the object.
    Z,
}

impl RotaryAxis {
    /// The G-code word letter the rotary's position is written with.
    pub fn letter(self) -> char {
        match self {
            RotaryAxis::Y => 'Y',
            RotaryAxis::A => 'A',
            RotaryAxis::Z => 'Z',
        }
    }
}

/// How the machine's Z axis is driven.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ZAxis {
    /// Move Z only by relative amounts (G91), from wherever it was focused, and come back at the
    /// end. Otherwise Z positions are absolute, with 0 at focus.
    pub relative: bool,
    /// Positive Z moves the head down (or the bed up) on this machine.
    pub reversed: bool,
}

/// Which G-code flavour the controller speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Dialect {
    /// GRBL 1.1 laser mode with dynamic power (M4).
    #[default]
    Grbl,
    /// GRBL with constant power (M3), for controllers without M4.
    GrblM3,
    /// Smoothieware laser module: power is a 0–1 fraction on each G1.
    Smoothieware,
    /// Marlin with the laser feature: M3 S… / M5 around cuts.
    Marlin,
    /// User-defined commands.
    Custom,
    /// xTool D1 family over USB: GRBL-like, but no `$J=` jogs, no real-time `?` status and
    /// queued motion only runs after M2. See [`Dialect::grbl_like`]. Protocol behaviour follows
    /// KizamuBeam's xTool driver (GPL-3.0-or-later; see NOTICE) and OpenBurn (MIT).
    XTool,
}

impl Dialect {
    pub const ALL: [Dialect; 6] = [Dialect::Grbl, Dialect::GrblM3, Dialect::Smoothieware, Dialect::Marlin, Dialect::XTool, Dialect::Custom];

    pub fn label(self) -> &'static str {
        match self {
            Dialect::Grbl => "GRBL",
            Dialect::GrblM3 => "GRBL-M3",
            Dialect::Smoothieware => "Smoothieware",
            Dialect::Marlin => "Marlin",
            Dialect::XTool => "xTool (USB)",
            Dialect::Custom => "Custom G-code",
        }
    }

    /// The S value meaning full power, by convention.
    pub fn default_s_max(self) -> f64 {
        match self {
            Dialect::Grbl | Dialect::GrblM3 | Dialect::XTool | Dialect::Custom => 1000.0,
            Dialect::Smoothieware => 1.0,
            Dialect::Marlin => 255.0,
        }
    }

    /// GRBL 1.1 laser dialect, including `$` settings support.
    pub fn is_grbl(self) -> bool {
        matches!(self, Dialect::Grbl | Dialect::GrblM3)
    }

    /// GRBL-style protocol: character-counting flow control and real-time `!`, `~`, Ctrl-X.
    /// xTool belongs here, but does not support `$J=` or the real-time `?` status byte.
    pub fn grbl_like(self) -> bool {
        matches!(self, Dialect::Grbl | Dialect::GrblM3 | Dialect::XTool)
    }

    /// Answers the real-time `?` byte with a status report that names its state.
    pub fn has_realtime_status(self) -> bool {
        matches!(self, Dialect::Grbl | Dialect::GrblM3 | Dialect::Smoothieware)
    }

    /// xTool D1 family: poll `?` as a line only while idle; its reply has no state word.
    pub fn is_xtool(self) -> bool {
        matches!(self, Dialect::XTool)
    }
}

/// Commands for the custom dialect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomGcode {
    /// Lines sent before the job (one per line).
    pub start: String,
    /// Lines sent after the job.
    pub end: String,
    /// Turns the laser on (followed by ` S<power>`).
    pub laser_on: String,
    pub laser_off: String,
    /// Put `S<power>` on each G1 instead of using laser on/off commands around cuts.
    pub inline_power: bool,
    pub home: String,
    pub air_on: String,
    pub air_off: String,
}

impl Default for CustomGcode {
    fn default() -> Self {
        Self {
            start: "G21\nG90".into(),
            end: String::new(),
            laser_on: "M3".into(),
            laser_off: "M5".into(),
            inline_power: true,
            home: "G28".into(),
            air_on: "M8".into(),
            air_off: "M9".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GcodeOptions {
    /// The S value that means full power (`$30` on GRBL).
    pub s_max: f64,
    pub dialect: Dialect,
    pub custom: CustomGcode,
    /// The machine's own lines sent at the start and end of every job (any dialect).
    pub start_gcode: String,
    pub end_gcode: String,
    /// Air assist with M7 (mist) instead of M8 (flood).
    pub air_m7: bool,
    /// The axis the rotary drives instead of Y (Y itself when there's no rotary).
    pub rotary_axis: RotaryAxis,
    /// The machine has a Z axis to use for layer offsets and per-pass steps.
    pub z: Option<ZAxis>,
}

impl Default for GcodeOptions {
    fn default() -> Self {
        Self { s_max: 1000.0, dialect: Dialect::Grbl, custom: CustomGcode::default(), start_gcode: String::new(), end_gcode: String::new(), air_m7: false, rotary_axis: RotaryAxis::Y, z: None }
    }
}

fn gcode_lines(text: &str) -> impl Iterator<Item = String> + '_ {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from)
}

fn fmt(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

/// How the dialect turns the laser on and off.
enum PowerStyle<'a> {
    /// `S` on each G1; G0 moves with the laser off (GRBL laser mode, Smoothieware, custom inline).
    Inline,
    /// Laser-on command with S before cuts, laser-off command before travel (Marlin, custom).
    Commands { on: &'a str, off: &'a str },
}

/// Generates the program for `layers`.
/// A pause of `ms` milliseconds: G4 takes seconds on GRBL-style controllers and milliseconds on
/// Marlin and Smoothieware.
fn dwell(d: Dialect, ms: f64) -> String {
    match d {
        Dialect::Marlin | Dialect::Smoothieware => format!("G4 P{}", ms.round() as i64),
        _ => format!("G4 P{}", fmt(ms / 1000.0)),
    }
}

/// Lines that hold the laser on at power `s` for `ms`, with the head still. In GRBL's dynamic
/// power mode (M4) the laser goes off when the head stops, so it switches to constant power (M3)
/// for the pause and back to M4 after.
fn hold_on(d: Dialect, c: &CustomGcode, s: &str, ms: f64) -> Vec<String> {
    match d {
        Dialect::Grbl | Dialect::XTool => vec![format!("M3 S{s}"), dwell(d, ms), format!("M4 S{s}")],
        Dialect::GrblM3 => vec![format!("M3 S{s}"), dwell(d, ms)],
        Dialect::Custom if c.inline_power => vec![format!("{} S{s}", c.laser_on), dwell(d, ms)],
        // The laser is already on (switched on by command before the burn).
        _ => vec![dwell(d, ms)],
    }
}

/// Moves Z from `from` to `to` (mm above focus): relative (G91) or absolute.
fn z_move(out: &mut Vec<String>, axis: ZAxis, from: f64, to: f64) {
    let sign = if axis.reversed { -1.0 } else { 1.0 };
    if axis.relative {
        out.push("G91".into());
        out.push(format!("G0 Z{}", fmt(sign * (to - from))));
        out.push("G90".into());
    } else {
        out.push(format!("G0 Z{}", fmt(sign * to)));
    }
}

pub fn generate(layers: &[GrblLayer], options: &GcodeOptions) -> Vec<String> {
    let d = options.dialect;
    let c = &options.custom;
    let style = match d {
        Dialect::Marlin => PowerStyle::Commands { on: "M3", off: "M5" },
        Dialect::Custom if !c.inline_power => PowerStyle::Commands { on: &c.laser_on, off: &c.laser_off },
        _ => PowerStyle::Inline,
    };
    let (air_on, air_off) = match d {
        Dialect::Custom => (c.air_on.as_str(), c.air_off.as_str()),
        _ if options.air_m7 => ("M7", "M9"),
        _ => ("M8", "M9"),
    };
    let mut out: Vec<String> = match d {
        Dialect::Custom => gcode_lines(&c.start).collect(),
        _ => vec!["G21".into(), "G90".into()],
    };
    out.extend(gcode_lines(&options.start_gcode));
    match d {
        Dialect::Grbl | Dialect::XTool => out.push("M4 S0".into()),
        Dialect::GrblM3 => out.push("M3 S0".into()),
        Dialect::Custom if c.inline_power => out.push(format!("{} S0", c.laser_on)),
        _ => {}
    }
    let rotary_letter = options.rotary_axis.letter();
    // A rotary on Z owns the Z axis, so layers can't also step Z.
    let z_axis = options.z.filter(|_| options.rotary_axis != RotaryAxis::Z);
    let s_text = |s: f64| if d == Dialect::Smoothieware { format!("{:.3}", s) } else { format!("{}", s.round() as i64) };
    let mut feed: Option<i64> = None;
    let mut s_value: Option<String> = None;
    let mut laser_on = false;
    let mut pos: Option<(f64, f64)> = None;
    let mut air: Option<bool> = None;
    // Where Z is, relative to focus (positive = head raised).
    let mut z = 0.0;
    for layer in layers {
        if air != Some(layer.air_assist) {
            if !(air_on.is_empty() && air_off.is_empty()) {
                out.push(if layer.air_assist { air_on } else { air_off }.to_string());
            }
            air = Some(layer.air_assist);
        }
        let layer_feed = (layer.speed * 60.0).round() as i64;
        let passes = layer.passes.max(1) as usize;
        let per_pass = if layer.paths.len() % passes == 0 { (layer.paths.len() / passes).max(1) } else { layer.paths.len().max(1) };
        for (i, path) in layer.paths.iter().enumerate() {
            if let Some(axis) = z_axis
                && i % per_pass == 0
            {
                let target = layer.z_offset - layer.z_step * (i / per_pass) as f64;
                if (target - z).abs() > 1e-6 {
                    if let PowerStyle::Commands { off, .. } = style
                        && laser_on
                    {
                        out.push(off.to_string());
                        laser_on = false;
                    }
                    z_move(&mut out, axis, z, target);
                    z = target;
                }
            }
            if path.points.len() < 2 {
                continue;
            }
            let s = if path.power <= 0.0 {
                0.0
            } else {
                let pct = if path.power >= 1.0 { layer.max_power } else { layer.min_power + path.power as f64 * (layer.max_power - layer.min_power) };
                pct.clamp(0.0, 100.0) / 100.0 * options.s_max
            };
            let s = s_text(s);
            if pos != Some(path.points[0]) {
                if let PowerStyle::Commands { off, .. } = style
                    && laser_on
                {
                    out.push(off.to_string());
                    laser_on = false;
                }
                out.push(format!("G0 X{} {rotary_letter}{}", fmt(path.points[0].0), fmt(path.points[0].1)));
            }
            if let PowerStyle::Commands { on, off } = style {
                let wants_on = path.power > 0.0;
                if wants_on && (!laser_on || s_value.as_deref() != Some(s.as_str())) {
                    out.push(format!("{on} S{s}"));
                    laser_on = true;
                    s_value = Some(s.clone());
                } else if !wants_on && laser_on {
                    out.push(off.to_string());
                    laser_on = false;
                }
            }
            let burning = path.power > 0.0;
            if burning && layer.delay_on > 0.0 {
                out.extend(hold_on(d, c, &s, layer.delay_on));
                s_value = Some(s.clone());
            }
            for &(x, y) in &path.points[1..] {
                let mut line = format!("G1 X{} {rotary_letter}{}", fmt(x), fmt(y));
                if matches!(style, PowerStyle::Inline) && s_value.as_deref() != Some(s.as_str()) {
                    let _ = write!(line, " S{s}");
                    s_value = Some(s.clone());
                }
                if feed != Some(layer_feed) {
                    let _ = write!(line, " F{layer_feed}");
                    feed = Some(layer_feed);
                }
                out.push(line);
            }
            if burning && layer.delay_off > 0.0 {
                out.extend(hold_on(d, c, &s, layer.delay_off));
                s_value = Some(s.clone());
            }
            pos = Some(*path.points.last().unwrap());
        }
    }
    if let Some(axis) = z_axis
        && z.abs() > 1e-6
    {
        // Back to focus, where the job started.
        z_move(&mut out, axis, z, 0.0);
    }
    match (&style, d) {
        (PowerStyle::Commands { off, .. }, _) => out.push(off.to_string()),
        (_, Dialect::Custom) => out.push(c.laser_off.clone()),
        (_, Dialect::Smoothieware) => {}
        _ => out.push("M5".into()),
    }
    if air == Some(true) && !air_off.is_empty() {
        out.push(air_off.to_string());
    }
    out.extend(gcode_lines(&options.end_gcode));
    if d == Dialect::XTool {
        // xTool only runs the queued motion when it sees the program end.
        out.push("M2".into());
    }
    if d == Dialect::Custom {
        out.extend(gcode_lines(&c.end));
    }
    out.retain(|l| !l.is_empty());
    out
}

#[cfg(test)]
mod rotary_tests {
    use super::*;

    fn layer() -> GrblLayer {
        GrblLayer {
            speed: 10.0,
            min_power: 20.0,
            max_power: 20.0,
            air_assist: false,
            passes: 1,
            z_offset: 1.0,
            z_step: 0.5,
            delay_on: 0.0,
            delay_off: 0.0,
            paths: vec![GrblPath { points: vec![(0.0, 0.0), (10.0, 20.0)], power: 1.0 }],
        }
    }

    #[test]
    fn xtool_jobs_end_with_m2_and_use_dynamic_power() {
        let layer = layer();
        let options = GcodeOptions { dialect: Dialect::XTool, ..GcodeOptions::default() };
        let out = generate(std::slice::from_ref(&layer), &options);
        assert_eq!(&out[..3], ["G21", "G90", "M4 S0"]);
        assert_eq!(&out[out.len() - 2..], ["M5", "M2"]);
        assert!(out.iter().any(|l| l.starts_with("G1 X10 Y20")), "{out:?}");
    }

    #[test]
    fn rotary_letter_and_z_conflict() {
        let layer = layer();
        for (axis, letter) in [(RotaryAxis::Y, 'Y'), (RotaryAxis::A, 'A'), (RotaryAxis::Z, 'Z')] {
            let options = GcodeOptions {
                rotary_axis: axis,
                z: Some(ZAxis::default()),
                ..GcodeOptions::default()
            };
            let out = generate(std::slice::from_ref(&layer), &options).join("\n");
            assert!(out.contains(&format!("G1 X10 {letter}20")), "{axis:?}: {out}");
            let z_moves = out.lines().filter(|l| l.starts_with("G0 Z")).count();
            if axis == RotaryAxis::Z {
                assert_eq!(z_moves, 0, "Z moves must be suppressed: {out}");
            } else {
                assert!(z_moves > 0, "{axis:?}: {out}");
            }
        }
    }
}
