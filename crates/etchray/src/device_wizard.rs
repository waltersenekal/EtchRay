//! Adding machines: the step-by-step "Create Manually" wizard and the "Find My Laser" USB scan.

use crate::tips::Tip;
use crate::laser::{ControllerKind, DeviceProfile, LaserSettings};
use crate::units::{Speed, SpeedUnit, Units};
use er_grbl::Dialect;
use er_job::OriginCorner;
use er_ruida::RuidaModel;
use eframe::egui;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The controllers offered in the wizard: a family, the G-code flavour, and a short description.
const CHOICES: [(ControllerKind, Dialect, &str, &str); 12] = [
    (ControllerKind::Grbl, Dialect::Grbl, "GRBL", "Most diode lasers and hobby CNC boards (GRBL 1.1 or later, laser mode)"),
    (ControllerKind::Grbl, Dialect::GrblM3, "GRBL-M3", "GRBL boards without variable-power laser mode, or older GRBL"),
    (ControllerKind::Grbl, Dialect::Marlin, "Marlin", "3D-printer style boards running Marlin firmware"),
    (ControllerKind::Grbl, Dialect::Smoothieware, "Smoothieware", "Smoothieboard and other boards running Smoothieware"),
    (ControllerKind::Grbl, Dialect::XTool, "xTool (USB)", "xTool D1 family diode lasers over USB: no $J= jogs, status polled only while idle, motion runs after M2"),
    (ControllerKind::Grbl, Dialect::Custom, "Custom G-code", "Any other G-code controller: you set the commands"),
    (ControllerKind::Ruida, Dialect::Grbl, "Ruida", "CO₂ lasers with a Ruida DSP controller (RDC644x, 654x, 634x…), over Ethernet or USB"),
    (ControllerKind::Galvo, Dialect::Grbl, "Galvo (BJJCZ / BSL board)", "Fiber, UV and CO₂ galvo markers with a BJJCZ/EZCad2 or BSL/DBK2JP USB board"),
    (ControllerKind::K40, Dialect::Grbl, "K40 (Lihuiyu M2/M3 Nano)", "The common K40 CO₂ laser with an M2 or M3 Nano / Lihuiyu USB controller (LHYMICRO-GL). M2 power is set on the machine's knob; M3 Nano supports optional hardware PWM."),
    (ControllerKind::Moshi, Dialect::Grbl, "Moshiboard (MS10105)", "Older CO₂ lasers with a Moshiboard MS10105 V4.XX CH341 USB controller. Power is set on the machine's knob."),
    (ControllerKind::Newly, Dialect::Grbl, "NewlyDraw / Newly", "Older CO₂ lasers running NewlyDraw software (USB 0471:0999). Layer power scales under the controller's max power; PWM is optional."),
    (ControllerKind::Lp2, Dialect::Grbl, "LaserPecker 2", "The LaserPecker LP2 over USB. Other LaserPecker models use GRBL (or import their LightBurn device file)."),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Controller,
    Connection,
    Address,
    Name,
    Origin,
    Summary,
}

/// The "Create Manually" wizard.
pub struct Wizard {
    step: Step,
    choice: usize,
    pub settings: LaserSettings,
    pub name: String,
    /// The result of "Check connection" (running while the receiver is set).
    check: Option<mpsc::Receiver<Result<String, String>>>,
    check_result: Option<Result<String, String>>,
    /// Reading the work area from the chosen port (running while the receiver is set).
    read_size: Option<mpsc::Receiver<Option<(f64, f64)>>>,
    read_size_result: Option<Option<(f64, f64)>>,
}

/// What the wizard asks of the Devices window this frame.
pub enum WizardOutcome {
    Open,
    Cancel,
    Finish(Box<DeviceProfile>),
}

impl Wizard {
    pub fn new() -> Self {
        let mut w = Self { step: Step::Controller, choice: 0, settings: LaserSettings::default(), name: String::new(), check: None, check_result: None, read_size: None, read_size_result: None };
        w.apply_choice();
        w
    }

    /// Puts the chosen controller's usual settings in place.
    fn apply_choice(&mut self) {
        let (kind, dialect, label, _) = CHOICES[self.choice];
        self.read_size = None;
        self.read_size_result = None;
        let s = &mut self.settings;
        s.controller = kind;
        s.dialect = dialect;
        s.s_max = dialect.default_s_max();
        s.origin = kind.default_origin();
        s.speed_unit = kind.default_speed_unit();
        match kind {
            ControllerKind::Grbl => s.bed = (400.0, 400.0),
            ControllerKind::Ruida => s.bed = (600.0, 400.0),
            ControllerKind::Galvo => s.bed = (s.galvo.lens_size, s.galvo.lens_size),
            ControllerKind::K40 => {
                s.bed = (300.0, 200.0);
                s.home_on_connect = true;
            }
            ControllerKind::Moshi => {
                s.bed = (330.0, 210.0);
                s.home_on_connect = true;
            }
            ControllerKind::Newly => {
                s.bed = (310.0, 220.0);
                s.home_on_connect = true;
            }
            ControllerKind::Lp2 => s.bed = s.lp2.field(),
        }
        self.name = label.to_string();
    }

    /// The steps for the chosen controller, in order.
    fn steps(&self) -> Vec<Step> {
        let mut steps = vec![Step::Controller];
        if self.settings.controller == ControllerKind::Ruida {
            steps.push(Step::Connection);
        }
        if !matches!(self.settings.controller, ControllerKind::Galvo | ControllerKind::K40 | ControllerKind::Moshi | ControllerKind::Newly) {
            steps.push(Step::Address);
        }
        steps.push(Step::Name);
        if matches!(self.settings.controller, ControllerKind::Ruida | ControllerKind::Grbl) {
            steps.push(Step::Origin);
        }
        steps.push(Step::Summary);
        steps
    }

