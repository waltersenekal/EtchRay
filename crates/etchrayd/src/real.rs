//! Real machine drivers: GRBL over a serial port and Ruida over Ethernet.
//!
//! Each machine runs its driver on its own thread, exactly like the desktop app's device worker:
//! commands go in, events (connection, state, progress, job start/finish, errors) come out. The
//! farm actor owns the queue and the Start gate; this module only talks to the controller.

use crate::config::{DriverKind, MachineConfig};
use er_galvo::{GalvoLayer, GalvoSettings, MarkSettings, Source};
use er_grbl::{GcodeOptions, Grbl, GrblLayer, GrblPath};
use er_lp2::{JobState as Lp2JobState, Settings as Lp2Settings, State as Lp2State};
use er_ruida::{Controller, RdLayer, RdPath, RuidaModel};
use std::collections::VecDeque;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// One job for a driver: layers in machine mm, built from the design.
#[derive(Debug, Clone)]
pub struct JobSpec {
    /// The built job in machine coordinates, one entry per layer.
    pub layers: er_job::Job,
    pub duration: f64,
}

#[derive(Debug)]
pub enum DriverCmd {
    Connect,
    Disconnect,
    Jog(f64, f64),
    Home,
    Run(JobSpec),
    Pause,
    Resume,
    Stop,
}

#[derive(Debug)]
pub enum DriverEvent {
    /// `occupied`: the controller was already moving when the connection opened, so a job this
    /// server did not start is on the bed.
    Connected { description: String, occupied: bool },
    Disconnected(Option<String>),
    /// `moving`: the controller reports motion (Ruida status word non-zero; GRBL Run/Hold/Jog/Home).
    State { x: f64, y: f64, state: String, moving: bool },
    Progress { fraction: f64 },
    JobStarted,
    JobFinished,
    Error(String),
}

pub struct Driver {
    tx: Sender<DriverCmd>,
    rx: Receiver<DriverEvent>,
    /// Set immediately by Stop/Pause/Resume so a streaming job reacts while the command waits.
    stop: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
}

impl Driver {
    pub fn spawn(cfg: MachineConfig) -> Self {
        let (tx, commands) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let pause = Arc::new(AtomicBool::new(false));
        let worker_pause = Arc::clone(&pause);
        let _ = thread::Builder::new().name(format!("driver-{}", cfg.id)).spawn(move || worker(cfg, commands, events, worker_stop, worker_pause));
        Self { tx, rx, stop, pause }
    }

    pub fn send(&self, cmd: DriverCmd) -> bool {
        match cmd {
            DriverCmd::Stop => self.stop.store(true, Ordering::SeqCst),
            DriverCmd::Pause => self.pause.store(true, Ordering::SeqCst),
            DriverCmd::Resume => self.pause.store(false, Ordering::SeqCst),
            _ => {}
        }
        self.tx.send(cmd).is_ok()
    }

    pub fn poll(&self) -> Vec<DriverEvent> {
        self.rx.try_iter().collect()
    }
}

enum Backend {
    Grbl(Box<Grbl>),
    Ruida(Box<Controller>),
    Galvo(Box<Galvo>),
    K40(Box<K40>),
    Moshi(Box<Moshi>),
    Newly(Box<Newly>),
    Lp2(Box<Lp2>),
}

struct K40 {
    controller: er_k40::controller::Controller,
    job: bool,
}

struct Moshi {
    controller: er_moshi::Controller,
    job: bool,
}

struct Newly {
    controller: er_newly::Controller,
    job: bool,
}

/// A connected galvo, plus where the beam was last pointed (the board does not report it).
struct Galvo {
    controller: er_galvo::Controller,
    at: (f64, f64),
    /// A marking job (not a red-light frame) is running.
    job: bool,
}

/// A LaserPecker 2 file with the machine-level values it is started with.
struct Lp2File {
    file: er_lp2::File,
    power: u8,
    speed: u8,
    passes: u16,
    shapes: Vec<f64>,
}

/// How far through one LaserPecker 2 file the job is. A G-code file reports the current shape's
/// percentage, starting again from 0 at each shape; shapes are weighted by length.
#[derive(Debug, Default)]
struct ShapeProgress {
    shapes: Vec<f64>,
    shape: usize,
    last: u8,
    shown: f64,
    passes: usize,
}

impl ShapeProgress {
    fn new(shapes: Vec<f64>, passes: usize) -> Self {
        Self { shapes, passes: passes.max(1), ..Self::default() }
    }

    fn update(&mut self, percent: u8, pass: u8) -> f64 {
        let p = percent.min(100) as f64 / 100.0;
        let total: f64 = self.shapes.iter().sum();
        let per_pass = self.shapes.len() / self.passes;
        if (1..=self.passes).contains(&(pass as usize)) && per_pass > 0 {
            let first = (pass as usize - 1) * per_pass;
            if first > self.shape {
                self.shape = first;
                self.last = 0;
            }
        }
        let fraction = if self.shapes.len() < 2 || total <= 0.0 {
            p
        } else {
            if percent + 10 < self.last {
                self.shape = (self.shape + 1).min(self.shapes.len() - 1);
            }
            (self.shapes[..self.shape].iter().sum::<f64>() + p * self.shapes[self.shape]) / total
        };
        self.last = percent;
        self.shown = self.shown.max(fraction.min(0.99));
        self.shown
    }
}

/// A connected LaserPecker 2. It takes one file at a time, so a job of several layers is a queue.
struct Lp2 {
    controller: er_lp2::Controller,
    queue: VecDeque<Lp2File>,
    files: usize,
    started: usize,
    running: Option<Instant>,
    engraving: bool,
    progress: ShapeProgress,
    settings: Lp2Settings,
    reported_error: u8,
}

