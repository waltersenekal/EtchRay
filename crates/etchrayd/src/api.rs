//! HTTP API and the built-in web console.

use crate::audit::{Audit, Entry};
use crate::auth::{self, Auth, ClientIp, LoginError};
use crate::config::{validate_machine, ConfigStore, MachineConfig, TlsConfig};
use crate::tls::Tls;
use crate::farm::{Cmd, Farm, FarmSnapshot, JobDetail, MachineSnapshot, MachineState};
use crate::plans::Plans;
use crate::users::{AuthUser, Role, UserPatch, Users, MIN_PASSWORD};
use axum::extract::{DefaultBodyLimit, Extension, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{any, delete, get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use tower_http::services::{ServeDir, ServeFile};

#[derive(Clone)]
pub struct AppState {
    pub farm: Arc<Farm>,
    pub auth: Arc<Auth>,
    pub users: Arc<Users>,
    pub audit: Arc<Audit>,
    pub config: Arc<ConfigStore>,
    pub plans: Arc<Plans>,
    pub tls: Arc<Tls>,
    pub upstream: String,
    pub web: WebInfo,
}

#[derive(Clone)]
pub struct WebInfo {
    /// Directory holding the built console, when one was found.
    pub dir: Option<PathBuf>,
}

pub(crate) type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self { status, message: message.into() }
    }

    pub fn not_found(what: &str) -> Self {
        Self::new(StatusCode::NOT_FOUND, format!("{what} not found"))
    }

    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    pub(crate) fn text(&self) -> &str {
        &self.message
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

pub fn router(state: AppState) -> Router {
    // Admin-only: accounts, tokens and the audit trail.
    let admin: Router<AppState> = Router::new()
        .route("/api/v1/users", get(list_users).post(create_user))
        .route("/api/v1/users/{id}", patch(update_user).delete(delete_user))
        .route("/api/v1/users/{id}/tokens", post(admin_create_token))
        .route("/api/v1/users/{id}/tokens/{token}", delete(admin_revoke_token))
        .route("/api/v1/audit", get(read_audit))
        .route("/api/v1/settings", get(get_settings).put(put_settings))
        .route("/api/v1/machines", post(create_machine))
        .route("/api/v1/machines/import", post(import_machines))
        .route("/api/v1/machines/{id}", patch(update_machine).delete(delete_machine))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth::require_admin));

    let protected: Router<AppState> = Router::new()
        .route("/api/v1/me", get(me))
        .route("/api/v1/me/password", post(change_own_password))
        .route("/api/v1/me/tokens", get(list_own_tokens).post(create_own_token))
        .route("/api/v1/me/tokens/{token}", delete(revoke_own_token))
        .merge(admin)
        .route("/api/v1/system", get(system))
        .route("/api/v1/machines", get(machines))
        .route("/api/v1/machines/{id}", get(machine))
        .route("/api/v1/machines/{id}/connect", post(connect))
        .route("/api/v1/machines/{id}/disconnect", post(disconnect))
        .route("/api/v1/machines/{id}/jog", post(jog))
        .route("/api/v1/machines/{id}/home", post(home))
        .route("/api/v1/machines/{id}/unload", post(unload_bed))
        .route("/api/v1/machines/{id}/lock", post(lock_machine).delete(unlock_machine))
        // A design snapshot can carry images, so this one route gets a much larger body limit.
        .route("/api/v1/batches/plan", post(create_plan).layer(DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/v1/plans/{plan}/{file}", get(plan_preview))
        .route("/api/v1/plans/{plan}/commit", post(commit_plan))
        .route("/api/v1/jobs/{id}", get(job))
        .route("/api/v1/jobs/{id}/start", post(start_job))
        .route("/api/v1/jobs/{id}/pause", post(pause_job))
        .route("/api/v1/jobs/{id}/resume", post(resume_job))
        .route("/api/v1/jobs/{id}/stop", post(stop_job))
        .route("/api/v1/jobs/{id}/skip", post(skip_job))
        .route("/api/v1/jobs/{id}/unload", post(unload_job))
        .route("/api/v1/jobs/{id}/cancel", post(cancel_job))
        .route("/api/v1/jobs/{id}/move", post(move_job))
        .route("/api/v1/events", get(events))
        // Model Context Protocol endpoint. Like the plan route it can carry an image-bearing design.
        .route("/mcp", post(crate::mcp::endpoint).layer(DefaultBodyLimit::max(64 * 1024 * 1024)))
        .layer(middleware::from_fn_with_state(state.clone(), audit_mutations))
        .layer(middleware::from_fn_with_state(state.clone(), auth::require_auth));

    let public: Router<AppState> = Router::new()
        .route("/healthz", get(healthz))
        .route("/api/v1/setup", get(setup_status).post(setup))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/{*rest}", any(api_not_found));

    let mut app = Router::new()
        .merge(public)
        .merge(protected)
        .layer(middleware::from_fn(auth::client_ip));
    if let Some(dir) = &state.web.dir {
        let index = dir.join("index.html");
        app = app.fallback_service(ServeDir::new(dir).fallback(ServeFile::new(index)));
    } else {
        app = app.route("/", get(setup_page));
    }
    app.with_state(state)
}

async fn healthz() -> Json<Value> {
    Json(json!({ "ok": true, "service": "etchrayd" }))
}

async fn api_not_found() -> ApiError {
    ApiError::not_found("endpoint")
}

async fn me(Extension(user): Extension<AuthUser>) -> Json<Value> {
    Json(user_json(&user))
}

fn user_json(user: &AuthUser) -> Value {
    json!({ "id": user.id, "username": user.username, "name": user.name, "role": user.role })
}

async fn system(State(app): State<AppState>) -> Json<Value> {
    let snapshot = app.farm.snapshot();
    Json(json!({
        "server": snapshot.server,
        "web_built": app.web.dir.is_some(),
        "web_dir": app.web.dir.as_ref().map(|d| d.display().to_string()),
        "machines": snapshot.machines.len(),
    }))
}

async fn machines(State(app): State<AppState>) -> Json<FarmSnapshot> {
    Json(app.farm.snapshot())
}

async fn machine(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<MachineSnapshot>> {
    app.farm.machine(&id).map(|m| Json(m.snapshot())).ok_or_else(|| ApiError::not_found("machine"))
}

pub(crate) fn send(app: &AppState, id: &str, cmd: Cmd) -> ApiResult<Json<Value>> {
    let machine = app.farm.machine(id).ok_or_else(|| ApiError::not_found("machine"))?;
    if machine.send(cmd) {
        Ok(Json(json!({ "ok": true })))
    } else {
        Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "machine is not accepting commands"))
    }
}

async fn connect(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    send(&app, &id, Cmd::Connect)
}

async fn disconnect(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    send(&app, &id, Cmd::Disconnect)
}

async fn home(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    send(&app, &id, Cmd::Home)
}

/// Clears the bed of a machine that has no job of ours, e.g. one that was still cutting when the
/// server connected to it. Only valid once the controller reports idle.
async fn unload_bed(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    unload_bed_op(&app, &id)
}

pub(crate) fn unload_bed_op(app: &AppState, id: &str) -> ApiResult<Json<Value>> {
    let machine = app.farm.machine(id).ok_or_else(|| ApiError::not_found("machine"))?;
    if machine.snapshot().state != MachineState::AwaitingUnload {
        return Err(ApiError::new(StatusCode::CONFLICT, "There is nothing to unload"));
    }
    send(app, id, Cmd::Unload)
}

#[derive(Deserialize)]
struct JogBody {
    dx: f64,
    dy: f64,
}

async fn jog(State(app): State<AppState>, Path(id): Path<String>, Json(body): Json<JogBody>) -> ApiResult<Json<Value>> {
    jog_op(&app, &id, body.dx, body.dy)
}

pub(crate) fn jog_op(app: &AppState, id: &str, dx: f64, dy: f64) -> ApiResult<Json<Value>> {
    if !dx.is_finite() || !dy.is_finite() || dx.abs() > 10_000.0 || dy.abs() > 10_000.0 {
        return Err(ApiError::bad("invalid jog distance"));
    }
    send(app, id, Cmd::Jog(dx, dy))
}

#[derive(Deserialize)]
struct LockBody {
    #[serde(default)]
    message: String,
}

async fn lock_machine(State(app): State<AppState>, Path(id): Path<String>, Json(body): Json<LockBody>) -> ApiResult<Json<Value>> {
    lock_machine_op(&app, &id, &body.message)
}

pub(crate) fn lock_machine_op(app: &AppState, id: &str, message: &str) -> ApiResult<Json<Value>> {
    let message = if message.trim().is_empty() { "Machine is being serviced".to_string() } else { message.to_string() };
    send(app, id, Cmd::Lock(Some(message)))
}

async fn unlock_machine(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    unlock_machine_op(&app, &id)
}

pub(crate) fn unlock_machine_op(app: &AppState, id: &str) -> ApiResult<Json<Value>> {
    send(app, id, Cmd::Lock(None))
}

#[derive(Deserialize)]
struct PlanBody {
    #[serde(default)]
    name: String,
    /// The `.etchray` document, as JSON.
    design: Value,
    machine_ids: Vec<String>,
}

/// Plans a design for one or more machines: builds each job, checks the bed, estimates and renders
/// a preview. Nothing is queued; that is the commit step.
async fn create_plan(State(app): State<AppState>, Extension(actor): Extension<AuthUser>, Json(body): Json<PlanBody>) -> ApiResult<Json<Value>> {
    plan_create_op(&app, &actor, &body.name, &body.design, &body.machine_ids)
}

pub(crate) fn plan_create_op(app: &AppState, actor: &AuthUser, name: &str, design_value: &Value, machine_ids: &[String]) -> ApiResult<Json<Value>> {
    if machine_ids.is_empty() {
        return Err(ApiError::bad("choose at least one machine"));
    }
    let design = serde_json::to_string(design_value).map_err(|error| ApiError::bad(format!("design: {error}")))?;
    let doc = er_doc::Document::from_json(&design).map_err(|error| ApiError::bad(format!("design: {error}")))?;
    let mut configs = Vec::new();
    for id in machine_ids {
        let machine = app.farm.machine(id).ok_or_else(|| ApiError::bad(format!("unknown machine {id:?}")))?;
        configs.push(machine.cfg.clone());
    }
    let name = if name.trim().is_empty() { "Design".to_string() } else { name.trim().to_string() };
    let plan = app
        .plans
        .create(&doc, &name, &actor.username, &configs)
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error))?;
    Ok(Json(json!(plan)))
}