    /// Why the current step can't be left yet, if it can't.
    fn blocker(&self) -> Option<&'static str> {
        match self.step {
            Step::Address if self.settings.controller == ControllerKind::Ruida && !self.settings.ruida_usb && self.settings.ip.trim().parse::<Ipv4Addr>().is_err() => {
                Some("Enter the controller's IP address, e.g. 192.168.1.100")
            }
            Step::Name if self.name.trim().is_empty() => Some("Give the machine a name"),
            _ => None,
        }
    }

    /// The finished machine.
    pub fn profile(&self) -> DeviceProfile {
        let mut settings = self.settings.clone();
        settings.ip = settings.ip.trim().to_string();
        if settings.controller == ControllerKind::Galvo {
            settings.bed = (settings.galvo.lens_size, settings.galvo.lens_size);
        }
        if let Some(field) = settings.fixed_field() {
            settings.bed = field;
        }
        DeviceProfile { name: self.name.trim().to_string(), settings }
    }

    /// Shows the wizard window. `ports` lists the serial ports present.
    pub fn show(&mut self, ctx: &egui::Context, ports: &[String], units: Units) -> WizardOutcome {
        if let Some(rx) = &self.check
            && let Ok(r) = rx.try_recv()
        {
            self.check_result = Some(r);
            self.check = None;
        }
        if let Some(rx) = &self.read_size
            && let Ok(area) = rx.try_recv()
        {
            if let Some((w, h)) = area {
                self.settings.bed = (w, h);
            }
            self.read_size_result = Some(area);
            self.read_size = None;
        }
        if self.check.is_some() || self.read_size.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let mut outcome = WizardOutcome::Open;
        let mut open = true;
        let steps = self.steps();
        let at = steps.iter().position(|s| *s == self.step).unwrap_or(0);
        crate::dialogs::centered(ctx, "New Machine").open(&mut open).resizable(false).auto_sized().collapsible(false).show(ctx, |ui| {
            // A set width, so long text wraps instead of widening the window.
            ui.set_width(440.0);
            ui.weak(format!("Step {} of {}", at + 1, steps.len()));
            ui.add_space(4.0);
            match self.step {
                Step::Controller => self.controller_step(ui),
                Step::Connection => {
                    ui.heading("How is it connected?");
                    ui.radio_value(&mut self.settings.ruida_usb, false, "Ethernet (network cable or Wi-Fi bridge)");
                    ui.radio_value(&mut self.settings.ruida_usb, true, "USB cable");
                    ui.add_space(4.0);
                    ui.weak("Ethernet is more reliable for long jobs. Over USB the controller shows up as a serial port.");
                }
                Step::Address => self.address_step(ui, ports),
                Step::Name => {
                    ui.heading("Name, size and units");
                    egui::Grid::new("wizard-name").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                        ui.label("Name");
                        ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(220.0));
                        ui.end_row();
                        if self.settings.controller == ControllerKind::Galvo {
                            ui.label("Lens field size");
                            units.drag(ui, &mut self.settings.galvo.lens_size, 10.0..=600.0);
                            ui.end_row();
                        } else if let Some((w, h)) = self.settings.fixed_field() {
                            ui.label("Marking field");
                            ui.label(format!("{} × {}", units.format(w), units.format(h)));
                            ui.end_row();
                        } else {
                            ui.label("Work area");
                            ui.horizontal(|ui| {
                                units.drag(ui, &mut self.settings.bed.0, 10.0..=5000.0);
                                ui.label("×");
                                units.drag(ui, &mut self.settings.bed.1, 10.0..=5000.0);
                                if self.settings.controller == ControllerKind::Grbl && self.settings.dialect.is_grbl() && !self.settings.serial_port.is_empty() {
                                    let button = egui::Button::new(if self.read_size.is_some() { "Reading…" } else { "Read from machine" });
                                    if ui.add_enabled(self.read_size.is_none(), button).tip("Read the work area from the controller's own settings ($130 × $131)").clicked() {
                                        self.read_work_area();
                                    }
                                }
                            });
                            ui.end_row();
                        }
                        if self.settings.controller == ControllerKind::Lp2 {
                            return;
                        }
                        ui.label("Speeds in");
                        ui.horizontal(|ui| {
                            for (per, usual) in [(SpeedUnit::PerSecond, "usual for CO₂ and galvo"), (SpeedUnit::PerMinute, "usual for diode")] {
                                ui.radio_value(&mut self.settings.speed_unit, per, Speed::new(units, per).unit()).tip(usual);
                            }
                        });
                        ui.end_row();
                    });
                    ui.add_space(4.0);
                    match self.read_size_result {
                        Some(Some((w, h))) => {
                            ui.weak(format!("Read {} × {} from the machine.", units.format(w), units.format(h)));
                        }
                        Some(None) => {
                            ui.colored_label(ui.visuals().warn_fg_color, "The machine didn't report its work area; set it here instead.");
                        }
                        None => {}
                    }
                    if self.settings.controller != ControllerKind::Lp2 {
                        ui.weak("Speeds can be shown per second or per minute; it only changes the display. Millimetres or inches is set under View.");
                    }
                    ui.weak(match self.settings.controller {
                        ControllerKind::Galvo => "The size of the square the lens can mark, as printed on the lens (e.g. 110 mm).",
                        ControllerKind::Ruida => "Width × height the head can travel. A Ruida reports its own size when it connects.",
                        ControllerKind::Grbl if self.settings.dialect.is_grbl() => "Width × height the head can travel. Read from the controller ($130 × $131), or type it.",
                        ControllerKind::Grbl if self.settings.dialect.is_xtool() => "Width × height the head can travel. xTool does not report $ settings reliably, so type it.",
                        ControllerKind::Grbl => "Width × height the head can travel.",
                        ControllerKind::K40 => "The K40's usable area is usually about 300 × 200 mm; enter the size you want jobs checked against.",
                        ControllerKind::Moshi => "The Moshiboard's common bed is about 330 × 210 mm; enter the size you want jobs checked against.",
                        ControllerKind::Newly => "Newly machines range from about 310 × 220 mm to much larger beds; enter the size you want jobs checked against.",
                        ControllerKind::Lp2 => "Speeds are set as depth (1-100 %), as in the LaserPecker app: deeper is slower.",
                    });
                }
                Step::Origin => {
                    ui.heading("Where is the origin?");
                    ui.label("The corner the head goes to when it homes (where X and Y are 0):");
                    ui.add_space(4.0);
                    egui::Grid::new("wizard-origin").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                        for row in OriginCorner::ALL.chunks(2) {
                            for &o in row {
                                ui.radio_value(&mut self.settings.origin, o, o.label());
                            }
                            ui.end_row();
                        }
                    });
                    ui.add_space(6.0);
                    ui.checkbox(&mut self.settings.home_on_connect, "Home the machine when connecting");
                    ui.weak("Most diode lasers have the origin at the front left; most CO₂ lasers at the back right.");
                }
                Step::Summary => {
                    ui.heading("Ready to add");
                    for line in summary(&self.profile(), units) {
                        ui.label(line);
                    }
                    ui.add_space(4.0);
                    ui.weak("Everything can be changed later with Edit in the Devices window.");
                }
            }
            ui.add_space(8.0);
            ui.separator();
            let blocker = self.blocker();
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    outcome = WizardOutcome::Cancel;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.step == Step::Summary {
                        if ui.button(egui::RichText::new("Finish").strong()).clicked() {
                            outcome = WizardOutcome::Finish(Box::new(self.profile()));
                        }
                    } else if ui.add_enabled(blocker.is_none(), egui::Button::new("Next  ›")).clicked() {
                        self.step = steps[(at + 1).min(steps.len() - 1)];
                    }
                    if ui.add_enabled(at > 0, egui::Button::new("‹  Back")).clicked() {
                        self.step = steps[at - 1];
                    }
                    if let Some(why) = blocker {
                        ui.weak(why);
                    }
                });
            });
        });
        if !open {
            outcome = WizardOutcome::Cancel;
        }
        outcome
    }

    fn controller_step(&mut self, ui: &mut egui::Ui) {
        ui.heading("What controller does the laser have?");
        ui.add_space(4.0);
        let mut picked = None;
        for (i, (_, _, label, about)) in CHOICES.iter().enumerate() {
            let r = ui.radio(self.choice == i, egui::RichText::new(*label).strong());
            ui.indent(("about", i), |ui| ui.weak(*about));
            if r.clicked() {
                picked = Some(i);
            }
        }
        if let Some(i) = picked
            && i != self.choice
        {
            self.choice = i;
            self.apply_choice();
        }
    }

    /// Reads the work area from the chosen port in the background, filling it in when it arrives.
    fn read_work_area(&mut self) {
        let (port, baud, dialect, dtr) = (self.settings.serial_port.clone(), self.settings.baud, self.settings.dialect, self.settings.dtr);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let area = er_grbl::Grbl::open(&port, baud, dialect, er_grbl::CustomGcode::default(), dtr)
                .ok()
                .and_then(|mut g| g.read_settings().0.ok())
                .and_then(|s| er_grbl::settings::work_area(&s));
            let _ = tx.send(area);
        });
        self.read_size = Some(rx);
        self.read_size_result = None;
    }

    fn address_step(&mut self, ui: &mut egui::Ui, ports: &[String]) {
        let s = &mut self.settings;
        let ethernet = s.controller == ControllerKind::Ruida && !s.ruida_usb;
        if ethernet {
            ui.heading("Controller IP address");
            egui::Grid::new("wizard-ip").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("IP address");
                ui.add(egui::TextEdit::singleline(&mut s.ip).desired_width(140.0));
                ui.end_row();
                ui.label("Model");
                egui::ComboBox::from_id_salt("wizard-model").selected_text(s.ruida_model.label()).show_ui(ui, |ui| {
                    for m in RuidaModel::ALL {
                        ui.selectable_value(&mut s.ruida_model, m, m.label());
                    }
                });
                ui.end_row();
            });
            ui.weak("On the controller's panel: Menu → System Settings → Network shows the address. The computer must be on the same network.");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let ip = s.ip.trim().parse::<Ipv4Addr>();
                if ui.add_enabled(ip.is_ok() && self.check.is_none(), egui::Button::new("Check connection")).clicked()
                    && let Ok(ip) = ip
                {
                    let model = s.ruida_model;
                    let (tx, rx) = mpsc::channel();
                    std::thread::spawn(move || {
                        let r = er_ruida::Controller::connect(ip, model).and_then(|c| c.card_id()).map(|id| format!("The controller answered (card ID {id:X})")).map_err(|e| format!("No answer: {e}"));
                        let _ = tx.send(r);
                    });
                    self.check = Some(rx);
                    self.check_result = None;
                }
                if self.check.is_some() {
                    ui.spinner();
                    ui.weak("Checking…");
                }
                match &self.check_result {
                    Some(Ok(m)) => {
                        ui.colored_label(egui::Color32::from_rgb(60, 170, 80), m);
                    }
                    Some(Err(m)) => {
                        ui.colored_label(ui.visuals().warn_fg_color, m);
                    }
                    None => {}
                }
            });
            return;
        }
        ui.heading("Which port?");
        egui::Grid::new("wizard-port").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Serial port");
            let shown = if s.serial_port.is_empty() { "(Choose later)".to_string() } else { s.serial_port.clone() };
            let mut changed = false;
            egui::ComboBox::from_id_salt("wizard-port").selected_text(shown).width(160.0).show_ui(ui, |ui| {
                changed |= ui.selectable_value(&mut s.serial_port, String::new(), "(Choose later)").changed();
                for p in ports {
                    changed |= ui.selectable_value(&mut s.serial_port, p.clone(), p).changed();
                }
            });
            if changed {
                // A size read from the old port no longer applies.
                self.read_size_result = None;
            }
            ui.end_row();
            // Pseudo-terminals (simulators, socat) and network serial bridges are not in the
            // list above, so let the path be typed. The app opens it directly.
            ui.label("Or type a port");
            let typed = ui.add(egui::TextEdit::singleline(&mut s.serial_port).desired_width(200.0));
            if typed.changed() {
                self.read_size_result = None;
            }
            ui.end_row();
            if s.controller == ControllerKind::Grbl {
                ui.label("Baud rate");
                egui::ComboBox::from_id_salt("wizard-baud").selected_text(s.baud.to_string()).show_ui(ui, |ui| {
                    for b in [57_600, 115_200, 230_400, 250_000, 460_800, 921_600] {
                        ui.selectable_value(&mut s.baud, b, b.to_string());
                    }
                });
                ui.end_row();
            } else if s.controller == ControllerKind::Ruida {
                ui.label("Model");
                egui::ComboBox::from_id_salt("wizard-model").selected_text(s.ruida_model.label()).show_ui(ui, |ui| {
                    for m in RuidaModel::ALL {
                        ui.selectable_value(&mut s.ruida_model, m, m.label());
                    }
                });
                ui.end_row();
            }
        });
        ui.weak(if s.controller == ControllerKind::Lp2 {
            "The port can also be picked in the Laser panel each time you connect. The LaserPecker 2 shows up as a CH340 serial port."
        } else {
            "The port can also be picked in the Laser panel each time you connect. Most GRBL boards use 115200 baud."
        });
    }
}

