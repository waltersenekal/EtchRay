//! Print and Cut window: registration marks around the design, measured mark centres, and fitting
//! the design onto the printed sheet (see `er_geom::printcut`).

use crate::tips::Tip;
use er_doc::Document;
use er_geom::Point;
use er_geom::printcut::{self, FitMode};
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum ModeChoice {
    #[default]
    Auto,
    Rigid,
    Similar,
    Affine,
}

impl ModeChoice {
    fn effective(self, marks: usize) -> FitMode {
        match self {
            ModeChoice::Auto => if marks >= 3 { FitMode::Affine } else { FitMode::Rigid },
            ModeChoice::Rigid => FitMode::Rigid,
            ModeChoice::Similar => FitMode::Similar,
            ModeChoice::Affine => FitMode::Affine,
        }
    }
}

pub enum PrintCutAction {
    /// Replace the registration marks with three marks around the design or selection.
    PlaceMarks { places: [Point; 3], size: f64 },
    /// Remove all registration marks.
    RemoveMarks,
    /// Move the head to a design point (absolute bed coordinates).
    MoveTo(Point),
    /// Apply the fitted placement to the design.
    ApplyFit { transform: er_geom::Affine, absolute: bool },
}

pub struct PrintCut {
    pub open: bool,
    size: f64,
    margin: f64,
    mode: ModeChoice,
    absolute: bool,
    /// Measured mark centres in design (bed) coordinates, by shape id.
    measured: HashMap<u64, Point>,
    status: String,
}

impl Default for PrintCut {
    fn default() -> Self {
        Self { open: false, size: 6.0, margin: 4.0, mode: ModeChoice::Auto, absolute: true, measured: HashMap::new(), status: String::new() }
    }
}

fn marks(doc: &Document) -> Vec<&er_doc::Shape> {
    let mut out: Vec<_> = doc.shapes.iter().filter(|s| s.registration.is_some()).collect();
    out.sort_by_key(|s| s.registration);
    out
}

