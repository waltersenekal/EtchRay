//! The farm: machines, their queues, the Start gate and the real driver threads.
//!
//! Each machine is a handle plus an actor task. The actor owns the queue and the safety states;
//! the driver thread (`real.rs`) owns the controller connection and reports events.

use crate::config::{serial_port_of, DriverKind, MachineConfig, StartAuthority};
use crate::real::{Driver, DriverCmd, DriverEvent, JobSpec};
use crate::store::{JobRow, Store, StoredJob};
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc};

/// How long a connection or the start of a job may take before it is treated as failed.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const PREPARE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineState {
    Offline,
    Connecting,
    Idle,
    /// Connected to a controller that is moving, but not for a job this server started (a restart
    /// during a cut, or a job loaded at the machine). Locked until the controller goes idle, then
    /// it becomes a bed that needs clearing.
    Occupied,
    AwaitingLoad,
    Preparing,
    Running,
    Paused,
    AwaitingUnload,
    Error,
}

impl MachineState {
    pub fn label(self) -> &'static str {
        match self {
            MachineState::Offline => "offline",
            MachineState::Connecting => "connecting",
            MachineState::Idle => "idle",
            MachineState::Occupied => "controller busy",
            MachineState::AwaitingLoad => "waiting for Start",
            MachineState::Preparing => "preparing",
            MachineState::Running => "running",
            MachineState::Paused => "paused",
            MachineState::AwaitingUnload => "waiting for the bed to be cleared",
            MachineState::Error => "in error",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    AwaitingLoad,
    Preparing,
    Running,
    Paused,
    Done,
    Failed,
    Cancelled,
}

impl JobState {
    /// The name used in the database (the API already serialises the same snake_case names).
    pub fn key(self) -> &'static str {
        match self {
            JobState::Queued => "queued",
            JobState::AwaitingLoad => "awaiting_load",
            JobState::Preparing => "preparing",
            JobState::Running => "running",
            JobState::Paused => "paused",
            JobState::Done => "done",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "queued" => JobState::Queued,
            "awaiting_load" => JobState::AwaitingLoad,
            "preparing" => JobState::Preparing,
            "running" => JobState::Running,
            "paused" => JobState::Paused,
            "done" => JobState::Done,
            "failed" => JobState::Failed,
            "cancelled" => JobState::Cancelled,
            _ => return None,
        })
    }
}

/// A job in a machine's queue. `spec` is the built job in machine mm, ready for the driver;
/// `paths` is the same geometry flattened for the console's bed drawing.
pub struct Job {
    pub id: String,
    pub machine_id: String,
    pub name: String,
    pub state: JobState,
    pub spec: er_job::Job,
    pub paths: Vec<Vec<(f64, f64)>>,
    /// The PNG preview of this design, when it came from a plan.
    pub preview: Option<String>,
    pub duration_s: f64,
    progress: f64,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

impl Job {
    /// A job built from a committed plan; `spec` is already in machine coordinates.
    pub fn from_plan(id: String, machine_id: String, name: String, spec: er_job::Job, duration_s: f64, preview: Option<String>) -> Self {
        let paths = spec
            .layers
            .iter()
            .flat_map(|layer| layer.paths.iter().map(|path| path.points.iter().map(|p| (p.x, p.y)).collect()))
            .collect();
        Self {
            id,
            machine_id,
            name,
            state: JobState::Queued,
            spec,
            paths,
            preview,
            duration_s: duration_s.max(0.0),
            progress: 0.0,
            created_at: now_string(),
            started_at: None,
            finished_at: None,
        }
    }

    /// Rebuilds a job from the database. Its built geometry is kept, so a restart does not have to
    /// re-plan a design that was already queued.
    fn restore(row: JobRow) -> Self {
        let spec = row.spec.map(StoredJob::into_job).unwrap_or_default();
        let paths = spec
            .layers
            .iter()
            .flat_map(|layer| layer.paths.iter().map(|path| path.points.iter().map(|p| (p.x, p.y)).collect()))
            .collect();
        Self {
            id: row.id,
            machine_id: row.machine,
            name: row.name,
            state: JobState::from_key(&row.state).unwrap_or(JobState::Failed),
            spec,
            paths,
            preview: row.preview,
            duration_s: row.duration_s.max(0.0),
            progress: row.progress.clamp(0.0, 1.0),
            created_at: row.created_at,
            started_at: row.started_at,
            finished_at: row.finished_at,
        }
    }

    fn row(&self, place: i64, include_spec: bool) -> JobRow {
        JobRow {
            id: self.id.clone(),
            machine: self.machine_id.clone(),
            place,
            name: self.name.clone(),
            state: self.state.key().to_string(),
            duration_s: self.duration_s,
            progress: self.progress,
            created_at: self.created_at.clone(),
            started_at: self.started_at.clone(),
            finished_at: self.finished_at.clone(),
            preview: self.preview.clone(),
            spec: include_spec.then(|| StoredJob::from_job(&self.spec)),
        }
    }

    fn set_progress(&mut self, fraction: f64) {
        self.progress = fraction.clamp(0.0, 1.0);
    }

    /// Where to end the run time of a job that was interrupted by a restart. Using the last known
    /// progress keeps a long server outage out of the history.
    fn interrupted_finished_at(&self) -> String {
        let Some(start) = self.started_at.as_deref().and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok()) else {
            return now_string();
        };
        let run_ms = (self.duration_s.max(0.0) * self.progress.clamp(0.0, 1.0) * 1000.0) as i64;
        (start + chrono::Duration::milliseconds(run_ms)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    }

