//! Modal-style tool windows: text, arrays, offset, material test and job preview.

use crate::tips::Tip;
use std::collections::BTreeSet;

use er_doc::{Layer, LayerMode};
use er_geom::Point;
use er_geom::makers::TestShape;
use er_io::fonts::FontLibrary;
use er_job::{Job, JobLayer, JobPath};
use eframe::egui::{self, Color32, Stroke};
use serde::{Deserialize, Serialize};

/// How a dialog was closed this frame.
pub enum Outcome {
    Ok,
    Cancel,
}

pub(crate) fn ok_cancel(ui: &mut egui::Ui, ok_label: &str, ok_enabled: bool) -> Option<Outcome> {
    let mut out = None;
    ui.separator();
    ui.horizontal(|ui| {
        if ui.add_enabled(ok_enabled, egui::Button::new(ok_label)).clicked() {
            out = Some(Outcome::Ok);
        }
        if ui.button("Cancel").clicked() {
            out = Some(Outcome::Cancel);
        }
    });
    out
}

/// A window that first opens centred on the app. Once moved, it stays where it was put (egui
/// remembers each window's position, also between runs).
pub(crate) fn centered<'a>(ctx: &egui::Context, title: impl Into<egui::WidgetText>) -> egui::Window<'a> {
    let title = title.into();
    // Its own id: positions remembered from before windows opened centred are left behind.
    // A window whose title changes while open (it shows a name being edited) must set a fixed
    // id with `.id(…)` instead, or it's rebuilt at each change.
    let id = egui::Id::unique(("centred-window", title.text().to_owned()));
    egui::Window::new(title).id(id).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center())
}

/// A small tool dialog: centred at first, fixed size.
pub(crate) fn window<'a>(ctx: &egui::Context, title: &str) -> egui::Window<'a> {
    centered(ctx, title).collapsible(false).resizable(false)
}

// --- Text -------------------------------------------------------------------

pub struct TextDialog {
    /// Shape being edited, or `None` for new text.
    pub target: Option<u64>,
    /// Where new text is centred (mm).
    pub at: Point,
    pub text: String,
    pub font: String,
    pub height: f64,
    pub bold: bool,
    pub italic: bool,
    pub style: er_doc::TextStyle,
    filter: String,
    /// Pair kerning: the letter after which the space is being adjusted.
    kern_at: usize,
    /// The character grid: the font it was made for, its characters, and their drawn outlines
    /// (as lines within a 0..1 square), made as they scroll into view.
    glyphs: Option<(String, Vec<char>)>,
    glyph_lines: std::collections::HashMap<char, Vec<Vec<egui::Pos2>>>,
}

impl TextDialog {
    #[allow(clippy::too_many_arguments)]
    pub fn new(target: Option<u64>, at: Point, text: String, font: String, height: f64, bold: bool, italic: bool, style: er_doc::TextStyle) -> Self {
        Self { target, at, text, font, height, bold, italic, style, filter: String::new(), kern_at: 0, glyphs: None, glyph_lines: Default::default() }
    }

    /// Pair kerning: pick two neighbouring letters and widen or tighten the space between them.
    fn kerning_ui(&mut self, ui: &mut egui::Ui) {
        let chars: Vec<char> = self.text.chars().collect();
        // Pairs of letters on the same line.
        let pairs: Vec<usize> = (0..chars.len().saturating_sub(1)).filter(|&i| chars[i] != '\n' && chars[i + 1] != '\n').collect();
        if pairs.is_empty() {
            return;
        }
        if !pairs.contains(&self.kern_at) {
            self.kern_at = pairs[0];
        }
        let label = |i: usize| format!("{}{}", chars[i], chars[i + 1]);
        ui.horizontal(|ui| {
            ui.label("Space between").tip("Pair kerning: adjust the gap between two particular letters");
            egui::ComboBox::from_id_salt("kern-pair").selected_text(label(self.kern_at)).width(60.0).height(240.0).show_ui(ui, |ui| {
                for &i in &pairs {
                    let adjusted = self.style.kerning.iter().any(|(k, d)| *k == i && *d != 0.0);
                    let text = if adjusted { format!("{} •", label(i)) } else { label(i) };
                    ui.selectable_value(&mut self.kern_at, i, text);
                }
            });
            let at = self.kern_at;
            let mut gap = self.style.kerning.iter().find(|(k, _)| *k == at).map_or(0.0, |(_, d)| *d);
            if ui.add(egui::DragValue::new(&mut gap).range(-50.0..=50.0).speed(0.05).suffix(" mm")).changed() {
                self.style.kerning.retain(|(k, _)| *k != at);
                if gap != 0.0 {
                    self.style.kerning.push((at, gap));
                }
            }
            if !self.style.kerning.is_empty() && ui.small_button("Reset all").tip("Remove every pair adjustment").clicked() {
                self.style.kerning.clear();
            }
        });
    }

    /// A grid of every character the font has (swashes, symbols, accents…): click one to add it.
    fn characters_ui(&mut self, ui: &mut egui::Ui, fonts: &FontLibrary) {
        egui::CollapsingHeader::new("Insert a character").id_salt("glyph-grid").show(ui, |ui| {
            if self.glyphs.as_ref().is_none_or(|(f, _)| *f != self.font) {
                self.glyphs = Some((self.font.clone(), fonts.characters(&self.font)));
                self.glyph_lines.clear();
            }
            let Some((_, chars)) = &self.glyphs else { return };
            let chars = chars.clone();
            ui.weak(format!("{} characters. Click one to add it to the end of the text.", chars.len()));
            const COLS: usize = 12;
            const CELL: f32 = 30.0;
            let rows = chars.len().div_ceil(COLS);
            egui::ScrollArea::vertical().max_height(200.0).auto_shrink([false, true]).show_rows(ui, CELL + 2.0, rows, |ui, range| {
                for row in range {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for &c in chars.iter().skip(row * COLS).take(COLS) {
                            let (rect, r) = ui.allocate_exact_size(egui::vec2(CELL, CELL), egui::Sense::click());
                            let visuals = ui.style().interact(&r);
                            ui.painter().rect_filled(rect, 3.0, if r.hovered() { visuals.bg_fill } else { ui.visuals().extreme_bg_color });
                            let lines = self.glyph_lines.entry(c).or_insert_with(|| glyph_lines(fonts, &self.font, c));
                            let ink = ui.visuals().strong_text_color();
                            for line in lines.iter() {
                                let pts: Vec<egui::Pos2> = line.iter().map(|p| rect.min + egui::vec2(p.x, p.y) * (CELL - 8.0) + egui::vec2(4.0, 4.0)).collect();
                                ui.painter().add(egui::Shape::line(pts, egui::Stroke::new(1.0, ink)));
                            }
                            if r.tip(format!("{c}  U+{:04X}", c as u32)).clicked() {
                                self.text.push(c);
                            }
                        }
                    });
                }
            });
        });
    }

    pub fn ui(&mut self, ctx: &egui::Context, fonts: &FontLibrary) -> Option<Outcome> {
        let mut out = None;
        window(ctx, if self.target.is_some() { "Edit text" } else { "New text" }).show(ctx, |ui| {
            ui.add(egui::TextEdit::multiline(&mut self.text).desired_rows(3).desired_width(360.0).hint_text("Type your text"));
            ui.horizontal(|ui| {
                ui.label("Font");
                egui::ComboBox::from_id_salt("font").selected_text(&self.font).width(220.0).height(320.0).show_ui(ui, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Search fonts"));
                    let f = self.filter.to_lowercase();
                    for family in fonts.families().iter().filter(|n| n.to_lowercase().contains(&f)) {
                        ui.selectable_value(&mut self.font, family.clone(), family);
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label("Height");
                ui.add(egui::DragValue::new(&mut self.height).range(0.5..=500.0).speed(0.2).suffix(" mm"));
                ui.checkbox(&mut self.bold, "Bold");
                ui.checkbox(&mut self.italic, "Italic");
            });
            ui.horizontal(|ui| {
                use er_doc::TextAlign;
                ui.label("Align");
                for (a, l) in [(TextAlign::Left, "Left"), (TextAlign::Center, "Centre"), (TextAlign::Right, "Right")] {
                    ui.radio_value(&mut self.style.align, a, l);
                }
            });
            ui.horizontal(|ui| {
                ui.label("Letter spacing");
                ui.add(egui::DragValue::new(&mut self.style.letter_spacing).range(-10.0..=50.0).speed(0.05).suffix(" mm"));
                ui.label("Line spacing");
                ui.add(egui::DragValue::new(&mut self.style.line_spacing).range(0.3..=5.0).speed(0.01).suffix("×"));
            });
            self.kerning_ui(ui);
            self.curve_ui(ui);
            self.characters_ui(ui, fonts);
            out = ok_cancel(ui, "OK", !self.text.trim().is_empty());
        });
        out
    }
}

/// A character drawn from the font, as lines in a 0..1 square (for the character grid).
fn glyph_lines(fonts: &FontLibrary, font: &str, c: char) -> Vec<Vec<egui::Pos2>> {
    let Some(outline) = fonts.outline(&c.to_string(), font, 10.0, false, false, &er_doc::TextStyle::default()) else { return Vec::new() };
    let Some(b) = er_geom::bounds(&outline) else { return Vec::new() };
    let size = b.width().max(b.height()).max(1e-6);
    let (ox, oy) = ((size - b.width()) / 2.0, (size - b.height()) / 2.0);
    er_geom::flatten(&outline, size / 60.0)
        .into_iter()
        .map(|l| {
            let mut pts: Vec<egui::Pos2> = l.points.iter().map(|p| egui::pos2(((p.x - b.x0 + ox) / size) as f32, ((p.y - b.y0 + oy) / size) as f32)).collect();
            if l.closed && let Some(&first) = pts.first() {
                pts.push(first);
            }
            pts
        })
        .collect()
}

impl TextDialog {
    /// Straight, around a circle, or along a path (set with Tools > Put Text on Path).
    fn curve_ui(&mut self, ui: &mut egui::Ui) {
        use er_doc::TextCurve;
        #[derive(PartialEq, Clone, Copy)]
        enum Kind {
            Straight,
            Top,
            Bottom,
            Path,
        }
        let kind = match &self.style.curve {
            None => Kind::Straight,
            Some(TextCurve::Circle { bottom: false, .. }) => Kind::Top,
            Some(TextCurve::Circle { bottom: true, .. }) => Kind::Bottom,
            Some(TextCurve::Path { .. }) => Kind::Path,
        };
        let mut chosen = kind;
        ui.horizontal(|ui| {
            ui.label("Shape");
            ui.selectable_value(&mut chosen, Kind::Straight, "Straight");
            ui.selectable_value(&mut chosen, Kind::Top, "◠ Arc over").tip("Around the top of a circle, reading clockwise");
            ui.selectable_value(&mut chosen, Kind::Bottom, "◡ Arc under").tip("Along the bottom of a circle, letters upright");
            if kind == Kind::Path {
                ui.selectable_value(&mut chosen, Kind::Path, "Along path");
            }
        });
        if chosen != kind {
            let radius = match &self.style.curve {
                Some(TextCurve::Circle { radius, .. }) => *radius,
                _ => (self.height * 4.0).max(20.0),
            };
            self.style.curve = match chosen {
                Kind::Straight => None,
                Kind::Top => Some(TextCurve::Circle { radius, bottom: false }),
                Kind::Bottom => Some(TextCurve::Circle { radius, bottom: true }),
                Kind::Path => self.style.curve.take(),
            };
        }
        match &mut self.style.curve {
            Some(TextCurve::Circle { radius, .. }) => {
                ui.horizontal(|ui| {
                    ui.label("Circle radius");
                    ui.add(egui::DragValue::new(radius).range(1.0..=2000.0).speed(0.2).suffix(" mm"));
                });
            }
            Some(TextCurve::Path { offset, flip, .. }) => {
                ui.horizontal(|ui| {
                    ui.label("Position along path");
                    ui.add(egui::DragValue::new(offset).range(-10_000.0..=10_000.0).speed(0.5).suffix(" mm"));
                    ui.checkbox(flip, "Flip side");
                });
            }
            None => {}
        }
    }
}

// --- Trace image ------------------------------------------------------------

pub struct TraceDialog {
    pub target: u64,
    pub settings: er_job::TraceSettings,
    pub delete_image: bool,
    /// Traced lines for the current settings.
    pub result: Option<er_geom::BezPath>,
    computed_for: Option<er_job::TraceSettings>,
    message: String,
}

impl TraceDialog {
    pub fn new(target: u64) -> Self {
        Self { target, settings: er_job::TraceSettings::default(), delete_image: false, result: None, computed_for: None, message: String::new() }
    }

    pub fn ui(&mut self, ctx: &egui::Context, shape: &er_doc::Shape) -> Option<Outcome> {
        use er_job::TraceKind;
        if self.computed_for != Some(self.settings) {
            self.computed_for = Some(self.settings);
            match er_job::trace_image_with(shape, &self.settings) {
                Ok(p) => {
                    let n = er_geom::flatten(&p, 0.05).len();
                    self.message = match self.settings.kind {
                        TraceKind::Outline => format!("{n} outline{}", if n == 1 { "" } else { "s" }),
                        TraceKind::CentreLine => format!("{n} stroke{}", if n == 1 { "" } else { "s" }),
                    };
                    self.result = Some(p).filter(|p| !p.elements().is_empty());
                }
                Err(e) => {
                    self.message = e;
                    self.result = None;
                }
            }
        }
        let mut out = None;
        let s = &mut self.settings;
        window(ctx, "Trace image").show(ctx, |ui| {
            egui::Grid::new("trace").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("Make");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut s.kind, TraceKind::Outline, "Outlines").tip("Closed outlines round the dark areas, to cut or fill");
                    ui.radio_value(&mut s.kind, TraceKind::CentreLine, "Centre lines").tip("One stroke along the middle of each line: line art engraved once instead of outlined");
                });
                ui.end_row();
                ui.label("Trace");
                ui.horizontal(|ui| {
                    if ui.radio(!s.subject, "Dark areas").clicked() && s.subject {
                        s.subject = false;
                        s.threshold = 0.5;
                    }
                    if ui.radio(s.subject, "Object on a plain background").tip("For a photo of a real thing: the background is found from the picture's edges and left out").clicked() && !s.subject {
                        s.subject = true;
                        s.threshold = 0.15;
                    }
                });
                ui.end_row();
                if s.subject {
                    ui.label("Background tolerance").tip("How different from the background the object must be. Raise it if shadows or texture are traced as part of the object.");
                    ui.add(egui::Slider::new(&mut s.threshold, 0.02..=0.6));
                } else {
                    ui.label("Threshold").tip("Pixels darker than this are traced");
                    ui.horizontal(|ui| {
                        ui.add(egui::Slider::new(&mut s.threshold, 0.05..=0.95));
                        if ui.button("Auto").tip("The level that best splits this picture into dark and light").clicked()
                            && let Ok(t) = er_job::auto_threshold(shape)
                        {
                            s.threshold = t;
                        }
                    });
                }
                ui.end_row();
                ui.label("Curves");
                ui.checkbox(&mut s.smooth, "Smooth curves").tip("Smooth curves with sharp corners kept. Off: straight lines along the pixels (for pixel art).");
                ui.end_row();
                ui.label("Accuracy");
                ui.add(egui::Slider::new(&mut s.tolerance, 0.01..=2.0).logarithmic(true).suffix(" mm")).tip("How far the lines may stray from the picture: larger is smoother, with fewer points");
                ui.end_row();
                ui.label("Ignore smaller than");
                ui.add(egui::Slider::new(&mut s.min_area, 0.0..=50.0).suffix(" mm²"));
                ui.end_row();
                if s.kind == TraceKind::Outline {
                    ui.label("");
                    ui.checkbox(&mut s.outer_only, "Outside edges only").tip("Leave out holes: just the outer shape, e.g. for a cut line round a picture");
                    ui.end_row();
                }
            });
            ui.checkbox(&mut self.delete_image, "Delete the image afterwards");
            ui.label(&self.message);
            out = ok_cancel(ui, "Trace", self.result.is_some());
        });
        out
    }
}

// --- Barcode ----------------------------------------------------------------

pub struct BarcodeDialog {
    pub target: Option<u64>,
    pub at: Point,
    pub symbology: er_doc::Symbology,
    pub content: String,
    pub size: f64,
}

impl BarcodeDialog {
    pub fn ui(&mut self, ctx: &egui::Context) -> Option<Outcome> {
        let mut out = None;
        window(ctx, if self.target.is_some() { "Edit barcode" } else { "New barcode" }).show(ctx, |ui| {
            ui.horizontal(|ui| {
                for s in er_doc::Symbology::ALL {
                    ui.radio_value(&mut self.symbology, s, s.label());
                }
            });
            ui.add(egui::TextEdit::singleline(&mut self.content).desired_width(320.0).hint_text("Content, e.g. a URL or part number"));
            ui.weak("Variable text fields such as {serial} work here too.");
            ui.horizontal(|ui| {
                ui.label(if self.symbology.is_qr() { "Size" } else { "Bar height" });
                ui.add(egui::DragValue::new(&mut self.size).range(2.0..=300.0).speed(0.2).suffix(" mm"));
            });
            if self.symbology == er_doc::Symbology::QrLogo
                && let Some(f) = er_io::barcode::logo_fraction(&self.content)
            {
                ui.weak(format!("Logo space: {:.1} mm square in the middle. Put your logo there, a little smaller than the space.", f * self.size));
            }
            let preview = er_io::barcode::outline(self.symbology, &self.content, self.size);
            if let Err(e) = &preview
                && !self.content.is_empty() {
                    ui.colored_label(Color32::from_rgb(200, 60, 40), e);
                }
            out = ok_cancel(ui, "OK", preview.is_ok());
        });
        out
    }
}

pub struct NestDialog {
    pub spacing: f64,
    pub margin: f64,
    pub allow_rotate: bool,
    /// Pack by real outlines (parts tuck into each other and into holes) instead of bounding boxes.
    pub true_shape: bool,
    /// Rotations tried by true-shape nesting, in degrees (0 = none).
    pub rotation_step: f64,
    /// A finer grid: tighter packing, slower.
    pub fine: bool,
}

impl NestDialog {
    pub fn ui(&mut self, ctx: &egui::Context) -> Option<Outcome> {
        let mut out = None;
        window(ctx, "Nest selected shapes").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.true_shape, true, "True shape").tip("Packs by the real outlines: parts tuck into each other's curves and notches, and small parts go inside holes");
                ui.radio_value(&mut self.true_shape, false, "Bounding box").tip("Rows of rectangles: fastest, but wastes material around odd shapes");
            });
            ui.weak(if self.true_shape { "Largest parts first, each as high and far left as it fits. Groups stay together." } else { "Packs the selection into the work area in rows, largest first (by bounding box)." });
            egui::Grid::new("nest").num_columns(2).show(ui, |ui| {
                ui.label("Spacing");
                ui.add(egui::DragValue::new(&mut self.spacing).range(0.0..=50.0).speed(0.1).suffix(" mm"));
                ui.end_row();
                ui.label("Edge margin");
                ui.add(egui::DragValue::new(&mut self.margin).range(0.0..=100.0).speed(0.5).suffix(" mm"));
                ui.end_row();
                if self.true_shape {
                    ui.label("Rotation");
                    ui.horizontal(|ui| {
                        for (step, label) in [(0.0, "None"), (90.0, "90°"), (45.0, "45°"), (15.0, "15°")] {
                            ui.selectable_value(&mut self.rotation_step, step, label);
                        }
                    })
                    .response
                    .tip("Smaller steps find tighter fits but take longer");
                    ui.end_row();
                    ui.label("Precision");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut self.fine, false, "Normal");
                        ui.radio_value(&mut self.fine, true, "Fine (slower)");
                    });
                    ui.end_row();
                }
            });
            if !self.true_shape {
                ui.checkbox(&mut self.allow_rotate, "Allow 90° rotation");
            }
            out = ok_cancel(ui, "Nest", true);
        });
        out
    }
}

// --- Arrays and offset ------------------------------------------------------

pub struct GridArrayDialog {
    pub columns: usize,
    pub rows: usize,
    pub gap_x: f64,
    pub gap_y: f64,
}

impl GridArrayDialog {
    pub fn ui(&mut self, ctx: &egui::Context) -> Option<Outcome> {
        let mut out = None;
        window(ctx, "Grid array").show(ctx, |ui| {
            egui::Grid::new("grid-array").num_columns(2).show(ui, |ui| {
                ui.label("Columns");
                ui.add(egui::DragValue::new(&mut self.columns).range(1..=100));
                ui.end_row();
                ui.label("Rows");
                ui.add(egui::DragValue::new(&mut self.rows).range(1..=100));
                ui.end_row();
                ui.label("Horizontal gap");
                ui.add(egui::DragValue::new(&mut self.gap_x).speed(0.1).suffix(" mm"));
                ui.end_row();
                ui.label("Vertical gap");
                ui.add(egui::DragValue::new(&mut self.gap_y).speed(0.1).suffix(" mm"));
                ui.end_row();
            });
            out = ok_cancel(ui, "Create", self.columns * self.rows > 1);
        });
        out
    }
}

pub struct CircularArrayDialog {
    pub count: usize,
    pub center_x: f64,
    pub center_y: f64,
    pub rotate: bool,
}

impl CircularArrayDialog {
    pub fn ui(&mut self, ctx: &egui::Context) -> Option<Outcome> {
        let mut out = None;
        window(ctx, "Circular array").show(ctx, |ui| {
            egui::Grid::new("circ-array").num_columns(2).show(ui, |ui| {
                ui.label("Copies (total)");
                ui.add(egui::DragValue::new(&mut self.count).range(2..=360));
                ui.end_row();
                ui.label("Centre X");
                ui.add(egui::DragValue::new(&mut self.center_x).speed(0.5).suffix(" mm"));
                ui.end_row();
                ui.label("Centre Y");
                ui.add(egui::DragValue::new(&mut self.center_y).speed(0.5).suffix(" mm"));
                ui.end_row();
            });
            ui.checkbox(&mut self.rotate, "Rotate copies");
            out = ok_cancel(ui, "Create", true);
        });
        out
    }
}

pub struct OffsetDialog {
    pub distance: f64,
    pub delete_originals: bool,
}

impl OffsetDialog {
    pub fn ui(&mut self, ctx: &egui::Context) -> Option<Outcome> {
        let mut out = None;
        window(ctx, "Offset shapes").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Distance");
                ui.add(egui::DragValue::new(&mut self.distance).speed(0.1).suffix(" mm"));
            });
            ui.weak("Positive grows outward, negative shrinks inward. Corners are rounded.");
            ui.checkbox(&mut self.delete_originals, "Delete original shapes");
            out = ok_cancel(ui, "Offset", self.distance != 0.0);
        });
        out
    }
}

