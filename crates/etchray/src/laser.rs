//! Laser control: the Laser panel, Move and Console tabs, the Devices window, and job submission.

use crate::tips::Tip;
use crate::device::{Device, DeviceCmd, MachineLayer, RuidaTarget};
use crate::device_wizard::{self, Finder, FinderOutcome, Wizard, WizardOutcome};
use crate::units::{Speed, SpeedUnit, Units};
use er_doc::Layer;
use er_galvo::{GalvoBoard, GalvoSettings, Source};
use er_geom::Point;
use er_grbl::{CustomGcode, Dialect, GcodeOptions, RotaryAxis};
use er_job::{BuildOptions, Job, JobLayer, JobPath, MachineConfig, OriginCorner};
use er_ruida::RuidaModel;
use eframe::egui::{self, Color32};
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

/// Controller families. G-code covers GRBL, Marlin, Smoothieware and custom dialects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ControllerKind {
    #[default]
    Ruida,
    /// Serialised as "Grbl" for settings saved by earlier versions.
    Grbl,
    Galvo,
    /// K40/Lihuiyu M2 Nano board (LHYMICRO-GL over USB).
    K40,
    /// Moshiboard MS10105 V4.XX controller (CH341 USB).
    Moshi,
    /// NewlyDraw / Newly controller (USB 0471:0999).
    Newly,
    /// LaserPecker 2, which has its own USB protocol (other LaserPecker models speak G-code).
    Lp2,
}

impl ControllerKind {
    pub const ALL: [ControllerKind; 7] = [ControllerKind::Ruida, ControllerKind::Grbl, ControllerKind::Galvo, ControllerKind::K40, ControllerKind::Moshi, ControllerKind::Newly, ControllerKind::Lp2];

    pub fn label(self) -> &'static str {
        match self {
            ControllerKind::Ruida => "Ruida (DSP)",
            ControllerKind::Grbl => "G-code (GRBL, xTool, Marlin, Smoothieware…)",
            ControllerKind::Galvo => "Galvo (BJJCZ / EZCad2 board)",
            ControllerKind::K40 => "K40 / Lihuiyu M2/M3 Nano",
            ControllerKind::Moshi => "Moshiboard (MS10105)",
            ControllerKind::Newly => "NewlyDraw / Newly",
            ControllerKind::Lp2 => "LaserPecker 2",
        }
    }

    /// The usual origin corner for machines with this controller.
    pub fn default_origin(self) -> OriginCorner {
        match self {
            ControllerKind::Ruida => OriginCorner::TopRight,
            ControllerKind::Grbl => OriginCorner::BottomLeft,
            ControllerKind::Galvo | ControllerKind::K40 | ControllerKind::Moshi | ControllerKind::Newly | ControllerKind::Lp2 => OriginCorner::TopLeft,
        }
    }

    /// The usual speed unit: per minute for G-code machines (their feed rates are per minute),
    /// per second for the rest.
    pub fn default_speed_unit(self) -> SpeedUnit {
        match self {
            ControllerKind::Grbl => SpeedUnit::PerMinute,
            ControllerKind::Ruida | ControllerKind::Galvo | ControllerKind::K40 | ControllerKind::Moshi | ControllerKind::Newly | ControllerKind::Lp2 => SpeedUnit::PerSecond,
        }
    }
}

/// How fill line spacing is chosen for the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FillSpacing {
    /// Each layer's own interval, in mm.
    #[default]
    Interval,
    /// From the laser spot and a percentage overlap: spacing = spot × (1 − overlap).
    Overlap,
}

impl FillSpacing {
    pub const ALL: [FillSpacing; 2] = [FillSpacing::Interval, FillSpacing::Overlap];

    pub fn label(self) -> &'static str {
        match self {
            FillSpacing::Interval => "Interval",
            FillSpacing::Overlap => "Overlap",
        }
    }
}

/// Machine settings, remembered between runs.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LaserSettings {
    pub controller: ControllerKind,
    pub ruida_model: RuidaModel,
    /// Connect to the Ruida over USB (its serial port) instead of Ethernet.
    pub ruida_usb: bool,
    /// Ruida: the machine has a Z axis (usually a table that moves up and down).
    pub ruida_z: bool,
    /// Ruida: the machine has a U axis (a 4th axis).
    pub ruida_u: bool,
    /// How far each Z jog button moves the laser (G-code machines), mm.
    pub z_jog_step: f64,
    pub ip: String,
    pub serial_port: String,
    pub baud: u32,
    /// G-code controller reached at `ip`:`tcp_port` over TCP instead of a serial port.
    #[serde(default)]
    pub network: bool,
    /// TCP port for a network G-code controller.
    #[serde(default = "default_tcp_port")]
    pub tcp_port: u16,
    /// G-code: the S value for full power (`$30` on GRBL).
    pub s_max: f64,
    pub dialect: Dialect,
    pub custom_gcode: CustomGcode,
    pub galvo: GalvoSettings,
    /// Moshiboard orientation and travel speed.
    pub moshi: er_moshi::Settings,
    /// NewlyDraw power, PWM, current and orientation settings.
    pub newly: er_newly::Settings,
    /// K40 M3 Nano board/hardware-PWM options.
    #[serde(default)]
    pub k40_m3: bool,
    #[serde(default)]
    pub k40_pwm: bool,
    #[serde(default = "default_k40_power_scale")]
    pub k40_power_scale: f64,
    /// The LaserPecker 2's own settings, written to it when connecting.
    pub lp2: er_lp2::Settings,
    pub origin: OriginCorner,
    /// Rapid speed in mm/s, for time estimates, jogging and framing.
    pub rapid_speed: f64,
    pub jog_step: f64,
    pub cut_selected: bool,
    /// Power (%) used by "Frame with laser on" (outline traced at low power).
    pub frame_power: f64,
    /// Work area in mm (new designs use it; a Ruida or galvo reports its own on connect).
    pub bed: (f64, f64),
    /// How wide the focused laser spot is, in mm. Used to draw fills at their real line width.
    /// GRBL doesn't report a dot size (there is no `$` setting for it), so this is entered by hand;
    /// check the lens/diode spec. TODO(ux): try to read it from controllers that do report it.
    pub spot_size: f64,
    /// Bidirectional scanning offset in mm: shifts each fill/image scan line along its travel
    /// direction to compensate for scan lag. Lines and offset fills are not changed.
    #[serde(default)]
    pub scan_offset: f64,
    /// Bidirectional scanning offset by speed (mm/s); used when enabled.
    #[serde(default)]
    pub scan_offsets: er_job::ScanOffset,
    /// How fill line spacing is chosen: each layer's interval, or the spot size and overlap.
    pub fill_spacing: FillSpacing,
    /// Overlap between fill lines, percent (used with [`FillSpacing::Overlap`]): 25 % means each
    /// line covers a quarter of the one before, so the spacing is 75 % of the spot.
    pub fill_overlap: f64,
    /// G-code: lines sent at the start and end of every job.
    pub start_gcode: String,
    pub end_gcode: String,
    /// G-code: air assist with M7 instead of M8.
    pub air_m7: bool,
    /// FluidNC web interface host for uploading jobs (empty = the network IP).
    #[serde(default)]
    pub fluid_host: String,
    /// FluidNC web interface HTTP port.
    #[serde(default = "default_fluid_port")]
    pub fluid_http_port: u16,
    /// FluidNC storage for uploaded jobs.
    #[serde(default)]
    pub fluid_storage: er_grbl::fluid::Storage,
    /// File name used when uploading a job to FluidNC.
    #[serde(default = "default_fluid_file")]
    pub fluid_file: String,
    /// G-code: raise DTR when opening the port (resets Arduino-style boards).
    pub dtr: bool,
    /// G-code: the machine has a Z axis, used for each layer's Z offset and step per pass.
    pub z_axis: bool,
    /// Z axis: positive Z moves the head down (or the bed up).
    pub z_reversed: bool,
    /// Z axis: move Z only relative to where it was focused (and come back), rather than to
    /// absolute positions with 0 at focus.
    pub z_relative: bool,
    /// Home the machine as soon as it connects.
    pub home_on_connect: bool,
    /// One-click command buttons (G-code machines).
    pub macros: Vec<Macro>,
    pub rotary: Rotary,
    /// Where jobs run: where they sit on the bed, or relative to the head or a saved origin.
    pub start_from: StartFrom,
    /// Which point of the job goes to the head / user origin (0..9, row by row from top-left).
    pub job_origin: usize,
    /// The saved user origin, in machine mm.
    pub user_origin: Option<(f64, f64)>,
    /// How speeds are shown for this machine (stored in mm/s regardless).
    pub speed_unit: SpeedUnit,
}

impl LaserSettings {
    /// A fixed marking field (mm), for machines whose work area is set by the machine: the
    /// LaserPecker 2's, which grows along Y with its roller.
    pub fn fixed_field(&self) -> Option<(f64, f64)> {
        (self.controller == ControllerKind::Lp2).then(|| self.lp2.field())
    }

    /// The fill line spacing (mm) when the machine sets it from the spot size and overlap;
    /// `None` when each layer uses its own interval.
    pub fn fill_interval(&self) -> Option<f64> {
        (self.fill_spacing == FillSpacing::Overlap).then(|| {
            let overlap = self.fill_overlap.clamp(0.0, 99.0) / 100.0;
            (self.spot_size.max(0.01) * (1.0 - overlap)).max(0.01)
        })
    }
}

/// Where a job is placed on the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StartFrom {
    /// Exactly where it sits on the bed in the design.
    #[default]
    Absolute,
    /// With its job origin point at the laser head's current position.
    CurrentPosition,
    /// With its job origin point at the saved user origin.
    UserOrigin,
}

impl StartFrom {
    pub const ALL: [StartFrom; 3] = [StartFrom::Absolute, StartFrom::CurrentPosition, StartFrom::UserOrigin];

    pub fn label(self) -> &'static str {
        match self {
            StartFrom::Absolute => "Absolute Coords",
            StartFrom::CurrentPosition => "Current Position",
            StartFrom::UserOrigin => "User Origin",
        }
    }
}

/// The LaserPecker 2's own settings, as rows of a two-column grid.
fn lp2_settings_rows(ui: &mut egui::Ui, s: &mut er_lp2::Settings) {
    ui.label("Electric roller").tip("The Versatile Electric Roller accessory: off engraves a flat surface");
    let mut roller = s.roller();
    if ui.checkbox(&mut roller, "").tip("The Versatile Electric Roller accessory: off engraves a flat surface").changed() {
        s.set_roller(roller);
    }
    ui.end_row();
    if s.roller() {
        ui.label("Roller mode");
        egui::ComboBox::from_id_salt("lp2-roller-mode").selected_text(s.mode.label()).show_ui(ui, |ui| {
            for m in er_lp2::WorkMode::ROLLER {
                if ui.selectable_label(s.mode == m, m.label()).clicked() {
                    s.set_roller_mode(m);
                }
            }
        });
        ui.end_row();
    }
    ui.label("Preview light power").tip("How bright the Frame preview is. 1 is the LaserPecker app's own; higher is easier to see but can mark some materials.");
    ui.add(egui::DragValue::new(&mut s.preview_power).range(1..=10));
    ui.end_row();
    let rows: [(&str, &str, &mut bool); 5] = [
        ("Path optimization", "Order line work for a quicker job", &mut s.path_optimization),
        ("Beep", "Beep when work starts and ends", &mut s.beep),
        ("Reverse direction", "Engrave in reverse, for handheld work", &mut s.reverse_direction),
        ("Touch buttons", "The preview and stop buttons on the laser unit", &mut s.touch_buttons),
        ("Batch engraving button", "The batch engraving button accessory", &mut s.batch_button),
    ];
    for (label, about, value) in rows {
        ui.label(label).tip(about);
        ui.checkbox(value, "").tip(about);
        ui.end_row();
    }
    ui.label("Free mode").tip("Lets the laser fire without its protective cover");
    let mut free = s.free_mode;
    if ui.checkbox(&mut free, "").tip("Lets the laser fire without its protective cover").changed() {
        // Turning it off is immediate; turning it on asks first.
        s.free_mode = free
            && rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Warning)
                .set_title("Free mode")
                .set_description(
                    "Free mode lets the LaserPecker 2 fire without its protective cover in place.\n\nThe beam can permanently damage eyes and skin and can start fires. Wear safety glasses rated for the laser's wavelength, keep people and pets away, and never leave it running unattended.\n\nTurn free mode on?",
                )
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                == rfd::MessageDialogResult::Yes;
    }
    ui.end_row();
}

/// A compact 3 × 3 picker for an origin point (0..9, row by row from the top-left).
fn origin_picker(ui: &mut egui::Ui, value: &mut usize, enabled: bool) {
    const CELL: f32 = 11.0;
    const GAP: f32 = 4.0;
    let side = 3.0 * CELL + 2.0 * GAP;
    let (block, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
    let ink = if enabled { ui.visuals().strong_text_color() } else { ui.visuals().weak_text_color() };
    for i in 0..9 {
        let (row, col) = ((i / 3) as f32, (i % 3) as f32);
        let cell = egui::Rect::from_min_size(block.min + egui::vec2(col * (CELL + GAP), row * (CELL + GAP)), egui::vec2(CELL, CELL));
        let r = ui.interact(cell, ui.scope_id().with(("job-origin", i)), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
        if i == *value {
            let fill = if enabled { ui.visuals().selection.stroke.color } else { ink };
            ui.painter().circle_filled(cell.center(), 4.0, fill);
        } else {
            let stroke = if r.hovered() && enabled { ink } else { ink.gamma_multiply(0.6) };
            ui.painter().circle_stroke(cell.center(), 3.5, egui::Stroke::new(1.0, stroke));
        }
        if r.tip("The point of the job that goes to the head or user origin").clicked() {
            *value = i;
        }
    }
}

/// The point of `bounds` picked by a 3 × 3 origin index (row by row from the top-left).
fn origin_point(min: Point, max: Point, index: usize) -> Point {
    let f = [0.0, 0.5, 1.0];
    Point::new(min.x + (max.x - min.x) * f[index % 3], min.y + (max.y - min.y) * f[(index / 3).min(2)])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RotaryKind {
    /// The object sits on driven rollers.
    #[default]
    Roller,
    /// The object is clamped in a chuck that turns it.
    Chuck,
}

/// Which way the rotary attachment is laid out on the bed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RotaryFacing {
    /// The cylinder lies left to right (its length is the X dimension).
    #[default]
    Horizontal,
    /// The cylinder lies front to back (its length is the Y dimension).
    Vertical,
}

impl RotaryFacing {
    pub const ALL: [RotaryFacing; 2] = [RotaryFacing::Horizontal, RotaryFacing::Vertical];

    pub fn label(self) -> &'static str {
        match self {
            RotaryFacing::Horizontal => "Horizontal",
            RotaryFacing::Vertical => "Vertical",
        }
    }
}

/// The two ways a rotary attachment can be placed for each facing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RotaryOrientation {
    #[default]
    Forward,
    Reverse,
}


/// A rotary attachment in place of the Y axis (or on a 4th "A" axis or the Z output).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(from = "RotarySaved")]
pub struct Rotary {
    pub enabled: bool,
    pub kind: RotaryKind,
    /// How far the controller moves "Y" for one full turn of the rotary (mm). Calibrate with "Rotate once".
    pub travel_per_rotation: f64,
    /// Diameter of the driven roller (roller type), mm.
    pub roller_diameter: f64,
    /// Diameter of the object (chuck type), mm.
    pub object_diameter: f64,
    /// Which axis the rotary is wired to.
    pub axis: RotaryAxis,
    /// Workpiece length along the rotary axis (mm), used for the work area preview.
    pub workpiece_height: f64,
    /// Which way the rotary attachment is set up on the bed.
    pub facing: RotaryFacing,
    /// Which of the two orientations for this facing is used.
    pub orientation: RotaryOrientation,
}

impl Default for Rotary {
    fn default() -> Self {
        Self {
            enabled: false,
            kind: RotaryKind::Roller,
            travel_per_rotation: 100.0,
            roller_diameter: 30.0,
            object_diameter: 80.0,
            axis: RotaryAxis::Y,
            workpiece_height: 100.0,
            facing: RotaryFacing::Horizontal,
            orientation: RotaryOrientation::Forward,
        }
    }
}

/// How a rotary was saved. Earlier versions stored only `a_axis`, so that choice is carried over
/// into `axis`. Fields are plain types rather than `Option`s because RON (which the app uses for
/// its saved settings) wants `Some(…)` for optional fields, which old settings don't have.
#[derive(Deserialize)]
#[serde(default)]
struct RotarySaved {
    enabled: bool,
    kind: RotaryKind,
    travel_per_rotation: f64,
    roller_diameter: f64,
    object_diameter: f64,
    axis: RotaryAxis,
    /// Old settings: true meant the rotary was on the A axis.
    a_axis: bool,
    workpiece_height: f64,
    facing: RotaryFacing,
    orientation: RotaryOrientation,
}

impl Default for RotarySaved {
    fn default() -> Self {
        let r = Rotary::default();
        Self {
            enabled: r.enabled,
            kind: r.kind,
            travel_per_rotation: r.travel_per_rotation,
            roller_diameter: r.roller_diameter,
            object_diameter: r.object_diameter,
            axis: r.axis,
            a_axis: false,
            workpiece_height: r.workpiece_height,
            facing: r.facing,
            orientation: r.orientation,
        }
    }
}

impl From<RotarySaved> for Rotary {
    fn from(s: RotarySaved) -> Self {
        // Old settings have no `axis`, so an A-axis choice from them shows up in `a_axis`.
        let axis = if s.axis == RotaryAxis::Y && s.a_axis { RotaryAxis::A } else { s.axis };
        Self {
            enabled: s.enabled,
            kind: s.kind,
            travel_per_rotation: s.travel_per_rotation,
            roller_diameter: s.roller_diameter,
            object_diameter: s.object_diameter,
            axis,
            workpiece_height: s.workpiece_height,
            facing: s.facing,
            orientation: s.orientation,
        }
    }
}

impl Rotary {
    /// Surface length of one turn (mm): the roller's circumference for rollers, the object's for chucks.
    pub fn surface_per_turn(&self) -> f64 {
        std::f64::consts::PI * match self.kind {
            RotaryKind::Roller => self.roller_diameter,
            RotaryKind::Chuck => self.object_diameter,
        }
    }

    /// Machine "Y" mm per design mm around the object.
    pub fn scale(&self) -> f64 {
        self.travel_per_rotation / self.surface_per_turn().max(0.01)
    }

    /// The unwrapped workpiece size on screen: (width, height) in mm.
    /// Horizontal puts the workpiece height along X and the circumference along Y; vertical swaps them.
    pub fn workarea(&self) -> (f64, f64) {
        let circumference = std::f64::consts::PI * self.object_diameter.max(0.1);
        let height = self.workpiece_height.max(0.1);
        match self.facing {
            RotaryFacing::Horizontal => (height, circumference),
            RotaryFacing::Vertical => (circumference, height),
        }
    }