    /// How long the job has actually run: measured from the timestamps once it is over, and from
    /// the estimate while it is still going.
    fn elapsed_s(&self) -> f64 {
        let measured = || {
            let start = self.started_at.as_deref().and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())?;
            let end = match self.finished_at.as_deref() {
                Some(value) => chrono::DateTime::parse_from_rfc3339(value).ok()?,
                None => chrono::Utc::now().fixed_offset(),
            };
            Some((end - start).num_milliseconds() as f64 / 1000.0)
        };
        match self.state {
            JobState::Done | JobState::Cancelled | JobState::Failed => measured().unwrap_or(self.duration_s).max(0.0),
            _ => (self.duration_s * self.progress).max(0.0),
        }
    }

    fn summary(&self) -> JobSummary {
        let progress = match self.state {
            JobState::Queued | JobState::AwaitingLoad | JobState::Preparing => 0.0,
            JobState::Done => 1.0,
            _ => self.progress.clamp(0.0, 1.0),
        };
        let elapsed = self.elapsed_s();
        JobSummary {
            id: self.id.clone(),
            name: self.name.clone(),
            state: self.state,
            progress,
            elapsed_s: elapsed,
            duration_s: self.duration_s,
            remaining_s: (self.duration_s - elapsed).max(0.0),
            preview: self.preview.clone(),
            created_at: self.created_at.clone(),
        }
    }