/// One-line descriptions of a machine, for the device list and the wizard's last step.
pub fn summary(p: &DeviceProfile, units: Units) -> Vec<String> {
    let s = &p.settings;
    let port = |p: &str| if p.is_empty() { "port chosen when connecting".to_string() } else { p.to_string() };
    let connection = match s.controller {
        ControllerKind::Ruida if s.ruida_usb => format!("Ruida ({}) over USB, {}", s.ruida_model.label(), port(&s.serial_port)),
        ControllerKind::Ruida => format!("Ruida ({}) over Ethernet at {}", s.ruida_model.label(), s.ip),
        ControllerKind::Grbl if s.network => format!("{} over network, {}:{}", s.dialect.label(), s.ip, s.tcp_port),
        ControllerKind::Grbl => format!("{} over USB, {} at {} baud", s.dialect.label(), port(&s.serial_port), s.baud),
        ControllerKind::Galvo => format!("Galvo ({}) over USB", s.galvo.source.label()),
        ControllerKind::K40 => "K40 / Lihuiyu M2/M3 Nano over USB".into(),
        ControllerKind::Moshi => "Moshiboard (MS10105) over USB".into(),
        ControllerKind::Newly => "NewlyDraw / Newly over USB".into(),
        ControllerKind::Lp2 => format!("LaserPecker 2 over USB, {}", port(&s.serial_port)),
    };
    let size = if s.controller == ControllerKind::Galvo {
        format!("{} lens field", units.format(s.galvo.lens_size))
    } else if let Some((w, h)) = s.fixed_field() {
        format!("{} × {} marking field", units.format(w), units.format(h))
    } else {
        format!("{} × {} work area, origin at {}", units.format(s.bed.0), units.format(s.bed.1), s.origin.label().to_lowercase())
    };
    let speeds = if s.controller == ControllerKind::Lp2 { "Speeds set as depth (%)".to_string() } else { format!("Speeds in {}", Speed::new(units, s.speed_unit).unit()) };
    let mut lines = vec![connection, size, speeds];
    if s.home_on_connect {
        lines.push("Homes when connecting".into());
    }
    lines
}

/// The family and type shown under a machine's name in the list, e.g. "Ruida · DSP".
pub fn subtitle(s: &LaserSettings) -> String {
    match s.controller {
        ControllerKind::Ruida => format!("Ruida · {}", if s.ruida_usb { "USB" } else { "Ethernet" }),
        ControllerKind::Grbl if s.network => format!("{} · Network", s.dialect.label()),
        ControllerKind::Grbl => format!("{} · G-code", s.dialect.label()),
        ControllerKind::Galvo => format!("Galvo · {} board", s.galvo.board.label()),
        ControllerKind::K40 => "K40 · Lihuiyu M2/M3 Nano".into(),
        ControllerKind::Moshi => "Moshi · MS10105".into(),
        ControllerKind::Newly => "Newly · USB".into(),
        ControllerKind::Lp2 => "LaserPecker 2 · USB".into(),
    }
}

/// A controller found by the scan.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub port: String,
    /// True when found over the network rather than a USB serial port.
    pub network: bool,
    /// Network address and port, when `network` is true.
    pub ip: String,
    pub network_port: u16,
    pub controller: ControllerKind,
    pub dialect: Dialect,
    pub baud: u32,
    pub ruida_model: RuidaModel,
    /// What the controller called itself.
    pub info: String,
    /// Work area (mm) the controller reported, e.g. GRBL's `$130` × `$131`.
    pub bed: Option<(f64, f64)>,
    /// False for an "Other" service that answered but wasn't a supported controller.
    pub addable: bool,
}

