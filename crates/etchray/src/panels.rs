//! Right-hand panels (Layers and Laser sections), the colour palette, and the Cut Settings Editor.

use crate::tips::Tip;
use crate::app::EtchRayApp;
use crate::canvas::Tool;
use crate::icons::Icon;
use er_doc::{DitherMode, ImageAdjust, Layer, LayerMode, ShapeKind};
use eframe::egui::{self, Color32};
use serde::{Deserialize, Serialize};

/// One of the four recipes a material can carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialSlot {
    Line,
    FillScan,
    FillContour,
    Image,
}

impl MaterialSlot {
    pub const ALL: [MaterialSlot; 4] = [MaterialSlot::Line, MaterialSlot::FillScan, MaterialSlot::FillContour, MaterialSlot::Image];

    pub fn label(self) -> &'static str {
        match self {
            MaterialSlot::Line => "Line",
            MaterialSlot::FillScan => "Fill (scan line)",
            MaterialSlot::FillContour => "Fill (contour)",
            MaterialSlot::Image => "Image",
        }
    }

    /// The layer mode this recipe drives.
    fn mode(self) -> LayerMode {
        match self {
            MaterialSlot::Line => LayerMode::Line,
            MaterialSlot::FillScan | MaterialSlot::FillContour => LayerMode::Fill,
            MaterialSlot::Image => LayerMode::Image,
        }
    }

    /// Whether the recipe fills with contour rings rather than scan lines.
    fn contour(self) -> bool {
        self == MaterialSlot::FillContour
    }

    /// The recipe a layer uses when it is set to this mode.
    fn for_mode(mode: LayerMode, contour: bool) -> Self {
        match mode {
            LayerMode::Line => MaterialSlot::Line,
            LayerMode::Image => MaterialSlot::Image,
            LayerMode::Fill | LayerMode::FillThenLine if contour => MaterialSlot::FillContour,
            LayerMode::Fill | LayerMode::FillThenLine => MaterialSlot::FillScan,
        }
    }
}

/// A material's recipes. `None` means "use the Default material's recipe for this mode".
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MaterialModes {
    #[serde(default)]
    pub line: Option<Layer>,
    #[serde(default)]
    pub fill_scan: Option<Layer>,
    #[serde(default)]
    pub fill_contour: Option<Layer>,
    #[serde(default)]
    pub image: Option<Layer>,
}

impl MaterialModes {
    fn get(&self, slot: MaterialSlot) -> Option<&Layer> {
        match slot {
            MaterialSlot::Line => self.line.as_ref(),
            MaterialSlot::FillScan => self.fill_scan.as_ref(),
            MaterialSlot::FillContour => self.fill_contour.as_ref(),
            MaterialSlot::Image => self.image.as_ref(),
        }
    }

    fn slot_mut(&mut self, slot: MaterialSlot) -> &mut Option<Layer> {
        match slot {
            MaterialSlot::Line => &mut self.line,
            MaterialSlot::FillScan => &mut self.fill_scan,
            MaterialSlot::FillContour => &mut self.fill_contour,
            MaterialSlot::Image => &mut self.image,
        }
    }

    fn set(&mut self, slot: MaterialSlot, layer: Option<Layer>) {
        *self.slot_mut(slot) = layer;
    }
}

/// A material in the library, e.g. "MDF 3 mm", with a recipe for each mode it overrides.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Material {
    pub name: String,
    #[serde(default)]
    pub modes: MaterialModes,
}

impl Material {
    /// A recipe from this material, if it has one.
    fn recipe(&self, slot: MaterialSlot) -> Option<&Layer> {
        self.modes.get(slot)
    }

    /// The starting recipe for a slot, used by the Default material.
    fn built_in(slot: MaterialSlot) -> Layer {
        let mut layer = Layer::new(0);
        layer.name = slot.label().to_string();
        layer.mode = slot.mode();
        layer.offset_fill = slot.contour();
        layer
    }

    /// Makes every stored recipe's mode and fill style match the slot that holds it.
    fn normalize_mode(&mut self) {
        for slot in MaterialSlot::ALL {
            if let Some(layer) = self.modes.slot_mut(slot) {
                layer.mode = slot.mode();
                layer.offset_fill = slot.contour();
            }
        }
    }

    /// The modes this material overrides, in a short form for the list.
    fn summary(&self, is_default: bool) -> String {
        if is_default {
            return "Fallback for every mode".into();
        }
        let modes: Vec<&str> = MaterialSlot::ALL.iter().filter(|slot| self.recipe(**slot).is_some()).map(|slot| slot.label()).collect();
        if modes.is_empty() { "Uses Default".into() } else { modes.join(" · ") }
    }
}

/// The built-in first material. Its recipes are the fallback for every material that opts out.
pub(crate) fn default_material() -> Material {
    let mut material = Material { name: "Default".into(), modes: MaterialModes::default() };
    for slot in MaterialSlot::ALL {
        material.modes.set(slot, Some(Material::built_in(slot)));
    }
    material
}

/// Makes sure the library starts with a complete Default material.
pub(crate) fn normalize_library(mut library: Vec<Material>) -> Vec<Material> {
    let mut default = match library.iter().position(|m| m.name.eq_ignore_ascii_case("Default")) {
        Some(i) => library.remove(i),
        None => default_material(),
    };
    default.name = "Default".into();
    library.retain(|m| !m.name.eq_ignore_ascii_case("Default"));
    for slot in MaterialSlot::ALL {
        if default.modes.get(slot).is_none() {
            default.modes.set(slot, Some(Material::built_in(slot)));
        }
    }
    library.insert(0, default);
    for material in &mut library {
        material.normalize_mode();
    }
    library
}

/// The flat presets saved before the material library. Kept in the storage format for migration.
#[derive(Debug, Deserialize)]
pub(crate) struct OldPreset {
    pub name: String,
    pub settings: Layer,
}

/// The operation-list material saved by the first material-library version.
#[derive(Debug, Deserialize)]
pub(crate) struct OldMaterial {
    pub name: String,
    #[serde(default)]
    pub operations: Vec<OldPreset>,
}

/// Old flat presets become one material each, with the recipe for the mode it was saved with.
pub(crate) fn migrate_presets(presets: Vec<OldPreset>) -> Vec<Material> {
    let mut library = Vec::new();
    for preset in presets {
        let slot = MaterialSlot::for_mode(preset.settings.mode, preset.settings.offset_fill);
        let mut material = Material { name: unique_material_name(&library, &preset.name), modes: MaterialModes::default() };
        let mut recipe = preset.settings;
        recipe.name = slot.label().to_string();
        recipe.mode = slot.mode();
        recipe.offset_fill = slot.contour();
        material.modes.set(slot, Some(recipe));
        library.push(material);
    }
    library
}

/// Old operation lists become materials; later operations for the same mode win.
pub(crate) fn migrate_operations(materials: Vec<OldMaterial>) -> Vec<Material> {
    materials
        .into_iter()
        .map(|old| {
            let mut material = Material { name: old.name, modes: MaterialModes::default() };
            for operation in old.operations {
                let slot = MaterialSlot::for_mode(operation.settings.mode, operation.settings.offset_fill);
                let mut recipe = operation.settings;
                recipe.name = slot.label().to_string();
                recipe.mode = slot.mode();
                recipe.offset_fill = slot.contour();
                material.modes.set(slot, Some(recipe));
            }
            material
        })
        .collect()
}

/// A name not already used by a material (ignoring case).
pub(crate) fn unique_material_name(existing: &[Material], name: &str) -> String {
    let name = name.trim();
    let taken = |candidate: &str| existing.iter().any(|m| m.name.eq_ignore_ascii_case(candidate));
    if !taken(name) {
        return name.to_string();
    }
    for n in 2.. {
        let candidate = format!("{name} ({n})");
        if !taken(&candidate) {
            return candidate;
        }
    }
    unreachable!()
}

/// The recipe for a mode, from `index` or, if that material opts out, from Default.
fn material_recipe(library: &[Material], index: usize, mode: LayerMode, contour: bool) -> Option<Layer> {
    let slot = MaterialSlot::for_mode(mode, contour);
    let defaults = library.first()?;
    library.get(index).and_then(|m| m.recipe(slot)).or_else(|| defaults.recipe(slot)).cloned()
}

/// Copies a material's recipe onto a layer, keeping the layer's name, colour and output flags.
fn apply_material_mode(layer: &mut Layer, library: &[Material], index: usize, mode: LayerMode, contour: bool) {
    let Some(recipe) = material_recipe(library, index, mode, contour) else { return };
    let name = layer.name.clone();
    let custom_color = layer.custom_color;
    let added = layer.added;
    let visible = layer.visible;
    let output = layer.output;
    *layer = recipe;
    layer.name = name;
    layer.custom_color = custom_color;
    layer.added = added;
    layer.visible = visible;
    layer.output = output;
    layer.mode = mode;
    layer.offset_fill = contour && matches!(mode, LayerMode::Fill | LayerMode::FillThenLine);
}

/// What the Mode drop-downs offer. Fill comes in scan-line and contour flavours, each of which
/// can also be combined with a line pass.
const LAYER_MODE_OPTIONS: [(LayerMode, bool, &str); 6] = [
    (LayerMode::Line, false, "Line"),
    (LayerMode::Fill, false, "Fill (scan line)"),
    (LayerMode::Fill, true, "Fill (contour)"),
    (LayerMode::FillThenLine, false, "Fill (scan line) + line"),
    (LayerMode::FillThenLine, true, "Fill (contour) + line"),
    (LayerMode::Image, false, "Image"),
];

/// The label of the option matching a layer's mode and fill style.
fn mode_option_label(layer: &Layer) -> &'static str {
    LAYER_MODE_OPTIONS
        .iter()
        .find(|(mode, contour, _)| *mode == layer.mode && (*mode == LayerMode::Line || *mode == LayerMode::Image || *contour == layer.offset_fill))
        .map(|(_, _, label)| *label)
        .unwrap_or("Custom")
}

/// A Mode drop-down that reports the chosen option, or None when it did not change.
fn layer_mode_combo(ui: &mut egui::Ui, id_salt: impl std::hash::Hash + std::fmt::Debug, layer: &Layer, width: f32) -> Option<(LayerMode, bool)> {
    let mut chosen = None;
    egui::ComboBox::from_id_salt(id_salt).selected_text(mode_option_label(layer)).width(width).show_ui(ui, |ui| {
        for &(mode, contour, label) in &LAYER_MODE_OPTIONS {
            let current = mode == layer.mode && (mode == LayerMode::Line || mode == LayerMode::Image || contour == layer.offset_fill);
            if ui.selectable_label(current, label).clicked() && !current {
                chosen = Some((mode, contour));
            }
        }
    });
    chosen
}

/// A material open in the editor: the library index (None for a new or copied material), the
/// working copy, and the mode tab being shown.
pub(crate) struct MaterialEditor {
    pub index: Option<usize>,
    pub material: Material,
    pub slot: MaterialSlot,
    pub error: Option<String>,
}

/// Whether the name prompt is adding a new material or copying an existing one.
#[derive(Debug, Clone, Copy)]
pub(crate) enum MaterialNameAction {
    Add,
    Copy(usize),
}

/// The JSON file used by Import and Export.
#[derive(Serialize, Deserialize)]
struct MaterialFile {
    #[serde(default = "material_file_version")]
    version: u32,
    materials: Vec<Material>,
}