    /// The work area settings saved with a project. Height is only included while rotary is enabled.
    pub fn to_project(self) -> er_doc::ProjectRotary {
        er_doc::ProjectRotary {
            enabled: self.enabled,
            circumference: std::f64::consts::PI * self.object_diameter,
            height: self.enabled.then_some(self.workpiece_height),
            direction: match self.facing {
                RotaryFacing::Horizontal => er_doc::RotaryDirection::Horizontal,
                RotaryFacing::Vertical => er_doc::RotaryDirection::Vertical,
            },
            orientation: match self.orientation {
                RotaryOrientation::Forward => er_doc::RotaryOrientation::Forward,
                RotaryOrientation::Reverse => er_doc::RotaryOrientation::Reverse,
            },
        }
    }

    /// Applies the work area settings from an opened project. The saved height is applied only when
    /// the project was saved with rotary enabled (and so carries one).
    pub fn apply_project(&mut self, project: &er_doc::ProjectRotary) {
        self.enabled = project.enabled;
        self.object_diameter = (project.circumference / std::f64::consts::PI).clamp(1.0, 1000.0);
        self.facing = match project.direction {
            er_doc::RotaryDirection::Horizontal => RotaryFacing::Horizontal,
            er_doc::RotaryDirection::Vertical => RotaryFacing::Vertical,
        };
        self.orientation = match project.orientation {
            er_doc::RotaryOrientation::Forward => RotaryOrientation::Forward,
            er_doc::RotaryOrientation::Reverse => RotaryOrientation::Reverse,
        };
        if let Some(height) = project.height {
            self.workpiece_height = height.clamp(1.0, 5000.0);
        }
    }
}

/// The chuck's circumference (mm) as Rotary Setup shows it, for an object `diameter` mm across.
fn circumference_text(diameter: f64) -> String {
    format!("{:.1}", diameter * std::f64::consts::PI)
}

/// The object diameter a circumference typed into Rotary Setup implies, e.g. "251.3" → 79.99 mm.
/// Whitespace is ignored and the typographic minus sign is accepted, as for the other fields.
fn circumference_to_diameter(text: &str) -> Option<f64> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).map(|c| if c == '−' { '-' } else { c }).collect();
    text.parse::<f64>().ok().map(|circumference| circumference / std::f64::consts::PI)
}

/// A labelled button that sends G-code lines to the machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Macro {
    pub label: String,
    pub gcode: String,
}

/// A named machine in the device list.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceProfile {
    pub name: String,
    pub settings: LaserSettings,
}

/// The device list as saved between runs.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DeviceStore {
    pub profiles: Vec<DeviceProfile>,
    pub active: usize,
}

/// EtchRay's own device file (`.erdev`): one or more machines exactly as EtchRay keeps them,
/// as JSON, for moving machines between computers or keeping a backup.
pub const DEVICE_EXTENSION: &str = "erdev";
/// BurnCraft's extension for the same format, still opened on import so old files keep working.
pub const LEGACY_DEVICE_EXTENSION: &str = "bcdev";
const DEVICE_FORMAT: &str = "EtchRay device file";

#[derive(Serialize, Deserialize)]
struct DeviceFile {
    format: String,
    version: u32,
    /// The EtchRay version that wrote it.
    written_by: String,
    devices: Vec<DeviceProfile>,
}

/// A device file holding `profiles`.
pub fn device_file(profiles: &[DeviceProfile]) -> String {
    let file = DeviceFile { format: DEVICE_FORMAT.into(), version: 1, written_by: format!("EtchRay {}", env!("CARGO_PKG_VERSION")), devices: profiles.to_vec() };
    serde_json::to_string_pretty(&file).expect("device profiles serialize")
}

/// Machines from a device file: EtchRay's `.erdev` (or the older `.bcdev`), a LightBurn `.lbdev`, or a LightBurn
/// `.lbzip` bundle (every device file inside). Returns the machines and notes about any that
/// couldn't be used.
pub fn devices_from_file(file_name: &str, bytes: &[u8]) -> Result<(Vec<DeviceProfile>, Vec<String>), String> {
    let ext = std::path::Path::new(file_name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let is_zip = bytes.starts_with(b"PK");
    let mut problems = Vec::new();
    let mut from_lightburn = |data: &[u8], out: &mut Vec<DeviceProfile>| -> Result<(), String> {
        for d in er_io::lbdev::parse(data)? {
            match DeviceProfile::from_lbdev(&d) {
                Ok(p) => out.push(p),
                Err(e) => problems.push(e),
            }
        }
        Ok(())
    };
    let mut devices = Vec::new();
    if ext == er_io::lbzip::EXTENSION || is_zip {
        for (_, data) in er_io::lbzip::device_files(bytes)? {
            from_lightburn(&data, &mut devices)?;
        }
    } else if ext == DEVICE_EXTENSION || ext == LEGACY_DEVICE_EXTENSION || (ext != er_io::lbdev::EXTENSION && serde_json::from_slice::<DeviceFile>(bytes).is_ok()) {
        let file: DeviceFile = serde_json::from_slice(bytes).map_err(|e| format!("not a EtchRay device file: {e}"))?;
        if file.format != DEVICE_FORMAT {
            return Err("not a EtchRay device file".into());
        }
        devices = file.devices;
    } else {
        from_lightburn(bytes, &mut devices)?;
    }
    Ok((devices, problems))
}

impl DeviceProfile {
    /// Converts a LightBurn device-file entry.
    pub fn from_lbdev(d: &er_io::lbdev::LbDevice) -> Result<Self, String> {
        let mut s = LaserSettings::default();
        let driver = d.driver.to_ascii_lowercase();
        let unsupported = || format!("\"{}\" uses LightBurn's {} driver, which EtchRay doesn't support", d.name, d.driver);
        if driver.contains("ruida") {
            s.controller = ControllerKind::Ruida;
            // Network connections are called "Ethernet" in older files and "UDP" in newer ones.
            let network = ["ethernet", "udp", "tcp", "network"].iter().any(|n| d.connection.eq_ignore_ascii_case(n));
            s.ruida_usb = !network && d.address.is_none();
            if let Some(ip) = &d.address {
                s.ip = ip.clone();
            }
        } else if driver.contains("ezcad") || driver.contains("galvo") {
            s.controller = ControllerKind::Galvo;
            if d.width > 0.0 {
                s.galvo.lens_size = d.width;
            }
        } else {
            s.controller = ControllerKind::Grbl;
            let display = d.name.to_ascii_lowercase();
            s.dialect = if driver.contains("xtool") || display.contains("xtool") {
                Dialect::XTool
            } else if driver.contains("grbl-m3") {
                Dialect::GrblM3
            } else if driver.starts_with("grbl") {
                Dialect::Grbl
            } else if driver.contains("smoothie") {
                Dialect::Smoothieware
            } else if driver.contains("marlin") {
                Dialect::Marlin
            } else if driver.contains("gcode") || driver.contains("custom") {
                Dialect::Custom
            } else {
                return Err(unsupported());
            };
            s.s_max = d.s_max.unwrap_or(s.dialect.default_s_max());
        }
        if d.width > 0.0 && d.height > 0.0 {
            s.bed = (d.width, d.height);
        }
        // LightBurn's mirror flags pick the origin corner.
        s.origin = match (d.mirror_x, d.mirror_y) {
            (false, false) => OriginCorner::BottomLeft,
            (false, true) => OriginCorner::TopLeft,
            (true, false) => OriginCorner::BottomRight,
            (true, true) => OriginCorner::TopRight,
        };
        s.serial_port = d.port.clone().unwrap_or_default();
        s.baud = d.baud.unwrap_or(s.baud);
        s.start_gcode = d.start_gcode.clone();
        s.end_gcode = d.end_gcode.clone();
        s.air_m7 = d.air_m7;
        s.dtr = d.dtr.unwrap_or(true);
        s.home_on_connect = d.home_on_startup;
        s.speed_unit = s.controller.default_speed_unit();
        s.macros = d.macros.iter().map(|(label, gcode)| Macro { label: label.clone(), gcode: gcode.clone() }).collect();
        if !d.scan_offsets.is_empty() {
            // LightBurn imports scanning offsets switched off, like the LightBurn setting itself.
            s.scan_offsets = er_job::ScanOffset {
                enabled: false,
                rows: d.scan_offsets.iter().map(|&(speed, offset)| er_job::ScanOffsetRow { speed, offset }).collect(),
            };
        }
        Ok(Self { name: d.name.clone(), settings: s })
    }
}

fn default_tcp_port() -> u16 {
    23
}

fn default_fluid_port() -> u16 {
    80
}

fn default_fluid_file() -> String {
    "etchray.gcode".into()
}

fn default_k40_power_scale() -> f64 {
    30.0
}

impl Default for LaserSettings {
    fn default() -> Self {
        Self {
            controller: ControllerKind::Ruida,
            ruida_model: RuidaModel::default(),
            ruida_usb: false,
            ruida_z: false,
            ruida_u: false,
            z_jog_step: 1.0,
            ip: "192.168.1.100".into(),
            serial_port: String::new(),
            baud: 115_200,
            network: false,
            tcp_port: default_tcp_port(),
            s_max: 1000.0,
            dialect: Dialect::Grbl,
            custom_gcode: CustomGcode::default(),
            galvo: GalvoSettings::default(),
            moshi: er_moshi::Settings::default(),
            newly: er_newly::Settings::default(),
            k40_m3: false,
            k40_pwm: false,
            k40_power_scale: default_k40_power_scale(),
            lp2: er_lp2::Settings::default(),
            origin: OriginCorner::TopRight,
            rapid_speed: 300.0,
            jog_step: 10.0,
            cut_selected: false,
            frame_power: 1.0,
            bed: (600.0, 400.0),
            spot_size: 0.1,
            scan_offset: 0.0,
            scan_offsets: er_job::ScanOffset::default(),
            fill_spacing: FillSpacing::Interval,
            fill_overlap: 25.0,
            start_gcode: String::new(),
            end_gcode: String::new(),
            air_m7: false,
            fluid_host: String::new(),
            fluid_http_port: default_fluid_port(),
            fluid_storage: er_grbl::fluid::Storage::Sd,
            fluid_file: default_fluid_file(),
            dtr: true,
            z_axis: false,
            z_reversed: false,
            z_relative: true,
            home_on_connect: false,
            macros: Vec::new(),
            rotary: Rotary::default(),
            start_from: StartFrom::Absolute,
            job_origin: 4,
            user_origin: None,
            speed_unit: SpeedUnit::PerSecond,
        }
    }
}

/// How the LaserPecker 2 shows the job with its preview light.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lp2Frame {
    /// The job's bounding box.
    #[default]
    Outline,
    /// Just the middle of the job, as a point.
    Centre,
    /// With the electric roller: the box, the roller turning to show its whole length.
    Rolling,
    /// With the electric roller: the box, the roller held still.
    Held,
}

/// What the laser panels ask the app to do.
pub enum LaserAction {
    Frame,
    /// LaserPecker 2: show the job's centre, or (with the roller) turn or hold the roller.
    Lp2Frame(Lp2Frame),
    /// Trace the job's outline (convex box) with the laser on at very low power.
    FrameOutline,
    Start,
    /// Upload the job to FluidNC's SD card/flash and run it from the controller.
    FluidStart,
    /// Hand the design to the farm server instead of cutting it here.
    SendToFarm,
    Preview,
}

/// How a running job was placed in machine coordinates, and how to map its live machine
/// position back onto the design.
#[derive(Clone, Copy)]
struct JobPlacement {
    cfg: MachineConfig,
    swapped: bool,
    /// Rotary Y scale and reference, when rotary is enabled.
    rotary: Option<(f64, f64)>,
    /// Start From translation (relative modes only).
    offset: (f64, f64),
}

impl JobPlacement {
    fn to_machine(self, p: Point) -> (f64, f64) {
        let (x, y) = Laser::to_machine_point(&self.cfg, self.swapped, p);
        let (x, y) = match self.rotary {
            Some((k, y_ref)) => (x, y_ref + (y - y_ref) * k),
            None => (x, y),
        };
        (x + self.offset.0, y + self.offset.1)
    }

    fn to_design(self, (x, y): (f64, f64)) -> Point {
        let (x, y) = (x - self.offset.0, y - self.offset.1);
        let (x, y) = match self.rotary {
            Some((k, y_ref)) if k.abs() > 1e-12 => (x, y_ref + (y - y_ref) / k),
            _ => (x, y),
        };
        Laser::to_design_point(&self.cfg, self.swapped, (x, y))
    }
}

/// Estimated total and remaining seconds for a running job, recalculated from the fraction of
/// the job that is done. Until there is enough progress to project from, uses the initial estimate.
fn progress_times(elapsed: f64, fraction: f32, estimate: Option<f64>) -> Option<(f64, f64)> {
    let fraction = (fraction as f64).clamp(0.0, 1.0);
    if elapsed > 0.0 && fraction >= 0.02 {
        let total = (elapsed / fraction).max(elapsed);
        return Some((total, (total - elapsed).max(0.0)));
    }
    estimate.filter(|t| *t > 0.0).map(|total| (total, (total - elapsed).max(0.0)))
}

/// Local clock time at which a job will finish after `left_seconds` more, formatted HH:MM.
fn completion_time(now: chrono::DateTime<chrono::Local>, left_seconds: f64) -> String {
    let eta = now + chrono::Duration::milliseconds((left_seconds.max(0.0) * 1000.0).round() as i64);
    eta.format("%H:%M").to_string()
}

/// The machine X position and the rotary coordinate, taken from whichever axis drives the
/// rotary (Y when it replaces Y, Z or the fourth/A axis when wired there).
fn machine_point_for_rotary(rotary: bool, axis: RotaryAxis, state: &crate::device::MachineStatus) -> (f64, f64) {
    let y = if rotary {
        match axis {
            RotaryAxis::Y => state.y,
            RotaryAxis::Z => state.z,
            RotaryAxis::A => state.a.unwrap_or(state.y),
        }
    } else {
        state.y
    };
    (state.x, y)
}

pub struct Laser {
    /// The active machine's settings (a working copy of `profiles[active]`).
    pub settings: LaserSettings,
    profiles: Vec<DeviceProfile>,
    active: usize,
    /// Work area of a newly selected machine, for the app to apply.
    pending_bed: Option<(f64, f64)>,
    /// Estimated duration (s) of the last job sent.
    pub job_estimate: std::cell::Cell<Option<f64>>,
    /// Placement of the currently running job, for showing the head on the design.
    live_job: std::cell::RefCell<Option<JobPlacement>>,
    /// LaserPecker 2: its settings were changed while disconnected, to be written when it connects
    /// (otherwise the machine's own are kept).
    lp2_changed: bool,
    /// LaserPecker 2: when its frame light goes out, while it's lit (so the frame can follow the design).
    pub lp2_frame_until: std::cell::Cell<Option<std::time::Instant>>,
    /// LaserPecker 2: how Frame shows the job (kept while the frame follows the design).
    pub lp2_frame: std::cell::Cell<Lp2Frame>,
    pub device: Device,
    ports: Vec<String>,
    console_input: String,
    goto: (f64, f64),
    /// Devices window: the detailed settings of the selected machine are shown.
    editing: bool,
    /// While the export-selection window is open: one flag per machine.
    export_pick: Option<Vec<bool>>,
    wizard: Option<Wizard>,
    finder: Option<Finder>,
    /// Display units, for the device summaries.
    units: Units,
    /// The Machine Settings (GRBL) window.
    pub grbl_config: crate::grbl_config::GrblConfig,
    /// A Ruida keypad key held down from the Move tab, and whether its button was drawn this frame
    /// (if not, it's released: the button can't see the mouse let go).
    held_jog: Option<er_ruida::JogKey>,
    held_seen: bool,
    /// Set by the calibration panel: the app should add/refresh the calibration test pattern.
    pub request_galvo_pattern: bool,
    /// Calibration helper inputs: design square size and measured X/Y (mm).
    cal_design: f64,
    cal_meas_x: f64,
    cal_meas_y: f64,
}

impl Laser {
    /// `legacy` is the single machine saved by versions before the device list. On a first run
    /// (neither saved) the list starts empty, for the user to add their own machine.
    pub fn new(store: Option<DeviceStore>, legacy: Option<LaserSettings>, device: Device) -> Self {
        let store = store.unwrap_or_else(|| DeviceStore { profiles: legacy.into_iter().map(|settings| DeviceProfile { name: "My laser".into(), settings }).collect(), active: 0 });
        let active = store.active.min(store.profiles.len().saturating_sub(1));
        let settings = store.profiles.get(active).map(|p| p.settings.clone()).unwrap_or_default();
        Self { settings, profiles: store.profiles, active, pending_bed: None, job_estimate: Default::default(), live_job: std::cell::RefCell::new(None), lp2_frame_until: Default::default(), lp2_frame: Default::default(), lp2_changed: false, device, ports: er_grbl::list_ports(), console_input: String::new(), goto: (0.0, 0.0), editing: false, wizard: None, finder: None, units: Units::default(), grbl_config: Default::default(), held_jog: None, held_seen: false, export_pick: None, request_galvo_pattern: false, cal_design: 100.0, cal_meas_x: 100.0, cal_meas_y: 100.0 }
    }

    /// The device list for saving.
    pub fn store(&mut self) -> DeviceStore {
        self.keep_settings();
        DeviceStore { profiles: self.profiles.clone(), active: self.active }
    }

    pub fn profile_name(&self) -> &str {
        self.profiles.get(self.active).map_or("No machine", |p| &p.name)
    }

    /// Whether any machine has been added.
    pub fn has_machine(&self) -> bool {
        !self.profiles.is_empty()
    }

    /// Copies the working settings back into the selected machine.
    fn keep_settings(&mut self) {
        if let Some(p) = self.profiles.get_mut(self.active) {
            p.settings = self.settings.clone();
        }
    }

    /// Switches to another machine (only while disconnected).
    fn select_profile(&mut self, index: usize) {
        if index == self.active || index >= self.profiles.len() || self.device.connected {
            return;
        }
        self.keep_settings();
        self.active = index;
        self.settings = self.profiles[index].settings.clone();
        self.pending_bed = Some(self.settings.bed);
        self.ports = er_grbl::list_ports();
        self.device.message = Some(format!("Selected {}", self.profiles[index].name));
    }

    fn add_profile(&mut self, profile: DeviceProfile) {
        self.keep_settings();
        self.profiles.push(profile);
        let last = self.profiles.len() - 1;
        self.active = last;
        self.settings = self.profiles[last].settings.clone();
        self.pending_bed = Some(self.settings.bed);
        self.ports = er_grbl::list_ports();
    }