impl Found {
    /// A new machine for this controller, with its usual settings.
    pub fn profile(&self) -> DeviceProfile {
        let mut s = LaserSettings {
            controller: self.controller,
            dialect: self.dialect,
            serial_port: if self.network { String::new() } else { self.port.clone() },
            baud: self.baud,
            ruida_model: self.ruida_model,
            ..LaserSettings::default()
        };
        s.origin = self.controller.default_origin();
        s.s_max = self.dialect.default_s_max();
        s.speed_unit = self.controller.default_speed_unit();
        if self.controller == ControllerKind::Ruida {
            if self.network {
                s.ruida_usb = false;
                s.ip = self.ip.clone();
            } else {
                s.ruida_usb = true;
            }
            if let Some(bed) = self.bed {
                s.bed = bed;
            }
        } else if self.controller == ControllerKind::Grbl {
            if self.network {
                s.network = true;
                s.ip = self.ip.clone();
                s.tcp_port = self.network_port;
            }
            s.bed = self.bed.unwrap_or((400.0, 400.0));
        } else if self.controller == ControllerKind::Lp2 {
            s.bed = er_lp2::FIELD;
        } else {
            s.bed = self.bed.unwrap_or((400.0, 400.0));
        }
        let name = match self.controller {
            ControllerKind::Ruida if self.network => "Ruida (Ethernet)".to_string(),
            ControllerKind::Ruida => "Ruida (USB)".to_string(),
            ControllerKind::Grbl if self.network => format!("{} (network)", self.dialect.label()),
            ControllerKind::Lp2 => "LaserPecker 2".to_string(),
            _ => self.dialect.label().to_string(),
        };
        DeviceProfile { name, settings: s }
    }

    pub fn kind_label(&self) -> &'static str {
        if !self.addable {
            return "Other";
        }
        match self.controller {
            ControllerKind::Ruida => "Ruida",
            ControllerKind::Lp2 => "LaserPecker 2",
            _ => self.dialect.label(),
        }
    }
}

/// Adds a network hit, merging duplicates for the same host and controller (for example a
/// FluidNC found through both its web interface and Telnet) so only the richest row appears.
fn merge_found(found: &mut Vec<Found>, f: Found) {
    if f.network
        && let Some(existing) = found.iter_mut().find(|e| e.network && e.ip == f.ip && e.controller == f.controller)
    {
        if f.addable && !existing.addable {
            let old_bed = existing.bed;
            *existing = f;
            if existing.bed.is_none() {
                existing.bed = old_bed;
            }
        } else if existing.bed.is_none() && f.bed.is_some() {
            existing.bed = f.bed;
            existing.addable = existing.addable || f.addable;
            existing.info = f.info;
            existing.port = f.port;
            existing.network_port = f.network_port;
        }
        return;
    }
    found.push(f);
}

enum ScanEvent {
    Checking(String),
    Progress(usize, usize),
    Found(Found),
    /// A port that couldn't be opened, and why.
    Skipped(String, String),
    Done(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FinderPage {
    Choice,
    Usb,
    Network,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NetKind {
    Other,
    Grbl,
    Ruida,
}

impl NetKind {
    const ALL: [NetKind; 3] = [NetKind::Other, NetKind::Grbl, NetKind::Ruida];

    fn label(self) -> &'static str {
        match self {
            NetKind::Other => "Other",
            NetKind::Grbl => "GRBL / G-code",
            NetKind::Ruida => "Ruida",
        }
    }
}

struct NetworkForm {
    all_hosts: bool,
    start_ip: String,
    end_ip: String,
    kind: NetKind,
    ports: String,
    all_ports: bool,
    error: Option<String>,
}

/// The IPv4 network this computer is on, with its real subnet mask (not assuming a /24).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LocalNetwork {
    ip: Ipv4Addr,
    network: Ipv4Addr,
    broadcast: Ipv4Addr,
    prefix: u8,
}

impl LocalNetwork {
    fn from_ip_mask(ip: Ipv4Addr, netmask: Ipv4Addr) -> Option<Self> {
        let mask = u32::from(netmask);
        let ones = mask.leading_ones();
        let zeros = mask.trailing_zeros();
        if ones == 0 || ones >= 32 || ones + zeros != 32 {
            return None;
        }
        let ip_u = u32::from(ip);
        let network = ip_u & mask;
        let broadcast = network | !mask;
        Some(Self { ip, network: Ipv4Addr::from(network), broadcast: Ipv4Addr::from(broadcast), prefix: ones as u8 })
    }

    /// First and last usable host address in the subnet.
    fn usable_bounds(&self) -> (u32, u32) {
        let (n, b) = (u32::from(self.network), u32::from(self.broadcast));
        if self.prefix >= 31 { (n, b) } else { (n + 1, b - 1) }
    }

    fn first_host(&self) -> Ipv4Addr {
        Ipv4Addr::from(self.usable_bounds().0)
    }

    fn last_host(&self) -> Ipv4Addr {
        Ipv4Addr::from(self.usable_bounds().1)
    }

    fn host_count(&self) -> usize {
        let (a, b) = self.usable_bounds();
        let total = (b as u64 - a as u64 + 1) as usize;
        total.saturating_sub(1) // this computer itself
    }

    fn hosts(&self) -> Vec<Ipv4Addr> {
        let (a, b) = self.usable_bounds();
        (a..=b).map(Ipv4Addr::from).filter(|ip| *ip != self.ip).collect()
    }
}

/// Finds the IPv4 network of the interface used for the default route, or failing that the first
/// active non-loopback IPv4 interface, using the operating system's real netmask/prefix.
fn local_network() -> Option<LocalNetwork> {
    let preferred = match crate::remote::local_ip() {
        Some(IpAddr::V4(ip)) => Some(ip),
        _ => None,
    };
    let interfaces = if_addrs::get_if_addrs().ok()?;
    let mut candidates = Vec::new();
    for iface in interfaces {
        if !iface.is_oper_up() || iface.is_loopback() || iface.is_link_local() {
            continue;
        }
        let if_addrs::IfAddr::V4(v4) = iface.addr else { continue };
        if let Some(net) = LocalNetwork::from_ip_mask(v4.ip, v4.netmask) {
            candidates.push(net);
        }
    }
    if let Some(ip) = preferred
        && let Some(net) = candidates.iter().find(|net| {
            let ip = u32::from(ip);
            let (a, b) = (u32::from(net.network), u32::from(net.broadcast));
            (a..=b).contains(&ip)
        })
    {
        return Some(*net);
    }
    candidates.into_iter().next()
}

impl NetworkForm {
    fn new(local: Option<LocalNetwork>) -> Self {
        let (start_ip, end_ip) = match local {
            Some(net) => (net.first_host().to_string(), net.last_host().to_string()),
            None => (String::new(), String::new()),
        };
        Self { all_hosts: true, start_ip, end_ip, kind: NetKind::Other, ports: String::new(), all_ports: false, error: None }
    }

    fn hosts(&self, local: Option<LocalNetwork>) -> Result<Vec<Ipv4Addr>, String> {
        if self.all_hosts {
            let local = local.ok_or("Couldn't detect this computer's IPv4 network. Choose IP range instead.")?;
            let hosts = local.hosts();
            if hosts.len() as u64 > MAX_RANGE {
                return Err(format!(
                    "This network ({}/{}) has {} addresses; the limit for one scan is {}. Choose a smaller IP range.",
                    local.network, local.prefix, local.host_count(), MAX_RANGE
                ));
            }
            Ok(hosts)
        } else {
            parse_ip_range(&self.start_ip, &self.end_ip)
        }
    }
}

/// Parses a TCP port list such as `22,23,1024-1066`.
fn parse_ports(text: &str) -> Result<Vec<u16>, String> {
    let mut ports = Vec::new();
    for part in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|p| !p.is_empty()) {
        let parse = |s: &str| s.parse::<u16>().ok().filter(|p| *p > 0);
        if let Some((a, b)) = part.split_once('-') {
            let a = parse(a.trim()).ok_or_else(|| format!("\"{part}\" isn't a valid port range"))?;
            let b = parse(b.trim()).ok_or_else(|| format!("\"{part}\" isn't a valid port range"))?;
            if a > b {
                return Err(format!("Port range {part} is backwards"));
            }
            ports.extend(a..=b);
        } else {
            ports.push(parse(part).ok_or_else(|| format!("\"{part}\" isn't a valid port (1-65535)"))?);
        }
    }
    ports.sort_unstable();
    ports.dedup();
    if ports.is_empty() {
        return Err("Enter at least one port, for example 22,23,1024-1066".into());
    }
    Ok(ports)
}