fn material_file_version() -> u32 {
    1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutsTab {
    Layers,
    Move,
    Console,
    /// How to use the current tool, plus general tips.
    Tips,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaserTab {
    Laser,
    Library,
    Art,
    Shape,
    Variables,
    Camera,
    History,
}

fn swatch(ui: &mut egui::Ui, index: usize, rgb: [u8; 3], size: f32) -> egui::Response {
    faded_swatch(ui, index, rgb, size, 1.0)
}

/// The red used for outlines that won't close: the Layers panel's warning disc and its text.
const PROBLEM: Color32 = Color32::from_rgb(214, 40, 32);

/// What the popup for a layer's outline warning asked to do.
enum ProblemAct {
    Fix,
    Show,
    Ignore,
}

/// A layer drag/drop or context-menu move request.
enum LayerReorder {
    Step { index: usize, delta: isize },
    Drop { source: usize, target: usize },
}

/// A red disc with a white exclamation mark: this layer has outline warnings. Clicking it lists
/// them and offers repairs, ignoring them or framing them, so the problem is where the layer is,
/// not only in the status bar.
fn problem_badge(ui: &mut egui::Ui, count: usize, popup: egui::Id) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(17.0, 17.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let centre = rect.center();
        ui.painter().circle_filled(centre, 7.5, PROBLEM);
        ui.painter().text(centre - egui::vec2(0.0, 1.0), egui::Align2::CENTER_CENTER, "!", egui::FontId::proportional(12.0), Color32::WHITE);
    }
    if egui::Popup::is_id_open(ui.ctx(), popup) {
        // The list is showing: no tooltip over it.
        return response;
    }
    let hover = if count == 1 { "1 outline warning on this layer: click to see, fix or ignore it".to_string() } else { format!("{count} outline warnings on this layer: click to see, fix or ignore them") };
    response.tip(hover)
}

/// Whether a layer is an Image layer for a LaserPecker 2, whose resolution is then picked from a
/// drop-down instead of typing a line interval. (Fill layers keep the interval: the resolution
/// nearest it is used.)
fn lp2_bitmap(controller: crate::laser::ControllerKind, mode: LayerMode) -> bool {
    controller == crate::laser::ControllerKind::Lp2 && mode == LayerMode::Image
}

/// The LaserPecker 2's bitmap resolutions as a drop-down. Each sets the layer's line interval to
/// the matching pixel size, so the picture is prepared at exactly the resolution sent.
fn lp2_resolution(ui: &mut egui::Ui, id: &str, interval: &mut f64) {
    let current = er_lp2::Resolution::for_interval(*interval);
    egui::ComboBox::from_id_salt(id).selected_text(current.label()).show_ui(ui, |ui| {
        for r in er_lp2::Resolution::ALL {
            let pixel = 1.0 / r.pixels_per_mm();
            if ui.selectable_label(r == current, format!("{} ({pixel:.3} mm)", r.label())).tip("Finer is slower, and the file sent is bigger").clicked() {
                *interval = pixel;
            }
        }
    });
}

/// A layer colour swatch drawn at `opacity` (faded for layers with Output off).
fn faded_swatch(ui: &mut egui::Ui, index: usize, [r, g, b]: [u8; 3], size: f32, opacity: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size * 1.6, size), egui::Sense::click());
    let fill = Color32::from_rgb(r, g, b).gamma_multiply(opacity);
    ui.painter().rect_filled(rect, 2.0, fill);
    let text = if (r as u32 + g as u32 + b as u32) > 380 { Color32::BLACK } else { Color32::WHITE };
    let label = er_doc::layer_label(index);
    // Longer labels (100-255, Tool1) a little smaller, to stay inside the swatch.
    let scale = match label.len() {
        0..=2 => 0.7,
        3 => 0.6,
        _ => 0.42,
    };
    let font = egui::FontId::proportional(size * scale);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, label, font, text.gamma_multiply(opacity.max(0.5)));
    response
}

/// The Envelope's handle grid over a preview of the shape: drag a handle to bend the shape.
fn envelope_editor(ui: &mut egui::Ui, before: &er_geom::BezPath, cols: u32, rows: u32, moves: &mut [(f64, f64)]) {
    let Some(b) = er_geom::bounds(before).filter(|b| b.width() > 0.0 && b.height() > 0.0) else { return };
    // The preview keeps the shape's proportions, with room round it for handles dragged outside.
    const ROOM: f32 = 32.0;
    let ratio = (b.height() / b.width()) as f32;
    let max_w = ui.available_width().min(260.0) - 2.0 * ROOM;
    let inner_h = (max_w * ratio).clamp(40.0, 160.0);
    let inner_w = (inner_h / ratio).min(max_w);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(inner_w + 2.0 * ROOM, inner_h + 2.0 * ROOM), egui::Sense::hover());
    let inner = rect.shrink(ROOM);
    let to_screen = |u: f64, v: f64| egui::pos2(inner.left() + u as f32 * inner.width(), inner.top() + v as f32 * inner.height());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
    let bent = er_doc::effects::Effect::Envelope { cols, rows, moves: moves.to_vec() }.apply(before.clone());
    let ink = ui.visuals().text_color();
    for line in er_geom::flatten(&bent, b.width().max(b.height()) / 300.0) {
        let pts: Vec<egui::Pos2> = line.points.iter().map(|p| to_screen((p.x - b.x0) / b.width(), (p.y - b.y0) / b.height())).collect();
        painter.add(if line.closed { egui::Shape::closed_line(pts, egui::Stroke::new(1.2, ink)) } else { egui::Shape::line(pts, egui::Stroke::new(1.2, ink)) });
    }
    let accent = ui.visuals().selection.stroke.color;
    let at = |i: u32, j: u32, m: &[(f64, f64)]| {
        let (mx, my) = m[(j * (cols + 1) + i) as usize];
        to_screen(i as f64 / cols as f64 + mx, j as f64 / rows as f64 + my)
    };
    for j in 0..=rows {
        for i in 0..=cols {
            if i < cols {
                painter.line_segment([at(i, j, moves), at(i + 1, j, moves)], egui::Stroke::new(1.0, accent.gamma_multiply(0.5)));
            }
            if j < rows {
                painter.line_segment([at(i, j, moves), at(i, j + 1, moves)], egui::Stroke::new(1.0, accent.gamma_multiply(0.5)));
            }
        }
    }
    for j in 0..=rows {
        for i in 0..=cols {
            let k = (j * (cols + 1) + i) as usize;
            let c = at(i, j, moves);
            let handle = ui.interact(egui::Rect::from_center_size(c, egui::vec2(12.0, 12.0)), ui.scope_id().with(("envelope-handle", k)), egui::Sense::drag());
            if handle.dragged() {
                let d = handle.drag_delta();
                // Kept inside the box, so a handle can't be dragged out of reach.
                let edge = rect.shrink(6.0);
                let (home_u, home_v) = (i as f64 / cols as f64, j as f64 / rows as f64);
                let u = (home_u + moves[k].0 + (d.x / inner.width()) as f64).clamp(((edge.left() - inner.left()) / inner.width()) as f64, ((edge.right() - inner.left()) / inner.width()) as f64);
                let v = (home_v + moves[k].1 + (d.y / inner.height()) as f64).clamp(((edge.top() - inner.top()) / inner.height()) as f64, ((edge.bottom() - inner.top()) / inner.height()) as f64);
                moves[k] = (u - home_u, v - home_v);
            }
            let fill = if handle.hovered() || handle.dragged() { accent } else { Color32::WHITE };
            painter.rect(egui::Rect::from_center_size(c, egui::vec2(8.0, 8.0)), 1.0, fill, egui::Stroke::new(1.0, accent), egui::StrokeKind::Middle);
        }
    }
}

/// A section title bar like a dock header.
fn section_header(ui: &mut egui::Ui, title: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), egui::Sense::hover());
    // A deep blue in the light theme, where the selection colour is too pale under white text.
    let accent = if ui.visuals().dark_mode { ui.visuals().selection.bg_fill.gamma_multiply(0.85) } else { Color32::from_rgb(40, 115, 190) };
    ui.painter().rect_filled(rect, 0.0, accent);
    ui.painter().text(rect.left_center() + egui::vec2(6.0, 0.0), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(13.0), Color32::WHITE);
}

/// The section bar with a material drop-down on the right, used by the Layers heading.
/// Returns whether the user picked a material (also when it is the one already selected).
fn section_header_material(ui: &mut egui::Ui, title: &str, materials: &[String], selected: &mut usize) -> bool {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
    let accent = if ui.visuals().dark_mode { ui.visuals().selection.bg_fill.gamma_multiply(0.85) } else { Color32::from_rgb(40, 115, 190) };
    ui.painter().rect_filled(rect, 0.0, accent);
    ui.painter().text(rect.left_center() + egui::vec2(6.0, 0.0), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(13.0), Color32::WHITE);
    let width = 150.0_f32.min((rect.width() - 110.0).max(70.0));
    let combo_rect = egui::Rect::from_min_max(egui::pos2(rect.right() - width - 4.0, rect.top() + 2.0), egui::pos2(rect.right() - 4.0, rect.bottom() - 2.0));
    let mut picked = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(combo_rect).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        let text = materials.get(*selected).cloned().unwrap_or_else(|| "Default".into());
        egui::ComboBox::from_id_salt("cuts-material").selected_text(text).width(width - 8.0).show_ui(ui, |ui| {
            for (i, name) in materials.iter().enumerate() {
                if ui.selectable_label(*selected == i, name).clicked() {
                    *selected = i;
                    picked = true;
                }
            }
        });
    });
    picked
}

/// A button on the side ribbon: an icon over a short label, marked with a bar when selected.
/// `height` shrinks the button for short windows; under 44 px only the icon is shown.
fn ribbon_button(ui: &mut egui::Ui, icon: Icon, label: &str, selected: bool, height: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
    let v = ui.visuals();
    let bg = if selected {
        v.selection.bg_fill.gamma_multiply(0.35)
    } else if response.hovered() {
        v.widgets.hovered.weak_bg_fill
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect.shrink2(egui::vec2(3.0, 0.0)), 4.0, bg);
    if selected {
        let bar = egui::Rect::from_min_size(rect.left_top() + egui::vec2(0.0, 8.0), egui::vec2(3.0, rect.height() - 16.0));
        ui.painter().rect_filled(bar, 1.5, v.selection.stroke.color);
    }
    let ink = if selected { v.strong_text_color() } else { v.text_color() };
    let labelled = height >= 44.0;
    let icon_size = (height - 10.0).min(22.0);
    let icon_y = if labelled { rect.top() + 18.0 } else { rect.center().y };
    let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.center().x, icon_y), egui::vec2(icon_size, icon_size));
    crate::icons::paint(ui.painter(), icon_rect, icon, ink, v.selection.stroke.color);
    if labelled {
        ui.painter().text(egui::pos2(rect.center().x, rect.bottom() - 9.0), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(11.0), ink);
    }
    response
}