/// How long after starting a file the LP2 may still report Idle before it is considered done.
const LP2_START_GRACE: Duration = Duration::from_secs(10);

struct ActiveJob {
    estimate: f64,
    started: Instant,
    paused_at: Option<Instant>,
    paused_total: Duration,
    saw_moving: bool,
    last_decile: i32,
}

impl ActiveJob {
    fn new(estimate: f64) -> Self {
        Self { estimate: estimate.max(0.0), started: Instant::now(), paused_at: None, paused_total: Duration::ZERO, saw_moving: false, last_decile: -1 }
    }

    fn elapsed(&self, now: Instant) -> f64 {
        let paused = self.paused_at.map(|at| now.saturating_duration_since(at)).unwrap_or_default();
        now.saturating_duration_since(self.started).saturating_sub(self.paused_total + paused).as_secs_f64()
    }

    fn pause(&mut self) {
        if self.paused_at.is_none() {
            self.paused_at = Some(Instant::now());
        }
    }

    fn resume(&mut self) {
        if let Some(at) = self.paused_at.take() {
            self.paused_total += Instant::now().saturating_duration_since(at);
        }
    }
}

fn worker(cfg: MachineConfig, commands: Receiver<DriverCmd>, events: Sender<DriverEvent>, stop: Arc<AtomicBool>, pause: Arc<AtomicBool>) {
    let mut backend: Option<Backend> = None;
    let mut job: Option<ActiveJob> = None;
    let mut failures = 0u32;
    let mut last_poll = Instant::now();
    let mut last_state: Option<(i64, i64, String, bool)> = None;

    loop {
        let streaming = matches!(&backend, Some(Backend::Grbl(grbl)) if grbl.is_streaming());
        let wait = if streaming { Duration::from_millis(20) } else { Duration::from_millis(50) };
        match commands.recv_timeout(wait) {
            Ok(command) => match command {
                DriverCmd::Connect => {
                    if let Some(old) = backend.as_mut() {
                        stop_backend(old);
                    }
                    backend = None;
                    job = None;
                    failures = 0;
                    last_state = None;
                    match connect(&cfg) {
                        Ok((new_backend, description, occupied)) => {
                            backend = Some(new_backend);
                            let _ = events.send(DriverEvent::Connected { description, occupied });
                        }
                        Err(error) => {
                            let _ = events.send(DriverEvent::Disconnected(Some(error)));
                        }
                    }
                }
                DriverCmd::Disconnect => {
                    if let Some(old) = backend.as_mut() {
                        stop_backend(old);
                    }
                    backend = None;
                    job = None;
                    let _ = events.send(DriverEvent::Disconnected(None));
                }
                DriverCmd::Jog(dx, dy) => {
                    if let Some(active) = backend.as_mut() {
                        let result = match active {
                            Backend::Grbl(grbl) => grbl.jog_by(dx, dy, 3000.0).map_err(|e| e.to_string()),
                            Backend::Ruida(controller) => controller
                                .state()
                                .and_then(|state| {
                                    let x = (state.x + dx).clamp(0.0, cfg.bed[0]);
                                    let y = (state.y + dy).clamp(0.0, cfg.bed[1]);
                                    controller.move_to(x, y, 100.0)
                                })
                                .map_err(|e| e.to_string()),
                            Backend::Galvo(g) => {
                                let lens = g.controller.settings.lens_size;
                                g.at = ((g.at.0 + dx).clamp(0.0, lens), (g.at.1 + dy).clamp(0.0, lens));
                                g.controller.goto(g.at).map_err(|e| e.to_string())
                            }
                            Backend::K40(k) => k.controller.jog_by(dx, dy),
                            Backend::Moshi(m) => m.controller.jog_by(dx, dy),
                            Backend::Newly(n) => n.controller.jog_by(dx, dy),
                            Backend::Lp2(_) => Err("The LaserPecker 2 has no head to move".to_string()),
                        };
                        if let Err(error) = result {
                            let _ = events.send(DriverEvent::Error(format!("Jog failed: {error}")));
                        }
                    }
                }
                DriverCmd::Home => {
                    if let Some(active) = backend.as_mut() {
                        let result = match active {
                            Backend::Grbl(grbl) => grbl.home().map_err(|e| e.to_string()),
                            Backend::Ruida(controller) => controller.home().map_err(|e| e.to_string()),
                            Backend::Galvo(g) => {
                                let half = g.controller.settings.lens_size / 2.0;
                                g.at = (half, half);
                                g.controller.goto(g.at).map_err(|e| e.to_string())
                            }
                            Backend::K40(k) => k.controller.home(),
                            Backend::Moshi(m) => m.controller.home(),
                            Backend::Newly(n) => n.controller.home(),
                            Backend::Lp2(_) => Err("The LaserPecker 2 has no head to home".to_string()),
                        };
                        if let Err(error) = result {
                            let _ = events.send(DriverEvent::Error(format!("Homing failed: {error}")));
                        }
                    }
                }
                DriverCmd::Run(spec) => {
                    stop.store(false, Ordering::SeqCst);
                    pause.store(false, Ordering::SeqCst);
                    let Some(active) = backend.as_mut() else {
                        let _ = events.send(DriverEvent::Error("Not connected".into()));
                        continue;
                    };
                    let result = match active {
                        Backend::Grbl(grbl) => start_grbl(grbl, &spec, &cfg),
                        Backend::Ruida(controller) => start_ruida(controller, &spec, &events),
                        Backend::Galvo(galvo) => start_galvo(galvo, &spec, &events, &stop),
                        Backend::K40(k40) => start_k40(k40, &spec, &events, &stop, &pause),
                        Backend::Moshi(moshi) => start_moshi(moshi, &spec, &events, &stop, &pause),
                        Backend::Newly(newly) => start_newly(newly, &spec, &events, &stop, &pause),
                        Backend::Lp2(lp2) => start_lp2(lp2, &spec, &events),
                    };
                    match result {
                        Ok(()) => {
                            job = Some(ActiveJob::new(spec.duration));
                            let _ = events.send(DriverEvent::JobStarted);
                        }
                        Err(error) => {
                            let _ = events.send(DriverEvent::Error(error));
                        }
                    }
                }
                DriverCmd::Pause => {
                    if let Some(new_job) = job.as_mut() {
                        new_job.pause();
                    }
                    if let Some(active) = backend.as_mut() {
                        let result = match active {
                            Backend::Grbl(grbl) => grbl.pause().map_err(|e| e.to_string()),
                            Backend::Ruida(controller) => controller.pause().map_err(|e| e.to_string()),
                            Backend::Galvo(galvo) => galvo.controller.pause().map_err(|e| e.to_string()),
                            Backend::K40(k40) => {
                                k40.controller.pause();
                                Ok(())
                            }
                            Backend::Moshi(m) => m.controller.pause(),
                            Backend::Newly(n) => n.controller.pause(),
                            Backend::Lp2(lp2) => lp2.controller.job_state(Lp2JobState::Hold).map_err(|e| e.to_string()),
                        };
                        if let Err(error) = result {
                            let _ = events.send(DriverEvent::Error(format!("Pause failed: {error}")));
                        }
                    }
                }
                DriverCmd::Resume => {
                    if let Some(new_job) = job.as_mut() {
                        new_job.resume();
                    }
                    if let Some(active) = backend.as_mut() {
                        let result = match active {
                            Backend::Grbl(grbl) => grbl.resume().map_err(|e| e.to_string()),
                            Backend::Ruida(controller) => controller.resume().map_err(|e| e.to_string()),
                            Backend::Galvo(galvo) => galvo.controller.resume().map_err(|e| e.to_string()),
                            Backend::K40(k40) => {
                                k40.controller.resume();
                                Ok(())
                            }
                            Backend::Moshi(m) => m.controller.resume(),
                            Backend::Newly(n) => n.controller.resume(),
                            Backend::Lp2(lp2) => lp2.controller.job_state(Lp2JobState::Continue).map_err(|e| e.to_string()),
                        };
                        if let Err(error) = result {
                            let _ = events.send(DriverEvent::Error(format!("Resume failed: {error}")));
                        }
                    }
                }
                DriverCmd::Stop => {
                    job = None;
                    if let Some(active) = backend.as_mut() {
                        let result = match active {
                            Backend::Grbl(grbl) => grbl.stop().map_err(|e| e.to_string()),
                            Backend::Ruida(controller) => controller.stop().map_err(|e| e.to_string()),
                            Backend::Galvo(galvo) => galvo.controller.abort().map_err(|e| e.to_string()),
                            Backend::K40(k40) => k40.controller.stop(),
                            Backend::Moshi(m) => m.controller.stop(),
                            Backend::Newly(n) => n.controller.stop(),
                            Backend::Lp2(lp2) => {
                                lp2.queue.clear();
                                if lp2.running.take().is_some() {
                                    let _ = lp2.controller.job_state(Lp2JobState::End);
                                }
                                lp2.controller.idle().map_err(|e| e.to_string())
                            }
                        };
                        if let Err(error) = result {
                            let _ = events.send(DriverEvent::Error(format!("Stop failed: {error}")));
                        }
                    }
                }
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(active) = backend.as_mut() {
                    stop_backend(active);
                }
                return;
            }
        }

        let now = Instant::now();
        let interval = if streaming { Duration::from_millis(20) } else { Duration::from_millis(400) };
        if now.saturating_duration_since(last_poll) < interval {
            continue;
        }
        last_poll = now;
        poll_backend(&mut backend, &mut job, &mut failures, &mut last_state, &events, now);
    }
}