/// Check Design: lists what would spoil the job, with a way to select (and often fix) each, and
/// reports broken outlines one at a time with the spot to show and a one-click repair.
#[derive(Default)]
pub struct CheckDialog {
    /// The design revision the report is for (checked again when the design changes).
    revision: Option<u64>,
    report: er_doc::check::Report,
}

pub enum CheckAction {
    Select(BTreeSet<u64>),
    Fix(er_doc::check::Problem, BTreeSet<u64>),
    /// Hide this design-check finding for this design.
    IgnoreFinding(er_doc::check::Problem, BTreeSet<u64>),
    /// Frame this broken outline on the canvas and select it.
    ShowOutline(Box<er_doc::outline::Issue>),
    /// Apply the repair offered for this broken outline.
    FixOutline(Box<er_doc::outline::Issue>),
    /// Hide this outline warning for this design.
    IgnoreOutline(Box<er_doc::outline::Issue>),
    Close,
}

impl CheckDialog {
    pub fn ui(&mut self, ctx: &egui::Context, doc: &er_doc::Document, revision: u64) -> Option<CheckAction> {
        use er_doc::check::Problem;
        if self.revision != Some(revision) {
            self.report = er_doc::check::check(doc, doc.bed_size);
            self.revision = Some(revision);
        }
        let mut out = None;
        window(ctx, "Check Design").show(ctx, |ui| {
            ui.set_width(520.0);
            if self.report.findings.is_empty() && self.report.outlines.is_empty() {
                ui.label("No problems found.");
            }
            if !self.report.findings.is_empty() {
                egui::Grid::new("check-findings").num_columns(4).spacing([8.0, 6.0]).show(ui, |ui| {
                    for f in &self.report.findings {
                        ui.add(egui::Label::new(format!("{} {}", f.shapes.len(), f.problem.describe())).wrap());
                        if ui.button("Select").clicked() {
                            out = Some(CheckAction::Select(f.shapes.clone()));
                        }
                        let fix = match f.problem {
                            Problem::Duplicate => Some(("Delete copies", "Delete the extra copies, keeping one of each")),
                            Problem::Tiny => Some(("Delete", "Delete these shapes")),
                            Problem::Overlap | Problem::Outside | Problem::Kerf => None,
                        };
                        match fix {
                            Some((label, about)) => {
                                if ui.button(label).tip(about).clicked() {
                                    out = Some(CheckAction::Fix(f.problem, f.shapes.clone()));
                                }
                            }
                            None => {
                                ui.label("");
                            }
                        }
                        if ui.button("Ignore").tip("Hide this warning for this design (saved with the project; Undo brings it back)").clicked() {
                            out = Some(CheckAction::IgnoreFinding(f.problem, f.shapes.clone()));
                        }
                        ui.end_row();
                    }
                });
            }
            if !self.report.outlines.is_empty() {
                ui.separator();
                ui.label(egui::RichText::new(format!("Outline warnings ({})", self.report.outlines.len())).strong());
                ui.weak("Open cut lines are fine. These look like closed outlines with a gap, or closed outlines whose lines are not joined.");
                egui::ScrollArea::vertical().id_salt("check-outlines").max_height(280.0).show(ui, |ui| {
                    for issue in &self.report.outlines {
                        if let Some(action) = Self::issue_row(ui, issue) {
                            out = Some(action);
                        }
                    }
                });
            }
            ui.weak("Only layers with Output on are checked. The list updates as you edit.");
            ui.separator();
            if ui.button("Close").clicked() {
                out = Some(CheckAction::Close);
            }
        });
        out
    }

    /// One outline warning in the list: what is wrong, with Show, Fix and Ignore.
    fn issue_row(ui: &mut egui::Ui, issue: &er_doc::outline::Issue) -> Option<CheckAction> {
        let mut out = None;
        ui.group(|ui| {
            let hint = ui
                .add(
                    egui::Label::new(egui::RichText::new(format!("\u{26a0} Layer {}: {}", er_doc::layer_label(issue.layer), issue.hint)).color(Color32::from_rgb(200, 80, 50)))
                        .sense(egui::Sense::click()),
                )
                .tip(format!("{}\n\nDouble-click to zoom in on this spot.", issue.message));
            let show = hint.double_clicked();
            ui.horizontal(|ui| {
                if ui.button("Show").tip("Zoom in on this spot and select the shapes").clicked() {
                    out = Some(CheckAction::ShowOutline(Box::new(issue.clone())));
                }
                if let Some(label) = issue.fix_label()
                    && ui.button(format!("Fix: {label}")).tip("Repair the highlighted outline").clicked()
                {
                    out = Some(CheckAction::FixOutline(Box::new(issue.clone())));
                }
                if ui.button("Ignore").tip("Hide this warning for this design (saved with the project; Undo brings it back)").clicked() {
                    out = Some(CheckAction::IgnoreOutline(Box::new(issue.clone())));
                }
            });
            if show {
                out = Some(CheckAction::ShowOutline(Box::new(issue.clone())));
            }
        });
        out
    }
}

/// Cut Box: a rectangle around the selection (or the whole design) to cut the piece free.
pub struct CutBoxDialog {
    pub margin: f64,
    pub radius: f64,
    /// The layer for the box, or None for a new layer that cuts after all the others.
    pub layer: Option<usize>,
}

impl CutBoxDialog {
    /// `layers` are the design's layers, with their names, to choose from.
    pub fn ui(&mut self, ctx: &egui::Context, layers: &[(usize, String)], selection: bool) -> Option<Outcome> {
        let mut out = None;
        window(ctx, "Cut Box").show(ctx, |ui| {
            ui.label(if selection { "Adds a rectangle around the selected shapes, to cut them free." } else { "Adds a rectangle around the whole design, to cut it free." });
            egui::Grid::new("cut-box").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("Margin");
                ui.add(egui::DragValue::new(&mut self.margin).range(0.0..=100.0).speed(0.1).suffix(" mm"));
                ui.end_row();
                ui.label("Corner radius");
                ui.add(egui::DragValue::new(&mut self.radius).range(0.0..=100.0).speed(0.1).suffix(" mm"));
                ui.end_row();
                ui.label("Layer");
                let shown = match self.layer {
                    None => "New layer (cuts last)".to_string(),
                    Some(i) => layers.iter().find(|(j, _)| *j == i).map(|(_, n)| n.clone()).unwrap_or_default(),
                };
                egui::ComboBox::from_id_salt("cut-box-layer").selected_text(shown).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.layer, None, "New layer (cuts last)");
                    for (i, name) in layers {
                        ui.selectable_value(&mut self.layer, Some(*i), name);
                    }
                });
                ui.end_row();
            });
            if self.layer.is_none() {
                ui.weak("Set the new layer's speed and power to cut through your material.");
            }
            out = ok_cancel(ui, "Add", true);
        });
        out
    }
}

/// Place on Each Slot: copies the design onto every jig slot.
pub struct PlaceSlotsDialog {
    pub slots: usize,
    pub fit: bool,
    pub margin: f64,
    pub keep_original: bool,
}

impl PlaceSlotsDialog {
    pub fn ui(&mut self, ctx: &egui::Context) -> Option<Outcome> {
        let mut out = None;
        window(ctx, "Place on each slot").show(ctx, |ui| {
            ui.label(format!("Copies the design onto the centre of each of the {} slot(s), turned to match.", self.slots));
            ui.weak("Slots are the selected closed shapes on tool layers Tool1/Tool2 (draw them, or use\nCamera > Detect items). Everything else selected is the design.");
            ui.checkbox(&mut self.fit, "Scale to fit each slot");
            ui.add_enabled_ui(self.fit, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Margin");
                    ui.add(egui::DragValue::new(&mut self.margin).range(0.0..=50.0).speed(0.1).suffix(" mm"));
                });
            });
            ui.checkbox(&mut self.keep_original, "Keep the original design");
            out = ok_cancel(ui, "Place", true);
        });
        out
    }
}

// --- Material test ----------------------------------------------------------

/// What the material test window asks for.
pub enum TestAction {
    Preview,
    Frame,
    Start,
    Close,
}

/// Which test pattern the material test window makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestKind {
    /// Speed × power grid.
    Material,
    /// Filled squares at different line intervals.
    Interval,
    /// A line along a ramp, to find the focus height.
    Focus,
    /// A strip cut into pieces, to measure the kerf.
    Kerf,
}

pub struct MaterialTestOld {
    pub kind: TestKind,
    /// Interval test: from, to, count.
    pub interval_min: f64,
    pub interval_max: f64,
    pub interval_count: usize,
    /// Focus test: ramp length and how far its far end is raised (mm).
    pub ramp_length: f64,
    pub ramp_rise: f64,
    /// Kerf test: strip size and number of pieces.
    pub kerf_width: f64,
    pub kerf_height: f64,
    pub kerf_pieces: usize,
    /// Power (%) and speed (mm/s) for the interval, focus and kerf tests.
    pub test_power: f64,
    pub test_speed: f64,
    pub origin_x: f64,
    pub origin_y: f64,
    pub power_min: f64,
    pub power_max: f64,
    pub rows: usize,
    pub speed_min: f64,
    pub speed_max: f64,
    pub columns: usize,
    pub cell: f64,
    pub gap: f64,
    pub passes: u32,
    pub interval: f64,
    pub labels: bool,
    pub label_power: f64,
    pub label_speed: f64,
    /// A heading burned above the test pattern.
    pub heading: bool,
    pub heading_text: String,
    /// A line border round the whole test pattern.
    pub border: bool,
    /// How speeds are shown (the selected machine's units); set by the app each frame.
    pub speed: crate::units::Speed,
    /// The machine's fastest speed (mm/s) when it reports one; speed settings stop there.
    pub max_speed: Option<f64>,
    /// Fill spacing from the machine's spot and overlap, when it sets that instead of an interval.
    pub fill_interval: Option<f64>,
}

impl Default for MaterialTestOld {
    fn default() -> Self {
        Self {
            kind: TestKind::Material,
            interval_min: 0.05,
            interval_max: 0.25,
            interval_count: 5,
            ramp_length: 100.0,
            ramp_rise: 10.0,
            kerf_width: 50.0,
            kerf_height: 15.0,
            kerf_pieces: 5,
            test_power: 30.0,
            test_speed: 100.0,
            origin_x: 10.0,
            origin_y: 10.0,
            power_min: 10.0,
            power_max: 60.0,
            rows: 5,
            speed_min: 50.0,
            speed_max: 250.0,
            columns: 5,
            cell: 8.0,
            gap: 2.0,
            passes: 1,
            interval: 0.1,
            labels: true,
            label_power: 15.0,
            label_speed: 200.0,
            heading: false,
            heading_text: "Speed & power test".into(),
            border: false,
            speed: Default::default(),
            max_speed: None,
            fill_interval: None,
        }
    }
}

fn lerp(a: f64, b: f64, i: usize, n: usize) -> f64 {
    if n <= 1 { a } else { a + (b - a) * i as f64 / (n - 1) as f64 }
}

/// Burn paths for a small text label centred on `centre`.
fn label_paths(fonts: &FontLibrary, text: &str, centre: Point, size: f64) -> Vec<JobPath> {
    let family = fonts.default_family();
    let Some(outline) = fonts.outline(text, &family, size, false, false, &er_doc::TextStyle::default()) else { return Vec::new() };
    let placed = er_geom::Affine::translate(centre.to_vec2()) * outline;
    er_geom::flatten(&placed, 0.02)
        .into_iter()
        .map(|mut line| {
            if line.closed {
                line.points.push(line.points[0]);
            }
            JobPath::burn(line.points)
        })
        .collect()
}

impl MaterialTestOld {
    pub fn job(&self, fonts: &FontLibrary) -> Job {
        match self.kind {
            TestKind::Material => self.grid_job(fonts),
            TestKind::Interval => self.interval_job(fonts),
            TestKind::Focus => self.focus_job(fonts),
            TestKind::Kerf => self.kerf_job(fonts),
        }
    }

    fn layer(&self, index: usize, name: String, mode: LayerMode, power: f64, speed: f64) -> Layer {
        let mut settings = Layer::new(index % er_doc::CUT_LAYER_COUNT);
        settings.name = name;
        settings.mode = mode;
        settings.min_power = power;
        settings.max_power = power;
        settings.speed = speed;
        settings
    }

    fn labels_layer(&self, paths: Vec<JobPath>) -> Option<JobLayer> {
        (!paths.is_empty()).then(|| JobLayer { index: 0, settings: self.layer(0, "Labels".into(), LayerMode::Line, self.label_power, self.label_speed), paths })
    }

    /// Filled squares, one per line interval, labelled with the interval.
    fn interval_job(&self, fonts: &FontLibrary) -> Job {
        let n = self.interval_count.max(1);
        let mut job = Job::default();
        let mut labels = Vec::new();
        for i in 0..n {
            let interval = lerp(self.interval_min, self.interval_max, i, n).max(0.01);
            let (x, y) = (self.origin_x + i as f64 * (self.cell + self.gap), self.origin_y + if self.labels { 6.0 } else { 0.0 });
            let ring = vec![Point::new(x, y), Point::new(x + self.cell, y), Point::new(x + self.cell, y + self.cell), Point::new(x, y + self.cell)];
            let mut settings = self.layer(i, format!("{interval:.3} mm"), LayerMode::Fill, self.test_power, self.test_speed);
            settings.interval = interval;
            let paths = er_job::scanlines(&[ring], interval, true).into_iter().map(JobPath::burn).collect();
            job.layers.push(JobLayer { index: i % er_doc::CUT_LAYER_COUNT, settings, paths });
            if self.labels {
                labels.extend(label_paths(fonts, &format!("{interval:.2}"), Point::new(x + self.cell / 2.0, self.origin_y + 2.0), 2.5));
            }
        }
        job.layers.extend(self.labels_layer(labels));
        job
    }

    /// A line along a ramp with ticks: lay the material on a slope rising `ramp_rise` mm over
    /// `ramp_length`; where the line is thinnest is in focus, and the labels give the height there.
    fn focus_job(&self, fonts: &FontLibrary) -> Job {
        let (x0, y) = (self.origin_x, self.origin_y + if self.labels { 8.0 } else { 0.0 });
        let len = self.ramp_length.max(10.0);
        let mut paths = vec![JobPath::burn(vec![Point::new(x0, y), Point::new(x0 + len, y)])];
        let mut labels = Vec::new();
        let ticks = 10;
        for i in 0..=ticks {
            let x = x0 + len * i as f64 / ticks as f64;
            paths.push(JobPath::burn(vec![Point::new(x, y + 1.0), Point::new(x, y + 4.0)]));
            if self.labels {
                labels.extend(label_paths(fonts, &format!("{:.1}", self.ramp_rise * i as f64 / ticks as f64), Point::new(x, y - 4.0), 2.5));
            }
        }
        let mut job = Job::default();
        job.layers.push(JobLayer { index: 0, settings: self.layer(0, "Focus line".into(), LayerMode::Line, self.test_power, self.test_speed), paths });
        job.layers.extend(self.labels_layer(labels));
        job
    }

    /// A strip cut into equal pieces: push them together and measure to get the kerf.
    fn kerf_job(&self, fonts: &FontLibrary) -> Job {
        let (x0, y0) = (self.origin_x, self.origin_y + if self.labels { 6.0 } else { 0.0 });
        let (w, h) = (self.kerf_width.max(5.0), self.kerf_height.max(3.0));
        let n = self.kerf_pieces.max(2);
        let mut paths = Vec::new();
        for i in 1..n {
            let x = x0 + w * i as f64 / n as f64;
            paths.push(JobPath::burn(vec![Point::new(x, y0), Point::new(x, y0 + h)]));
        }
        paths.push(JobPath::burn(vec![Point::new(x0, y0), Point::new(x0 + w, y0), Point::new(x0 + w, y0 + h), Point::new(x0, y0 + h), Point::new(x0, y0)]));
        let labels = if self.labels { label_paths(fonts, &format!("{w:.0} mm, {n} pieces"), Point::new(x0 + w / 2.0, self.origin_y + 2.0), 2.5) } else { Vec::new() };
        let mut job = Job::default();
        job.layers.push(JobLayer { index: 0, settings: self.layer(0, "Kerf cut".into(), LayerMode::Line, self.test_power, self.test_speed), paths });
        job.layers.extend(self.labels_layer(labels));
        job
    }

    /// Builds the test grid as a job: one layer per cell (power by row, speed by column), plus labels.
    fn grid_job(&self, fonts: &FontLibrary) -> Job {
        let heading_text = self.heading_text.trim();
        let heading_space = if self.heading && !heading_text.is_empty() { 8.0 } else { 0.0 };
        let label_margin = if self.labels { 14.0 } else { 0.0 };
        let top = self.origin_y + heading_space;
        let (x0, y0) = (self.origin_x + label_margin, top + if self.labels { 8.0 } else { 0.0 });
        let interval = self.fill_interval.unwrap_or(self.interval).max(0.01);
        let mut job = Job::default();
        let mut cell_index = 0;
        for r in 0..self.rows.max(1) {
            for c in 0..self.columns.max(1) {
                let power = lerp(self.power_min, self.power_max, r, self.rows);
                let speed = lerp(self.speed_min, self.speed_max, c, self.columns);
                let (x, y) = (x0 + c as f64 * (self.cell + self.gap), y0 + r as f64 * (self.cell + self.gap));
                let ring = vec![Point::new(x, y), Point::new(x + self.cell, y), Point::new(x + self.cell, y + self.cell), Point::new(x, y + self.cell)];
                let mut settings = Layer::new(cell_index % er_doc::CUT_LAYER_COUNT);
                settings.name = format!("{power:.0}% {}", self.speed.format(speed));
                settings.speed = speed;
                settings.min_power = power;
                settings.max_power = power;
                settings.passes = self.passes;
                settings.interval = interval;
                settings.mode = LayerMode::Fill;
                // Only fill: an outline pass would burn at another speed, so the square would no
                // longer show just the speed and power being tested.
                let paths: Vec<JobPath> = er_job::scanlines(&[ring], interval, true).into_iter().map(JobPath::burn).collect();
                let paths = (0..self.passes.max(1)).flat_map(|_| paths.iter().cloned()).collect();
                job.layers.push(JobLayer { index: cell_index % er_doc::CUT_LAYER_COUNT, settings, paths });
                cell_index += 1;
            }
        }
        // Labels, the heading and the border are marks, burned on one low-power line layer.
        let family = fonts.default_family();
        let mut marks = Vec::new();
        let mut label = |text: &str, centre: Point, size: f64| {
            if let Some(outline) = fonts.outline(text, &family, size, false, false, &er_doc::TextStyle::default()) {
                let placed = er_geom::Affine::translate(centre.to_vec2()) * outline;
                for mut line in er_geom::flatten(&placed, 0.02) {
                    if line.closed {
                        line.points.push(line.points[0]);
                    }
                    marks.push(JobPath::burn(line.points));
                }
            }
        };
        if self.labels {
            for r in 0..self.rows.max(1) {
                let y = y0 + r as f64 * (self.cell + self.gap) + self.cell / 2.0;
                label(&format!("{:.0}%", lerp(self.power_min, self.power_max, r, self.rows)), Point::new(self.origin_x + label_margin / 2.0, y), 2.5);
            }
            for c in 0..self.columns.max(1) {
                let x = x0 + c as f64 * (self.cell + self.gap) + self.cell / 2.0;
                label(&self.speed.number(lerp(self.speed_min, self.speed_max, c, self.columns)), Point::new(x, top + 4.0), 2.5);
            }
        }
        if heading_space > 0.0 {
            let width = (self.columns.max(1) - 1) as f64 * (self.cell + self.gap) + self.cell;
            label(heading_text, Point::new(x0 + width / 2.0, self.origin_y + heading_space / 2.0), 5.0);
        }
        if self.border {
            // Round everything the test draws, cells and marks alike.
            let mut min = Point::new(f64::INFINITY, f64::INFINITY);
            let mut max = Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
            for p in job.layers.iter().flat_map(|l| l.paths.iter()).flat_map(|p| p.points.iter()).chain(marks.iter().flat_map(|p| p.points.iter())) {
                min.x = min.x.min(p.x);
                min.y = min.y.min(p.y);
                max.x = max.x.max(p.x);
                max.y = max.y.max(p.y);
            }
            if min.x.is_finite() {
                let m = 3.0;
                let (a, b) = (Point::new(min.x - m, min.y - m), Point::new(max.x + m, max.y + m));
                marks.push(JobPath::burn(vec![a, Point::new(b.x, a.y), b, Point::new(a.x, b.y), a]));
            }
        }
        if !marks.is_empty() {
            let mut settings = Layer::new(0);
            settings.name = "Labels".into();
            settings.speed = self.label_speed;
            settings.min_power = self.label_power;
            settings.max_power = self.label_power;
            settings.mode = LayerMode::Line;
            job.layers.push(JobLayer { index: 0, settings, paths: marks });
        }
        job
    }