/// Largest range accepted for one scan (enough for a /16 and then some).
const MAX_RANGE: u64 = 1_000_000;

/// Parses an IPv4 address range, e.g. 192.168.1.20 to 192.168.1.60.
fn parse_ip_range(start: &str, end: &str) -> Result<Vec<Ipv4Addr>, String> {
    let start: Ipv4Addr = start.trim().parse().map_err(|_| format!("Start IP \"{}\" isn't a valid IPv4 address", start.trim()))?;
    let end: Ipv4Addr = end.trim().parse().map_err(|_| format!("End IP \"{}\" isn't a valid IPv4 address", end.trim()))?;
    let (s, e) = (u32::from(start), u32::from(end));
    if s > e {
        return Err("Start IP must come before or be the same as End IP".into());
    }
    let count = e as u64 - s as u64 + 1;
    if count > MAX_RANGE {
        return Err(format!("That range has {count} addresses; the limit is {MAX_RANGE}. Split it or use Entire network."));
    }
    Ok((s..=e).map(Ipv4Addr::from).collect())
}

/// "Find My Laser": choose USB or network; scans in the background and validates real answers.
pub struct Finder {
    page: FinderPage,
    rx: Option<mpsc::Receiver<ScanEvent>>,
    stop: Arc<AtomicBool>,
    found: Vec<Found>,
    skipped: Vec<(String, String)>,
    status: String,
    done: bool,
    selected: Option<usize>,
    local: Option<LocalNetwork>,
    net: NetworkForm,
    net_active: bool,
    usb_skip: Option<String>,
}

/// What the scan window asks of the Devices window this frame.
pub enum FinderOutcome {
    Open,
    Close,
    Add(Box<DeviceProfile>),
}

impl Drop for Finder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Finder {
    /// Opens the finder on its first page, asking whether the laser is USB or network.
    pub fn new() -> Self {
        let local = local_network();
        Self {
            page: FinderPage::Choice,
            rx: None,
            stop: Arc::new(AtomicBool::new(false)),
            found: Vec::new(),
            skipped: Vec::new(),
            status: "Choose how your laser is connected.".into(),
            done: false,
            selected: None,
            local,
            net: NetworkForm::new(local),
            net_active: false,
            usb_skip: None,
        }
    }

    fn clear_scan(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::new(AtomicBool::new(false));
        self.rx = None;
        self.found.clear();
        self.skipped.clear();
        self.selected = None;
        self.done = false;
    }

    /// Starts scanning USB serial ports. `skip` is a port already in use by the connected machine.
    fn start_usb(&mut self, skip: Option<String>) {
        self.clear_scan();
        self.page = FinderPage::Usb;
        self.usb_skip = skip.clone();
        self.status = "Looking for serial ports…".into();
        let (tx, rx) = mpsc::channel();
        let stop = self.stop.clone();
        std::thread::spawn(move || {
            // Lasers connect over USB; built-in serial ports (/dev/ttyS* on Linux) are skipped.
            let ports: Vec<_> = er_grbl::list_port_info().into_iter().filter(|p| Some(&p.name) != skip.as_ref() && !p.name.starts_with("/dev/ttyS")).collect();
            let count = ports.len();
            let mut checked = 0;
            for p in ports {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                checked += 1;
                let label = if p.description.is_empty() { p.name.clone() } else { format!("{} ({})", p.name, p.description) };
                let _ = tx.send(ScanEvent::Checking(label));
                // Ruida controllers use FTDI USB chips; ask them first, since their replies are
                // binary and G-code text would mean nothing to them.
                if p.is_ftdi()
                    && let Some(found) = probe_ruida(&p.name)
                {
                    let _ = tx.send(ScanEvent::Found(found));
                    continue;
                }
                // The LaserPecker 2 (CH340) answers binary frames, not G-code.
                if p.is_ch340() && er_lp2::Controller::probe(&p.name).unwrap_or(false) {
                    let found = Found {
                        port: p.name.clone(),
                        network: false,
                        ip: String::new(),
                        network_port: 0,
                        controller: ControllerKind::Lp2,
                        dialect: Dialect::Grbl,
                        baud: er_lp2::BAUD,
                        ruida_model: RuidaModel::default(),
                        info: "LaserPecker 2".into(),
                        bed: None,
                        addable: true,
                    };
                    let _ = tx.send(ScanEvent::Found(found));
                    continue;
                }
                match er_grbl::probe::probe(&p.name) {
                    Ok(Some(f)) => {
                        let _ = tx.send(ScanEvent::Found(Found {
                            port: f.port,
                            network: false,
                            ip: String::new(),
                            network_port: 0,
                            controller: ControllerKind::Grbl,
                            dialect: f.dialect,
                            baud: f.baud,
                            ruida_model: RuidaModel::default(),
                            info: f.info,
                            bed: f.bed,
                            addable: true,
                        }));
                    }
                    Ok(None) => {}
                    Err(why) => {
                        let _ = tx.send(ScanEvent::Skipped(p.name.clone(), why));
                    }
                }
            }
            let _ = tx.send(ScanEvent::Done(if checked == count { count } else { checked }));
        });
        self.rx = Some(rx);
    }

    fn start_network(&mut self, hosts: Vec<Ipv4Addr>, ports: Vec<u16>) {
        self.clear_scan();
        self.page = FinderPage::Network;
        self.net_active = true;
        self.status = "Starting network search…".into();
        let (tx, rx) = mpsc::channel();
        let stop = self.stop.clone();
        let kind = self.net.kind;
        std::thread::spawn(move || scan_network(tx, stop, hosts, ports, kind));
        self.rx = Some(rx);
    }

    fn start_network_from_form(&mut self) {
        let hosts = match self.net.hosts(self.local) {
            Ok(h) => h,
            Err(e) => {
                self.net.error = Some(e);
                return;
            }
        };
        let ports = match self.net.kind {
            NetKind::Ruida => Vec::new(),
            _ if self.net.all_ports => (1..=65535).collect(),
            _ => match parse_ports(&self.net.ports) {
                Ok(p) => p,
                Err(e) => {
                    self.net.error = Some(e);
                    return;
                }
            },
        };
        self.net.error = None;
        self.start_network(hosts, ports);
    }