fn connect(cfg: &MachineConfig) -> Result<(Backend, String, bool), String> {
    match cfg.driver {
        DriverKind::Grbl => {
            let mut grbl = Grbl::open(&cfg.serial_port, cfg.baud, cfg.grbl_dialect, cfg.grbl_custom.clone(), cfg.dtr)
                .map_err(|e| format!("GRBL on {}: {e}", cfg.serial_port))?;
            // Ask once: a job that is already streaming is not an idle machine.
            let _ = grbl.query_status(Duration::from_millis(500));
            let occupied = grbl.last_status.as_ref().is_some_and(|status| grbl_moving(&status.state));
            Ok((Backend::Grbl(Box::new(grbl)), format!("GRBL on {} ({})", cfg.serial_port, cfg.grbl_dialect.label()), occupied))
        }
        DriverKind::Ruida => {
            let ip: Ipv4Addr = cfg.ip.parse().map_err(|_| format!("invalid Ruida IP {:?}", cfg.ip))?;
            let model = match cfg.ruida_model.as_str() {
                "rdc634xg" => RuidaModel::Rdc634xg,
                "rdl9635" => RuidaModel::Rdl9635,
                _ => RuidaModel::Rdc644x,
            };
            let controller = if cfg.ruida_usb {
                Controller::connect_usb(&cfg.serial_port, model).map_err(|e| format!("Ruida on {}: {e}", cfg.serial_port))?
            } else {
                Controller::connect(ip, model).map_err(|e| format!("Ruida on {}: {e}", cfg.ip))?
            };
            // Ruida has no job-ended report, but a non-zero status means the head is moving.
            let occupied = controller.state().is_ok_and(|state| state.status != 0);
            let connection = if cfg.ruida_usb { format!("Ruida on {}", cfg.serial_port) } else { format!("Ruida on {}", cfg.ip) };
            Ok((Backend::Ruida(Box::new(controller)), connection, occupied))
        }
        DriverKind::Galvo => {
            let settings = galvo_settings(cfg);
            let mut controller = er_galvo::Controller::connect(settings.clone()).map_err(|e| format!("Galvo on USB: {e}"))?;
            let occupied = controller.status().map(|status| status.busy).unwrap_or(false);
            let at = (settings.lens_size / 2.0, settings.lens_size / 2.0);
            Ok((Backend::Galvo(Box::new(Galvo { controller, at, job: false })), "Galvo (USB)".into(), occupied))
        }
        DriverKind::K40 => {
            let settings = er_k40::controller::Settings {
                board: if cfg.k40_m3 { er_k40::speed::Board::M3 } else { er_k40::speed::Board::M2 },
                pwm_enabled: cfg.k40_m3 && cfg.k40_pwm,
                power_scale: cfg.k40_power_scale,
            };
            let controller = er_k40::controller::Controller::connect_with_settings((cfg.bed[0], cfg.bed[1]), settings)
                .map_err(|e| format!("K40 on USB: {e}"))?;
            let label = if cfg.k40_m3 { "K40 (Lihuiyu M3 Nano, USB)" } else { "K40 (Lihuiyu M2 Nano, USB)" };
            Ok((Backend::K40(Box::new(K40 { controller, job: false })), label.into(), false))
        }
        DriverKind::Moshi => {
            let settings = er_moshi::Settings {
                flip_x: cfg.moshi_flip_x,
                flip_y: cfg.moshi_flip_y,
                swap_xy: cfg.moshi_swap_xy,
                travel_speed: cfg.rapid_speed.clamp(1.0, 256.0),
            };
            let controller = er_moshi::Controller::connect((cfg.bed[0], cfg.bed[1]), settings)
                .map_err(|e| format!("Moshiboard on USB: {e}"))?;
            Ok((Backend::Moshi(Box::new(Moshi { controller, job: false })), "Moshiboard (MS10105, USB)".into(), false))
        }
        DriverKind::Newly => {
            let controller = er_newly::Controller::connect((cfg.bed[0], cfg.bed[1]), cfg.newly.clone())
                .map_err(|e| format!("Newly on USB: {e}"))?;
            Ok((Backend::Newly(Box::new(Newly { controller, job: false })), "NewlyDraw / Newly (USB)".into(), false))
        }
        DriverKind::Lp2 => {
            let settings = lp2_settings(cfg);
            let mut controller = er_lp2::Controller::connect(&cfg.serial_port, &settings, false).map_err(|e| format!("LaserPecker 2 on {}: {e}", cfg.serial_port))?;
            let occupied = controller.query_status().map(|status| !matches!(status.state, Lp2State::Idle)).unwrap_or(false);
            Ok((
                Backend::Lp2(Box::new(Lp2 {
                    controller,
                    queue: VecDeque::new(),
                    files: 0,
                    started: 0,
                    running: None,
                    engraving: false,
                    progress: ShapeProgress::default(),
                    settings,
                    reported_error: 0,
                })),
                format!("LaserPecker 2 on {}", cfg.serial_port),
                occupied,
            ))
        }
    }
}

