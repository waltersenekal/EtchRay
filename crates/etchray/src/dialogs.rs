//! Modal-style tool windows: text, arrays, offset, material test and job preview.

use std::collections::BTreeSet;

use er_doc::{Layer, LayerMode};
use er_geom::Point;
use er_io::fonts::FontLibrary;
use er_job::{Job, JobLayer, JobPath};
use eframe::egui::{self, Color32, Stroke};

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
            ui.label("Space between").on_hover_text("Pair kerning: adjust the gap between two particular letters");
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
            if !self.style.kerning.is_empty() && ui.small_button("Reset all").on_hover_text("Remove every pair adjustment").clicked() {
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
                            if r.on_hover_text(format!("{c}  U+{:04X}", c as u32)).clicked() {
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
            ui.selectable_value(&mut chosen, Kind::Top, "◠ Arc over").on_hover_text("Around the top of a circle, reading clockwise");
            ui.selectable_value(&mut chosen, Kind::Bottom, "◡ Arc under").on_hover_text("Along the bottom of a circle, letters upright");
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
                    ui.radio_value(&mut s.kind, TraceKind::Outline, "Outlines").on_hover_text("Closed outlines round the dark areas, to cut or fill");
                    ui.radio_value(&mut s.kind, TraceKind::CentreLine, "Centre lines").on_hover_text("One stroke along the middle of each line: line art engraved once instead of outlined");
                });
                ui.end_row();
                ui.label("Trace");
                ui.horizontal(|ui| {
                    if ui.radio(!s.subject, "Dark areas").clicked() && s.subject {
                        s.subject = false;
                        s.threshold = 0.5;
                    }
                    if ui.radio(s.subject, "Object on a plain background").on_hover_text("For a photo of a real thing: the background is found from the picture's edges and left out").clicked() && !s.subject {
                        s.subject = true;
                        s.threshold = 0.15;
                    }
                });
                ui.end_row();
                if s.subject {
                    ui.label("Background tolerance").on_hover_text("How different from the background the object must be. Raise it if shadows or texture are traced as part of the object.");
                    ui.add(egui::Slider::new(&mut s.threshold, 0.02..=0.6));
                } else {
                    ui.label("Threshold").on_hover_text("Pixels darker than this are traced");
                    ui.horizontal(|ui| {
                        ui.add(egui::Slider::new(&mut s.threshold, 0.05..=0.95));
                        if ui.button("Auto").on_hover_text("The level that best splits this picture into dark and light").clicked()
                            && let Ok(t) = er_job::auto_threshold(shape)
                        {
                            s.threshold = t;
                        }
                    });
                }
                ui.end_row();
                ui.label("Curves");
                ui.checkbox(&mut s.smooth, "Smooth curves").on_hover_text("Smooth curves with sharp corners kept. Off: straight lines along the pixels (for pixel art).");
                ui.end_row();
                ui.label("Accuracy");
                ui.add(egui::Slider::new(&mut s.tolerance, 0.01..=2.0).logarithmic(true).suffix(" mm")).on_hover_text("How far the lines may stray from the picture: larger is smoother, with fewer points");
                ui.end_row();
                ui.label("Ignore smaller than");
                ui.add(egui::Slider::new(&mut s.min_area, 0.0..=50.0).suffix(" mm²"));
                ui.end_row();
                if s.kind == TraceKind::Outline {
                    ui.label("");
                    ui.checkbox(&mut s.outer_only, "Outside edges only").on_hover_text("Leave out holes: just the outer shape, e.g. for a cut line round a picture");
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
                ui.radio_value(&mut self.true_shape, true, "True shape").on_hover_text("Packs by the real outlines: parts tuck into each other's curves and notches, and small parts go inside holes");
                ui.radio_value(&mut self.true_shape, false, "Bounding box").on_hover_text("Rows of rectangles: fastest, but wastes material around odd shapes");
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
                    .on_hover_text("Smaller steps find tighter fits but take longer");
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
                            Problem::Overlap | Problem::Outside => None,
                        };
                        match fix {
                            Some((label, about)) => {
                                if ui.button(label).on_hover_text(about).clicked() {
                                    out = Some(CheckAction::Fix(f.problem, f.shapes.clone()));
                                }
                            }
                            None => {
                                ui.label("");
                            }
                        }
                        if ui.button("Ignore").on_hover_text("Hide this warning for this design (saved with the project; Undo brings it back)").clicked() {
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
                .on_hover_text(format!("{}\n\nDouble-click to zoom in on this spot.", issue.message));
            let show = hint.double_clicked();
            ui.horizontal(|ui| {
                if ui.button("Show").on_hover_text("Zoom in on this spot and select the shapes").clicked() {
                    out = Some(CheckAction::ShowOutline(Box::new(issue.clone())));
                }
                if let Some(label) = issue.fix_label()
                    && ui.button(format!("Fix: {label}")).on_hover_text("Repair the highlighted outline").clicked()
                {
                    out = Some(CheckAction::FixOutline(Box::new(issue.clone())));
                }
                if ui.button("Ignore").on_hover_text("Hide this warning for this design (saved with the project; Undo brings it back)").clicked() {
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

pub struct MaterialTest {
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

impl Default for MaterialTest {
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

impl MaterialTest {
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
        centered(ctx, "Test patterns").collapsible(false).resizable(false).show(ctx, |ui| {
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
                        ui.label(format!("{interval:.3} mm")).on_hover_text("From the machine's spot size and overlap");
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
                        ui.label(format!("{:.1} – {:.1} mm", y0, y1.min(b.y))).on_hover_text("The part of the design in this section, measured down from the top of the bed");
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
                    ui.checkbox(&mut self.fill_window, "Fill window").on_hover_text("Make the preview fill the whole EtchRay window");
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
                if ui.button(play).on_hover_text("Simulate the job: the head moves along the job as the laser would").clicked() {
                    if !self.playing && self.progress >= 1.0 {
                        self.progress = 0.0;
                    }
                    self.playing = !self.playing;
                }
                if ui.button("■ Stop").on_hover_text("Stop and go back to the start").clicked() {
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
                }).response.on_hover_text("Simulation speed");
                ui.monospace(format!("{} / {}", format_clock(self.progress as f64 * self.stats.seconds), format_clock(self.stats.seconds)));
            });
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.realistic, false, "Lines");
                ui.selectable_value(&mut self.realistic, true, "Realistic").on_hover_text("The job burned into a material; darkness follows each layer's power, speed and passes");
                if self.realistic {
                    egui::ComboBox::from_id_salt("preview-material").selected_text(self.material.label()).show_ui(ui, |ui| {
                        for m in er_job::render::Material::ALL {
                            ui.selectable_value(&mut self.material, m, m.label());
                        }
                    });
                } else {
                    ui.checkbox(&mut self.show_travel, "Show travel");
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
            if left && self.rotary.is_some() {
                let delta = response.drag_delta();
                let d = if delta.x.abs() > delta.y.abs() { delta.x } else { delta.y };
                self.rotary_turn -= d * 0.012;
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            } else if right || (left && self.rotary.is_none()) || response.dragged_by(egui::PointerButton::Middle) {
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
            }
            if self.rotary.is_some() {
                self.draw_rotary(ui, rect, scrubbing, &moment, now);
            } else if self.realistic {
                self.draw_realistic(ui, rect, area, scrubbing, &moment, now);
            } else {
                self.draw_lines(ui, rect, area, scrubbing, &moment, now);
            }
            ui.horizontal(|ui| {
                if ui.button("Fit view").on_hover_text("Show the whole job (or double-click the picture)").clicked() {
                    self.view = PreviewView::default();
                    self.rotary_turn = 0.0;
                }
                if self.rotary.is_some() {
                    ui.weak("Scroll to zoom · left-drag to turn the cylinder · right-drag to move");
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
                            .on_hover_text("Tooth size: pitch diameter ÷ teeth. Gears must share a module to mesh.");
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
                        ui.add(egui::DragValue::new(&mut self.gear2_teeth).range(0..=300)).on_hover_text("0 for just one gear");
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
                        mm(ui, &mut s.text_height, 2.0..=500.0).on_hover_text("The text shrinks if it wouldn't fit");
                        ui.end_row();
                        ui.label("Border inset / width");
                        ui.horizontal(|ui| {
                            mm(ui, &mut s.border_inset, 0.0..=100.0);
                            mm(ui, &mut s.border_width, 0.0..=50.0).on_hover_text("0 for no border");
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
                        mm(ui, &mut s.finger, 2.0..=200.0).on_hover_text("Adjusted per edge so every edge has a whole, odd number of fingers");
                        ui.end_row();
                        ui.label("Kerf");
                        ui.add(egui::DragValue::new(&mut s.kerf).range(0.0..=1.0).speed(0.005).suffix(" mm"))
                            .on_hover_text("Width of the laser cut. Parts grow by half of it so joints are snug. Use a material test or a cut-and-measure to find it (often 0.05–0.2 mm).");
                        ui.end_row();
                    });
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
                            if ui.button("Shuffle").on_hover_text("A different arrangement of knobs").clicked() {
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
                        mm(ui, &mut self.hinge_spacing, 0.3..=50.0).on_hover_text("Closer lines bend more easily but are weaker");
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
                        .on_hover_text("Points closer than this to a straight line are removed");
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
