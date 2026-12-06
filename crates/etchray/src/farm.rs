//! Send to Farm: upload the current design, review the server's plan, and queue the jobs.
//!
//! The farm builds each machine's job (bed, origin, travel speed) and returns fit, estimate,
//! warnings and a preview; this window shows that before anything is queued. Credentials are a
//! per-user API token from the farm's Account page, stored with the app settings.

use eframe::egui;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::sync::mpsc::{channel, Receiver, Sender};

pub const FARM_KEY: &str = "etchray.farm";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FarmSettings {
    pub url: String,
    /// A user's API token (`Authorization: Bearer …`).
    pub token: String,
    /// The farm normally uses a self-signed certificate on a LAN.
    #[serde(default)]
    pub allow_invalid_cert: bool,
}

impl FarmSettings {
    /// A farm is configured when both the address and a token are present.
    pub fn configured(&self) -> bool {
        !self.url.trim().is_empty() && !self.token.trim().is_empty()
    }
}

impl Default for FarmSettings {
    fn default() -> Self {
        Self { url: "http://127.0.0.1:8788".into(), token: String::new(), allow_invalid_cert: false }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct FarmMachine {
    pub id: String,
    pub name: String,
    pub state: String,
    pub connected: bool,
    pub bed: [f64; 2],
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlanMachine {
    pub machine_id: String,
    pub machine_name: String,
    pub fit: bool,
    pub estimate_s: f64,
    #[serde(default)]
    pub warnings: Vec<String>,
    pub preview: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Planned {
    pub id: String,
    pub name: String,
    pub machines: Vec<PlanMachine>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Skipped {
    pub machine: String,
    pub reason: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Committed {
    pub created: Vec<String>,
    pub skipped: Vec<Skipped>,
}

enum Request {
    Machines(FarmSettings),
    Plan { settings: FarmSettings, name: String, design: String, machines: Vec<String> },
    Commit { settings: FarmSettings, plan: String },
    Preview { settings: FarmSettings, path: String, machine: String },
}

enum Event {
    Machines(Vec<FarmMachine>),
    Planned(Planned),
    Committed(Committed),
    Preview { machine: String, rgba: Vec<u8>, size: [usize; 2] },
    Error(String),
}

pub struct FarmWorker {
    tx: Sender<Request>,
    rx: Receiver<Event>,
}

impl FarmWorker {
    fn start() -> Self {
        let (tx, requests) = channel();
        let (events, rx) = channel();
        std::thread::Builder::new()
            .name("farm-client".into())
            .spawn(move || worker(requests, events))
            .expect("start the farm client thread");
        Self { tx, rx }
    }

    fn request(&self, request: Request) {
        let _ = self.tx.send(request);
    }

    fn poll(&self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }
}

pub struct FarmDialog {
    pub settings: FarmSettings,
    pub open: bool,
    worker: FarmWorker,
    /// The design snapshot taken when the window opened: (name, JSON).
    design: Option<(String, String)>,
    /// The name the farm will give the queued jobs.
    pub job_name: String,
    machines: Vec<FarmMachine>,
    selected: BTreeSet<String>,
    plan: Option<Planned>,
    committed: Option<Committed>,
    previews: HashMap<String, egui::TextureHandle>,
    busy: bool,
    message: String,
}

impl Default for FarmDialog {
    fn default() -> Self {
        Self::new(FarmSettings::default())
    }
}

impl FarmDialog {
    pub fn new(settings: FarmSettings) -> Self {
        Self {
            settings,
            open: false,
            worker: FarmWorker::start(),
            design: None,
            job_name: String::new(),
            machines: Vec::new(),
            selected: BTreeSet::new(),
            plan: None,
            committed: None,
            previews: HashMap::new(),
            busy: false,
            message: String::new(),
        }
    }

    /// Opens the window with a snapshot of the design, and asks the farm for its machines.
    pub fn open(&mut self, name: String, design: String) {
        self.job_name = name.clone();
        self.design = Some((name, design));
        self.open = true;
        self.plan = None;
        self.committed = None;
        self.previews.clear();
        self.load_machines();
    }

    fn load_machines(&mut self) {
        if self.settings.url.trim().is_empty() || self.settings.token.trim().is_empty() {
            self.message = "Enter the farm's address and an API token (Account page in the console).".into();
            return;
        }
        self.busy = true;
        self.message = "Loading machines…".into();
        self.worker.request(Request::Machines(self.settings.clone()));
    }

    fn plan(&mut self) {
        let Some((_, design)) = &self.design else { return };
        let design = design.clone();
        let name = if self.job_name.trim().is_empty() { "Design".to_string() } else { self.job_name.trim().to_string() };
        if self.selected.is_empty() {
            self.message = "Choose at least one machine.".into();
            return;
        }
        self.busy = true;
        self.plan = None;
        self.committed = None;
        self.message = "Planning…".into();
        self.worker.request(Request::Plan {
            settings: self.settings.clone(),
            name,
            design,
            machines: self.selected.iter().cloned().collect(),
        });
    }

    fn commit(&mut self) {
        let Some(plan) = &self.plan else { return };
        self.busy = true;
        self.message = "Queuing…".into();
        self.worker.request(Request::Commit { settings: self.settings.clone(), plan: plan.id.clone() });
    }

    /// Applies worker events and builds preview textures.
    pub fn poll(&mut self, ctx: &egui::Context) {
        for event in self.worker.poll() {
            match event {
                Event::Machines(machines) => {
                    self.selected = machines.iter().map(|m| m.id.clone()).collect();
                    self.machines = machines;
                    self.busy = false;
                    self.message = if self.machines.is_empty() { "The farm has no machines.".into() } else { String::new() };
                }
                Event::Planned(plan) => {
                    self.busy = false;
                    self.message = String::new();
                    for machine in &plan.machines {
                        if let (Some(path), None) = (&machine.preview, &machine.error) {
                            self.worker.request(Request::Preview {
                                settings: self.settings.clone(),
                                path: path.clone(),
                                machine: machine.machine_id.clone(),
                            });
                        }
                    }
                    self.plan = Some(plan);
                }
                Event::Committed(committed) => {
                    self.busy = false;
                    self.message = format!("Queued {} job(s).", committed.created.len());
                    self.committed = Some(committed);
                }
                Event::Preview { machine, rgba, size } => {
                    let image = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
                    let texture = ctx.load_texture(format!("farm-preview-{machine}"), image, egui::TextureOptions::LINEAR);
                    self.previews.insert(machine, texture);
                }
                Event::Error(error) => {
                    self.busy = false;
                    self.message = error;
                }
            }
        }
    }

    pub fn ui(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        // Responses arrive on the worker thread, outside egui's event loop.
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
        let mut open = self.open;
        egui::Window::new("Send to Farm").open(&mut open).default_width(640.0).resizable(true).show(ctx, |ui| {
            ui.label("The farm builds and runs the job; this computer only sends the design.");
            ui.horizontal(|ui| {
                if self.settings.configured() {
                    ui.weak(format!("Farm: {}", self.settings.url));
                    if self.settings.allow_invalid_cert {
                        ui.weak("· self-signed certificate allowed");
                    }
                } else {
                    ui.colored_label(egui::Color32::from_rgb(230, 180, 60), "Set the farm address and API token in Settings first.");
                }
                if ui.add_enabled(!self.busy && self.settings.configured(), egui::Button::new("Load machines")).clicked() {
                    self.load_machines();
                }
            });
            ui.horizontal(|ui| {
                ui.label("Job name");
                ui.add(egui::TextEdit::singleline(&mut self.job_name).desired_width(300.0));
                if let Some((name, _)) = &self.design {
                    ui.weak(format!("Design: {name}"));
                }
            });
            if !self.machines.is_empty() {
                ui.separator();
                ui.label("Machines");
                for index in 0..self.machines.len() {
                    let (id, name, state, bed) = {
                        let machine = &self.machines[index];
                        (machine.id.clone(), machine.name.clone(), machine.state.clone(), machine.bed)
                    };
                    let mut on = self.selected.contains(&id);
                    let connected = self.machines[index].connected;
                    let label = format!("{name} — {state}{} — {}×{} mm", if connected { "" } else { " (not connected)" }, bed[0].round(), bed[1].round());
                    if ui.checkbox(&mut on, label).changed() {
                        if on {
                            self.selected.insert(id);
                        } else {
                            self.selected.remove(&id);
                        }
                        // The plan was made for a different set of machines.
                        self.plan = None;
                        self.committed = None;
                    }
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                let can_plan = !self.busy && !self.selected.is_empty() && self.design.is_some();
                if ui.add_enabled(can_plan, egui::Button::new("Plan")).clicked() {
                    self.plan();
                }
                if let Some(plan) = &self.plan {
                    let ready = plan.machines.iter().filter(|m| m.fit && m.error.is_none()).count();
                    if ui.add_enabled(!self.busy && ready > 0, egui::Button::new(format!("Queue {ready} machine(s)"))).clicked() {
                        self.commit();
                    }
                }
            });
            if let Some(plan) = &self.plan {
                ui.separator();
                ui.label(format!("Plan for {}", plan.name));
                for machine in &plan.machines {
                    ui.horizontal(|ui| {
                        let ok = machine.fit && machine.error.is_none();
                        ui.colored_label(if ok { egui::Color32::from_rgb(60, 200, 120) } else { egui::Color32::from_rgb(230, 80, 80) }, if ok { "✓" } else { "✗" });
                        ui.label(&machine.machine_name);
                        if let Some(error) = &machine.error {
                            ui.weak(error);
                        } else {
                            ui.weak(format!("{:.0} s", machine.estimate_s));
                        }
                    });
                    for warning in &machine.warnings {
                        ui.weak(format!("    {warning}"));
                    }
                    if let Some(texture) = self.previews.get(&machine.machine_id) {
                        ui.image((texture.id(), egui::vec2(240.0, 160.0)));
                    }
                }
            }
            if let Some(committed) = &self.committed {
                ui.separator();
                ui.label(format!("Queued {} job(s).", committed.created.len()));
                for skip in &committed.skipped {
                    ui.weak(format!("{} skipped: {}", skip.machine, skip.reason));
                }
            }
            if !self.message.is_empty() {
                ui.separator();
                ui.weak(&self.message);
                if self.busy {
                    ui.spinner();
                }
            }
        });
        self.open = open;
    }
}

// -- the worker thread ----------------------------------------------------

fn worker(requests: Receiver<Request>, events: Sender<Event>) {
    while let Ok(request) = requests.recv() {
        let result = match request {
            Request::Machines(settings) => machines(&settings).map(Event::Machines),
            Request::Plan { settings, name, design, machines: ids } => plan(&settings, &name, &design, &ids).map(Event::Planned),
            Request::Commit { settings, plan } => commit(&settings, &plan).map(Event::Committed),
            Request::Preview { settings, path, machine } => preview(&settings, &path).map(|(rgba, size)| Event::Preview { machine, rgba, size }),
        };
        let _ = events.send(result.unwrap_or_else(Event::Error));
    }
}

fn base(settings: &FarmSettings) -> String {
    settings.url.trim().trim_end_matches('/').to_string()
}

fn agent(settings: &FarmSettings) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder().disable_verification(settings.allow_invalid_cert).build();
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(120)))
        .tls_config(tls)
        .build();
    ureq::Agent::new_with_config(config)
}

fn error_from(value: &Value, status: u16) -> String {
    value.get("error").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("the farm answered HTTP {status}"))
}

fn get_json<T: serde::de::DeserializeOwned>(settings: &FarmSettings, path: &str) -> Result<T, String> {
    let url = format!("{}{path}", base(settings));
    let mut response = agent(settings)
        .get(&url)
        .header("Authorization", format!("Bearer {}", settings.token.trim()))
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    let status = response.status().as_u16();
    let value: Value = response.body_mut().read_json().map_err(|e| format!("{url}: {e}"))?;
    if status >= 400 {
        return Err(error_from(&value, status));
    }
    serde_json::from_value(value.clone()).map_err(|e| format!("unexpected answer: {e} ({value})"))
}

fn machines(settings: &FarmSettings) -> Result<Vec<FarmMachine>, String> {
    #[derive(Deserialize)]
    struct Snapshot {
        machines: Vec<FarmMachine>,
    }
    Ok(get_json::<Snapshot>(settings, "/api/v1/machines")?.machines)
}

fn plan(settings: &FarmSettings, name: &str, design: &str, machine_ids: &[String]) -> Result<Planned, String> {
    let design: Value = serde_json::from_str(design).map_err(|e| format!("the design is not valid JSON: {e}"))?;
    let body = serde_json::json!({ "name": name, "design": design, "machine_ids": machine_ids });
    let url = format!("{}/api/v1/batches/plan", base(settings));
    let mut response = agent(settings)
        .post(&url)
        .header("Authorization", format!("Bearer {}", settings.token.trim()))
        .send_json(&body)
        .map_err(|e| format!("{url}: {e}"))?;
    let status = response.status().as_u16();
    let value: Value = response.body_mut().read_json().map_err(|e| format!("{url}: {e}"))?;
    if status >= 400 {
        return Err(error_from(&value, status));
    }
    serde_json::from_value(value.clone()).map_err(|e| format!("unexpected answer: {e} ({value})"))
}

fn commit(settings: &FarmSettings, plan: &str) -> Result<Committed, String> {
    let url = format!("{}/api/v1/plans/{plan}/commit", base(settings));
    let mut response = agent(settings)
        .post(&url)
        .header("Authorization", format!("Bearer {}", settings.token.trim()))
        .send_empty()
        .map_err(|e| format!("{url}: {e}"))?;
    let status = response.status().as_u16();
    let value: Value = response.body_mut().read_json().map_err(|e| format!("{url}: {e}"))?;
    if status >= 400 {
        return Err(error_from(&value, status));
    }
    serde_json::from_value(value).map_err(|e| format!("unexpected answer: {e}"))
}

fn preview(settings: &FarmSettings, path: &str) -> Result<(Vec<u8>, [usize; 2]), String> {
    let url = format!("{}{path}", base(settings));
    let mut response = agent(settings)
        .get(&url)
        .header("Authorization", format!("Bearer {}", settings.token.trim()))
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    let status = response.status().as_u16();
    if status >= 400 {
        return Err(format!("preview: HTTP {status}"));
    }
    let bytes = response.body_mut().read_to_vec().map_err(|e| format!("{url}: {e}"))?;
    let image = image::load_from_memory(&bytes).map_err(|e| format!("preview: {e}"))?.to_rgba8();
    let (width, height) = image.dimensions();
    Ok((image.into_raw(), [width as usize, height as usize]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny farm stand-in: checks the bearer token and answers with the shapes the client
    /// expects. Runs on localhost so the real ureq path is exercised.
    fn serve(responses: Vec<(&'static str, &'static str)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let server = tiny_http::Server::http("127.0.0.1:0").expect("test server");
        let port = server.server_addr().to_ip().expect("tcp address").port();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (index, request) in server.incoming_requests().take(responses.len()).enumerate() {
                seen.push(format!("{} {}", request.method(), request.url()));
                seen.push(
                    request
                        .headers()
                        .iter()
                        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case("authorization"))
                        .map(|h| h.value.as_str().to_string())
                        .unwrap_or_default(),
                );
                let (_, body) = responses[index];
                let _ = request.respond(tiny_http::Response::from_string(body).with_header("Content-Type: application/json".parse::<tiny_http::Header>().unwrap()));
            }
            seen
        });
        (format!("http://127.0.0.1:{port}"), handle)
    }

    #[test]
    fn machines_are_read_with_the_bearer_token() {
        let (url, handle) = serve(vec![("/api/v1/machines", r#"{"server":{},"machines":[{"id":"ruida","name":"Ruida","state":"idle","connected":true,"bed":[600.0,400.0]}]}"#)]);
        let settings = FarmSettings { url, token: "secret".into(), allow_invalid_cert: false };
        let machines = machines(&settings).expect("machines");
        assert_eq!(machines.len(), 1);
        assert_eq!(machines[0].id, "ruida");
        let seen = handle.join().unwrap();
        assert!(seen.iter().any(|line| line == "GET /api/v1/machines"), "{seen:?}");
        assert!(seen.iter().any(|line| line == "Bearer secret"), "{seen:?}");
    }

    #[test]
    fn a_plan_answer_is_parsed_and_farm_errors_are_read() {
        let (url, _handle) = serve(vec![(
            "/api/v1/batches/plan",
            r#"{"id":"plan-1","name":"Sign","machines":[{"machine_id":"ruida","machine_name":"Ruida","fit":true,"estimate_s":38.4,"warnings":[],"preview":"/api/v1/plans/plan-1/ruida.png","error":null}]}"#,
        )]);
        let settings = FarmSettings { url, token: "secret".into(), allow_invalid_cert: false };
        let planned = plan(&settings, "Sign", "{\"format_version\":2}", &["ruida".into()]).expect("plan");
        assert_eq!(planned.id, "plan-1");
        assert!(planned.machines[0].fit);

        let (url, _handle) = serve(vec![("/api/v1/batches/plan", r#"{"error":"unknown machine \"nope\""}"#)]);
        let settings = FarmSettings { url, token: "secret".into(), allow_invalid_cert: false };
        let refused = plan(&settings, "Sign", "{}", &["nope".into()]).expect_err("refused");
        assert!(refused.contains("unknown machine"), "{refused}");
    }
}