    fn found_table(&mut self, ui: &mut egui::Ui, units: Units) {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_min_height(90.0);
            ui.set_width(ui.available_width());
            if self.found.is_empty() {
                ui.weak(if self.done { "No lasers found." } else { "Nothing found yet." });
                return;
            }
            egui::Grid::new("found-grid").num_columns(4).striped(true).spacing([16.0, 4.0]).show(ui, |ui| {
                ui.strong("Controller");
                ui.strong("Type");
                ui.strong("Connection");
                ui.strong("Work area");
                ui.end_row();
                for (i, f) in self.found.iter().enumerate() {
                    if ui.selectable_label(self.selected == Some(i), &f.info).clicked() {
                        self.selected = Some(i);
                    }
                    ui.label(f.kind_label());
                    ui.label(if f.network { f.port.clone() } else { format!("{} @ {}", f.port, f.baud) });
                    ui.label(match f.bed {
                        Some((w, h)) => format!("{} × {}", units.format(w), units.format(h)),
                        None => "—".into(),
                    });
                    ui.end_row();
                }
            });
            if self.found.iter().any(|f| f.bed.is_some()) {
                ui.weak("The work area came from the controller's own settings (GRBL: $130 × $131).");
            }
        });
    }

    pub fn show(&mut self, ctx: &egui::Context, units: Units) -> FinderOutcome {
        let mut events = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.rx {
            loop {
                match rx.try_recv() {
                    Ok(e) => events.push(e),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        for e in events {
            match e {
                ScanEvent::Checking(port) => self.status = format!("Checking {port}…"),
                ScanEvent::Progress(done, total) => self.status = format!("Checked {done} of {total}…"),
                ScanEvent::Found(f) => {
                    merge_found(&mut self.found, f);
                    self.selected.get_or_insert(0);
                }
                ScanEvent::Skipped(port, why) => self.skipped.push((port, why)),
                ScanEvent::Done(0) if self.page == FinderPage::Usb => {
                    self.status = if cfg!(target_os = "linux") {
                        "No USB serial ports found. Is the laser plugged in and switched on? In a virtual machine, pass the USB device through to it.".into()
                    } else {
                        "No serial ports found. Is the laser plugged in and switched on?".into()
                    };
                    self.done = true;
                }
                ScanEvent::Done(n) => {
                    self.status = if self.page == FinderPage::Network {
                        format!("Checked {n} network target{}.", if n == 1 { "" } else { "s" })
                    } else {
                        format!("Checked {n} port{}.", if n == 1 { "" } else { "s" })
                    };
                    self.done = true;
                }
            }
        }
        if disconnected && !self.done {
            self.done = true;
            self.status = "Search stopped.".into();
        }
        if self.done {
            self.rx = None;
        }
        if self.rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        let mut outcome = FinderOutcome::Open;
        let mut open = true;
        let (mut want_usb, mut want_network, mut back, mut rescan, mut start_net, mut new_net_search) = (false, false, false, false, false, false);
        crate::dialogs::centered(ctx, "Find My Laser").open(&mut open).resizable(false).auto_sized().collapsible(false).show(ctx, |ui| {
            // A set width, so long messages wrap instead of widening the window.
            ui.set_width(560.0);
            match self.page {
                FinderPage::Choice => {
                    ui.heading("Where is the laser connected?");
                    ui.label("Choose how EtchRay should look for your laser.");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new("USB").min_size(egui::vec2(150.0, 34.0))).tip("Scan serial ports for a laser plugged in by USB").clicked() {
                            want_usb = true;
                        }
                        if ui.add(egui::Button::new("Network").min_size(egui::vec2(150.0, 34.0))).tip("Scan an IP range for a laser on Ethernet or Wi-Fi").clicked() {
                            want_network = true;
                        }
                    });
                    ui.add_space(6.0);
                    ui.weak("USB checks serial ports and recognises GRBL, Marlin, Smoothieware, Ruida and LaserPecker 2. Network checks hosts and ports and only reports controllers that answer.");
                    ui.add_space(6.0);
                    ui.separator();
                    if ui.button("Cancel").clicked() {
                        outcome = FinderOutcome::Close;
                    }
                }
                FinderPage::Usb => {
                    ui.label("Looking for lasers plugged in over USB.");
                    ui.weak("For a network (Ethernet or Wi-Fi) controller, click Back and choose Network.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if !self.done {
                            ui.spinner();
                        }
                        ui.add(egui::Label::new(&self.status).wrap());
                    });
                    ui.add_space(4.0);
                    self.found_table(ui, units);
                    for (port, why) in &self.skipped {
                        ui.colored_label(ui.visuals().warn_fg_color, format!("Couldn't check {port}: {why}"));
                    }
                    if self.done && self.found.is_empty() {
                        ui.weak("Check the cable and that the laser is on. Close other programs using the port, then look again. If the board needs a driver (CH340, CP210x), install it first.");
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Close").clicked() {
                            outcome = FinderOutcome::Close;
                        }
                        if ui.button("Back").clicked() {
                            back = true;
                        }
                        if ui.add_enabled(self.done, egui::Button::new("Look again")).clicked() {
                            rescan = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let pick = self.selected.and_then(|i| self.found.get(i));
                            if ui.add_enabled(pick.is_some_and(|f| f.addable), egui::Button::new(egui::RichText::new("Add Machine").strong())).clicked()
                                && let Some(f) = pick
                            {
                                outcome = FinderOutcome::Add(Box::new(f.profile()));
                            }
                        });
                    });
                }
                FinderPage::Network if !self.net_active => {
                    ui.heading("Find My Laser on the network");
                    ui.add_space(4.0);
                    egui::Grid::new("finder-network").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                        ui.label("Addresses");
                        ui.vertical(|ui| {
                            ui.radio_value(&mut self.net.all_hosts, true, "Entire network");
                            match self.local {
                                Some(net) => {
                                    ui.weak(format!(
                                        "Local network: {}/{} — {} to {} ({} addresses, this computer: {})",
                                        net.network,
                                        net.prefix,
                                        net.first_host(),
                                        net.last_host(),
                                        net.host_count(),
                                        net.ip
                                    ));
                                }
                                None => {
                                    ui.weak("No IPv4 network address found on this computer; use an IP range.");
                                }
                            }
                            ui.radio_value(&mut self.net.all_hosts, false, "IP address range");
                        });
                        ui.end_row();
                        if !self.net.all_hosts {
                            ui.label("Start IP");
                            ui.add(egui::TextEdit::singleline(&mut self.net.start_ip).desired_width(150.0).hint_text("192.168.1.1"));
                            ui.end_row();
                            ui.label("End IP");
                            ui.add(egui::TextEdit::singleline(&mut self.net.end_ip).desired_width(150.0).hint_text("192.168.1.254"));
                            ui.end_row();
                        }
                        ui.label("Type");
                        let kind_before = self.net.kind;
                        egui::ComboBox::from_id_salt("finder-net-kind").selected_text(self.net.kind.label()).show_ui(ui, |ui| {
                            for k in NetKind::ALL {
                                ui.selectable_value(&mut self.net.kind, k, k.label());
                            }
                        });
                        if self.net.kind != kind_before && self.net.ports.trim().is_empty() && self.net.kind != NetKind::Ruida {
                            self.net.ports = "23,80".into();
                        }
                        ui.end_row();
                        if self.net.kind == NetKind::Ruida {
                            ui.label("Port");
                            ui.label(format!("Fixed UDP {}", er_ruida::link::CONTROLLER_PORT));
                            ui.end_row();
                        } else {
                            ui.label("Ports");
                            ui.add_enabled(
                                !self.net.all_ports,
                                egui::TextEdit::singleline(&mut self.net.ports).desired_width(220.0).hint_text("22,23,80,1024-1066"),
                            );
                            ui.end_row();
                            ui.label("");
                            ui.checkbox(&mut self.net.all_ports, "Search all ports (1-65535)").tip("Check every TCP port on each address. This takes much longer.");
                            ui.end_row();
                        }
                    });
                    ui.add_space(4.0);
                    ui.weak(match self.net.kind {
                        NetKind::Ruida => "Ruida uses fixed UDP port 50200. A host is reported only when a Ruida controller answers its card-ID query.",
                        NetKind::Grbl => "GRBL has no standard network port: enter the port(s) your controller or Wi-Fi/Ethernet bridge uses (usually 23). Port 80 is also tried as a FluidNC web interface, which is then confirmed on Telnet port 23 when it answers. A host is reported only when it really answers.",
                        NetKind::Other => "Enter the ports to check (for example 22,23,80,1024-1066). A service is listed only if it actually answers; FluidNC web interfaces on port 80 are recognised, and an unidentified service is shown as Other and cannot be added automatically.",
                    });
                    if self.net.kind != NetKind::Ruida && self.net.all_ports {
                        ui.colored_label(ui.visuals().warn_fg_color, "Searching all 65,535 TCP ports takes much longer, especially across a whole network.");
                    }
                    if let Some(e) = &self.net.error {
                        ui.colored_label(ui.visuals().warn_fg_color, e);
                    }
                    ui.add_space(6.0);
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Close").clicked() {
                            outcome = FinderOutcome::Close;
                        }
                        if ui.button("Back").clicked() {
                            back = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(egui::RichText::new("Search").strong()).clicked() {
                                start_net = true;
                            }
                        });
                    });
                }
                FinderPage::Network => {
                    ui.label("Searching the network.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if !self.done {
                            ui.spinner();
                        }
                        ui.add(egui::Label::new(&self.status).wrap());
                    });
                    ui.add_space(4.0);
                    self.found_table(ui, units);
                    if self.done && self.found.is_empty() {
                        ui.weak("No controller answered. Check the IP range, the selected type and ports, and that the controller is on this network.");
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Close").clicked() {
                            outcome = FinderOutcome::Close;
                        }
                        if ui.button("New search").clicked() {
                            new_net_search = true;
                        }
                        if ui.add_enabled(self.done, egui::Button::new("Search again")).clicked() {
                            rescan = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let pick = self.selected.and_then(|i| self.found.get(i));
                            let add = ui.add_enabled(pick.is_some_and(|f| f.addable), egui::Button::new(egui::RichText::new("Add Machine").strong()));
                            if add.clicked()
                                && let Some(f) = pick
                            {
                                outcome = FinderOutcome::Add(Box::new(f.profile()));
                            } else if pick.is_some_and(|f| !f.addable) {
                                add.disabled_tip("This service answered but didn't identify as a supported controller. Use Create Manually if you know its settings.");
                            }
                        });
                    });
                }
            }
        });
        if !open {
            outcome = FinderOutcome::Close;
        }
        if !matches!(outcome, FinderOutcome::Close) {
            if want_usb {
                self.start_usb(None);
            } else if want_network {
                self.page = FinderPage::Network;
                self.net_active = false;
                self.net.error = None;
            } else if back {
                self.clear_scan();
                self.page = FinderPage::Choice;
                self.status = "Choose how your laser is connected.".into();
            } else if new_net_search {
                self.clear_scan();
                self.net_active = false;
                self.net.error = None;
                self.status = "Choose the network search settings.".into();
            } else if start_net {
                self.start_network_from_form();
            } else if rescan {
                if self.page == FinderPage::Network {
                    self.start_network_from_form();
                } else {
                    self.start_usb(self.usb_skip.clone());
                }
            }
        }
        outcome
    }
}

