//! Camera panel, 4-point alignment, and the overlay drawn under the design.

use crate::tips::Tip;
use er_camera::{CameraProfile, CameraStream, FineTune, Frame, Homography};
use er_doc::Layer;
use er_geom::Point;
use er_job::{Job, JobLayer, JobPath};
use eframe::egui::{self, Color32, Stroke};
use serde::{Deserialize, Serialize};

/// Remembered between runs.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraSettings {
    pub index: Option<u32>,
    /// Camera pixels → bed millimetres.
    pub alignment: Option<Homography>,
    pub opacity: f32,
    /// Distance of the alignment target's corners from the bed edges (mm).
    pub target_inset: f64,
    /// Power (%) and speed (mm/s) used to mark the alignment target.
    pub target_power: f64,
    pub target_speed: f64,
    /// Item detection: brightness difference from the bed (0–255) and smallest item (mm²).
    pub detect_threshold: u8,
    pub detect_min_area: f64,
    /// Use a network camera URL instead of a local camera device.
    #[serde(default)]
    pub use_network: bool,
    /// Network camera URL: HTTP(S) MJPEG/snapshot or RTSP/RTMP (via ffmpeg).
    #[serde(default)]
    pub network_url: String,
    /// Allow a self-signed HTTPS certificate for a local network camera.
    #[serde(default)]
    pub network_allow_invalid_tls: bool,
    /// Residual offset, scale and rotation after the four-point alignment.
    #[serde(default)]
    pub fine_tune: FineTune,
}

impl Default for CameraSettings {
    fn default() -> Self {
        Self { index: None, alignment: None, opacity: 0.8, target_inset: 30.0, target_power: 15.0, target_speed: 100.0, detect_threshold: 40, detect_min_area: 100.0, fine_tune: FineTune::default(), use_network: false, network_url: String::new(), network_allow_invalid_tls: false }
    }
}

/// What the overlay needs from the canvas's point of view.
pub struct Overlay {
    pub texture: egui::TextureId,
    /// Bed millimetres → camera pixels.
    pub bed_to_image: Homography,
    pub image_size: (f64, f64),
    pub opacity: f32,
}

pub enum CameraAction {
    /// Mark the alignment target on the material.
    MarkTarget(Job),
    /// Items found on the bed, to become jig slots.
    Detected(Vec<er_geom::fit::OrientedRect>),
}

struct Aligning {
    frame: Frame,
    texture: egui::TextureHandle,
    clicks: Vec<(f64, f64)>,
}

pub struct CameraUi {
    pub settings: CameraSettings,
    cameras: Vec<(u32, String)>,
    stream: Option<CameraStream>,
    texture: Option<(u64, egui::TextureHandle, (usize, usize))>,
    pub show_overlay: bool,
    aligning: Option<Aligning>,
    status: String,
}

const CORNER_NAMES: [&str; 4] = ["top-left", "top-right", "bottom-right", "bottom-left"];

impl CameraUi {
    pub fn new(settings: CameraSettings) -> Self {
        Self { settings, cameras: Vec::new(), stream: None, texture: None, show_overlay: true, aligning: None, status: String::new() }
    }

    /// Bed corners of the alignment target, in click order.
    fn target_corners(&self, bed: (f64, f64)) -> [(f64, f64); 4] {
        let i = self.settings.target_inset.clamp(0.0, bed.0.min(bed.1) / 3.0);
        [(i, i), (bed.0 - i, i), (bed.0 - i, bed.1 - i), (i, bed.1 - i)]
    }

    /// A job that marks the target: a rectangle with small crosses at the corners.
    fn target_job(&self, bed: (f64, f64)) -> Job {
        let c = self.target_corners(bed);
        let mut paths: Vec<JobPath> = Vec::new();
        let p = |(x, y): (f64, f64)| Point::new(x, y);
        paths.push(JobPath::burn(vec![p(c[0]), p(c[1]), p(c[2]), p(c[3]), p(c[0])]));
        for &(x, y) in &c {
            paths.push(JobPath::burn(vec![Point::new(x - 5.0, y), Point::new(x + 5.0, y)]));
            paths.push(JobPath::burn(vec![Point::new(x, y - 5.0), Point::new(x, y + 5.0)]));
        }
        let mut settings = Layer::new(0);
        settings.name = "Camera target".into();
        settings.speed = self.settings.target_speed;
        settings.min_power = self.settings.target_power;
        settings.max_power = self.settings.target_power;
        Job { layers: vec![JobLayer { index: 0, settings, paths }], skipped: Vec::new() }
    }