/// Queues every machine of a plan that fits and has not changed since planning. Each job keeps the
/// built layers, so the driver streams the real design rather than a stand-in.
async fn commit_plan(State(app): State<AppState>, Path(plan): Path<String>) -> ApiResult<Json<Value>> {
    plan_commit_op(&app, &plan)
}

pub(crate) fn plan_commit_op(app: &AppState, plan: &str) -> ApiResult<Json<Value>> {
    let Some((name, sources)) = app.plans.commit_sources(plan) else {
        return Err(ApiError::not_found("plan"));
    };
    let mut created = Vec::new();
    let mut skipped = Vec::new();
    for source in sources {
        if let Some(error) = source.error {
            skipped.push(json!({ "machine": source.machine_id, "reason": error }));
            continue;
        }
        if !source.fit {
            skipped.push(json!({ "machine": source.machine_id, "reason": "the design does not fit this bed" }));
            continue;
        }
        let Some(machine) = app.farm.machine(&source.machine_id) else {
            skipped.push(json!({ "machine": source.machine_id, "reason": "the machine is no longer in the farm" }));
            continue;
        };
        if machine.cfg != source.cfg {
            skipped.push(json!({ "machine": source.machine_id, "reason": "the machine changed since planning; plan again" }));
            continue;
        }
        let id = format!("job-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        let job = crate::farm::Job::from_plan(id.clone(), source.machine_id.clone(), name.clone(), source.job, source.estimate_s, source.preview);
        if machine.send(Cmd::Enqueue(Box::new(job))) {
            created.push(id);
        } else {
            skipped.push(json!({ "machine": source.machine_id, "reason": "the machine is not accepting commands" }));
        }
    }
    Ok(Json(json!({ "created": created, "skipped": skipped })))
}

async fn plan_preview(State(app): State<AppState>, Path((plan, file)): Path<(String, String)>) -> Response {
    let machine = file.strip_suffix(".png");
    let Some(machine) = machine else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "no such preview" }))).into_response();
    };
    let Some(path) = app.plans.preview_path(&plan, machine) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "no such preview" }))).into_response();
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, HeaderValue::from_static("image/png"))], bytes).into_response(),
        Err(_) => (StatusCode::NOT_FOUND, Json(json!({ "error": "no such preview" }))).into_response(),
    }
}