    /// Settings for the interval, focus and kerf tests.
    fn other_test_ui(&mut self, ui: &mut egui::Ui) {
        let max = self.max_speed.unwrap_or(2000.0).max(1.0);
        self.test_speed = self.test_speed.min(max);
        let mm = |ui: &mut egui::Ui, v: &mut f64, range: std::ops::RangeInclusive<f64>| ui.add(egui::DragValue::new(v).range(range).speed(0.1).suffix(" mm"));
        ui.weak(match self.kind {
            TestKind::Interval => "Fills squares at different line intervals: pick the coarsest that still looks solid.",
            TestKind::Focus => "Lay the material on a ramp: one end flat on the bed, the far end raised by the rise.\nWhere the line is thinnest is in focus; the labels give the height there.",
            _ => "Cuts a strip into pieces. Push the pieces together and measure them:\nkerf = (strip width − measured width) ÷ number of pieces.",
        });
        egui::Grid::new("other-test").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
            match self.kind {
                TestKind::Interval => {
                    ui.label("Interval");
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut self.interval_min).range(0.01..=1.0).speed(0.005).prefix("from ").suffix(" mm"));
                        ui.add(egui::DragValue::new(&mut self.interval_max).range(0.01..=1.0).speed(0.005).prefix("to ").suffix(" mm"));
                        ui.add(egui::DragValue::new(&mut self.interval_count).range(2..=12).suffix(" squares"));
                    });
                    ui.end_row();
                    ui.label("Square size");
                    mm(ui, &mut self.cell, 3.0..=50.0);
                    ui.end_row();
                }
                TestKind::Focus => {
                    ui.label("Ramp length / rise");
                    ui.horizontal(|ui| {
                        mm(ui, &mut self.ramp_length, 20.0..=500.0);
                        mm(ui, &mut self.ramp_rise, 1.0..=50.0);
                    });
                    ui.end_row();
                }
                _ => {
                    ui.label("Strip");
                    ui.horizontal(|ui| {
                        mm(ui, &mut self.kerf_width, 10.0..=300.0);
                        ui.label("×");
                        mm(ui, &mut self.kerf_height, 5.0..=100.0);
                        ui.add(egui::DragValue::new(&mut self.kerf_pieces).range(2..=20).suffix(" pieces"));
                    });
                    ui.end_row();
                }
            }
            ui.label("Power / speed");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut self.test_power).range(0.0..=100.0).suffix(" %"));
                ui.add(self.speed.edit(&mut self.test_speed, 1.0..=max));
            });
            if self.max_speed.is_some() {
                ui.weak(format!("Speed is limited to the machine's max rate ({})", self.speed.format(max)));
            }
            ui.end_row();
            ui.label("Position");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut self.origin_x).speed(0.5).prefix("X ").suffix(" mm"));
                ui.add(egui::DragValue::new(&mut self.origin_y).speed(0.5).prefix("Y ").suffix(" mm"));
            });
            ui.end_row();
            ui.checkbox(&mut self.labels, "Labels");
            ui.end_row();
        });
    }

    pub fn ui(&mut self, ctx: &egui::Context, connected: bool) -> Option<TestAction> {
        let mut out = None;
        centered(ctx, "Material Test Old").collapsible(false).resizable(false).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.kind, TestKind::Material, "Speed × power");
                ui.selectable_value(&mut self.kind, TestKind::Interval, "Line interval");
                ui.selectable_value(&mut self.kind, TestKind::Focus, "Focus");
                ui.selectable_value(&mut self.kind, TestKind::Kerf, "Kerf");
            });
            ui.separator();
            if self.kind != TestKind::Material {
                self.other_test_ui(ui);
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Preview").clicked() { out = Some(TestAction::Preview); }
                    if ui.add_enabled(connected, egui::Button::new("Frame")).clicked() { out = Some(TestAction::Frame); }
                    if ui.add_enabled(connected, egui::Button::new("Start")).clicked() { out = Some(TestAction::Start); }
                    if ui.button("Close").clicked() { out = Some(TestAction::Close); }
                });
                return;
            }
            let max = self.max_speed.unwrap_or(2000.0).max(1.0);
            self.speed_min = self.speed_min.min(max);
            self.speed_max = self.speed_max.min(max);
            self.label_speed = self.label_speed.min(max);
            ui.weak(format!("Burns a grid of squares: power changes down the rows, {} across the columns.", self.speed.label().to_lowercase()));
            egui::Grid::new("material-test").num_columns(4).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label("Power %");
                ui.add(egui::DragValue::new(&mut self.power_min).range(0.0..=100.0).prefix("from "));
                ui.add(egui::DragValue::new(&mut self.power_max).range(0.0..=100.0).prefix("to "));
                ui.add(egui::DragValue::new(&mut self.rows).range(1..=10).suffix(" rows"));
                ui.end_row();
                ui.label(self.speed.label());
                ui.add(self.speed.edit(&mut self.speed_min, 1.0..=max).prefix("from "));
                ui.add(self.speed.edit(&mut self.speed_max, 1.0..=max).prefix("to "));
                ui.add(egui::DragValue::new(&mut self.columns).range(1..=10).suffix(" columns"));
                ui.end_row();
                ui.label("Cells");
                ui.add(egui::DragValue::new(&mut self.cell).range(2.0..=50.0).speed(0.5).prefix("size ").suffix(" mm"));
                ui.add(egui::DragValue::new(&mut self.gap).range(0.0..=20.0).speed(0.2).prefix("gap ").suffix(" mm"));
                ui.add(egui::DragValue::new(&mut self.passes).range(1..=20).suffix(" pass(es)"));
                ui.end_row();
                ui.label("Fill interval");
                match self.fill_interval {
                    Some(interval) => {
                        ui.label(format!("{interval:.3} mm")).tip("From the machine's spot size and overlap");
                        ui.weak("from spot & overlap");
                    }
                    None => {
                        ui.add(egui::DragValue::new(&mut self.interval).range(0.02..=1.0).speed(0.005).suffix(" mm"));
                    }
                }
                ui.end_row();
                ui.label("Position");
                ui.add(egui::DragValue::new(&mut self.origin_x).speed(0.5).prefix("X ").suffix(" mm"));
                ui.add(egui::DragValue::new(&mut self.origin_y).speed(0.5).prefix("Y ").suffix(" mm"));
                ui.end_row();
                ui.checkbox(&mut self.labels, "Labels");
                ui.add_enabled(self.labels, egui::DragValue::new(&mut self.label_power).range(0.0..=100.0).prefix("power ").suffix(" %"));
                ui.add_enabled(self.labels, self.speed.edit(&mut self.label_speed, 1.0..=max).prefix("speed "));
                ui.end_row();
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.heading, "Heading");
                ui.add_enabled(self.heading, egui::TextEdit::singleline(&mut self.heading_text).desired_width(180.0));
                ui.checkbox(&mut self.border, "Border");
            });
            if self.max_speed.is_some() {
                ui.weak(format!("Speeds are limited to the machine's max rate ({})", self.speed.format(max)));
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Preview").clicked() { out = Some(TestAction::Preview); }
                if ui.add_enabled(connected, egui::Button::new("Frame")).clicked() { out = Some(TestAction::Frame); }
                if ui.add_enabled(connected, egui::Button::new("Start")).clicked() { out = Some(TestAction::Start); }
                if ui.button("Close").clicked() { out = Some(TestAction::Close); }
            });
        });
        out
    }
}

// --- Material test ----------------------------------------------------------

/// Cut Test calibrates the Line recipe; Engrave Test calibrates Fill (scan line), Fill (contour)
/// or Image. Both make a grid with a parameter swept horizontally and another vertically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TestTab {
    #[default]
    Cut,
    Engrave,
}

impl TestTab {
    pub const ALL: [TestTab; 2] = [TestTab::Cut, TestTab::Engrave];

    pub fn label(self) -> &'static str {
        match self {
            TestTab::Cut => "Cut Test",
            TestTab::Engrave => "Engrave Test",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum AxisKind {
    #[default]
    Speed,
    Power,
    Passes,
    Interval,
}

impl AxisKind {
    pub const ALL: [AxisKind; 4] = [AxisKind::Speed, AxisKind::Power, AxisKind::Passes, AxisKind::Interval];

    pub fn label(self) -> &'static str {
        match self {
            AxisKind::Speed => "Speed",
            AxisKind::Power => "Power",
            AxisKind::Passes => "Passes",
            AxisKind::Interval => "Interval",
        }
    }

    fn allowed(self, tab: TestTab) -> bool {
        match tab {
            // A line cut has no fill interval.
            TestTab::Cut => self != AxisKind::Interval,
            TestTab::Engrave => true,
        }
    }

    fn title(self, speed: crate::units::Speed) -> String {
        match self {
            AxisKind::Speed => format!("{} ({})", speed.label(), speed.unit()),
            AxisKind::Power => "Power (%)".into(),
            AxisKind::Passes => "Passes".into(),
            AxisKind::Interval => "Interval (mm)".into(),
        }
    }

    fn defaults(self) -> (f64, f64) {
        match self {
            AxisKind::Speed => (100.0, 500.0),
            AxisKind::Power => (10.0, 100.0),
            AxisKind::Passes => (1.0, 5.0),
            AxisKind::Interval => (0.05, 0.25),
        }
    }
}

/// One swept parameter of a test grid.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TestAxis {
    pub kind: AxisKind,
    pub from: f64,
    pub to: f64,
    pub count: usize,
}

impl Default for TestAxis {
    fn default() -> Self {
        Self::new(AxisKind::Speed)
    }
}

impl TestAxis {
    fn new(kind: AxisKind) -> Self {
        let (from, to) = kind.defaults();
        Self { kind, from, to, count: 5 }
    }

    fn value(&self, i: usize, max_speed: f64) -> f64 {
        let v = lerp(self.from, self.to, i, self.count.max(1));
        match self.kind {
            AxisKind::Speed => v.clamp(0.1, max_speed.max(0.1)),
            AxisKind::Power => v.clamp(0.0, 100.0),
            AxisKind::Passes => v.round().clamp(1.0, 100.0),
            AxisKind::Interval => v.clamp(0.01, 2.0),
        }
    }
}

fn format_axis_value(kind: AxisKind, v: f64, speed: crate::units::Speed) -> String {
    match kind {
        AxisKind::Speed => speed.number(v),
        AxisKind::Power => format!("{v:.0}%"),
        AxisKind::Passes => format!("{}", v.round().max(1.0) as u32),
        AxisKind::Interval => {
            let s = format!("{v:.3}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
    }
}

/// What an Engrave Test cell burns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum EngraveMode {
    /// Fill (scan line) recipe: parallel scan lines.
    #[default]
    ScanLine,
    /// Fill (contour) recipe: rings following the outline inward.
    Contour,
    /// Image recipe: a raster test picture clipped to the shape.
    Image,
}

impl EngraveMode {
    pub const ALL: [EngraveMode; 3] = [EngraveMode::ScanLine, EngraveMode::Contour, EngraveMode::Image];

    pub fn label(self) -> &'static str {
        match self {
            EngraveMode::ScanLine => "Fill (scan line)",
            EngraveMode::Contour => "Fill (contour)",
            EngraveMode::Image => "Image",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            EngraveMode::ScanLine => "Fills each shape with parallel lines, like the Fill (scan line) recipe.",
            EngraveMode::Contour => "Fills each shape with inward contour rings, like the Fill (contour) recipe.",
            EngraveMode::Image => "Engraves a raster test picture clipped to each shape, like the Image recipe.",
        }
    }
}

/// What happens around an Engrave Test shape after it is filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum OutlineMode {
    #[default]
    None,
    /// A light outline on the text & marks layer (same intensity and speed as the labels).
    Mark,
    /// A through-cut outline on its own layer, with its own settings.
    Cut,
}

impl OutlineMode {
    pub const ALL: [OutlineMode; 3] = [OutlineMode::None, OutlineMode::Mark, OutlineMode::Cut];

    pub fn label(self) -> &'static str {
        match self {
            OutlineMode::None => "None",
            OutlineMode::Mark => "Mark",
            OutlineMode::Cut => "Cut out",
        }
    }
}

/// A saved Cut Test configuration, edited in the Cut Test tab of the Material Test window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CutTestSettings {
    pub axes: [TestAxis; 2],
    pub outline: OutlineMode,
    pub outline_power: f64,
    pub outline_speed: f64,
    pub outline_passes: u32,
    pub shape: TestShape,
    pub cell: f64,
    pub gap: f64,
    pub origin_x: f64,
    pub origin_y: f64,
    pub labels: bool,
    pub mark_power: f64,
    pub mark_speed: f64,
    pub heading: bool,
    pub heading_text: String,
    pub base_speed: f64,
    pub base_power: f64,
    pub base_passes: u32,
}

impl Default for CutTestSettings {
    fn default() -> Self {
        Self {
            axes: [TestAxis::new(AxisKind::Speed), TestAxis::new(AxisKind::Power)],
            outline: OutlineMode::None,
            outline_power: 100.0,
            outline_speed: 10.0,
            outline_passes: 1,
            shape: TestShape::Square,
            cell: 10.0,
            gap: 2.0,
            origin_x: 10.0,
            origin_y: 10.0,
            labels: true,
            mark_power: 15.0,
            mark_speed: 200.0,
            heading: true,
            heading_text: "Material test".into(),
            base_speed: 200.0,
            base_power: 50.0,
            base_passes: 1,
        }
    }
}

/// A saved Engrave Test configuration, edited in the Engrave Test tab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngraveTestSettings {
    pub axes: [TestAxis; 2],
    pub mode: EngraveMode,
    pub outline: OutlineMode,
    pub outline_power: f64,
    pub outline_speed: f64,
    pub outline_passes: u32,
    pub shape: TestShape,
    pub cell: f64,
    pub gap: f64,
    pub origin_x: f64,
    pub origin_y: f64,
    pub labels: bool,
    pub mark_power: f64,
    pub mark_speed: f64,
    pub heading: bool,
    pub heading_text: String,
    pub base_speed: f64,
    pub base_power: f64,
    pub base_passes: u32,
    pub base_interval: f64,
}

impl Default for EngraveTestSettings {
    fn default() -> Self {
        Self {
            axes: [TestAxis::new(AxisKind::Speed), TestAxis::new(AxisKind::Power)],
            mode: EngraveMode::ScanLine,
            outline: OutlineMode::None,
            outline_power: 100.0,
            outline_speed: 10.0,
            outline_passes: 1,
            shape: TestShape::Square,
            cell: 10.0,
            gap: 2.0,
            origin_x: 10.0,
            origin_y: 10.0,
            labels: true,
            mark_power: 15.0,
            mark_speed: 200.0,
            heading: true,
            heading_text: "Material test".into(),
            base_speed: 200.0,
            base_power: 50.0,
            base_passes: 1,
            base_interval: 0.1,
        }
    }
}

/// A named saved test.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestPreset<T> {
    pub name: String,
    pub settings: T,
}

/// Saved Cut Tests and Engrave Tests, kept separately. The first entry in each list is the
/// built-in Default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaterialTestLibrary {
    pub cut: Vec<TestPreset<CutTestSettings>>,
    pub engrave: Vec<TestPreset<EngraveTestSettings>>,
    pub cut_selected: usize,
    pub engrave_selected: usize,
    pub tab: TestTab,
}

impl Default for MaterialTestLibrary {
    fn default() -> Self {
        Self {
            cut: vec![TestPreset { name: "Default".into(), settings: CutTestSettings::default() }],
            engrave: vec![TestPreset { name: "Default".into(), settings: EngraveTestSettings::default() }],
            cut_selected: 0,
            engrave_selected: 0,
            tab: TestTab::Cut,
        }
    }
}

fn normalize_test_presets<T>(presets: &mut Vec<TestPreset<T>>, default: T, selected: &mut usize) {
    if let Some(i) = presets.iter().position(|p| p.name.eq_ignore_ascii_case("Default")) {
        if i != 0 {
            let preset = presets.remove(i);
            presets.insert(0, preset);
        }
    } else {
        presets.insert(0, TestPreset { name: "Default".into(), settings: default });
    }
    presets[0].name = "Default".into();
    if *selected >= presets.len() {
        *selected = 0;
    }
}

fn unique_test_name(existing: &[String], name: &str) -> String {
    let name = name.trim();
    let taken = |candidate: &str| existing.iter().any(|n| n.eq_ignore_ascii_case(candidate));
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

fn safe_test_file_name(name: &str, tab: TestTab) -> String {
    let mut safe = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            safe.push(c.to_ascii_lowercase());
        } else if !safe.ends_with('_') {
            safe.push('_');
        }
    }
    let safe = safe.trim_matches('_');
    let kind = if tab == TestTab::Cut { "cut" } else { "engrave" };
    if safe.is_empty() { format!("etchray-{kind}-test.json") } else { format!("etchray-{kind}-{safe}.json") }
}

impl MaterialTestLibrary {
    pub fn normalize(&mut self) {
        normalize_test_presets(&mut self.cut, CutTestSettings::default(), &mut self.cut_selected);
        normalize_test_presets(&mut self.engrave, EngraveTestSettings::default(), &mut self.engrave_selected);
    }

    fn names(&self, tab: TestTab) -> Vec<String> {
        match tab {
            TestTab::Cut => self.cut.iter().map(|p| p.name.clone()).collect(),
            TestTab::Engrave => self.engrave.iter().map(|p| p.name.clone()).collect(),
        }
    }

    fn selected(&self, tab: TestTab) -> usize {
        match tab {
            TestTab::Cut => self.cut_selected.min(self.cut.len().saturating_sub(1)),
            TestTab::Engrave => self.engrave_selected.min(self.engrave.len().saturating_sub(1)),
        }
    }

    fn set_selected(&mut self, tab: TestTab, index: usize) {
        match tab {
            TestTab::Cut => self.cut_selected = index.min(self.cut.len().saturating_sub(1)),
            TestTab::Engrave => self.engrave_selected = index.min(self.engrave.len().saturating_sub(1)),
        }
    }

    fn selected_name(&self, tab: TestTab) -> String {
        let i = self.selected(tab);
        match tab {
            TestTab::Cut => self.cut.get(i).map(|p| p.name.clone()).unwrap_or_default(),
            TestTab::Engrave => self.engrave.get(i).map(|p| p.name.clone()).unwrap_or_default(),
        }
    }
}

/// The JSON file written by Export one, Export all and read by Import.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct MaterialTestFile {
    #[serde(default = "material_test_file_version")]
    version: u32,
    #[serde(default)]
    cut: Vec<TestPreset<CutTestSettings>>,
    #[serde(default)]
    engrave: Vec<TestPreset<EngraveTestSettings>>,
}

fn material_test_file_version() -> u32 {
    1
}

/// Merges Cut and Engrave tests from a file into `library`, returning (tests added, whether a
/// Default test was merged). Tests with names already in the library get a number.
fn merge_tests(library: &mut MaterialTestLibrary, file: MaterialTestFile) -> (usize, bool) {
    library.normalize();
    let mut added = 0usize;
    let mut merged_default = false;
    for mut preset in file.cut {
        let name = preset.name.trim().to_string();
        if name.is_empty() {
            continue;
        }
        if name.eq_ignore_ascii_case("Default") {
            library.cut[0].settings = preset.settings;
            merged_default = true;
            continue;
        }
        let existing: Vec<String> = library.cut.iter().map(|p| p.name.clone()).collect();
        preset.name = unique_test_name(&existing, &name);
        library.cut.push(preset);
        added += 1;
    }
    for mut preset in file.engrave {
        let name = preset.name.trim().to_string();
        if name.is_empty() {
            continue;
        }
        if name.eq_ignore_ascii_case("Default") {
            library.engrave[0].settings = preset.settings;
            merged_default = true;
            continue;
        }
        let existing: Vec<String> = library.engrave.iter().map(|p| p.name.clone()).collect();
        preset.name = unique_test_name(&existing, &name);
        library.engrave.push(preset);
        added += 1;
    }
    library.normalize();
    (added, merged_default)
}

enum TestNamePrompt {
    SaveAs { tab: TestTab, text: String, error: Option<String> },
    Rename { tab: TestTab, index: usize, text: String, error: Option<String> },
}

struct MaterialTestPreview {
    sig: u64,
    rapid_speed: f64,
    job: Job,
    stats: er_job::JobStats,
    texture: Option<(er_geom::Rect, egui::TextureHandle)>,
}

/// The LightBurn-style material test: a cut or engrave grid swept over speed, power, passes and
/// interval, with a live preview that follows every change.
pub struct MaterialTest {
    pub tab: TestTab,
    /// Horizontal and vertical sweeps, one pair per tab.
    cut_axes: [TestAxis; 2],
    engrave_axes: [TestAxis; 2],
    engrave_mode: EngraveMode,
    outline: OutlineMode,
    outline_power: f64,
    outline_speed: f64,
    outline_passes: u32,
    shape: TestShape,
    cell: f64,
    gap: f64,
    origin_x: f64,
    origin_y: f64,
    labels: bool,
    mark_power: f64,
    mark_speed: f64,
    heading: bool,
    heading_text: String,
    /// Values of the parameters that are not on either axis.
    base_speed: f64,
    base_power: f64,
    base_passes: u32,
    base_interval: f64,
    /// How speeds are shown (the selected machine's units); set by the app each frame.
    pub speed: crate::units::Speed,
    /// The machine's fastest speed (mm/s) when it reports one; speeds stop there.
    pub max_speed: Option<f64>,
    preview: Option<MaterialTestPreview>,
    prompt: Option<TestNamePrompt>,
    note: Option<String>,
}

impl Default for MaterialTest {
    fn default() -> Self {
        Self {
            tab: TestTab::Cut,
            cut_axes: [TestAxis::new(AxisKind::Speed), TestAxis::new(AxisKind::Power)],
            engrave_axes: [TestAxis::new(AxisKind::Speed), TestAxis::new(AxisKind::Power)],
            engrave_mode: EngraveMode::ScanLine,
            outline: OutlineMode::None,
            outline_power: 100.0,
            outline_speed: 10.0,
            outline_passes: 1,
            shape: TestShape::Square,
            cell: 10.0,
            gap: 2.0,
            origin_x: 10.0,
            origin_y: 10.0,
            labels: true,
            mark_power: 15.0,
            mark_speed: 200.0,
            heading: true,
            heading_text: "Material test".into(),
            base_speed: 200.0,
            base_power: 50.0,
            base_passes: 1,
            base_interval: 0.1,
            speed: Default::default(),
            max_speed: None,
            preview: None,
            prompt: None,
            note: None,
        }
    }
}

fn rotated_label_paths(fonts: &FontLibrary, text: &str, centre: Point, size: f64, angle: f64) -> Vec<JobPath> {
    let family = fonts.default_family();
    let Some(outline) = fonts.outline(text, &family, size, false, false, &er_doc::TextStyle::default()) else { return Vec::new() };
    let placed = er_geom::Affine::translate(centre.to_vec2()) * er_geom::Affine::rotate(angle) * outline;
    er_geom::flatten(&placed, 0.02)
        .into_iter()
        .map(|mut line| {
            if line.closed {
                line.points.push(line.points[0]);
            }
            JobPath::burn(line.points)
        })
        .collect()
}

/// A deterministic grayscale test picture for the Image mode: a diagonal tone ramp over soft
/// rings, so dithering, contrast and line interval all show up in the cells.
fn test_image_data() -> std::sync::Arc<str> {
    static DATA: std::sync::OnceLock<std::sync::Arc<str>> = std::sync::OnceLock::new();
    DATA.get_or_init(|| {
        use base64::Engine as _;
        const N: u32 = 96;
        let img = image::GrayImage::from_fn(N, N, |x, y| {
            let fx = x as f32 / (N - 1) as f32;
            let fy = y as f32 / (N - 1) as f32;
            let ramp = 0.15 + 0.75 * (0.65 * fx + 0.35 * fy);
            let rings = 0.5 + 0.5 * (((fx - 0.5).powi(2) + (fy - 0.5).powi(2)).sqrt() * 38.0).sin();
            let v = (ramp * (0.72 + 0.28 * rings)).clamp(0.0, 1.0);
            image::Luma([(v * 255.0).round() as u8])
        });
        let mut png = Vec::new();
        let mut out = std::io::Cursor::new(&mut png);
        img.write_to(&mut out, image::ImageFormat::Png).expect("in-memory PNG encode");
        std::sync::Arc::from(base64::engine::general_purpose::STANDARD.encode(&png))
    })
    .clone()
}

fn font_signature(fonts: &FontLibrary) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    fonts.default_family().hash(&mut h);
    h.finish()
}

fn axis_value_editor(ui: &mut egui::Ui, kind: AxisKind, value: &mut f64, max_speed: f64, speed: crate::units::Speed) -> egui::Response {
    match kind {
        AxisKind::Speed => ui.add(speed.edit(value, 0.1..=max_speed.max(0.1))),
        AxisKind::Power => ui.add(egui::DragValue::new(value).range(0.0..=100.0).speed(0.5).suffix(" %")),
        AxisKind::Passes => {
            if (*value - value.round()).abs() > 1e-9 {
                *value = value.round();
            }
            ui.add(egui::DragValue::new(value).range(1.0..=100.0).speed(1.0).fixed_decimals(0))
        }
        AxisKind::Interval => ui.add(egui::DragValue::new(value).range(0.01..=2.0).speed(0.005).suffix(" mm")),
    }
}