/// GRBL states in which the machine is doing something, so it is not free for a new job.
fn grbl_moving(state: &str) -> bool {
    matches!(state, "Run" | "Hold" | "Jog" | "Home")
}

fn stop_backend(backend: &mut Backend) {
    match backend {
        Backend::Grbl(grbl) => {
            let _ = grbl.stop();
        }
        Backend::Ruida(controller) => {
            let _ = controller.stop();
        }
        Backend::Galvo(galvo) => {
            let _ = galvo.controller.abort();
        }
        Backend::K40(k40) => {
            let _ = k40.controller.stop();
        }
        Backend::Moshi(m) => {
            let _ = m.controller.stop();
        }
        Backend::Newly(n) => {
            let _ = n.controller.stop();
        }
        Backend::Lp2(lp2) => {
            lp2.queue.clear();
            if lp2.running.take().is_some() {
                let _ = lp2.controller.job_state(Lp2JobState::End);
            }
            let _ = lp2.controller.idle();
        }
    }
}

fn start_grbl(grbl: &mut Grbl, spec: &JobSpec, cfg: &MachineConfig) -> Result<(), String> {
    if grbl.is_streaming() {
        return Err("A job is already running".into());
    }
    if spec.layers.layers.iter().all(|layer| layer.paths.is_empty()) {
        return Err("The job has no path".into());
    }
    let layers = grbl_layers(&spec.layers);
    let options = GcodeOptions {
        dialect: cfg.grbl_dialect,
        s_max: if cfg.grbl_s_max > 0.0 { cfg.grbl_s_max } else { cfg.grbl_dialect.default_s_max() },
        custom: cfg.grbl_custom.clone(),
        start_gcode: cfg.start_gcode.clone(),
        end_gcode: cfg.end_gcode.clone(),
        air_m7: cfg.air_m7,
        ..GcodeOptions::default()
    };
    let lines = er_grbl::generate(&layers, &options);
    if lines.is_empty() {
        return Err("The job produced no G-code".into());
    }
    grbl.start_stream(lines);
    Ok(())
}