async fn job(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<JobDetail>> {
    let machine = app.farm.machine_of_job(&id).ok_or_else(|| ApiError::not_found("job"))?;
    machine.job_detail(&id).map(Json).ok_or_else(|| ApiError::not_found("job"))
}

#[derive(Clone, Copy)]
pub(crate) enum JobAction {
    Start,
    Pause,
    Resume,
    Stop,
    Unload,
    Skip,
    Cancel,
}

/// Checks the action against the machine as it is now, then queues it. The machine actor remains
/// the authority; this makes the HTTP answer honest instead of accepting a command it will refuse.
pub(crate) fn job_command(app: &AppState, id: &str, action: JobAction) -> ApiResult<Json<Value>> {
    let machine = app.farm.machine_of_job(id).ok_or_else(|| ApiError::not_found("job"))?;
    let snapshot = machine.snapshot();
    let current = snapshot.current.as_ref().is_some_and(|job| job.id == id);
    let allowed = match action {
        JobAction::Start => {
            snapshot.state == MachineState::AwaitingLoad
                && current
                && snapshot.service_lock.is_none()
                && snapshot.start_authority != "button"
        }
        JobAction::Pause => snapshot.state == MachineState::Running && current,
        JobAction::Resume => snapshot.state == MachineState::Paused && current,
        JobAction::Stop => {
            matches!(snapshot.state, MachineState::Preparing | MachineState::Running | MachineState::Paused) && current
        }
        JobAction::Unload => snapshot.state == MachineState::AwaitingUnload && current,
        JobAction::Skip => snapshot.state == MachineState::AwaitingLoad && current,
        JobAction::Cancel => {
            snapshot.queue.iter().any(|job| job.id == id)
                || (snapshot.state == MachineState::AwaitingLoad && current)
        }
    };
    if !allowed {
        let reason = match action {
            JobAction::Start if snapshot.service_lock.is_some() => {
                format!("Machine is locked: {}", snapshot.service_lock.as_deref().unwrap_or("in use"))
            }
            JobAction::Start if snapshot.start_authority == "button" => {
                "This machine starts only from its hardware button".to_string()
            }
            JobAction::Start if !current => "That job is queued, not on the bed".to_string(),
            JobAction::Start => format!("No job is waiting to start (machine is {})", snapshot.state.label()),
            JobAction::Pause => "Only a running job can be paused".to_string(),
            JobAction::Resume => "The job is not paused".to_string(),
            JobAction::Stop => "No running job to stop".to_string(),
            JobAction::Unload => "There is nothing to unload".to_string(),
            JobAction::Skip => "No waiting job to skip".to_string(),
            JobAction::Cancel => "Only a queued job can be cancelled".to_string(),
        };
        return Err(ApiError::new(StatusCode::CONFLICT, reason));
    }
    let cmd = match action {
        JobAction::Start => Cmd::Start(id.to_string()),
        JobAction::Pause => Cmd::Pause,
        JobAction::Resume => Cmd::Resume,
        JobAction::Stop => Cmd::Stop,
        JobAction::Unload => Cmd::Unload,
        JobAction::Skip => Cmd::Skip,
        JobAction::Cancel => Cmd::Cancel(id.to_string()),
    };
    if machine.send(cmd) {
        Ok(Json(json!({ "ok": true })))
    } else {
        Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "machine is not accepting commands"))
    }
}