fn mark_center(shape: &er_doc::Shape) -> Option<Point> {
    let b = shape.bounds()?;
    Some(Point::new((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0))
}

fn f2(v: f64) -> String {
    format!("{v:.2}")
}

impl PrintCut {
    pub fn ui(
        &mut self,
        ctx: &egui::Context,
        doc: &Document,
        selection: &BTreeSet<u64>,
        bed: (f64, f64),
        head: Option<Point>,
        connected: bool,
    ) -> Option<PrintCutAction> {
        if !self.open {
            return None;
        }
        let mut out = None;
        let mut open = true;
        let mut close = false;
        let all_marks = marks(doc);
        let mark_ids: BTreeSet<u64> = all_marks.iter().map(|s| s.id).collect();
        // Design bounds: the selected non-mark shapes, or every non-mark shape.
        let selected_bounds = doc.bounds_of(selection.iter().copied().filter(|id| !mark_ids.contains(id)));
        let design_bounds = selected_bounds.or_else(|| doc.bounds_of(doc.shapes.iter().filter(|s| s.registration.is_none()).map(|s| s.id)));
        let measuring_selection = selected_bounds.is_some();

        crate::dialogs::centered(ctx, "Print and Cut").open(&mut open).resizable(false).auto_sized().show(ctx, |ui| {
            ui.set_width(640.0);
            ui.weak("Print the design with registration marks, put the sheet flat on the bed, measure the mark centres with the laser head, then align the design to the print.");
            ui.separator();
            ui.strong("1. Registration marks");
            ui.horizontal(|ui| {
                ui.label("Diameter");
                ui.add(egui::DragValue::new(&mut self.size).range(2.0..=30.0).speed(0.5).suffix(" mm"));
                ui.label("Distance from design");
                ui.add(egui::DragValue::new(&mut self.margin).range(0.0..=50.0).speed(0.5).suffix(" mm"));
            });
            ui.horizontal(|ui| {
                let tip = if measuring_selection { "Place three L-shaped marks around the selected design" } else { "Place three L-shaped marks around the whole design" };
                if ui.button("Place marks").tip(tip).clicked()
                    && let Some(b) = design_bounds
                {
                    let places = printcut::mark_places(b, self.size, self.margin, bed);
                    self.measured.clear();
                    out = Some(PrintCutAction::PlaceMarks { places, size: self.size });
                }
                if ui.add_enabled(!all_marks.is_empty(), egui::Button::new("Remove marks")).tip("Remove the registration marks from the drawing").clicked() {
                    self.measured.clear();
                    out = Some(PrintCutAction::RemoveMarks);
                }
                ui.weak(format!("{} mark(s) on the page{}", all_marks.len(), if measuring_selection { "; marks go around the selection" } else { "" }));
            });
            ui.weak("Marks are printed/exported with the design but never sent to the laser. Export SVG or DXF and print at 100% (actual size), not \"fit to page\".");
            ui.separator();
            ui.strong("2. Measure the printed marks");
            let head_text = match head {
                Some(p) => format!("Head at X {}  Y {}", f2(p.x), f2(p.y)),
                None => "Head position unknown (connect the controller)".into(),
            };
            ui.label(head_text);
            if all_marks.is_empty() {
                ui.weak("No registration marks yet. Place marks first.");
            } else {
                egui::Grid::new("printcut-marks").num_columns(5).spacing([8.0, 4.0]).striped(true).show(ui, |ui| {
                    ui.weak("Mark");
                    ui.weak("In the design (mm)");
                    ui.weak("Measured on the bed (mm)");
                    ui.weak("");
                    ui.weak("");
                    ui.end_row();
                    for shape in &all_marks {
                        let Some(center) = mark_center(shape) else { continue };
                        ui.label(format!("#{}", shape.registration.unwrap_or(0)));
                        ui.label(format!("{} / {}", f2(center.x), f2(center.y)));
                        let measured = self.measured.get(&shape.id).copied();
                        if let Some(p) = measured {
                            ui.label(format!("{} / {}", f2(p.x), f2(p.y)));
                        } else {
                            ui.weak("not measured");
                        }
                        ui.horizontal(|ui| {
                            let target = measured.unwrap_or(center);
                            if ui.add_enabled(connected, egui::Button::new("Move head").small()).tip("Move the head to this mark's design position, or to the measured point once set").clicked() {
                                out = Some(PrintCutAction::MoveTo(target));
                            }
                            if ui.add_enabled(head.is_some(), egui::Button::new("Use head").small()).tip("Take the current head position as the centre of this mark").clicked()
                                && let Some(p) = head
                            {
                                self.measured.insert(shape.id, p);
                            }
                        });
                        if ui.add_enabled(measured.is_some(), egui::Button::new("×").small()).tip("Forget this measurement").clicked() {
                            self.measured.remove(&shape.id);
                        }
                        ui.end_row();
                    }
                });
                if connected {
                    ui.weak("Jog the head to the centre of each printed mark from the Move panel, then click Use head.");
                }
            }
            ui.separator();
            ui.strong("3. Align the design");
            let pairs: Vec<(Point, Point)> = all_marks
                .iter()
                .filter_map(|s| {
                    let src = mark_center(s)?;
                    let dst = *self.measured.get(&s.id)?;
                    Some((src, dst))
                })
                .collect();
            let mode = self.mode.effective(pairs.len());
            let fit = (pairs.len() >= mode.min_marks()).then(|| {
                let src: Vec<Point> = pairs.iter().map(|p| p.0).collect();
                let dst: Vec<Point> = pairs.iter().map(|p| p.1).collect();
                printcut::fit_transform(&src, &dst, mode)
            }).flatten();
            ui.horizontal(|ui| {
                ui.label("Fit");
                egui::ComboBox::from_id_salt("printcut-mode").selected_text(match self.mode {
                    ModeChoice::Auto => "Automatic",
                    ModeChoice::Rigid => FitMode::Rigid.label(),
                    ModeChoice::Similar => FitMode::Similar.label(),
                    ModeChoice::Affine => FitMode::Affine.label(),
                }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.mode, ModeChoice::Auto, "Automatic (2 marks: rigid, 3+: affine)");
                    ui.selectable_value(&mut self.mode, ModeChoice::Rigid, FitMode::Rigid.label());
                    ui.selectable_value(&mut self.mode, ModeChoice::Similar, FitMode::Similar.label());
                    ui.selectable_value(&mut self.mode, ModeChoice::Affine, FitMode::Affine.label());
                });
                ui.checkbox(&mut self.absolute, "Start jobs from absolute coordinates").tip("Print and Cut needs the design to land exactly where it is on the bed");
            });
            if all_marks.is_empty() {
                ui.label("Place registration marks and measure at least two of them.");
            } else if pairs.len() < mode.min_marks() {
                ui.label(format!("Measure {} more mark(s) for this fit.", mode.min_marks() - pairs.len()));
            } else if let Some(fit) = &fit {
                let warn = ui.visuals().warn_fg_color;
                if fit.max_err > 1.0 {
                    ui.colored_label(warn, format!("Residual error {:.2} mm: check the measurements and the print quality.", fit.max_err));
                }
                if let Some(ratio) = fit.dist_ratio
                    && (ratio - 1.0).abs() > 0.003
                {
                    ui.colored_label(warn, format!("The printed marks are {:.1}% apart from the design; was the sheet printed scaled?", (ratio - 1.0) * 100.0));
                }
                ui.label(format!("Rotation {:.2}° · Scale {:.2}% · Largest residual {:.2} mm", fit.angle, fit.scale * 100.0, fit.max_err));
            } else {
                ui.colored_label(ui.visuals().warn_fg_color, "The measured marks are too close together or on a line; measure them again.");
            }
            if !self.status.is_empty() {
                ui.weak(&self.status);
            }
            ui.separator();
            ui.horizontal(|ui| {
                let align = ui.add_enabled(fit.is_some(), egui::Button::new(egui::RichText::new("Align design").strong())).tip("Move, rotate and scale the whole drawing so its printed marks land on the measured positions");
                if align.clicked()
                    && let Some(fit) = fit
                {
                    self.measured.clear();
                    out = Some(PrintCutAction::ApplyFit { transform: fit.transform, absolute: self.absolute });
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
        self.open = open && !close;
        out
    }
}