fn start_ruida(controller: &mut Controller, spec: &JobSpec, events: &Sender<DriverEvent>) -> Result<(), String> {
    if spec.layers.layers.iter().all(|layer| layer.paths.is_empty()) {
        return Err("The job has no path".into());
    }
    let layers = ruida_layers(&spec.layers);
    let _ = events.send(DriverEvent::Progress { fraction: 0.0 });
    controller
        .run_job(&layers, |sent, total| {
            let fraction = if total > 0 { sent as f64 / total as f64 } else { 0.0 };
            let _ = events.send(DriverEvent::Progress { fraction });
        })
        .map_err(|e| format!("Ruida job failed: {e}"))?;
    Ok(())
}

/// A built job as G-code layers, mirroring what the desktop does when it sends to a GRBL machine.
fn grbl_layers(job: &er_job::Job) -> Vec<GrblLayer> {
    job.layers
        .iter()
        .map(|layer| {
            let settings = &layer.settings;
            GrblLayer {
                speed: settings.speed.clamp(1.0, 500.0),
                min_power: settings.min_power,
                max_power: settings.max_power,
                air_assist: settings.air_assist,
                passes: settings.passes.max(1),
                z_offset: settings.z_offset,
                z_step: settings.z_step,
                delay_on: settings.delay_on,
                delay_off: settings.delay_off,
                paths: layer
                    .paths
                    .iter()
                    .map(|path| GrblPath { points: path.points.iter().map(|p| (p.x, p.y)).collect(), power: path.power })
                    .collect(),
            }
        })
        .collect()
}

/// A built job as Ruida layers: machine mm becomes micrometres, and a path with power 0 is a
/// laser-off traverse (overscan run-up).
fn ruida_layers(job: &er_job::Job) -> Vec<RdLayer> {
    job.layers
        .iter()
        .map(|layer| {
            let settings = &layer.settings;
            let paths: Vec<RdPath> = layer
                .paths
                .iter()
                .map(|path| RdPath {
                    points: path.points.iter().map(|p| (er_ruida::controller::mm_to_um(p.x), er_ruida::controller::mm_to_um(p.y))).collect(),
                    laser: path.power > 0.0,
                })
                .collect();
            let scan = matches!(settings.mode, er_doc::LayerMode::Fill)
                && !settings.offset_fill
                && settings.scan_angle.abs() < 1e-9
                && !settings.cross_hatch
                && settings.edge_contours == 0
                && paths.iter().filter(|p| p.laser).all(|p| p.points.len() == 2 && p.points[0].1 == p.points[1].1);
            RdLayer {
                speed: settings.speed.clamp(1.0, 500.0),
                min_power: settings.min_power,
                max_power: settings.max_power,
                color: settings.rgb(layer.index),
                air_assist: settings.air_assist,
                scan,
                paths,
            }
        })
        .collect()
}


fn galvo_settings(cfg: &MachineConfig) -> GalvoSettings {
    GalvoSettings {
        lens_size: cfg.galvo_lens.max(1.0),
        source: match cfg.galvo_source.as_str() {
            "co2" => Source::Co2,
            "uv" => Source::Uv,
            _ => Source::Fiber,
        },
        flip_x: cfg.galvo_flip_x,
        flip_y: cfg.galvo_flip_y,
        swap_xy: cfg.galvo_swap_xy,
        ..GalvoSettings::default()
    }
}

fn lp2_settings(cfg: &MachineConfig) -> Lp2Settings {
    let mut settings = Lp2Settings::default();
    settings.set_roller(cfg.lp2_roller);
    settings
}

/// A built job as galvo marking layers. A path with power 0 is marked with the laser off.
fn galvo_layers(job: &er_job::Job) -> Vec<GalvoLayer> {
    job.layers
        .iter()
        .map(|layer| GalvoLayer {
            settings: MarkSettings { speed: layer.settings.speed, power: layer.settings.max_power, frequency: layer.settings.frequency },
            paths: layer.paths.iter().map(|path| (path.points.iter().map(|p| (p.x, p.y)).collect(), path.power > 0.0)).collect(),
        })
        .collect()
}

fn start_galvo(galvo: &mut Galvo, spec: &JobSpec, events: &Sender<DriverEvent>, stop: &AtomicBool) -> Result<(), String> {
    let layers = galvo_layers(&spec.layers);
    if layers.iter().all(|layer| layer.paths.is_empty()) {
        return Err("The job has no path".into());
    }
    let _ = events.send(DriverEvent::Progress { fraction: 0.0 });
    let skipped = galvo
        .controller
        .run_job_cancellable(
            &layers,
            |sent, total| {
                let fraction = if total > 0 { sent as f64 / total as f64 } else { 0.0 };
                let _ = events.send(DriverEvent::Progress { fraction });
            },
            stop,
        )
        .map_err(|e| format!("Galvo job failed: {e}"))?;
    galvo.job = true;
    if skipped > 0 {
        eprintln!("etchrayd: galvo job started; {skipped} point(s) outside the lens field were left out");
    }
    Ok(())
}

fn k40_layers(job: &er_job::Job) -> Vec<er_k40::controller::Layer> {
    job.layers
        .iter()
        .map(|layer| er_k40::controller::Layer {
            speed_mm_s: layer.settings.speed,
            paths: layer.paths.iter().map(|path| (path.points.iter().map(|p| (p.x, p.y)).collect(), path.power > 0.0)).collect(),
            power_pct: layer.settings.max_power.clamp(0.0, 100.0),
        })
        .collect()
}