    /// Uploads the newest frame as a texture, when there is one.
    pub fn update(&mut self, ctx: &egui::Context) {
        let Some(stream) = &self.stream else { return };
        if stream.latest_sequence() != self.texture.as_ref().map(|t| t.0)
            && let Some(f) = stream.latest() {
                let image = egui::ColorImage::from_rgb([f.width, f.height], &f.rgb);
                match &mut self.texture {
                    Some((seq, tex, size)) => {
                        tex.set(image, egui::TextureOptions::LINEAR);
                        *seq = f.sequence;
                        *size = (f.width, f.height);
                    }
                    None => self.texture = Some((f.sequence, ctx.load_texture("camera", image, egui::TextureOptions::LINEAR), (f.width, f.height))),
                }
            }
        // Keep frames flowing while the camera runs.
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }

    /// The newest camera frame, while the camera runs.
    pub fn latest_frame(&self) -> Option<Frame> {
        self.stream.as_ref()?.latest()
    }

    /// Camera pixels → bed millimetres including residual fine tuning.
    fn effective_alignment(&self, bed: (f64, f64)) -> Option<Homography> {
        let base = self.settings.alignment?;
        let fine = self.settings.fine_tune.sanitized();
        if fine.is_identity() {
            return Some(base);
        }
        let matrix = Homography::from_matrix(fine.matrix(bed))?;
        Some(base.then(&matrix))
    }

    pub fn overlay(&self, bed: (f64, f64)) -> Option<Overlay> {
        if !self.show_overlay || self.stream.is_none() {
            return None;
        }
        let (_, tex, (w, h)) = self.texture.as_ref()?;
        Some(Overlay { texture: tex.id(), bed_to_image: self.effective_alignment(bed)?.inverse()?, image_size: (*w as f64, *h as f64), opacity: self.settings.opacity })
    }