async fn start_job(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    job_command(&app, &id, JobAction::Start)
}

async fn pause_job(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    job_command(&app, &id, JobAction::Pause)
}

async fn resume_job(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    job_command(&app, &id, JobAction::Resume)
}

async fn stop_job(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    job_command(&app, &id, JobAction::Stop)
}

async fn unload_job(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    job_command(&app, &id, JobAction::Unload)
}

async fn skip_job(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    job_command(&app, &id, JobAction::Skip)
}


#[derive(Deserialize)]
struct MoveBody {
    /// -1 moves the job one place up, 1 one place down.
    delta: i32,
}

/// Reorders a queued job. The job on the bed has its own place until it is done, so it cannot be
/// moved here.
async fn move_job(State(app): State<AppState>, Path(id): Path<String>, Json(body): Json<MoveBody>) -> ApiResult<Json<Value>> {
    move_job_op(&app, &id, body.delta)
}

pub(crate) fn move_job_op(app: &AppState, id: &str, delta: i32) -> ApiResult<Json<Value>> {
    if delta != -1 && delta != 1 {
        return Err(ApiError::bad("delta must be -1 or 1"));
    }
    let machine = app.farm.machine_of_job(id).ok_or_else(|| ApiError::not_found("job"))?;
    let snapshot = machine.snapshot();
    if snapshot.current.as_ref().is_some_and(|job| job.id == id) {
        return Err(ApiError::new(StatusCode::CONFLICT, "the job on the bed cannot be moved"));
    }
    if machine.send(Cmd::Move(id.to_string(), delta)) {
        Ok(Json(json!({ "ok": true })))
    } else {
        Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "machine is not accepting commands"))
    }
}

async fn cancel_job(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    job_command(&app, &id, JobAction::Cancel)
}