    fn detail(&self) -> JobDetail {
        JobDetail {
            summary: self.summary(),
            machine_id: self.machine_id.clone(),
            paths: self.paths.clone(),
            started_at: self.started_at.clone(),
            finished_at: self.finished_at.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct JobSummary {
    pub id: String,
    pub name: String,
    pub state: JobState,
    pub progress: f64,
    pub elapsed_s: f64,
    pub duration_s: f64,
    pub remaining_s: f64,
    /// PNG preview of the design, when the job came from a plan.
    pub preview: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct JobDetail {
    #[serde(flatten)]
    pub summary: JobSummary,
    pub machine_id: String,
    pub paths: Vec<Vec<(f64, f64)>>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MachineSnapshot {
    pub id: String,
    pub name: String,
    /// The stored configuration, so the admin form can edit it without another request.
    pub config: MachineConfig,
    pub driver: &'static str,
    pub driver_label: &'static str,
    pub connection: String,
    pub state: MachineState,
    pub connected: bool,
    pub bed: [f64; 2],
    pub x: f64,
    pub y: f64,
    pub machine_state: String,
    pub message: String,
    pub service_lock: Option<String>,
    pub start_authority: &'static str,
    pub end_reported: bool,
    pub max_queue: usize,
    pub current: Option<JobSummary>,
    pub queue: Vec<JobSummary>,
    pub recent: Vec<JobSummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerInfo {
    pub version: &'static str,
    pub uptime_s: u64,
    pub bind: String,
    pub public_url: Option<String>,
    pub now: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct FarmSnapshot {
    pub server: ServerInfo,
    pub machines: Vec<MachineSnapshot>,
}

/// Commands accepted by a machine actor.
pub enum Cmd {
    Connect,
    Disconnect,
    Jog(f64, f64),
    Home,
    Start(String),
    Pause,
    Resume,
    Stop,
    Unload,
    Skip,
    Cancel(String),
    /// Move a queued job one place up (-1) or down (1).
    Move(String, i32),
    Lock(Option<String>),
    Enqueue(Box<Job>),
}

/// Restores one machine, dropping a queue that was built for a different configuration. The job on
/// the bed and the history are kept: the bed still has to be cleared by a person, and history is
/// just a record.
fn restore_machine(cfg: &MachineConfig, rows: Vec<JobRow>, previous: Option<&String>) -> RestoredState {
    let mut state = RestoredState::from_rows(rows);
    if let Some(previous) = previous
        && previous != &crate::store::fingerprint(cfg)
    {
        let dropped = state.drop_queue();
        if dropped > 0 {
            eprintln!(
                "etchrayd: {} changed while the server was stopped; {} queued job(s) were not restored. Plan and queue them again.",
                cfg.id, dropped
            );
        }
    }
    state
}

/// A machine's queue and history as read back from the database at startup.
#[derive(Default)]
pub struct RestoredState {
    current: Option<Job>,
    queue: Vec<Job>,
    recent: Vec<Job>,
}

impl RestoredState {
    /// Drops the restoreable queue, keeping the job on the bed (which still locks the machine until
    /// it is unloaded) and the history.
    fn drop_queue(&mut self) -> usize {
        let dropped = self.queue.len();
        self.queue.clear();
        dropped
    }

    /// Splits the rows of one machine into the job on the bed, the queue and the history.
    fn from_rows(mut rows: Vec<JobRow>) -> Self {
        rows.sort_by_key(|row| row.place);
        let mut state = Self::default();
        let mut queue = Vec::new();
        for row in rows {
            let place = row.place;
            let job = Job::restore(row);
            if place < 0 {
                state.current = Some(job);
            } else if place >= 1000 {
                // Newest first: place 1000 is the most recent run.
                state.recent.push(job);
            } else {
                queue.push((place, job));
            }
        }
        queue.sort_by_key(|(place, _)| *place);
        state.queue = queue.into_iter().map(|(_, job)| job).collect();
        state
    }
}

struct Inner {
    cfg: MachineConfig,
    driver: Driver,
    state: MachineState,
    connected: bool,
    x: f64,
    y: f64,
    remote_state: String,
    message: String,
    service_lock: Option<String>,
    current: Option<String>,
    queue: VecDeque<String>,
    jobs: HashMap<String, Job>,
    recent: Vec<String>,
    deadline: Option<Instant>,
}

impl Inner {
    fn new(cfg: MachineConfig, driver: Driver, now: Instant, restored: RestoredState) -> Self {
        let mut inner = Self {
            state: MachineState::Offline,
            connected: false,
            x: 0.0,
            y: 0.0,
            remote_state: String::new(),
            message: "Not connected".into(),
            service_lock: None,
            current: None,
            queue: VecDeque::new(),
            jobs: HashMap::new(),
            recent: Vec::new(),
            deadline: None,
            cfg,
            driver,
        };
        inner.restore(restored);
        if inner.cfg.auto_connect {
            inner.driver.send(DriverCmd::Connect);
            inner.state = MachineState::Connecting;
            inner.deadline = Some(now + CONNECT_TIMEOUT);
            inner.message = format!("Connecting to {}…", inner.cfg.connection());
        }
        inner
    }

    /// Puts the rows read from the database back into the queue. A job that was preparing, running
    /// or paused when the process stopped cannot be resumed by the new process: the controller is
    /// moving on its own, so the job becomes failed and the bed must be cleared before the next
    /// start. A job that was only waiting for Start stays waiting for Start.
    fn restore(&mut self, restored: RestoredState) {
        if let Some(mut job) = restored.current {
            if matches!(job.state, JobState::Queued) {
                job.state = JobState::AwaitingLoad;
            }
            if matches!(job.state, JobState::Preparing | JobState::Running | JobState::Paused) {
                job.state = JobState::Failed;
                job.finished_at = Some(job.interrupted_finished_at());
            }
            self.current = Some(job.id.clone());
            self.jobs.insert(job.id.clone(), job);
        }
        for mut job in restored.queue {
            job.state = JobState::Queued;
            self.queue.push_back(job.id.clone());
            self.jobs.insert(job.id.clone(), job);
        }
        for mut job in restored.recent {
            if !matches!(job.state, JobState::Done | JobState::Cancelled | JobState::Failed) {
                job.state = JobState::Failed;
                job.finished_at.get_or_insert_with(now_string);
            }
            self.recent.push(job.id.clone());
            self.jobs.insert(job.id.clone(), job);
        }
        // The queue already came back in order; no promotion happens until the controller reports
        // itself idle, so a bed that is still moving is never reused.
    }

    /// The rows to write for this machine: -1 for the job on the bed, the queue in order, then the
    /// history (1000 = most recent).
    fn persist_rows(&self, known: &HashSet<String>) -> Vec<JobRow> {
        let mut rows = Vec::new();
        let mut push = |id: &str, place: i64| {
            if let Some(job) = self.jobs.get(id) {
                // The built geometry never changes after the job is queued; only encode it once.
                rows.push(job.row(place, !known.contains(id)));
            }
        };
        if let Some(id) = &self.current {
            push(id, -1);
        }
        for (index, id) in self.queue.iter().enumerate() {
            push(id, index as i64);
        }
        for (index, id) in self.recent.iter().enumerate() {
            // History only needs its summary and preview; keeping the geometry would fill the
            // database with old fills that can never be run again.
            if let Some(job) = self.jobs.get(id) {
                rows.push(job.row(1000 + index as i64, false));
            }
        }
        rows
    }

    fn busy(&self) -> bool {
        matches!(self.state, MachineState::Preparing | MachineState::Running | MachineState::Paused)
    }

    fn apply(&mut self, cmd: Cmd, now: Instant) {
        match cmd {
            Cmd::Connect => self.connect(now),
            Cmd::Disconnect => self.disconnect(),
            Cmd::Jog(dx, dy) => self.jog(dx, dy),
            Cmd::Home => self.home(),
            Cmd::Start(id) => self.start(&id, now),
            Cmd::Pause => self.pause(),
            Cmd::Resume => self.resume(),
            Cmd::Stop => self.stop(),
            Cmd::Unload => self.unload(),
            Cmd::Skip => self.skip(),
            Cmd::Cancel(id) => self.cancel(&id),
            Cmd::Move(id, delta) => self.move_job(&id, delta),
            Cmd::Lock(message) => {
                self.service_lock = message.filter(|m| !m.trim().is_empty());
                if let Some(m) = &self.service_lock {
                    self.message = format!("Locked: {m}");
                } else {
                    self.message = "Unlocked".into();
                }
            }
            Cmd::Enqueue(job) => self.enqueue(*job),
        }
    }

    fn connect(&mut self, now: Instant) {
        if self.busy() {
            self.message = "Stop the job before reconnecting".into();
            return;
        }
        self.driver.send(DriverCmd::Connect);
        self.connected = false;
        self.state = MachineState::Connecting;
        self.deadline = Some(now + CONNECT_TIMEOUT);
        self.message = format!("Connecting to {}…", self.cfg.connection());
    }

    fn disconnect(&mut self) {
        if self.state == MachineState::Offline {
            return;
        }
        if let Some(job) = self.current_job_mut()
            && matches!(job.state, JobState::Preparing | JobState::Running | JobState::Paused)
        {
            job.state = JobState::Failed;
            job.finished_at = Some(job.interrupted_finished_at());
        }
        self.driver.send(DriverCmd::Disconnect);
        self.connected = false;
        self.state = MachineState::Offline;
        self.deadline = None;
        self.remote_state.clear();
        self.message = "Disconnected".into();
    }

    fn jog(&mut self, dx: f64, dy: f64) {
        if self.service_lock.is_some() {
            self.message = "Machine is locked; jogging is disabled".into();
            return;
        }
        if !self.connected {
            self.message = "Not connected".into();
            return;
        }
        if !matches!(self.state, MachineState::Idle | MachineState::AwaitingLoad | MachineState::AwaitingUnload) {
            self.message = "Jogging is only possible when the machine is not cutting".into();
            return;
        }
        self.driver.send(DriverCmd::Jog(dx, dy));
        self.message = format!("Jogging by {dx:.1}, {dy:.1} mm");
    }

    fn home(&mut self) {
        if self.service_lock.is_some() {
            self.message = "Machine is locked; homing is disabled".into();
            return;
        }
        if !self.connected {
            self.message = "Not connected".into();
            return;
        }
        if !matches!(self.state, MachineState::Idle | MachineState::AwaitingLoad | MachineState::AwaitingUnload) {
            self.message = "Homing is only possible when the machine is not cutting".into();
            return;
        }
        self.driver.send(DriverCmd::Home);
        self.message = "Homing…".into();
    }

    fn start(&mut self, job_id: &str, now: Instant) {
        if let Some(lock) = &self.service_lock {
            self.message = format!("Machine is locked: {lock}");
            return;
        }
        if self.cfg.start_authority == StartAuthority::Button {
            self.message = "This machine starts only from its hardware button".into();
            return;
        }
        if !self.connected {
            self.message = "Not connected".into();
            return;
        }
        if self.state != MachineState::AwaitingLoad || self.current.as_deref() != Some(job_id) {
            self.message = "No job is waiting to start".into();
            return;
        }
        let Some(job) = self.jobs.get(job_id) else { return };
        let spec = JobSpec { layers: job.spec.clone(), duration: job.duration_s };
        if !self.driver.send(DriverCmd::Run(spec)) {
            self.state = MachineState::Error;
            self.message = "The driver is not accepting commands".into();
            return;
        }
        if let Some(job) = self.jobs.get_mut(job_id) {
            job.state = JobState::Preparing;
            job.set_progress(0.0);
            job.started_at = Some(now_string());
        }
        self.state = MachineState::Preparing;
        self.deadline = Some(now + PREPARE_TIMEOUT);
        self.message = "Preparing…".into();
    }

    fn pause(&mut self) {
        if self.state != MachineState::Running {
            self.message = "Only a running job can be paused".into();
            return;
        }
        self.driver.send(DriverCmd::Pause);
        if let Some(job) = self.current_job_mut() {
            job.state = JobState::Paused;
        }
        self.state = MachineState::Paused;
        self.message = "Paused".into();
    }

    fn resume(&mut self) {
        if self.state != MachineState::Paused {
            self.message = "The job is not paused".into();
            return;
        }
        self.driver.send(DriverCmd::Resume);
        if let Some(job) = self.current_job_mut() {
            job.state = JobState::Running;
        }
        self.state = MachineState::Running;
        self.message = "Running".into();
    }

    fn stop(&mut self) {
        if !matches!(self.state, MachineState::Preparing | MachineState::Running | MachineState::Paused) {
            self.message = "No running job to stop".into();
            return;
        }
        self.driver.send(DriverCmd::Stop);
        if let Some(job) = self.current_job_mut() {
            job.state = JobState::Cancelled;
            job.finished_at = Some(now_string());
        }
        self.state = MachineState::AwaitingUnload;
        self.deadline = None;
        self.message = "Stopped — clear the bed, then Unload".into();
    }

    fn unload(&mut self) {
        if self.state != MachineState::AwaitingUnload {
            self.message = "There is nothing to unload".into();
            return;
        }
        self.retire_current();
        self.state = MachineState::Idle;
        self.message = "Bed clear".into();
        self.promote();
    }

    fn skip(&mut self) {
        if self.state != MachineState::AwaitingLoad {
            self.message = "No waiting job to skip".into();
            return;
        }
        if let Some(job) = self.current_job_mut() {
            job.state = JobState::Cancelled;
            job.finished_at = Some(now_string());
        }
        self.retire_current();
        self.state = MachineState::Idle;
        self.message = "Skipped".into();
        self.promote();
    }

    fn cancel(&mut self, id: &str) {
        if let Some(pos) = self.queue.iter().position(|q| q == id) {
            self.queue.remove(pos);
            if let Some(job) = self.jobs.get_mut(id) {
                job.state = JobState::Cancelled;
                job.finished_at = Some(now_string());
            }
            self.message = "Queued job cancelled".into();
            return;
        }
        if self.current.as_deref() == Some(id) {
            if self.state == MachineState::AwaitingLoad {
                self.skip();
            } else {
                self.message = "Stop the job instead of cancelling it".into();
            }
            return;
        }
        self.message = "Job not found".into();
    }

    /// Reorders a queued job. The job on the bed keeps its place until it is done or skipped.
    fn move_job(&mut self, id: &str, delta: i32) {
        let Some(position) = self.queue.iter().position(|queued| queued == id) else {
            self.message = "Only queued jobs can be moved".into();
            return;
        };
        let target = position as i32 + delta;
        if target < 0 || target as usize >= self.queue.len() {
            return;
        }
        self.queue.swap(position, target as usize);
        self.message = "Queue reordered".into();
    }

    fn enqueue(&mut self, job: Job) {
        if self.jobs.contains_key(&job.id) {
            return;
        }
        let id = job.id.clone();
        self.jobs.insert(id.clone(), job);
        if self.queue.len() >= self.cfg.max_queue {
            if let Some(job) = self.jobs.get_mut(&id) {
                job.state = JobState::Cancelled;
                job.finished_at = Some(now_string());
            }
            self.message = "Queue is full".into();
            return;
        }
        self.queue.push_back(id);
        if self.state == MachineState::Idle && self.current.is_none() && self.connected {
            self.promote();
        }
    }

    /// Moves the next queued job to the bed and asks for a human Start.
    fn promote(&mut self) {
        if !self.connected || self.current.is_some() || self.state != MachineState::Idle {
            return;
        }
        let Some(id) = self.queue.pop_front() else { return };
        if let Some(job) = self.jobs.get_mut(&id) {
            job.state = JobState::AwaitingLoad;
            job.set_progress(0.0);
        }
        self.current = Some(id);
        self.state = MachineState::AwaitingLoad;
        self.message = "Load material, then press Start".into();
    }

    fn retire_current(&mut self) {
        if let Some(id) = self.current.take() {
            self.recent.insert(0, id);
            self.recent.truncate(50);
        }
        self.deadline = None;
    }

    fn current_job_mut(&mut self) -> Option<&mut Job> {
        let id = self.current.clone()?;
        self.jobs.get_mut(&id)
    }

    fn advance(&mut self, now: Instant) {
        for event in self.driver.poll() {
            self.apply_event(event);
        }
        if let Some(deadline) = self.deadline
            && now >= deadline
        {
            self.deadline = None;
            if self.state == MachineState::Connecting {
                self.state = MachineState::Error;
                self.message = "The machine did not answer".into();
            } else if self.state == MachineState::Preparing {
                if let Some(job) = self.current_job_mut() {
                    job.state = JobState::Failed;
                    job.finished_at = Some(now_string());
                }
                self.state = MachineState::Error;
                self.message = "The controller did not start the job".into();
            }
        }
    }

    fn apply_event(&mut self, event: DriverEvent) {
        match event {
            DriverEvent::Connected { description, occupied } => {
                self.connected = true;
                self.deadline = None;
                self.remote_state.clear();
                let current_state = self.current.as_ref().and_then(|id| self.jobs.get(id)).map(|job| job.state);
                if let Some(state) = current_state {
                    if occupied {
                        // The controller is moving, but this process did not start that move (or
                        // the process restarted during a cut). Do not offer Start on a busy bed.
                        self.state = MachineState::Occupied;
                        self.message = "Controller is already running — let it finish, then check the bed".into();
                    } else if state == JobState::AwaitingLoad {
                        self.state = MachineState::AwaitingLoad;
                        self.message = "Reconnected — the job is still waiting for Start".into();
                    } else {
                        self.state = MachineState::AwaitingUnload;
                        self.message = "Reconnected — clear the bed, then Unload".into();
                    }
                } else if occupied {
                    // A controller that is already moving belongs to nobody in this process. Do not
                    // promote a queued job onto a bed that is in use, and do not allow jogging.
                    self.state = MachineState::Occupied;
                    self.message = "Controller is already running — let it finish or stop it at the machine".into();
                } else {
                    self.state = MachineState::Idle;
                    self.message = format!("Connected: {description}");
                    self.promote();
                }
            }
            DriverEvent::Disconnected(reason) => {
                self.connected = false;
                self.deadline = None;
                self.state = MachineState::Offline;
                self.remote_state.clear();
                if let Some(job) = self.current_job_mut()
                    && matches!(job.state, JobState::Preparing | JobState::Running | JobState::Paused)
                {
                    job.state = JobState::Failed;
                    job.finished_at = Some(now_string());
                }
                self.message = reason.unwrap_or_else(|| "Disconnected".into());
            }
            DriverEvent::State { x, y, state, moving } => {
                self.x = x;
                self.y = y;
                self.remote_state = state;
                if self.remote_state.starts_with("Alarm") && self.busy() {
                    if let Some(job) = self.current_job_mut() {
                        job.state = JobState::Failed;
                        job.finished_at = Some(now_string());
                    }
                    self.state = MachineState::Error;
                    self.message = format!("Controller alarm: {}", self.remote_state);
                    self.driver.send(DriverCmd::Stop);
                } else if self.state == MachineState::Occupied && !moving {
                    // The job nobody owns here has finished: the bed still has to be cleared by a
                    // person before anything else may start.
                    self.state = MachineState::AwaitingUnload;
                    self.message = "Controller is idle again — clear the bed, then Unload".into();
                }
            }
            DriverEvent::Progress { fraction } => {
                // Sending progress arrives while the job is still "preparing"; only count
                // progress once the controller is actually running it.
                if let Some(job) = self.current_job_mut()
                    && matches!(job.state, JobState::Running | JobState::Paused)
                {
                    job.set_progress(fraction);
                }
            }
            DriverEvent::JobStarted => {
                self.deadline = None;
                if let Some(job) = self.current_job_mut() {
                    job.state = JobState::Running;
                }
                self.state = MachineState::Running;
                self.message = "Running".into();
            }
            DriverEvent::JobFinished => {
                self.deadline = None;
                if let Some(job) = self.current_job_mut() {
                    job.state = JobState::Done;
                    job.set_progress(1.0);
                    job.finished_at = Some(now_string());
                }
                self.state = MachineState::AwaitingUnload;
                self.message = "Finished — clear the bed, then Unload".into();
            }
            DriverEvent::Error(error) => {
                self.deadline = None;
                if let Some(job) = self.current_job_mut()
                    && matches!(job.state, JobState::Preparing | JobState::Running | JobState::Paused)
                {
                    job.state = JobState::Failed;
                    job.finished_at = Some(now_string());
                }
                self.state = MachineState::Error;
                self.message = error;
            }
        }
    }

    fn snapshot(&self) -> MachineSnapshot {
        let current = self.current.as_ref().and_then(|id| self.jobs.get(id)).map(Job::summary);
        let queue = self.queue.iter().filter_map(|id| self.jobs.get(id)).map(Job::summary).collect();
        let recent = self.recent.iter().filter_map(|id| self.jobs.get(id)).map(Job::summary).collect();
        MachineSnapshot {
            id: self.cfg.id.clone(),
            name: self.cfg.name.clone(),
            config: self.cfg.clone(),
            driver: self.cfg.driver.label(),
            driver_label: self.cfg.driver.description(),
            connection: self.cfg.connection(),
            state: self.state,
            connected: self.connected,
            bed: self.cfg.bed,
            x: self.x,
            y: self.y,
            machine_state: self.remote_state.clone(),
            message: self.message.clone(),
            service_lock: self.service_lock.clone(),
            start_authority: self.cfg.start_authority.label(),
            end_reported: self.cfg.driver.end_reported(),
            max_queue: self.cfg.max_queue,
            current,
            queue,
            recent,
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Clone)]
pub struct MachineHandle {
    pub cfg: MachineConfig,
    inner: Arc<Mutex<Inner>>,
    tx: mpsc::Sender<Cmd>,
}

impl MachineHandle {
    pub fn id(&self) -> &str {
        &self.cfg.id
    }

    pub fn send(&self, cmd: Cmd) -> bool {
        self.tx.try_send(cmd).is_ok()
    }

    pub fn snapshot(&self) -> MachineSnapshot {
        lock(&self.inner).snapshot()
    }

    pub fn job_detail(&self, id: &str) -> Option<JobDetail> {
        lock(&self.inner).jobs.get(id).map(Job::detail)
    }

    pub fn has_job(&self, id: &str) -> bool {
        lock(&self.inner).jobs.contains_key(id)
    }

    /// The queue and history of this machine, for the database snapshot.
    pub fn persist_rows(&self, known: &HashSet<String>) -> Vec<JobRow> {
        lock(&self.inner).persist_rows(known)
    }

    /// The machine's history with its geometry, so an edit that restarts the actor does not throw
    /// the past runs away.
    fn history_rows(&self) -> Vec<JobRow> {
        lock(&self.inner).persist_rows(&HashSet::new())
    }

    fn spawn(cfg: MachineConfig, restored: RestoredState) -> Self {
        let now = Instant::now();
        let driver = Driver::spawn(cfg.clone());
        let inner = Arc::new(Mutex::new(Inner::new(cfg.clone(), driver, now, restored)));
        let (tx, rx) = mpsc::channel(128);
        let actor_inner = inner.clone();
        tokio::spawn(async move { actor(rx, actor_inner).await });
        Self { cfg, inner, tx }
    }
}

async fn actor(mut rx: mpsc::Receiver<Cmd>, inner: Arc<Mutex<Inner>>) {
    let mut ticker = tokio::time::interval(Duration::from_millis(100));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            maybe = rx.recv() => {
                match maybe {
                    Some(cmd) => lock(&inner).apply(cmd, Instant::now()),
                    None => break,
                }
            }
            _ = ticker.tick() => lock(&inner).advance(Instant::now()),
        }
    }
}

pub struct Farm {
    /// Machines can be added, changed and removed at runtime by an admin; the guard is never held
    /// while a driver call runs.
    machines: RwLock<Vec<MachineHandle>>,
    pub events: broadcast::Sender<String>,
    pub bind: String,
    pub public_url: Option<String>,
    /// Where the queues, history and plans are kept across restarts.
    store: Option<Arc<Store>>,
    started: Instant,
}

impl Farm {
    /// Starts every machine actor and the snapshot broadcaster. Must run inside a Tokio runtime.
    pub fn start(configs: Vec<MachineConfig>, bind: String, public_url: Option<String>, store: Option<Arc<Store>>) -> Arc<Self> {
        let (events, _) = broadcast::channel(64);
        let mut restored: HashMap<String, Vec<JobRow>> = HashMap::new();
        let fingerprints = match &store {
            Some(store) => {
                match store.load_jobs() {
                    Ok(rows) => {
                        for row in rows {
                            restored.entry(row.machine.clone()).or_default().push(row);
                        }
                    }
                    Err(error) => eprintln!("etchrayd: cannot load the saved farm state: {error}"),
                }
                store.load_fingerprints().unwrap_or_else(|error| {
                    eprintln!("etchrayd: cannot load the saved machine settings: {error}");
                    HashMap::new()
                })
            }
            None => HashMap::new(),
        };
        let machines = configs
            .into_iter()
            .map(|cfg| {
                let rows = restored.remove(&cfg.id).unwrap_or_default();
                let state = restore_machine(&cfg, rows, fingerprints.get(&cfg.id));
                MachineHandle::spawn(cfg, state)
            })
            .collect();
        let farm = Arc::new(Self { machines: RwLock::new(machines), events, bind, public_url, store, started: Instant::now() });
        let ticker_farm = farm.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(500));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut ticks = 0u32;
            loop {
                ticker.tick().await;
                // Snapshot the actors' state every couple of seconds, whether or not anybody is
                // watching the SSE feed.
                ticks = ticks.wrapping_add(1);
                if ticks.is_multiple_of(4) {
                    ticker_farm.persist();
                }
                if ticker_farm.events.receiver_count() == 0 {
                    continue;
                }
                let _ = ticker_farm.events.send(ticker_farm.snapshot_json());
            }
        });
        farm
    }

    /// Writes the current queues and history to the database. Errors only lose the next restart's
    /// view of them, so they are logged rather than propagated.
    pub fn persist(&self) {
        let Some(store) = &self.store else { return };
        let known = match store.known_specs() {
            Ok(known) => known,
            Err(error) => {
                eprintln!("etchrayd: cannot read the saved job geometry: {error}");
                return;
            }
        };
        let machines = self.read();
        let rows = machines.iter().flat_map(|machine| machine.persist_rows(&known)).collect::<Vec<_>>();
        let fingerprints = machines.iter().map(|machine| (machine.cfg.id.clone(), crate::store::fingerprint(&machine.cfg))).collect();
        drop(machines);
        if let Err(error) = store.save_jobs(&rows, &fingerprints) {
            eprintln!("etchrayd: cannot save the farm state: {error}");
        }
    }

    pub fn machine(&self, id: &str) -> Option<MachineHandle> {
        self.read().iter().find(|m| m.id() == id).cloned()
    }

    pub fn machine_of_job(&self, id: &str) -> Option<MachineHandle> {
        self.read().iter().find(|m| m.has_job(id)).cloned()
    }

    /// The configuration as it stands now, for writing back to `config.toml`.
    pub fn configs(&self) -> Vec<MachineConfig> {
        self.read().iter().map(|m| m.cfg.clone()).collect()
    }

    /// Adds a machine and starts its actor and driver. Refuses a duplicate id or controller address.
    pub fn add_machine(&self, cfg: MachineConfig) -> Result<(), String> {
        let mut machines = self.write();
        check_machine(&machines, &cfg, None)?;
        machines.push(MachineHandle::spawn(cfg, RestoredState::default()));
        Ok(())
    }

    /// Replaces a machine's configuration. Only when it is idle with an empty queue: changing the
    /// connection or the bed under a running job is not something the farm can do safely.
    pub fn update_machine(&self, id: &str, cfg: MachineConfig) -> Result<(), String> {
        let mut machines = self.write();
        let index = machines.iter().position(|m| m.id() == id).ok_or_else(|| format!("no machine {:?}", id))?;
        if !ready_for_change(&machines[index]) {
            return Err("stop the machine and clear its queue before changing it".into());
        }
        check_machine(&machines, &cfg, Some(id))?;
        // Only history can be present here (`ready_for_change` checked the queue); keep it.
        let restored = RestoredState::from_rows(machines[index].history_rows());
        let old = std::mem::replace(&mut machines[index], MachineHandle::spawn(cfg, restored));
        drop(machines);
        // Dropping the old handle stops its actor and driver thread.
        drop(old);
        Ok(())
    }

    /// Removes a machine, under the same idle-and-empty rule as [`Farm::update_machine`].
    pub fn remove_machine(&self, id: &str) -> Result<(), String> {
        let mut machines = self.write();
        let index = machines.iter().position(|m| m.id() == id).ok_or_else(|| format!("no machine {:?}", id))?;
        if !ready_for_change(&machines[index]) {
            return Err("stop the machine and clear its queue before removing it".into());
        }
        let old = machines.remove(index);
        drop(machines);
        drop(old);
        Ok(())
    }

    fn read(&self) -> RwLockReadGuard<'_, Vec<MachineHandle>> {
        self.machines.read().unwrap_or_else(|p| p.into_inner())
    }

    fn write(&self) -> RwLockWriteGuard<'_, Vec<MachineHandle>> {
        self.machines.write().unwrap_or_else(|p| p.into_inner())
    }

    pub fn snapshot(&self) -> FarmSnapshot {
        FarmSnapshot {
            server: ServerInfo {
                version: env!("CARGO_PKG_VERSION"),
                uptime_s: self.started.elapsed().as_secs(),
                bind: self.bind.clone(),
                public_url: self.public_url.clone(),
                now: now_string(),
            },
            machines: self.read().iter().map(MachineHandle::snapshot).collect(),
        }
    }

    pub fn snapshot_json(&self) -> String {
        serde_json::to_string(&self.snapshot()).unwrap_or_else(|_| "{}".into())
    }

}

/// A machine can only be changed or removed when nothing is queued or on the bed.
fn ready_for_change(machine: &MachineHandle) -> bool {
    let snapshot = machine.snapshot();
    snapshot.current.is_none()
        && snapshot.queue.is_empty()
        && matches!(snapshot.state, MachineState::Idle | MachineState::Offline | MachineState::Error)
}

/// Rejects a duplicate id, and a second Ruida machine on the same address.
fn check_machine(machines: &[MachineHandle], cfg: &MachineConfig, updating: Option<&str>) -> Result<(), String> {
    if machines.iter().any(|m| m.id() == cfg.id && Some(m.id()) != updating) {
        return Err(format!("machine {:?} already exists", cfg.id));
    }
    if let Some(port) = serial_port_of(cfg)
        && let Some(other) = machines.iter().find(|m| Some(m.id()) != updating && serial_port_of(&m.cfg) == Some(port))
    {
        return Err(format!("{} already uses serial port {port:?}; a port can only belong to one machine", other.id()));
    }
    if cfg.driver == DriverKind::Ruida && !cfg.ruida_usb {
        let Ok(ip) = cfg.ip.parse::<Ipv4Addr>() else { return Ok(()) };
        if let Some(other) = machines.iter().find(|m| {
            Some(m.id()) != updating
                && m.cfg.driver == DriverKind::Ruida
                && !m.cfg.ruida_usb
                && m.cfg.ip.parse::<Ipv4Addr>().ok() == Some(ip)
        }) {
            return Err(format!("{} already uses {ip}; each controller needs its own address", other.id()));
        }
    }
    Ok(())
}

pub fn now_string() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DriverKind;