    /// Imports machines from a device file (EtchRay or LightBurn); returns a message.
    fn import_devices(&mut self) -> String {
        let all = [DEVICE_EXTENSION, LEGACY_DEVICE_EXTENSION, er_io::lbdev::EXTENSION, er_io::lbzip::EXTENSION];
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Device files", &all)
            .add_filter("EtchRay device", &[DEVICE_EXTENSION, LEGACY_DEVICE_EXTENSION])
            .add_filter("LightBurn device or bundle", &[er_io::lbdev::EXTENSION, er_io::lbzip::EXTENSION])
            .pick_file()
        else {
            return String::new();
        };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (devices, problems) = match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| devices_from_file(&name, &b)) {
            Ok(d) => d,
            Err(e) => return format!("Could not import {}: {e}", path.display()),
        };
        let mut added = Vec::new();
        let mut needs_ip = false;
        for p in devices {
            // LightBurn files only sometimes carry the IP address (in "Info"); otherwise the default is a guess.
            needs_ip |= p.settings.controller == ControllerKind::Ruida && !p.settings.ruida_usb && p.settings.ip == LaserSettings::default().ip;
            added.push(p.name.clone());
            self.add_profile(p);
        }
        let mut msg = if added.is_empty() { "No devices added".to_string() } else { format!("Added {}", added.join(", ")) };
        if needs_ip {
            msg += ". The file has no IP address for the controller: enter it under Connection";
        }
        if !problems.is_empty() {
            msg += &format!(". {}", problems.join("; "));
        }
        msg
    }

    /// Saves the selected machine (or all of them) as a EtchRay device file; returns a message.
    fn export_devices(&mut self, all: bool) -> String {
        if !self.has_machine() {
            return String::new();
        }
        self.keep_settings();
        let profiles: Vec<DeviceProfile> = if all { self.profiles.clone() } else { vec![self.profiles[self.active].clone()] };
        let suggested: String = if all { "EtchRay devices".into() } else { self.profile_name().chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).collect() };
        self.save_devices(profiles, suggested)
    }

    /// Saves only the machines the user ticked in the export window.
    fn export_selected(&mut self, indices: &[usize]) -> String {
        if indices.is_empty() {
            return String::new();
        }
        self.keep_settings();
        let profiles: Vec<DeviceProfile> = indices.iter().filter_map(|i| self.profiles.get(*i).cloned()).collect();
        if profiles.is_empty() {
            return String::new();
        }
        self.save_devices(profiles, "EtchRay machines".into())
    }

    fn save_devices(&mut self, profiles: Vec<DeviceProfile>, suggested: String) -> String {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("EtchRay device", &[DEVICE_EXTENSION])
            .set_file_name(format!("{}.{DEVICE_EXTENSION}", suggested.trim()))
            .save_file()
        else {
            return String::new();
        };
        match std::fs::write(&path, device_file(&profiles)) {
            Ok(()) => format!("Saved {} machine(s) to {}", profiles.len(), path.display()),
            Err(e) => format!("Could not save {}: {e}", path.display()),
        }
    }

    /// The "which machines go in the file" window. Drawn every frame while it is open.
    fn export_window(&mut self, ctx: &egui::Context) {
        let Some(mut pick) = self.export_pick.take() else { return };
        pick.resize(self.profiles.len(), true);
        let names: Vec<String> = self.profiles.iter().map(|p| p.name.clone()).collect();
        let mut chosen: Option<Vec<usize>> = None;
        let mut cancel = false;
        let mut open = true;
        egui::Window::new("Export machines").collapsible(false).resizable(false).open(&mut open).show(ctx, |ui| {
            ui.label("Choose the machines to put in one file.");
            ui.horizontal(|ui| {
                if ui.small_button("All").clicked() {
                    pick.iter_mut().for_each(|v| *v = true);
                }
                if ui.small_button("None").clicked() {
                    pick.iter_mut().for_each(|v| *v = false);
                }
            });
            for (i, name) in names.iter().enumerate() {
                ui.checkbox(&mut pick[i], name);
            }
            ui.separator();
            ui.horizontal(|ui| {
                let count = pick.iter().filter(|v| **v).count();
                if ui.add_enabled(count > 0, egui::Button::new(format!("Export {count}"))).clicked() {
                    chosen = Some(pick.iter().enumerate().filter(|(_, v)| **v).map(|(i, _)| i).collect());
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if let Some(indices) = chosen {
            let msg = self.export_selected(&indices);
            if !msg.is_empty() {
                self.device.message = Some(msg);
            }
        } else if open && !cancel {
            self.export_pick = Some(pick);
        }
    }

    /// Applies controller events. Returns a new work area: reported by the controller, or from a newly selected machine.
    pub fn poll(&mut self) -> Option<(f64, f64)> {
        if !std::mem::take(&mut self.held_seen)
            && let Some(key) = self.held_jog.take()
        {
            self.device.send(DeviceCmd::JogKey(key, false));
        }
        let reported = self.device.poll();
        if let Some(s) = self.device.lp2_settings.take() {
            // The LaserPecker's own settings replace what was saved, so Devices shows the truth.
            self.settings.lp2 = s;
            self.settings.bed = s.field();
            self.pending_bed = Some(s.field());
            self.keep_settings();
        }
        if std::mem::take(&mut self.device.just_connected) && self.settings.home_on_connect {
            self.device.send(DeviceCmd::Home);
        }
        if let Some(b) = reported {
            self.settings.bed = b;
        }
        reported.or(self.pending_bed.take())
    }

    /// Sends a macro's lines to the machine.
    fn run_macro(&self, m: &Macro) {
        for line in m.gcode.lines().map(str::trim).filter(|l| !l.is_empty()) {
            self.device.send(DeviceCmd::Console(line.to_string()));
        }
    }

    /// The active machine's macro buttons (G-code machines).
    pub fn macro_buttons(&self, ui: &mut egui::Ui) {
        if self.settings.controller != ControllerKind::Grbl || self.settings.macros.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            for m in &self.settings.macros {
                if ui.add_enabled(self.device.connected, egui::Button::new(&m.label)).tip(&m.gcode).clicked() {
                    self.run_macro(m);
                }
            }
        });
    }

    pub fn machine(&self, bed: (f64, f64)) -> MachineConfig {
        if self.settings.controller == ControllerKind::Galvo {
            // Galvo coordinates are the lens field, measured from its top-left corner.
            let lens = self.settings.galvo.lens_size;
            return MachineConfig { bed: (lens, lens), origin: OriginCorner::TopLeft, rapid_speed: self.settings.galvo.jump_speed };
        }
        if let Some(field) = self.settings.fixed_field() {
            return MachineConfig { bed: field, origin: OriginCorner::TopLeft, rapid_speed: er_lp2::MAX_SPEED };
        }
        if matches!(self.settings.controller, ControllerKind::K40 | ControllerKind::Moshi | ControllerKind::Newly) {
            // The M2 Nano and Moshiboard 0,0 is their top-left home and they have no configurable origin.
            return MachineConfig { bed, origin: OriginCorner::TopLeft, rapid_speed: self.settings.rapid_speed };
        }
        MachineConfig { bed, origin: self.settings.origin, rapid_speed: self.settings.rapid_speed }
    }

    /// How jobs should be built for the selected controller.
    pub fn build_options(&self) -> BuildOptions {
        BuildOptions { grayscale: self.settings.controller == ControllerKind::Grbl, fill_interval: self.settings.fill_interval() }
    }

    /// The fastest speed (mm/s) the machine says it can run, where it reports one.
    ///
    /// GRBL: the slower of the X and Y max rates ($110 and $111, mm/min). Other controllers
    /// don't report their limits to us yet, so this is `None` for them.
    /// TODO(ux): read and use Ruida / galvo / LP2 limits too, and warn on layers already over a
    /// limit when connecting. Which of their settings are authoritative needs testing on hardware.
    pub fn max_speed(&self) -> Option<f64> {
        if self.settings.controller != ControllerKind::Grbl {
            return None;
        }
        let settings = self.device.grbl_settings.as_ref()?;
        let get = |name: u32| settings.iter().find(|(n, _)| *n == name).and_then(|(_, v)| v.trim().parse::<f64>().ok());
        let rates: Vec<f64> = [110, 111].into_iter().filter_map(get).filter(|v| *v > 0.0).collect();
        let slowest = rates.into_iter().fold(f64::INFINITY, f64::min);
        slowest.is_finite().then_some(slowest / 60.0)
    }

    pub fn gcode_options(&self) -> GcodeOptions {
        let s = &self.settings;
        GcodeOptions {
            s_max: s.s_max,
            dialect: s.dialect,
            custom: s.custom_gcode.clone(),
            start_gcode: s.start_gcode.clone(),
            end_gcode: s.end_gcode.clone(),
            air_m7: s.air_m7,
            rotary_axis: self.rotary_axis(),
            z: s.z_axis.then_some(er_grbl::ZAxis { relative: s.z_relative, reversed: s.z_reversed }),
        }
    }

    /// The rotary work area setup to store in the current project.
    pub fn project_rotary(&self) -> er_doc::ProjectRotary {
        self.settings.rotary.to_project()
    }

    /// Applies the rotary work area setup stored in an opened project.
    pub fn apply_project_rotary(&mut self, project: &er_doc::ProjectRotary) {
        self.settings.rotary.apply_project(project);
    }

    /// The rotary's Y scale, when a rotary is in use (galvos and the LP2 have no rotary support).
    pub fn rotary_scale(&self) -> Option<f64> {
        let r = &self.settings.rotary;
        (r.enabled && matches!(self.settings.controller, ControllerKind::Ruida | ControllerKind::Grbl)).then(|| r.scale())
    }

    /// The axis the rotary is driven on. Ruida rotaries always replace Y; only G-code machines can
    /// move them on a 4th (A) axis or the Z output.
    fn rotary_axis(&self) -> RotaryAxis {
        if self.settings.controller == ControllerKind::Grbl && self.rotary_scale().is_some() { self.settings.rotary.axis } else { RotaryAxis::Y }
    }

    /// The work area to show for the rotary attachment, if it is enabled.
    pub fn rotary_workarea(&self) -> Option<(f64, f64)> {
        let r = &self.settings.rotary;
        let supported = matches!(self.settings.controller, ControllerKind::Ruida | ControllerKind::Grbl);
        (supported && r.enabled).then(|| r.workarea())
    }

    /// The cylinder view for the preview, when rotary is enabled.
    pub fn rotary_preview(&self) -> Option<crate::dialogs::RotaryPreview> {
        self.rotary_workarea().map(|_| {
            let r = &self.settings.rotary;
            crate::dialogs::RotaryPreview {
                diameter: r.object_diameter,
                circumference: std::f64::consts::PI * r.object_diameter,
                workpiece_height: r.workpiece_height,
                horizontal: matches!(r.facing, RotaryFacing::Horizontal),
                reversed: r.orientation == RotaryOrientation::Reverse,
            }
        })
    }

    /// The job clipped to the rotary work area, when rotary is enabled.
    fn rotary_clipped(&self, job: &Job) -> Job {
        match self.rotary_workarea() {
            Some((w, h)) => job.clipped_to(er_geom::Rect::new(0.0, 0.0, w, h)),
            None => job.clone(),
        }
    }

    /// The axes mapping for `bed`: when rotary is enabled, the work area is the cylinder's
    /// unrolled surface (workpiece length × circumference) and vertical rotary swaps the axes.
    fn job_config(&self, bed: (f64, f64)) -> (MachineConfig, bool) {
        let base = self.machine(bed);
        if self.rotary_workarea().is_some() {
            let r = &self.settings.rotary;
            let length = r.workpiece_height.max(0.1);
            let circumference = std::f64::consts::PI * r.object_diameter.max(0.1);
            (MachineConfig { bed: (length, circumference), origin: base.origin, rapid_speed: base.rapid_speed }, matches!(r.facing, RotaryFacing::Vertical))
        } else {
            (base, false)
        }
    }

    fn to_machine_point(cfg: &MachineConfig, swapped: bool, p: Point) -> (f64, f64) {
        if swapped { cfg.to_machine(Point::new(p.y, p.x)) } else { cfg.to_machine(p) }
    }

    fn to_design_point(cfg: &MachineConfig, swapped: bool, xy: (f64, f64)) -> Point {
        let p = cfg.to_design(xy);
        if swapped { Point::new(p.y, p.x) } else { p }
    }

    /// How `job` is placed in machine coordinates, including the rotary stretch about the job's
    /// top edge and where Start From puts it.
    fn job_placement(&self, job: &Job, bed: (f64, f64)) -> Result<JobPlacement, String> {
        let (cfg, swapped) = self.job_config(bed);
        let to_machine = move |p: Point| Self::to_machine_point(&cfg, swapped, p);
        let rotary = self.rotary_scale().zip(job.bounds()).map(|(k, (top_left, _))| (k, to_machine(top_left).1));
        let base = move |p: Point| {
            let (x, y) = to_machine(p);
            match rotary {
                Some((k, y_ref)) => (x, y_ref + (y - y_ref) * k),
                None => (x, y),
            }
        };
        // Relative modes: slide the job so its origin point lands on the head or the user origin.
        let target = match self.settings.start_from {
            StartFrom::Absolute => None,
            StartFrom::CurrentPosition => Some(
                self.device
                    .state
                    .as_ref()
                    .map(|s| machine_point_for_rotary(self.rotary_scale().is_some(), self.rotary_axis(), s))
                    .ok_or("Start From is Current Position, but the head position isn't known yet. Connect to the laser first.")?,
            ),
            StartFrom::UserOrigin => Some(self.settings.user_origin.ok_or("Start From is User Origin, but no user origin is set. Move the head there and click Set User Origin (Move tab).")?),
        };
        let offset = match (target, job.bounds()) {
            (Some(t), Some((min, max))) => {
                let at = base(origin_point(min, max, self.settings.job_origin));
                (t.0 - at.0, t.1 - at.1)
            }
            _ => (0.0, 0.0),
        };
        Ok(JobPlacement { cfg, swapped, rotary, offset })
    }

    /// Design → machine coordinates for `job`, including the rotary stretch about the job's top edge.
    /// Design point → machine position for a job, including where Start From puts it.
    fn job_mapper(&self, job: &Job, bed: (f64, f64)) -> Result<impl Fn(Point) -> (f64, f64) + use<>, String> {
        let placement = self.job_placement(job, bed)?;
        Ok(move |p: Point| placement.to_machine(p))
    }

    /// Whether placed corners leave the machine work area after applying a controller work offset.
    fn placement_outside(corners: &[(f64, f64)], wco: (f64, f64), (w, h): (f64, f64), rotary: bool) -> bool {
        let outside_x = corners.iter().any(|(x, _)| x + wco.0 < -1e-6 || x + wco.0 > w + 1e-6);
        // With a rotary, machine Y is rotation and can make as many turns as the job needs:
        // only the linear axis has a bed limit.
        let outside_y = !rotary && corners.iter().any(|(_, y)| y + wco.1 < -1e-6 || y + wco.1 > h + 1e-6);
        outside_x || outside_y
    }

    /// Checks a job can run: not empty, and inside the work area where Start From puts it.
    fn check_placed(&self, job: &Job, bed: (f64, f64)) -> Result<(), String> {
        let area = self.rotary_workarea().unwrap_or(bed);
        Self::check(job, area).or_else(|e| if self.settings.start_from == StartFrom::Absolute || job.is_empty() { Err(e) } else { Ok(()) })?;
        let map = self.job_mapper(job, bed)?;
        let (min, max) = job.bounds().expect("non-empty job");
        let corners = [map(min), map(max), map(Point::new(min.x, max.y)), map(Point::new(max.x, min.y))];
        let (w, h) = self.machine(bed).bed;
        let rotary = self.rotary_scale().is_some();
        // A controller work offset shifts work coordinates on the physical bed; check where the
        // job really lands, not only where the design says it is (GRBL reports it as WCO).
        let wco = if self.settings.controller == ControllerKind::Grbl {
            self.device.state.as_ref().and_then(|s| s.wco).unwrap_or((0.0, 0.0))
        } else {
            (0.0, 0.0)
        };
        if Self::placement_outside(&corners, wco, (w, h), rotary) {
            let shift = if wco.0.abs() > 1e-6 || wco.1.abs() > 1e-6 {
                format!("\nThe controller reports a work offset (WCO X {:.2}, Y {:.2} mm), so the job would actually run shifted by it. Clear the controller's work offset or move the design.", wco.0, wco.1)
            } else {
                String::new()
            };
            return Err(format!(
                "Placed at the {}, the job would run outside the {w:.0} × {h:.0} mm work area. Move the head, or pick another job origin point.{shift}",
                if self.settings.start_from == StartFrom::CurrentPosition { "head's current position" } else { "user origin" }
            ));
        }
        Ok(())
    }

    /// The job as it is sent to the machine: rotary clipping plus scanning offset.
    fn output_job(&self, job: &Job) -> Job {
        let mut job = self.rotary_clipped(job);
        if self.settings.scan_offsets.enabled && !self.settings.scan_offsets.rows.is_empty() {
            job.apply_scan_offset_table(&self.settings.scan_offsets);
        } else {
            job.apply_scan_offset(self.settings.scan_offset);
        }
        job
    }

    /// The job as G-code for the selected dialect (for File > Save G-code).
    pub fn gcode(&self, job: &Job, bed: (f64, f64)) -> Result<String, String> {
        let job = self.output_job(job);
        self.check_placed(&job, bed)?;
        let layers = crate::device::to_gcode_layers(to_machine_job(&job, self.job_mapper(&job, bed)?));
        let mut text = er_grbl::generate(&layers, &self.gcode_options()).join("\n");
        text.push('\n');
        Ok(text)
    }

    fn select_controller(&mut self, kind: ControllerKind) {
        self.settings.controller = kind;
        self.settings.origin = kind.default_origin();
        self.settings.speed_unit = kind.default_speed_unit();
    }

    /// How speeds are shown for the selected machine.
    pub fn speed(&self, units: Units) -> Speed {
        let speed = Speed::new(units, self.settings.speed_unit);
        // The LP2 sets speed as a "depth", as its own app does.
        if self.settings.controller == ControllerKind::Lp2 { speed.as_depth() } else { speed }
    }

    /// Where the preview should start the head: the machine's current head position when known,
    /// otherwise the machine's configured origin corner (not merely the design's top-left).
    pub fn preview_start(&self, bed: (f64, f64)) -> Point {
        if let Some(p) = self.head_position(bed) {
            return p;
        }
        self.machine(bed).to_design((0.0, 0.0))
    }

    /// The job moved to where Start From will place it, in design coordinates, for Preview.
    /// For absolute placement (and rotary, which has its own cylinder view) this is unchanged.
    pub fn preview_job(&self, job: &Job, bed: (f64, f64)) -> Job {
        if self.rotary_scale().is_some() {
            return job.clone();
        }
        let Ok(placement) = self.job_placement(job, bed) else { return job.clone() };
        if placement.offset.0.abs() < 1e-9 && placement.offset.1.abs() < 1e-9 {
            return job.clone();
        }
        let map = |p: Point| {
            let xy = placement.to_machine(p);
            Self::to_design_point(&placement.cfg, placement.swapped, xy)
        };
        Job {
            layers: job
                .layers
                .iter()
                .map(|l| JobLayer {
                    index: l.index,
                    settings: l.settings.clone(),
                    paths: l.paths.iter().map(|p| JobPath { points: p.points.iter().map(|q| map(*q)).collect(), power: p.power }).collect(),
                })
                .collect(),
            skipped: job.skipped.clone(),
        }
    }

    /// Head position in design coordinates, if known.
    pub fn head_position(&self, bed: (f64, f64)) -> Option<Point> {
        let state = self.device.state.as_ref()?;
        let machine = machine_point_for_rotary(self.rotary_scale().is_some(), self.rotary_axis(), state);
        if self.device.job_running()
            && let Some(placement) = *self.live_job.borrow()
        {
            return Some(placement.to_design(machine));
        }
        let (cfg, swapped) = self.job_config(bed);
        Some(Self::to_design_point(&cfg, swapped, machine))
    }

    /// Checks that a job is non-empty and inside the bed.
    pub fn check(job: &Job, bed: (f64, f64)) -> Result<(), String> {
        if job.is_empty() {
            let mut msg = "Nothing to cut.".to_string();
            for (i, why) in &job.skipped {
                msg += &format!("\nLayer {}: {why}", er_doc::layer_label(*i));
            }
            return Err(msg);
        }
        let (min, max) = job.bounds().expect("non-empty job");
        let (w, h) = bed;
        if min.x < -1e-6 || min.y < -1e-6 || max.x > w + 1e-6 || max.y > h + 1e-6 {
            return Err(format!(
                "The job (including any overscan) extends outside the {w:.0} × {h:.0} mm work area. Move it inside the bed outline."
            ));
        }
        Ok(())
    }

    /// Machine-coordinate bounds of the job's bounding box, in the order used by every frame
    /// path: from the corner closest to the machine origin.
    fn frame_machine_bounds(&self, job: &Job, bed: (f64, f64)) -> Result<((f64, f64), (f64, f64)), String> {
        let (a, b) = job.bounds().ok_or_else(|| "Nothing to cut.".to_string())?;
        let map = self.job_mapper(job, bed)?;
        let (p, q) = (map(a), map(b));
        Ok(((p.0.min(q.0), p.1.min(q.1)), (p.0.max(q.0), p.1.max(q.1))))
    }

    fn frame_machine_ring(&self, job: &Job, bed: (f64, f64)) -> Result<Vec<(f64, f64)>, String> {
        let (min, max) = self.frame_machine_bounds(job, bed)?;
        Ok(vec![min, (max.0, min.1), max, (min.0, max.1), min])
    }

    /// Traces the job's bounding box with the laser off.
    pub fn frame(&self, job: &Job, bed: (f64, f64)) -> Result<(), String> {
        let job = self.output_job(job);
        self.check_placed(&job, bed)?;
        let (min, max) = self.frame_machine_bounds(&job, bed)?;
        if self.settings.controller == ControllerKind::Grbl {
            // Trace the frame as a laser-off G-code job: GRBL's jog command acknowledges before
            // the move finishes, so separate jog commands would finish "instantly" while the
            // head is still moving. A streamed job is paced, follows the same speed limits as a
            // cut, and can be stopped or paused normally.
            let ring = self.frame_machine_ring(&job, bed)?;
            let mut paths = vec![(ring, 0.0)];
            if let Some(state) = &self.device.state {
                let origin = machine_point_for_rotary(self.rotary_scale().is_some(), self.rotary_axis(), state);
                if origin != min {
                    paths.push((vec![min, origin], 0.0));
                }
            }
            let layer = MachineLayer { speed: self.settings.rapid_speed, min_power: 0.0, max_power: 0.0, air_assist: false, frequency: 30.0, color: [0, 0, 0], raster: false, scan_fill: false, passes: 1, interval: 0.1, z_offset: 0.0, z_step: 0.0, delay_on: 0.0, delay_off: 0.0, paths };
            self.device.send(DeviceCmd::Run { layers: vec![layer], estimate: 0.0, options: Box::new(self.gcode_options()) });
        } else if self.settings.controller == ControllerKind::Lp2 {
            let centre = ((min.0 + max.0) / 2.0, (min.1 + max.1) / 2.0);
            let roller = self.settings.lp2.roller();
            let cmd = match self.lp2_frame.get() {
                Lp2Frame::Centre => DeviceCmd::Lp2Frame(centre, centre, er_lp2::PreviewKind::Rectangle),
                Lp2Frame::Rolling if roller => DeviceCmd::Lp2Frame(min, max, er_lp2::PreviewKind::Rolling),
                Lp2Frame::Held if roller => DeviceCmd::Lp2Frame(min, max, er_lp2::PreviewKind::Roller),
                _ => DeviceCmd::Lp2Frame(min, max, er_lp2::PreviewKind::Rectangle),
            };
            self.device.send(cmd);
            self.lp2_frame_until.set(Some(std::time::Instant::now() + crate::device::LP2_PREVIEW));
        } else {
            self.device.send(DeviceCmd::Frame(min, max, self.settings.rapid_speed));
        }
        Ok(())
    }

    /// Traces the job's bounding box with the laser on at the (very low) frame power, as a job.
    pub fn frame_with_laser(&self, job: &Job, bed: (f64, f64)) -> Result<bool, String> {
        let job = self.rotary_clipped(job);
        self.check_placed(&job, bed)?;
        let placement = self.job_placement(&job, bed)?;
        let ring = self.frame_machine_ring(&job, bed)?.into_iter().map(|p| placement.to_design(p)).collect::<Vec<_>>();
        let mut settings = Layer::new(0);
        settings.speed = self.settings.rapid_speed.min(100.0);
        settings.min_power = self.settings.frame_power;
        settings.max_power = self.settings.frame_power;
        settings.air_assist = false;
        let frame = Job { layers: vec![er_job::JobLayer { index: 0, settings, paths: vec![er_job::JobPath::burn(ring)] }], skipped: Vec::new() };
        self.start_with_return(&frame, bed, &format!("Trace the job outline with the laser ON at {:.1}% power?", self.settings.frame_power), true)
    }

    /// Asks for confirmation, then sends the job. Returns whether it was sent.
    pub fn start(&self, job: &Job, bed: (f64, f64), title: &str) -> Result<bool, String> {
        self.start_with_return(job, bed, title, false)
    }

    /// Sends the job without asking for confirmation (used by the foot pedal / start input).
    pub fn start_now(&self, job: &Job, bed: (f64, f64), title: &str) -> Result<bool, String> {
        self.start_inner(job, bed, title, false, true)
    }

    /// Sends the job without showing the native "Start job" dialog. Only for callers that already
    /// got explicit user approval in their own prompt (the MCP confirmation window). Returns
    /// whether it was sent.
    pub(crate) fn start_after_confirmation(&self, job: &Job, bed: (f64, f64), title: &str) -> Result<bool, String> {
        self.start_inner(job, bed, title, false, true)
    }

    fn start_with_return(&self, job: &Job, bed: (f64, f64), title: &str, return_to_start: bool) -> Result<bool, String> {
        self.start_inner(job, bed, title, return_to_start, false)
    }

    fn start_inner(&self, job: &Job, bed: (f64, f64), title: &str, return_to_start: bool, approved: bool) -> Result<bool, String> {
        let mut job = self.output_job(job);
        self.check_placed(&job, bed)?;
        let placement = self.job_placement(&job, bed)?;
        if return_to_start
            && let Some(state) = &self.device.state
        {
            let machine = machine_point_for_rotary(self.rotary_scale().is_some(), self.rotary_axis(), state);
            let back = placement.to_design(machine);
            if let Some(layer) = job.layers.last_mut()
                && let Some(end) = layer.paths.iter().rev().find_map(|path| path.points.last().copied())
                && ((end.x - back.x).abs() > 1e-9 || (end.y - back.y).abs() > 1e-9)
            {
                layer.paths.push(er_job::JobPath::off(vec![end, back]));
            }
        }
        let map = move |p: Point| placement.to_machine(p);
        let cfg = self.machine(bed);
        let start = self.head_position(bed).unwrap_or(Point::ORIGIN);
        let stats = job.stats(start, cfg.rapid_speed);
        let mut summary = format!(
            "{title}\n\n{} layer(s), {:.0} mm of burning, {:.0} mm of travel, about {}.",
            job.layers.len(),
            stats.cut_mm,
            stats.travel_mm,
            crate::dialogs::format_duration(stats.seconds)
        );
        for (i, why) in &job.skipped {
            summary += &format!("\nLayer {}: {why}", er_doc::layer_label(*i));
        }
        for layer in &job.layers {
            if layer.settings.output && !layer.settings.visible {
                summary += &format!("\nLayer {} is hidden in the editor but Output is on, so it will still be sent to the laser.", er_doc::layer_label(layer.index));
            }
        }
        if self.rotary_scale().is_some() {
            let r = &self.settings.rotary;
            summary += &match r.kind {
                RotaryKind::Roller => format!("\n\nRotary ON (roller, Ø {:.1} mm", r.roller_diameter),
                RotaryKind::Chuck => format!("\n\nRotary ON (chuck, object Ø {:.1} mm, {:.1} mm around", r.object_diameter, r.surface_per_turn()),
            };
            summary += match self.rotary_axis() {
                RotaryAxis::Y => ").",
                RotaryAxis::A => ", A axis).",
                RotaryAxis::Z => ", Z axis).",
            };
            if let Some((a, b)) = job.bounds() {
                let wrap = match r.facing {
                    RotaryFacing::Horizontal => b.y - a.y,
                    RotaryFacing::Vertical => b.x - a.x,
                };
                if r.kind == RotaryKind::Chuck && wrap > r.surface_per_turn() {
                    summary += " The design is taller than the object's circumference, so it will overlap itself.";
                }
            }
        }
        match self.settings.start_from {
            StartFrom::Absolute => {}
            StartFrom::CurrentPosition => summary += "\n\nStarting from the head's current position.",
            StartFrom::UserOrigin => summary += "\n\nStarting from the user origin.",
        }
        summary += "\n\nMake sure the lid is closed, the exhaust and air assist are on, and the material is in place.";
        let confirmed = approved
            || rfd::MessageDialog::new().set_title("Start job").set_description(&summary).set_buttons(rfd::MessageButtons::OkCancel).show()
                == rfd::MessageDialogResult::Ok;
        if confirmed {
            *self.live_job.borrow_mut() = Some(placement);
            self.device.send(DeviceCmd::Run { layers: to_machine_job(&job, map), estimate: stats.seconds, options: Box::new(self.gcode_options()) });
            self.job_estimate.set(Some(stats.seconds));
        }
        Ok(confirmed)
    }

    /// Uploads the job to FluidNC's SD card or flash over its web interface and starts it there.
    pub fn start_fluidnc(&self, job: &Job, bed: (f64, f64), title: &str) -> Result<bool, String> {
        let job = self.output_job(job);
        self.check_placed(&job, bed)?;
        let placement = self.job_placement(&job, bed)?;
        let cfg = self.machine(bed);
        let start = self.head_position(bed).unwrap_or(Point::ORIGIN);
        let stats = job.stats(start, cfg.rapid_speed);
        let host = if !self.settings.fluid_host.trim().is_empty() {
            self.settings.fluid_host.trim().to_string()
        } else if self.settings.network {
            self.settings.ip.trim().to_string()
        } else {
            String::new()
        };
        if host.is_empty() {
            return Err("Enter the FluidNC web address (the machine's IP or hostname) under 'Run from controller (FluidNC)' in the Laser panel first.".into());
        }
        let storage = self.settings.fluid_storage;
        let name = er_grbl::fluid::safe_file_name(&self.settings.fluid_file);
        let mut summary = format!(
            "{title}\n\n{} layer(s), {:.0} mm of burning, about {}.\nThe job will be uploaded to {host} and run from the controller's {} as {name}.",
            job.layers.len(),
            stats.cut_mm,
            crate::dialogs::format_duration(stats.seconds),
            storage.label(),
        );
        for (i, why) in &job.skipped {
            summary += &format!("\nLayer {}: {why}", er_doc::layer_label(*i));
        }
        for layer in &job.layers {
            if layer.settings.output && !layer.settings.visible {
                summary += &format!("\nLayer {} is hidden in the editor but Output is on, so it will still be sent to the laser.", er_doc::layer_label(layer.index));
            }
        }
        summary += "\n\nMake sure the lid is closed, the exhaust and air assist are on, and the material is in place.";
        let confirmed = rfd::MessageDialog::new().set_title("Start job").set_description(&summary).set_buttons(rfd::MessageButtons::OkCancel).show() == rfd::MessageDialogResult::Ok;
        if confirmed {
            let map = move |p: Point| placement.to_machine(p);
            let gcode = er_grbl::generate(&crate::device::to_gcode_layers(to_machine_job(&job, map)), &self.gcode_options()).join("\n") + "\n";
            *self.live_job.borrow_mut() = Some(placement);
            self.device.send(DeviceCmd::FluidUploadRun { host, port: self.settings.fluid_http_port, storage, name, gcode });
            self.job_estimate.set(Some(stats.seconds));
        }
        Ok(confirmed)
    }

    /// Moves the head (laser off) to a design point, or as near as the work area allows. Returns
    /// false if the point was outside it, so the head stopped at the edge.
    pub fn move_to_design(&self, bed: (f64, f64), p: Point) -> bool {
        let (cfg, swapped) = self.job_config(bed);
        let wanted = Self::to_machine_point(&cfg, swapped, p);
        let (x, y) = self.inside_bed(bed, wanted);
        self.device.send(DeviceCmd::MoveTo(x, y, self.settings.rapid_speed));
        (x, y) == wanted
    }

    /// Moves the head to the machine origin (0, 0).
    pub fn go_to_origin(&self) {
        // With Start From = User Origin, "the origin" is the user's.
        let (x, y) = match (self.settings.start_from, self.settings.user_origin) {
            (StartFrom::UserOrigin, Some(o)) => o,
            _ => (0.0, 0.0),
        };
        self.device.send(DeviceCmd::MoveTo(x, y, self.settings.rapid_speed));
    }

    /// Runs `f` with Start From set to Absolute: for jobs that must land exactly where they are on
    /// the bed (the camera target, sections of an oversized job), whatever the user has chosen.
    pub fn absolute<R>(&mut self, f: impl FnOnce(&Self) -> R) -> R {
        let chosen = std::mem::replace(&mut self.settings.start_from, StartFrom::Absolute);
        let r = f(self);
        self.settings.start_from = chosen;
        r
    }

    /// Start From and the job origin point, for the Laser tab.
    fn start_from_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Start from");
            egui::ComboBox::from_id_salt("start-from")
                .selected_text(self.settings.start_from.label())
                .show_ui(ui, |ui| {
                    for s in StartFrom::ALL {
                        ui.selectable_value(&mut self.settings.start_from, s, s.label());
                    }
                })
                .response
                .tip("Absolute: where the job sits on the bed. Current Position / User Origin: the job's origin point (right) goes to the head or to your saved origin.");
            ui.add_space(8.0);
            let relative = self.settings.start_from != StartFrom::Absolute;
            ui.add_enabled(relative, egui::Label::new("Job origin"));
            origin_picker(ui, &mut self.settings.job_origin, relative);
        });
        if self.settings.start_from == StartFrom::UserOrigin && self.settings.user_origin.is_none() {
            ui.colored_label(ui.visuals().warn_fg_color, "No user origin yet: move the head there and click Set User Origin in the Move tab.");
        }
    }

    /// Jog by a design-space offset (mm), converted to the machine's axis directions. When the
    /// head's position is known, the move stops at the edge of the work area.
    pub(crate) fn jog(&self, bed: (f64, f64), dx: f64, dy: f64) {
        let (cfg, swapped) = self.job_config(bed);
        let (a, b) = (Self::to_machine_point(&cfg, swapped, Point::ORIGIN), Self::to_machine_point(&cfg, swapped, Point::new(dx, dy)));
        let (mut dx, mut dy) = (b.0 - a.0, b.1 - a.1);
        if let Some(s) = &self.device.state {
            let (x, y) = self.inside_bed(bed, (s.x + dx, s.y + dy));
            (dx, dy) = (x - s.x, y - s.y);
        }
        self.device.send(DeviceCmd::JogBy(dx, dy, self.settings.rapid_speed));
    }

    /// Keeps a manual move (machine mm) inside the work area. With a rotary, Y turns the object,
    /// so it isn't limited. Jobs are checked against the work area before they're sent.
    fn inside_bed(&self, bed: (f64, f64), (x, y): (f64, f64)) -> (f64, f64) {
        let (w, h) = self.machine(bed).bed;
        let y = if self.rotary_scale().is_some() { y } else { y.clamp(0.0, h) };
        (x.clamp(0.0, w), y)
    }

    pub fn connect(&mut self) {
        if !self.has_machine() {
            self.device.message = Some("Add your machine first: Devices → Find My Laser or Create Manually".into());
            return;
        }
        let s = &self.settings;
        let needs_port = matches!(s.controller, ControllerKind::Lp2)
            || (s.controller == ControllerKind::Grbl && !s.network)
            || (s.controller == ControllerKind::Ruida && s.ruida_usb);
        if needs_port && s.serial_port.is_empty() {
            self.device.message = Some("Choose the serial port in the drop-down next to the machine".into());
            return;
        }
        match s.controller {
            ControllerKind::Ruida if s.ruida_usb => {
                self.device.send(DeviceCmd::ConnectRuida { target: RuidaTarget::Usb(s.serial_port.clone()), model: s.ruida_model });
                self.device.message = Some(format!("Connecting on {}…", s.serial_port));
            }
            ControllerKind::Ruida => match s.ip.trim().parse::<Ipv4Addr>() {
                Ok(ip) => {
                    self.device.send(DeviceCmd::ConnectRuida { target: RuidaTarget::Ethernet(ip), model: s.ruida_model });
                    self.device.message = Some(format!("Connecting to {ip}…"));
                }
                Err(_) => self.device.message = Some("Enter an IPv4 address like 192.168.1.100 (Devices…)".into()),
            },
            ControllerKind::Grbl => {
                if s.network {
                    if s.ip.trim().is_empty() || s.tcp_port == 0 {
                        self.device.message = Some("Enter the network controller's IP address and TCP port".into());
                        return;
                    }
                    self.device.send(DeviceCmd::ConnectGcodeTcp { host: s.ip.trim().to_string(), port: s.tcp_port, options: Box::new(self.gcode_options()) });
                    self.device.message = Some(format!("Connecting to {}:{}…", s.ip.trim(), s.tcp_port));
                } else {
                    self.device.send(DeviceCmd::ConnectGcode { port: s.serial_port.clone(), baud: s.baud, dtr: s.dtr, options: Box::new(self.gcode_options()) });
                    self.device.message = Some(format!("Connecting on {}…", self.settings.serial_port));
                }
            }
            ControllerKind::Galvo => {
                self.device.send(DeviceCmd::ConnectGalvo(Box::new(s.galvo.clone())));
                self.device.message = Some("Connecting to the galvo over USB…".into());
            }
            ControllerKind::K40 => {
                let board = if s.k40_m3 { er_k40::speed::Board::M3 } else { er_k40::speed::Board::M2 };
                let k40_settings = er_k40::controller::Settings {
                    board,
                    pwm_enabled: s.k40_m3 && s.k40_pwm,
                    power_scale: s.k40_power_scale,
                };
                self.device.send(DeviceCmd::ConnectK40 { bed: s.bed, settings: Box::new(k40_settings) });
                self.device.message = Some("Connecting to the K40 over USB…".into());
            }
            ControllerKind::Moshi => {
                self.device.send(DeviceCmd::ConnectMoshi { bed: s.bed, settings: Box::new(s.moshi.clone()) });
                self.device.message = Some("Connecting to the Moshiboard over USB…".into());
            }
            ControllerKind::Newly => {
                self.device.send(DeviceCmd::ConnectNewly { bed: s.bed, settings: Box::new(s.newly.clone()) });
                self.device.message = Some("Connecting to the Newly controller over USB…".into());
            }
            ControllerKind::Lp2 => {
                self.device.send(DeviceCmd::ConnectLp2 { port: s.serial_port.clone(), settings: s.lp2, changed: self.lp2_changed });
                self.lp2_changed = false;
                self.device.message = Some(format!("Connecting on {}…", s.serial_port));
            }
        }
    }

    fn device_name(&self) -> String {
        let s = &self.settings;
        let port = if s.serial_port.is_empty() { "(no port)" } else { &s.serial_port };
        match s.controller {
            ControllerKind::Ruida if s.ruida_usb => format!("Ruida {port}"),
            ControllerKind::Ruida => format!("Ruida {}", s.ip),
            ControllerKind::Grbl if s.network => format!("{} {}:{}", s.dialect.label(), s.ip, s.tcp_port),
            ControllerKind::Grbl => format!("{} {port}", s.dialect.label()),
            ControllerKind::Galvo => format!("Galvo {} {:.0} mm", s.galvo.source.label(), s.galvo.lens_size),
            ControllerKind::K40 => if self.settings.k40_m3 { "K40 (Lihuiyu M3 Nano)".into() } else { "K40 (Lihuiyu M2 Nano)".into() },
            ControllerKind::Moshi => "Moshiboard (MS10105)".into(),
            ControllerKind::Newly => "NewlyDraw / Newly".into(),
            ControllerKind::Lp2 => format!("LaserPecker 2 {port}"),
        }
    }

    /// Quick rotary fields shown below the Rotary checkbox in the Laser tab.
    fn rotary_quick_edit(&mut self, ui: &mut egui::Ui, units: Units) {
        let r = &mut self.settings.rotary;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(egui::RichText::new("Rotary work area").strong());
            egui::Grid::new("rotary-quick").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                let k = units.mm_per_unit();
                ui.label("Workpiece diameter");
                let mut d = r.object_diameter / k;
                if ui
                    .add(egui::DragValue::new(&mut d).range(1.0 / k..=1000.0 / k).speed(0.5 / k).fixed_decimals(units.decimals()).suffix(units.suffix()))
                    .tip("The workpiece's diameter. Setting this or the circumference updates the other.")
                    .changed()
                {
                    r.object_diameter = (d * k).clamp(1.0, 1000.0);
                }
                ui.end_row();
                ui.label("Circumference");
                let mut c = r.object_diameter * std::f64::consts::PI / k;
                if ui
                    .add(
                        egui::DragValue::new(&mut c)
                            .range(std::f64::consts::PI / k..=1000.0 * std::f64::consts::PI / k)
                            .speed(0.5 * std::f64::consts::PI / k)
                            .fixed_decimals(units.decimals())
                            .suffix(units.suffix()),
                    )
                    .tip("The distance around the workpiece. Setting this or the diameter updates the other.")
                    .changed()
                {
                    r.object_diameter = (c * k / std::f64::consts::PI).clamp(1.0, 1000.0);
                }
                ui.end_row();
                ui.label("Workpiece height");
                let mut h = r.workpiece_height / k;
                if ui
                    .add(egui::DragValue::new(&mut h).range(1.0 / k..=5000.0 / k).speed(0.5 / k).fixed_decimals(units.decimals()).suffix(units.suffix()))
                    .tip("The workpiece's length along the rotary axis")
                    .changed()
                {
                    r.workpiece_height = (h * k).clamp(1.0, 5000.0);
                }
                ui.end_row();
                ui.label("Direction");
                ui.horizontal(|ui| {
                    for facing in RotaryFacing::ALL {
                        let tip = match facing {
                            RotaryFacing::Horizontal => "Rotary axis left to right: work area width is the workpiece height",
                            RotaryFacing::Vertical => "Rotary axis front to back: work area height is the workpiece height",
                        };
                        ui.radio_value(&mut r.facing, facing, facing.label()).tip(tip);
                    }
                });
                ui.end_row();
                ui.label("Orientation");
                ui.horizontal(|ui| {
                    let labels = match r.facing {
                        RotaryFacing::Horizontal => ["Left to right", "Right to left"],
                        RotaryFacing::Vertical => ["Top to bottom", "Bottom to top"],
                    };
                    ui.radio_value(&mut r.orientation, RotaryOrientation::Forward, labels[0]);
                    ui.radio_value(&mut r.orientation, RotaryOrientation::Reverse, labels[1]);
                });
                ui.end_row();
            });
            let (w, h) = r.workarea();
            ui.weak(format!("Work area: {} × {}", units.format(w), units.format(h)));
        });
    }

    /// The main Laser tab. Returns an action for the app, and whether "Devices…" was clicked.
    pub fn panel(&mut self, ui: &mut egui::Ui, farm_configured: bool, units: Units) -> (Option<LaserAction>, bool) {
        let mut action = None;
        let mut open_devices = false;
        let connected = self.device.connected;
        let status = if connected { format!("Ready: {}", self.device.description) } else { "Disconnected".into() };
        ui.label(egui::RichText::new(status).strong());
        if let Some(msg) = &self.device.message {
            ui.weak(msg);
        }
        // Connection first: everything below needs a connected machine, so choose it and connect
        // before the placement and run controls.
        ui.horizontal(|ui| {
            if ui.button("Devices").clicked() {
                open_devices = true;
            }
            if !self.has_machine() {
                if ui.button("Add your laser…").tip("Find it over USB, or set it up step by step").clicked() {
                    open_devices = true;
                }
                return;
            }
            let mut pick = None;
            // USB machines get a port picker beside the machine picker, as the port can change
            // each time the laser is plugged in.
            let serial = self.uses_serial_port();
            let port_width = if serial { 110.0 } else { 0.0 };
            // Each picker gets a box of fixed width and long names or ports are cut short inside
            // it. The row is sized from the panel's width, so anything wider would widen the
            // panel, which widens the row again, and so on. (A combo box truncates its text at
            // the space left in the row, not at its own width, hence the boxes.)
            let width = (ui.available_width() - 100.0 - port_width).max(80.0);
            let name = self.profile_name().to_string();
            let tip = self.device_name();
            ui.scope(|ui| {
                ui.set_max_width(width);
                egui::ComboBox::from_id_salt("device-pick")
                    .selected_text(name)
                    .truncate()
                    .width(width)
                    .show_ui(ui, |ui| {
                        for (i, p) in self.profiles.iter().enumerate() {
                            if ui.add_enabled(!connected, egui::Button::selectable(i == self.active, &p.name)).clicked() {
                                pick = Some(i);
                            }
                        }
                    })
                    .response
                    .tip(tip);
            });
            if let Some(i) = pick {
                self.select_profile(i);
            }
            if serial {
                self.port_combo(ui, "panel-port", port_width - 8.0, !connected);
            }
            if connected {
                if ui.button("Disconnect").clicked() {
                    self.device.send(DeviceCmd::Disconnect);
                }
            } else if ui.button("Connect").clicked() {
                self.connect();
            }
        });
        ui.separator();
        let w = (ui.available_width() - 8.0) / 2.0;
        let big = |label: &str| egui::Button::new(label).min_size(egui::vec2(w, 30.0));

        // Job placement: where the job starts on the bed, moving the head, and framing the job.
        self.start_from_ui(ui);
        ui.horizontal(|ui| {
            if ui.add_enabled(connected, big("Home")).clicked() {
                self.device.send(DeviceCmd::Home);
            }
            if ui.add_enabled(connected, big("Go to Origin")).clicked() {
                self.go_to_origin();
            }
        });
        ui.horizontal(|ui| {
            if self.settings.controller == ControllerKind::Lp2 {
                // The LP2's preview already traces the outline with its low-power light.
                if ui.add_enabled(connected, big("Frame")).tip("Trace the job's bounding box with the preview light").clicked() {
                    action = Some(LaserAction::Frame);
                }
                if ui.add_enabled(connected, big("Frame centre")).tip("Point the preview light at the middle of the job, for lining it up").clicked() {
                    action = Some(LaserAction::Lp2Frame(Lp2Frame::Centre));
                }
                return;
            }
            if ui.add_enabled(connected, big("Frame")).tip("Trace the job's bounding box with the laser off").clicked() {
                action = Some(LaserAction::Frame);
            }
            if ui.add_enabled(connected, big("Frame (laser on)")).tip("Trace the bounding box with the laser on at very low power").clicked() {
                action = Some(LaserAction::FrameOutline);
            }
        });
        if self.settings.controller == ControllerKind::Galvo && self.settings.galvo.red_pointer_port.is_some() {
            ui.horizontal(|ui| {
                let on = self.device.red_pointer;
                let label = if on { "Red pointer: on" } else { "Red pointer: off" };
                let enabled = connected && !self.device.job_running();
                if ui.add_enabled(enabled, big(label)).tip("Switch the red pointer directly on or off. Frame also switches it while tracing.").clicked() {
                    self.device.send(DeviceCmd::RedPointer(!on));
                }
            });
        }
        if self.settings.controller == ControllerKind::Lp2 && self.settings.lp2.roller() {
            // As in the LP2 app: once the frame is lit, the roller can turn it along the job.
            let lit = connected && self.lp2_frame_until.get().is_some();
            ui.horizontal(|ui| {
                if ui.add_enabled(lit, big("Roll preview")).tip("Turn the roller so the frame runs along the whole job (Frame first)").clicked() {
                    action = Some(LaserAction::Lp2Frame(Lp2Frame::Rolling));
                }
                if ui.add_enabled(lit, big("Stop rolling")).tip("Hold the roller still, keeping the frame lit").clicked() {
                    action = Some(LaserAction::Lp2Frame(Lp2Frame::Held));
                }
            });
        }
        if self.settings.controller != ControllerKind::Lp2 {
            ui.horizontal(|ui| {
                ui.label("Frame power");
                ui.add(egui::DragValue::new(&mut self.settings.frame_power).range(0.0..=20.0).speed(0.1).suffix(" %"));
            });
        }
        ui.separator();

        // Run controls: progress, then what to send and start/pause/stop.
        let reports_progress = matches!(self.settings.controller, ControllerKind::Grbl | ControllerKind::Lp2);
        if self.device.job_running() && !reports_progress {
            // Ruida and galvo controllers run the job from their own memory and don't report how
            // far through it is: show only how long it has been running.
            let elapsed = self.device.job_started.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            ui.add(egui::ProgressBar::new(0.0).animate(true).text(format!("Running {}", crate::dialogs::format_clock(elapsed))));
        } else if let Some((done, total, what)) = self.device.progress {
            let fraction = done as f32 / total.max(1) as f32;
            let elapsed = self.device.job_started.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
            let text = if self.device.job_running()
                && let Some((total_seconds, left)) = self.device.job_started.as_ref().and_then(|_| progress_times(elapsed, fraction, self.job_estimate.get()))
            {
                // Keep the clock moving while the controller is quiet.
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                format!(
                    "{what} {} / {} (ETC {})",
                    crate::dialogs::format_clock(elapsed),
                    crate::dialogs::format_clock(total_seconds),
                    completion_time(chrono::Local::now(), left)
                )
            } else {
                format!("{what} {:.0}%", 100.0 * fraction)
            };
            ui.add(egui::ProgressBar::new(fraction).text(text));
        }
        ui.horizontal(|ui| {
            let pause_label = if self.device.paused { "▶ Resume" } else { "⏸ Pause" };
            if ui.add_enabled(connected, big(pause_label)).clicked() {
                let paused = !self.device.paused;
                self.device.set_paused(paused);
            }
            if ui.add_enabled(connected, big("■ Stop").fill(Color32::from_rgb(180, 40, 40))).clicked() {
                self.lp2_frame_until.set(None);
                self.device.stop();
            }
        });
        ui.horizontal(|ui| {
            // The full row, lining up with the button pair above; a muted green beside Stop's red.
            // With a farm configured, the same design can also be sent there instead.
            let send_width = if farm_configured { 138.0 } else { 0.0 };
            let gap = if farm_configured { 8.0 } else { 0.0 };
            let start_width = (ui.available_width() - send_width - gap).max(80.0);
            let start = egui::Button::new(egui::RichText::new("▶ Start").strong()).fill(Color32::from_rgb(46, 120, 62)).min_size(egui::vec2(start_width, 30.0));
            if ui.add_enabled(connected, start).clicked() {
                action = Some(LaserAction::Start);
            }
            if farm_configured && ui.add(egui::Button::new("Send to Farm…").min_size(egui::vec2(send_width, 30.0))).tip("Plan and queue this design on the farm server").clicked() {
                action = Some(LaserAction::SendToFarm);
            }
        });
        if self.settings.controller == ControllerKind::Grbl && self.settings.dialect.is_grbl() {
            ui.collapsing("Run from controller (FluidNC)", |ui| {
                egui::Grid::new("fluidnc-panel").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label("Web address").tip("FluidNC web interface host or IP; empty uses the network address in Devices");
                    ui.add(egui::TextEdit::singleline(&mut self.settings.fluid_host).desired_width(150.0).hint_text(if self.settings.network { self.settings.ip.as_str() } else { "192.168.1.50" }));
                    ui.end_row();
                    ui.label("HTTP port");
                    ui.add(egui::DragValue::new(&mut self.settings.fluid_http_port).range(1..=65535));
                    ui.end_row();
                    ui.label("Storage");
                    ui.horizontal(|ui| {
                        for s in er_grbl::fluid::Storage::ALL {
                            ui.radio_value(&mut self.settings.fluid_storage, s, s.label());
                        }
                    });
                    ui.end_row();
                    ui.label("File name");
                    ui.add(egui::TextEdit::singleline(&mut self.settings.fluid_file).desired_width(150.0));
                    ui.end_row();
                });
                if ui.add_enabled(connected && !self.device.job_running(), egui::Button::new("Upload and run")).tip("Upload the G-code over FluidNC's web interface and start it from SD/flash; progress comes from the controller's SD: status").clicked() {
                    action = Some(LaserAction::FluidStart);
                }
                ui.weak("The controller runs the uploaded file itself, so the job continues if the network connection drops. Upload needs the FluidNC web interface.");
            });
        }
        let rotary_supported = matches!(self.settings.controller, ControllerKind::Ruida | ControllerKind::Grbl);
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.settings.cut_selected, "Burn selected shapes only").tip("Send only the selected shapes; leave it off to send the whole design");
            if rotary_supported {
                ui.checkbox(&mut self.settings.rotary.enabled, "Rotary").tip("Wrap jobs around a roller or chuck (set it up under Laser > Rotary Setup)");
            }
        });
        if rotary_supported && self.settings.rotary.enabled {
            self.rotary_quick_edit(ui, units);
        }
        if ui.button("Preview").clicked() {
            action = Some(LaserAction::Preview);
        }
        self.macro_buttons(ui);
        (action, open_devices)
    }

    /// The Move tab: jogging, position readout and go-to.
    /// Z (and Ruida U) jog buttons, for machines that have those axes. G-code machines step by the
    /// Z distance; a Ruida moves while a button is held, like its keypad.
    fn z_u_buttons(&mut self, ui: &mut egui::Ui, units: Units) {
        let s = &self.settings;
        let b = |t: &str| egui::Button::new(t).min_size(egui::vec2(60.0, 26.0));
        match s.controller {
            ControllerKind::Grbl if s.z_axis => {
                let (step, sign, speed) = (s.z_jog_step, if s.z_reversed { -1.0 } else { 1.0 }, s.rapid_speed.min(10.0));
                ui.horizontal(|ui| {
                    ui.label("Z");
                    if ui.add(b("⏶ Up")).tip("Raise the laser").clicked() {
                        self.device.send(DeviceCmd::JogZ(sign * step, speed));
                    }
                    if ui.add(b("⏷ Down")).tip("Lower the laser").clicked() {
                        self.device.send(DeviceCmd::JogZ(-sign * step, speed));
                    }
                    ui.label("by");
                    units.drag(ui, &mut self.settings.z_jog_step, 0.01..=50.0);
                });
            }
            ControllerKind::Ruida if s.ruida_z || s.ruida_u => {
                let (z, u) = (s.ruida_z, s.ruida_u);
                if z {
                    ui.horizontal(|ui| {
                        ui.label("Z");
                        self.hold_button(ui, "⏶ Up", er_ruida::JogKey::ZUp);
                        self.hold_button(ui, "⏷ Down", er_ruida::JogKey::ZDown);
                        ui.weak("hold to move");
                    });
                }
                if u {
                    ui.horizontal(|ui| {
                        ui.label("U");
                        self.hold_button(ui, "⏴ Back", er_ruida::JogKey::UBackward);
                        self.hold_button(ui, "Forward ⏵", er_ruida::JogKey::UForward);
                        ui.weak("hold to move");
                    });
                }
            }
            _ => {}
        }
    }

    /// A button that holds a Ruida keypad key down while it's pressed, and releases it after.
    fn hold_button(&mut self, ui: &mut egui::Ui, label: &str, key: er_ruida::JogKey) {
        let r = ui.add(egui::Button::new(label).min_size(egui::vec2(60.0, 26.0))).tip("Moves while held down");
        let down = r.is_pointer_button_down_on() && ui.is_enabled();
        if down && self.held_jog != Some(key) {
            if let Some(other) = self.held_jog.take() {
                self.device.send(DeviceCmd::JogKey(other, false));
            }
            self.device.send(DeviceCmd::JogKey(key, true));
            self.held_jog = Some(key);
        } else if !down && self.held_jog == Some(key) {
            self.device.send(DeviceCmd::JogKey(key, false));
            self.held_jog = None;
        }
        if self.held_jog == Some(key) {
            self.held_seen = true;
            ui.ctx().request_repaint();
        }
    }

    /// `axes` is how positions are shown (see `EtchRayApp::display_axes`).
    pub fn move_panel(&mut self, ui: &mut egui::Ui, bed: (f64, f64), units: Units, axes: MachineConfig) {
        let connected = self.device.connected;
        if let Some(s) = &self.device.state {
            let (cfg, swapped) = self.job_config(bed);
            let (x, y) = axes.to_machine(Self::to_design_point(&cfg, swapped, (s.x, s.y)));
            ui.monospace(format!("X {}  Y {}   {}", units.format(x), units.format(y), s.state));
        } else {
            ui.weak("Position unknown");
        }
        ui.add_enabled_ui(connected, |ui| {
            let step = self.settings.jog_step;
            egui::Grid::new("jog").show(ui, |ui| {
                let b = |t: &str| egui::Button::new(t).min_size(egui::vec2(34.0, 30.0));
                ui.label("");
                if ui.add(b("⏶")).clicked() { self.jog(bed, 0.0, -step); }
                ui.label("");
                ui.end_row();
                if ui.add(b("◀")).clicked() { self.jog(bed, -step, 0.0); }
                if ui.add(b("🏠")).tip("Home").clicked() { self.device.send(DeviceCmd::Home); }
                if ui.add(b("▶")).clicked() { self.jog(bed, step, 0.0); }
                ui.end_row();
                ui.label("");
                if ui.add(b("⏷")).clicked() { self.jog(bed, 0.0, step); }
                ui.label("");
                ui.end_row();
            });
            self.z_u_buttons(ui, units);
            ui.horizontal(|ui| {
                ui.label("Distance");
                units.drag(ui, &mut self.settings.jog_step, 0.1..=500.0);
                ui.label("Speed");
                ui.add(Speed::new(units, self.settings.speed_unit).edit(&mut self.settings.rapid_speed, 1.0..=2000.0));
            });
            ui.horizontal(|ui| {
                ui.label("Move to X");
                units.drag(ui, &mut self.goto.0, -5000.0..=5000.0);
                ui.label("Y");
                units.drag(ui, &mut self.goto.1, -5000.0..=5000.0);
                if ui.button("Go").clicked() && !self.move_to_design(bed, axes.to_design(self.goto)) {
                    self.device.message = Some("That's outside the work area: the head went to the nearest edge instead".into());
                }
            });
            ui.horizontal(|ui| {
                let here = self.device.state.as_ref().map(|s| (s.x, s.y));
                if ui.add_enabled(here.is_some(), egui::Button::new("Set User Origin")).tip("Remember the head's current position, for Start From: User Origin").clicked() {
                    self.settings.user_origin = here;
                    self.device.message = Some("User origin set at the head's position".into());
                }
                if ui.add_enabled(self.settings.user_origin.is_some(), egui::Button::new("Go to User Origin")).clicked()
                    && let Some((x, y)) = self.settings.user_origin
                {
                    self.device.send(DeviceCmd::MoveTo(x, y, self.settings.rapid_speed));
                }
                if let Some((x, y)) = self.settings.user_origin {
                    let (cfg, swapped) = self.job_config(bed);
                    let (x, y) = axes.to_machine(Self::to_design_point(&cfg, swapped, (x, y)));
                    ui.weak(format!("at X {} Y {}", units.format(x), units.format(y)));
                }
            });
            if self.settings.controller == ControllerKind::Grbl && ui.button("Unlock ($X)").tip("Clear an alarm lock").clicked() {
                self.device.send(DeviceCmd::Unlock);
            }
        });
    }

    /// The Console tab (GRBL): send raw commands and see replies.
    pub fn console_panel(&mut self, ui: &mut egui::Ui) {
        if self.settings.controller == ControllerKind::Grbl && self.settings.dialect.is_grbl() && ui.button("Machine Settings…").tip("Read, change, export and import the controller's own settings ($$)").clicked() {
            self.grbl_config.open = true;
        }
        self.macro_buttons(ui);
        let height = (ui.available_height() - 30.0).max(80.0);
        egui::ScrollArea::vertical().max_height(height).stick_to_bottom(true).show(ui, |ui| {
            for line in &self.device.console {
                ui.monospace(line);
            }
            if self.device.console.is_empty() {
                ui.weak("Type a controller command below (e.g. $$ or ?) and press Enter.");
            }
        });
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.console_input).desired_width(ui.available_width() - 60.0).hint_text("Command"));
            let send = (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) | ui.button("Send").clicked();
            if send && !self.console_input.trim().is_empty() && self.device.connected {
                self.device.send(DeviceCmd::Console(self.console_input.trim().to_string()));
                self.console_input.clear();
                r.request_focus();
            }
        });
    }

    /// The Machine Settings (GRBL) window, when open.
    pub fn grbl_config_window(&mut self, ctx: &egui::Context) {
        let name = self.profile_name().to_string();
        self.grbl_config.show(ctx, &mut self.device, &name, &mut self.settings.s_max);
    }

    /// Galvo optical calibration: guided procedure, test pattern, scale helper and distortion terms.
    fn galvo_calibration_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Add / reset test pattern").on_hover_text("Adds a square (field size − 10 mm) with a thirds grid and centre cross to the design on a Calibrate line layer").clicked() {
                self.request_galvo_pattern = true;
            }
            ui.weak("Then set low power on the Calibrate layer, frame, and mark on a scrap sheet.");
        });
        ui.collapsing("Calibration procedure", |ui| {
            ui.label("1. Set Start From to Absolute Coords, mark the test square on a scrap sheet, measure its width and height, and apply the measured values below. Re-mark until both match the design size.");
            ui.label("2. Offset: if the whole pattern sits off-centre on the sheet, adjust Offset X/Y. Positive values move the mark left/up.");
            ui.label("3. Barrel/pincushion: hold a straightedge along a side. If the left/right sides bow outward at their ends, lower Barrel X; if inward, raise it. Barrel Y does the same for the top/bottom sides.");
            ui.label("4. Trapezoid: compare top and bottom widths. If the top is wider, raise Trapezoid X; if the bottom is wider, lower it. If the right side is taller than the left, lower Trapezoid Y; if the left is taller, raise it.");
            ui.label("5. Repeat 1–4 on a fresh mark. HV ratio is a fine X/Y balance; normally leave it at 1.0.");
        });
        ui.horizontal(|ui| {
            ui.label("Design size");
            ui.add(egui::DragValue::new(&mut self.cal_design).range(5.0..=500.0).speed(0.5).suffix(" mm"));
            ui.label("Measured X");
            ui.add(egui::DragValue::new(&mut self.cal_meas_x).range(0.1..=500.0).speed(0.01).suffix(" mm"));
            ui.label("Y");
            ui.add(egui::DragValue::new(&mut self.cal_meas_y).range(0.1..=500.0).speed(0.01).suffix(" mm"));
            if ui.button("Apply scale").on_hover_text("Multiplies Scale X/Y by design ÷ measured; this corrects the current calibration rather than replacing it").clicked() {
                let (dx, dy) = (self.cal_design / self.cal_meas_x, self.cal_design / self.cal_meas_y);
                let g = &mut self.settings.galvo;
                g.scale.0 = (g.scale.0 * dx).clamp(10.0, 500.0);
                g.scale.1 = (g.scale.1 * dy).clamp(10.0, 500.0);
            }
        });
        let g = &mut self.settings.galvo;
        egui::Grid::new("galvo-calibration-grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Scale X / Y").on_hover_text("Corrects size error. A 20 mm square that marks 21.7 mm needs 92.17 %.");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut g.scale.0).range(10.0..=500.0).speed(0.01).suffix(" %"));
                ui.add(egui::DragValue::new(&mut g.scale.1).range(10.0..=500.0).speed(0.01).suffix(" %"));
            });
            ui.end_row();
            ui.label("Offset X / Y").on_hover_text("Shifts the whole field in mm to centre the mark.");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut g.offset.0).range(-100.0..=100.0).speed(0.01).suffix(" mm"));
                ui.add(egui::DragValue::new(&mut g.offset.1).range(-100.0..=100.0).speed(0.01).suffix(" mm"));
            });
            ui.end_row();
            ui.label("Barrel / pincushion X / Y").on_hover_text("GALVODISTOR: 1.0 = none. Above 1.0 expands the sides; below 1.0 pulls them in.");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut g.distor.0).range(0.5..=1.5).speed(0.001));
                ui.add(egui::DragValue::new(&mut g.distor.1).range(0.5..=1.5).speed(0.001));
            });
            ui.end_row();
            ui.label("HV ratio X / Y").on_hover_text("GALVOHORVER: fine X/Y scale balance, 1.0 = none.");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut g.horver.0).range(0.5..=1.5).speed(0.001));
                ui.add(egui::DragValue::new(&mut g.horver.1).range(0.5..=1.5).speed(0.001));
            });
            ui.end_row();
            ui.label("Trapezoid X / Y").on_hover_text("GALVOTRAPEDISTOR: 1.0 = none.");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut g.trapezoid.0).range(0.5..=1.5).speed(0.001));
                ui.add(egui::DragValue::new(&mut g.trapezoid.1).range(0.5..=1.5).speed(0.001));
            });
            ui.end_row();
            ui.label("");
            if ui.button("Reset calibration").clicked() {
                g.scale = (100.0, 100.0);
                g.offset = (0.0, 0.0);
                g.distor = (1.0, 1.0);
                g.horver = (1.0, 1.0);
                g.trapezoid = (1.0, 1.0);
            }
            ui.end_row();
        });
    }

    fn galvo_io_ui(&mut self, ui: &mut egui::Ui) {
        let g = &mut self.settings.galvo;
        egui::Grid::new("galvo-io-grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Red pointer output").on_hover_text("EZCad2 output port wired to the red dot (usually port 8). Disable if the board has no red pointer output.");
            ui.horizontal(|ui| {
                let mut enabled = g.red_pointer_port.is_some();
                if ui.checkbox(&mut enabled, "").changed() {
                    g.red_pointer_port = enabled.then_some(8);
                }
                if let Some(port) = &mut g.red_pointer_port {
                    ui.label("Port");
                    egui::ComboBox::from_id_salt("galvo-red-port").selected_text(port.to_string()).show_ui(ui, |ui| {
                        for p in 0..=15u8 {
                            ui.selectable_value(port, p, p.to_string());
                        }
                    });
                }
            });
            ui.end_row();
            ui.label("Red pointer polarity").on_hover_text("Choose Active low if the red dot is on when the output is low (or stays on with the default high).");
            ui.checkbox(&mut g.red_pointer_active_low, "Active low");
            ui.end_row();
            ui.label("Start input (foot pedal)").on_hover_text("Input port that starts the current job when triggered. BJJCZ/EZCad2 uses ports 0-15 (often 15 for a foot pedal); BSL uses 0-2 and 3 = REMARK.");
            ui.horizontal(|ui| {
                let mut enabled = g.start_input_port.is_some();
                if ui.checkbox(&mut enabled, "").changed() {
                    g.start_input_port = enabled.then_some(15);
                }
                if let Some(port) = &mut g.start_input_port {
                    ui.label("Port");
                    egui::ComboBox::from_id_salt("galvo-start-port").selected_text(port.to_string()).show_ui(ui, |ui| {
                        for p in 0..=15u8 {
                            ui.selectable_value(port, p, p.to_string());
                        }
                    });
                }
            });
            ui.end_row();
            ui.label("Start input polarity");
            ui.checkbox(&mut g.start_input_active_low, "Active low");
            ui.end_row();
        });
        ui.weak("Pedal workflow: first press frames the design, second press marks it, then the next press frames again. Keep the pedal clear while connecting. Output port and polarity apply to BJJCZ/EZCad2 boards; BSL boards use their built-in pilot output.");
    }

    /// The Devices window: controller, connection, origin, speed and work area.
    pub fn devices_window(&mut self, ctx: &egui::Context, open: &mut bool, bed: &mut (f64, f64), units: Units) -> bool {
        let mut bed_changed = false;
        let connected = self.device.connected;
        self.units = units;
        let galvo_before = self.settings.galvo.clone();
        crate::dialogs::centered(ctx, "Devices").open(open).resizable(false).auto_sized().show(ctx, |ui| {
            // A set width: separators fill whatever width the window has, so without it the window
            // stays as wide as it ever was (after editing, or a long message).
            ui.set_width(if self.editing { 560.0 } else { 460.0 });
            self.device_list(ui, connected);
            if !self.has_machine() {
                self.editing = false;
            }
            if self.editing {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("Name");
                    if let Some(p) = self.profiles.get_mut(self.active) {
                        ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(220.0));
                    }
                });
                ui.add_enabled_ui(!connected, |ui| {
                    egui::Grid::new("device-grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                        ui.label("Controller");
                        let mut kind = self.settings.controller;
                        egui::ComboBox::from_id_salt("controller").selected_text(kind.label()).show_ui(ui, |ui| {
                            for k in ControllerKind::ALL {
                                ui.selectable_value(&mut kind, k, k.label());
                            }
                        });
                        if kind != self.settings.controller {
                            self.select_controller(kind);
                        }
                        ui.end_row();
                        match self.settings.controller {
                            ControllerKind::Ruida => {
                                ui.label("Model");
                                egui::ComboBox::from_id_salt("ruida-model").selected_text(self.settings.ruida_model.label()).show_ui(ui, |ui| {
                                    for m in RuidaModel::ALL {
                                        ui.selectable_value(&mut self.settings.ruida_model, m, m.label());
                                    }
                                });
                                ui.end_row();
                                ui.label("Connection");
                                ui.horizontal(|ui| {
                                    ui.radio_value(&mut self.settings.ruida_usb, false, "Ethernet");
                                    ui.radio_value(&mut self.settings.ruida_usb, true, "USB");
                                });
                                ui.end_row();
                                ui.label("Extra axes");
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut self.settings.ruida_z, "Z axis").tip("A table (or head) that moves up and down: adds Z buttons to the Move tab");
                                    ui.checkbox(&mut self.settings.ruida_u, "U axis").tip("A 4th axis: adds U buttons to the Move tab");
                                });
                                ui.end_row();
                                if self.settings.ruida_usb {
                                    self.port_row(ui);
                                } else {
                                    ui.label("IP address");
                                    ui.add(egui::TextEdit::singleline(&mut self.settings.ip).desired_width(140.0));
                                    ui.end_row();
                                }
                            }
                            ControllerKind::Grbl => {
                                ui.label("Firmware");
                                let mut dialect = self.settings.dialect;
                                egui::ComboBox::from_id_salt("dialect").selected_text(dialect.label()).show_ui(ui, |ui| {
                                    for d in Dialect::ALL {
                                        ui.selectable_value(&mut dialect, d, d.label());
                                    }
                                });
                                if dialect != self.settings.dialect {
                                    self.settings.dialect = dialect;
                                    self.settings.s_max = dialect.default_s_max();
                                }
                                ui.end_row();
                                if self.settings.dialect.is_xtool() {
                                    ui.label("");
                                    ui.weak("xTool D1 family over USB: jogs and framing use G1 S0 with M2, position is polled only while idle, and $ settings are not read or written.");
                                    ui.end_row();
                                }
                                ui.label("Connection");
                                ui.horizontal(|ui| {
                                    ui.radio_value(&mut self.settings.network, false, "USB serial");
                                    ui.radio_value(&mut self.settings.network, true, "Network (TCP)");
                                });
                                ui.end_row();
                                if self.settings.network {
                                    ui.label("IP address");
                                    ui.add(egui::TextEdit::singleline(&mut self.settings.ip).desired_width(140.0));
                                    ui.end_row();
                                    ui.label("TCP port");
                                    ui.add(egui::DragValue::new(&mut self.settings.tcp_port).range(1..=65535));
                                    ui.end_row();
                                } else {
                                    self.port_row(ui);
                                    ui.label("Baud rate");
                                    egui::ComboBox::from_id_salt("baud").selected_text(self.settings.baud.to_string()).show_ui(ui, |ui| {
                                        for b in [57_600, 115_200, 230_400, 250_000, 460_800, 921_600] {
                                            ui.selectable_value(&mut self.settings.baud, b, b.to_string());
                                        }
                                    });
                                    ui.end_row();
                                }
                                ui.label("Full-power S value").tip("GRBL: $30 (usually 1000). Marlin: 255. Smoothieware: 1.");
                                ui.add(egui::DragValue::new(&mut self.settings.s_max).range(0.01..=100_000.0));
                                ui.end_row();
                                ui.label("Z axis").tip("The laser can move up and down: layers get a Z offset and a Z step per pass");
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut self.settings.z_axis, "Enabled");
                                    if self.settings.z_axis {
                                        ui.checkbox(&mut self.settings.z_relative, "Relative moves").tip("Move Z only relative to where you focused it, and come back after the job. Off: Z positions are absolute, with 0 at focus.");
                                        ui.checkbox(&mut self.settings.z_reversed, "Reversed").tip("Tick if positive Z moves the laser down (or the bed up)");
                                    }
                                });
                                ui.end_row();
                            }
                            ControllerKind::Galvo => {
                                let g = &mut self.settings.galvo;
                                ui.label("Controller board");
                                egui::ComboBox::from_id_salt("galvo-board").selected_text(g.board.label()).show_ui(ui, |ui| {
                                    for b in GalvoBoard::ALL {
                                        ui.selectable_value(&mut g.board, b, b.label());
                                    }
                                });
                                ui.end_row();
                                ui.label("Laser source");
                                egui::ComboBox::from_id_salt("galvo-source").selected_text(g.source.label()).show_ui(ui, |ui| {
                                    for s in [Source::Fiber, Source::Co2, Source::Uv] {
                                        ui.selectable_value(&mut g.source, s, s.label());
                                    }
                                });
                                ui.end_row();
                                ui.label("Lens field size");
                                if units.drag(ui, &mut g.lens_size, 10.0..=600.0) {
                                    *bed = (g.lens_size, g.lens_size);
                                    bed_changed = true;
                                }
                                ui.end_row();
                                ui.label("Orientation");
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut g.flip_x, "Flip X");
                                    ui.checkbox(&mut g.flip_y, "Flip Y");
                                    ui.checkbox(&mut g.swap_xy, "Swap X/Y");
                                });
                                ui.end_row();
                            }
                            ControllerKind::K40 => {
                                ui.label("Connection");
                                ui.weak("USB (CH341 1a86:5512)");
                                ui.end_row();
                                ui.label("Board");
                                ui.checkbox(&mut self.settings.k40_m3, "M3 Nano");
                                ui.end_row();
                                ui.label("Hardware PWM");
                                ui.horizontal(|ui| {
                                    ui.add_enabled(self.settings.k40_m3, egui::Checkbox::new(&mut self.settings.k40_pwm, "Enabled"));
                                    ui.add_enabled(
                                        self.settings.k40_m3 && self.settings.k40_pwm,
                                        egui::DragValue::new(&mut self.settings.k40_power_scale)
                                            .range(1.0..=50.0)
                                            .speed(1.0)
                                            .suffix(" % max"),
                                    );
                                });
                                ui.end_row();
                            }
                            ControllerKind::Moshi => {
                                let m = &mut self.settings.moshi;
                                ui.label("Connection");
                                ui.weak("USB (CH341 1a86:5512)");
                                ui.end_row();
                                ui.label("Orientation");
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut m.flip_x, "Flip X");
                                    ui.checkbox(&mut m.flip_y, "Flip Y");
                                    ui.checkbox(&mut m.swap_xy, "Swap X/Y");
                                });
                                ui.end_row();
                            }
                            ControllerKind::Newly => {
                                let n = &mut self.settings.newly;
                                ui.label("Connection");
                                ui.weak("USB (0471:0999)");
                                ui.end_row();
                                ui.label("Orientation");
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut n.flip_x, "Flip X");
                                    ui.checkbox(&mut n.flip_y, "Flip Y");
                                    ui.checkbox(&mut n.swap_xy, "Swap X/Y");
                                });
                                ui.end_row();
                                ui.label("Max power");
                                ui.add(egui::DragValue::new(&mut n.max_power).range(1.0..=100.0).speed(1.0).suffix(" %"));
                                ui.end_row();
                                ui.label("PWM");
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut n.pwm_enabled, "Enabled");
                                    ui.add_enabled(n.pwm_enabled, egui::DragValue::new(&mut n.pwm_frequency).range(1..=255).suffix(" kHz"));
                                });
                                ui.end_row();
                                ui.label("Cut / move current");
                                ui.horizontal(|ui| {
                                    ui.add(egui::DragValue::new(&mut n.cut_dc).range(0..=255));
                                    ui.add(egui::DragValue::new(&mut n.move_dc).range(0..=255));
                                });
                                ui.end_row();
                            }
                            ControllerKind::Lp2 => self.port_row(ui),
                        }
                    });
                    if self.settings.controller == ControllerKind::Grbl && self.settings.dialect == Dialect::Custom {
                        ui.collapsing("Custom G-code commands", |ui| self.custom_gcode_editor(ui));
                    }
                    if self.settings.controller == ControllerKind::Grbl {
                        ui.collapsing("Start / end G-code, macros", |ui| self.machine_gcode_editor(ui));
                    }
                    if self.settings.controller != ControllerKind::Lp2 {
                        ui.checkbox(&mut self.settings.home_on_connect, "Home when connecting");
                    }
                });
                // Calibration and I/O stay editable while connected: changes are pushed live below.
                if self.settings.controller == ControllerKind::Galvo {
                    ui.collapsing("Galvo calibration", |ui| self.galvo_calibration_ui(ui));
                    ui.collapsing("Red pointer and start input", |ui| self.galvo_io_ui(ui));
                }
                egui::Grid::new("device-grid-2").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label("Laser spot").tip("The focused beam's width, in mm. Fill previews draw each scan line or contour this wide, so what you see is how wide the burn will be.");
                    units.drag(ui, &mut self.settings.spot_size, 0.01..=5.0);
                    ui.end_row();
                    ui.label("Scanning offset").tip("Shifts every fill/image scan line along its travel direction (mm) to compensate for bidirectional ghosting. Positive moves towards the end of the line; lines and offset fills are unchanged. Preview shows the design.");
                    ui.vertical(|ui| {
                        let so = &mut self.settings.scan_offsets;
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut so.enabled, "Use speed table").tip("Use a table of scanning offsets by layer speed instead of the single offset below");
                            if so.enabled && so.rows.len() < er_job::SCAN_OFFSET_MAX_ROWS && ui.small_button("+ Add row").clicked() {
                                let (speed, offset) = so.rows.last().map(|r| (r.speed + 100.0, r.offset)).unwrap_or((100.0, 0.2));
                                so.rows.push(er_job::ScanOffsetRow { speed, offset });
                            }
                        });
                        if so.enabled {
                            let mut remove = None;
                            egui::Grid::new("scan-offset-table").num_columns(3).spacing([6.0, 3.0]).show(ui, |ui| {
                                ui.weak("Speed (mm/s)");
                                ui.weak("Offset (mm)");
                                ui.label("");
                                ui.end_row();
                                for (i, row) in so.rows.iter_mut().enumerate() {
                                    ui.add(egui::DragValue::new(&mut row.speed).range(1.0..=100_000.0).speed(10.0));
                                    ui.add(egui::DragValue::new(&mut row.offset).range(-20.0..=20.0).speed(0.01));
                                    if ui.small_button("×").tip("Remove this row").clicked() {
                                        remove = Some(i);
                                    }
                                    ui.end_row();
                                }
                            });
                            if let Some(i) = remove {
                                so.rows.remove(i);
                            }
                        } else {
                            ui.add(egui::DragValue::new(&mut self.settings.scan_offset).range(-20.0..=20.0).speed(0.01).suffix(" mm"));
                        }
                    });
                    ui.end_row();
                    ui.label("Fill spacing").tip("Use each layer's own interval, or work it out from the spot: 25 % overlap means each line covers a quarter of the one before, so spacing is 75 % of the spot.");
                    ui.horizontal(|ui| {
                        for m in FillSpacing::ALL {
                            ui.radio_value(&mut self.settings.fill_spacing, m, m.label());
                        }
                        if self.settings.fill_spacing == FillSpacing::Overlap {
                            ui.add(egui::DragValue::new(&mut self.settings.fill_overlap).range(0.0..=95.0).speed(1.0).suffix(" % overlap"));
                            ui.weak(format!("= {:.3} mm", self.settings.fill_interval().unwrap_or_default()));
                        }
                    });
                    ui.end_row();
                    if self.settings.controller == ControllerKind::Lp2 {
                        // A fixed field and speeds set as depth; what's left are the machine's own
                        // settings, sent as soon as one is changed, or when connecting if changed before.
                        let before = self.settings.lp2;
                        lp2_settings_rows(ui, &mut self.settings.lp2);
                        if self.settings.lp2 != before {
                            if connected {
                                self.device.send(DeviceCmd::Lp2Settings(self.settings.lp2));
                            } else {
                                self.lp2_changed = true;
                            }
                        }
                        return;
                    }
                    ui.label("Speed units");
                    ui.horizontal(|ui| {
                        for per in SpeedUnit::ALL {
                            ui.radio_value(&mut self.settings.speed_unit, per, Speed::new(units, per).unit());
                        }
                    });
                    ui.end_row();
                    let speed = Speed::new(units, self.settings.speed_unit);
                    if self.settings.controller == ControllerKind::Galvo {
                        let g = &mut self.settings.galvo;
                        let us = |ui: &mut egui::Ui, v: &mut f64| ui.add(egui::DragValue::new(v).range(-10_000.0..=10_000.0).suffix(" µs"));
                        ui.label("Travel speed");
                        ui.add(speed.edit(&mut g.jump_speed, 10.0..=20_000.0));
                        ui.end_row();
                        ui.label("Framing (red light) speed");
                        ui.add(speed.edit(&mut g.light_speed, 10.0..=20_000.0));
                        ui.end_row();
                        ui.label("Laser on / off delay");
                        ui.horizontal(|ui| {
                            us(ui, &mut g.laser_on_delay);
                            us(ui, &mut g.laser_off_delay);
                        });
                        ui.end_row();
                        ui.label("Polygon delay");
                        us(ui, &mut g.polygon_delay);
                        ui.end_row();
                        ui.label("Jump delay short / long");
                        ui.horizontal(|ui| {
                            us(ui, &mut g.jump_delay_short);
                            us(ui, &mut g.jump_delay_long);
                        });
                        ui.end_row();
                        if g.source == Source::Fiber {
                            ui.label("MOPA pulse width");
                            ui.add(egui::DragValue::new(&mut g.pulse_width).range(0..=500).suffix(" ns")).tip("0 = don't set (Q-switched sources)");
                            ui.end_row();
                        }
                        return;
                    }
                    if self.settings.controller == ControllerKind::Moshi {
                        ui.label("Travel speed");
                        ui.add(speed.edit(&mut self.settings.moshi.travel_speed, 10.0..=256.0));
                        ui.end_row();
                    }
                    if self.settings.controller == ControllerKind::Newly {
                        ui.label("Travel speed");
                        ui.add(speed.edit(&mut self.settings.newly.moving_speed, 1.0..=1000.0));
                        ui.end_row();
                    }
                    if !matches!(self.settings.controller, ControllerKind::K40 | ControllerKind::Moshi | ControllerKind::Newly) {
                        ui.label("Origin");
                        egui::ComboBox::from_id_salt("origin").selected_text(self.settings.origin.label()).show_ui(ui, |ui| {
                            for o in OriginCorner::ALL {
                                ui.selectable_value(&mut self.settings.origin, o, o.label());
                            }
                        });
                        ui.end_row();
                    }
                    ui.label("Work area");
                    ui.horizontal(|ui| {
                        bed_changed |= units.drag(ui, &mut bed.0, 10.0..=5000.0);
                        ui.label("×");
                        bed_changed |= units.drag(ui, &mut bed.1, 10.0..=5000.0);
                    });
                    ui.end_row();
                    ui.label("Rapid speed");
                    ui.add(speed.edit(&mut self.settings.rapid_speed, 10.0..=2000.0));
                    ui.end_row();
                });
            }
            if self.settings.controller == ControllerKind::Galvo {
                ui.weak("On Windows a BJJCZ/EZCad2 board needs the WinUSB driver (install it with Zadig) instead of the EZCad driver; a BSL/DBK2JP board uses its stock Cypress CYUSB3 driver. BSL support uses CtrlBSL by gamerpaddy (WTFPL).");
                let lens = self.settings.galvo.lens_size;
                if *bed != (lens, lens) {
                    *bed = (lens, lens);
                    bed_changed = true;
                }
            }
            if self.settings.controller == ControllerKind::K40 {
                ui.weak("K40 / Lihuiyu: USB CH341 board. On Windows install WinUSB (for example with Zadig) instead of the WCH driver. The M2 Nano has no software power control: set laser power on the machine's knob; layer power is ignored. On an M3 Nano (purple board, firmware >= 2024.01.18g) tick M3 Nano and optionally Hardware PWM: each layer's power is sent as an AT hardware-PWM command, scaled under the max power percentage (keep it modest; the default is 30 %). Maximum speed is 140 mm/s. Click Home after connecting to find the top-left origin.");
            }
            if self.settings.controller == ControllerKind::Moshi {
                ui.weak("Moshiboard (MS10105 V4.XX): USB CH341 board, typically 330 × 210 mm. On Windows install WinUSB (for example with Zadig) instead of the WCH driver. Moshiboards have no software power control: set laser power on the machine's knob; layer power is ignored. Maximum speed is 256 mm/s.");
            }
            if self.settings.controller == ControllerKind::Newly {
                ui.weak("NewlyDraw / Newly controller (USB 0471:0999). On Windows install WinUSB (for example with Zadig). Layer power scales below Max power; the default 20 % max is conservative. The board reports no live position or job status, so EtchRay tracks the last commanded position and reports a job finished once the transfer is accepted. Pause/Resume/Stop send the protocol's ZT/ZG/ZQ commands.");
            }
            if self.settings.controller == ControllerKind::Lp2 {
                ui.weak("The LaserPecker 2 marks a 100 × 100 mm field (100 × 2000 mm with the electric roller). Speeds are set as depth (1-100 %), as in its own app. On Windows it needs the CH340 driver.");
                let field = self.settings.lp2.field();
                if *bed != field {
                    *bed = field;
                    bed_changed = true;
                }
            }
            if bed_changed {
                self.settings.bed = *bed;
            }
            ui.separator();
            ui.horizontal(|ui| {
                if connected {
                    if ui.button("Disconnect").clicked() {
                        self.device.send(DeviceCmd::Disconnect);
                    }
                } else if self.has_machine() && ui.button("Connect").clicked() {
                    self.connect();
                }
                if let Some(msg) = &self.device.message {
                    ui.add(egui::Label::new(egui::RichText::new(msg).weak()).wrap());
                }
            });
        });
        if connected && self.settings.controller == ControllerKind::Galvo && self.settings.galvo != galvo_before {
            self.device.send(DeviceCmd::GalvoSettings(Box::new(self.settings.galvo.clone())));
        }
        if let Some(w) = &mut self.wizard {
            match w.show(ctx, &self.ports, units) {
                WizardOutcome::Open => {}
                WizardOutcome::Cancel => self.wizard = None,
                WizardOutcome::Finish(p) => {
                    self.device.message = Some(format!("Added {}", p.name));
                    self.add_profile(*p);
                    self.wizard = None;
                }
            }
        }
        if let Some(f) = &mut self.finder {
            match f.show(ctx, self.units) {
                FinderOutcome::Open => {}
                FinderOutcome::Close => self.finder = None,
                FinderOutcome::Add(p) => {
                    self.device.message = Some(format!("Added {}", p.name));
                    self.add_profile(*p);
                    self.finder = None;
                }
            }
        }
        bed_changed
    }

    /// The top of the Devices window: the machine list with a summary of the selected one, and
    /// the buttons that add, edit and remove machines.
    fn device_list(&mut self, ui: &mut egui::Ui, connected: bool) {
        self.keep_settings();
        let any = self.has_machine();
        let mut pick = None;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(310.0);
                egui::Frame::group(ui.style()).inner_margin(4.0).show(ui, |ui| {
                    ui.set_width(300.0);
                    egui::ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
                        if !any {
                            ui.add_space(6.0);
                            ui.label("No machines yet.");
                            ui.weak("Plug in a USB laser, switch it on and click Find My Laser, or set one up with Create Manually.");
                            ui.add_space(6.0);
                        }
                        for (i, p) in self.profiles.iter().enumerate() {
                            let selected = i == self.active;
                            let row = egui::Frame::NONE
                                .fill(if selected { ui.visuals().selection.bg_fill.gamma_multiply(0.5) } else { Color32::TRANSPARENT })
                                .corner_radius(3.0)
                                .inner_margin(egui::Margin::symmetric(6, 3))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(egui::RichText::new(&p.name).strong());
                                    ui.weak(device_wizard::subtitle(&p.settings));
                                })
                                .response;
                            let sense = if connected { egui::Sense::hover() } else { egui::Sense::click() };
                            let r = ui.interact(row.rect, ui.scope_id().with(("device-row", i)), sense);
                            if r.clicked() {
                                pick = Some(i);
                            }
                            if r.double_clicked() {
                                self.editing = true;
                            }
                        }
                    });
                });
                ui.add_space(2.0);
                if let Some(p) = self.profiles.get(self.active) {
                    for line in device_wizard::summary(p, self.units) {
                        ui.weak(line);
                    }
                }
                if connected {
                    ui.weak("Disconnect to change machines.");
                }
            });
            ui.vertical(|ui| {
                let full = egui::vec2(140.0, 0.0);
                let button = |ui: &mut egui::Ui, enabled: bool, text: &str, tip: &str| ui.add_enabled(enabled, egui::Button::new(text).min_size(full)).tip(tip).clicked();
                if button(ui, !connected && self.finder.is_none(), "Find My Laser", "Look for lasers over USB or on the network") {
                    self.wizard = None;
                    self.finder = Some(Finder::new());
                }
                if button(ui, !connected && self.wizard.is_none(), "Create Manually", "Add a machine step by step: controller, connection, size and origin") {
                    self.finder = None;
                    self.wizard = Some(Wizard::new());
                }
                if button(ui, !connected, "Import…", "Add machines from a EtchRay device file (.erdev), or a LightBurn device file (.lbdev) or bundle (.lbzip)") {
                    let msg = self.import_devices();
                    if !msg.is_empty() {
                        self.device.message = Some(msg);
                    }
                }
                ui.add_space(6.0);
                let edit_label = if self.editing { "Done Editing" } else { "Edit" };
                if button(ui, !connected && any, edit_label, "Change the selected machine's settings") {
                    self.editing = !self.editing;
                }
                if button(ui, !connected && any, "Duplicate", "Add a copy of the selected machine") {
                    let copy = DeviceProfile { name: format!("{} copy", self.profile_name()), settings: self.settings.clone() };
                    self.add_profile(copy);
                }
                if button(ui, !connected && any, "Remove", "Delete the selected machine from the list") {
                    self.profiles.remove(self.active);
                    self.active = self.active.min(self.profiles.len().saturating_sub(1));
                    self.settings = self.profiles.get(self.active).map(|p| p.settings.clone()).unwrap_or_default();
                    self.pending_bed = Some(self.settings.bed);
                }
                ui.add_space(6.0);
                if button(ui, any, "Export…", "Save the selected machine's settings to a file, to use on another computer or keep as a backup") {
                    let msg = self.export_devices(false);
                    if !msg.is_empty() {
                        self.device.message = Some(msg);
                    }
                }
                if button(ui, self.profiles.len() > 1, "Export All…", "Save every machine in the list to one file") {
                    let msg = self.export_devices(true);
                    if !msg.is_empty() {
                        self.device.message = Some(msg);
                    }
                }
                if button(ui, any, "Export Selected…", "Tick the machines to put in one file, for another computer or the farm") {
                    self.export_pick = Some(vec![true; self.profiles.len()]);
                }
            });
        });
        if let Some(i) = pick {
            self.select_profile(i);
        }
        self.export_window(ui.ctx());
    }

    /// G-code machines: lines around every job, air command, DTR, and macro buttons.
    fn machine_gcode_editor(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.settings;
        egui::Grid::new("machine-gcode").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("Start G-code");
            ui.add(egui::TextEdit::multiline(&mut s.start_gcode).desired_rows(2).code_editor());
            ui.end_row();
            ui.label("End G-code");
            ui.add(egui::TextEdit::multiline(&mut s.end_gcode).desired_rows(2).code_editor());
            ui.end_row();
            ui.label("Options");
            ui.vertical(|ui| {
                ui.checkbox(&mut s.air_m7, "Air assist uses M7 (instead of M8)");
                ui.checkbox(&mut s.dtr, "Raise DTR when connecting").tip("Resets Arduino-based boards. Some machines need this off.");
            });
            ui.end_row();
        });
        ui.label("Macros");
        let mut remove = None;
        for (i, m) in s.macros.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut m.label).desired_width(140.0).hint_text("Label"));
                ui.add(egui::TextEdit::multiline(&mut m.gcode).desired_rows(1).desired_width(160.0).code_editor().hint_text("G-code"));
                if ui.small_button("🗙").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            s.macros.remove(i);
        }
        if ui.button("Add macro").clicked() {
            s.macros.push(Macro { label: format!("Macro {}", s.macros.len() + 1), gcode: String::new() });
        }
    }

    /// Rotary Setup: type, calibration, object size and a one-turn test.
    pub fn rotary_window(&mut self, ctx: &egui::Context, open: &mut bool) {
        let galvo = matches!(self.settings.controller, ControllerKind::Galvo | ControllerKind::Lp2);
        let gcode = self.settings.controller == ControllerKind::Grbl;
        let connected = self.device.connected;
        crate::dialogs::centered(ctx, "Rotary Setup").open(open).resizable(false).show(ctx, |ui| {
            if galvo {
                ui.label("Rotary isn't supported for galvo lasers or the LaserPecker 2 yet.");
                return;
            }
            let r = &mut self.settings.rotary;
            ui.checkbox(&mut r.enabled, egui::RichText::new("Enable rotary").strong());
            egui::Grid::new("rotary-grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Type");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut r.kind, RotaryKind::Roller, "Roller");
                    ui.radio_value(&mut r.kind, RotaryKind::Chuck, "Chuck");
                });
                ui.end_row();
                ui.label("Travel per rotation");
                ui.add(egui::DragValue::new(&mut r.travel_per_rotation).range(1.0..=10_000.0).speed(0.1).suffix(" mm"))
                    .tip("How far the controller moves the rotary's axis for one full turn. Use \"Rotate once\" to check: adjust until it turns exactly 360°.");
                ui.end_row();
                match r.kind {
                    RotaryKind::Roller => {
                        ui.label("Roller diameter");
                        ui.add(egui::DragValue::new(&mut r.roller_diameter).range(1.0..=500.0).speed(0.1).suffix(" mm")).tip("The driven roller, not the object");
                        ui.end_row();
                    }
                    RotaryKind::Chuck => {
                        ui.label("Object diameter");
                        ui.add(egui::DragValue::new(&mut r.object_diameter).range(1.0..=1000.0).speed(0.1).suffix(" mm"))
                            .tip("The object's diameter where it's engraved. Set this or the circumference; the other follows.");
                        ui.end_row();
                        ui.label("Circumference");
                        // Both fields edit the diameter (the one stored value), so the circumference is
                        // shown and typed by converting it to and from the diameter it implies.
                        ui.add(
                            egui::DragValue::new(&mut r.object_diameter)
                                // A tenth of a millimetre of circumference per pixel of drag.
                                .speed(0.1 / std::f64::consts::PI)
                                .range(1.0..=1000.0)
                                .suffix(" mm")
                                .custom_formatter(|diameter, _| circumference_text(diameter))
                                .custom_parser(circumference_to_diameter),
                        )
                        .tip("How far the surface goes round the object. Set this or the diameter above; the other follows.");
                        ui.end_row();
                    }
                }
                if gcode {
                    ui.label("Axis");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut r.axis, RotaryAxis::Y, "Replaces Y").tip("The rotary is wired in place of the Y axis (the usual setup).");
                        ui.radio_value(&mut r.axis, RotaryAxis::A, "A axis (4th axis)").tip("The rotary is a 4th axis on the controller, so G-code turns it with A.");
                        ui.radio_value(&mut r.axis, RotaryAxis::Z, "Z axis").tip("The rotary is plugged into the controller's Z output, so G-code turns it with Z. Only one of the two can use Z, so layer Z offsets are off while this is set.");
                    });
                    ui.end_row();
                }
            });
            ui.weak(match r.kind {
                RotaryKind::Roller => "Roller: the design's height wraps around the object. Set the workpiece diameter for the work area preview.",
                RotaryKind::Chuck => "Chuck: set the object's diameter at the spot being engraved, or its circumference; the other follows.",
            });
            if gcode && r.enabled && r.axis == RotaryAxis::Z && self.settings.z_axis {
                ui.colored_label(ui.visuals().warn_fg_color, "The machine's Z axis is set up for layer Z offsets (Machine Settings). Those are off while the rotary uses Z.");
            }
            ui.separator();
            let (travel, axis) = (r.travel_per_rotation, if gcode { r.axis } else { RotaryAxis::Y });
            ui.horizontal(|ui| {
                if ui.add_enabled(connected, egui::Button::new("Rotate once")).tip("Turns the rotary one full revolution (laser off). It should end exactly where it started.").clicked() {
                    if axis == RotaryAxis::Y {
                        self.device.send(DeviceCmd::JogBy(0.0, travel, self.settings.rapid_speed));
                    } else {
                        let letter = axis.letter();
                        for line in ["G91", &format!("G0 {letter}{travel:.3}"), "G90"] {
                            self.device.send(DeviceCmd::Console(line.to_string()));
                        }
                    }
                }
                ui.weak("Mark the object with a pen line first, then check it comes back round to it.");
            });
        });
    }

    /// Whether the selected machine connects through a serial (USB) port.
    fn uses_serial_port(&self) -> bool {
        match self.settings.controller {
            ControllerKind::Grbl => !self.settings.network,
            ControllerKind::Lp2 => true,
            ControllerKind::Ruida => self.settings.ruida_usb,
            ControllerKind::Galvo | ControllerKind::K40 | ControllerKind::Moshi | ControllerKind::Newly => false,
        }
    }

    /// A drop-down of serial ports for the selected machine. The list is read again each time it's
    /// opened, so a laser plugged in after EtchRay started shows up.
    fn port_combo(&mut self, ui: &mut egui::Ui, id: &str, width: f32, enabled: bool) {
        let current = self.settings.serial_port.clone();
        let missing = !current.is_empty() && !self.ports.contains(&current);
        let shown = if current.is_empty() { "(Choose port)".to_string() } else if missing { format!("{current} (not found)") } else { current.clone() };
        let mut chosen = None;
        let mut refresh = false;
        // A path that is not in the kernel's serial-port list (a pseudo-terminal, a socat bridge,
        // a network serial port) can be typed here and is opened directly on connect.
        let mut typed = current.clone();
        let mut typed_changed = false;
        ui.add_enabled_ui(enabled, |ui| {
            // Truncate within `width`, not within the rest of the row (see `panel`).
            ui.set_max_width(width);
            let r = egui::ComboBox::from_id_salt(id)
                .selected_text(shown.clone())
                .width(width)
                .truncate()
                // Keep the menu open while typing in the path field or refreshing the list;
                // the default closes on any click, including the click that focuses the field.
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    if self.ports.is_empty() {
                        ui.weak("No serial ports found. Is the laser plugged in and switched on?");
                    }
                    for p in &self.ports {
                        if ui.selectable_label(*p == current, p).clicked() {
                            chosen = Some(p.clone());
                            ui.close();
                        }
                    }
                    ui.separator();
                    ui.label("Or type a path");
                    typed_changed |= ui.add(egui::TextEdit::singleline(&mut typed).desired_width(width)).changed();
                    ui.separator();
                    refresh = ui.button("⟳ Look again").clicked();
                });
            refresh |= r.response.clicked();
            r.response.tip(format!("{shown}: the USB (serial) port this laser is plugged into"));
        });
        if refresh {
            self.ports = er_grbl::list_ports();
        }
        if let Some(p) = chosen {
            self.settings.serial_port = p;
        } else if typed_changed {
            self.settings.serial_port = typed;
        }
    }

    /// A "Serial port" grid row (Devices window).
    fn port_row(&mut self, ui: &mut egui::Ui) {
        ui.label("Serial port");
        self.port_combo(ui, "port", 160.0, true);
        ui.end_row();
    }

    fn custom_gcode_editor(&mut self, ui: &mut egui::Ui) {
        let c = &mut self.settings.custom_gcode;
        egui::Grid::new("custom-gcode").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("Job start");
            ui.add(egui::TextEdit::multiline(&mut c.start).desired_rows(2).code_editor());
            ui.end_row();
            ui.label("Job end");
            ui.add(egui::TextEdit::multiline(&mut c.end).desired_rows(2).code_editor());
            ui.end_row();
            ui.label("Power");
            ui.checkbox(&mut c.inline_power, "S value on each move");
            ui.end_row();
            if !c.inline_power {
                ui.label("Laser on / off");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut c.laser_on).desired_width(70.0));
                    ui.add(egui::TextEdit::singleline(&mut c.laser_off).desired_width(70.0));
                });
                ui.end_row();
            }
            ui.label("Air on / off");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut c.air_on).desired_width(70.0));
                ui.add(egui::TextEdit::singleline(&mut c.air_off).desired_width(70.0));
            });
            ui.end_row();
            ui.label("Home");
            ui.add(egui::TextEdit::singleline(&mut c.home).desired_width(150.0));
            ui.end_row();
        });
    }
}