async fn events(State(app): State<AppState>) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let receiver = app.farm.events.subscribe();
    let stream = BroadcastStream::new(receiver).filter_map(|item| match item {
        Ok(json) => Some(Ok(Event::default().data(json))),
        Err(_) => None,
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

#[derive(Deserialize)]
struct LoginBody {
    username: String,
    password: String,
}

#[derive(Deserialize)]
struct SetupBody {
    token: String,
    username: String,
    #[serde(default)]
    name: String,
    password: String,
}

#[derive(Deserialize)]
struct NewUserBody {
    username: String,
    #[serde(default)]
    name: String,
    password: String,
    #[serde(default)]
    role: Option<Role>,
}

#[derive(Deserialize)]
struct UpdateUserBody {
    name: Option<String>,
    role: Option<Role>,
    enabled: Option<bool>,
    password: Option<String>,
}

#[derive(Deserialize)]
struct PasswordBody {
    current: String,
    new: String,
}

#[derive(Deserialize)]
struct TokenBody {
    #[serde(default)]
    label: String,
}

#[derive(Deserialize)]
struct AuditQuery {
    #[serde(default)]
    limit: Option<usize>,
    actor: Option<String>,
    result: Option<String>,
    q: Option<String>,
}

fn set_session_cookie(app: &AppState, response: &mut Response, session: &str, secure: bool) {
    if let Ok(value) = HeaderValue::from_str(&app.auth.cookie(session, secure)) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
}

fn audit_login(app: &AppState, username: &str, ip: &str, result: &str, detail: &str) {
    let mut entry = Entry::ok("auth.login").ip(ip).result(result).detail(detail);
    entry.actor = Some(username.to_string());
    app.audit.record(entry);
}

/// Whether the first admin still has to be created, so the page knows which form to show.
async fn setup_status(State(app): State<AppState>) -> Json<Value> {
    Json(json!({ "complete": !app.users.is_empty(), "min_password": MIN_PASSWORD }))
}

/// The bootstrap flow: the token from `admin-token` creates the first admin account.
async fn setup(State(app): State<AppState>, Extension(ClientIp(ip)): Extension<ClientIp>, headers: HeaderMap, Json(body): Json<SetupBody>) -> Response {
    if !app.users.is_empty() {
        return (StatusCode::CONFLICT, Json(json!({ "error": "the farm already has accounts" }))).into_response();
    }
    if !app.auth.verify_bootstrap(&body.token) {
        let mut entry = Entry::ok("setup.denied").ip(&ip).result("denied").detail("wrong bootstrap token");
        entry.actor = Some(body.username.clone());
        app.audit.record(entry);
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "that token is not the one on the server" }))).into_response();
    }
    let user = match app.users.create(&body.username, &body.name, &body.password, Role::Admin, None) {
        Ok(user) => user,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response(),
    };
    app.auth.complete_bootstrap();
    app.audit.record(Entry::ok("setup.admin-created").by(Some(&user.auth()), &ip).target(&user.username));
    let session = app.auth.start_session(&user, true);
    let secure = app.auth.secure_request(&headers);
    let mut response = Json(json!({ "ok": true, "user": user })).into_response();
    set_session_cookie(&app, &mut response, &session, secure);
    response
}

async fn login(State(app): State<AppState>, Extension(ClientIp(ip)): Extension<ClientIp>, headers: HeaderMap, Json(body): Json<LoginBody>) -> Response {
    match app.auth.login(&body.username, &body.password, &ip) {
        Ok((session, user)) => {
            app.audit.record(Entry::ok("auth.login").by(Some(&user), &ip));
            let secure = app.auth.secure_request(&headers);
            let mut response = Json(json!({ "ok": true, "user": user_json(&user) })).into_response();
            set_session_cookie(&app, &mut response, &session, secure);
            response
        }
        Err(LoginError::Locked(seconds)) => {
            audit_login(&app, &body.username, &ip, "denied", &format!("locked out for {seconds} s after repeated failures"));
            (StatusCode::TOO_MANY_REQUESTS, Json(json!({ "error": format!("too many attempts; try again in {seconds} s") }))).into_response()
        }
        Err(LoginError::Invalid) => {
            audit_login(&app, &body.username, &ip, "failed", "wrong username or password");
            (StatusCode::UNAUTHORIZED, Json(json!({ "error": "wrong username or password" }))).into_response()
        }
    }
}

async fn logout(State(app): State<AppState>, Extension(ClientIp(ip)): Extension<ClientIp>, headers: HeaderMap) -> Response {
    if let Some(user) = app.auth.user_from_headers(&headers) {
        app.audit.record(Entry::ok("auth.logout").by(Some(&user), &ip));
    }
    if let Some(session) = auth::session_from_headers(&headers) {
        app.auth.logout(&session);
    }
    let secure = app.auth.secure_request(&headers);
    let mut response = Json(json!({ "ok": true })).into_response();
    if let Ok(value) = HeaderValue::from_str(&app.auth.cleared_cookie(secure)) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    response
}



fn settings_json(app: &AppState, headers: &HeaderMap) -> Value {
    let tls = app.config.tls();
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.rsplit_once(':').map(|(host, _)| host).unwrap_or(value))
        .filter(|value| !value.is_empty())
        .unwrap_or("localhost")
        .to_string();
    let shown = if tls.hostname.is_empty() { host } else { tls.hostname.clone() };
    let suffix = |port: u16, default: u16| if port == default { String::new() } else { format!(":{port}") };
    let mut urls = Vec::new();
    if tls.http {
        urls.push(format!("http://{shown}{}", suffix(tls.http_port, 80)));
    }
    if tls.https {
        urls.push(format!("https://{shown}{}", suffix(tls.https_port, 443)));
    }
    let mcp = app.config.mcp();
    json!({
        "http": tls.http,
        "https": tls.https,
        "http_port": tls.http_port,
        "https_port": tls.https_port,
        "hostname": tls.hostname,
        "urls": urls,
        "certificate": app.tls.cert_info(),
        "upstream": app.upstream,
        "mcp": {
            "enabled": mcp.enabled,
            "allow_machine": mcp.allow_machine,
            "path": "/mcp",
            "tools": crate::mcp::catalog_json(&mcp),
        },
    })
}