    fn test_machine(driver: DriverKind) -> MachineConfig {
        MachineConfig { id: "m1".into(), name: "Machine 1".into(), driver, auto_connect: false, ..MachineConfig::default() }
    }

    #[test]
    fn a_second_machine_cannot_take_a_serial_port() {
        let mut first = test_machine(DriverKind::Grbl);
        first.serial_port = "/dev/ttyUSB0".into();
        let mut second = test_machine(DriverKind::Grbl);
        second.id = "m2".into();
        second.name = "Machine 2".into();
        second.serial_port = "/dev/ttyUSB0".into();
        let machines = vec![handle(first)];
        let error = check_machine(&machines, &second, None).expect_err("the port is taken");
        assert!(error.contains("/dev/ttyUSB0"), "{error}");
    }

    #[test]
    fn usb_ruida_machines_do_not_collide_on_the_unused_ip_field() {
        let mut first = test_machine(DriverKind::Ruida);
        first.ruida_usb = true;
        first.serial_port = "/dev/ttyUSB0".into();
        let mut second = test_machine(DriverKind::Ruida);
        second.id = "m2".into();
        second.name = "Machine 2".into();
        second.ruida_usb = true;
        second.serial_port = "/dev/ttyUSB1".into();
        let machines = [handle(first), handle(second.clone())];
        // Two USB controllers share the default ip value; only Ethernet machines need a unique IP.
        check_machine(&machines[..1], &second, None).expect("USB controllers are identified by port");
    }