/// Probes one IP for a Ruida controller using the actual Ruida card-ID exchange, with a short
/// timeout so absent hosts fail quickly.
fn probe_ruida_ip(ip: Ipv4Addr) -> Option<Found> {
    for model in RuidaModel::ALL {
        if let Ok((id, bed)) = er_ruida::Controller::probe(ip, model, Duration::from_millis(350)) {
            let model_name = model.label().split(' ').next().unwrap_or("Ruida");
            return Some(Found {
                port: format!("{ip}:{} (UDP)", er_ruida::link::CONTROLLER_PORT),
                network: true,
                ip: ip.to_string(),
                network_port: er_ruida::link::CONTROLLER_PORT,
                controller: ControllerKind::Ruida,
                dialect: Dialect::Grbl,
                baud: 0,
                ruida_model: model,
                info: format!("Ruida {model_name} (card {id:X})"),
                bed,
                addable: true,
            });
        }
    }
    None
}

/// Recognises a FluidNC web interface on `host:port`. FluidNC's G-code stream normally uses
/// Telnet port 23, so verify that port when possible (falling back to a clear non-addable hit).
fn probe_fluidnc_hit(host: Ipv4Addr, port: u16) -> Option<Found> {
    let hs = host.to_string();
    let web = er_grbl::fluid::probe(&hs, port, Duration::from_millis(300), Duration::from_millis(1600))?;
    let label = web.label();
    if let Some(f) = er_grbl::probe::probe_tcp(&hs, 23, Duration::from_millis(300), Duration::from_millis(900)) {
        return Some(Found {
            port: format!("{host}:23 (TCP)"),
            network: true,
            ip: hs,
            network_port: 23,
            controller: ControllerKind::Grbl,
            dialect: f.dialect,
            baud: 0,
            ruida_model: RuidaModel::default(),
            info: format!("{label} · {}", f.info),
            bed: f.bed,
            addable: true,
        });
    }
    Some(Found {
        port: format!("{host}:{port} (web)"),
        network: true,
        ip: hs,
        network_port: 23,
        controller: ControllerKind::Grbl,
        dialect: Dialect::Grbl,
        baud: 0,
        ruida_model: RuidaModel::default(),
        info: format!("{label} (FluidNC web; Telnet port 23 not answering)"),
        bed: None,
        addable: false,
    })
}

fn probe_network_port(host: Ipv4Addr, port: u16, kind: NetKind) -> Option<Found> {
    let hs = host.to_string();
    match kind {
        NetKind::Grbl => {
            if let Some(f) = er_grbl::probe::probe_tcp(&hs, port, Duration::from_millis(300), Duration::from_millis(900)) {
                return Some(Found {
                    port: format!("{host}:{port} (TCP)"),
                    network: true,
                    ip: hs,
                    network_port: port,
                    controller: ControllerKind::Grbl,
                    dialect: f.dialect,
                    baud: 0,
                    ruida_model: RuidaModel::default(),
                    info: f.info,
                    bed: f.bed,
                    addable: true,
                });
            }
            if port == 80 { probe_fluidnc_hit(host, port) } else { None }
        }
        NetKind::Other => {
            let some = |dialect, info, bed, addable| {
                Some(Found {
                    port: format!("{host}:{port} (TCP)"),
                    network: true,
                    ip: hs.clone(),
                    network_port: port,
                    controller: ControllerKind::Grbl,
                    dialect,
                    baud: 0,
                    ruida_model: RuidaModel::default(),
                    info,
                    bed,
                    addable,
                })
            };
            // First use the safe GRBL probe (only `?` while a controller is busy, never a reset);
            // then the FluidNC web interface; only if neither finds a controller ask for a banner.
            if let Some(f) = er_grbl::probe::probe_tcp(&hs, port, Duration::from_millis(300), Duration::from_millis(900)) {
                return some(f.dialect, f.info, f.bed, true);
            }
            if port == 80
                && let Some(hit) = probe_fluidnc_hit(host, port)
            {
                return Some(hit);
            }
            probe_tcp_banner(host, port).and_then(|text| {
                if let Some((dialect, info)) = er_grbl::probe::identify(&text) {
                    some(dialect, info, None, true)
                } else {
                    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("service responded");
                    let snippet: String = line.chars().take(80).collect();
                    some(Dialect::Grbl, format!("Other service: {snippet}"), None, false)
                }
            })
        }
        NetKind::Ruida => None,
    }
}

/// Sends a few harmless prompts and returns any reply, so a port must actually talk to be listed.
fn probe_tcp_banner(host: Ipv4Addr, port: u16) -> Option<String> {
    let addr = std::net::SocketAddr::from((host, port));
    let mut stream = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(60)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
    let start = Instant::now();
    let mut heard = Vec::new();
    let mut asked = false;
    while start.elapsed() < Duration::from_millis(800) && heard.len() < 4096 {
        if !asked && start.elapsed() > Duration::from_millis(120) {
            let _ = stream.write_all(b"\r\n?\nM115\n");
            let _ = stream.flush();
            asked = true;
        }
        let mut buf = [0u8; 256];
        match stream.read(&mut buf) {
            Ok(n) if n > 0 => heard.extend_from_slice(&buf[..n]),
            Ok(_) => std::thread::sleep(Duration::from_millis(5)),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => std::thread::sleep(Duration::from_millis(2)),
            Err(_) => break,
        }
    }
    if heard.iter().any(|b| b.is_ascii_graphic()) { Some(String::from_utf8_lossy(&heard).into_owned()) } else { None }
}