    pub fn panel(&mut self, ui: &mut egui::Ui, bed: (f64, f64), connected: bool, speed: crate::units::Speed) -> Option<CameraAction> {
        let mut action = None;
        let effective_alignment = self.effective_alignment(bed);
        egui::CollapsingHeader::new("Camera").id_salt("camera").show(ui, |ui| {
            let mut switched = false;
            ui.horizontal(|ui| {
                switched |= ui.radio_value(&mut self.settings.use_network, false, "Local camera").changed();
                switched |= ui.radio_value(&mut self.settings.use_network, true, "Network stream").changed();
            });
            if switched {
                self.stream = None;
                self.texture = None;
            }
            if self.settings.use_network {
                ui.horizontal(|ui| {
                    ui.label("URL");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.settings.network_url)
                            .desired_width(260.0)
                            .hint_text("http://192.168.1.50/video or rtsp://…"),
                    );
                    if self.stream.is_some() {
                        if ui.button("Stop").clicked() {
                            self.stream = None;
                            self.texture = None;
                        }
                    } else if ui.add_enabled(!self.settings.network_url.trim().is_empty(), egui::Button::new("Start")).clicked() {
                        self.texture = None;
                        self.stream = Some(CameraStream::start_network(self.settings.network_url.trim(), self.settings.network_allow_invalid_tls));
                    }
                });
                ui.checkbox(&mut self.settings.network_allow_invalid_tls, "Allow self-signed HTTPS certificates")
                    .tip("Only for an HTTPS camera on a trusted local network; takes effect when the stream starts");
                ui.weak("HTTP(S): MJPEG stream (multipart/x-mixed-replace) or JPEG snapshot URL. RTSP/RTMP uses ffmpeg when installed in PATH.");
            } else {
                ui.horizontal(|ui| {
                    let name = self.settings.index.and_then(|i| self.cameras.iter().find(|c| c.0 == i).map(|c| c.1.clone())).unwrap_or_else(|| match self.settings.index {
                        Some(i) => format!("Camera {i}"),
                        None => "(choose)".into(),
                    });
                    egui::ComboBox::from_id_salt("camera-pick").selected_text(name).show_ui(ui, |ui| {
                        for (i, n) in &self.cameras {
                            ui.selectable_value(&mut self.settings.index, Some(*i), n);
                        }
                        if self.cameras.is_empty() {
                            ui.weak(if er_camera::available() { "Press ⟳ to look for cameras" } else { er_camera::UNAVAILABLE });
                        }
                    });
                    if ui.small_button("⟳").tip("Look for cameras").clicked() {
                        self.cameras = er_camera::list_cameras();
                    }
                    if self.stream.is_some() {
                        if ui.button("Stop").clicked() {
                            self.stream = None;
                            self.texture = None;
                        }
                    } else if ui.add_enabled(self.settings.index.is_some(), egui::Button::new("Start")).clicked() {
                        self.texture = None;
                        self.stream = self.settings.index.map(CameraStream::start);
                    }
                });
            }
            if let Some(e) = self.stream.as_ref().and_then(CameraStream::error) {
                ui.colored_label(Color32::from_rgb(200, 60, 40), format!("Camera error: {e}"));
            }
            // Live preview while the camera runs, aligned or not.
            if self.stream.is_some() {
                match &self.texture {
                    Some((_, tex, (w, h))) => {
                        let width = ui.available_width().min(480.0);
                        let height = (width * *h as f32 / (*w).max(1) as f32).min(360.0);
                        let width = height * *w as f32 / (*h).max(1) as f32;
                        ui.add(egui::Image::new((tex.id(), egui::vec2(width, height))));
                        ui.weak(format!("{w} × {h}"));
                    }
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.weak("Waiting for the first picture…");
                        });
                    }
                }
            }
            ui.horizontal(|ui| {
                ui.add_enabled(self.settings.alignment.is_some(), egui::Checkbox::new(&mut self.show_overlay, "Show on bed"))
                    .disabled_tip("Align the camera first, so the picture can be laid over the bed in the right place");
                ui.add(egui::Slider::new(&mut self.settings.opacity, 0.1..=1.0).text("opacity"));
            });
            match self.settings.alignment {
                Some(_) => ui.weak("Aligned: with \"Show on bed\" on, the picture is laid over the design area."),
                None => ui.weak("Not aligned yet, so the picture only shows above. To lay it over the bed: 1. mark the target, 2. align."),
            };
            ui.collapsing("Fine tuning", |ui| {
                ui.weak("Small corrections after alignment: scale and rotation about the bed centre, then offset.");
                egui::Grid::new("camera-fine-tune").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    let ft = &mut self.settings.fine_tune;
                    ui.label("Offset X / Y");
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut ft.offset_x).range(-10_000.0..=10_000.0).speed(0.05).suffix(" mm"));
                        ui.add(egui::DragValue::new(&mut ft.offset_y).range(-10_000.0..=10_000.0).speed(0.05).suffix(" mm"));
                    });
                    ui.end_row();
                    ui.label("Scale X / Y");
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut ft.scale_x).range(0.1..=10.0).speed(0.001));
                        ui.add(egui::DragValue::new(&mut ft.scale_y).range(0.1..=10.0).speed(0.001));
                    });
                    ui.end_row();
                    ui.label("Rotation");
                    ui.add(egui::DragValue::new(&mut ft.rotation).range(-180.0..=180.0).speed(0.05).suffix("°"));
                    ui.end_row();
                    ui.label("");
                    if ui.small_button("Reset fine tuning").clicked() {
                        *ft = FineTune::default();
                    }
                    ui.end_row();
                });
            });
            ui.horizontal(|ui| {
                if ui.button("Export profile…").tip("Save the alignment and fine tuning for another computer").clicked() {
                    self.export_profile();
                }
                if ui.button("Import profile…").tip("Load a saved camera alignment and fine tuning").clicked() {
                    self.import_profile();
                }
            });
            if !self.status.is_empty() {
                ui.add(egui::Label::new(&self.status).wrap());
            }
            ui.horizontal(|ui| {
                ui.label("Target inset");
                ui.add(egui::DragValue::new(&mut self.settings.target_inset).range(5.0..=200.0).suffix(" mm"));
                ui.add(egui::DragValue::new(&mut self.settings.target_power).range(1.0..=100.0).suffix(" %"));
                ui.add(speed.edit(&mut self.settings.target_speed, 1.0..=1000.0));
            });
            ui.horizontal(|ui| {
                if ui.add_enabled(connected, egui::Button::new("1. Mark target")).tip("Burns a rectangle with corner crosses onto scrap material covering the bed").clicked() {
                    action = Some(CameraAction::MarkTarget(self.target_job(bed)));
                }
                let frame = self.stream.as_ref().and_then(CameraStream::latest);
                if ui.add_enabled(frame.is_some(), egui::Button::new("2. Align…")).tip("Click the four target corners in the camera image").clicked() {
                    let f = frame.expect("enabled only with a frame");
                    let texture = ui.ctx().load_texture("camera-align", egui::ColorImage::from_rgb([f.width, f.height], &f.rgb), egui::TextureOptions::LINEAR);
                    self.aligning = Some(Aligning { frame: f, texture, clicks: Vec::new() });
                }
                if self.settings.alignment.is_some() && ui.small_button("Forget").clicked() {
                    self.settings.alignment = None;
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                let frame = self.stream.as_ref().and_then(CameraStream::latest);
                let ready = frame.is_some() && effective_alignment.is_some();
                let hint = "Finds items laid on the bed and outlines each on tool layer Tool1, as slots for Arrange > Place on Each Slot";
                if ui.add_enabled(ready, egui::Button::new("Detect items")).tip(hint).disabled_tip("Start the camera and align it first").clicked()
                    && let (Some(f), Some(to_image)) = (frame, effective_alignment.and_then(|a| a.inverse()))
                {
                    let options = er_camera::detect::DetectOptions { resolution: 1.0, threshold: self.settings.detect_threshold, min_area: self.settings.detect_min_area };
                    action = Some(CameraAction::Detected(er_camera::detect::detect_items(&f, &to_image, bed, &options)));
                }
                ui.add(egui::DragValue::new(&mut self.settings.detect_threshold).range(5..=200).prefix("contrast ")).tip("How different from the bed an item must look; raise it if shadows or bed marks are picked up");
                ui.add(egui::DragValue::new(&mut self.settings.detect_min_area).range(4.0..=100_000.0).speed(5.0).prefix("min ").suffix(" mm²")).tip("Ignore anything smaller than this");
            });
        });
        action
    }

    fn export_profile(&mut self) {
        let profile = CameraProfile::new(self.settings.alignment, self.settings.fine_tune.sanitized());
        let text = match profile.to_json() {
            Ok(t) => t,
            Err(e) => {
                self.status = format!("Couldn't export camera profile: {e}");
                return;
            }
        };
        let Some(path) = rfd::FileDialog::new().add_filter("EtchRay camera profile", &["json"]).set_file_name("etchray-camera-profile.json").save_file() else { return };
        self.status = match std::fs::write(&path, text) {
            Ok(()) => format!("Saved camera profile to {}.", path.display()),
            Err(e) => format!("Couldn't save camera profile: {e}"),
        };
    }

    fn import_profile(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter("EtchRay camera profile", &["json"]).pick_file() else { return };
        if let Ok(meta) = std::fs::metadata(&path)
            && meta.len() as usize > er_camera::profile::MAX_PROFILE_BYTES
        {
            self.status = "Couldn't import camera profile: the file is larger than 256 KiB.".into();
            return;
        }
        let profile = match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| CameraProfile::from_json(&t)) {
            Ok(p) => p,
            Err(e) => {
                self.status = format!("Couldn't import camera profile: {e}");
                return;
            }
        };
        self.settings.alignment = profile.alignment;
        self.settings.fine_tune = profile.fine_tune;
        self.status = if self.settings.alignment.is_some() { format!("Loaded camera profile from {}.", path.display()) } else { format!("Loaded camera profile from {} (no alignment stored).", path.display()) };
    }

    /// The alignment window: click the four target corners in order.
    pub fn alignment_window(&mut self, ctx: &egui::Context, bed: (f64, f64)) {
        let corners = self.target_corners(bed);
        let Some(a) = &mut self.aligning else { return };
        let mut open = true;
        let mut done = false;
        crate::dialogs::centered(ctx, "Align camera").open(&mut open).default_size([900.0, 650.0]).show(ctx, |ui| {
            let next = a.clicks.len();
            if next < 4 {
                ui.label(format!("Click the {} corner of the marked rectangle (cross centre).", CORNER_NAMES[next]));
            } else {
                ui.label("All four corners set.");
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(!a.clicks.is_empty(), egui::Button::new("Undo last click")).clicked() {
                    a.clicks.pop();
                }
                if ui.add_enabled(a.clicks.len() == 4, egui::Button::new("Save alignment")).clicked() {
                    done = true;
                }
            });
            let (fw, fh) = (a.frame.width as f32, a.frame.height as f32);
            let avail = ui.available_size();
            let scale = (avail.x / fw).min(avail.y / fh).max(0.05);
            let (rect, response) = ui.allocate_exact_size(egui::vec2(fw * scale, fh * scale), egui::Sense::click());
            let painter = ui.painter_at(rect);
            painter.image(a.texture.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            if response.clicked() && a.clicks.len() < 4
                && let Some(p) = response.interact_pointer_pos() {
                    let px = ((p.x - rect.min.x) / scale) as f64;
                    let py = ((p.y - rect.min.y) / scale) as f64;
                    a.clicks.push((px, py));
                }
            let to_screen = |(x, y): (f64, f64)| egui::pos2(rect.min.x + x as f32 * scale, rect.min.y + y as f32 * scale);
            for (i, c) in a.clicks.iter().enumerate() {
                let s = to_screen(*c);
                painter.circle_stroke(s, 8.0, Stroke::new(2.0, Color32::RED));
                painter.text(s + egui::vec2(10.0, -10.0), egui::Align2::LEFT_BOTTOM, CORNER_NAMES[i], egui::FontId::proportional(14.0), Color32::RED);
            }
            if a.clicks.len() > 1 {
                let mut pts: Vec<egui::Pos2> = a.clicks.iter().map(|c| to_screen(*c)).collect();
                if a.clicks.len() == 4 {
                    pts.push(pts[0]);
                }
                painter.add(egui::Shape::line(pts, Stroke::new(1.0, Color32::RED)));
            }
        });
        if done {
            let clicks: [(f64, f64); 4] = a.clicks.clone().try_into().expect("four clicks");
            self.settings.alignment = Homography::from_points(clicks, corners);
            self.aligning = None;
        } else if !open {
            self.aligning = None;
        }
    }
}