    #[test]
    fn a_controller_that_is_already_cutting_is_occupied_until_it_stops() {
        let cfg = test_machine(DriverKind::Ruida);
        let driver = Driver::spawn(cfg.clone());
        let mut inner = Inner::new(cfg, driver, Instant::now(), RestoredState::default());

        inner.apply_event(DriverEvent::Connected { description: "Ruida on 10.0.0.5".into(), occupied: true });
        assert_eq!(inner.state, MachineState::Occupied);

        // Nothing may move on a bed that is in use, and no queued job may be promoted onto it.
        inner.apply(Cmd::Jog(10.0, 0.0), Instant::now());
        assert_eq!(inner.state, MachineState::Occupied);

        // The controller reports idle: the bed still has to be cleared by a person.
        inner.apply_event(DriverEvent::State { x: 10.0, y: 5.0, state: "0x0".into(), moving: false });
        assert_eq!(inner.state, MachineState::AwaitingUnload);

        inner.apply(Cmd::Unload, Instant::now());
        assert_eq!(inner.state, MachineState::Idle);
    }

    fn handle(cfg: MachineConfig) -> MachineHandle {
        let inner = Arc::new(Mutex::new(Inner::new(cfg.clone(), Driver::spawn(cfg.clone()), Instant::now(), RestoredState::default())));
        let (tx, _rx) = mpsc::channel(1);
        MachineHandle { cfg, inner, tx }
    }