/// Converts a job to machine coordinates (mm) for the device worker.
pub fn to_machine_job(job: &Job, to_machine: impl Fn(Point) -> (f64, f64)) -> Vec<MachineLayer> {
    job.layers
        .iter()
        .map(|l| {
            let machine_paths: Vec<(Vec<(f64, f64)>, f32)> = l.paths.iter().map(|p| (p.points.iter().map(|q| to_machine(*q)).collect(), p.power)).collect();
            // Plain horizontal scan fills can be Ruida scan layers (controller-side acceleration).
            let scan_fill = matches!(l.settings.mode, er_doc::LayerMode::Fill)
                && !l.settings.offset_fill
                && l.settings.scan_angle.abs() < 1e-9
                && !l.settings.cross_hatch
                && l.settings.edge_contours == 0
                && machine_paths.iter().filter(|(_, power)| *power > 0.0).all(|(pts, _)| pts.len() == 2 && (pts[0].1 - pts[1].1).abs() < 1e-6);
            MachineLayer {
                speed: l.settings.speed,
                min_power: l.settings.min_power,
                max_power: l.settings.max_power,
                air_assist: l.settings.air_assist,
                frequency: l.settings.frequency,
                color: l.settings.rgb(l.index),
                raster: matches!(l.settings.mode, er_doc::LayerMode::Fill | er_doc::LayerMode::Image),
                scan_fill,
                passes: l.settings.passes.max(1),
                interval: l.settings.interval,
                z_offset: l.settings.z_offset,
                z_step: l.settings.z_step,
                delay_on: l.settings.delay_on,
                delay_off: l.settings.delay_off,
                paths: machine_paths,
            }
        })
        .collect()
}