/// Draws the camera image warped onto the bed, as a grid of textured quads.
pub fn draw_overlay(painter: &egui::Painter, overlay: &Overlay, bed: (f64, f64), to_screen: impl Fn(Point) -> egui::Pos2) {
    const N: usize = 24;
    let tint = Color32::from_white_alpha((overlay.opacity * 255.0) as u8);
    let mut mesh = egui::Mesh::with_texture(overlay.texture);
    let (w, h) = overlay.image_size;
    let mut index = vec![None; (N + 1) * (N + 1)];
    for j in 0..=N {
        for i in 0..=N {
            let p = Point::new(bed.0 * i as f64 / N as f64, bed.1 * j as f64 / N as f64);
            let (u, v) = overlay.bed_to_image.apply((p.x, p.y));
            let uv = egui::pos2((u / w) as f32, (v / h) as f32);
            if (-0.02..=1.02).contains(&uv.x) && (-0.02..=1.02).contains(&uv.y) {
                index[j * (N + 1) + i] = Some(mesh.vertices.len() as u32);
                mesh.vertices.push(egui::epaint::Vertex { pos: to_screen(p), uv, color: tint });
            }
        }
    }
    for j in 0..N {
        for i in 0..N {
            let at = |di: usize, dj: usize| index[(j + dj) * (N + 1) + i + di];
            if let (Some(a), Some(b), Some(c), Some(d)) = (at(0, 0), at(1, 0), at(1, 1), at(0, 1)) {
                mesh.add_triangle(a, b, c);
                mesh.add_triangle(a, c, d);
            }
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}