async fn get_settings(State(app): State<AppState>, headers: HeaderMap) -> Json<Value> {
    Json(settings_json(&app, &headers))
}

#[derive(Deserialize)]
struct SettingsBody {
    http: bool,
    https: bool,
    #[serde(default)]
    http_port: Option<u16>,
    #[serde(default)]
    https_port: Option<u16>,
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    mcp_enabled: Option<bool>,
    #[serde(default)]
    mcp_allow_machine: Option<bool>,
    #[serde(default)]
    mcp_disabled_tools: Option<Vec<String>>,
}

/// Checks a port before Caddy is told to bind it. Privileged ports are left to Caddy, which runs
/// as root in its container; the daemon does not.
fn port_available(port: u16) -> Result<(), String> {
    match std::net::TcpListener::bind(("0.0.0.0", port)) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Ok(()),
        Err(error) => Err(format!("port {port} is not available: {error}")),
    }
}

async fn put_settings(
    State(app): State<AppState>,
    Extension(actor): Extension<AuthUser>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    headers: HeaderMap,
    Json(body): Json<SettingsBody>,
) -> ApiResult<Json<Value>> {
    if !body.http && !body.https {
        return Err(ApiError::bad("keep at least one of HTTP and HTTPS on"));
    }
    let current = app.config.tls();
    let http_port = body.http_port.unwrap_or(current.http_port);
    let https_port = body.https_port.unwrap_or(current.https_port);
    if http_port == 0 || https_port == 0 {
        return Err(ApiError::bad("ports must be between 1 and 65535"));
    }
    if body.http && body.https && http_port == https_port {
        return Err(ApiError::bad("HTTP and HTTPS cannot listen on the same port"));
    }
    if body.http && (http_port != current.http_port || !current.http) {
        port_available(http_port).map_err(|error| ApiError::new(StatusCode::CONFLICT, error))?;
    }
    if body.https && (https_port != current.https_port || !current.https) {
        port_available(https_port).map_err(|error| ApiError::new(StatusCode::CONFLICT, error))?;
    }
    let tls = TlsConfig { http: body.http, https: body.https, http_port, https_port, hostname: body.hostname.trim().to_string() };
    if tls.https {
        app.tls.ensure_cert(&tls.hostname).map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error))?;
    }
    app.tls
        .write_caddyfile(&tls, &app.upstream)
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error))?;
    app.config.save_tls(&tls).map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error))?;
    app.audit.record(
        Entry::ok("settings.tls")
            .by(Some(&actor), &ip)
            .detail(format!("http={} https={} ports={}/{} hostname={:?}", tls.http, tls.https, tls.http_port, tls.https_port, tls.hostname)),
    );
    if body.mcp_enabled.is_some() || body.mcp_allow_machine.is_some() || body.mcp_disabled_tools.is_some() {
        let current = app.config.mcp();
        let mut next = current;
        if let Some(enabled) = body.mcp_enabled {
            next.enabled = enabled;
        }
        if let Some(allow_machine) = body.mcp_allow_machine {
            next.allow_machine = allow_machine;
        }
        if let Some(disabled) = body.mcp_disabled_tools {
            next.disabled_tools = crate::mcp::normalize_disabled(&disabled);
        }
        app.config.save_mcp(&next).map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error))?;
        app.audit.record(
            Entry::ok("settings.mcp")
                .by(Some(&actor), &ip)
                .detail(format!(
                    "enabled={} allow_machine={} disabled_tools={:?}",
                    next.enabled, next.allow_machine, next.disabled_tools
                )),
        );
    }
    Ok(Json(settings_json(&app, &headers)))
}


#[derive(Deserialize)]
struct ImportBody {
    /// The device file's JSON, as text.
    file: String,
}

/// Reads a desktop device file and returns a draft machine per entry, plus what each one still
/// needs. Nothing is created here; the console submits each machine after asking for the gaps.
async fn import_machines(State(app): State<AppState>, Json(body): Json<ImportBody>) -> ApiResult<Json<Value>> {
    let devices = crate::import::parse(&body.file, &app.farm.configs()).map_err(ApiError::bad)?;
    Ok(Json(json!({ "devices": devices })))
}

async fn create_machine(
    State(app): State<AppState>,
    Extension(actor): Extension<AuthUser>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    Json(mut cfg): Json<MachineConfig>,
) -> ApiResult<Json<Value>> {
    validate_machine(&mut cfg).map_err(ApiError::bad)?;
    app.farm.add_machine(cfg.clone()).map_err(ApiError::bad)?;
    if let Err(error) = app.config.save_machines(&app.farm.configs()) {
        let _ = app.farm.remove_machine(&cfg.id);
        return Err(ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error));
    }
    app.audit.record(Entry::ok("machine.add").by(Some(&actor), &ip).target(&cfg.id).detail(cfg.connection()));
    Ok(Json(json!({ "ok": true, "id": cfg.id })))
}