fn start_k40(k40: &mut K40, spec: &JobSpec, events: &Sender<DriverEvent>, stop: &AtomicBool, pause: &AtomicBool) -> Result<(), String> {
    let layers = k40_layers(&spec.layers);
    if layers.iter().all(|layer| layer.paths.is_empty()) {
        return Err("The job has no path".into());
    }
    let _ = events.send(DriverEvent::Progress { fraction: 0.0 });
    k40.controller
        .run_job(
            &layers,
            |sent, total| {
                let fraction = if total > 0 { sent as f64 / total as f64 } else { 0.0 };
                let _ = events.send(DriverEvent::Progress { fraction });
            },
            stop,
            pause,
        )
        .map_err(|e| format!("K40 job failed: {e}"))?;
    k40.job = true;
    Ok(())
}

fn start_moshi(moshi: &mut Moshi, spec: &JobSpec, events: &Sender<DriverEvent>, stop: &AtomicBool, pause: &AtomicBool) -> Result<(), String> {
    let layers: Vec<er_moshi::Layer> = spec
        .layers
        .layers
        .iter()
        .map(|layer| er_moshi::Layer {
            speed_mm_s: layer.settings.speed,
            paths: layer.paths.iter().map(|path| (path.points.iter().map(|p| (p.x, p.y)).collect(), path.power > 0.0)).collect(),
        })
        .collect();
    if layers.iter().all(|layer| layer.paths.is_empty()) {
        return Err("The job has no path".into());
    }
    let _ = events.send(DriverEvent::Progress { fraction: 0.0 });
    moshi
        .controller
        .run_job(
            &layers,
            |sent, total| {
                let fraction = if total > 0 { sent as f64 / total as f64 } else { 0.0 };
                let _ = events.send(DriverEvent::Progress { fraction });
            },
            stop,
            pause,
        )
        .map_err(|e| format!("Moshiboard job failed: {e}"))?;
    moshi.job = true;
    Ok(())
}

fn start_newly(newly: &mut Newly, spec: &JobSpec, events: &Sender<DriverEvent>, stop: &AtomicBool, pause: &AtomicBool) -> Result<(), String> {
    let layers: Vec<er_newly::Layer> = spec
        .layers
        .layers
        .iter()
        .map(|layer| {
            let min = layer.settings.min_power;
            let max = layer.settings.max_power;
            let paths = layer
                .paths
                .iter()
                .map(|path| {
                    let pct = if path.power >= 1.0 { max } else { min + path.power as f64 * (max - min) };
                    (path.points.iter().map(|p| (p.x, p.y)).collect(), pct.clamp(0.0, 100.0))
                })
                .collect();
            er_newly::Layer { speed_mm_s: layer.settings.speed, paths }
        })
        .collect();
    if layers.iter().all(|layer| layer.paths.is_empty()) {
        return Err("The job has no path".into());
    }
    let _ = events.send(DriverEvent::Progress { fraction: 0.0 });
    newly
        .controller
        .run_job(
            &layers,
            |sent, total| {
                let fraction = if total > 0 { sent as f64 / total as f64 } else { 0.0 };
                let _ = events.send(DriverEvent::Progress { fraction });
            },
            stop,
            pause,
        )
        .map_err(|e| format!("Newly job failed: {e}"))?;
    newly.job = true;
    Ok(())
}

fn start_lp2(lp2: &mut Lp2, spec: &JobSpec, events: &Sender<DriverEvent>) -> Result<(), String> {
    lp2.queue = lp2_files(&spec.layers, lp2.settings.roller())?;
    lp2.files = lp2.queue.len();
    lp2.started = 0;
    lp2.reported_error = 0;
    lp2_next(lp2, events)
}

/// Uploads and starts the next LaserPecker 2 file in the queue.
fn lp2_next(lp2: &mut Lp2, events: &Sender<DriverEvent>) -> Result<(), String> {
    let Some(file) = lp2.queue.pop_front() else { return Ok(()) };
    lp2.started += 1;
    lp2.controller
        .run(&file.file, file.power, file.speed, file.passes, er_lp2::OBJECT_DIAMETER, |sent, total| {
            let fraction = if total > 0 { sent as f64 / total as f64 } else { 0.0 };
            let _ = events.send(DriverEvent::Progress { fraction });
        })
        .map_err(|e| format!("LaserPecker 2 job failed: {e}"))?;
    lp2.running = Some(Instant::now());
    lp2.engraving = false;
    lp2.progress = ShapeProgress::new(file.shapes, file.passes as usize);
    Ok(())
}

/// Polls the LaserPecker 2: follows the running file, starts the next one, and reports alarms.
/// Returns (state label, moving, whole job finished).
fn lp2_poll(lp2: &mut Lp2, events: &Sender<DriverEvent>) -> Result<(String, bool, bool), String> {
    let status = lp2.controller.query_status().map_err(|e| e.to_string())?;
    let mut finished = false;
    if let Some(since) = lp2.running {
        match status.state {
            Lp2State::Engraving => {
                lp2.engraving = true;
                let done = ((lp2.started - 1) as f64 + lp2.progress.update(status.progress, status.pass)) / lp2.files.max(1) as f64;
                let _ = events.send(DriverEvent::Progress { fraction: done });
            }
            Lp2State::Idle if lp2.engraving || since.elapsed() > LP2_START_GRACE => {
                lp2.running = None;
                if lp2.queue.is_empty() {
                    finished = true;
                } else {
                    lp2_next(lp2, events)?;
                }
            }
            _ => {}
        }
        let alarm = match (status.error, status.state) {
            (3, _) => Some("The LaserPecker's laser is too hot (temperature alarm). Let it cool down."),
            (_, Lp2State::Other(5)) => Some("The LaserPecker reported that the job failed."),
            _ => None,
        };
        let code = if status.error == 3 { 3 } else { 5 };
        if let Some(text) = alarm
            && lp2.reported_error != code
        {
            lp2.reported_error = code;
            let _ = events.send(DriverEvent::Error(text.to_string()));
        }
    }
    let label = match status.state {
        Lp2State::Idle => "Idle",
        Lp2State::Engraving => "Engraving",
        Lp2State::Preview => "Preview",
        Lp2State::Other(_) => "Busy",
    };
    Ok((label.to_string(), lp2.running.is_some(), finished))
}