impl MaterialTest {
    /// Opens the window on the last used tab and the last selected Cut Test and Engrave Test.
    pub fn open(library: &MaterialTestLibrary) -> Self {
        let mut test = Self::default();
        test.tab = library.tab;
        test.apply_selected(library);
        test
    }

    fn max_speed(&self) -> f64 {
        self.max_speed.unwrap_or(2000.0).max(0.1)
    }

    fn cut_settings(&self) -> CutTestSettings {
        CutTestSettings {
            axes: self.cut_axes,
            outline: self.outline,
            outline_power: self.outline_power,
            outline_speed: self.outline_speed,
            outline_passes: self.outline_passes,
            shape: self.shape,
            cell: self.cell,
            gap: self.gap,
            origin_x: self.origin_x,
            origin_y: self.origin_y,
            labels: self.labels,
            mark_power: self.mark_power,
            mark_speed: self.mark_speed,
            heading: self.heading,
            heading_text: self.heading_text.clone(),
            base_speed: self.base_speed,
            base_power: self.base_power,
            base_passes: self.base_passes,
        }
    }

    fn engrave_settings(&self) -> EngraveTestSettings {
        EngraveTestSettings {
            axes: self.engrave_axes,
            mode: self.engrave_mode,
            outline: self.outline,
            outline_power: self.outline_power,
            outline_speed: self.outline_speed,
            outline_passes: self.outline_passes,
            shape: self.shape,
            cell: self.cell,
            gap: self.gap,
            origin_x: self.origin_x,
            origin_y: self.origin_y,
            labels: self.labels,
            mark_power: self.mark_power,
            mark_speed: self.mark_speed,
            heading: self.heading,
            heading_text: self.heading_text.clone(),
            base_speed: self.base_speed,
            base_power: self.base_power,
            base_passes: self.base_passes,
            base_interval: self.base_interval,
        }
    }

    fn apply_cut(&mut self, s: &CutTestSettings) {
        self.cut_axes = s.axes;
        self.outline = s.outline;
        self.outline_power = s.outline_power;
        self.outline_speed = s.outline_speed;
        self.outline_passes = s.outline_passes;
        self.shape = s.shape;
        self.cell = s.cell;
        self.gap = s.gap;
        self.origin_x = s.origin_x;
        self.origin_y = s.origin_y;
        self.labels = s.labels;
        self.mark_power = s.mark_power;
        self.mark_speed = s.mark_speed;
        self.heading = s.heading;
        self.heading_text = s.heading_text.clone();
        self.base_speed = s.base_speed;
        self.base_power = s.base_power;
        self.base_passes = s.base_passes;
    }

    fn apply_engrave(&mut self, s: &EngraveTestSettings) {
        self.engrave_axes = s.axes;
        self.engrave_mode = s.mode;
        self.outline = s.outline;
        self.outline_power = s.outline_power;
        self.outline_speed = s.outline_speed;
        self.outline_passes = s.outline_passes;
        self.shape = s.shape;
        self.cell = s.cell;
        self.gap = s.gap;
        self.origin_x = s.origin_x;
        self.origin_y = s.origin_y;
        self.labels = s.labels;
        self.mark_power = s.mark_power;
        self.mark_speed = s.mark_speed;
        self.heading = s.heading;
        self.heading_text = s.heading_text.clone();
        self.base_speed = s.base_speed;
        self.base_power = s.base_power;
        self.base_passes = s.base_passes;
        self.base_interval = s.base_interval;
    }

    fn apply_selected(&mut self, library: &MaterialTestLibrary) {
        match self.tab {
            TestTab::Cut => {
                if let Some(preset) = library.cut.get(library.selected(TestTab::Cut)) {
                    let settings = preset.settings.clone();
                    self.apply_cut(&settings);
                }
            }
            TestTab::Engrave => {
                if let Some(preset) = library.engrave.get(library.selected(TestTab::Engrave)) {
                    let settings = preset.settings.clone();
                    self.apply_engrave(&settings);
                }
            }
        }
        self.preview = None;
    }

    /// Copies the current tab's edits into the selected saved test.
    fn sync_active(&mut self, library: &mut MaterialTestLibrary) {
        library.tab = self.tab;
        match self.tab {
            TestTab::Cut => {
                let i = library.selected(TestTab::Cut);
                if let Some(preset) = library.cut.get_mut(i) {
                    preset.settings = self.cut_settings();
                }
            }
            TestTab::Engrave => {
                let i = library.selected(TestTab::Engrave);
                if let Some(preset) = library.engrave.get_mut(i) {
                    preset.settings = self.engrave_settings();
                }
            }
        }
    }

    fn axes(&self) -> (&TestAxis, &TestAxis) {
        match self.tab {
            TestTab::Cut => (&self.cut_axes[0], &self.cut_axes[1]),
            TestTab::Engrave => (&self.engrave_axes[0], &self.engrave_axes[1]),
        }
    }

    fn signature(&self) -> u64 {
        use std::hash::{Hash as _, Hasher as _};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.tab as u8).hash(&mut h);
        for axis in self.cut_axes.iter().chain(self.engrave_axes.iter()) {
            (axis.kind as u8).hash(&mut h);
            axis.from.to_bits().hash(&mut h);
            axis.to.to_bits().hash(&mut h);
            axis.count.hash(&mut h);
        }
        (self.engrave_mode as u8).hash(&mut h);
        (self.outline as u8).hash(&mut h);
        self.outline_power.to_bits().hash(&mut h);
        self.outline_speed.to_bits().hash(&mut h);
        self.outline_passes.hash(&mut h);
        (self.shape as u8).hash(&mut h);
        self.cell.to_bits().hash(&mut h);
        self.gap.to_bits().hash(&mut h);
        self.origin_x.to_bits().hash(&mut h);
        self.origin_y.to_bits().hash(&mut h);
        self.labels.hash(&mut h);
        self.mark_power.to_bits().hash(&mut h);
        self.mark_speed.to_bits().hash(&mut h);
        self.heading.hash(&mut h);
        self.heading_text.hash(&mut h);
        self.base_speed.to_bits().hash(&mut h);
        self.base_power.to_bits().hash(&mut h);
        self.base_passes.hash(&mut h);
        self.base_interval.to_bits().hash(&mut h);
        (self.speed.units as u8).hash(&mut h);
        (self.speed.per as u8).hash(&mut h);
        self.speed.depth.hash(&mut h);
        self.max_speed.map(f64::to_bits).hash(&mut h);
        h.finish()
    }

    pub fn job(&self, fonts: &FontLibrary) -> Job {
        let max = self.max_speed();
        let (h_axis, v_axis) = self.axes();
        let cols = h_axis.count.clamp(1, 20);
        let rows = v_axis.count.clamp(1, 20);
        let cell = self.cell.clamp(2.0, 100.0);
        let gap = self.gap.clamp(0.0, 50.0);
        let heading_text = self.heading_text.trim();
        let heading_space = if self.heading && !heading_text.is_empty() { 9.0 } else { 0.0 };
        let col_labels: Vec<String> = (0..cols).map(|c| format_axis_value(h_axis.kind, h_axis.value(c, max), self.speed)).collect();
        let row_labels: Vec<String> = (0..rows).map(|r| format_axis_value(v_axis.kind, v_axis.value(r, max), self.speed)).collect();
        let max_chars = row_labels.iter().map(|s| s.chars().count()).max().unwrap_or(0).max(3);
        let value_margin = if self.labels { (max_chars as f64 * 1.45 + 3.0).max(10.0) } else { 0.0 };
        let axis_margin = if self.labels { 5.0 } else { 0.0 };
        let top_labels = if self.labels { 9.5 } else { 0.0 };
        let x0 = self.origin_x + axis_margin + value_margin;
        let y0 = self.origin_y + heading_space + top_labels;
        let grid_w = cols as f64 * cell + cols.saturating_sub(1) as f64 * gap;
        let grid_h = rows as f64 * cell + rows.saturating_sub(1) as f64 * gap;

        let mut job = Job::default();
        let mut marks: Vec<JobPath> = Vec::new();
        let mut cut_outline_paths: Vec<JobPath> = Vec::new();
        let test_image = if self.tab == TestTab::Engrave && self.engrave_mode == EngraveMode::Image { Some(test_image_data()) } else { None };
        let mut cell_index = 0usize;
        for r in 0..rows {
            for c in 0..cols {
                let hv = h_axis.value(c, max);
                let vv = v_axis.value(r, max);
                let mut speed = self.base_speed.clamp(0.1, max);
                let mut power = self.base_power.clamp(0.0, 100.0);
                let mut passes = self.base_passes.clamp(1, 100);
                let mut interval = self.base_interval.clamp(0.01, 2.0);
                for (kind, value) in [(h_axis.kind, hv), (v_axis.kind, vv)] {
                    match kind {
                        AxisKind::Speed => speed = value.clamp(0.1, max),
                        AxisKind::Power => power = value.clamp(0.0, 100.0),
                        AxisKind::Passes => passes = value.round().clamp(1.0, 100.0) as u32,
                        AxisKind::Interval => interval = value.clamp(0.01, 2.0),
                    }
                }
                let cx = x0 + c as f64 * (cell + gap) + cell / 2.0;
                let cy = y0 + r as f64 * (cell + gap) + cell / 2.0;
                let local = self.shape.path(cell);
                let shape = er_doc::Shape {
                    id: 0,
                    kind: er_doc::ShapeKind::Path(local.clone()),
                    transform: er_geom::Affine::translate((cx, cy)),
                    layer: 0,
                    locked: false,
                    group: None,
                    group_history: Vec::new(),
                    effects: Vec::new(),
                    cut: None,
                    registration: None,
                };
                let index = cell_index % er_doc::CUT_LAYER_COUNT;
                let name = format!(
                    "{} {} / {} {}",
                    h_axis.kind.label(),
                    format_axis_value(h_axis.kind, hv, self.speed),
                    v_axis.kind.label(),
                    format_axis_value(v_axis.kind, vv, self.speed)
                );
                let mut settings = Layer::new(index);
                settings.name = name;
                settings.speed = speed;
                settings.min_power = power;
                settings.max_power = power;
                settings.passes = passes;
                settings.interval = interval;
                let paths = if self.tab == TestTab::Cut {
                    settings.mode = LayerMode::Line;
                    let mut outline = Vec::new();
                    for line in er_geom::flatten(&shape.world_path(), 0.02) {
                        if line.points.len() < 2 {
                            continue;
                        }
                        let mut pts = line.points;
                        if line.closed && pts.first() != pts.last() {
                            pts.push(pts[0]);
                        }
                        outline.push(JobPath::burn(pts));
                    }
                    outline
                } else {
                    let burned = match self.engrave_mode {
                        EngraveMode::ScanLine => {
                            settings.mode = LayerMode::Fill;
                            settings.offset_fill = false;
                            er_job::fill_paths(&[&shape], &settings)
                        }
                        EngraveMode::Contour => {
                            settings.mode = LayerMode::Fill;
                            settings.offset_fill = true;
                            er_job::fill_paths(&[&shape], &settings)
                        }
                        EngraveMode::Image => {
                            settings.mode = LayerMode::Image;
                            let image_shape = er_doc::Shape {
                                id: 0,
                                kind: er_doc::ShapeKind::Image {
                                    data: test_image.clone().unwrap_or_default(),
                                    width: cell,
                                    height: cell,
                                    adjust: er_doc::ImageAdjust::default(),
                                    clip: Some(local),
                                },
                                transform: shape.transform,
                                layer: 0,
                                locked: false,
                                group: None,
                                group_history: Vec::new(),
                                effects: Vec::new(),
                                cut: None,
                                registration: None,
                            };
                            er_job::image_paths(&image_shape, &settings).unwrap_or_default()
                        }
                    };
                    burned
                };
                let passes = passes.max(1) as usize;
                let paths: Vec<JobPath> = (0..passes).flat_map(|_| paths.iter().cloned()).collect();
                if !paths.is_empty() {
                    job.layers.push(JobLayer { index, settings, paths });
                }
                cell_index += 1;
            }
        }

        if self.labels {
            let h_title = format!("{} →", h_axis.kind.title(self.speed));
            marks.extend(label_paths(fonts, &h_title, Point::new(x0 + grid_w / 2.0, self.origin_y + heading_space + 2.0), 2.5));
            for (c, text) in col_labels.iter().enumerate() {
                let cx = x0 + c as f64 * (cell + gap) + cell / 2.0;
                marks.extend(label_paths(fonts, text, Point::new(cx, self.origin_y + heading_space + 6.7), 2.5));
            }
            for (r, text) in row_labels.iter().enumerate() {
                let cy = y0 + r as f64 * (cell + gap) + cell / 2.0;
                marks.extend(label_paths(fonts, text, Point::new(self.origin_x + axis_margin + value_margin / 2.0, cy), 2.5));
            }
            marks.extend(rotated_label_paths(fonts, &v_axis.kind.title(self.speed), Point::new(self.origin_x + 2.0, y0 + grid_h / 2.0), 2.5, -std::f64::consts::FRAC_PI_2));
        }
        if self.heading && !heading_text.is_empty() {
            marks.extend(label_paths(fonts, heading_text, Point::new(x0 + grid_w / 2.0, self.origin_y + heading_space / 2.0), 5.0));
        }
        if self.outline != OutlineMode::None {
            // One border around the whole test: cells, heading, labels and axes.
            let mut min = Point::new(f64::INFINITY, f64::INFINITY);
            let mut max = Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
            for p in job.layers.iter().flat_map(|l| l.paths.iter()).flat_map(|p| p.points.iter()).chain(marks.iter().flat_map(|p| p.points.iter())) {
                min.x = min.x.min(p.x);
                min.y = min.y.min(p.y);
                max.x = max.x.max(p.x);
                max.y = max.y.max(p.y);
            }
            if min.x.is_finite() {
                let m = 3.0;
                let (a, b) = (Point::new(min.x - m, min.y - m), Point::new(max.x + m, max.y + m));
                let border = vec![JobPath::burn(vec![a, Point::new(b.x, a.y), b, Point::new(a.x, b.y), a])];
                match self.outline {
                    OutlineMode::None => {}
                    OutlineMode::Mark => marks.extend(border),
                    OutlineMode::Cut => cut_outline_paths.extend(border),
                }
            }
        }
        if !marks.is_empty() {
            let mut settings = Layer::new(0);
            settings.name = "Text & marks".into();
            settings.mode = LayerMode::Line;
            settings.speed = self.mark_speed.clamp(0.1, max);
            settings.min_power = self.mark_power.clamp(0.0, 100.0);
            settings.max_power = settings.min_power;
            job.layers.push(JobLayer { index: 0, settings, paths: marks });
        }
        if !cut_outline_paths.is_empty() {
            let passes = self.outline_passes.clamp(1, 100);
            let mut settings = Layer::new(0);
            settings.name = "Border cut".into();
            settings.mode = LayerMode::Line;
            settings.speed = self.outline_speed.clamp(0.1, max);
            settings.min_power = self.outline_power.clamp(0.0, 100.0);
            settings.max_power = settings.min_power;
            settings.passes = passes;
            let paths: Vec<JobPath> = (0..passes as usize).flat_map(|_| cut_outline_paths.iter().cloned()).collect();
            job.layers.push(JobLayer { index: 0, settings, paths });
        }
        job
    }

    fn axis_ui(&mut self, ui: &mut egui::Ui, pos: usize, horizontal: bool, allowed: &[AxisKind], max: f64) {
        let tab = self.tab;
        let speed = self.speed;
        let axes = match tab {
            TestTab::Cut => &mut self.cut_axes,
            TestTab::Engrave => &mut self.engrave_axes,
        };
        let axis = &mut axes[pos];
        if axis.kind == AxisKind::Speed {
            axis.from = axis.from.clamp(0.1, max);
            axis.to = axis.to.clamp(0.1, max);
        }
        ui.horizontal(|ui| {
            ui.strong(if horizontal { "Horizontal (columns)" } else { "Vertical (rows)" });
            ui.label("Parameter");
            let old_kind = axis.kind;
            egui::ComboBox::from_id_salt(("mt-axis-kind", tab as u8, pos)).selected_text(old_kind.label()).width(90.0).show_ui(ui, |ui| {
                for &kind in allowed {
                    ui.selectable_value(&mut axis.kind, kind, kind.label());
                }
            });
            let new_kind = axis.kind;
            if new_kind != old_kind {
                let count = axis.count;
                let mut next = TestAxis::new(new_kind);
                next.count = count;
                *axis = next;
            }
            ui.label("Count");
            ui.add(egui::DragValue::new(&mut axis.count).range(1..=12).suffix(if horizontal { " columns" } else { " rows" }));
        });
        ui.horizontal(|ui| {
            ui.label("from");
            axis_value_editor(ui, axis.kind, &mut axis.from, max, speed);
            ui.label("to");
            axis_value_editor(ui, axis.kind, &mut axis.to, max, speed);
            ui.weak(format!(
                "→ {}",
                format_axis_value(axis.kind, axis.value(axis.count.saturating_sub(1), max), speed)
            ));
        });
    }

    fn preset_bar_ui(&mut self, ui: &mut egui::Ui, library: &mut MaterialTestLibrary) {
        library.normalize();
        let tab = self.tab;
        let names = library.names(tab);
        let current = library.selected(tab);
        let mut chosen = current;
        ui.horizontal_wrapped(|ui| {
            ui.label("Test");
            egui::ComboBox::from_id_salt(("mt-preset", tab as u8))
                .selected_text(names.get(current).cloned().unwrap_or_else(|| "Default".into()))
                .width(180.0)
                .show_ui(ui, |ui| {
                    for (i, name) in names.iter().enumerate() {
                        ui.selectable_value(&mut chosen, i, name);
                    }
                });
            if chosen != current {
                self.sync_active(library);
                library.set_selected(tab, chosen);
                self.apply_selected(library);
                self.note = None;
            }
            if ui.button("Save as…").tip("Save the current settings as a new test").clicked() {
                let current_name = library.selected_name(tab);
                let suggested = if current_name.eq_ignore_ascii_case("Default") { String::new() } else { format!("{current_name} copy") };
                self.prompt = Some(TestNamePrompt::SaveAs { tab, text: suggested, error: None });
            }
            let is_default = library.selected(tab) == 0;
            if ui.add_enabled(!is_default, egui::Button::new("Rename…")).tip("Rename the selected test").clicked() {
                let name = library.selected_name(tab);
                self.prompt = Some(TestNamePrompt::Rename { tab, index: library.selected(tab), text: name, error: None });
            }
            if ui.add_enabled(!is_default, egui::Button::new("Delete")).tip("Delete the selected test").clicked() {
                let name = library.selected_name(tab);
                let kind = if tab == TestTab::Cut { "Cut" } else { "Engrave" };
                let confirm = rfd::MessageDialog::new()
                    .set_title("Delete material test")
                    .set_description(format!("Delete the {kind} test \"{name}\"?"))
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .show()
                    == rfd::MessageDialogResult::Yes;
                if confirm {
                    self.sync_active(library);
                    let i = library.selected(tab);
                    match tab {
                        TestTab::Cut => {
                            if i > 0 && i < library.cut.len() {
                                library.cut.remove(i);
                            }
                        }
                        TestTab::Engrave => {
                            if i > 0 && i < library.engrave.len() {
                                library.engrave.remove(i);
                            }
                        }
                    }
                    library.set_selected(tab, i);
                    self.apply_selected(library);
                    self.note = Some(format!("Deleted \"{name}\""));
                }
            }
            if ui.button("Export…").tip("Export the selected test to a JSON file").clicked() {
                self.export_one(library);
            }
            if ui.button("Export all…").tip("Export every Cut and Engrave test to a JSON file").clicked() {
                self.export_all(library);
            }
            if ui.button("Import…").tip("Import one saved test or an exported collection").clicked() {
                self.import_tests(library);
            }
        });
        if let Some(note) = &self.note {
            ui.weak(note);
        }
    }

    fn write_test_file(&mut self, file: &MaterialTestFile, default_name: &str, what: &str) {
        let Some(path) = rfd::FileDialog::new().set_file_name(default_name).add_filter("EtchRay material tests", &["json"]).save_file() else {
            return;
        };
        let result = serde_json::to_string_pretty(file)
            .map_err(|e| e.to_string())
            .and_then(|text| std::fs::write(&path, text).map_err(|e| e.to_string()));
        self.note = Some(match result {
            Ok(()) => format!("Exported {what} to {}", path.display()),
            Err(e) => format!("Could not export: {e}"),
        });
    }

    fn export_one(&mut self, library: &mut MaterialTestLibrary) {
        self.sync_active(library);
        let tab = self.tab;
        let i = library.selected(tab);
        let name = library.selected_name(tab);
        let file = match tab {
            TestTab::Cut => MaterialTestFile {
                version: material_test_file_version(),
                cut: library.cut.get(i).cloned().into_iter().collect(),
                engrave: Vec::new(),
            },
            TestTab::Engrave => MaterialTestFile {
                version: material_test_file_version(),
                cut: Vec::new(),
                engrave: library.engrave.get(i).cloned().into_iter().collect(),
            },
        };
        let file_name = safe_test_file_name(&name, tab);
        self.write_test_file(&file, &file_name, &format!("{} test \"{}\"", if tab == TestTab::Cut { "Cut" } else { "Engrave" }, name));
    }

    fn export_all(&mut self, library: &mut MaterialTestLibrary) {
        self.sync_active(library);
        let file = MaterialTestFile { version: material_test_file_version(), cut: library.cut.clone(), engrave: library.engrave.clone() };
        self.write_test_file(&file, "etchray-material-tests.json", "all material tests");
    }

    fn import_tests(&mut self, library: &mut MaterialTestLibrary) {
        self.sync_active(library);
        let Some(path) = rfd::FileDialog::new().add_filter("EtchRay material tests", &["json"]).pick_file() else { return };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                self.note = Some(format!("Could not read {}: {e}", path.display()));
                return;
            }
        };
        let file = match serde_json::from_str::<MaterialTestFile>(&text) {
            Ok(file) => file,
            Err(e) => {
                self.note = Some(format!("Could not import {}: {e}", path.display()));
                return;
            }
        };
        let (added, merged_default) = merge_tests(library, file);
        self.apply_selected(library);
        self.note = Some(if merged_default && added == 0 {
            format!("Imported Default settings from {}", path.display())
        } else if merged_default {
            format!("Imported {added} test(s) and merged Default from {}", path.display())
        } else {
            format!("Imported {added} test(s) from {}", path.display())
        });
    }

    fn prompt_ui(&mut self, ctx: &egui::Context, library: &mut MaterialTestLibrary) {
        let Some(mut prompt) = self.prompt.take() else { return };
        let tab = match &prompt {
            TestNamePrompt::SaveAs { tab, .. } | TestNamePrompt::Rename { tab, .. } => *tab,
        };
        let kind = if tab == TestTab::Cut { "Cut" } else { "Engrave" };
        let title = match &prompt {
            TestNamePrompt::SaveAs { .. } => format!("Save {kind} test"),
            TestNamePrompt::Rename { .. } => format!("Rename {kind} test"),
        };
        let ok_label = match &prompt {
            TestNamePrompt::SaveAs { .. } => "Save",
            TestNamePrompt::Rename { .. } => "Rename",
        };
        let mut open = true;
        let mut ok = false;
        let mut cancel = false;
        centered(ctx, title).id(egui::Id::unique("material-test-name")).open(&mut open).resizable(false).show(ctx, |ui| {
            let (text, error) = match &mut prompt {
                TestNamePrompt::SaveAs { text, error, .. } | TestNamePrompt::Rename { text, error, .. } => (text, error),
            };
            ui.label("Name");
            let response = ui.add(egui::TextEdit::singleline(text).desired_width(260.0));
            if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                ok = true;
            }
            if let Some(e) = error.as_ref() {
                ui.colored_label(Color32::from_rgb(200, 60, 40), e);
            }
            ui.horizontal(|ui| {
                if ui.button(ok_label).clicked() {
                    ok = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if !open || cancel {
            return;
        }
        if !ok {
            self.prompt = Some(prompt);
            return;
        }
        let name = match &mut prompt {
            TestNamePrompt::SaveAs { text, .. } | TestNamePrompt::Rename { text, .. } => text.trim().to_string(),
        };
        let rename_index = match &prompt {
            TestNamePrompt::Rename { index, .. } => Some(*index),
            TestNamePrompt::SaveAs { .. } => None,
        };
        if name.is_empty() {
            let (TestNamePrompt::SaveAs { error, .. } | TestNamePrompt::Rename { error, .. }) = &mut prompt;
            *error = Some("Give the test a name.".into());
            self.prompt = Some(prompt);
            return;
        }
        let names = library.names(tab);
        if names.iter().enumerate().any(|(i, n)| Some(i) != rename_index && n.eq_ignore_ascii_case(&name)) {
            let (TestNamePrompt::SaveAs { error, .. } | TestNamePrompt::Rename { error, .. }) = &mut prompt;
            *error = Some(format!("A test called \"{name}\" already exists."));
            self.prompt = Some(prompt);
            return;
        }
        match prompt {
            TestNamePrompt::SaveAs { .. } => {
                match tab {
                    TestTab::Cut => {
                        library.cut.push(TestPreset { name: name.clone(), settings: self.cut_settings() });
                        library.cut_selected = library.cut.len() - 1;
                    }
                    TestTab::Engrave => {
                        library.engrave.push(TestPreset { name: name.clone(), settings: self.engrave_settings() });
                        library.engrave_selected = library.engrave.len() - 1;
                    }
                }
                self.note = Some(format!("Saved {kind} test \"{name}\""));
            }
            TestNamePrompt::Rename { index, .. } => {
                match tab {
                    TestTab::Cut => {
                        if let Some(preset) = library.cut.get_mut(index) {
                            preset.name = name.clone();
                        }
                    }
                    TestTab::Engrave => {
                        if let Some(preset) = library.engrave.get_mut(index) {
                            preset.name = name.clone();
                        }
                    }
                }
                self.note = Some(format!("Renamed {kind} test to \"{name}\""));
            }
        }
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        let max = self.max_speed();
        let speed = self.speed;
        self.base_speed = self.base_speed.clamp(0.1, max);
        self.mark_speed = self.mark_speed.clamp(0.1, max);
        self.outline_speed = self.outline_speed.clamp(0.1, max);

        ui.strong("Shape and layout");
        egui::Grid::new("mt-layout").num_columns(4).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("Shape");
            egui::ComboBox::from_id_salt("mt-shape").selected_text(self.shape.label()).width(110.0).show_ui(ui, |ui| {
                for shape in TestShape::ALL {
                    ui.selectable_value(&mut self.shape, shape, shape.label());
                }
            });
            ui.label("Size");
            ui.add(egui::DragValue::new(&mut self.cell).range(2.0..=60.0).speed(0.5).suffix(" mm"));
            ui.end_row();
            ui.label("Gap");
            ui.add(egui::DragValue::new(&mut self.gap).range(0.0..=30.0).speed(0.2).suffix(" mm"));
            ui.label("Position X / Y");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut self.origin_x).speed(0.5).prefix("X ").suffix(" mm"));
                ui.add(egui::DragValue::new(&mut self.origin_y).speed(0.5).prefix("Y ").suffix(" mm"));
            });
            ui.end_row();
        });
        if self.tab == TestTab::Engrave {
            ui.horizontal(|ui| {
                ui.strong("Engrave");
                for mode in EngraveMode::ALL {
                    ui.selectable_value(&mut self.engrave_mode, mode, mode.label());
                }
            });
            ui.weak(self.engrave_mode.hint());
        } else {
            ui.weak("Cut Test cuts each shape out using the cell's settings (Line recipe).");
        }

        ui.separator();
        ui.strong("Horizontal and vertical sweep");
        let allowed: Vec<AxisKind> = AxisKind::ALL.into_iter().filter(|k| k.allowed(self.tab)).collect();
        self.axis_ui(ui, 0, true, &allowed, max);
        self.axis_ui(ui, 1, false, &allowed, max);
        let used = [self.axes().0.kind, self.axes().1.kind];
        let relevant: &[AxisKind] = match self.tab {
            TestTab::Cut => &[AxisKind::Speed, AxisKind::Power, AxisKind::Passes],
            TestTab::Engrave => &AxisKind::ALL,
        };
        let fixed: Vec<AxisKind> = relevant.iter().copied().filter(|k| !used.contains(k)).collect();
        if !fixed.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label("Fixed:");
                for kind in fixed {
                    match kind {
                        AxisKind::Speed => {
                            ui.label(speed.label());
                            ui.add(speed.edit(&mut self.base_speed, 0.1..=max));
                        }
                        AxisKind::Power => {
                            ui.label("Power");
                            ui.add(egui::DragValue::new(&mut self.base_power).range(0.0..=100.0).speed(0.5).suffix(" %"));
                        }
                        AxisKind::Passes => {
                            ui.label("Passes");
                            ui.add(egui::DragValue::new(&mut self.base_passes).range(1..=100));
                        }
                        AxisKind::Interval => {
                            ui.label("Interval");
                            ui.add(egui::DragValue::new(&mut self.base_interval).range(0.01..=2.0).speed(0.005).suffix(" mm"));
                        }
                    }
                }
            });
        }
        if self.max_speed.is_some() {
            ui.weak(format!("Speeds are limited to the machine's max rate ({}).", speed.format(max)));
        }

        ui.separator();
        ui.strong("Text & marks");
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.labels, "Labels & axes");
            ui.checkbox(&mut self.heading, "Heading");
            if self.heading {
                ui.add(egui::TextEdit::singleline(&mut self.heading_text).desired_width(170.0).hint_text("Material test"));
            }
        });
        ui.horizontal(|ui| {
            ui.label("Intensity");
            ui.add(egui::DragValue::new(&mut self.mark_power).range(0.0..=100.0).speed(0.5).suffix(" %"));
            ui.label("Speed");
            ui.add(speed.edit(&mut self.mark_speed, 0.1..=max));
        });
        ui.weak("Intensity and speed for the heading, labels, axis names and a marked border.");

        ui.separator();
        ui.strong("Add border");
        ui.horizontal(|ui| {
            for mode in OutlineMode::ALL {
                ui.selectable_value(&mut self.outline, mode, mode.label());
            }
        });
        match self.outline {
            OutlineMode::None => {
                ui.weak("No border around the test.");
            }
            OutlineMode::Mark => {
                ui.weak("Marks a border around the whole test with the text & marks intensity and speed above.");
            }
            OutlineMode::Cut => {
                ui.horizontal(|ui| {
                    ui.label("Intensity");
                    ui.add(egui::DragValue::new(&mut self.outline_power).range(0.0..=100.0).speed(0.5).suffix(" %"));
                    ui.label("Speed");
                    ui.add(speed.edit(&mut self.outline_speed, 0.1..=max));
                    ui.label("Passes");
                    ui.add(egui::DragValue::new(&mut self.outline_passes).range(1..=50));
                });
                ui.weak("Cuts a border out around the whole test.");
            }
        }
    }

    fn preview_ui(&mut self, ui: &mut egui::Ui, fonts: &FontLibrary, rapid_speed: f64) {
        let sig = self.signature() ^ font_signature(fonts);
        let stale = self
            .preview
            .as_ref()
            .is_none_or(|p| p.sig != sig || (p.rapid_speed - rapid_speed).abs() > 1e-9);
        if stale {
            let job = self.job(fonts);
            let stats = job.stats(Point::ORIGIN, rapid_speed);
            self.preview = Some(MaterialTestPreview { sig, rapid_speed, job, stats, texture: None });
        }
        let Some(preview) = self.preview.as_mut() else { return };
        ui.strong("Preview");
        ui.weak(format!(
            "Burn {:.0} mm · travel {:.0} mm · about {} · {} layer(s)",
            preview.stats.cut_mm,
            preview.stats.travel_mm,
            format_duration(preview.stats.seconds),
            preview.job.layers.len()
        ));
        let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_gray(248));
        painter.rect_stroke(rect, 0.0, Stroke::new(1.0, Color32::from_gray(200)), egui::StrokeKind::Inside);
        let Some((a, b)) = preview.job.bounds() else {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "Nothing to preview", egui::FontId::proportional(14.0), Color32::GRAY);
            return;
        };
        let content = er_geom::Rect::new(a.x - 2.0, a.y - 2.0, b.x + 2.0, b.y + 2.0);
        if preview.texture.is_none() {
            let k = (1200.0 / content.width().max(content.height()).max(1e-3)).clamp(0.2, 60.0);
            let moment = preview.job.moment(Point::ORIGIN, rapid_speed, 1.0);
            let pic = er_job::render::render_lines(&preview.job, content, k, &moment, false, Point::ORIGIN);
            let image = egui::ColorImage::from_rgb([pic.width, pic.height], &pic.rgb);
            let tex = ui.ctx().load_texture("material-test-preview", image, egui::TextureOptions::LINEAR);
            preview.texture = Some((content, tex));
        }
        let Some((area, tex)) = &preview.texture else { return };
        let avail = rect.shrink(10.0);
        let scale = (avail.width() / area.width() as f32).min(avail.height() / area.height() as f32).max(0.001);
        let centre = egui::vec2(((area.x0 + area.x1) / 2.0) as f32, ((area.y0 + area.y1) / 2.0) as f32);
        let origin = rect.center() - centre * scale;
        painter.image(
            tex.id(),
            screen_rect(*area, origin, scale),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }

    pub fn ui(
        &mut self,
        ctx: &egui::Context,
        connected: bool,
        fonts: &FontLibrary,
        rapid_speed: f64,
        library: &mut MaterialTestLibrary,
    ) -> Option<TestAction> {
        self.sync_active(library);
        let mut out = None;
        let mut open = true;
        centered(ctx, "Material Test")
            .id(egui::Id::unique("material-test-new"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([1120.0, 720.0])
            .show(ctx, |ui| {
                let old_tab = self.tab;
                ui.horizontal(|ui| {
                    for tab in TestTab::ALL {
                        ui.selectable_value(&mut self.tab, tab, tab.label());
                    }
                    ui.separator();
                    ui.weak(match self.tab {
                        TestTab::Cut => "Sweeps settings around a shape cut out with the Line recipe.",
                        TestTab::Engrave => "Sweeps settings around an engraved shape (Fill scan line, Fill contour or Image).",
                    });
                });
                if self.tab != old_tab {
                    self.apply_selected(library);
                }
                ui.separator();
                self.preset_bar_ui(ui, library);
                ui.separator();
                let body_h = (ctx.content_rect().height() - 235.0).clamp(300.0, 620.0);
                let settings_w = 460.0_f32.min((ui.available_width() * 0.48).max(360.0));
                let row_w = ui.available_width();
                ui.allocate_ui_with_layout(egui::vec2(row_w, body_h), egui::Layout::left_to_right(egui::Align::Min), |ui| {
                    ui.allocate_ui_with_layout(egui::vec2(settings_w, body_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_max_height(body_h);
                        egui::ScrollArea::vertical()
                            .id_salt("mt-settings")
                            .max_height(body_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_width(settings_w - 16.0);
                                self.settings_ui(ui);
                            });
                    });
                    ui.separator();
                    let preview_w = ui.available_width().max(260.0);
                    ui.allocate_ui_with_layout(egui::vec2(preview_w, body_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                        self.preview_ui(ui, fonts, rapid_speed);
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.add_enabled(connected, egui::Button::new("Frame")).tip("Trace the test pattern with the laser off").clicked() {
                        out = Some(TestAction::Frame);
                    }
                    if ui.add_enabled(connected, egui::Button::new("Start")).tip("Burn the test pattern").clicked() {
                        out = Some(TestAction::Start);
                    }
                    if !connected {
                        ui.weak("Connect to the laser to frame or start.");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            out = Some(TestAction::Close);
                        }
                    });
                });
            });
        if open {
            self.prompt_ui(ctx, library);
        } else {
            self.prompt = None;
            out = Some(TestAction::Close);
        }
        self.sync_active(library);
        out
    }
}