    fn restored_row(id: &str, state: &str, place: i64) -> JobRow {
        JobRow {
            id: id.into(),
            machine: "m1".into(),
            place,
            name: id.into(),
            state: state.into(),
            duration_s: 60.0,
            progress: 0.5,
            created_at: "2026-01-01T00:00:00Z".into(),
            started_at: None,
            finished_at: None,
            preview: None,
            spec: Some(StoredJob { layers: vec![], skipped: vec![] }),
        }
    }

    #[test]
    fn a_restart_fails_the_job_that_was_cutting_and_keeps_the_queue() {
        let cfg = test_machine(DriverKind::Ruida);
        let driver = Driver::spawn(cfg.clone());
        let rows = vec![
            restored_row("cutting", "running", -1),
            restored_row("next", "queued", 0),
            restored_row("done", "done", 1000),
        ];
        let mut inner = Inner::new(cfg, driver, Instant::now(), RestoredState::from_rows(rows));

        // The controller may still be moving: do not offer Start on the bed, and the interrupted
        // job is over as far as this process is concerned.
        assert_eq!(inner.jobs["cutting"].state, JobState::Failed);
        assert_eq!(inner.state, MachineState::Offline);
        assert_eq!(inner.queue.len(), 1);

        inner.apply_event(DriverEvent::Connected { description: "Ruida on 10.0.0.5".into(), occupied: false });
        assert_eq!(inner.state, MachineState::AwaitingUnload);

        inner.apply(Cmd::Unload, Instant::now());
        assert_eq!(inner.state, MachineState::AwaitingLoad);
        assert_eq!(inner.current.as_deref(), Some("next"));
        assert_eq!(inner.recent, vec!["cutting".to_string(), "done".to_string()]);
    }