#[cfg(test)]
mod rotary_tests {
    use super::*;

    #[test]
    fn work_offset_shifts_the_physical_bounds_check() {
        let corners = [(0.0, 0.0), (381.0, 305.0), (0.0, 305.0), (381.0, 305.0)];
        assert!(!Laser::placement_outside(&corners, (0.0, 0.0), (381.0, 305.0), false));
        assert!(Laser::placement_outside(&corners, (5.0, 0.0), (381.0, 305.0), false));
        assert!(Laser::placement_outside(&corners, (0.0, -5.0), (381.0, 305.0), false));
        assert!(!Laser::placement_outside(&corners, (0.0, -5.0), (381.0, 305.0), true));
    }

    #[test]
    fn circumference_and_diameter_follow_each_other() {
        // Displayed from the diameter, and typed back as the diameter it implies.
        assert_eq!(circumference_text(80.0), "251.3");
        let diameter = circumference_to_diameter("251.3").unwrap();
        assert!((diameter * std::f64::consts::PI - 251.3).abs() < 1e-9, "{diameter}");
        assert_eq!(circumference_text(diameter), "251.3");
        // As forgiving as egui's own number fields.
        assert_eq!(circumference_to_diameter(" 251.3 "), circumference_to_diameter("251.3"));
        assert_eq!(circumference_to_diameter("abc"), None);
        assert_eq!(circumference_to_diameter("251,3"), None);
    }