fn scan_network(tx: mpsc::Sender<ScanEvent>, stop: Arc<AtomicBool>, hosts: Vec<Ipv4Addr>, ports: Vec<u16>, kind: NetKind) {
    let hosts = Arc::new(hosts);
    let ports = Arc::new(ports);
    let total = if kind == NetKind::Ruida { hosts.len() } else { hosts.len().saturating_mul(ports.len()) };
    if total == 0 {
        let _ = tx.send(ScanEvent::Done(0));
        return;
    }
    let next = Arc::new(AtomicUsize::new(0));
    let progress_step = (total / 200).max(1);
    let workers = 128.min(total);
    let mut handles = Vec::new();
    for _ in 0..workers {
        let (tx, stop, hosts, ports, next) = (tx.clone(), stop.clone(), hosts.clone(), ports.clone(), next.clone());
        handles.push(std::thread::spawn(move || loop {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= total {
                break;
            }
            if i % progress_step == 0 {
                let _ = tx.send(ScanEvent::Progress(i, total));
            }
            if kind == NetKind::Ruida {
                if let Some(f) = probe_ruida_ip(hosts[i]) {
                    let _ = tx.send(ScanEvent::Found(f));
                }
            } else if !ports.is_empty() {
                let pc = ports.len();
                let host = hosts[i / pc];
                let port = ports[i % pc];
                if let Some(f) = probe_network_port(host, port, kind) {
                    let _ = tx.send(ScanEvent::Found(f));
                }
            }
        }));
    }
    for h in handles {
        let _ = h.join();
    }
    let _ = tx.send(ScanEvent::Done(total));
}

/// Asks a USB port for a Ruida controller's card ID, under each model's scrambling key.
fn probe_ruida(port: &str) -> Option<Found> {
    RuidaModel::ALL.into_iter().find_map(|model| {
        let id = er_ruida::Controller::connect_usb(port, model).ok()?.card_id().ok()?;
        Some(Found {
            port: port.to_string(),
            network: false,
            ip: String::new(),
            network_port: 0,
            controller: ControllerKind::Ruida,
            dialect: Dialect::Grbl,
            baud: 115_200,
            ruida_model: model,
            info: format!("Ruida {}", model.label().split(' ').next().unwrap_or("")).trim().to_string() + &format!(" (card {id:X})"),
            bed: None,
            addable: true,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(bed: Option<(f64, f64)>) -> Found {
        Found {
            port: "COM3".into(),
            network: false,
            ip: String::new(),
            network_port: 0,
            controller: ControllerKind::Grbl,
            dialect: Dialect::Grbl,
            baud: 115_200,
            ruida_model: RuidaModel::default(),
            info: "Grbl 1.1h".into(),
            bed,
            addable: true,
        }
    }

    #[test]
    fn a_found_grbl_uses_the_work_area_it_reported() {
        assert_eq!(found(Some((381.0, 305.0))).profile().settings.bed, (381.0, 305.0));
    }

    #[test]
    fn a_found_grbl_without_a_work_area_keeps_the_usual_size() {
        assert_eq!(found(None).profile().settings.bed, (400.0, 400.0));
    }

    #[test]
    fn port_lists_accept_commas_spaces_and_ranges() {
        assert_eq!(parse_ports("22,23,1024-1027").unwrap(), vec![22, 23, 1024, 1025, 1026, 1027]);
        assert_eq!(parse_ports(" 22 23 ").unwrap(), vec![22, 23]);
        assert_eq!(parse_ports("23,22,23").unwrap(), vec![22, 23]);
        assert!(parse_ports("").is_err());
        assert!(parse_ports("1027-1024").is_err());
        assert!(parse_ports("70000").is_err());
        assert!(parse_ports("abc").is_err());
    }

    #[test]
    fn ip_ranges_parse_and_validate() {
        let ips = parse_ip_range("192.168.1.10", "192.168.1.12").unwrap();
        assert_eq!(ips, vec![Ipv4Addr::new(192, 168, 1, 10), Ipv4Addr::new(192, 168, 1, 11), Ipv4Addr::new(192, 168, 1, 12)]);
        assert!(parse_ip_range("192.168.1.12", "192.168.1.10").is_err());
        assert!(parse_ip_range("not-an-ip", "192.168.1.10").is_err());
        assert_eq!(parse_ip_range("192.168.0.1", "192.168.255.254").unwrap().len(), 65534);
        assert!(parse_ip_range("10.0.0.0", "11.255.255.255").is_err());
    }

    #[test]
    fn local_network_uses_the_real_subnet_mask() {
        let net = LocalNetwork::from_ip_mask(Ipv4Addr::new(192, 168, 1, 6), Ipv4Addr::new(255, 255, 0, 0)).unwrap();
        assert_eq!(net.prefix, 16);
        assert_eq!(net.network, Ipv4Addr::new(192, 168, 0, 0));
        assert_eq!(net.broadcast, Ipv4Addr::new(192, 168, 255, 255));
        assert_eq!(net.first_host(), Ipv4Addr::new(192, 168, 0, 1));
        assert_eq!(net.last_host(), Ipv4Addr::new(192, 168, 255, 254));
        assert_eq!(net.host_count(), 65_533);
        let hosts = net.hosts();
        assert_eq!(hosts.len(), 65_533);
        assert!(!hosts.contains(&Ipv4Addr::new(192, 168, 1, 6)));
        assert!(hosts.contains(&Ipv4Addr::new(192, 168, 2, 1)));
        let small = LocalNetwork::from_ip_mask(Ipv4Addr::new(10, 0, 0, 5), Ipv4Addr::new(255, 255, 255, 0)).unwrap();
        assert_eq!(small.prefix, 24);
        assert_eq!(small.host_count(), 253);
    }

    #[test]
    fn a_network_grbl_profile_connects_by_host_and_port() {
        let f = Found {
            port: "192.168.1.50:23 (TCP)".into(),
            network: true,
            ip: "192.168.1.50".into(),
            network_port: 23,
            controller: ControllerKind::Grbl,
            dialect: Dialect::Grbl,
            baud: 0,
            ruida_model: RuidaModel::default(),
            info: "Grbl 1.1h".into(),
            bed: Some((300.0, 200.0)),
            addable: true,
        };
        let p = f.profile();
        assert!(p.settings.network);
        assert_eq!(p.settings.ip, "192.168.1.50");
        assert_eq!(p.settings.tcp_port, 23);
        assert_eq!(p.settings.bed, (300.0, 200.0));
    }

    #[test]
    fn duplicate_network_hits_for_one_host_are_merged() {
        let mut hits = Vec::new();
        let web = Found {
            port: "192.168.1.50:80 (web)".into(),
            network: true,
            ip: "192.168.1.50".into(),
            network_port: 23,
            controller: ControllerKind::Grbl,
            dialect: Dialect::Grbl,
            baud: 0,
            ruida_model: RuidaModel::default(),
            info: "FluidNC v3.7.8 (web; Telnet port 23 not answering)".into(),
            bed: None,
            addable: false,
        };
        let telnet = Found {
            port: "192.168.1.50:23 (TCP)".into(),
            network: true,
            ip: "192.168.1.50".into(),
            network_port: 23,
            controller: ControllerKind::Grbl,
            dialect: Dialect::Grbl,
            baud: 0,
            ruida_model: RuidaModel::default(),
            info: "Grbl 3.7 (FluidNC v3.7.8)".into(),
            bed: Some((400.0, 400.0)),
            addable: true,
        };
        merge_found(&mut hits, web);
        merge_found(&mut hits, telnet);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].addable);
        assert_eq!(hits[0].bed, Some((400.0, 400.0)));
        assert_eq!(hits[0].network_port, 23);
    }

    #[test]
    fn a_network_ruida_profile_uses_ethernet() {
        let f = Found {
            port: "192.168.1.60:50200 (UDP)".into(),
            network: true,
            ip: "192.168.1.60".into(),
            network_port: 50200,
            controller: ControllerKind::Ruida,
            dialect: Dialect::Grbl,
            baud: 0,
            ruida_model: RuidaModel::Rdc644x,
            info: "Ruida RDC644x".into(),
            bed: None,
            addable: true,
        };
        let p = f.profile();
        assert!(!p.settings.ruida_usb);
        assert_eq!(p.settings.ip, "192.168.1.60");
        assert!(!p.settings.network);
    }
}