impl EtchRayApp {
    pub(crate) fn palette(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
            // Only the colour layers in use: the tool layers (Tool1, Tool2) are used by features such
            // as dimensions and jig slots, and are never sent to the laser.
            let mut shown = self.doc.palette_layers();
            if self.current_layer < er_doc::CUT_LAYER_COUNT && !shown.contains(&self.current_layer) {
                shown.push(self.current_layer);
            }
            let order = self.doc.layer_order();
            shown.sort_by_key(|i| order.iter().position(|j| j == i).unwrap_or(usize::MAX));
            let used = self.doc.used_layers();
            for i in shown {
                let r = swatch(ui, i, self.doc.layers[i].rgb(i), 20.0);
                if i == self.current_layer {
                    ui.painter().rect_stroke(r.rect.expand(1.5), 2.0, egui::Stroke::new(2.0, ui.visuals().strong_text_color()), egui::StrokeKind::Outside);
                }
                let r = r.tip("Put the selection on this layer, and draw new shapes on it. Right-click for its colour.");
                if r.clicked() {
                    self.assign_layer(i);
                }
                r.context_menu(|ui| {
                    ui.label(format!("Layer {} colour", er_doc::layer_label(i)));
                    self.layer_color_picker(ui, i);
                    if self.doc.layers[i].custom_color.is_some() && ui.button("Standard colour").clicked() {
                        self.set_layer_color(i, None);
                        ui.close();
                    }
                    ui.separator();
                    self.remove_layer_button(ui, i, used.contains(&i));
                });
            }
            let add = ui.add_enabled(self.doc.next_free_layer().is_some(), egui::Button::new("+").min_size(egui::vec2(32.0, 20.0)));
            if add.tip("Add a layer in a new colour").disabled_tip(format!("All {} layers are in use", er_doc::CUT_LAYER_COUNT)).clicked() {
                self.add_layer();
            }
        });
    }

    /// Sets up a newly added layer `i` in a fresh colour, with the active material's recipe for
    /// `mode`. The caller records the undo step.
    fn init_new_layer(&mut self, i: usize, mode: LayerMode, contour: bool) {
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as u64).unwrap_or(0);
        let color = self.doc.fresh_layer_color(seed);
        let material = self.prefs.layer_material;
        let layer = &mut self.doc.layers[i];
        *layer = Layer::new(i);
        layer.added = true;
        layer.custom_color = Some(color);
        apply_material_mode(layer, &self.library, material, mode, contour);
    }

    /// Adds the next free layer to the palette, in a colour unlike the others, and makes it current.
    /// It starts with the active material's Line recipe.
    pub(crate) fn add_layer(&mut self) {
        let Some(i) = self.doc.next_free_layer() else { return };
        self.checkpoint_named("Add layer");
        self.init_new_layer(i, LayerMode::Line, false);
        self.current_layer = i;
        self.status = match self.library.get(self.prefs.layer_material) {
            Some(m) => format!("Added layer {} using {}", er_doc::layer_label(i), m.name),
            None => format!("Added layer {}", er_doc::layer_label(i)),
        };
    }

    /// Adds a new layer and moves the selected shapes onto it, as one undo step. The new layer
    /// keeps the selected shapes' mode and takes the active material's recipe for it.
    pub(crate) fn move_selection_to_new_layer(&mut self) {
        let Some(i) = self.doc.next_free_layer() else {
            self.status = format!("All {} layers are in use", er_doc::CUT_LAYER_COUNT);
            return;
        };
        let (mode, contour) = self
            .selection
            .iter()
            .filter_map(|id| self.doc.shape(*id))
            .find_map(|s| self.doc.layers.get(s.layer))
            .map(|l| (l.mode, l.offset_fill))
            .unwrap_or((LayerMode::Line, false));
        self.checkpoint_named("Move to new layer");
        self.init_new_layer(i, mode, contour);
        for shape in self.doc.shapes.iter_mut().filter(|s| self.selection.contains(&s.id)) {
            shape.layer = i;
        }
        self.current_layer = i;
        self.status = format!("Moved selection to new layer {}", er_doc::layer_label(i));
    }

    /// Makes `index` the active material and applies its recipe for the current layer's mode to
    /// that layer, so choosing a material updates the settings shown in Layers.
    pub(crate) fn set_active_material(&mut self, index: usize) {
        let Some(material) = self.library.get(index) else { return };
        let name = material.name.clone();
        self.prefs.layer_material = index;
        if !self.apply_active_material_to_layers() {
            self.status = format!("Material: {name}");
        }
    }

    /// Applies the active material's recipes to every cutting layer, each according to its own
    /// mode. Tool layers are left alone. Returns whether anything changed.
    fn apply_active_material_to_layers(&mut self) -> bool {
        let index = self.prefs.layer_material;
        let Some(name) = self.library.get(index).map(|m| m.name.clone()) else { return false };
        let library = self.library.clone();
        let mut changed = false;
        for i in 0..self.doc.layers.len() {
            if er_doc::is_tool_layer(i) {
                continue;
            }
            let (mode, contour) = (self.doc.layers[i].mode, self.doc.layers[i].offset_fill);
            let mut settings = self.doc.layers[i].clone();
            apply_material_mode(&mut settings, &library, index, mode, contour);
            if settings != self.doc.layers[i] {
                if !changed {
                    self.checkpoint_named("Material settings");
                    changed = true;
                }
                self.doc.layers[i] = settings;
            }
        }
        if changed {
            self.status = format!("Applied \"{name}\" to all layers");
        }
        changed
    }

    /// The "Remove layer" menu item for layer `i`: removes it straight away when it's empty, or
    /// asks what to do with its shapes.
    fn remove_layer_button(&mut self, ui: &mut egui::Ui, i: usize, has_shapes: bool) {
        let shown = self.doc.palette_layers();
        let can = shown.len() > 1 || !shown.contains(&i);
        let label = if has_shapes { "Remove layer…" } else { "Remove layer" };
        if ui.add_enabled(can, egui::Button::new(label)).disabled_tip("A design always has at least one layer").clicked() {
            if has_shapes {
                let other = shown.iter().copied().find(|&j| j != i);
                self.removing_layer = Some((i, other));
            } else {
                self.remove_layer(i, None);
            }
            ui.close();
        }
    }

    /// Removes layer `i` (one undo step), moving its shapes to `move_to` or deleting them.
    fn remove_layer(&mut self, i: usize, move_to: Option<usize>) {
        self.checkpoint_named(&format!("Remove layer {}", er_doc::layer_label(i)));
        let n = self.doc.remove_layer(i, move_to);
        self.selection.retain(|id| self.doc.shape(*id).is_some());
        let shown = self.doc.palette_layers();
        if !shown.contains(&self.current_layer) {
            self.current_layer = move_to.unwrap_or(shown[0]);
        }
        self.status = match (n, move_to) {
            (0, _) => format!("Removed layer {}", er_doc::layer_label(i)),
            (n, Some(to)) => format!("Removed layer {}; moved its {n} shape(s) to layer {}", er_doc::layer_label(i), er_doc::layer_label(to)),
            (n, None) => format!("Removed layer {} and its {n} shape(s)", er_doc::layer_label(i)),
        };
    }

    /// Asks what to do with the shapes on a layer being removed.
    pub(crate) fn remove_layer_window(&mut self, ctx: &egui::Context) {
        let Some((i, mut move_to)) = self.removing_layer else { return };
        let count = self.doc.shapes.iter().filter(|s| s.layer == i).count();
        let others: Vec<usize> = self.doc.palette_layers().into_iter().filter(|&j| j != i).collect();
        let (mut open, mut done) = (true, None);
        crate::dialogs::window(ctx, &format!("Remove layer {}", er_doc::layer_label(i))).id(egui::Id::unique("remove-layer")).open(&mut open).show(ctx, |ui| {
            ui.label(format!("Layer {} has {count} shape(s) on it. What should happen to them?", er_doc::layer_label(i)));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let moving = move_to.is_some();
                if ui.add_enabled(!others.is_empty(), egui::RadioButton::new(moving, "Move them to layer")).clicked() && !moving {
                    move_to = others.first().copied();
                }
                if let Some(to) = move_to.as_mut() {
                    egui::ComboBox::from_id_salt("remove-layer-to").selected_text(er_doc::layer_label(*to)).width(60.0).show_ui(ui, |ui| {
                        for &j in &others {
                            ui.selectable_value(to, j, er_doc::layer_label(j));
                        }
                    });
                }
            });
            if ui.radio(move_to.is_none(), "Delete them too").clicked() {
                move_to = None;
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Remove layer").clicked() {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    done = Some(false);
                }
            });
        });
        match done {
            Some(true) => {
                self.removing_layer = None;
                self.remove_layer(i, move_to);
            }
            Some(false) => self.removing_layer = None,
            None => self.removing_layer = open.then_some((i, move_to)),
        }
    }

    /// A colour picker for layer `i`; dragging in it is one undo step.
    fn layer_color_picker(&mut self, ui: &mut egui::Ui, i: usize) {
        let [r, g, b] = self.doc.layers[i].rgb(i);
        let mut c = Color32::from_rgb(r, g, b);
        if egui::color_picker::color_picker_color32(ui, &mut c, egui::color_picker::Alpha::Opaque) {
            let now = ui.input(|i| i.time);
            self.checkpoint_merged("Layer colour", now);
            self.doc.layers[i].custom_color = Some([c.r(), c.g(), c.b()]);
        }
    }

    /// Sets (or with None, resets to standard) a layer's colour, as one undo step.
    fn set_layer_color(&mut self, i: usize, color: Option<[u8; 3]>) {
        if self.doc.layers[i].custom_color != color {
            self.checkpoint_named("Layer colour");
            self.doc.layers[i].custom_color = color;
        }
    }

    /// The right-hand side: Layers on top, Laser below, each with tabs.
    pub(crate) fn right_panels(&mut self, ui: &mut egui::Ui, bed: (f64, f64)) -> (Option<crate::laser::LaserAction>, Option<crate::camera::CameraAction>) {
        let (mut laser, mut camera) = (None, None);
        // The ribbon down the right edge picks what the two panels show: the top group the upper
        // panel, the bottom group the lower one.
        egui::Panel::right("ribbon").resizable(false).exact_size(64.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let top_group = [
                (CutsTab::Layers, Icon::Layers, "Layers", "Layers: the layer list and settings"),
                (CutsTab::Move, Icon::Move, "Move", "Move the laser head"),
                (CutsTab::Console, Icon::Console, "Console", "Send commands and see the controller's replies"),
                (CutsTab::Tips, Icon::Tips, "Tips", "How to use the current tool"),
            ];
            let bottom_group = [
                (LaserTab::Laser, Icon::Laser, "Laser", "Run, frame and home the laser"),
                (LaserTab::Library, Icon::Library, "Library", "Material Library: saved cut settings"),
                (LaserTab::Art, Icon::Art, "Art", "Ready-made art to add"),
                (LaserTab::Shape, Icon::Shape, "Shape", "The selected shape's settings"),
                (LaserTab::Variables, Icon::Variables, "Variables", "Variable text: serial numbers, dates, merged data"),
                (LaserTab::Camera, Icon::Camera, "Camera", "Camera over the bed"),
                (LaserTab::History, Icon::History, "History", "Every step; click one to go back to it"),
            ];
            // 11 buttons and the divider: shrink them to fit a short window (icons only below
            // 44 px).
            let room = ui.available_height() - 30.0;
            let h = (room / 11.0 - 2.0).clamp(30.0, 52.0);
            let tip = |label: &str, tip: &str| if h < 44.0 { format!("{label}: {tip}") } else { tip.to_string() };
            let mut cuts_tab = self.cuts_tab;
            let mut laser_tab = self.laser_tab;
            let mut top = |ui: &mut egui::Ui| {
                ui.add_space(4.0);
                for (tab, icon, label, t) in top_group {
                    if ribbon_button(ui, icon, label, cuts_tab == tab, h).tip(tip(label, t)).clicked() {
                        cuts_tab = tab;
                    }
                }
            };
            if room >= 11.0 * (h + 2.0) {
                // The top group at the top, beside the upper panel; the bottom group anchored to
                // the bottom of the window, beside the lower panel.
                top(ui);
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                    ui.add_space(4.0);
                    for (tab, icon, label, t) in bottom_group.into_iter().rev() {
                        if ribbon_button(ui, icon, label, laser_tab == tab, h).tip(tip(label, t)).clicked() {
                            laser_tab = tab;
                        }
                    }
                    ui.add_space(4.0);
                    ui.separator();
                });
            } else {
                // Too short even for the smallest buttons: one scrolling column.
                egui::ScrollArea::vertical().id_salt("ribbon-scroll").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                    top(ui);
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(4.0);
                    for (tab, icon, label, t) in bottom_group {
                        if ribbon_button(ui, icon, label, laser_tab == tab, h).tip(tip(label, t)).clicked() {
                            laser_tab = tab;
                        }
                    }
                });
            }
            self.cuts_tab = cuts_tab;
            self.laser_tab = laser_tab;
        });
        egui::Panel::right("panels").default_size(420.0).min_size(330.0).show(ui, |ui| {
            let half = (ui.available_height() - 30.0) / 2.0;
            let cuts_title = match self.cuts_tab {
                CutsTab::Layers => "Layers",
                CutsTab::Move => "Move",
                CutsTab::Console => "Console",
                CutsTab::Tips => "Tips",
            };
            if self.cuts_tab == CutsTab::Layers {
                let names: Vec<String> = self.library.iter().map(|m| m.name.clone()).collect();
                let mut selected = self.prefs.layer_material.min(names.len().saturating_sub(1));
                if section_header_material(ui, cuts_title, &names, &mut selected) {
                    self.set_active_material(selected);
                } else {
                    self.prefs.layer_material = selected;
                }
            } else {
                section_header(ui, cuts_title);
            }
            ui.allocate_ui(egui::vec2(ui.available_width(), half), |ui| {
                ui.set_min_height(half);
                // The layer colours sit above the layer list, outside its scrolling.
                let top = ui.cursor().top();
                if self.cuts_tab == CutsTab::Layers {
                    self.palette(ui);
                    ui.separator();
                }
                let list_height = (half - (ui.cursor().top() - top)).max(40.0);
                egui::ScrollArea::vertical().id_salt("cuts-scroll").max_height(list_height).show(ui, |ui| match self.cuts_tab {
                    CutsTab::Layers => self.layers_panel(ui),
                    CutsTab::Move => {
                        let (u, axes) = (self.prefs.units, self.display_axes());
                        self.laser.move_panel(ui, bed, u, axes);
                    }
                    CutsTab::Console => self.laser.console_panel(ui),
                    CutsTab::Tips => self.tips_panel(ui),
                });
            });
            ui.separator();
            section_header(
                ui,
                match self.laser_tab {
                    LaserTab::Laser => "Laser",
                    LaserTab::Library => "Material Library",
                    LaserTab::Art => "Art",
                    LaserTab::Shape => "Shape",
                    LaserTab::Variables => "Variables",
                    LaserTab::Camera => "Camera",
                    LaserTab::History => "History",
                },
            );
            let rest = ui.available_height();
            egui::ScrollArea::vertical().id_salt("laser-scroll").max_height(rest).show(ui, |ui| match self.laser_tab {
                LaserTab::Laser => {
                    let (a, devices) = self.laser.panel(ui, self.farm.settings.configured(), self.prefs.units);
                    laser = a;
                    if devices {
                        self.show_devices = true;
                    }
                }
                LaserTab::Library => self.library_panel(ui),
                LaserTab::Art => self.art_panel(ui),
                LaserTab::Shape => self.properties_panel(ui),
                LaserTab::Variables => self.variables_panel(ui),
                LaserTab::Camera => camera = self.camera.panel(ui, bed, self.laser.device.connected, self.laser.speed(self.prefs.units)),
                LaserTab::History => self.history_panel(ui),
            });
        });
        (laser, camera)
    }

    /// The Tips tab: how to use the tool in hand, then tips that apply everywhere.
    fn tips_panel(&mut self, ui: &mut egui::Ui) {
        let tool = self.canvas.tool;
        ui.horizontal(|ui| {
            crate::icons::button(ui, tool.icon(), 22.0, false, true, tool.label());
            ui.strong(format!("{} tool", tool.label()));
        });
        let bullet = |ui: &mut egui::Ui, text: &str| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label("•");
                ui.label(text);
            });
        };
        for tip in tool.tips() {
            bullet(ui, tip);
        }
        ui.add_space(6.0);
        ui.strong("Anywhere");
        for tip in [
            "Mouse wheel zooms; drag with the middle or right mouse button to pan.",
            "Esc goes back to the Select tool; Delete removes the selection.",
            "Click a palette colour to put the selection on that layer, or right-click the selection and choose Move to Layer.",
            "Ctrl+Z undoes, Ctrl+Y redoes; the History tab lists every step.",
            "Alt+P previews the job before you run it.",
        ] {
            bullet(ui, tip);
        }
    }

    /// The layer table: one row per layer in use or added, plus quick settings for the current layer.
    pub(crate) fn layers_panel(&mut self, ui: &mut egui::Ui) {
        let speed = self.laser.speed(self.prefs.units);
        let used_set = self.doc.used_layers();
        let order = self.doc.layer_order();
        let mut used: Vec<usize> = order
            .iter()
            .copied()
            .filter(|&i| !er_doc::is_tool_layer(i) && (used_set.contains(&i) || self.doc.layers[i].added))
            .collect();
        used.extend(order.iter().copied().filter(|&i| er_doc::is_tool_layer(i) && used_set.contains(&i)));
        if used.is_empty() {
            ui.weak("No shapes yet. Draw or import something; click a colour above to set its layer, or + to add one.");
            return;
        }
        let cut_layers: Vec<usize> = used.iter().copied().filter(|&i| !er_doc::is_tool_layer(i)).collect();
        let mut layers = self.doc.layers.clone();
        let revision = self.revision;
        let mut open_editor = None;
        // An outline warning's list entry was clicked: (issue index, what to do).
        let mut act: Option<(usize, ProblemAct)> = None;
        let mut reorder: Option<LayerReorder> = None;
        egui::Grid::new("layers").num_columns(7).striped(true).spacing([6.0, 3.0]).show(ui, |ui| {
            let speed_power = if speed.depth { "Dpt/Pwr" } else { "Spd/Pwr" };
            for h in ["#", "Layer", "Mode", speed_power, "Output", "Show", "Air"] {
                ui.strong(h);
            }
            ui.end_row();
            for &i in &used {
                let selected = i == self.current_layer;
                let is_tool = er_doc::is_tool_layer(i);
                let cell = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if !is_tool {
                        let handle = ui.dnd_drag_source(egui::Id::unique(("layer-drag", i)), i, |ui| {
                            ui.add_sized([16.0, 18.0], egui::Label::new(egui::RichText::new("\u{2807}").weak()).sense(egui::Sense::drag()));
                        });
                        handle.response.tip("Drag onto another layer to reorder. Top of the list cuts first.");
                    }
                    let name = ui
                        .selectable_label(selected, &layers[i].name)
                        .tip(if is_tool { "Tool layer (never sent to the laser)" } else { "Right-click to reorder or remove this layer" });
                    if name.clicked() {
                        self.current_layer = i;
                    }
                    if !is_tool {
                        let has_shapes = self.doc.shapes.iter().any(|s| s.layer == i);
                        name.context_menu(|ui| {
                            let pos = cut_layers.iter().position(|&j| j == i).unwrap_or(0);
                            if ui.add_enabled(pos > 0, egui::Button::new("Move layer up")).clicked() {
                                reorder = Some(LayerReorder::Step { index: i, delta: -1 });
                                ui.close();
                            }
                            if ui.add_enabled(pos + 1 < cut_layers.len(), egui::Button::new("Move layer down")).clicked() {
                                reorder = Some(LayerReorder::Step { index: i, delta: 1 });
                                ui.close();
                            }
                            ui.separator();
                            self.remove_layer_button(ui, i, has_shapes);
                        });
                    }
                    if name.double_clicked() {
                        open_editor = Some(i);
                    }
                    // Outlines that won't close are marked next to the layer's name: click the disc
                    // to read them and repair them here.
                    let problems: Vec<usize> = self.issues.iter().enumerate().filter(|(_, issue)| issue.layer == i).map(|(k, _)| k).collect();
                    if !problems.is_empty() {
                        let popup = egui::Id::unique(("layer-problems", i));
                        let badge = problem_badge(ui, problems.len(), popup);
                        egui::Popup::menu(&badge)
                            .id(popup)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show(|ui| {
                                ui.set_max_width(360.0);
                                let count = problems.len();
                                ui.label(egui::RichText::new(format!("{count} outline warning{} on layer {}", if count == 1 { "" } else { "s" }, er_doc::layer_label(i))).strong());
                                for (n, &k) in problems.iter().enumerate() {
                                    let issue = &self.issues[k];
                                    if n > 0 {
                                        ui.separator();
                                    }
                                    ui.label(egui::RichText::new(format!("\u{26a0} {}", issue.hint)).color(PROBLEM)).tip(&issue.message);
                                    ui.horizontal(|ui| {
                                        if let Some(label) = issue.fix_label()
                                            && ui.button(format!("Fix: {label}")).clicked()
                                        {
                                            act = Some((k, ProblemAct::Fix));
                                        }
                                        if ui.button("Show").tip("Zoom in on it on the design").clicked() {
                                            act = Some((k, ProblemAct::Show));
                                        }
                                        if ui.button("Ignore").tip("Hide this warning for this design (saved with the project; Undo brings it back)").clicked() {
                                            act = Some((k, ProblemAct::Ignore));
                                        }
                                    });
                                }
                            });
                    }
                });
                if !is_tool {
                    let rect = cell.response.rect;
                    let pointer = ui.input(|i| i.pointer.interact_pos());
                    let over = pointer.is_some_and(|p| rect.contains(p));
                    let dropping = egui::DragAndDrop::has_payload_of_type::<usize>(ui.ctx());
                    if over && dropping {
                        ui.painter().rect_stroke(rect.expand(2.0), 3.0, ui.visuals().selection.stroke, egui::StrokeKind::Outside);
                    }
                    if over && ui.input(|i| i.pointer.any_released())
                        && let Some(source) = egui::DragAndDrop::take_payload::<usize>(ui.ctx())
                        && *source != i
                    {
                        reorder = Some(LayerReorder::Drop { source: *source, target: i });
                    }
                }
                let mut sw = faded_swatch(ui, i, layers[i].rgb(i), 16.0, if layers[i].output { 1.0 } else { 0.3 });
                if !layers[i].output {
                    sw = sw.tip("Output is off: this layer won't be sent to the laser");
                }
                if sw.double_clicked() {
                    open_editor = Some(i);
                }
                let l = &mut layers[i];
                if let Some((mode, contour)) = layer_mode_combo(ui, ("mode", i), l, 110.0) {
                    apply_material_mode(l, &self.library, self.prefs.layer_material, mode, contour);
                }
                if ui.selectable_label(selected, format!("{} / {:.0}", speed.number(l.speed), l.max_power)).tip("Double-click to edit").double_clicked() {
                    open_editor = Some(i);
                }
                if er_doc::is_tool_layer(i) {
                    l.output = false;
                    ui.add_enabled(false, egui::Checkbox::without_text(&mut l.output)).disabled_tip("Tool layer: shown on the design but never sent to the laser");
                } else {
                    ui.checkbox(&mut l.output, "");
                }
                ui.checkbox(&mut l.visible, "").tip(if !l.visible && l.output {
                    "Hidden layers are still sent to the laser when Output is on"
                } else {
                    "Show this layer in the editor (does not change what is sent)"
                });
                ui.checkbox(&mut l.air_assist, "");
                ui.end_row();
            }
        });
        // Repair, frame or ignore the warning the disc listed, once the list is no longer drawn.
        if let Some((index, action)) = act
            && let Some(issue) = self.issues.get(index).cloned()
        {
            match action {
                ProblemAct::Fix => self.fix_issue(&issue),
                ProblemAct::Show => self.show_issue(&issue),
                ProblemAct::Ignore => self.ignore_issue(&issue),
            }
        }
        // Apply a layer reorder once the grid is no longer being drawn.
        if let Some(request) = reorder {
            let mut ordered = cut_layers.clone();
            match request {
                LayerReorder::Step { index, delta } => {
                    if let Some(pos) = ordered.iter().position(|&j| j == index) {
                        let target = pos as isize + delta;
                        if target >= 0 && (target as usize) < ordered.len() {
                            ordered.swap(pos, target as usize);
                        }
                    }
                }
                LayerReorder::Drop { source, target } => {
                    if let (Some(from), Some(to)) = (ordered.iter().position(|&j| j == source), ordered.iter().position(|&j| j == target))
                        && from != to
                    {
                        let moved = ordered.remove(from);
                        let target_pos = ordered.iter().position(|&j| j == target).unwrap_or(to.min(ordered.len()));
                        let insert = if from < to { target_pos + 1 } else { target_pos };
                        ordered.insert(insert.min(ordered.len()), moved);
                    }
                }
            }
            if ordered != cut_layers {
                self.checkpoint_named("Reorder layers");
                if self.doc.reorder_layers(&ordered) {
                    self.status = "Reordered layers: top of the list cuts first".into();
                }
            }
        }
        if self.revision != revision {
            // A layer was removed from the list's menu, or a problem was repaired: these copies of
            // the settings are stale.
            return;
        }
        // Quick settings for the current layer.
        let cur = if used.contains(&self.current_layer) { self.current_layer } else { used[0] };
        let controller = self.laser.settings.controller;
        let max_speed = self.laser.max_speed();
        let machine_interval = self.laser.settings.fill_interval();
        ui.separator();
        egui::Grid::new("layer-quick").num_columns(2).spacing([8.0, 3.0]).show(ui, |ui| {
            let l = &mut layers[cur];
            ui.label("Layer Color");
            ui.horizontal(|ui| {
                let [r, g, b] = l.rgb(cur);
                let mut c = [r, g, b];
                if ui.color_edit_button_srgb(&mut c).tip("Choose this layer's colour").changed() {
                    l.custom_color = Some(c);
                }
                if l.custom_color.is_some() && ui.small_button("Standard").tip("Back to the layer's standard colour").clicked() {
                    l.custom_color = None;
                }
            });
            ui.end_row();
            ui.label(speed.label());
            if let Some(m) = max_speed {
                l.speed = l.speed.min(m.max(0.1));
            }
            ui.add(speed.edit(&mut l.speed, 0.1..=max_speed.unwrap_or(5000.0).max(0.1)))
                .tip("The machine's max rate caps this speed");
            ui.end_row();
            ui.label("Power (min / max)");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut l.min_power).range(0.0..=100.0).speed(0.5).suffix(" %"));
                ui.add(egui::DragValue::new(&mut l.max_power).range(0.0..=100.0).speed(0.5).suffix(" %"));
            });
            ui.end_row();
            ui.label("Pass Count");
            ui.add(egui::DragValue::new(&mut l.passes).range(1..=100));
            ui.end_row();
            if lp2_bitmap(controller, l.mode) {
                ui.label("Resolution");
                lp2_resolution(ui, "quick-lp2-resolution", &mut l.interval);
            } else if matches!(l.mode, LayerMode::Fill | LayerMode::FillThenLine) && let Some(interval) = machine_interval {
                ui.label("Interval");
                ui.label(format!("{interval:.3} mm")).tip("From the machine's spot size and overlap");
            } else {
                ui.label("Interval");
                ui.add_enabled(l.mode != LayerMode::Line, egui::DragValue::new(&mut l.interval).range(0.01..=2.0).speed(0.005).suffix(" mm"));
            }
            ui.end_row();
        });
        if ui.button("Edit cut settings…").clicked() {
            open_editor = Some(cur);
        }
        if let Some(i) = open_editor {
            self.current_layer = i;
            self.cut_editor = Some(i);
        }
        let now = ui.input(|i| i.time);
        self.commit_layers(now, layers);
    }

    /// Records changed layer settings as one (merged) undo step. `now` is the UI time in seconds.
    fn commit_layers(&mut self, now: f64, mut layers: Vec<Layer>) {
        for l in &mut layers {
            l.min_power = l.min_power.min(l.max_power);
        }
        if layers != self.doc.layers {
            self.checkpoint_merged("Layer settings", now);
            self.doc.layers = layers;
        }
    }

    /// The Cut Settings Editor window for one layer.
    pub(crate) fn cut_editor_window(&mut self, ctx: &egui::Context) {
        let env = CutEditorEnv::new(self);
        let Some(index) = self.cut_editor else { return };
        let Some(saved) = self.doc.layers.get(index) else {
            self.cut_editor = None;
            return;
        };
        let mut layer = saved.clone();
        let library = self.library.clone();
        let material = self.prefs.layer_material;
        let tool_layer = er_doc::is_tool_layer(index);
        let mut open = true;
        let mut changed = false;
        // A fixed id: the title shows the layer name, which changes as it's typed, and a window
        // whose id changes is rebuilt each time (taking the focus out of the name box).
        crate::dialogs::centered(ctx, format!("Cut Settings Editor: {}", layer.name)).id(egui::Id::unique("cut-settings-editor")).open(&mut open).resizable(false).show(ctx, |ui| {
            let mut choose = None;
            ui.horizontal(|ui| {
                swatch(ui, index, layer.rgb(index), 18.0);
                ui.label("Name");
                ui.text_edit_singleline(&mut layer.name);
                ui.label("Mode");
                choose = layer_mode_combo(ui, "editor-mode", &layer, 190.0);
            });
            if let Some((mode, contour)) = choose {
                apply_material_mode(&mut layer, &library, material, mode, contour);
            }
            ui.separator();
            cut_settings_fields(ui, &mut layer, &env, "editor", true, tool_layer);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Reset to defaults").clicked() {
                    let (name, output, visible) = (layer.name.clone(), layer.output, layer.visible);
                    layer = Layer::new(index);
                    (layer.name, layer.output, layer.visible) = (name, output, visible);
                }
                if ui.button("OK").clicked() {
                    changed = true;
                }
            });
        });
        let ok = changed;
        let mut layers = self.doc.layers.clone();
        if index < layers.len() {
            layers[index] = layer;
        }
        let now = ctx.input(|i| i.time);
        self.commit_layers(now, layers);
        if !open || ok {
            self.cut_editor = None;
        }
    }

    /// Settings specific to the single selected shape (position and size are in the edit bar).
    /// Live effects on the selected shape: added, tuned, reordered and removed at any time, then
    /// applied for good.
    fn effects_ui(&mut self, ui: &mut egui::Ui, shape: &er_doc::Shape, now: f64) {
        use er_doc::effects::Effect;
        let mut effects = shape.effects.clone();
        let mut apply = false;
        // A removed blend's end shape, given back as a shape of its own.
        let mut restored: Option<er_geom::BezPath> = None;
        egui::CollapsingHeader::new(if effects.is_empty() { "Live effects".to_string() } else { format!("Live effects ({})", effects.len()) })
            .id_salt("live-effects")
            .default_open(!effects.is_empty())
            .show(ui, |ui| {
                ui.weak("Changes kept separate from the shape, so they can be adjusted or removed later. They apply in order, top first.");
                let mut remove = None;
                let mut swap = None;
                let count = effects.len();
                let placed = shape.transform * shape.local_path();
                for i in 0..count {
                    // The outline as this effect receives it (after the ones before it).
                    let before = er_doc::effects::apply_all_placed(&effects[..i], placed.clone(), shape.transform);
                    let e = &mut effects[i];
                    let mut envelope_grid = false;
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(e.name()).strong());
                        match e {
                            Effect::Offset { distance } => {
                                ui.add(egui::DragValue::new(distance).range(-100.0..=100.0).speed(0.05).suffix(" mm")).tip("Positive grows the shape, negative shrinks it");
                            }
                            Effect::RoundCorners { radius } => {
                                ui.add(egui::DragValue::new(radius).range(0.0..=200.0).speed(0.05).suffix(" mm"));
                            }
                            Effect::Warp { kind, amount } => {
                                egui::ComboBox::from_id_salt(("effect-warp", i)).selected_text(kind.label()).width(110.0).show_ui(ui, |ui| {
                                    for k in er_geom::warp::Warp::ALL {
                                        ui.selectable_value(kind, k, k.label());
                                    }
                                });
                                let mut pct = *amount * 100.0;
                                if ui.add(egui::DragValue::new(&mut pct).range(-100.0..=100.0).speed(0.5).suffix(" %")).changed() {
                                    *amount = pct / 100.0;
                                }
                            }
                            Effect::Simplify { tolerance } | Effect::Smooth { tolerance } => {
                                ui.add(egui::DragValue::new(tolerance).range(0.001..=10.0).speed(0.01).suffix(" mm"));
                            }
                            Effect::RadialRepeat { copies, radius, weld } => {
                                ui.add(egui::DragValue::new(copies).range(1..=360).suffix(" copies"));
                                ui.add(egui::DragValue::new(radius).range(-1000.0..=1000.0).speed(0.2).suffix(" mm")).tip("How far below the shape's middle the centre is");
                                ui.checkbox(weld, "Weld").tip("Join overlapping copies into one outline");
                            }
                            Effect::Envelope { cols, rows, moves } => {
                                let (mut c, mut r) = (*cols, *rows);
                                ui.add(egui::DragValue::new(&mut c).range(1..=4)).tip("Columns of the handle grid");
                                ui.label("×");
                                ui.add(egui::DragValue::new(&mut r).range(1..=4)).tip("Rows of the handle grid");
                                if (c, r) != (*cols, *rows) {
                                    (*cols, *rows) = (c, r);
                                    *moves = vec![(0.0, 0.0); ((c + 1) * (r + 1)) as usize];
                                }
                                if ui.small_button("Reset").clicked() {
                                    moves.iter_mut().for_each(|m| *m = (0.0, 0.0));
                                }
                                envelope_grid = true;
                            }
                            Effect::Blend { steps, .. } => {
                                ui.add(egui::DragValue::new(steps).range(1..=500).suffix(" steps")).tip("In-between shapes from this shape to the end shape");
                            }
                            Effect::Clip { .. } => {
                                ui.weak("to a shape").tip("Only what's inside the clipping shape is kept. Remove the effect to bring the rest back.");
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("🗙").tip("Remove").clicked() {
                                remove = Some(i);
                            }
                            if ui.add_enabled(i + 1 < count, egui::Button::new("⏷").small()).tip("Later").clicked() {
                                swap = Some((i, i + 1));
                            }
                            if ui.add_enabled(i > 0, egui::Button::new("⏶").small()).tip("Earlier").clicked() {
                                swap = Some((i, i - 1));
                            }
                        });
                    });
                    if envelope_grid && let Effect::Envelope { cols, rows, moves } = e {
                        envelope_editor(ui, &before, *cols, *rows, moves);
                    }
                }
                if let Some(i) = remove
                    && let Effect::Blend { end, .. } = effects.remove(i)
                {
                    restored = Some(shape.transform * end);
                }
                if let Some((a, b)) = swap {
                    effects.swap(a, b);
                }
                ui.horizontal(|ui| {
                    ui.menu_button("Add Effect ⏷", |ui| {
                        for e in Effect::choices() {
                            if ui.button(e.name()).clicked() {
                                effects.push(e);
                                ui.close();
                            }
                        }
                    });
                    if ui.add_enabled(!effects.is_empty(), egui::Button::new("Apply")).tip("Make the effects permanent: the shape becomes a path with them built in").clicked() {
                        apply = true;
                    }
                });
            });
        if effects != shape.effects {
            if restored.is_some() {
                self.checkpoint_named("Remove blend");
            } else {
                self.checkpoint_merged("Live effects", now);
            }
            if let Some(s) = self.doc.shape_mut(shape.id) {
                s.effects = effects;
            }
            if let Some(end) = restored {
                let id = self.doc.add_shape(ShapeKind::Path(end), er_geom::Affine::IDENTITY, shape.layer);
                self.selection.insert(id);
                self.status = "Removed the blend: its end shape is a shape of its own again".into();
            }
        }
        if apply {
            self.checkpoint_named("Apply effects");
            er_doc::edit::convert_to_path(&mut self.doc, &[shape.id].into());
        }
    }

    pub(crate) fn properties_panel(&mut self, ui: &mut egui::Ui) {
        let count = self.selection.len();
        let text_selected = self.doc.shapes.iter().any(|s| self.selection.contains(&s.id) && matches!(s.kind, ShapeKind::Text { .. }));
        let text_tool = self.canvas.tool == Tool::Text;
        if count == 0 {
            ui.weak(if text_tool { "New text defaults" } else { "Nothing selected" });
            if text_tool {
                self.text_panel(ui);
            }
            return;
        }
        let single = if count == 1 { self.doc.shape(*self.selection.iter().next().unwrap()).cloned() } else { None };
        let locked = self.doc.shapes.iter().any(|s| self.selection.contains(&s.id) && s.locked);
        ui.label(match &single {
            Some(s) => format!("{} on layer {}{}", s.kind.type_name(), er_doc::layer_label(s.layer), if locked { " (locked)" } else { "" }),
            None => format!("{count} shapes{}", if locked { " (some locked)" } else { "" }),
        });
        if text_selected || text_tool {
            ui.separator();
            if !text_selected {
                ui.weak("New text defaults");
            }
            self.text_panel(ui);
            ui.separator();
        }
        let Some(shape) = single else { return };
        let u = self.prefs.units;
        let now = ui.input(|i| i.time);
        if !matches!(shape.kind, ShapeKind::Image { .. }) && !shape.locked {
            self.effects_ui(ui, &shape, now);
        }
        match shape.kind {
            ShapeKind::Polygon { sides, radius } => {
                let (mut n, mut r) = (sides, radius);
                ui.horizontal(|ui| {
                    ui.label("Sides");
                    let a = ui.add(egui::DragValue::new(&mut n).range(3..=64)).changed();
                    ui.label("Radius");
                    let b = u.drag(ui, &mut r, 0.1..=5000.0);
                    if a || b {
                        self.checkpoint_merged("Polygon", now);
                        if let Some(s) = self.doc.shape_mut(shape.id) {
                            s.kind = ShapeKind::Polygon { sides: n, radius: r };
                        }
                    }
                });
            }
            ShapeKind::Star { points, outer, inner } => {
                let (mut n, mut o, mut i) = (points, outer, inner);
                ui.horizontal(|ui| {
                    ui.label("Points");
                    let a = ui.add(egui::DragValue::new(&mut n).range(3..=64)).changed();
                    ui.label("Outer");
                    let b = u.drag(ui, &mut o, 0.1..=5000.0);
                    ui.label("Inner");
                    let c = u.drag(ui, &mut i, 0.05..=5000.0);
                    if a || b || c {
                        self.checkpoint_merged("Star", now);
                        if let Some(s) = self.doc.shape_mut(shape.id) {
                            s.kind = ShapeKind::Star { points: n, outer: o, inner: i.min(o) };
                        }
                    }
                });
            }
            ShapeKind::Rect { width, height, corner_radius } => {
                let mut r = corner_radius;
                ui.horizontal(|ui| {
                    ui.label("Corner radius");
                    if u.drag(ui, &mut r, 0.0..=width.min(height) / 2.0) {
                        self.checkpoint_merged("Corner radius", now);
                        if let Some(s) = self.doc.shape_mut(shape.id) {
                            s.kind = ShapeKind::Rect { width, height, corner_radius: r };
                        }
                    }
                });
            }
            ShapeKind::Text { ref text, .. } => {
                ui.label(format!("\"{}\"", text.lines().next().unwrap_or_default()));
                if ui.button("Edit text…").clicked() {
                    self.open_text_dialog(Some(shape.id), er_geom::Point::ORIGIN);
                }
            }
            ShapeKind::Image { adjust, .. } => {
                let mut a: ImageAdjust = adjust;
                egui::Grid::new("image-adjust").num_columns(2).show(ui, |ui| {
                    ui.label("Brightness");
                    ui.add(egui::Slider::new(&mut a.brightness, -1.0..=1.0));
                    ui.end_row();
                    ui.label("Contrast");
                    ui.add(egui::Slider::new(&mut a.contrast, -0.95..=0.95));
                    ui.end_row();
                    ui.label("Gamma");
                    ui.add(egui::Slider::new(&mut a.gamma, 0.2..=5.0).logarithmic(true));
                    ui.end_row();
                    ui.label("Effect");
                    egui::ComboBox::from_id_salt("image-effect").selected_text(a.effect.label()).show_ui(ui, |ui| {
                        for e in er_doc::ImageEffect::ALL {
                            ui.selectable_value(&mut a.effect, e, e.label());
                        }
                    });
                    ui.end_row();
                    ui.label("Sharpen");
                    ui.add(egui::Slider::new(&mut a.sharpen, 0.0..=2.0)).tip("Crisper detail; engraving softens edges, so a little helps");
                    ui.end_row();
                    ui.label("Remove background");
                    ui.add(egui::Slider::new(&mut a.remove_background, 0.0..=0.5).custom_formatter(|v, _| if v <= 0.0 { "off".into() } else { format!("{v:.2}") }))
                        .tip("Turns a plain light backdrop around the subject white, so it isn't engraved. Raise it until the background clears.");
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut a.auto_level, "Auto levels").tip("Stretch to the full black-to-white range");
                    ui.checkbox(&mut a.invert, "Invert");
                    if ui.button("Reset").clicked() {
                        a = ImageAdjust::default();
                    }
                });
                ui.checkbox(&mut self.prefs.burn_preview, "Show as it will burn").tip("Draw images dithered at the layer's line interval, like the laser will (View > Burn Preview)");
                if a != adjust {
                    self.checkpoint_merged("Adjust image", now);
                    if let Some(ShapeKind::Image { adjust, .. }) = self.doc.shape_mut(shape.id).map(|s| &mut s.kind) {
                        *adjust = a;
                    }
                }
            }
            ShapeKind::Barcode { symbology, ref content, .. } => {
                ui.label(format!("{}: \"{content}\"", symbology.label()));
                if ui.button("Edit barcode…").clicked() {
                    self.open_text_dialog(Some(shape.id), er_geom::Point::ORIGIN);
                }
            }
            ShapeKind::Ellipse { .. } | ShapeKind::Path(_) => {}
        }
    }

    pub(crate) fn variables_panel(&mut self, ui: &mut egui::Ui) {
        ui.weak("In text or barcodes, use {serial}, {serial:0000}, {date}, {time}, {row}, or a CSV column name like {Name}.");
        let mut v = self.doc.variables.clone();
        ui.horizontal(|ui| {
            ui.label("Serial");
            ui.add(egui::DragValue::new(&mut v.serial));
            ui.label("step");
            ui.add(egui::DragValue::new(&mut v.increment));
            ui.checkbox(&mut v.auto_advance, "Advance after each job");
        });
        ui.horizontal(|ui| {
            if ui.button("Load CSV…").clicked()
                && let Some(path) = rfd::FileDialog::new().add_filter("CSV", &["csv", "txt"]).pick_file() {
                    match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|d| er_io::read_csv(&d)) {
                        Ok((headers, rows)) => {
                            v.csv_headers = headers;
                            v.csv_rows = rows;
                            v.row = 0;
                        }
                        Err(e) => self.status = format!("Could not read {}: {e}", path.display()),
                    }
                }
            if !v.csv_rows.is_empty() {
                if ui.small_button("◀").clicked() {
                    v.row = v.row.saturating_sub(1);
                }
                ui.label(format!("row {} of {}", v.row + 1, v.csv_rows.len()));
                if ui.small_button("▶").clicked() {
                    v.row = (v.row + 1).min(v.csv_rows.len() - 1);
                }
                if ui.small_button("Clear").clicked() {
                    v.csv_headers.clear();
                    v.csv_rows.clear();
                    v.row = 0;
                }
            }
        });
        if !v.csv_headers.is_empty() {
            ui.weak(format!("Columns: {}", v.csv_headers.join(", ")));
        }
        let clock = crate::app::clock();
        for s in &self.doc.shapes {
            let template = match &s.kind {
                ShapeKind::Text { text, .. } => text,
                ShapeKind::Barcode { content, .. } => content,
                _ => continue,
            };
            if er_doc::vars::has_fields(template) {
                ui.label(format!("“{}” → “{}”", template.replace('\n', " "), v.evaluate(template, &clock).replace('\n', " ")));
            }
        }
        if v != self.doc.variables {
            let now = ui.input(|i| i.time);
            self.checkpoint_merged("Variable text", now);
            self.doc.variables = v;
        }
    }

    pub(crate) fn library_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Import…").tip("Merge materials from a JSON file").clicked() {
                self.import_materials();
            }
            if ui.button("Export…").tip("Save every material to a JSON file").clicked() {
                self.export_materials();
            }
            if ui.button("Add").tip("Create a material").clicked() {
                self.material_name_prompt = Some(MaterialNameAction::Add);
                self.material_name_text.clear();
            }
        });
        ui.weak("Double-click a material to make it active. Right-click to edit, delete or copy.");
        ui.separator();
        if self.prefs.layer_material >= self.library.len() {
            self.prefs.layer_material = 0;
        }

        let mut select = None;
        let mut edit = None;
        let mut delete = None;
        let mut copy = None;
        for i in 0..self.library.len() {
            let is_default = i == 0;
            let name = self.library[i].name.clone();
            let summary = self.library[i].summary(is_default);
            ui.horizontal(|ui| {
                let response = ui.selectable_label(self.prefs.layer_material == i, &name);
                // A single click only gives the row focus; double-clicking makes it active.
                if response.double_clicked() {
                    select = Some(i);
                }
                response.context_menu(|ui| {
                    if ui.button("Edit").clicked() {
                        edit = Some(i);
                        ui.close();
                    }
                    if ui.button("Copy").clicked() {
                        copy = Some(i);
                        ui.close();
                    }
                    if !is_default && ui.button("Delete").clicked() {
                        delete = Some(i);
                        ui.close();
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                ui.weak(summary);
            });
        }
        if let Some(i) = select {
            self.set_active_material(i);
        }
        if let Some(i) = edit
            && let Some(material) = self.library.get(i).cloned()
        {
            self.open_material_editor(Some(i), material);
        }
        if let Some(i) = copy
            && let Some(material) = self.library.get(i)
        {
            self.material_name_prompt = Some(MaterialNameAction::Copy(i));
            self.material_name_text = format!("{} copy", material.name);
        }
        if let Some(i) = delete {
            self.material_delete = Some(i);
        }
    }

    /// Opens the material editor on a working copy.
    fn open_material_editor(&mut self, index: Option<usize>, material: Material) {
        self.material_editor = Some(MaterialEditor { index, material, slot: MaterialSlot::Line, error: None });
    }

    /// The Add/Copy prompt: a name, then the material editor.
    pub(crate) fn material_name_window(&mut self, ctx: &egui::Context) {
        let Some(action) = self.material_name_prompt else { return };
        let mut open = true;
        let mut ok = false;
        let mut cancel = false;
        let title = match action {
            MaterialNameAction::Add => "New material",
            MaterialNameAction::Copy(_) => "Copy material",
        };
        crate::dialogs::centered(ctx, title).id(egui::Id::unique("material-name")).open(&mut open).resizable(false).show(ctx, |ui| {
            ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut self.material_name_text).hint_text("e.g. MDF 3 mm").desired_width(240.0));
            ui.separator();
            ui.horizontal(|ui| {
                if ui.add_enabled(!self.material_name_text.trim().is_empty(), egui::Button::new("OK")).clicked() {
                    ok = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if ok {
            let name = unique_material_name(&self.library, self.material_name_text.trim());
            let material = match action {
                MaterialNameAction::Add => {
                    // Start with a copy of Default's recipes, ready to change; unchecking a mode
                    // later opts it back out to Default.
                    let mut material = Material { name, modes: MaterialModes::default() };
                    if let Some(defaults) = self.library.first() {
                        material.modes = defaults.modes.clone();
                    }
                    material
                }
                MaterialNameAction::Copy(i) => {
                    let mut material = self.library.get(i).cloned().unwrap_or_default();
                    material.name = name;
                    material
                }
            };
            self.material_name_prompt = None;
            self.open_material_editor(None, material);
        } else if cancel || !open {
            self.material_name_prompt = None;
        }
    }

    /// The material editor: name, one tab per mode, and the recipe fields for the selected mode.
    pub(crate) fn material_editor_window(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.material_editor.take() else { return };
        let defaults = self.library.first().cloned().unwrap_or_else(default_material);
        let is_default = editor.index == Some(0);
        let env = CutEditorEnv::new(self);
        let mut open = true;
        let mut ok = false;
        let mut cancel = false;
        let title = if is_default { "Default material".to_string() } else { format!("Material: {}", editor.material.name) };
        crate::dialogs::centered(ctx, title).id(egui::Id::unique("material-editor")).open(&mut open).resizable(false).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Name");
                if is_default {
                    ui.strong("Default");
                    ui.weak("The fallback used by every material that opts out of a mode.");
                } else if ui.add(egui::TextEdit::singleline(&mut editor.material.name).hint_text("e.g. MDF 3 mm").desired_width(240.0)).changed() {
                    editor.error = None;
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                for slot in MaterialSlot::ALL {
                    let configured = is_default || editor.material.modes.get(slot).is_some();
                    let label = if configured { slot.label().to_string() } else { format!("{} (default)", slot.label()) };
                    ui.selectable_value(&mut editor.slot, slot, label);
                }
            });
            if !is_default {
                let mut use_default = editor.material.modes.get(editor.slot).is_none();
                if ui.checkbox(&mut use_default, "Use the Default material for this mode").changed() {
                    if use_default {
                        editor.material.modes.set(editor.slot, None);
                    } else {
                        let recipe = defaults.modes.get(editor.slot).cloned().unwrap_or_else(|| Material::built_in(editor.slot));
                        editor.material.modes.set(editor.slot, Some(recipe));
                    }
                    editor.error = None;
                }
            }
            let enabled = is_default || editor.material.modes.get(editor.slot).is_some();
            let mut recipe = editor
                .material
                .modes
                .get(editor.slot)
                .cloned()
                .unwrap_or_else(|| defaults.modes.get(editor.slot).cloned().unwrap_or_else(|| Material::built_in(editor.slot)));
            ui.add_enabled_ui(enabled, |ui| {
                cut_settings_fields(ui, &mut recipe, &env, "material", false, false);
            });
            if enabled {
                editor.material.modes.set(editor.slot, Some(recipe));
            }
            if let Some(error) = &editor.error {
                ui.colored_label(PROBLEM, error);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.add_enabled(enabled, egui::Button::new("Reset to defaults")).clicked() {
                    editor.material.modes.set(editor.slot, Some(Material::built_in(editor.slot)));
                }
                if ui.button("OK").clicked() {
                    ok = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if ok {
            let name = editor.material.name.trim().to_string();
            if name.is_empty() {
                editor.error = Some("Give the material a name.".into());
                self.material_editor = Some(editor);
                return;
            }
            let duplicate = self.library.iter().enumerate().any(|(i, m)| Some(i) != editor.index && m.name.eq_ignore_ascii_case(&name));
            if duplicate {
                editor.error = Some(format!("A material called \"{name}\" already exists."));
                self.material_editor = Some(editor);
                return;
            }
            editor.material.name = name;
            if is_default {
                for slot in MaterialSlot::ALL {
                    if editor.material.modes.get(slot).is_none() {
                        editor.material.modes.set(slot, Some(Material::built_in(slot)));
                    }
                }
            }
            editor.material.normalize_mode();
            let index = match editor.index {
                Some(i) if i < self.library.len() => {
                    self.library[i] = editor.material;
                    i
                }
                _ => {
                    self.library.push(editor.material);
                    self.library.len() - 1
                }
            };
            self.prefs.layer_material = index;
            let applied = self.apply_active_material_to_layers();
            self.status = if applied {
                format!("Saved material \"{}\" and applied it to all layers", self.library[index].name)
            } else {
                format!("Saved material \"{}\"", self.library[index].name)
            };
        } else if !cancel && open {
            self.material_editor = Some(editor);
        }
    }

    /// Confirms deleting a material. The Default material cannot be deleted.
    pub(crate) fn material_delete_window(&mut self, ctx: &egui::Context) {
        let Some(index) = self.material_delete else { return };
        if index == 0 || index >= self.library.len() {
            self.material_delete = None;
            return;
        }
        let name = self.library[index].name.clone();
        let mut open = true;
        let mut delete = false;
        let mut cancel = false;
        crate::dialogs::centered(ctx, "Delete material").id(egui::Id::unique("material-delete")).open(&mut open).resizable(false).show(ctx, |ui| {
            ui.label(format!("Delete the material \"{name}\"?"));
            ui.weak("Layers that already use its settings keep them.");
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Delete").clicked() {
                    delete = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if delete {
            self.library.remove(index);
            if self.prefs.layer_material == index {
                self.prefs.layer_material = 0;
            } else if self.prefs.layer_material > index {
                self.prefs.layer_material -= 1;
            }
            if self.material_editor.as_ref().is_some_and(|e| e.index == Some(index)) {
                self.material_editor = None;
            } else if let Some(editor) = &mut self.material_editor
                && let Some(i) = &mut editor.index
                && *i > index
            {
                *i -= 1;
            }
            self.status = format!("Deleted material \"{name}\"");
            self.material_delete = None;
        } else if cancel || !open {
            self.material_delete = None;
        }
    }

    /// Saves every material, including Default, to a JSON file.
    fn export_materials(&mut self) {
        let Some(path) = rfd::FileDialog::new().set_file_name("etchray-materials.json").add_filter("EtchRay materials", &["json"]).save_file() else { return };
        let file = MaterialFile { version: 1, materials: self.library.clone() };
        match serde_json::to_vec_pretty(&file) {
            Ok(data) => match std::fs::write(&path, data) {
                Ok(()) => self.status = format!("Exported {} material(s) to {}", self.library.len(), path.display()),
                Err(e) => self.status = format!("Could not write {}: {e}", path.display()),
            },
            Err(e) => self.status = format!("Could not build the material file: {e}"),
        }
    }

    /// Merges materials from a JSON file. Names already in the library get a number.
    fn import_materials(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter("EtchRay materials", &["json"]).pick_file() else { return };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                self.status = format!("Could not read {}: {e}", path.display());
                return;
            }
        };
        let materials = match serde_json::from_str::<MaterialFile>(&text) {
            Ok(file) => file.materials,
            Err(wrapper) => match serde_json::from_str::<Vec<Material>>(&text) {
                Ok(materials) => materials,
                Err(_) => {
                    self.status = format!("Could not read {}: {wrapper}", path.display());
                    return;
                }
            },
        };
        let mut added = 0;
        let mut merged_default = false;
        for mut material in materials {
            material.normalize_mode();
            if material.name.eq_ignore_ascii_case("Default") {
                for slot in MaterialSlot::ALL {
                    if let Some(recipe) = material.modes.get(slot).cloned() {
                        self.library[0].modes.set(slot, Some(recipe));
                    }
                }
                self.library[0].normalize_mode();
                merged_default = true;
                continue;
            }
            if material.name.trim().is_empty() {
                continue;
            }
            material.name = unique_material_name(&self.library, &material.name);
            self.library.push(material);
            added += 1;
        }
        self.status = if merged_default {
            format!("Imported {added} material(s) and merged the Default settings from {}", path.display())
        } else {
            format!("Imported {added} material(s) from {}", path.display())
        };
    }

    /// Undo history: click an entry to go back (or forward) to just after it.
    fn history_panel(&mut self, ui: &mut egui::Ui) {
        let undo: Vec<String> = self.history.undo_labels().iter().map(|s| s.to_string()).collect();
        let redo: Vec<String> = self.history.redo_labels().iter().map(|s| s.to_string()).collect();
        if undo.is_empty() && redo.is_empty() {
            ui.weak("No edits yet.");
            return;
        }
        let mut undo_steps = 0;
        let mut redo_steps = 0;
        for (i, label) in undo.iter().enumerate() {
            if ui.selectable_label(false, label).tip("Undo back to just after this").clicked() {
                undo_steps = undo.len() - i - 1;
            }
        }
        ui.strong("▶ current");
        for (i, label) in redo.iter().enumerate() {
            if ui.selectable_label(false, egui::RichText::new(label).weak()).tip("Redo up to this").clicked() {
                redo_steps = i + 1;
            }
        }
        for _ in 0..undo_steps {
            self.undo();
        }
        for _ in 0..redo_steps {
            self.redo();
        }
    }
}

/// Machine-dependent values the Cut Settings Editor needs, worked out once per frame.
struct CutEditorEnv {
    speed: crate::units::Speed,
    controller: crate::laser::ControllerKind,
    z_axis: bool,
    gcode: bool,
    max_speed: Option<f64>,
    machine_interval: Option<f64>,
}

impl CutEditorEnv {
    fn new(app: &EtchRayApp) -> Self {
        let controller = app.laser.settings.controller;
        let gcode = controller == crate::laser::ControllerKind::Grbl;
        Self {
            speed: app.laser.speed(app.prefs.units),
            controller,
            z_axis: gcode && app.laser.settings.z_axis,
            gcode,
            max_speed: app.laser.max_speed(),
            machine_interval: app.laser.settings.fill_interval(),
        }
    }
}

/// The settings fields shared by the layer editor and the material editor. The caller draws the
/// name, mode and window buttons around it.
fn cut_settings_fields(ui: &mut egui::Ui, l: &mut Layer, env: &CutEditorEnv, id: &str, show_output: bool, tool_layer: bool) {
    ui.columns(2, |cols| {
        egui::Grid::new(("editor-common", id)).num_columns(2).spacing([8.0, 4.0]).show(&mut cols[0], |ui| {
            ui.strong("Common");
            ui.end_row();
            ui.label(env.speed.label());
            if let Some(m) = env.max_speed {
                l.speed = l.speed.min(m.max(0.1));
            }
            ui.add(env.speed.edit(&mut l.speed, 0.1..=env.max_speed.unwrap_or(5000.0).max(0.1)))
                .tip("The machine's max rate caps this speed");
            ui.end_row();
            ui.label("Max Power");
            ui.add(egui::DragValue::new(&mut l.max_power).range(0.0..=100.0).speed(0.5).suffix(" %"));
            ui.end_row();
            ui.label("Min Power");
            ui.add(egui::DragValue::new(&mut l.min_power).range(0.0..=100.0).speed(0.5).suffix(" %"));
            ui.end_row();
            ui.label("Number of Passes");
            ui.add(egui::DragValue::new(&mut l.passes).range(1..=100));
            ui.end_row();
            if env.z_axis {
                ui.label("Z offset").tip("Raise (positive) or lower the laser this far for this layer, from where it's focused");
                ui.add(egui::DragValue::new(&mut l.z_offset).range(-50.0..=50.0).speed(0.05).suffix(" mm"));
                ui.end_row();
                ui.label("Z step per pass").tip("Lower the laser this far after each pass, to follow the cut down into thick material");
                ui.add_enabled(l.passes > 1, egui::DragValue::new(&mut l.z_step).range(-10.0..=10.0).speed(0.01).suffix(" mm"));
                ui.end_row();
            }
            ui.label("Air Assist");
            ui.checkbox(&mut l.air_assist, "");
            ui.end_row();
            ui.label("Frequency").tip("Pulse frequency for galvo (fiber/UV/CO2) lasers");
            ui.add(egui::DragValue::new(&mut l.frequency).range(1.0..=4000.0).speed(0.5).suffix(" kHz"));
            ui.end_row();
            ui.label("Perforate").tip("Cut in dashes: cut a length, skip a gap, repeat (fold lines, tear-offs). Line modes only.");
            ui.horizontal(|ui| {
                ui.checkbox(&mut l.perforate, "");
                ui.add_enabled_ui(l.perforate, |ui| {
                    ui.label("cut");
                    ui.add(egui::DragValue::new(&mut l.perf_cut).range(0.05..=500.0).speed(0.05).suffix(" mm"));
                    ui.label("skip");
                    ui.add(egui::DragValue::new(&mut l.perf_skip).range(0.05..=500.0).speed(0.05).suffix(" mm"));
                });
            });
            ui.end_row();
            if show_output {
                ui.label("Output / Show");
                ui.horizontal(|ui| {
                    if tool_layer {
                        l.output = false;
                        ui.add_enabled(false, egui::Checkbox::without_text(&mut l.output)).disabled_tip("Tool layer: never sent to the laser");
                    } else {
                        ui.checkbox(&mut l.output, "");
                    }
                    ui.checkbox(&mut l.visible, "");
                });
                ui.end_row();
            }
        });
        let ui = &mut cols[1];
        if l.mode == LayerMode::Line || l.mode == LayerMode::FillThenLine {
            egui::Grid::new(("editor-line", id)).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.strong("Cut");
                ui.end_row();
                ui.label("Kerf Offset");
                ui.add(egui::DragValue::new(&mut l.kerf).range(-5.0..=5.0).speed(0.01).suffix(" mm"));
                ui.end_row();
                ui.label("Tabs per shape");
                ui.add(egui::DragValue::new(&mut l.tab_count).range(0..=50));
                ui.end_row();
                ui.label("Tab size");
                ui.add_enabled(l.tab_count > 0, egui::DragValue::new(&mut l.tab_size).range(0.05..=20.0).speed(0.05).suffix(" mm"));
                ui.end_row();
                ui.label("Skip inner shapes");
                ui.add_enabled(l.tab_count > 0, egui::Checkbox::without_text(&mut l.tabs_skip_inner));
                ui.end_row();
                ui.label("Lead-In");
                ui.add(egui::DragValue::new(&mut l.lead_in).range(0.0..=20.0).speed(0.1).suffix(" mm"));
                ui.end_row();
                ui.label("Overcut").tip("Closed cuts carry on this far past where they started, so the part drops out cleanly instead of hanging on at the start");
                ui.add(egui::DragValue::new(&mut l.overcut).range(0.0..=20.0).speed(0.05).suffix(" mm"));
                ui.end_row();
                if env.gcode {
                    ui.label("Laser on delay").tip("At the start of each cut, the laser stays on this long before the head moves: pierces thick material");
                    ui.add(egui::DragValue::new(&mut l.delay_on).range(0.0..=5000.0).speed(1.0).suffix(" ms"));
                    ui.end_row();
                    ui.label("Laser off delay").tip("At the end of each cut, the laser stays on this long before turning off");
                    ui.add(egui::DragValue::new(&mut l.delay_off).range(0.0..=5000.0).speed(1.0).suffix(" ms"));
                    ui.end_row();
                }
            });
        }
        if l.mode != LayerMode::Line {
            let effective = if matches!(l.mode, LayerMode::Fill | LayerMode::FillThenLine) { env.machine_interval } else { None };
            egui::Grid::new(("editor-scan", id)).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.strong(if l.mode == LayerMode::Image { "Image" } else { "Fill" });
                ui.end_row();
                if lp2_bitmap(env.controller, l.mode) {
                    ui.label("Resolution");
                    lp2_resolution(ui, &format!("{id}-lp2-resolution"), &mut l.interval);
                } else if let Some(interval) = effective {
                    ui.label("Interval");
                    ui.label(format!("{interval:.3} mm")).tip("From the machine's spot size and overlap");
                } else {
                    ui.label("Interval");
                    ui.add(egui::DragValue::new(&mut l.interval).range(0.01..=2.0).speed(0.005).suffix(" mm"));
                }
                ui.end_row();
                ui.label("Lines per inch");
                ui.label(format!("{:.0}", 25.4 / effective.unwrap_or(l.interval).max(0.001)));
                ui.end_row();
                ui.label("Bi-directional");
                ui.checkbox(&mut l.bidirectional, "");
                ui.end_row();
                ui.label("Overscanning");
                ui.add(egui::DragValue::new(&mut l.overscan).range(0.0..=50.0).speed(0.1).suffix(" mm"));
                ui.end_row();
                if l.mode == LayerMode::Image {
                    ui.label("Image Mode");
                    egui::ComboBox::from_id_salt(("editor-dither", id)).selected_text(l.dither.label()).show_ui(ui, |ui| {
                        for d in DitherMode::ALL {
                            ui.selectable_value(&mut l.dither, d, d.label());
                        }
                    });
                    ui.end_row();
                } else {
                    ui.label("Scan Angle");
                    ui.add(egui::DragValue::new(&mut l.scan_angle).range(-180.0..=180.0).suffix("°"));
                    ui.end_row();
                    ui.label("Cross-Hatch");
                    ui.checkbox(&mut l.cross_hatch, "");
                    ui.end_row();
                    ui.label("Edge contours").tip("Burn this many contour rings round the edge first, then scan lines fill what is left (0 = scan lines all the way). Only for scan-line fill.");
                    ui.add_enabled(!l.offset_fill, egui::DragValue::new(&mut l.edge_contours).range(0..=100));
                    ui.end_row();
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recipe(mode: LayerMode, contour: bool, speed: f64) -> Layer {
        let mut layer = Layer::new(0);
        layer.mode = mode;
        layer.offset_fill = contour;
        layer.speed = speed;
        layer
    }

    fn old(name: &str, mode: LayerMode, contour: bool) -> OldPreset {
        OldPreset { name: name.to_string(), settings: recipe(mode, contour, 10.0) }
    }

    #[test]
    fn library_always_starts_with_a_complete_default() {
        let library = normalize_library(Vec::new());
        assert_eq!(library.len(), 1);
        assert_eq!(library[0].name, "Default");
        for slot in MaterialSlot::ALL {
            assert!(library[0].recipe(slot).is_some(), "{slot:?} has a default");
        }
    }

    #[test]
    fn opting_out_of_a_mode_falls_back_to_default() {
        let mut defaults = default_material();
        defaults.modes.set(MaterialSlot::Line, Some(recipe(LayerMode::Line, false, 11.0)));
        let library = vec![defaults, Material { name: "Glass".into(), modes: MaterialModes::default() }];
        assert!(library[1].recipe(MaterialSlot::Line).is_none());
        let used = material_recipe(&library, 1, LayerMode::Line, false).expect("falls back to Default");
        assert_eq!(used.speed, 11.0);
    }

    #[test]
    fn applying_a_mode_keeps_the_layer_identity() {
        let defaults = default_material();
        let mut line = recipe(LayerMode::Line, false, 42.0);
        line.max_power = 77.0;
        let mut glass = Material { name: "Glass".into(), modes: MaterialModes::default() };
        glass.modes.set(MaterialSlot::Line, Some(line));
        let library = vec![defaults, glass];
        let mut layer = Layer::new(3);
        layer.name = "Outer".into();
        layer.custom_color = Some([1, 2, 3]);
        layer.output = false;
        apply_material_mode(&mut layer, &library, 1, LayerMode::Line, false);
        assert_eq!(layer.name, "Outer");
        assert_eq!(layer.custom_color, Some([1, 2, 3]));
        assert!(!layer.output);
        assert_eq!(layer.speed, 42.0);
        assert_eq!(layer.max_power, 77.0);
        assert_eq!(layer.mode, LayerMode::Line);
    }

    #[test]
    fn fill_contour_and_line_use_the_contour_recipe() {
        let mut defaults = default_material();
        defaults.modes.set(MaterialSlot::FillContour, Some(recipe(LayerMode::Fill, true, 5.0)));
        let library = vec![defaults];
        let mut layer = Layer::new(1);
        apply_material_mode(&mut layer, &library, 0, LayerMode::FillThenLine, true);
        assert_eq!(layer.mode, LayerMode::FillThenLine);
        assert!(layer.offset_fill);
        assert_eq!(layer.speed, 5.0);
    }

    #[test]
    fn old_flat_presets_become_materials_in_their_mode() {
        let library = migrate_presets(vec![old("Ply cut", LayerMode::Line, false), old("Ply fill", LayerMode::Fill, true)]);
        assert_eq!(library.len(), 2);
        assert_eq!(library[0].name, "Ply cut");
        assert!(library[0].recipe(MaterialSlot::Line).is_some());
        assert_eq!(library[1].name, "Ply fill");
        assert!(library[1].recipe(MaterialSlot::FillContour).is_some());
    }

    #[test]
    fn old_operation_lists_map_to_mode_recipes() {
        let old_material = OldMaterial {
            name: "MDF".into(),
            operations: vec![
                OldPreset { name: "Cut".into(), settings: recipe(LayerMode::Line, false, 10.0) },
                OldPreset { name: "Engrave".into(), settings: recipe(LayerMode::Fill, false, 200.0) },
            ],
        };
        let library = migrate_operations(vec![old_material]);
        assert_eq!(library.len(), 1);
        assert!(library[0].recipe(MaterialSlot::Line).is_some());
        assert!(library[0].recipe(MaterialSlot::FillScan).is_some());
    }

    #[test]
    fn duplicate_names_get_a_number() {
        let existing = vec![default_material(), Material { name: "Glass".into(), modes: MaterialModes::default() }];
        assert_eq!(unique_material_name(&existing, "glass"), "glass (2)");
        assert_eq!(unique_material_name(&existing, "MDF"), "MDF");
    }

    #[test]
    fn default_is_moved_to_the_front_and_kept_complete() {
        let mut default = Material { name: "Default".into(), modes: MaterialModes::default() };
        default.modes.set(MaterialSlot::Line, Some(recipe(LayerMode::Line, false, 33.0)));
        let library = normalize_library(vec![Material { name: "Glass".into(), modes: MaterialModes::default() }, default]);
        assert_eq!(library[0].name, "Default");
        assert_eq!(library[0].recipe(MaterialSlot::Line).expect("kept the edited Line recipe").speed, 33.0);
        for slot in MaterialSlot::ALL {
            assert!(library[0].recipe(slot).is_some());
        }
    }

    #[test]
    fn material_file_round_trips() {
        let mut material = Material { name: "MDF 3 mm".into(), modes: MaterialModes::default() };
        material.modes.set(MaterialSlot::FillScan, Some(recipe(LayerMode::Fill, false, 123.0)));
        let file = MaterialFile { version: 1, materials: vec![default_material(), material] };
        let text = serde_json::to_string(&file).expect("serialises");
        let back: MaterialFile = serde_json::from_str(&text).expect("reads back");
        assert_eq!(back.materials.len(), 2);
        assert_eq!(back.materials[1].name, "MDF 3 mm");
        assert_eq!(back.materials[1].recipe(MaterialSlot::FillScan).expect("fill recipe").speed, 123.0);
    }
}