async fn update_machine(
    State(app): State<AppState>,
    Path(id): Path<String>,
    Extension(actor): Extension<AuthUser>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    Json(mut cfg): Json<MachineConfig>,
) -> ApiResult<Json<Value>> {
    let old = app.farm.machine(&id).ok_or_else(|| ApiError::not_found("machine"))?;
    cfg.id = id.clone();
    validate_machine(&mut cfg).map_err(ApiError::bad)?;
    app.farm.update_machine(&id, cfg.clone()).map_err(ApiError::bad)?;
    if let Err(error) = app.config.save_machines(&app.farm.configs()) {
        let _ = app.farm.update_machine(&id, old.cfg.clone());
        return Err(ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error));
    }
    app.audit.record(Entry::ok("machine.update").by(Some(&actor), &ip).target(&id).detail(cfg.connection()));
    Ok(Json(json!({ "ok": true })))
}

async fn delete_machine(
    State(app): State<AppState>,
    Path(id): Path<String>,
    Extension(actor): Extension<AuthUser>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
) -> ApiResult<Json<Value>> {
    let old = app.farm.machine(&id).ok_or_else(|| ApiError::not_found("machine"))?;
    app.farm.remove_machine(&id).map_err(ApiError::bad)?;
    if let Err(error) = app.config.save_machines(&app.farm.configs()) {
        let _ = app.farm.add_machine(old.cfg.clone());
        return Err(ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error));
    }
    app.audit.record(Entry::ok("machine.delete").by(Some(&actor), &ip).target(&id).detail(&old.cfg.name));
    Ok(Json(json!({ "ok": true })))
}

async fn list_users(State(app): State<AppState>) -> Json<Value> {
    Json(json!({ "users": app.users.list(), "min_password": MIN_PASSWORD }))
}

async fn create_user(
    State(app): State<AppState>,
    Extension(actor): Extension<AuthUser>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    Json(body): Json<NewUserBody>,
) -> ApiResult<Json<Value>> {
    let role = body.role.unwrap_or(Role::User);
    let user = app.users.create(&body.username, &body.name, &body.password, role, Some(&actor.username)).map_err(ApiError::bad)?;
    app.audit.record(Entry::ok("user.create").by(Some(&actor), &ip).target(&user.username).detail(format!("role {}", user.role.label())));
    Ok(Json(json!({ "user": user })))
}

async fn update_user(
    State(app): State<AppState>,
    Path(id): Path<String>,
    Extension(actor): Extension<AuthUser>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    Json(body): Json<UpdateUserBody>,
) -> ApiResult<Json<Value>> {
    let before = app.users.get(&id).ok_or_else(|| ApiError::not_found("user"))?;
    let mut changes = Vec::new();
    if body.name.is_some() {
        changes.push("name");
    }
    if body.role.is_some() {
        changes.push("role");
    }
    if body.enabled.is_some() {
        changes.push("enabled");
    }
    if body.password.is_some() {
        changes.push("password");
    }
    let user = app
        .users
        .update(&id, UserPatch { name: body.name, role: body.role, enabled: body.enabled, password: body.password })
        .map_err(ApiError::bad)?;
    if user.role != before.role || user.enabled != before.enabled || changes.contains(&"password") {
        // Role, state and password changes end existing sessions immediately.
        app.auth.invalidate_user(&id);
    }
    app.audit.record(
        Entry::ok("user.update").by(Some(&actor), &ip).target(&user.username).detail(format!("changed {}", changes.join(", "))),
    );
    Ok(Json(json!({ "user": user })))
}

async fn delete_user(
    State(app): State<AppState>,
    Path(id): Path<String>,
    Extension(actor): Extension<AuthUser>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
) -> ApiResult<Json<Value>> {
    let removed = app.users.delete(&id).map_err(ApiError::bad)?;
    app.auth.invalidate_user(&id);
    app.audit.record(Entry::ok("user.delete").by(Some(&actor), &ip).target(&removed.username));
    Ok(Json(json!({ "ok": true })))
}

async fn create_own_token(
    State(app): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    Json(body): Json<TokenBody>,
) -> ApiResult<Json<Value>> {
    let (token, record) = app.users.create_token(&user.id, &body.label).map_err(ApiError::bad)?;
    app.audit.record(Entry::ok("token.create").by(Some(&user), &ip).target(&record.id).detail(&record.label));
    Ok(Json(json!({ "token": token, "token_info": record })))
}

async fn list_own_tokens(State(app): State<AppState>, Extension(user): Extension<AuthUser>) -> Json<Value> {
    let tokens = app.users.get(&user.id).map(|u| u.tokens).unwrap_or_default();
    Json(json!({ "tokens": tokens }))
}