    #[test]
    fn a_changed_fingerprint_drops_only_the_queue() {
        let cfg = test_machine(DriverKind::Ruida);
        let rows = vec![
            restored_row("cutting", "running", -1),
            restored_row("queued", "queued", 0),
            restored_row("done", "done", 1000),
        ];
        let mut stale = crate::store::fingerprint(&cfg);
        stale.push('x');
        let state = restore_machine(&cfg, rows.clone(), Some(&stale));
        assert_eq!(state.queue.len(), 0);
        assert!(state.current.is_some());

        let same = crate::store::fingerprint(&cfg);
        let state = restore_machine(&cfg, rows, Some(&same));
        assert_eq!(state.queue.len(), 1);
    }

    #[test]
    fn a_changed_machine_keeps_its_bed_and_history_but_not_the_queue() {
        let cfg = test_machine(DriverKind::Ruida);
        let driver = Driver::spawn(cfg.clone());
        let rows = vec![
            restored_row("cutting", "running", -1),
            restored_row("queued", "queued", 0),
            restored_row("done", "done", 1000),
        ];
        let mut state = RestoredState::from_rows(rows);
        assert_eq!(state.drop_queue(), 1);
        let mut inner = Inner::new(cfg, driver, Instant::now(), state);

        // The interrupted job still has to be cleared off the bed, but the stale queue is gone.
        inner.apply_event(DriverEvent::Connected { description: "Ruida on 10.0.0.5".into(), occupied: false });
        assert_eq!(inner.state, MachineState::AwaitingUnload);
        inner.apply(Cmd::Unload, Instant::now());
        assert_eq!(inner.state, MachineState::Idle);
        assert_eq!(inner.recent, vec!["cutting".to_string(), "done".to_string()]);
        assert!(inner.queue.is_empty());
    }

