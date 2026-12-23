//! Design plans: build a document for each machine, check the fit, estimate and preview.
//!
//! A plan is the read-only half of "Send to Farm". It stores one immutable design snapshot, builds
//! each machine's job with that machine's bed, origin and travel speed, and reports what the
//! desktop needs before anything is queued. Committing a plan into jobs is the next slice.

use crate::config::{DriverKind, MachineConfig};
use crate::farm::now_string;
use crate::store::{Store, StoredBuilt, StoredJob, StoredPlan};
use er_doc::Document;
use er_geom::{Point, Rect};
use er_job::render::{render, Material, Picture};
use er_job::{BuildOptions, Job, MachineConfig as JobMachine};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Long side of a preview, in pixels. Enough to judge a layout, small enough to send over a LAN.
const PREVIEW_PIXELS: f64 = 900.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MachinePlan {
    pub machine_id: String,
    pub machine_name: String,
    /// The whole design lands inside this machine's bed.
    pub fit: bool,
    /// Machine-space bounds in mm: `[x0, y0, x1, y1]`.
    pub bounds: Option<[f64; 4]>,
    pub estimate_s: f64,
    pub cut_mm: f64,
    pub travel_mm: f64,
    /// Layers the build left out, and anything else the operator should know.
    pub warnings: Vec<String>,
    /// URL of the PNG preview, when one could be rendered.
    pub preview: Option<String>,
    /// Set when this machine cannot run the design at all.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub created_by: String,
    pub machines: Vec<MachinePlan>,
    /// The stored `.etchray` snapshot; not part of the API response. Kept for persistence.
    #[serde(skip)]
    #[allow(dead_code)]
    pub design: PathBuf,
    /// The built machine-space jobs, kept for the commit step.
    #[serde(skip)]
    built: Vec<BuiltMachine>,
}

#[derive(Debug, Clone)]
struct BuiltMachine {
    cfg: MachineConfig,
    job: Job,
    estimate_s: f64,
    fit: bool,
    error: Option<String>,
    preview: Option<String>,
}

impl Plan {
    /// The plan in the shape the store keeps: the machine reports plus each built job.
    fn stored(&self) -> StoredPlan {
        StoredPlan {
            id: self.id.clone(),
            name: self.name.clone(),
            created_at: self.created_at.clone(),
            created_by: self.created_by.clone(),
            machines: self.machines.clone(),
            built: self
                .built
                .iter()
                .map(|built| StoredBuilt {
                    cfg: built.cfg.clone(),
                    job: StoredJob::from_job(&built.job),
                    estimate_s: built.estimate_s,
                    fit: built.fit,
                    error: built.error.clone(),
                    preview: built.preview.clone(),
                })
                .collect(),
        }
    }

    /// Rebuilds a plan from the store. The design snapshot stays in the jobs folder next to the
    /// database, so only its path is reconstructed.
    fn from_stored(stored: StoredPlan, dir: &Path) -> Self {
        let design = dir.join(&stored.id).join("design.etchray");
        Self {
            id: stored.id,
            name: stored.name,
            created_at: stored.created_at,
            created_by: stored.created_by,
            machines: stored.machines,
            design,
            built: stored
                .built
                .into_iter()
                .map(|built| BuiltMachine {
                    cfg: built.cfg,
                    job: built.job.into_job(),
                    estimate_s: built.estimate_s,
                    fit: built.fit,
                    error: built.error,
                    preview: built.preview,
                })
                .collect(),
        }
    }
}

/// One machine's ready-to-queue job, as handed out by [`Plans::commit_sources`].
pub struct CommitSource {
    pub machine_id: String,
    pub cfg: MachineConfig,
    pub job: Job,
    pub estimate_s: f64,
    pub fit: bool,
    pub error: Option<String>,
    pub preview: Option<String>,
}

pub struct Plans {
    dir: PathBuf,
    plans: Mutex<HashMap<String, Plan>>,
    store: Option<Arc<Store>>,
}

impl Plans {
    pub fn new(data: &Path, store: Option<Arc<Store>>) -> Result<Self, String> {
        let dir = data.join("jobs");
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let mut plans = HashMap::new();
        if let Some(store) = &store {
            match store.load_plans() {
                Ok(stored) => {
                    for plan in stored {
                        plans.insert(plan.id.clone(), Plan::from_stored(plan, &dir));
                    }
                }
                // A corrupt or unreadable database must not stop the farm from starting; losing
                // the plans only loses the ability to re-commit old designs.
                Err(error) => eprintln!("etchrayd: cannot load plans: {error}"),
            }
        }
        Ok(Self { dir, plans: Mutex::new(plans), store })
    }