#[cfg(test)]
mod material_test_tests {
    use super::*;
    use std::collections::BTreeSet;

    fn fonts() -> FontLibrary {
        FontLibrary::empty()
    }

    fn quiet(tab: TestTab) -> MaterialTest {
        let mut t = MaterialTest::default();
        t.tab = tab;
        t.labels = false;
        t.heading = false;
        t
    }

    #[test]
    fn cut_test_sweeps_both_axes_and_keeps_labels() {
        let mut t = MaterialTest::default();
        t.heading = false;
        t.cut_axes = [TestAxis::new(AxisKind::Speed), TestAxis::new(AxisKind::Power)];
        t.cut_axes[0].count = 3;
        t.cut_axes[1].count = 2;
        let job = t.job(&fonts());
        // 3 × 2 cut cells plus one text & marks layer for the labels and axes.
        assert_eq!(job.layers.len(), 7);
        let cells: Vec<&JobLayer> = job.layers.iter().filter(|l| l.settings.name != "Text & marks").collect();
        assert_eq!(cells.len(), 6);
        assert!(cells.iter().all(|l| l.settings.mode == LayerMode::Line));
        let speeds: BTreeSet<i64> = cells.iter().map(|l| l.settings.speed.round() as i64).collect();
        let powers: BTreeSet<i64> = cells.iter().map(|l| l.settings.max_power.round() as i64).collect();
        assert_eq!(speeds.len(), 3);
        assert_eq!(powers.len(), 2);
        let marks = job.layers.last().unwrap();
        assert_eq!(marks.settings.name, "Text & marks");
        assert_eq!(marks.settings.mode, LayerMode::Line);
        assert_eq!(marks.settings.speed, t.mark_speed);
        assert_eq!(marks.settings.max_power, t.mark_power);
        assert!(!marks.paths.is_empty());
    }

    #[test]
    fn passes_and_interval_sweeps_reach_the_cells() {
        let mut t = quiet(TestTab::Engrave);
        t.engrave_mode = EngraveMode::ScanLine;
        t.shape = TestShape::Circle;
        t.engrave_axes = [TestAxis::new(AxisKind::Passes), TestAxis::new(AxisKind::Interval)];
        t.engrave_axes[0].from = 1.0;
        t.engrave_axes[0].to = 3.0;
        t.engrave_axes[0].count = 3;
        t.engrave_axes[1].count = 2;
        let job = t.job(&fonts());
        assert_eq!(job.layers.len(), 6);
        assert!(job.layers.iter().all(|l| l.settings.mode == LayerMode::Fill && !l.settings.offset_fill));
        let passes: BTreeSet<u32> = job.layers.iter().map(|l| l.settings.passes).collect();
        assert_eq!(passes, BTreeSet::from([1, 2, 3]));
        let intervals: BTreeSet<u64> = job.layers.iter().map(|l| l.settings.interval.to_bits()).collect();
        assert_eq!(intervals.len(), 2);
        for layer in &job.layers {
            assert_eq!(layer.paths.len() % layer.settings.passes as usize, 0, "paths are repeated for each pass");
        }
    }

    #[test]
    fn contour_mode_builds_closed_inward_rings() {
        let mut t = quiet(TestTab::Engrave);
        t.engrave_mode = EngraveMode::Contour;
        t.shape = TestShape::Square;
        t.cell = 8.0;
        t.base_interval = 0.5;
        t.engrave_axes[0].count = 1;
        t.engrave_axes[1].count = 1;
        let job = t.job(&fonts());
        assert_eq!(job.layers.len(), 1);
        let layer = &job.layers[0];
        assert_eq!(layer.settings.mode, LayerMode::Fill);
        assert!(layer.settings.offset_fill);
        assert!(!layer.paths.is_empty());
        assert!(layer.paths.iter().all(|p| p.points.first() == p.points.last()));
    }

    #[test]
    fn image_mode_builds_raster_paths_inside_each_cell() {
        let mut t = quiet(TestTab::Engrave);
        t.engrave_mode = EngraveMode::Image;
        t.shape = TestShape::Skull;
        t.cell = 8.0;
        t.base_interval = 0.2;
        t.engrave_axes[0].count = 1;
        t.engrave_axes[1].count = 1;
        let job = t.job(&fonts());
        assert_eq!(job.layers.len(), 1);
        let layer = &job.layers[0];
        assert_eq!(layer.settings.mode, LayerMode::Image);
        assert!(!layer.paths.is_empty());
        for path in &layer.paths {
            for p in &path.points {
                assert!(p.x >= t.origin_x - 1e-6 && p.x <= t.origin_x + 8.0 + 1e-6, "x out of cell: {p:?}");
                assert!(p.y >= t.origin_y - 1e-6 && p.y <= t.origin_y + 8.0 + 1e-6, "y out of cell: {p:?}");
            }
        }
    }

    #[test]
    fn border_can_be_marked_or_cut_out_around_the_whole_test() {
        let fonts = fonts();
        let mut t = quiet(TestTab::Engrave);
        t.engrave_mode = EngraveMode::ScanLine;
        t.engrave_axes[0].count = 2;
        t.engrave_axes[1].count = 2;
        t.outline = OutlineMode::Mark;
        let marked = t.job(&fonts);
        assert_eq!(marked.layers.len(), 5, "four filled cells plus the marked border");
        let marks = marked.layers.last().unwrap();
        assert_eq!(marks.settings.name, "Text & marks");
        assert_eq!(marks.settings.mode, LayerMode::Line);
        assert_eq!(marks.settings.max_power, t.mark_power);
        assert_eq!(marks.settings.speed, t.mark_speed);
        assert_eq!(marks.paths.len(), 1, "one border around the whole test, not one per shape");
        let border = &marks.paths[0];
        assert_eq!(border.points.len(), 5);
        assert_eq!(border.points.first(), border.points.last());
        // The border sits outside all four cells.
        let xs: Vec<f64> = border.points.iter().map(|p| p.x).collect();
        let ys: Vec<f64> = border.points.iter().map(|p| p.y).collect();
        assert!(xs.iter().cloned().fold(f64::INFINITY, f64::min) < t.origin_x);
        assert!(ys.iter().cloned().fold(f64::INFINITY, f64::min) < t.origin_y);
        assert!(xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max) > t.origin_x + 2.0 * t.cell + 2.0 * t.gap);

        t.outline = OutlineMode::Cut;
        t.outline_power = 90.0;
        t.outline_speed = 12.0;
        t.outline_passes = 3;
        let cut = t.job(&fonts);
        assert_eq!(cut.layers.len(), 5, "four filled cells plus the cut border");
        let border_cut = cut.layers.last().unwrap();
        assert_eq!(border_cut.settings.name, "Border cut");
        assert_eq!(border_cut.settings.mode, LayerMode::Line);
        assert_eq!(border_cut.settings.max_power, 90.0);
        assert_eq!(border_cut.settings.speed, 12.0);
        assert_eq!(border_cut.settings.passes, 3);
        assert_eq!(border_cut.paths.len(), 3, "one border repeated for three passes");