/// The LaserPecker 2's files for a job: a G-code file per line layer, and a bitmap per engraving
/// layer at the resolution nearest its line interval.
fn lp2_files(job: &er_job::Job, roller: bool) -> Result<VecDeque<Lp2File>, String> {
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u32).unwrap_or(1);
    let mut files = VecDeque::new();
    for (i, layer) in job.layers.iter().enumerate() {
        let settings = &layer.settings;
        let paths: Vec<(Vec<(f64, f64)>, f32)> = layer.paths.iter().map(|path| (path.points.iter().map(|p| (p.x, p.y)).collect(), path.power)).collect();
        let job_id = seed.wrapping_mul(2_654_435_761).wrapping_add(i as u32 * 7919) | 1;
        let (power, speed) = (er_lp2::power_percent(settings.max_power), er_lp2::speed_percent(settings.speed));
        // The machine runs the passes itself: send one pass of the paths.
        let passes = settings.passes.clamp(1, u16::MAX as u32) as usize;
        let n = paths.len() / passes;
        let repeated = passes > 1 && n > 0 && paths.len().is_multiple_of(passes) && paths.chunks(n).all(|c| c == &paths[..n]);
        let one_pass = if repeated { &paths[..n] } else { &paths[..] };
        let passes = if one_pass.len() < paths.len() { passes } else { 1 };
        let raster = matches!(settings.mode, er_doc::LayerMode::Fill | er_doc::LayerMode::Image);
        let shapes: Vec<f64> = if raster || roller {
            vec![1.0; passes]
        } else {
            let lengths: Vec<f64> = one_pass
                .iter()
                .filter(|(p, power)| *power > 0.0 && p.len() >= 2)
                .map(|(p, _)| p.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum())
                .collect();
            lengths.repeat(passes)
        };
        let file = if raster || roller {
            er_lp2::job::image_file(one_pass, job_id, "EtchRay", er_lp2::Resolution::for_interval(settings.interval), roller)?
        } else {
            er_lp2::job::gcode_file(one_pass, job_id, "EtchRay")?
        };
        files.push_back(Lp2File { file, power, speed, passes: passes as u16, shapes });
    }
    if files.is_empty() {
        return Err("Nothing to engrave".into());
    }
    if roller && files.len() > 1 {
        return Err("With the electric roller, the LaserPecker 2 engraves one layer at a time. Put the design on one layer.".into());
    }
    Ok(files)
}