    #[test]
    fn a_job_waiting_for_start_is_still_waiting_after_a_restart() {
        let cfg = test_machine(DriverKind::Ruida);
        let driver = Driver::spawn(cfg.clone());
        let rows = vec![restored_row("waiting", "awaiting_load", -1)];
        let mut inner = Inner::new(cfg, driver, Instant::now(), RestoredState::from_rows(rows));

        inner.apply_event(DriverEvent::Connected { description: "Ruida on 10.0.0.5".into(), occupied: false });
        assert_eq!(inner.state, MachineState::AwaitingLoad);
        assert_eq!(inner.current.as_deref(), Some("waiting"));
    }

    #[test]
    fn an_idle_controller_is_not_kept_busy_by_polling() {
        let cfg = test_machine(DriverKind::Ruida);
        let driver = Driver::spawn(cfg.clone());
        let mut inner = Inner::new(cfg, driver, Instant::now(), RestoredState::default());

        inner.apply_event(DriverEvent::Connected { description: "Ruida on 10.0.0.5".into(), occupied: false });
        assert_eq!(inner.state, MachineState::Idle);

        inner.apply_event(DriverEvent::State { x: 1.0, y: 2.0, state: "0x0".into(), moving: false });
        assert_eq!(inner.state, MachineState::Idle);
    }
}