        // The Cut Test gets the same whole-test border.
        let mut cut_test = quiet(TestTab::Cut);
        cut_test.cut_axes[0].count = 2;
        cut_test.cut_axes[1].count = 2;
        cut_test.outline = OutlineMode::Cut;
        let cut_job = cut_test.job(&fonts);
        assert_eq!(cut_job.layers.last().unwrap().settings.name, "Border cut");
        assert_eq!(cut_job.layers.last().unwrap().paths.len(), 1);
    }

    #[test]
    fn signature_tracks_every_control() {
        let base = MaterialTest::default();
        let changes: Vec<MaterialTest> = vec![
            {
                let mut t = MaterialTest::default();
                t.tab = TestTab::Engrave;
                t
            },
            {
                let mut t = MaterialTest::default();
                t.shape = TestShape::Alien;
                t
            },
            {
                let mut t = MaterialTest::default();
                t.cell = 12.0;
                t
            },
            {
                let mut t = MaterialTest::default();
                t.engrave_mode = EngraveMode::Image;
                t
            },
            {
                let mut t = MaterialTest::default();
                t.outline = OutlineMode::Cut;
                t
            },
            {
                let mut t = MaterialTest::default();
                t.heading_text.push('!');
                t
            },
            {
                let mut t = MaterialTest::default();
                t.mark_power = 22.0;
                t
            },
            {
                let mut t = MaterialTest::default();
                t.mark_speed = 120.0;
                t
            },
            {
                let mut t = MaterialTest::default();
                t.cut_axes[0].to = 600.0;
                t
            },
            {
                let mut t = MaterialTest::default();
                t.speed.depth = true;
                t
            },
            {
                let mut t = MaterialTest::default();
                t.max_speed = Some(100.0);
                t
            },
        ];
        for changed in changes {
            assert_ne!(base.signature(), changed.signature());
        }
    }

    #[test]
    fn library_normalizes_defaults_and_selection() {
        let mut library = MaterialTestLibrary { cut: Vec::new(), engrave: Vec::new(), cut_selected: 9, engrave_selected: 4, tab: TestTab::Engrave };
        library.normalize();
        assert_eq!(library.cut.len(), 1);
        assert_eq!(library.engrave.len(), 1);
        assert_eq!(library.cut[0].name, "Default");
        assert_eq!(library.engrave[0].name, "Default");
        assert_eq!(library.cut_selected, 0);
        assert_eq!(library.engrave_selected, 0);

        library.cut.push(TestPreset { name: "MDF cut".into(), settings: CutTestSettings::default() });
        library.engrave.push(TestPreset { name: "MDF engrave".into(), settings: EngraveTestSettings::default() });
        library.cut_selected = 1;
        library.engrave_selected = 1;
        library.tab = TestTab::Engrave;
        let text = serde_json::to_string(&library).expect("serializes");
        let mut back: MaterialTestLibrary = serde_json::from_str(&text).expect("reads back");
        back.normalize();
        assert_eq!(back, library);
    }

    #[test]
    fn open_restores_last_tab_and_separate_cut_and_engrave_tests() {
        let mut library = MaterialTestLibrary::default();
        let mut cut = CutTestSettings { shape: TestShape::Heart, cell: 14.0, heading_text: "Cut".into(), ..CutTestSettings::default() };
        cut.axes[0].count = 4;
        library.cut.push(TestPreset { name: "Ply cut".into(), settings: cut });
        library.cut_selected = 1;
        let mut engrave = EngraveTestSettings { shape: TestShape::Alien, mode: EngraveMode::Contour, outline: OutlineMode::Cut, heading_text: "Engrave".into(), ..EngraveTestSettings::default() };
        engrave.axes[1].count = 3;
        library.engrave.push(TestPreset { name: "Ply engrave".into(), settings: engrave });
        library.engrave_selected = 1;
        library.tab = TestTab::Engrave;

        let test = MaterialTest::open(&library);
        assert_eq!(test.tab, TestTab::Engrave);
        assert_eq!(test.shape, TestShape::Alien);
        assert_eq!(test.engrave_mode, EngraveMode::Contour);
        assert_eq!(test.outline, OutlineMode::Cut);
        assert_eq!(test.engrave_axes[1].count, 3);
        // The Cut Test stays separate: its own selection is remembered for when that tab is opened.
        let mut cut_seen = MaterialTest::open(&library);
        cut_seen.tab = TestTab::Cut;
        cut_seen.apply_selected(&library);
        assert_eq!(cut_seen.shape, TestShape::Heart);
        assert_eq!(cut_seen.cell, 14.0);
        assert_eq!(cut_seen.cut_axes[0].count, 4);
        assert_eq!(cut_seen.engrave_mode, EngraveMode::Contour, "loading Cut does not change the Engrave settings");
    }

    #[test]
    fn saved_test_file_accepts_one_or_all_and_merges_names() {
        let mut library = MaterialTestLibrary::default();
        library.cut.push(TestPreset { name: "Mine".into(), settings: CutTestSettings::default() });

        // Export one Cut Test: only the cut array is filled.
        let one = MaterialTestFile {
            version: 1,
            cut: vec![TestPreset { name: "Mine".into(), settings: CutTestSettings { cell: 18.0, ..CutTestSettings::default() } }],
            engrave: Vec::new(),
        };
        let text = serde_json::to_string(&one).expect("serializes");
        let parsed: MaterialTestFile = serde_json::from_str(&text).expect("reads back");
        let (added, default_merged) = merge_tests(&mut library, parsed);
        assert_eq!((added, default_merged), (1, false));
        assert_eq!(library.cut.len(), 3);
        assert_eq!(library.cut[1].name, "Mine");
        assert_eq!(library.cut[2].name, "Mine (2)", "duplicate names get a number");
        assert_eq!(library.cut[2].settings.cell, 18.0);
        assert_eq!(library.engrave.len(), 1, "cut export leaves engrave tests alone");

        // Export all: both arrays, including Default.
        let all = MaterialTestFile {
            version: 1,
            cut: vec![TestPreset { name: "Default".into(), settings: CutTestSettings { cell: 12.0, ..CutTestSettings::default() } }],
            engrave: vec![
                TestPreset { name: "Default".into(), settings: EngraveTestSettings { outline: OutlineMode::Mark, ..EngraveTestSettings::default() } },
                TestPreset { name: "Leather".into(), settings: EngraveTestSettings { mode: EngraveMode::Image, ..EngraveTestSettings::default() } },
            ],
        };
        let text = serde_json::to_string(&all).expect("serializes");
        let parsed: MaterialTestFile = serde_json::from_str(&text).expect("reads back");
        let (added, default_merged) = merge_tests(&mut library, parsed);
        assert_eq!((added, default_merged), (1, true));
        assert_eq!(library.cut[0].name, "Default");
        assert_eq!(library.cut[0].settings.cell, 12.0);
        assert_eq!(library.engrave[0].settings.outline, OutlineMode::Mark);
        assert_eq!(library.engrave[1].name, "Leather");
        assert_eq!(library.engrave[1].settings.mode, EngraveMode::Image);
    }

    #[test]
    fn export_file_names_are_safe_and_test_specific() {
        assert_eq!(safe_test_file_name("Default", TestTab::Cut), "etchray-cut-default.json");
        assert_eq!(safe_test_file_name("My Engrave Test!", TestTab::Engrave), "etchray-engrave-my_engrave_test.json");
        assert_eq!(safe_test_file_name(" / ", TestTab::Cut), "etchray-cut-test.json");
    }
}

// --- Run in sections --------------------------------------------------------

/// What the sections window asks for, for section `k`.
pub enum SectionAction {
    Preview(usize),
    Frame(usize),
    Start(usize),
    Close,
}

/// Runs a design taller than the bed in bands, for machines the material can slide through.
pub struct SectionsDialog {
    /// The whole job, in design coordinates.
    pub job: Job,
    pub height: f64,
    /// Bed Y each section is moved to.
    pub bed_top: f64,
    pub marks: bool,
    /// Sections already sent, to tick them off.
    pub done: BTreeSet<usize>,
}

/// Arm length of the registration crosses.
const MARK: f64 = 3.0;

impl SectionsDialog {
    pub fn new(job: Job, bed_height: f64) -> Self {
        Self { job, height: (bed_height - 2.0 * MARK - 2.0).max(10.0), bed_top: MARK + 1.0, marks: true, done: BTreeSet::new() }
    }

    pub fn plan(&self) -> Option<er_job::Sections> {
        er_job::Sections::plan(&self.job, self.height)
    }

    /// Registration crosses on the boundary at design Y `y`, just left and right of the design.
    fn crosses(&self, y: f64) -> Vec<JobPath> {
        let Some((a, b)) = self.job.bounds() else { return Vec::new() };
        [(a.x - 2.0 * MARK).max(MARK), b.x + 2.0 * MARK]
            .into_iter()
            .flat_map(|x| {
                [
                    JobPath::burn(vec![Point::new(x - MARK, y), Point::new(x + MARK, y)]),
                    JobPath::burn(vec![Point::new(x, y - MARK), Point::new(x, y + MARK)]),
                ]
            })
            .collect()
    }

    /// Section `k`, moved to the top of the bed. With marks on, it also burns crosses on the boundary
    /// with the next section; after moving the material they show where that section starts.
    pub fn section(&self, k: usize) -> Job {
        let Some(plan) = self.plan() else { return Job::default() };
        let (y0, y1) = plan.band(k);
        let mut job = self.job.section(y0, y1, self.bed_top);
        if self.marks && plan.count > 1 {
            let mut paths = Vec::new();
            if k + 1 < plan.count {
                paths.extend(self.crosses(y1));
            }
            if k > 0 {
                // Re-burning the previous section's crosses on top of themselves: if the material
                // was lined up they land exactly on the old marks.
                paths.extend(self.crosses(y0));
            }
            let shift = er_geom::Vec2::new(0.0, self.bed_top - y0);
            for p in &mut paths {
                for q in &mut p.points {
                    *q += shift;
                }
            }
            let mut settings = Layer::new(0);
            settings.name = "Registration marks".into();
            settings.speed = 100.0;
            settings.min_power = 15.0;
            settings.max_power = 15.0;
            job.layers.push(JobLayer { index: 0, settings, paths });
        }
        job
    }

    pub fn ui(&mut self, ctx: &egui::Context, bed: (f64, f64), connected: bool) -> Option<SectionAction> {
        let mut out = None;
        centered(ctx, "Run in sections").collapsible(false).resizable(false).show(ctx, |ui| {
            ui.weak("For designs taller than the bed, on lasers with a pass-through slot or open bottom.\nEach section is moved to the top of the bed and run on its own; feed the material\nforward by the section height between runs.");
            let Some((a, b)) = self.job.bounds() else {
                ui.label("The design has nothing to burn.");
                if ui.button("Close").clicked() {
                    out = Some(SectionAction::Close);
                }
                return;
            };
            ui.label(format!("Design: {:.1} × {:.1} mm   Bed: {:.0} × {:.0} mm", b.x - a.x, b.y - a.y, bed.0, bed.1));
            if b.x - a.x > bed.0 + 1e-6 {
                ui.colored_label(ui.visuals().warn_fg_color, "The design is wider than the bed; sections only split it top to bottom.");
            }
            let max_height = (bed.1 - self.bed_top - if self.marks { MARK } else { 0.0 }).max(1.0);
            egui::Grid::new("sections").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label("Section height / feed");
                ui.add(egui::DragValue::new(&mut self.height).range(1.0..=max_height).speed(0.5).suffix(" mm"));
                ui.end_row();
                ui.label("Start below bed top");
                ui.add(egui::DragValue::new(&mut self.bed_top).range(0.0..=bed.1 / 2.0).speed(0.2).suffix(" mm"));
                ui.end_row();
                ui.checkbox(&mut self.marks, "Registration marks");
                ui.weak("crosses at each boundary, beside the design");
                ui.end_row();
            });
            self.height = self.height.clamp(1.0, max_height);
            ui.separator();
            let Some(plan) = self.plan() else { return };
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                egui::Grid::new("section-list").num_columns(5).spacing([8.0, 4.0]).striped(true).show(ui, |ui| {
                    for k in 0..plan.count {
                        let (y0, y1) = plan.band(k);
                        ui.label(if self.done.contains(&k) { format!("{} (sent)", k + 1) } else { format!("{}", k + 1) });
                        ui.label(format!("{:.1} – {:.1} mm", y0, y1.min(b.y))).tip("The part of the design in this section, measured down from the top of the bed");
                        if ui.button("Preview").clicked() {
                            out = Some(SectionAction::Preview(k));
                        }
                        if ui.add_enabled(connected, egui::Button::new("Frame")).clicked() {
                            out = Some(SectionAction::Frame(k));
                        }
                        if ui.add_enabled(connected, egui::Button::new("Start")).clicked() {
                            out = Some(SectionAction::Start(k));
                        }
                        ui.end_row();
                    }
                });
            });
            if self.marks && plan.count > 1 {
                ui.weak(format!(
                    "After each section, feed the material {:.1} mm so the crosses sit {:.1} mm below the top of the bed.\nFrame the next section to check before starting.",
                    plan.height, self.bed_top
                ));
            } else {
                ui.weak(format!("After each section, feed the material forward {:.1} mm.", plan.height));
            }
            ui.separator();
            if ui.button("Close").clicked() {
                out = Some(SectionAction::Close);
            }
        });
        out
    }
}

// --- Preview ----------------------------------------------------------------

pub enum PreviewAction {
    Frame,
    Start,
    Close,
}

/// Where the preview picture is looking: zoom relative to the fitted view (1 = the whole job),
/// and a pan offset in screen points.
#[derive(Clone, Copy, Debug)]
struct PreviewView {
    zoom: f32,
    pan: egui::Vec2,
}

impl Default for PreviewView {
    fn default() -> Self {
        Self { zoom: 1.0, pan: egui::Vec2::ZERO }
    }
}

/// Maps content (design mm) into the picture area: pixels per mm, and where mm (0, 0) lands on
/// screen. `margin` is the space the fitted view leaves around the content.
fn placement(content: er_geom::Rect, rect: egui::Rect, margin: f32, view: PreviewView) -> (f32, egui::Pos2) {
    let base = ((rect.width() - 2.0 * margin) / content.width() as f32)
        .min((rect.height() - 2.0 * margin) / content.height() as f32)
        .max(0.001);
    let scale = base * view.zoom.clamp(0.05, 40.0);
    let centre = egui::vec2(((content.x0 + content.x1) / 2.0) as f32, ((content.y0 + content.y1) / 2.0) as f32);
    (scale, rect.center() + view.pan - centre * scale)
}

/// The part of `content` the picture area is showing, in design mm.
fn visible_rect(rect: egui::Rect, origin: egui::Pos2, scale: f32, content: er_geom::Rect) -> er_geom::Rect {
    let k = scale.max(0.001) as f64;
    let (x0, y0, x1, y1) = ((rect.left() - origin.x) as f64 / k, (rect.top() - origin.y) as f64 / k, (rect.right() - origin.x) as f64 / k, (rect.bottom() - origin.y) as f64 / k);
    er_geom::Rect::new(x0.max(content.x0), y0.max(content.y0), x1.min(content.x1), y1.min(content.y1))
}

/// The screen rectangle for a design-space rectangle.
fn screen_rect(area: er_geom::Rect, origin: egui::Pos2, scale: f32) -> egui::Rect {
    egui::Rect::from_min_max(
        origin + egui::vec2(area.x0 as f32, area.y0 as f32) * scale,
        origin + egui::vec2(area.x1 as f32, area.y1 as f32) * scale,
    )
}

/// Rotary preview settings: the cylinder to draw and which way it is turned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotaryPreview {
    pub diameter: f64,
    pub circumference: f64,
    pub workpiece_height: f64,
    pub horizontal: bool,
    pub reversed: bool,
}

impl RotaryPreview {
    /// The design-space work area: (width, height) in mm.
    pub fn workarea(self) -> (f64, f64) {
        let circumference = self.circumference.max(0.1);
        let height = self.workpiece_height.max(0.1);
        if self.horizontal { (height, circumference) } else { (circumference, height) }
    }
}

pub struct Preview {
    pub job: Job,
    pub title: String,
    /// How far through the job's running time to show, 0..=1.
    progress: f32,
    /// Whether travel moves between cuts are shown (remembered between previews).
    pub(crate) show_travel: bool,
    stats: er_job::JobStats,
    rapid_speed: f64,
    /// Where the machine's head is before the job starts (design mm), used for the initial travel.
    start: Point,
    /// Simulation: playing, how many times real speed, and the UI time of the last step.
    playing: bool,
    play_speed: f32,
    last_tick: Option<f64>,
    /// Show the job burned into a material instead of as lines.
    realistic: bool,
    material: er_job::render::Material,
    /// Cover the whole EtchRay window instead of floating as a smaller window.
    fill_window: bool,
    /// The last realistic picture: (material, progress key, area it covers, size in px, texture).
    picture: Option<(er_job::render::Material, u32, er_geom::Rect, [usize; 2], egui::TextureHandle)>,
    /// The last Lines picture: (progress key, show travel, area it covers, size in px, texture).
    lines: Option<(u32, bool, er_geom::Rect, [usize; 2], egui::TextureHandle)>,
    /// Rotary preview, when the laser has rotary enabled.
    rotary: Option<RotaryPreview>,
    /// Extra turn of the cylinder from middle-dragging the preview (radians).
    rotary_turn: f32,
    /// The rotary surface texture: (progress key, realistic, material, show travel, texture).
    rotary_tex: Option<(u32, bool, er_job::render::Material, bool, egui::TextureHandle)>,
    /// Show the bed and job as a tilted 3D slab.
    view_3d: bool,
    /// 3D orbit: yaw and tilt in radians.
    orbit: (f32, f32),
    /// Full-bed texture for the 3D view: (progress key, realistic, material, show travel, texture).
    view_3d_tex: Option<(u32, bool, er_job::render::Material, bool, egui::TextureHandle)>,
    /// Zoom and pan of the picture: zoom is relative to the fitted view (1 = fit), pan in screen points.
    view: PreviewView,
    /// When the picture was last drawn (UI time) and how long that took (s), to keep playback
    /// smooth on big jobs by drawing the picture less often (the head marker moves every frame).
    drawn_at: f64,
    draw_cost: f64,
}

/// Playback speeds offered, as multiples of the real job speed.
const PLAY_SPEEDS: [f32; 7] = [1.0, 2.0, 5.0, 10.0, 25.0, 50.0, 100.0];

impl Preview {
    pub fn new(job: Job, title: String, rapid_speed: f64, show_travel: bool) -> Self {
        let stats = job.stats(Point::ORIGIN, rapid_speed);
        Self {
            job,
            title,
            progress: 1.0,
            show_travel,
            stats,
            rapid_speed,
            start: Point::ORIGIN,
            playing: false,
            play_speed: 1.0,
            last_tick: None,
            realistic: false,
            material: er_job::render::Material::Plywood,
            fill_window: false,
            picture: None,
            lines: None,
            rotary: None,
            rotary_turn: 0.0,
            rotary_tex: None,
            view_3d: false,
            orbit: (-0.5, 0.95),
            view_3d_tex: None,
            view: PreviewView::default(),
            drawn_at: f64::NEG_INFINITY,
            draw_cost: 0.0,
        }
    }

    /// Sets where the head is before the job starts, so the initial travel is simulated from the
    /// machine's actual position rather than the top-left of the design.
    pub fn set_start(&mut self, start: Point) {
        self.start = start;
        self.stats = self.job.stats(start, self.rapid_speed);
    }

    /// Shows this preview on a turning cylinder when the laser's rotary is enabled.
    pub fn set_rotary(&mut self, rotary: Option<RotaryPreview>) {
        self.rotary = rotary;
        self.rotary_turn = 0.0;
        self.rotary_tex = None;
    }

    /// The progress as a key for redrawing (pictures are redrawn when it changes).
    fn key(&self) -> u32 {
        (self.progress * 1_000_000.0).round() as u32
    }

    /// Whether the picture may be redrawn now: always when stopped; while playing, as often as
    /// drawing it allows.
    fn may_draw(&self, now: f64) -> bool {
        !self.playing || now - self.drawn_at >= (1.0 / 30.0f64).max(3.0 * self.draw_cost)
    }

    /// Moves the simulation on to `now` (UI seconds).
    fn tick(&mut self, now: f64) {
        if !self.playing {
            self.last_tick = None;
            return;
        }
        if let Some(last) = self.last_tick {
            let total = self.stats.seconds.max(1e-3);
            self.progress = (self.progress as f64 + (now - last) * self.play_speed as f64 / total).min(1.0) as f32;
            if self.progress >= 1.0 {
                self.playing = false;
            }
        }
        self.last_tick = Some(now);
    }