fn poll_backend(
    backend: &mut Option<Backend>,
    job: &mut Option<ActiveJob>,
    failures: &mut u32,
    last_state: &mut Option<(i64, i64, String, bool)>,
    events: &Sender<DriverEvent>,
    now: Instant,
) {
    let Some(active) = backend.as_mut() else { return };
    match active {
        Backend::Grbl(grbl) => {
            if grbl.is_streaming() {
                match grbl.pump() {
                    Ok(progress) => {
                        let fraction = if progress.total > 0 { progress.acked as f64 / progress.total as f64 } else { 0.0 };
                        let _ = events.send(DriverEvent::Progress { fraction });
                        if progress.done() {
                            let _ = events.send(DriverEvent::JobFinished);
                            *job = None;
                        }
                    }
                    Err(error) => {
                        let _ = grbl.stop();
                        let _ = events.send(DriverEvent::Error(format!("GRBL job stopped: {error}")));
                        *job = None;
                    }
                }
                let _ = grbl.request_status();
            } else if job.is_none() {
                match grbl.query_status(Duration::from_millis(300)) {
                    Ok(_) => *failures = 0,
                    Err(error) => {
                        *failures += 1;
                        if *failures >= 5 {
                            let _ = events.send(DriverEvent::Disconnected(Some(format!("Connection lost: {error}"))));
                            *backend = None;
                            *job = None;
                            return;
                        }
                    }
                }
            }
            if let Some(status) = &grbl.last_status {
                let (x, y) = grbl.work_position().unwrap_or((0.0, 0.0));
                send_state(events, last_state, x, y, status.state.clone(), grbl_moving(&status.state));
            }
        }
        Backend::Galvo(galvo) => match galvo.controller.poll() {
            Ok(running) => {
                if !running && galvo.job {
                    galvo.job = false;
                    let _ = events.send(DriverEvent::JobFinished);
                    *job = None;
                }
                send_state(events, last_state, galvo.at.0, galvo.at.1, if running { "Busy".into() } else { "Idle".into() }, running);
            }
            Err(error) => {
                *failures += 1;
                if *failures >= 5 {
                    let _ = events.send(DriverEvent::Disconnected(Some(format!("Connection lost: {error}"))));
                    *backend = None;
                    *job = None;
                }
            }
        },
        Backend::K40(k40) => {
            let s = k40.controller.status();
            if k40.job && s.state == "Idle" {
                k40.job = false;
                let _ = events.send(DriverEvent::JobFinished);
                *job = None;
            }
            send_state(events, last_state, s.x, s.y, s.state.into(), s.state == "Busy");
        }
        Backend::Moshi(m) => match m.controller.status() {
            Ok(s) => {
                if m.job && s.state == "Idle" {
                    m.job = false;
                    let _ = events.send(DriverEvent::JobFinished);
                    *job = None;
                }
                send_state(events, last_state, s.x, s.y, s.state, false);
            }
            Err(error) => {
                *failures += 1;
                if *failures >= 5 {
                    let _ = events.send(DriverEvent::Disconnected(Some(format!("Connection lost: {error}"))));
                    *backend = None;
                    *job = None;
                }
            }
        },
        Backend::Newly(n) => match n.controller.status() {
            Ok(s) => {
                if n.job && s.state == "Idle" {
                    n.job = false;
                    let _ = events.send(DriverEvent::JobFinished);
                    *job = None;
                }
                send_state(events, last_state, s.x, s.y, s.state, false);
            }
            Err(error) => {
                *failures += 1;
                if *failures >= 5 {
                    let _ = events.send(DriverEvent::Disconnected(Some(format!("Connection lost: {error}"))));
                    *backend = None;
                    *job = None;
                }
            }
        },
        Backend::Lp2(lp2) => match lp2_poll(lp2, events) {
            Ok((label, moving, finished)) => {
                if finished {
                    let _ = events.send(DriverEvent::JobFinished);
                    *job = None;
                }
                let (x, y) = (er_lp2::FIELD.0 / 2.0, er_lp2::FIELD.1 / 2.0);
                send_state(events, last_state, x, y, label, moving);
            }
            Err(error) => {
                *failures += 1;
                if *failures >= 5 {
                    let _ = events.send(DriverEvent::Disconnected(Some(format!("Connection lost: {error}"))));
                    *backend = None;
                    *job = None;
                }
            }
        },
        Backend::Ruida(controller) => match controller.state() {
            Ok(state) => {
                *failures = 0;
                send_state(events, last_state, state.x, state.y, format!("0x{:X}", state.status), state.status != 0);
                if let Some(active_job) = job.as_mut() {
                    if state.status != 0 {
                        active_job.saw_moving = true;
                    }
                    let elapsed = active_job.elapsed(now);
                    let fraction = if active_job.estimate > 0.0 { (elapsed / active_job.estimate).clamp(0.0, 1.0) } else { 0.0 };
                    let decile = (fraction * 10.0) as i32;
                    if decile != active_job.last_decile {
                        active_job.last_decile = decile;
                        let _ = events.send(DriverEvent::Progress { fraction });
                    }
                    let finished = (active_job.saw_moving && state.status == 0) || elapsed > active_job.estimate + 2.0;
                    if finished {
                        let _ = events.send(DriverEvent::JobFinished);
                        *job = None;
                    }
                }
            }
            Err(error) => {
                *failures += 1;
                if *failures >= 10 {
                    let _ = events.send(DriverEvent::Disconnected(Some(format!("Connection lost: {error}"))));
                    *backend = None;
                    *job = None;
                }
            }
        },
    }
}

fn send_state(events: &Sender<DriverEvent>, last: &mut Option<(i64, i64, String, bool)>, x: f64, y: f64, state: String, moving: bool) {
    let key = ((x * 1000.0).round() as i64, (y * 1000.0).round() as i64, state.clone(), moving);
    if last.as_ref() == Some(&key) {
        return;
    }
    *last = Some(key);
    let _ = events.send(DriverEvent::State { x, y, state, moving });
}


#[cfg(test)]
mod tests {
    use super::*;
    use er_geom::Point;

    fn job() -> er_job::Job {
        let mut settings = er_doc::Layer::new(0);
        settings.speed = 40.0;
        settings.min_power = 10.0;
        settings.max_power = 80.0;
        settings.passes = 2;
        let cut = er_job::JobPath { points: vec![Point::new(0.0, 0.0), Point::new(10.0, 0.0)], power: 1.0 };
        let off = er_job::JobPath { points: vec![Point::new(10.0, 0.0), Point::new(12.0, 0.0)], power: 0.0 };
        er_job::Job { layers: vec![er_job::JobLayer { index: 0, settings, paths: vec![cut, off] }], skipped: Vec::new() }
    }

    #[test]
    fn a_layered_job_maps_to_grbl_layers() {
        let layers = grbl_layers(&job());
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].speed, 40.0);
        assert_eq!(layers[0].passes, 2);
        assert_eq!(layers[0].paths.len(), 2);
        assert_eq!(layers[0].paths[1].power, 0.0);
    }

    #[test]
    fn a_layered_job_maps_to_galvo_layers() {
        let layers = galvo_layers(&job());
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].settings.speed, 40.0);
        assert_eq!(layers[0].settings.power, 80.0);
        assert!(layers[0].paths[0].1);
        assert!(!layers[0].paths[1].1, "power 0 is a laser-off path");
    }

    #[test]
    fn a_layered_job_becomes_laserpecker_files() {
        let files = lp2_files(&job(), false).expect("files");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].passes, 1);
        assert!(!files[0].file.bytes.is_empty());
        assert_eq!(files[0].file.kind, er_lp2::Kind::Gcode);
    }

    #[test]
    fn a_layered_job_maps_to_ruida_paths_in_micrometres() {
        let layers = ruida_layers(&job());
        assert_eq!(layers[0].paths.len(), 2);
        assert_eq!(layers[0].paths[0].points[1], (10_000, 0));
        assert!(layers[0].paths[0].laser);
        assert!(!layers[0].paths[1].laser, "power 0 is a laser-off traverse");
    }
}