    /// Builds and previews the design for every machine, then stores the snapshot.
    pub fn create(&self, doc: &Document, name: &str, created_by: &str, configs: &[MachineConfig]) -> Result<Plan, String> {
        let id = format!("plan-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let dir = self.dir.join(&id);
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let design = dir.join("design.etchray");
        std::fs::write(&design, doc.to_json().map_err(|e| format!("cannot save the design: {e}"))?)
            .map_err(|e| format!("cannot write {}: {e}", design.display()))?;

        let mut machines = Vec::new();
        let mut built_jobs = Vec::new();
        for cfg in configs {
            let mut built = build_for(doc, cfg);
            if built.plan.error.is_none()
                && let Err(error) = write_preview(&built.job, cfg, &dir, &id, &mut built.plan)
            {
                built.plan.error = Some(error);
                built.plan.preview = None;
            }
            built_jobs.push(BuiltMachine {
                cfg: cfg.clone(),
                job: built.job,
                estimate_s: built.plan.estimate_s,
                fit: built.plan.fit,
                error: built.plan.error.clone(),
                preview: built.plan.preview.clone(),
            });
            machines.push(built.plan);
        }

        let plan = Plan { id, name: name.to_string(), created_at: now_string(), created_by: created_by.to_string(), machines, design, built: built_jobs };
        if let Some(store) = &self.store
            && let Err(error) = store.save_plan(&plan.stored())
        {
            eprintln!("etchrayd: cannot save plan {}: {error}", plan.id);
        }
        self.plans.lock().unwrap_or_else(|p| p.into_inner()).insert(plan.id.clone(), plan.clone());
        Ok(plan)
    }

    /// The plan's name and each machine's built job, for committing it into the queue.
    pub fn commit_sources(&self, id: &str) -> Option<(String, Vec<CommitSource>)> {
        let plans = self.plans.lock().unwrap_or_else(|p| p.into_inner());
        let plan = plans.get(id)?;
        let sources = plan
            .built
            .iter()
            .map(|b| CommitSource {
                machine_id: b.cfg.id.clone(),
                cfg: b.cfg.clone(),
                job: b.job.clone(),
                estimate_s: b.estimate_s,
                fit: b.fit,
                error: b.error.clone(),
                preview: b.preview.clone(),
            })
            .collect();
        Some((plan.name.clone(), sources))
    }

    /// The preview file for one machine, only if that machine is part of the plan.
    pub fn preview_path(&self, plan: &str, machine: &str) -> Option<PathBuf> {
        let plans = self.plans.lock().unwrap_or_else(|p| p.into_inner());
        let plan = plans.get(plan)?;
        let entry = plan.machines.iter().find(|m| m.machine_id == machine && m.preview.is_some())?;
        if entry.machine_id.contains('/') || entry.machine_id.contains("..") {
            return None;
        }
        Some(self.dir.join(&plan.id).join(format!("{machine}.png")))
    }
}

struct Built {
    plan: MachinePlan,
    job: Job,
}

fn build_for(doc: &Document, cfg: &MachineConfig) -> Built {
    let mut plan = MachinePlan {
        machine_id: cfg.id.clone(),
        machine_name: cfg.name.clone(),
        fit: false,
        bounds: None,
        estimate_s: 0.0,
        cut_mm: 0.0,
        travel_mm: 0.0,
        warnings: Vec::new(),
        preview: None,
        error: None,
    };
    let mut job = er_job::build(doc, None, BuildOptions { grayscale: cfg.driver == DriverKind::Grbl, fill_interval: None });
    for (index, reason) in &job.skipped {
        plan.warnings.push(format!("layer {index} was left out: {reason}"));
    }
    let Some(bounds) = job.bounds() else {
        plan.error = Some("the design has nothing this machine can cut".into());
        return Built { plan, job };
    };

    let (fit, machine_bounds) = fit_check(bounds, cfg);
    plan.fit = fit;
    plan.bounds = Some(machine_bounds);
    if !fit {
        plan.warnings.push(format!(
            "the design reaches outside the {}×{} mm bed",
            round(cfg.bed[0]),
            round(cfg.bed[1])
        ));
    }

    // The drivers send the job's points straight to the controller, so map the built design into
    // machine coordinates here, once, before it is estimated, previewed, stored or queued.
    map_job_to_machine(&mut job, cfg);
    let stats = job.stats(Point::ORIGIN, cfg.rapid_speed);
    plan.cut_mm = stats.cut_mm;
    plan.travel_mm = stats.travel_mm;
    plan.estimate_s = stats.seconds;
    Built { plan, job }
}

/// Maps every path point of a built job from design coordinates (origin top-left, Y down) to
/// machine coordinates for the machine's configured origin corner.
pub(crate) fn map_job_to_machine(job: &mut Job, cfg: &MachineConfig) {
    let mapper = mapper(cfg);
    for layer in &mut job.layers {
        for path in &mut layer.paths {
            for point in &mut path.points {
                let (x, y) = mapper.to_machine(*point);
                *point = Point::new(x, y);
            }
        }
    }
}

/// Maps a design-space bounding box to machine space and tests it against the bed.
fn fit_check((a, b): (Point, Point), cfg: &MachineConfig) -> (bool, [f64; 4]) {
    let mapper = mapper(cfg);
    let (ax, ay) = mapper.to_machine(a);
    let (bx, by) = mapper.to_machine(b);
    let bounds = [ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)];
    let eps = 0.01;
    let fit = bounds[0] >= -eps && bounds[1] >= -eps && bounds[2] <= cfg.bed[0] + eps && bounds[3] <= cfg.bed[1] + eps;
    (fit, bounds)
}