    pub fn ui(&mut self, ctx: &egui::Context, bed: (f64, f64), connected: bool, speed: crate::units::Speed) -> Option<PreviewAction> {
        let mut out = None;
        let mut open = true;
        let now = ctx.input(|i| i.time);
        let area = self.rotary.map(RotaryPreview::workarea).unwrap_or(bed);
        self.tick(now);
        if self.playing {
            ctx.request_repaint();
        }
        let moment = self.job.moment(self.start, self.rapid_speed, self.progress as f64);
        // Filling uses its own window id, so the floating window's remembered position and size
        // are left untouched and come back when "Fill window" is unticked.
        let window_id = if self.fill_window { egui::Id::unique("preview-window-filled") } else { egui::Id::unique("preview-window") };
        let mut window = centered(ctx, format!("Preview: {}", self.title)).id(window_id).open(&mut open).default_size([760.0, 600.0]);
        if self.fill_window {
            // Pinned to the whole app window: no title-bar centring, no resize handles.
            window = window.pivot(egui::Align2::LEFT_TOP).fixed_rect(ctx.content_rect());
        }
        window.show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "Burn {:.0} mm · travel {:.0} mm · about {}",
                    self.stats.cut_mm,
                    self.stats.travel_mm,
                    format_duration(self.stats.seconds)
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.checkbox(&mut self.fill_window, "Fill window").tip("Make the preview fill the whole EtchRay window");
                });
            });
            if !self.job.skipped.is_empty() {
                for (i, why) in &self.job.skipped {
                    ui.colored_label(Color32::from_rgb(200, 120, 0), format!("Layer {}: {why}", er_doc::layer_label(*i)));
                }
            }
            let mut scrubbing = false;
            ui.horizontal(|ui| {
                let play = if self.playing { "⏸ Pause" } else { "▶ Play" };
                if ui.button(play).tip("Simulate the job: the head moves along the job as the laser would").clicked() {
                    if !self.playing && self.progress >= 1.0 {
                        self.progress = 0.0;
                    }
                    self.playing = !self.playing;
                }
                if ui.button("■ Stop").tip("Stop and go back to the start").clicked() {
                    self.playing = false;
                    self.progress = 0.0;
                }
                let r = ui.add(egui::Slider::new(&mut self.progress, 0.0..=1.0).show_value(false));
                if r.dragged() {
                    scrubbing = true;
                    self.playing = false;
                }
                egui::ComboBox::from_id_salt("preview-play-speed").width(56.0).selected_text(format!("{}×", self.play_speed)).show_ui(ui, |ui| {
                    for s in PLAY_SPEEDS {
                        ui.selectable_value(&mut self.play_speed, s, format!("{s}×"));
                    }
                }).response.tip("Simulation speed");
                ui.monospace(format!("{} / {}", format_clock(self.progress as f64 * self.stats.seconds), format_clock(self.stats.seconds)));
            });
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.realistic, false, "Lines");
                ui.selectable_value(&mut self.realistic, true, "Realistic").tip("The job burned into a material; darkness follows each layer's power, speed and passes");
                if self.realistic {
                    egui::ComboBox::from_id_salt("preview-material").selected_text(self.material.label()).show_ui(ui, |ui| {
                        for m in er_job::render::Material::ALL {
                            ui.selectable_value(&mut self.material, m, m.label());
                        }
                    });
                } else {
                    ui.checkbox(&mut self.show_travel, "Show travel");
                }
                if self.rotary.is_none() {
                    ui.separator();
                    ui.checkbox(&mut self.view_3d, "3D view").tip("Tilt the bed and job in 3D; drag to orbit and scroll to zoom");
                }
                ui.separator();
                ui.label(self.status(&moment, speed));
            });
            if let Some(r) = self.rotary {
                ui.weak(format!(
                    "Rotary preview: Ø {:.1} mm · circumference {:.1} mm · workpiece height {:.1} mm · {}",
                    r.diameter,
                    r.circumference,
                    r.workpiece_height,
                    if r.horizontal { if r.reversed { "horizontal, right to left" } else { "horizontal, left to right" } } else if r.reversed { "vertical, bottom to top" } else { "vertical, top to bottom" }
                ));
            }
            let size = ui.available_size() - egui::vec2(0.0, 36.0);
            let (rect, response) = ui.allocate_exact_size(size.max(egui::vec2(200.0, 150.0)), egui::Sense::click_and_drag());
            // Wheel zooms about the pointer; double-click fits it again. In a rotary preview,
            // left-dragging turns the cylinder and right-dragging moves the picture; otherwise
            // dragging moves the picture.
            let left = response.dragged_by(egui::PointerButton::Primary);
            let right = response.dragged_by(egui::PointerButton::Secondary);
            if left && self.rotary.is_none() && self.view_3d {
                let delta = response.drag_delta();
                self.orbit.0 -= delta.x * 0.01;
                self.orbit.1 = (self.orbit.1 + delta.y * 0.01).clamp(0.15, 1.45);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            } else if left && self.rotary.is_some() {
                let delta = response.drag_delta();
                let d = if delta.x.abs() > delta.y.abs() { delta.x } else { delta.y };
                self.rotary_turn -= d * 0.012;
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            } else if right || (left && self.rotary.is_none() && !self.view_3d) || response.dragged_by(egui::PointerButton::Middle) {
                self.view.pan += response.drag_delta();
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            } else if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
            if let Some(hover) = response.hover_pos() {
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll != 0.0 {
                    let old = self.view.zoom;
                    self.view.zoom = (old * (scroll * 0.002).exp()).clamp(0.05, 40.0);
                    // Keep the point under the pointer where it is.
                    self.view.pan += (hover - rect.center() - self.view.pan) * (1.0 - self.view.zoom / old);
                }
            }
            if response.double_clicked() {
                self.view = PreviewView::default();
                self.rotary_turn = 0.0;
                self.orbit = (-0.5, 0.95);
            }
            if self.rotary.is_some() {
                self.draw_rotary(ui, rect, scrubbing, &moment, now);
            } else if self.view_3d {
                self.draw_3d(ui, rect, area, scrubbing, &moment, now);
            } else if self.realistic {
                self.draw_realistic(ui, rect, area, scrubbing, &moment, now);
            } else {
                self.draw_lines(ui, rect, area, scrubbing, &moment, now);
            }
            ui.horizontal(|ui| {
                if ui.button("Fit view").tip("Show the whole job (or double-click the picture)").clicked() {
                    self.view = PreviewView::default();
                    self.rotary_turn = 0.0;
                    self.orbit = (-0.5, 0.95);
                }
                if self.rotary.is_some() {
                    ui.weak("Scroll to zoom · left-drag to turn the cylinder · right-drag to move");
                } else if self.view_3d {
                    ui.weak("Scroll to zoom · drag to orbit · double-click to reset");
                } else {
                    ui.weak("Scroll to zoom · drag to move");
                }
                ui.separator();
                if ui.add_enabled(connected, egui::Button::new("Frame")).clicked() { out = Some(PreviewAction::Frame); }
                if ui.add_enabled(connected, egui::Button::new("Start")).clicked() { out = Some(PreviewAction::Start); }
                if !connected {
                    ui.weak("Connect to the laser to frame or start.");
                }
            });
        });
        if !open {
            out = Some(PreviewAction::Close);
        }
        out
    }

    /// What the head is doing at `m`: the layer, cutting or moving, and the layer's speed and power.
    fn status(&self, m: &er_job::Moment, speed: crate::units::Speed) -> String {
        if self.progress <= 0.0 {
            return "Ready".into();
        }
        let Some(layer) = m.layer.and_then(|i| self.job.layers.get(i)) else {
            return if self.progress >= 1.0 { "Finished".into() } else { "Ready".into() };
        };
        let what = if m.along.is_some() { "cutting" } else { "moving" };
        let s = &layer.settings;
        format!("Layer {} {what} · {} · {:.0}%", er_doc::layer_label(layer.index), speed.format(s.speed), s.max_power)
    }

    /// The bed and job as a tilted slab in 3D, textured with the line or realistic rendering.
    fn draw_3d(&mut self, ui: &egui::Ui, rect: egui::Rect, area: (f64, f64), scrubbing: bool, moment: &er_job::Moment, now: f64) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_gray(24));
        let content = er_geom::Rect::new(0.0, 0.0, area.0, area.1);
        let key = self.key();
        let stale = self.view_3d_tex.as_ref().is_none_or(|(k, r, m, t, _)| *k != key || *r != self.realistic || *m != self.material || *t != self.show_travel);
        if stale && (!scrubbing || self.view_3d_tex.is_none()) && self.may_draw(now) {
            let started = std::time::Instant::now();
            let k = (1200.0 / area.0.max(area.1).max(1.0)).clamp(0.05, 8.0);
            let pic = if self.realistic {
                er_job::render::render(&self.job, content, k, self.material, moment)
            } else {
                er_job::render::render_lines(&self.job, content, k, moment, self.show_travel, self.start)
            };
            let image = egui::ColorImage::from_rgb([pic.width, pic.height], &pic.rgb);
            let tex = ui.ctx().load_texture("preview-3d", image, egui::TextureOptions::LINEAR);
            self.view_3d_tex = Some((key, self.realistic, self.material, self.show_travel, tex));
            (self.drawn_at, self.draw_cost) = (now, started.elapsed().as_secs_f64());
        }
        let Some((_, _, _, _, tex)) = &self.view_3d_tex else { return };
        let tex_id = tex.id();
        let (w, h) = (area.0 as f32, area.1 as f32);
        let (yaw, tilt) = self.orbit;
        let zoom = self.view.zoom.clamp(0.05, 40.0);
        let base = (rect.width().min(rect.height()) * 0.75 / w.max(h).max(1.0)).max(0.001) * zoom;
        let centre = rect.center();
        let (cy, sy) = yaw.sin_cos();
        let (ct, st) = tilt.sin_cos();
        let project = |x: f32, y: f32, z: f32| -> egui::Pos2 {
            let (rx, ry) = (x * cy - y * sy, x * sy + y * cy);
            let depth = ry * st + z * ct;
            let persp = 1.0 / (1.0 + depth / 1600.0);
            centre + egui::vec2(rx * base * persp, (ry * ct - z * st) * base * persp)
        };
        let corner = |x: f32, y: f32, z: f32| project(x - w / 2.0, y - h / 2.0, z);
        // A thin material slab: bottom face and side walls first, then the textured top face.
        let depth = 2.0f32;
        let top = [corner(0.0, 0.0, 0.0), corner(w, 0.0, 0.0), corner(w, h, 0.0), corner(0.0, h, 0.0)];
        let bottom = [corner(0.0, 0.0, -depth), corner(w, 0.0, -depth), corner(w, h, -depth), corner(0.0, h, -depth)];
        let side = Color32::from_rgb(92, 70, 52);
        let edge = egui::Stroke::new(1.0, Color32::from_black_alpha(110));
        painter.add(egui::Shape::convex_polygon(bottom.to_vec(), Color32::from_rgb(48, 37, 28), egui::Stroke::NONE));
        for i in 0..4 {
            let j = (i + 1) % 4;
            painter.add(egui::Shape::convex_polygon(vec![bottom[i], bottom[j], top[j], top[i]], side, edge));
        }
        let n = 10usize;
        let mut mesh = egui::Mesh::with_texture(tex_id);
        let mut index = vec![None; (n + 1) * (n + 1)];
        for j in 0..=n {
            for i in 0..=n {
                let u = i as f32 / n as f32;
                let v = j as f32 / n as f32;
                index[j * (n + 1) + i] = Some(mesh.vertices.len() as u32);
                mesh.vertices.push(egui::epaint::Vertex { pos: corner(u * w, v * h, 0.0), uv: egui::pos2(u, v), color: Color32::WHITE });
            }
        }
        for j in 0..n {
            for i in 0..n {
                let at = |di: usize, dj: usize| index[(j + dj) * (n + 1) + i + di];
                if let (Some(a), Some(b), Some(c), Some(d)) = (at(0, 0), at(1, 0), at(1, 1), at(0, 1)) {
                    mesh.add_triangle(a, b, c);
                    mesh.add_triangle(a, c, d);
                }
            }
        }
        painter.add(egui::Shape::mesh(mesh));
        let border = egui::Stroke::new(1.5, Color32::from_gray(220));
        for i in 0..4 {
            painter.line_segment([top[i], top[(i + 1) % 4]], border);
        }
        if self.progress > 0.0 && self.progress < 1.0 {
            let head = moment.head;
            if head.x >= -1e-6 && head.y >= -1e-6 && head.x <= area.0 + 1e-6 && head.y <= area.1 + 1e-6 {
                let at = corner(head.x as f32, head.y as f32, 1.5);
                painter.circle_stroke(at, 5.0, egui::Stroke::new(1.8, Color32::RED));
            }
        }
        if stale && scrubbing {
            painter.text(rect.left_top() + egui::vec2(6.0, 6.0), egui::Align2::LEFT_TOP, "release to update", egui::FontId::proportional(12.0), Color32::WHITE);
        }
    }

    /// The job on a turning cylinder, showing only the rotary work area.
    fn draw_rotary(&mut self, ui: &egui::Ui, rect: egui::Rect, scrubbing: bool, moment: &er_job::Moment, now: f64) {
        let Some(rot) = self.rotary else { return };
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_gray(34));
        let (ww, wh) = rot.workarea();
        let content = er_geom::Rect::new(0.0, 0.0, ww, wh);
        let key = self.key();
        let stale = self.rotary_tex.as_ref().is_none_or(|(k, r, m, t, _)| *k != key || *r != self.realistic || *m != self.material || *t != self.show_travel);
        if stale && (!scrubbing || self.rotary_tex.is_none()) && self.may_draw(now) {
            let started = std::time::Instant::now();
            let k = (1024.0 / ww.max(wh).max(1.0)).clamp(0.05, 12.0);
            let pic = if self.realistic {
                er_job::render::render(&self.job, content, k, self.material, moment)
            } else {
                er_job::render::render_lines(&self.job, content, k, moment, self.show_travel, self.start)
            };
            let image = egui::ColorImage::from_rgb([pic.width, pic.height], &pic.rgb);
            let tex = ui.ctx().load_texture("rotary-preview", image, egui::TextureOptions::LINEAR_REPEAT);
            self.rotary_tex = Some((key, self.realistic, self.material, self.show_travel, tex));
            (self.drawn_at, self.draw_cost) = (now, started.elapsed().as_secs_f64());
        }
        let Some((_, _, _, _, tex)) = &self.rotary_tex else { return };
        let tex_id = tex.id();

        let circ = rot.circumference.max(0.1) as f32;
        let length = rot.workpiece_height.max(0.1) as f32;
        let radius = circ / (2.0 * std::f32::consts::TAU);
        let tilt = 0.30f32;
        let (st, ct) = tilt.sin_cos();
        let sign = if rot.reversed { -1.0f32 } else { 1.0 };
        let wrap_norm = if rot.horizontal { (moment.head.y as f32 / circ).rem_euclid(1.0) } else { (moment.head.x as f32 / circ).rem_euclid(1.0) };
        let turn = self.rotary_turn / std::f32::consts::TAU;

        // Projects a point on the cylinder (axis position s, angle phi) to screen-mm offsets
        // around the cylinder centre, with its depth and lighting shade.
        let project = |s: f32, phi: f32| -> (egui::Vec2, f32, f32) {
            let (sp, cp) = phi.sin_cos();
            if rot.horizontal {
                let (x, y, z) = (s, radius * sp, radius * cp);
                let x3 = x * ct + z * st;
                let z3 = -x * st + z * ct;
                let (nx, ny, nz) = (cp * st, sp, cp * ct);
                let dot = (nx * -0.35 + ny * -0.45 + nz * 0.82).max(0.0);
                (egui::vec2(x3, y), z3, (0.42 + 0.58 * dot).clamp(0.25, 1.0))
            } else {
                let (x, y, z) = (radius * sp, s, radius * cp);
                let y3 = y * ct - z * st;
                let z3 = y * st + z * ct;
                let (nx, ny, nz) = (sp, -cp * st, cp * ct);
                let dot = (nx * -0.35 + ny * -0.45 + nz * 0.82).max(0.0);
                (egui::vec2(x, y3), z3, (0.42 + 0.58 * dot).clamp(0.25, 1.0))
            }
        };

        // Fit the whole cylinder in the picture, whatever the zoom and pan.
        let (mut minx, mut miny, mut maxx, mut maxy) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
        for i in 0..=64 {
            let phi = -std::f32::consts::PI + std::f32::consts::TAU * i as f32 / 64.0;
            for s in [-length / 2.0, length / 2.0] {
                let (xy, _, _) = project(s, phi);
                minx = minx.min(xy.x);
                miny = miny.min(xy.y);
                maxx = maxx.max(xy.x);
                maxy = maxy.max(xy.y);
            }
        }
        let margin = 36.0;
        let base_scale = ((rect.width() - 2.0 * margin) / (maxx - minx).max(1e-3)).min((rect.height() - 2.0 * margin) / (maxy - miny).max(1e-3)).max(0.001);
        let scale = base_scale * self.view.zoom.clamp(0.05, 40.0);
        let centre = rect.center() + self.view.pan - egui::vec2((minx + maxx) / 2.0, (miny + maxy) / 2.0) * scale;

        // End caps, drawn behind and in front of the curved surface.
        let cap_depth = |s: f32| if rot.horizontal { -s * st } else { s * st };
        let mut cap_ends = [-length / 2.0, length / 2.0];
        cap_ends.sort_by(|a, b| cap_depth(*a).total_cmp(&cap_depth(*b)));
        let cap_fill = if self.realistic {
            let [r, g, b] = self.material.surface_rgb();
            Color32::from_rgb(r, g, b)
        } else {
            Color32::from_gray(242)
        };
        let cap_stroke = if self.realistic { Color32::from_black_alpha(90) } else { Color32::from_gray(130) };
        let cap_polygon = |s: f32| -> Vec<egui::Pos2> {
            (0..=64)
                .map(|i| {
                    let phi = std::f32::consts::TAU * i as f32 / 64.0;
                    let (xy, _, _) = project(s, phi);
                    centre + xy * scale
                })
                .collect()
        };
        painter.add(egui::Shape::convex_polygon(cap_polygon(cap_ends[0]), cap_fill, egui::Stroke::new(1.0, cap_stroke)));

        // The curved surface, mapped around the cylinder. Texture coordinates are continuous and
        // wrapped by the repeat sampler, so scrolling the surface as it turns is seamless.
        let (phi_steps, s_steps) = (72usize, 2usize);
        let mut mesh = egui::Mesh::with_texture(tex_id);
        for i in 0..=phi_steps {
            let phi = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / phi_steps as f32;
            for j in 0..=s_steps {
                let t_axis = j as f32 / s_steps as f32;
                let s = -length / 2.0 + length * t_axis;
                let (xy, _, shade) = project(s, phi);
                let axis_tex = if rot.reversed { 1.0 - t_axis } else { t_axis };
                let wrap_tex = wrap_norm + turn + sign * phi / std::f32::consts::TAU;
                let uv = if rot.horizontal { egui::pos2(axis_tex, wrap_tex) } else { egui::pos2(wrap_tex, axis_tex) };
                let g = (shade * 255.0).round().clamp(0.0, 255.0) as u8;
                mesh.vertices.push(egui::epaint::Vertex { pos: centre + xy * scale, uv, color: Color32::from_gray(g) });
            }
        }
        let row = s_steps + 1;
        for i in 0..phi_steps {
            for j in 0..s_steps {
                let a = (i * row + j) as u32;
                let b = a + 1;
                let c = a + row as u32;
                let d = c + 1;
                mesh.indices.extend([a, b, c, b, d, c]);
            }
        }
        painter.add(egui::Shape::mesh(mesh));
        painter.add(egui::Shape::convex_polygon(cap_polygon(cap_ends[1]), cap_fill, egui::Stroke::new(1.0, cap_stroke)));

        // The head marker at the front of the cylinder, where the laser is working.
        if self.progress > 0.0 && self.progress < 1.0 {
            let along = if rot.horizontal { moment.head.x } else { moment.head.y } as f32;
            let t = (along / length).clamp(0.0, 1.0);
            let s = (if rot.reversed { 1.0 - t } else { t } - 0.5) * length;
            let (xy, _, _) = project(s, 0.0);
            painter.circle_stroke(centre + xy * scale, 4.5, egui::Stroke::new(1.5, Color32::from_rgb(230, 30, 30)));
        }
        if stale && scrubbing {
            painter.text(rect.left_top() + egui::vec2(6.0, 6.0), egui::Align2::LEFT_TOP, "release to update", egui::FontId::proportional(12.0), Color32::WHITE);
        }
    }

    /// The job burned into the chosen material, at the current zoom and pan. Redrawn when the
    /// material, progress or visible area changes (not while the progress slider is being dragged).
    fn draw_realistic(&mut self, ui: &egui::Ui, rect: egui::Rect, area: (f64, f64), scrubbing: bool, moment: &er_job::Moment, now: f64) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_gray(40));
        let Some((a, b)) = self.job.bounds() else { return };
        let content = er_geom::Rect::new(a.x, a.y, b.x, b.y).inflate(4.0, 4.0);
        let (scale, origin) = placement(content, rect, 8.0, self.view);
        let vis = visible_rect(rect, origin, scale, content);
        if vis.width() <= 0.0 || vis.height() <= 0.0 {
            return;
        }
        // The texture only covers what is on screen: only that has to be drawn.
        let ppp = ui.ctx().pixels_per_point() as f64;
        let k = (scale as f64 * ppp).min(1800.0 / vis.width().max(vis.height()).max(1e-6)).max(0.01);
        let size = [((vis.width() * k).ceil() as usize).max(1), ((vis.height() * k).ceil() as usize).max(1)];
        let key = self.key();
        let stale = self.picture.as_ref().is_none_or(|(m, pk, area, s, _)| *m != self.material || *pk != key || *area != vis || *s != size);
        if stale && !scrubbing && self.may_draw(now) {
            let started = std::time::Instant::now();
            let pic = er_job::render::render(&self.job, vis, k, self.material, moment);
            let image = egui::ColorImage::from_rgb([pic.width, pic.height], &pic.rgb);
            let tex = ui.ctx().load_texture("burn-preview", image, egui::TextureOptions::LINEAR);
            self.picture = Some((self.material, key, vis, [pic.width, pic.height], tex));
            (self.drawn_at, self.draw_cost) = (now, started.elapsed().as_secs_f64());
        }
        let Some((_, _, pic_area, _, tex)) = &self.picture else { return };
        let shown = screen_rect(*pic_area, origin, scale);
        painter.image(tex.id(), shown, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        let bed_rect = screen_rect(er_geom::Rect::new(0.0, 0.0, area.0, area.1), origin, scale);
        painter.rect_stroke(bed_rect, 0.0, Stroke::new(1.0, Color32::from_gray(210)), egui::StrokeKind::Middle);
        self.draw_head_marker(&painter, origin, scale, area, moment);
        if stale && scrubbing {
            painter.text(shown.left_top() + egui::vec2(6.0, 6.0), egui::Align2::LEFT_TOP, "release to update", egui::FontId::proportional(12.0), Color32::WHITE);
        }
    }

    /// Draws the simulated head marker, clipped to the work area so it cannot appear to cut or
    /// travel outside the bed during a preview.
    fn draw_head_marker(&self, painter: &egui::Painter, origin: egui::Pos2, scale: f32, bed: (f64, f64), moment: &er_job::Moment) {
        if self.progress <= 0.0 || self.progress >= 1.0 {
            return;
        }
        let head = moment.head;
        if head.x < -1e-6 || head.y < -1e-6 || head.x > bed.0 + 1e-6 || head.y > bed.1 + 1e-6 {
            return;
        }
        let at = origin + egui::vec2(head.x as f32, head.y as f32) * scale;
        painter.circle_stroke(at, 4.0, Stroke::new(1.5, Color32::RED));
    }

    /// The job as lines on the bed, rendered into a picture at the window's resolution (photos are
    /// millions of short runs: far too many to hand to the GPU one by one).
    fn draw_lines(&mut self, ui: &egui::Ui, rect: egui::Rect, area: (f64, f64), scrubbing: bool, moment: &er_job::Moment, now: f64) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_gray(250));
        let content = er_geom::Rect::new(0.0, 0.0, area.0, area.1);
        let (scale, origin) = placement(content, rect, 10.0, self.view);
        let vis = visible_rect(rect, origin, scale, content);
        if vis.width() <= 0.0 || vis.height() <= 0.0 {
            return;
        }
        let ppp = ui.ctx().pixels_per_point();
        let px_per_mm = (scale * ppp).max(0.01) as f64;
        let size = [((vis.width() * px_per_mm).ceil() as usize).max(1), ((vis.height() * px_per_mm).ceil() as usize).max(1)];
        let key = self.key();
        let stale = self.lines.as_ref().is_none_or(|(k, t, area, s, _)| *k != key || *t != self.show_travel || *area != vis || *s != size);
        if stale && (!scrubbing || self.lines.is_none()) && self.may_draw(now) {
            let started = std::time::Instant::now();
            let pic = er_job::render::render_lines(&self.job, vis, px_per_mm, moment, self.show_travel, self.start);
            let image = egui::ColorImage::from_rgb([pic.width, pic.height], &pic.rgb);
            let tex = ui.ctx().load_texture("preview-lines", image, egui::TextureOptions::LINEAR);
            self.lines = Some((key, self.show_travel, vis, [pic.width, pic.height], tex));
            (self.drawn_at, self.draw_cost) = (now, started.elapsed().as_secs_f64());
        }
        let Some((_, _, pic_area, _, tex)) = &self.lines else { return };
        let shown = screen_rect(*pic_area, origin, scale);
        painter.image(tex.id(), shown, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        painter.rect_stroke(screen_rect(content, origin, scale), 0.0, Stroke::new(1.0, Color32::GRAY), egui::StrokeKind::Middle);
        self.draw_head_marker(&painter, origin, scale, area, moment);
        if stale && scrubbing {
            painter.text(shown.left_top() + egui::vec2(6.0, 6.0), egui::Align2::LEFT_TOP, "release to update", egui::FontId::proportional(12.0), Color32::DARK_GRAY);
        }
    }
}

/// A time as h:mm:ss, or m:ss under an hour.
pub(crate) fn format_clock(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn format_duration(seconds: f64) -> String {
    let s = seconds.round() as u64;
    if s >= 3600 { format!("{}h {:02}m", s / 3600, (s % 3600) / 60) } else { format!("{}m {:02}s", s / 60, s % 60) }
}

// --- Box and living-hinge generator ---------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MakerTab {
    Box,
    Hinge,
    Puzzle,
    Gear,
    Sign,
    Packaging,
}

/// Sign / plaque settings.
#[derive(Clone)]
pub struct SignSettings {
    pub shape: er_geom::makers::SignShape,
    pub width: f64,
    pub height: f64,
    pub corner: f64,
    /// Engraved border: distance in from the edge and band width (0 for none).
    pub border_inset: f64,
    pub border_width: f64,
    pub text: String,
    pub font: String,
    /// Tallest the capitals may be; the text shrinks to fit the sign.
    pub text_height: f64,
    pub holes: u32,
    pub hole_diameter: f64,
    pub hole_inset: f64,
    /// Add a tab and a slotted base for an edge-lit acrylic sign.
    pub edge_lit: bool,
    pub thickness: f64,
}

impl SignSettings {
    /// The engraved border band, centred on the origin, if any.
    pub fn border(&self) -> Option<er_geom::BezPath> {
        use er_geom::makers::sign_outline;
        if self.border_width <= 0.0 {
            return None;
        }
        let i = self.border_inset;
        let (w, h) = (self.width - 2.0 * i, self.height - 2.0 * i);
        let (wi, hi) = (w - 2.0 * self.border_width, h - 2.0 * self.border_width);
        if wi <= 0.0 || hi <= 0.0 {
            return None;
        }
        let mut band = sign_outline(self.shape, w, h, (self.corner - i).max(0.0));
        band.extend(sign_outline(self.shape, wi, hi, (self.corner - i - self.border_width).max(0.0)));
        Some(band)
    }