async fn revoke_own_token(
    State(app): State<AppState>,
    Path(token): Path<String>,
    Extension(user): Extension<AuthUser>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
) -> ApiResult<Json<Value>> {
    app.users.revoke_token(&user.id, &token).map_err(ApiError::bad)?;
    app.audit.record(Entry::ok("token.revoke").by(Some(&user), &ip).target(&token));
    Ok(Json(json!({ "ok": true })))
}

async fn admin_create_token(
    State(app): State<AppState>,
    Path(id): Path<String>,
    Extension(actor): Extension<AuthUser>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    Json(body): Json<TokenBody>,
) -> ApiResult<Json<Value>> {
    let (token, record) = app.users.create_token(&id, &body.label).map_err(ApiError::bad)?;
    app.audit.record(Entry::ok("token.create").by(Some(&actor), &ip).target(&record.id).detail(&record.label));
    Ok(Json(json!({ "token": token, "token_info": record })))
}

async fn admin_revoke_token(
    State(app): State<AppState>,
    Path((id, token)): Path<(String, String)>,
    Extension(actor): Extension<AuthUser>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
) -> ApiResult<Json<Value>> {
    app.users.revoke_token(&id, &token).map_err(ApiError::bad)?;
    app.audit.record(Entry::ok("token.revoke").by(Some(&actor), &ip).target(&token));
    Ok(Json(json!({ "ok": true })))
}

async fn change_own_password(
    State(app): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    headers: HeaderMap,
    Json(body): Json<PasswordBody>,
) -> Response {
    if app.users.authenticate(&user.username, &body.current).is_none() {
        app.audit.record(Entry::ok("user.password").by(Some(&user), &ip).result("denied").detail("wrong current password"));
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "the current password is wrong" }))).into_response();
    }
    let updated = match app.users.update(&user.id, UserPatch { password: Some(body.new), ..Default::default() }) {
        Ok(user) => user,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response(),
    };
    app.audit.record(Entry::ok("user.password").by(Some(&user), &ip));
    app.auth.invalidate_user(&user.id);
    let session = app.auth.start_session(&updated, true);
    let secure = app.auth.secure_request(&headers);
    let mut response = Json(json!({ "ok": true })).into_response();
    set_session_cookie(&app, &mut response, &session, secure);
    response
}

async fn read_audit(State(app): State<AppState>, Query(query): Query<AuditQuery>) -> Json<Value> {
    let limit = query.limit.unwrap_or(200).clamp(1, 1000);
    let entries = app.audit.recent(limit, query.actor.as_deref(), query.result.as_deref(), query.q.as_deref());
    Json(json!({ "entries": entries }))
}

/// One audit line for every request that changes something, with who and from where. The account
/// and auth endpoints write their own entries with more detail.
async fn audit_mutations(State(app): State<AppState>, request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let actor = request.extensions().get::<AuthUser>().cloned();
    let ip = request.extensions().get::<ClientIp>().map(|c| c.0.clone()).unwrap_or_else(|| "-".into());
    let response = next.run(request).await;
    let mutating = !matches!(method, Method::GET | Method::HEAD | Method::OPTIONS);
    // Account changes, auth and the machine form write richer entries themselves.
    let machine_crud = path == "/api/v1/machines"
        || (path.starts_with("/api/v1/machines/") && !path["/api/v1/machines/".len()..].contains('/'));
    let own_entry = path.starts_with("/api/v1/users")
        || path.starts_with("/api/v1/auth")
        || path.starts_with("/api/v1/me/tokens")
        || path.starts_with("/api/v1/settings")
        || machine_crud;
    if mutating && !own_entry && path != "/mcp" {
        let status = response.status();
        let mut entry = Entry::ok(&format!("{method} {path}")).by(actor.as_ref(), &ip);
        if !status.is_success() {
            entry = entry.result("failed").detail(format!("HTTP {}", status.as_u16()));
        }
        app.audit.record(entry);
    }
    response
}

/// Shown when the TypeScript console hasn't been built (and no `--web-dir` was given).
async fn setup_page() -> Html<&'static str> {
    Html(
        r#"<!doctype html><meta charset="utf-8"><title>EtchRay Farm</title>
<style>body{font:16px/1.5 system-ui,sans-serif;max-width:46rem;margin:4rem auto;padding:0 1rem;background:#14161d;color:#e8eaf0}
code,pre{background:#1e222c;padding:.2rem .4rem;border-radius:.3rem}pre{padding:1rem;overflow:auto}a{color:#ff8a1e}</style>
<h1>EtchRay Farm</h1>
<p>The server is running, but the web console has not been built.</p>
<pre>cd web
npm install
npm run build</pre>
<p>then restart <code>etchrayd</code> (or run it with <code>--web-dir web/dist</code>). The Docker image
already contains the built console.</p>
<p>The API is live: <code>GET /healthz</code>, and the machine list is at
<code>GET /api/v1/machines</code> with the admin token.</p>"#,
    )
}