fn mapper(cfg: &MachineConfig) -> JobMachine {
    JobMachine { bed: (cfg.bed[0], cfg.bed[1]), origin: cfg.origin, rapid_speed: cfg.rapid_speed }
}

fn write_preview(job: &Job, cfg: &MachineConfig, dir: &Path, plan_id: &str, plan: &mut MachinePlan) -> Result<(), String> {
    // `job` is already in machine coordinates (see `build_for`), the same coordinates the drivers use.
    let area = Rect::new(0.0, 0.0, cfg.bed[0].max(1.0), cfg.bed[1].max(1.0));
    let px_per_mm = (PREVIEW_PIXELS / cfg.bed[0].max(cfg.bed[1]).max(1.0)).clamp(0.25, 8.0);
    let moment = job.moment(Point::ORIGIN, cfg.rapid_speed, 1.0);
    let picture = render(job, area, px_per_mm, Material::Plywood, &moment);
    let file = dir.join(format!("{}.png", cfg.id));
    std::fs::write(&file, encode_png(&picture)?).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    plan.preview = Some(format!("/api/v1/plans/{plan_id}/{}.png", cfg.id));
    Ok(())
}

fn encode_png(picture: &Picture) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, picture.width as u32, picture.height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| format!("cannot encode the preview: {e}"))?;
        writer.write_image_data(&picture.rgb).map_err(|e| format!("cannot encode the preview: {e}"))?;
    }
    Ok(bytes)
}

fn round(value: f64) -> String {
    if (value - value.round()).abs() < 0.05 { format!("{}", value.round() as i64) } else { format!("{value:.1}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use er_doc::ShapeKind;
    use er_geom::{Affine, Vec2};
    use er_job::OriginCorner;

    fn machine(origin: OriginCorner, bed: [f64; 2]) -> MachineConfig {
        MachineConfig { id: "m".into(), name: "Machine".into(), origin, bed, ..MachineConfig::default() }
    }

    fn sample_document() -> Document {
        let mut doc = Document::default();
        // Bounds 25..65 mm in X and 20..40 mm in Y (a rectangle centred on 45, 30).
        doc.add_shape(ShapeKind::Rect { width: 40.0, height: 20.0, corner_radius: 0.0 }, Affine::translate(Vec2::new(45.0, 30.0)), 0);
        doc
    }

    #[test]
    fn the_origin_corner_maps_the_design_onto_the_bed() {
        let top_right = machine(OriginCorner::TopRight, [300.0, 200.0]);
        let (fit, bounds) = fit_check((Point::new(0.0, 0.0), Point::new(100.0, 50.0)), &top_right);
        assert!(fit);
        assert_eq!(bounds, [200.0, 0.0, 300.0, 50.0]);

        let bottom_left = machine(OriginCorner::BottomLeft, [300.0, 200.0]);
        let (fit, bounds) = fit_check((Point::new(0.0, 0.0), Point::new(100.0, 50.0)), &bottom_left);
        assert!(fit);
        assert_eq!(bounds, [0.0, 150.0, 100.0, 200.0]);

        let too_wide = fit_check((Point::new(0.0, 0.0), Point::new(350.0, 50.0)), &top_right);
        assert!(!too_wide.0, "350 mm does not fit a 300 mm bed");
    }

    #[test]
    fn a_built_job_is_mapped_to_machine_coordinates_for_every_origin() {
        let doc = sample_document();
        let cases = [
            (OriginCorner::TopLeft, [25.0, 20.0, 65.0, 40.0]),
            (OriginCorner::TopRight, [235.0, 20.0, 275.0, 40.0]),
            (OriginCorner::BottomLeft, [25.0, 160.0, 65.0, 180.0]),
            (OriginCorner::BottomRight, [235.0, 160.0, 275.0, 180.0]),
        ];
        for (origin, expected) in cases {
            let cfg = machine(origin, [300.0, 200.0]);
            let built = build_for(&doc, &cfg);
            assert!(built.plan.fit, "{origin:?}");
            assert_eq!(built.plan.bounds, Some(expected), "{origin:?} plan bounds");
            let (min, max) = built.job.bounds().expect("built job has bounds");
            let got = [min.x, min.y, max.x, max.y];
            assert_eq!(got, expected, "{origin:?} job must use machine coordinates");
        }
    }

    #[test]
    fn a_preview_is_a_real_png() {
        let picture = Picture { width: 3, height: 2, rgb: vec![255; 3 * 2 * 3], area: Rect::new(0.0, 0.0, 1.0, 1.0) };
        let bytes = encode_png(&picture).expect("png");
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    }
}