    #[test]
    fn rotary_migration_and_roundtrip() {
        let old: Rotary = serde_json::from_str(r#"{"enabled":true,"kind":"Chuck","a_axis":true,"object_diameter":90.0}"#).unwrap();
        assert_eq!(old.axis, RotaryAxis::A);
        assert_eq!(old.object_diameter, 90.0);
        assert_eq!(old.kind, RotaryKind::Chuck);
        assert_eq!(old.facing, RotaryFacing::Horizontal);
        assert_eq!(old.orientation, RotaryOrientation::Forward);
        assert_eq!(old.workpiece_height, 100.0);
        let plain: Rotary = serde_json::from_str(r#"{"kind":"Roller"}"#).unwrap();
        assert_eq!(plain.axis, RotaryAxis::Y);
        assert_eq!(plain.travel_per_rotation, 100.0);
        let z = Rotary { axis: RotaryAxis::Z, enabled: true, ..Rotary::default() };
        let text = serde_json::to_string(&z).unwrap();
        assert!(text.contains("\"axis\":\"Z\""), "{text}");
        assert!(!text.contains("a_axis"), "{text}");
        assert_eq!(serde_json::from_str::<Rotary>(&text).unwrap().axis, RotaryAxis::Z);
    }

    #[test]
    fn rotary_project_settings_round_trip_and_apply() {
        let r = Rotary {
            enabled: true,
            object_diameter: 75.0,
            workpiece_height: 180.0,
            facing: RotaryFacing::Vertical,
            orientation: RotaryOrientation::Reverse,
            ..Rotary::default()
        };
        let project = r.to_project();
        assert!(project.enabled);
        assert!((project.circumference - 75.0 * std::f64::consts::PI).abs() < 1e-9);
        assert_eq!(project.height, Some(180.0));
        assert_eq!(project.direction, er_doc::RotaryDirection::Vertical);
        assert_eq!(project.orientation, er_doc::RotaryOrientation::Reverse);
        let mut applied = Rotary::default();
        applied.apply_project(&project);
        assert!(applied.enabled);
        assert!((applied.object_diameter - 75.0).abs() < 1e-9);
        assert_eq!(applied.workpiece_height, 180.0);
        assert_eq!(applied.facing, RotaryFacing::Vertical);
        assert_eq!(applied.orientation, RotaryOrientation::Reverse);

        // A disabled rotary does not save or overwrite the height.
        let disabled = Rotary { enabled: false, object_diameter: 60.0, workpiece_height: 222.0, ..Rotary::default() };
        let project = disabled.to_project();
        assert!(!project.enabled);
        assert_eq!(project.height, None);
        let mut applied = Rotary { workpiece_height: 150.0, ..Rotary::default() };
        applied.apply_project(&project);
        assert!(!applied.enabled);
        assert!((applied.object_diameter - 60.0).abs() < 1e-9);
        assert_eq!(applied.workpiece_height, 150.0);
    }

    #[test]
    fn live_head_uses_the_selected_rotary_axis() {
        let s = crate::device::MachineStatus { x: 10.0, y: 20.0, z: 30.0, a: Some(40.0), wco: None, state: "Run".into() };
        assert_eq!(machine_point_for_rotary(false, RotaryAxis::Z, &s), (10.0, 20.0));
        assert_eq!(machine_point_for_rotary(true, RotaryAxis::Y, &s), (10.0, 20.0));
        assert_eq!(machine_point_for_rotary(true, RotaryAxis::Z, &s), (10.0, 30.0));
        assert_eq!(machine_point_for_rotary(true, RotaryAxis::A, &s), (10.0, 40.0));
        let no_a = crate::device::MachineStatus { a: None, ..s };
        assert_eq!(machine_point_for_rotary(true, RotaryAxis::A, &no_a), (10.0, 20.0));
    }

    #[test]
    fn job_placement_maps_a_live_head_position_back_to_the_design() {
        let cfg = MachineConfig { bed: (210.0, 220.0), origin: OriginCorner::BottomLeft, rapid_speed: 300.0 };
        let rot = JobPlacement { cfg, swapped: false, rotary: Some((1.637, 150.0)), offset: (40.0, -12.0) };
        for p in [Point::new(0.0, 0.0), Point::new(50.0, 80.0), Point::new(210.0, 220.0)] {
            let back = rot.to_design(rot.to_machine(p));
            assert!((back.x - p.x).abs() < 1e-9 && (back.y - p.y).abs() < 1e-9, "{p:?} -> {back:?}");
        }
        let vert = JobPlacement { cfg, swapped: true, rotary: Some((0.8, 100.0)), offset: (-5.0, 25.0) };
        for p in [Point::new(10.0, 20.0), Point::new(180.0, 90.0)] {
            let back = vert.to_design(vert.to_machine(p));
            assert!((back.x - p.x).abs() < 1e-9 && (back.y - p.y).abs() < 1e-9, "{p:?} -> {back:?}");
        }
    }

    #[test]
    fn progress_times_recalculate_from_progress_fraction() {
        // 60% done after 12:20: the whole job will take 20:33, so 8:13 remains.
        let (total, left) = progress_times(740.0, 0.6, Some(1200.0)).unwrap();
        assert!((total - 740.0 / 0.6).abs() < 1e-3, "{total}");
        assert!((left - (total - 740.0)).abs() < 1e-9, "{left}");
        // Before 2% progress, use the initial estimate.
        let (total, left) = progress_times(10.0, 0.0, Some(1200.0)).unwrap();
        assert_eq!(total, 1200.0);
        assert_eq!(left, 1190.0);
        // At 100%, the total has grown with the actual elapsed time and nothing remains.
        let (total, left) = progress_times(1800.0, 1.0, Some(1200.0)).unwrap();
        assert_eq!(total, 1800.0);
        assert_eq!(left, 0.0);
    }

    #[test]
    fn completion_time_is_the_local_clock_time() {
        use chrono::TimeZone as _;
        let now = chrono::Local.with_ymd_and_hms(2026, 12, 23, 7, 55, 0).single().expect("local time");
        assert_eq!(completion_time(now, 5.0 * 60.0), "08:00");
        assert_eq!(completion_time(now, 0.0), "07:55");
    }

    #[test]
    fn gcode_options_follow_rotary_enabled_changes() {
        let mut laser = Laser::new(None, Some(LaserSettings::default()), crate::device::Device::spawn(egui::Context::default()));
        laser.settings.controller = ControllerKind::Grbl;
        laser.settings.rotary.enabled = true;
        laser.settings.rotary.axis = RotaryAxis::A;
        assert_eq!(laser.gcode_options().rotary_axis, RotaryAxis::A);
        laser.settings.rotary.enabled = false;
        assert_eq!(laser.gcode_options().rotary_axis, RotaryAxis::Y);
    }

    #[test]
    fn rotary_workarea_follows_diameter_height_and_facing() {
        let mut r = Rotary { object_diameter: 80.0, workpiece_height: 120.0, ..Rotary::default() };
        let circumference = 80.0 * std::f64::consts::PI;
        let (w, h) = r.workarea();
        assert!((w - 120.0).abs() < 1e-9 && (h - circumference).abs() < 1e-9, "{w} × {h}");
        r.facing = RotaryFacing::Vertical;
        let (w, h) = r.workarea();
        assert!((w - circumference).abs() < 1e-9 && (h - 120.0).abs() < 1e-9, "{w} × {h}");
        r.orientation = RotaryOrientation::Reverse;
        let text = serde_json::to_string(&r).unwrap();
        let back: Rotary = serde_json::from_str(&text).unwrap();
        assert_eq!(back, r);
        assert_eq!(back.orientation, RotaryOrientation::Reverse);
    }
}

#[cfg(test)]
mod device_file_tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let profile = DeviceProfile { name: "Sim".into(), settings: LaserSettings::default() };
        device_file(&[profile]).into_bytes()
    }

    #[test]
    fn both_extensions_open_a_device_file() {
        for name in ["machines.erdev", "machines.bcdev"] {
            let (devices, problems) = devices_from_file(name, &sample()).expect(name);
            assert_eq!(devices.len(), 1, "{name}");
            assert!(problems.is_empty(), "{name}");
        }
    }
}