    /// Room for the text: inside the border (or a margin) and clear of the mounting holes.
    pub fn text_box(&self) -> (f64, f64) {
        let inner = self.border_inset + self.border_width.max(0.0) + 3.0;
        let holes = if self.holes > 0 { self.hole_inset + self.hole_diameter + 2.0 } else { 0.0 };
        let side = inner.max(if self.shape == er_geom::makers::SignShape::Oval { holes } else { 0.0 });
        let w = (self.width - 2.0 * side) * if self.shape == er_geom::makers::SignShape::Oval { 0.75 } else { 1.0 };
        let h = self.height - 2.0 * inner.max(if self.shape == er_geom::makers::SignShape::Oval { 0.0 } else { holes });
        (w.max(1.0), h.max(1.0))
    }
}

/// Jigsaw puzzle settings.
#[derive(Clone, Copy)]
pub struct PuzzleSettings {
    pub width: f64,
    pub height: f64,
    pub cols: usize,
    pub rows: usize,
    pub knob: f64,
    pub corner: f64,
    pub seed: u64,
}

pub struct BoxDialog {
    pub tab: MakerTab,
    pub spec: er_geom::boxgen::BoxSpec,
    /// Living hinge region and pattern (mm).
    pub hinge_size: (f64, f64),
    pub hinge_cut: f64,
    pub hinge_bridge: f64,
    pub hinge_spacing: f64,
    pub puzzle: PuzzleSettings,
    /// Where the puzzle's top-left corner goes (over the selection it was opened with), if anywhere.
    pub place_at: Option<er_geom::Point>,
    pub gear: er_geom::makers::GearSpec,
    /// Teeth on a second, meshing gear (0 for none).
    pub gear2_teeth: u32,
    pub sign: SignSettings,
    /// Packaging dieline: which kind, its sizes, and how the fold lines are scored.
    pub dieline: er_geom::dieline::DielineKind,
    pub dieline_spec: er_geom::dieline::DielineSpec,
    message: String,
}

impl Default for BoxDialog {
    fn default() -> Self {
        use er_geom::boxgen::{BoxSpec, BoxStyle};
        Self {
            tab: MakerTab::Box,
            spec: BoxSpec { width: 100.0, depth: 80.0, height: 60.0, inside: true, thickness: 3.0, finger: 10.0, kerf: 0.1, style: BoxStyle::Closed },
            hinge_size: (60.0, 40.0),
            hinge_cut: 12.0,
            hinge_bridge: 3.0,
            hinge_spacing: 2.0,
            puzzle: PuzzleSettings { width: 200.0, height: 150.0, cols: 6, rows: 4, knob: 1.0, corner: 4.0, seed: 1 },
            place_at: None,
            gear: er_geom::makers::GearSpec { teeth: 24, module: 2.0, pressure_angle: 20.0, bore: 6.0, keyway: 0.0 },
            gear2_teeth: 0,
            sign: SignSettings {
                shape: er_geom::makers::SignShape::Rounded,
                width: 200.0,
                height: 80.0,
                corner: 8.0,
                border_inset: 5.0,
                border_width: 1.5,
                text: "Welcome".into(),
                font: String::new(),
                text_height: 30.0,
                holes: 2,
                hole_diameter: 4.0,
                hole_inset: 8.0,
                edge_lit: false,
                thickness: 3.0,
            },
            dieline: er_geom::dieline::DielineKind::TuckBox,
            dieline_spec: er_geom::dieline::DielineSpec::default(),
            message: String::new(),
        }
    }
}

/// Moves a path so its bounding box's top-left corner is at the origin.
fn top_left(p: er_geom::BezPath) -> er_geom::BezPath {
    match er_geom::bounds(&p) {
        Some(b) => er_geom::Affine::translate((-b.x0, -b.y0)) * p,
        None => p,
    }
}

impl BoxDialog {
    /// The packaging dieline for the current settings.
    pub fn dieline(&self) -> Result<er_geom::dieline::Dieline, String> {
        er_geom::dieline::dieline(self.dieline, &self.dieline_spec)
    }

    /// The parts to create, as (name, path with its top-left at the origin), or an error.
    pub fn parts(&self, max_width: f64) -> Result<Vec<(&'static str, er_geom::BezPath)>, String> {
        use er_geom::boxgen;
        match self.tab {
            MakerTab::Box => Ok(boxgen::layout(&boxgen::finger_box(&self.spec)?, 5.0, max_width)),
            MakerTab::Puzzle => {
                let p = self.puzzle;
                Ok(vec![("Jigsaw puzzle", boxgen::jigsaw(p.width, p.height, p.cols, p.rows, p.knob, p.corner, p.seed))])
            }
            MakerTab::Hinge => {
                let (w, h) = self.hinge_size;
                let p = boxgen::living_hinge(w, h, self.hinge_cut, self.hinge_bridge, self.hinge_spacing);
                if p.elements().is_empty() { Err("the hinge settings produce no cuts".into()) } else { Ok(vec![("Living hinge", p)]) }
            }
            MakerTab::Packaging => Ok(vec![(self.dieline.label(), self.dieline()?.cut)]),
            MakerTab::Gear => {
                use er_geom::makers::gear;
                let first = top_left(gear(&self.gear));
                let mut parts = vec![("Gear", first)];
                if self.gear2_teeth >= 4 {
                    let second = er_geom::makers::GearSpec { teeth: self.gear2_teeth, ..self.gear };
                    let dx = self.gear.outside_diameter() + 5.0;
                    parts.push(("Gear 2", er_geom::Affine::translate((dx, 0.0)) * top_left(gear(&second))));
                }
                Ok(parts)
            }
            MakerTab::Sign => {
                use er_geom::makers::{edge_lit_stand, mounting_holes, sign_outline, SignShape};
                let s = &self.sign;
                if s.width < 10.0 || s.height < 10.0 {
                    return Err("the sign is too small".into());
                }
                let mut outline = sign_outline(s.shape, s.width, s.height, s.corner);
                let mut parts = Vec::new();
                if s.edge_lit {
                    let (tab, base) = edge_lit_stand(s.width, s.thickness);
                    let tab = er_geom::Affine::translate((0.0, s.height / 2.0 - 0.01)) * tab;
                    outline = er_geom::ops::boolean(&[outline, tab], er_geom::ops::BooleanOp::Union).ok_or("couldn't add the tab")?;
                    let below = s.height + s.thickness * 2.0 + 10.0;
                    let b = er_geom::bounds(&base).ok_or("empty base")?;
                    parts.push(("Sign base", er_geom::Affine::translate((s.width / 2.0 - b.width() / 2.0, below)) * top_left(base)));
                }
                if s.holes > 0 {
                    outline.extend(mounting_holes(s.holes, s.width, s.height, s.hole_diameter, s.hole_inset, s.shape == SignShape::Oval));
                }
                // Keep the sign's own top-left at the origin even when a tab hangs below it.
                parts.insert(0, ("Sign", er_geom::Affine::translate((s.width / 2.0, s.height / 2.0)) * outline));
                Ok(parts)
            }
        }
    }

    pub fn ui(&mut self, ctx: &egui::Context, max_width: f64, families: &[String]) -> Option<Outcome> {
        use er_geom::boxgen::BoxStyle;
        let mut out = None;
        window(ctx, "Makers").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, MakerTab::Box, "Box");
                ui.selectable_value(&mut self.tab, MakerTab::Hinge, "Living hinge");
                ui.selectable_value(&mut self.tab, MakerTab::Puzzle, "Jigsaw puzzle");
                ui.selectable_value(&mut self.tab, MakerTab::Gear, "Gears");
                ui.selectable_value(&mut self.tab, MakerTab::Sign, "Sign / plaque");
                ui.selectable_value(&mut self.tab, MakerTab::Packaging, "Packaging");
            });
            ui.separator();
            let mm = |ui: &mut egui::Ui, v: &mut f64, range: std::ops::RangeInclusive<f64>| ui.add(egui::DragValue::new(v).range(range).speed(0.1).suffix(" mm"));
            match self.tab {
                MakerTab::Packaging => {
                    use er_geom::dieline::DielineKind;
                    let kind = self.dieline;
                    let s = &mut self.dieline_spec;
                    egui::Grid::new("dieline-grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.label("Type");
                        egui::ComboBox::from_id_salt("dieline-kind").selected_text(kind.label()).show_ui(ui, |ui| {
                            for k in DielineKind::ALL {
                                ui.selectable_value(&mut self.dieline, k, k.label());
                            }
                        });
                        ui.end_row();
                        let envelope = kind == DielineKind::Envelope;
                        ui.label(if envelope { "Pocket width × height" } else { "Width × depth × height" });
                        ui.horizontal(|ui| {
                            mm(ui, &mut s.width, 5.0..=1000.0);
                            if !envelope {
                                mm(ui, &mut s.depth, 3.0..=1000.0);
                            }
                            mm(ui, &mut s.height, 5.0..=1000.0);
                        });
                        ui.end_row();
                        if !envelope {
                            ui.label("Glue tab");
                            mm(ui, &mut s.glue, 4.0..=100.0);
                            ui.end_row();
                        }
                        if kind != DielineKind::PillowBox {
                            ui.label(if envelope { "Seal flap" } else { "Tuck flap" });
                            mm(ui, &mut s.tuck, 4.0..=200.0);
                            ui.end_row();
                        }
                    });
                    if let Ok(d) = self.dieline() {
                        ui.weak(format!("The flat net is {:.0} × {:.0} mm.", d.size.0, d.size.1));
                    }
                    ui.weak("The outline is cut. The fold lines go on their own Score layer, set to low power so they mark without cutting through: test it on your card first.");
                }
                MakerTab::Gear => {
                    let g = &mut self.gear;
                    egui::Grid::new("gear-grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.label("Teeth");
                        ui.add(egui::DragValue::new(&mut g.teeth).range(6..=300));
                        ui.end_row();
                        ui.label("Module");
                        ui.add(egui::DragValue::new(&mut g.module).range(0.3..=20.0).speed(0.05).suffix(" mm"))
                            .tip("Tooth size: pitch diameter ÷ teeth. Gears must share a module to mesh.");
                        ui.end_row();
                        ui.label("Pressure angle");
                        ui.add(egui::DragValue::new(&mut g.pressure_angle).range(14.5..=30.0).speed(0.1).suffix("°"));
                        ui.end_row();
                        ui.label("Bore / keyway");
                        ui.horizontal(|ui| {
                            mm(ui, &mut g.bore, 0.0..=500.0);
                            mm(ui, &mut g.keyway, 0.0..=50.0);
                        });
                        ui.end_row();
                        ui.label("Second gear teeth");
                        ui.add(egui::DragValue::new(&mut self.gear2_teeth).range(0..=300)).tip("0 for just one gear");
                        ui.end_row();
                    });
                    let g = self.gear;
                    ui.weak(format!("Pitch Ø {:.2} mm, outside Ø {:.2} mm.", g.pitch_diameter(), g.outside_diameter()));
                    if self.gear2_teeth >= 4 {
                        let cd = g.module * (g.teeth + self.gear2_teeth) as f64 / 2.0;
                        ui.weak(format!("Mount the pair {cd:.2} mm apart (centre to centre); ratio {:.3}:1.", self.gear2_teeth as f64 / g.teeth as f64));
                    }
                }
                MakerTab::Sign => {
                    use er_geom::makers::SignShape;
                    let s = &mut self.sign;
                    egui::Grid::new("sign-grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.label("Shape");
                        egui::ComboBox::from_id_salt("sign-shape").selected_text(s.shape.label()).show_ui(ui, |ui| {
                            for shape in SignShape::ALL {
                                ui.selectable_value(&mut s.shape, shape, shape.label());
                            }
                        });
                        ui.end_row();
                        ui.label("Width × height");
                        ui.horizontal(|ui| {
                            mm(ui, &mut s.width, 10.0..=2000.0);
                            mm(ui, &mut s.height, 10.0..=2000.0);
                        });
                        ui.end_row();
                        if matches!(s.shape, SignShape::Rounded | SignShape::Plaque) {
                            ui.label("Corner");
                            mm(ui, &mut s.corner, 0.0..=200.0);
                            ui.end_row();
                        }
                        ui.label("Text");
                        ui.add(egui::TextEdit::multiline(&mut s.text).desired_rows(2).desired_width(220.0));
                        ui.end_row();
                        ui.label("Font");
                        egui::ComboBox::from_id_salt("sign-font").selected_text(s.font.as_str()).height(300.0).show_ui(ui, |ui| {
                            for f in families {
                                ui.selectable_value(&mut s.font, f.clone(), f);
                            }
                        });
                        ui.end_row();
                        ui.label("Text height (max)");
                        mm(ui, &mut s.text_height, 2.0..=500.0).tip("The text shrinks if it wouldn't fit");
                        ui.end_row();
                        ui.label("Border inset / width");
                        ui.horizontal(|ui| {
                            mm(ui, &mut s.border_inset, 0.0..=100.0);
                            mm(ui, &mut s.border_width, 0.0..=50.0).tip("0 for no border");
                        });
                        ui.end_row();
                        ui.label("Mounting holes");
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(&mut s.holes).range(0..=4));
                            ui.label("Ø");
                            mm(ui, &mut s.hole_diameter, 1.0..=30.0);
                            ui.label("in");
                            mm(ui, &mut s.hole_inset, 0.0..=100.0);
                        });
                        ui.end_row();
                        ui.checkbox(&mut s.edge_lit, "Edge-lit base");
                        ui.add_enabled_ui(s.edge_lit, |ui| {
                            ui.horizontal(|ui| {
                                ui.label("material");
                                mm(ui, &mut s.thickness, 1.0..=20.0);
                            });
                        });
                        ui.end_row();
                    });
                    ui.weak("The outline and holes go on a cut layer; the border and text on an engrave (Fill) layer.");
                }
                MakerTab::Box => {
                    let s = &mut self.spec;
                    egui::Grid::new("box-grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.label("Width × depth × height");
                        ui.horizontal(|ui| {
                            mm(ui, &mut s.width, 5.0..=2000.0);
                            mm(ui, &mut s.depth, 5.0..=2000.0);
                            mm(ui, &mut s.height, 5.0..=2000.0);
                        });
                        ui.end_row();
                        ui.label("Measured");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut s.inside, true, "Inside");
                            ui.radio_value(&mut s.inside, false, "Outside");
                        });
                        ui.end_row();
                        ui.label("Lid");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut s.style, BoxStyle::Closed, "Closed");
                            ui.radio_value(&mut s.style, BoxStyle::OpenTop, "Open top");
                        });
                        ui.end_row();
                        ui.label("Material thickness");
                        mm(ui, &mut s.thickness, 0.5..=30.0);
                        ui.end_row();
                        ui.label("Finger width");
                        mm(ui, &mut s.finger, 2.0..=200.0).tip("Adjusted per edge so every edge has a whole, odd number of fingers");
                        ui.end_row();
                        ui.label("Kerf");
                        ui.add(egui::DragValue::new(&mut s.kerf).range(0.0..=1.0).speed(0.005).suffix(" mm"))
                            .tip("Width of the laser cut. Parts grow by half of it so joints are snug. Use a material test or a cut-and-measure to find it (often 0.05–0.2 mm).");
                        ui.end_row();
                    });
                    for note in er_geom::boxgen::fit_notes(&self.spec) {
                        ui.colored_label(ui.visuals().warn_fg_color, format!("⚠ {note}"));
                    }
                }
                MakerTab::Puzzle => {
                    let p = &mut self.puzzle;
                    egui::Grid::new("puzzle-grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.label("Width × height");
                        ui.horizontal(|ui| {
                            mm(ui, &mut p.width, 10.0..=2000.0);
                            mm(ui, &mut p.height, 10.0..=2000.0);
                        });
                        ui.end_row();
                        ui.label("Pieces across × down");
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(&mut p.cols).range(1..=60));
                            ui.label("×");
                            ui.add(egui::DragValue::new(&mut p.rows).range(1..=60));
                            ui.weak(format!("= {} pieces", p.cols * p.rows));
                        });
                        ui.end_row();
                        ui.label("Knob size");
                        let mut pct = p.knob * 100.0;
                        if ui.add(egui::Slider::new(&mut pct, 60.0..=140.0).suffix(" %")).changed() {
                            p.knob = pct / 100.0;
                        }
                        ui.end_row();
                        ui.label("Corner radius");
                        mm(ui, &mut p.corner, 0.0..=50.0);
                        ui.end_row();
                        ui.label("Layout");
                        ui.horizontal(|ui| {
                            if ui.button("Shuffle").tip("A different arrangement of knobs").clicked() {
                                p.seed = p.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) >> 1;
                            }
                            ui.weak(format!("#{}", p.seed % 10_000));
                        });
                        ui.end_row();
                    });
                    ui.weak(if self.place_at.is_some() { "Placed over the selected shape: engrave a photo there, then cut the puzzle." } else { "Tip: select a photo first to cut it into a puzzle." });
                }
                MakerTab::Hinge => {
                    egui::Grid::new("hinge-grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.label("Area width × height");
                        ui.horizontal(|ui| {
                            mm(ui, &mut self.hinge_size.0, 5.0..=2000.0);
                            mm(ui, &mut self.hinge_size.1, 5.0..=2000.0);
                        });
                        ui.end_row();
                        ui.label("Cut length");
                        mm(ui, &mut self.hinge_cut, 1.0..=500.0);
                        ui.end_row();
                        ui.label("Bridge between cuts");
                        mm(ui, &mut self.hinge_bridge, 0.5..=50.0);
                        ui.end_row();
                        ui.label("Line spacing");
                        mm(ui, &mut self.hinge_spacing, 0.3..=50.0).tip("Closer lines bend more easily but are weaker");
                        ui.end_row();
                    });
                    ui.weak("Cuts run up and down; the material bends left–right. Place the pattern over the part of a panel that should flex.");
                }
            }
            let result = self.parts(max_width);
            self.message = match &result {
                Ok(parts) => format!("{} part(s)", parts.len()),
                Err(e) => e.clone(),
            };
            ui.weak(&self.message);
            out = ok_cancel(ui, "Create", result.is_ok());
        });
        out
    }
}
// --- Warp and simplify (live preview) -------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShapeEdit {
    Warp { kind: er_geom::warp::Warp, amount: f64 },
    Simplify { tolerance: f64, smooth: bool },
}

/// Edits the selected shapes live: the document shows the result while the dialog is open,
/// and Cancel puts the originals back.
pub struct ShapeEditDialog {
    pub edit: ShapeEdit,
    /// The shapes as they were when the dialog opened.
    pub originals: Vec<er_doc::Shape>,
    /// The settings last applied to the document.
    pub applied: Option<ShapeEdit>,
    pub info: String,
}

impl ShapeEditDialog {
    pub fn new(edit: ShapeEdit, originals: Vec<er_doc::Shape>) -> Self {
        Self { edit, originals, applied: None, info: String::new() }
    }

    /// The edited version of each original (id, new path).
    pub fn results(&self) -> Vec<(u64, er_geom::BezPath)> {
        let area = self.originals.iter().filter_map(|s| s.bounds()).reduce(|a, b| a.union(b));
        self.originals
            .iter()
            .map(|s| {
                let path = s.world_path();
                let new = match self.edit {
                    ShapeEdit::Warp { kind, amount } => area.map(|a| er_geom::warp::warp(&path, a, kind, amount)).unwrap_or(path),
                    ShapeEdit::Simplify { tolerance, smooth } => er_geom::warp::simplify(&path, tolerance, smooth),
                };
                (s.id, new)
            })
            .collect()
    }

    pub fn ui(&mut self, ctx: &egui::Context) -> Option<Outcome> {
        let mut out = None;
        let title = match self.edit {
            ShapeEdit::Warp { .. } => "Warp",
            ShapeEdit::Simplify { .. } => "Simplify / Smooth",
        };
        window(ctx, title).show(ctx, |ui| {
            match &mut self.edit {
                ShapeEdit::Warp { kind, amount } => {
                    ui.horizontal(|ui| {
                        for k in er_geom::warp::Warp::ALL {
                            ui.selectable_value(kind, k, k.label());
                        }
                    });
                    let mut pct = *amount * 100.0;
                    if ui.add(egui::Slider::new(&mut pct, -100.0..=100.0).suffix(" %").text("Amount")).changed() {
                        *amount = pct / 100.0;
                    }
                    ui.weak(match kind {
                        er_geom::warp::Warp::Arch => "Bends the selection into an arch (negative sags).",
                        er_geom::warp::Warp::Bulge => "Swells the middle sideways (negative pinches).",
                        er_geom::warp::Warp::Taper => "Top wider than the bottom (negative: narrower): perspective, or tapered tumblers.",
                        er_geom::warp::Warp::Wave => "A wave along the width.",
                        er_geom::warp::Warp::Bridge => "The bottom edge bows up (negative: down); the top stays straight.",
                        er_geom::warp::Warp::Flag => "A wave that grows towards the right, like a flag.",
                        er_geom::warp::Warp::Barrel => "Swells out from the centre like a fisheye lens (negative pinches in).",
                        er_geom::warp::Warp::TunaCan => "Wrapped round a can on its side; the amount is how far round it goes.",
                        er_geom::warp::Warp::TitleCrawl => "Recedes towards the top, like film titles rolling away.",
                        er_geom::warp::Warp::Rays => "Fans out from a point above (negative: the other way).",
                        er_geom::warp::Warp::Rotate3d => "Turned about the upright axis, in perspective (negative: the other way).",
                    });
                }
                ShapeEdit::Simplify { tolerance, smooth } => {
                    ui.add(egui::Slider::new(tolerance, 0.01..=5.0).logarithmic(true).suffix(" mm").text("Tolerance"))
                        .tip("Points closer than this to a straight line are removed");
                    ui.checkbox(smooth, "Smooth into curves");
                }
            }
            ui.weak(&self.info);
            out = ok_cancel(ui, "OK", true);
        });
        out
    }
}
// --- Copy along path --------------------------------------------------------------

pub struct CopyAlongDialog {
    pub count: usize,
    pub rotate: bool,
}

impl Default for CopyAlongDialog {
    fn default() -> Self {
        Self { count: 8, rotate: true }
    }
}

impl CopyAlongDialog {
    pub fn ui(&mut self, ctx: &egui::Context) -> Option<Outcome> {
        let mut out = None;
        window(ctx, "Copy Along Path").show(ctx, |ui| {
            ui.weak("Copies the selected objects evenly along the largest selected shape.");
            ui.horizontal(|ui| {
                ui.label("Copies");
                ui.add(egui::DragValue::new(&mut self.count).range(1..=1000));
            });
            ui.checkbox(&mut self.rotate, "Rotate copies to follow the path");
            out = ok_cancel(ui, "Copy", self.count > 0);
        });
        out
    }
}
