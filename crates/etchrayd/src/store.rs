//! SQLite persistence for the farm.
//!
//! The queues, the job history and the design plans used to live only in memory: a restart (or a
//! redeploy) forgot every queued job, every plan and every run time. This module keeps them in
//! `etchray.db` beside the rest of the data folder.
//!
//! The database is a cache of what the actors own, not a second source of truth: the running farm
//! writes a snapshot every couple of seconds, and a start reads it back. A job that was cutting
//! when the process stopped is restored as a failed job on the bed, so the machine has to be
//! cleared before anything else can start (the controller may still be moving).

use crate::config::MachineConfig;
use crate::plans::MachinePlan;
use er_geom::Point;
use er_job::{Job, JobLayer, JobPath};
use rusqlite::{OptionalExtension, params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

/// A job is stored with its built geometry, so a restart does not have to re-plan the design
/// (the machine may have been reconfigured in the meantime, and a queued job must not change).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredJob {
    pub layers: Vec<StoredLayer>,
    #[serde(default)]
    pub skipped: Vec<(usize, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredLayer {
    pub index: usize,
    pub settings: er_doc::Layer,
    pub paths: Vec<StoredPath>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredPath {
    pub points: Vec<[f64; 2]>,
    pub power: f32,
}

impl StoredJob {
    pub fn from_job(job: &Job) -> Self {
        Self {
            layers: job
                .layers
                .iter()
                .map(|layer| StoredLayer {
                    index: layer.index,
                    settings: layer.settings.clone(),
                    paths: layer
                        .paths
                        .iter()
                        .map(|path| StoredPath {
                            points: path.points.iter().map(|p| [p.x, p.y]).collect(),
                            power: path.power,
                        })
                        .collect(),
                })
                .collect(),
            skipped: job.skipped.clone(),
        }
    }

    pub fn into_job(self) -> Job {
        Job {
            layers: self
                .layers
                .into_iter()
                .map(|layer| JobLayer {
                    index: layer.index,
                    settings: layer.settings,
                    paths: layer
                        .paths
                        .into_iter()
                        .map(|path| JobPath {
                            points: path.points.into_iter().map(|[x, y]| Point::new(x, y)).collect(),
                            power: path.power,
                        })
                        .collect(),
                })
                .collect(),
            skipped: self.skipped,
        }
    }
}

/// One row of the `jobs` table: a queued, current or historical job.
///
/// The built geometry is immutable once a job is queued, so it lives in a separate table and is
/// only serialized for jobs the database does not already know. The summary fields change often
/// (progress) and are cheap to rewrite.
#[derive(Debug, Clone)]
pub struct JobRow {
    pub id: String,
    pub machine: String,
    /// -1 for the job on the bed, 0.. for the queue, 1000.. for history (newest first).
    pub place: i64,
    pub name: String,
    /// The `JobState` key (`queued`, `running`, …).
    pub state: String,
    pub duration_s: f64,
    pub progress: f64,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub preview: Option<String>,
    /// `None` when the geometry is already in `job_specs`, or when this is history: only the job
    /// on the bed and the queue need to be runnable after a restart.
    pub spec: Option<StoredJob>,
}

/// A stable description of a machine configuration, used to notice a change made while the server
/// was stopped. Connection-only edits also change it, which errs on the safe side.
pub fn fingerprint(cfg: &MachineConfig) -> String {
    serde_json::to_string(cfg).unwrap_or_default()
}

/// A plan, with each machine's built job, as it is kept for a restart.
#[derive(Debug, Clone)]
pub struct StoredPlan {
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub created_by: String,
    pub machines: Vec<MachinePlan>,
    pub built: Vec<StoredBuilt>,
}

#[derive(Debug, Clone)]
pub struct StoredBuilt {
    pub cfg: MachineConfig,
    pub job: StoredJob,
    pub estimate_s: f64,
    pub fit: bool,
    pub error: Option<String>,
    pub preview: Option<String>,
}

/// The farm database. Cheap to clone; SQLite serialises access internally.
#[derive(Clone)]
pub struct Store {
    connection: Arc<Mutex<Connection>>,
}

impl Store {
    /// Opens (or creates) `etchray.db` in the data folder.
    pub fn open(data: &Path) -> Result<Self, String> {
        let path = data.join("etchray.db");
        let mut connection = Connection::open(&path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| format!("cannot set the journal mode: {e}"))?;
        connection
            .pragma_update(None, "synchronous", "NORMAL")
            .map_err(|e| format!("cannot set synchronous: {e}"))?;
        connection
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS plans (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    created_at TEXT NOT NULL,
                    created_by TEXT NOT NULL,
                    machines TEXT NOT NULL,
                    built TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS jobs (
                    id TEXT PRIMARY KEY,
                    machine TEXT NOT NULL,
                    place INTEGER NOT NULL,
                    name TEXT NOT NULL,
                    state TEXT NOT NULL,
                    duration_s REAL NOT NULL,
                    progress REAL NOT NULL,
                    created_at TEXT NOT NULL,
                    started_at TEXT,
                    finished_at TEXT,
                    preview TEXT
                );
                CREATE INDEX IF NOT EXISTS jobs_machine ON jobs(machine, place);
                CREATE TABLE IF NOT EXISTS job_specs (
                    id TEXT PRIMARY KEY,
                    spec TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS machine_meta (
                    machine TEXT PRIMARY KEY,
                    config TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS meta (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );",
            )
            .map_err(|e| format!("cannot create the tables: {e}"))?;
        migrate_job_specs(&mut connection)?;
        Ok(Self { connection: Arc::new(Mutex::new(connection)) })
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.connection.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The ids whose built geometry is already stored. The farm checks this before serializing a
    /// job, so a large fill is not re-encoded every couple of seconds.
    pub fn known_specs(&self) -> Result<std::collections::HashSet<String>, String> {
        let connection = self.lock();
        let mut statement = connection.prepare("SELECT id FROM job_specs").map_err(|e| e.to_string())?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
        rows.collect::<Result<std::collections::HashSet<_>, _>>().map_err(|e| e.to_string())
    }

    /// The configuration each machine had when its queue was saved. A machine whose configuration
    /// changed while the server was stopped must not run jobs built for the old bed or origin.
    pub fn load_fingerprints(&self) -> Result<HashMap<String, String>, String> {
        let connection = self.lock();
        let mut statement = connection.prepare("SELECT machine, config FROM machine_meta").map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<HashMap<_, _>, _>>().map_err(|e| e.to_string())
    }

    /// Replaces the whole summary snapshot and adds geometry for jobs that do not have any yet.
    /// Called a few times a minute; the summary rows are small.
    pub fn save_jobs(&self, rows: &[JobRow], fingerprints: &HashMap<String, String>) -> Result<(), String> {
        let mut connection = self.lock();
        let transaction = connection.transaction().map_err(|e| e.to_string())?;
        transaction.execute("DELETE FROM jobs", []).map_err(|e| e.to_string())?;
        {
            let mut statement = transaction
                .prepare(
                    "INSERT INTO jobs
                     (id, machine, place, name, state, duration_s, progress, created_at, started_at, finished_at, preview)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                )
                .map_err(|e| e.to_string())?;
            for row in rows {
                statement
                    .execute(params![
                        row.id,
                        row.machine,
                        row.place,
                        row.name,
                        row.state,
                        row.duration_s,
                        row.progress,
                        row.created_at,
                        row.started_at,
                        row.finished_at,
                        row.preview,
                    ])
                    .map_err(|e| e.to_string())?;
            }
        }
        {
            let mut statement = transaction
                .prepare("INSERT OR REPLACE INTO job_specs (id, spec) VALUES (?1, ?2)")
                .map_err(|e| e.to_string())?;
            for row in rows {
                let Some(spec) = &row.spec else { continue };
                statement
                    .execute(params![row.id, serde_json::to_string(spec).map_err(|e| e.to_string())?])
                    .map_err(|e| e.to_string())?;
            }
        }
        // Only the bed and queue are reloaded as runnable jobs; drop history geometry, and geometry
        // for jobs that left the farm entirely.
        transaction
            .execute("DELETE FROM job_specs WHERE id NOT IN (SELECT id FROM jobs WHERE place < 1000)", [])
            .map_err(|e| e.to_string())?;
        transaction.execute("DELETE FROM machine_meta", []).map_err(|e| e.to_string())?;
        {
            let mut statement = transaction
                .prepare("INSERT INTO machine_meta (machine, config) VALUES (?1, ?2)")
                .map_err(|e| e.to_string())?;
            for (machine, config) in fingerprints {
                statement.execute(params![machine, config]).map_err(|e| e.to_string())?;
            }
        }
        transaction.commit().map_err(|e| e.to_string())
    }

    pub fn load_jobs(&self) -> Result<Vec<JobRow>, String> {
        let connection = self.lock();
        let mut statement = connection
            .prepare(
                "SELECT j.id, j.machine, j.place, j.name, j.state, j.duration_s, j.progress,
                        j.created_at, j.started_at, j.finished_at, j.preview, s.spec
                 FROM jobs j LEFT JOIN job_specs s ON s.id = j.id
                 ORDER BY j.machine, j.place",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |row| {
                let spec: Option<String> = row.get(11)?;
                Ok(JobRow {
                    id: row.get(0)?,
                    machine: row.get(1)?,
                    place: row.get(2)?,
                    name: row.get(3)?,
                    state: row.get(4)?,
                    duration_s: row.get(5)?,
                    progress: row.get(6)?,
                    created_at: row.get(7)?,
                    started_at: row.get(8)?,
                    finished_at: row.get(9)?,
                    preview: row.get(10)?,
                    spec: parse_json(spec)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    /// Inserts or updates one plan. Plans are immutable once created, so this is only ever called
    /// from `Plans::create`.
    pub fn save_plan(&self, plan: &StoredPlan) -> Result<(), String> {
        let machines = serde_json::to_string(&plan.machines).map_err(|e| e.to_string())?;
        let built: Vec<StoredBuiltJson> = plan.built.iter().map(StoredBuiltJson::from).collect();
        let built = serde_json::to_string(&built).map_err(|e| e.to_string())?;
        self.lock()
            .execute(
                "INSERT INTO plans (id, name, created_at, created_by, machines, built)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    created_at = excluded.created_at,
                    created_by = excluded.created_by,
                    machines = excluded.machines,
                    built = excluded.built",
                params![plan.id, plan.name, plan.created_at, plan.created_by, machines, built],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn load_plans(&self) -> Result<Vec<StoredPlan>, String> {
        let connection = self.lock();
        let mut statement = connection
            .prepare("SELECT id, name, created_at, created_by, machines, built FROM plans")
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |row| {
                let machines: String = row.get(4)?;
                let built: String = row.get(5)?;
                let machines: Vec<MachinePlan> = serde_json::from_str(&machines)
                    .map_err(|e| rusqlite::Error::InvalidColumnType(4, e.to_string(), rusqlite::types::Type::Text))?;
                let built: Vec<StoredBuiltJson> = serde_json::from_str(&built)
                    .map_err(|e| rusqlite::Error::InvalidColumnType(5, e.to_string(), rusqlite::types::Type::Text))?;
                Ok(StoredPlan {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    created_at: row.get(2)?,
                    created_by: row.get(3)?,
                    machines,
                    built: built.into_iter().map(StoredBuilt::from).collect(),
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }
}

const JOB_SPECS_MACHINE_SPACE: &str = "job_specs_machine_space";

/// v0.3.1 and earlier saved queued jobs in design coordinates. Old databases have no marker;
/// map those jobs once through the saved machine origin, then mark the database so the migration
/// never runs twice.
fn migrate_job_specs(connection: &mut Connection) -> Result<(), String> {
    let marker: Option<String> = connection
        .query_row("SELECT value FROM meta WHERE key = ?1", [JOB_SPECS_MACHINE_SPACE], |row| row.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    if marker.is_some() {
        return Ok(());
    }
    let transaction = connection.transaction().map_err(|e| e.to_string())?;
    let mut configs = HashMap::new();
    {
        let mut statement = transaction.prepare("SELECT machine, config FROM machine_meta").map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (machine, config) = row.map_err(|e| e.to_string())?;
            if let Ok(cfg) = serde_json::from_str::<MachineConfig>(&config) {
                configs.insert(machine, cfg);
            }
        }
    }
    let rows: Vec<(String, String, i64, String)> = {
        let mut statement = transaction
            .prepare(
                "SELECT j.id, j.machine, j.place, s.spec
                 FROM jobs j JOIN job_specs s ON s.id = j.id
                 WHERE j.place < 1000",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
    };
    for (id, machine, place, spec) in rows {
        let mapped = configs.get(&machine).and_then(|cfg| {
            serde_json::from_str::<StoredJob>(&spec).ok().map(|job| {
                let mut job = job.into_job();
                crate::plans::map_job_to_machine(&mut job, cfg);
                StoredJob::from_job(&job)
            })
        });
        let mapped = mapped.and_then(|job| serde_json::to_string(&job).ok());
        match mapped {
            Some(spec) => {
                transaction
                    .execute("UPDATE job_specs SET spec = ?1 WHERE id = ?2", params![spec, id])
                    .map_err(|e| e.to_string())?;
            }
            None => {
                // Without the saved machine origin the job cannot be mapped safely; drop its
                // geometry (and a queued job that would otherwise restore without a path).
                transaction.execute("DELETE FROM job_specs WHERE id = ?1", params![id]).map_err(|e| e.to_string())?;
                if place >= 0 {
                    transaction.execute("DELETE FROM jobs WHERE id = ?1", params![id]).map_err(|e| e.to_string())?;
                }
            }
        }
    }
    transaction
        .execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, 'machine')", [JOB_SPECS_MACHINE_SPACE])
        .map_err(|e| e.to_string())?;
    transaction.commit().map_err(|e| e.to_string())
}

fn parse_json<T: serde::de::DeserializeOwned>(text: Option<String>) -> rusqlite::Result<Option<T>> {
    match text {
        None => Ok(None),
        Some(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|error| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))),
    }
}

/// The on-disk shape of [`StoredBuilt`]; `Job` itself is not serializable, `StoredJob` is.
#[derive(Serialize, Deserialize)]
struct StoredBuiltJson {
    cfg: MachineConfig,
    job: StoredJob,
    estimate_s: f64,
    fit: bool,
    error: Option<String>,
    preview: Option<String>,
    /// Added after v0.3.1: older plan rows stored design-space jobs. Defaults to false and is
    /// mapped through `cfg.origin` when loaded, so existing plans are not cut in the wrong place.
    #[serde(default)]
    machine_space: bool,
}

impl From<&StoredBuilt> for StoredBuiltJson {
    fn from(built: &StoredBuilt) -> Self {
        Self {
            cfg: built.cfg.clone(),
            job: built.job.clone(),
            estimate_s: built.estimate_s,
            fit: built.fit,
            error: built.error.clone(),
            preview: built.preview.clone(),
            machine_space: true,
        }
    }
}

impl From<StoredBuiltJson> for StoredBuilt {
    fn from(built: StoredBuiltJson) -> Self {
        let StoredBuiltJson { cfg, job, estimate_s, fit, error, preview, machine_space } = built;
        let job = if machine_space {
            job
        } else {
            let mut job = job.into_job();
            crate::plans::map_job_to_machine(&mut job, &cfg);
            StoredJob::from_job(&job)
        };
        Self { cfg, job, estimate_s, fit, error, preview }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("etchray-store-{}", &uuid::Uuid::new_v4().simple().to_string()[..10]));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn layer() -> er_doc::Layer {
        let mut layer = er_doc::Layer::new(0);
        layer.name = "cut".into();
        layer.speed = 12.0;
        layer.max_power = 80.0;
        layer
    }

    #[test]
    fn jobs_survive_a_reopen() {
        let dir = temp_dir();
        let row = JobRow {
            id: "job-1".into(),
            machine: "m1".into(),
            place: -1,
            name: "Sign".into(),
            state: "running".into(),
            duration_s: 120.0,
            progress: 0.25,
            created_at: "2026-01-01T00:00:00Z".into(),
            started_at: Some("2026-01-01T00:01:00Z".into()),
            finished_at: None,
            preview: Some("/api/v1/plans/p1/m1.png".into()),
            spec: Some(StoredJob {
                layers: vec![StoredLayer {
                    index: 0,
                    settings: layer(),
                    paths: vec![StoredPath { points: vec![[1.0, 2.0], [3.0, 4.0]], power: 0.8 }],
                }],
                skipped: vec![(2, "image on a Ruida".into())],
            }),
        };
        {
            let store = Store::open(&dir).unwrap();
            let mut fingerprints = HashMap::new();
            fingerprints.insert("m1".to_string(), "cfg-1".to_string());
            store.save_jobs(std::slice::from_ref(&row), &fingerprints).unwrap();
            assert_eq!(store.load_fingerprints().unwrap()["m1"], "cfg-1");
        }
        let store = Store::open(&dir).unwrap();
        let loaded = store.load_jobs().unwrap();
        assert_eq!(store.load_fingerprints().unwrap()["m1"], "cfg-1");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, "job-1");
        assert_eq!(loaded[0].place, -1);
        assert_eq!(loaded[0].state, "running");
        let spec = loaded[0].spec.clone().expect("geometry").into_job();
        assert_eq!(spec.layers.len(), 1);
        assert_eq!(spec.layers[0].paths[0].points[1], Point::new(3.0, 4.0));
        assert_eq!(spec.layers[0].paths[0].power, 0.8);
        assert_eq!(spec.skipped, vec![(2, "image on a Ruida".to_string())]);
    }

    #[test]
    fn history_keeps_its_summary_but_drops_the_geometry() {
        let dir = temp_dir();
        let store = Store::open(&dir).unwrap();
        let mut row = JobRow {
            id: "job-1".into(),
            machine: "m1".into(),
            place: -1,
            name: "Sign".into(),
            state: "done".into(),
            duration_s: 10.0,
            progress: 1.0,
            created_at: "2026-01-01T00:00:00Z".into(),
            started_at: None,
            finished_at: None,
            preview: Some("/preview.png".into()),
            spec: Some(StoredJob { layers: vec![], skipped: vec![] }),
        };
        store.save_jobs(&[row.clone()], &HashMap::new()).unwrap();
        assert!(store.known_specs().unwrap().contains("job-1"));

        row.place = 1000;
        row.spec = None;
        store.save_jobs(&[row], &HashMap::new()).unwrap();
        assert!(!store.known_specs().unwrap().contains("job-1"));
        let loaded = store.load_jobs().unwrap();
        assert_eq!(loaded.len(), 1);
        assert!(loaded[0].spec.is_none());
        assert_eq!(loaded[0].state, "done");
    }

    #[test]
    fn saving_replaces_the_previous_snapshot() {
        let dir = temp_dir();
        let store = Store::open(&dir).unwrap();
        let row = |id: &str| JobRow {
            id: id.into(),
            machine: "m1".into(),
            place: 0,
            name: "N".into(),
            state: "queued".into(),
            duration_s: 1.0,
            progress: 0.0,
            created_at: "now".into(),
            started_at: None,
            finished_at: None,
            preview: None,
            spec: Some(StoredJob { layers: vec![], skipped: vec![] }),
        };
        store.save_jobs(&[row("a"), row("b")], &HashMap::new()).unwrap();
        store.save_jobs(&[row("b")], &HashMap::new()).unwrap();
        let loaded = store.load_jobs().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, "b");
    }

    #[test]
    fn plans_and_built_jobs_survive_a_reopen() {
        let dir = temp_dir();
        let plan = StoredPlan {
            id: "plan-1".into(),
            name: "Sign".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            created_by: "walter".into(),
            machines: vec![MachinePlan {
                machine_id: "m1".into(),
                machine_name: "Laser".into(),
                fit: true,
                bounds: Some([0.0, 0.0, 100.0, 50.0]),
                estimate_s: 42.0,
                cut_mm: 100.0,
                travel_mm: 10.0,
                warnings: vec![],
                preview: Some("/api/v1/plans/plan-1/m1.png".into()),
                error: None,
            }],
            built: vec![StoredBuilt {
                cfg: MachineConfig { id: "m1".into(), name: "Laser".into(), ..MachineConfig::default() },
                job: StoredJob {
                    layers: vec![StoredLayer { index: 0, settings: layer(), paths: vec![] }],
                    skipped: vec![],
                },
                estimate_s: 42.0,
                fit: true,
                error: None,
                preview: Some("/api/v1/plans/plan-1/m1.png".into()),
            }],
        };
        {
            let store = Store::open(&dir).unwrap();
            store.save_plan(&plan).unwrap();
        }
        let store = Store::open(&dir).unwrap();
        let loaded = store.load_plans().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, "plan-1");
        assert_eq!(loaded[0].machines[0].machine_id, "m1");
        assert_eq!(loaded[0].built[0].cfg.id, "m1");
        assert!(loaded[0].built[0].fit);
        assert_eq!(loaded[0].built[0].job.layers[0].settings.speed, 12.0);
    }

    #[test]
    fn legacy_queued_jobs_are_mapped_only_once_when_the_database_is_upgraded() {
        let dir = temp_dir();
        let cfg = MachineConfig { id: "m1".into(), name: "Machine".into(), bed: [300.0, 200.0], origin: er_job::OriginCorner::BottomLeft, ..MachineConfig::default() };
        let row = JobRow {
            id: "job-old".into(),
            machine: "m1".into(),
            place: 0,
            name: "Old".into(),
            state: "queued".into(),
            duration_s: 1.0,
            progress: 0.0,
            created_at: "2026-01-01T00:00:00Z".into(),
            started_at: None,
            finished_at: None,
            preview: None,
            spec: Some(StoredJob {
                layers: vec![StoredLayer {
                    index: 0,
                    settings: layer(),
                    paths: vec![StoredPath { points: vec![[25.0, 20.0], [65.0, 40.0]], power: 1.0 }],
                }],
                skipped: vec![],
            }),
        };
        {
            let store = Store::open(&dir).unwrap();
            let fingerprints = HashMap::from([("m1".to_string(), serde_json::to_string(&cfg).unwrap())]);
            store.save_jobs(&[row], &fingerprints).unwrap();
            // Simulate a database written before the coordinate-space marker existed.
            store.lock().execute("DELETE FROM meta WHERE key = ?1", [JOB_SPECS_MACHINE_SPACE]).unwrap();
        }
        let store = Store::open(&dir).unwrap();
        let loaded = store.load_jobs().unwrap();
        assert_eq!(loaded[0].spec.as_ref().unwrap().layers[0].paths[0].points, vec![[25.0, 180.0], [65.0, 160.0]]);
        drop(store);
        let store = Store::open(&dir).unwrap();
        let again = store.load_jobs().unwrap();
        assert_eq!(again[0].spec.as_ref().unwrap().layers[0].paths[0].points, vec![[25.0, 180.0], [65.0, 160.0]]);
    }

    #[test]
    fn legacy_plan_jobs_are_mapped_to_machine_coordinates_when_loaded() {
        let old = StoredBuiltJson {
            cfg: MachineConfig { id: "m1".into(), name: "Machine".into(), bed: [300.0, 200.0], origin: er_job::OriginCorner::BottomLeft, ..MachineConfig::default() },
            job: StoredJob {
                layers: vec![StoredLayer {
                    index: 0,
                    settings: layer(),
                    paths: vec![StoredPath { points: vec![[25.0, 20.0], [65.0, 40.0]], power: 1.0 }],
                }],
                skipped: vec![],
            },
            estimate_s: 1.0,
            fit: true,
            error: None,
            preview: None,
            machine_space: false,
        };
        let loaded: StoredBuilt = old.into();
        let points = &loaded.job.layers[0].paths[0].points;
        assert_eq!(points, &vec![[25.0, 180.0], [65.0, 160.0]]);
    }
}
