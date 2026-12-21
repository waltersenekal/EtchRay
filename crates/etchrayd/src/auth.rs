//! Sessions, login and role checks.
//!
//! Accounts live in [`Users`]; this module turns a username/password or an API token into an
//! [`AuthUser`], keeps the session map, and gates the API. The bootstrap token from `admin-token`
//! is only accepted while no account exists, and the file is removed when the first admin is
//! created — recovery after that is `etchrayd --reset-admin`.

use crate::api::AppState;
use crate::users::{constant_time_eq, AuthUser, Users};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

pub const COOKIE: &str = "etchray_session";

/// The client address, for the audit trail. Set once per request by [`client_ip`].
#[derive(Debug, Clone)]
pub struct ClientIp(pub String);

/// Five failures, then a growing pause: 30 s, 1 min, 2 min … capped at 15 min.
const MAX_FAILURES: u32 = 5;
const MAX_BLOCK_SECS: u64 = 15 * 60;

struct Session {
    user_id: String,
    expires: Instant,
}

#[derive(Default)]
struct Attempt {
    failures: u32,
    blocked_until: Option<Instant>,
    last: Option<Instant>,
}

#[derive(Debug)]
pub enum LoginError {
    Invalid,
    /// Seconds until another attempt is allowed.
    Locked(u64),
}

pub struct Auth {
    users: Arc<Users>,
    /// `Some` only while the farm has no accounts.
    bootstrap: RwLock<Option<String>>,
    token_file: Option<PathBuf>,
    sessions: RwLock<HashMap<String, Session>>,
    attempts: Mutex<HashMap<(String, String), Attempt>>,
    ttl: Duration,
    /// Set when the console is served over HTTPS by a proxy (phase C derives this per request).
    secure_cookie: bool,
}

impl Auth {
    pub fn new(users: Arc<Users>, bootstrap: Option<String>, token_file: Option<PathBuf>, ttl_hours: u64, secure_cookie: bool) -> Self {
        Self {
            users,
            bootstrap: RwLock::new(bootstrap),
            token_file,
            sessions: RwLock::new(HashMap::new()),
            attempts: Mutex::new(HashMap::new()),
            ttl: Duration::from_secs(ttl_hours.max(1) * 3600),
            secure_cookie,
        }
    }

    /// Checks the token printed at first start.
    pub fn verify_bootstrap(&self, token: &str) -> bool {
        if !self.users.is_empty() {
            return false;
        }
        match self.read_bootstrap().as_deref() {
            Some(expected) => constant_time_eq(token.trim().as_bytes(), expected.as_bytes()),
            None => false,
        }
    }

    /// The farm has an account now: the bootstrap token stops working and its file is removed.
    pub fn complete_bootstrap(&self) {
        *self.write_bootstrap() = None;
        if let Some(path) = &self.token_file {
            let _ = std::fs::remove_file(path);
        }
    }

    pub fn login(&self, username: &str, password: &str, ip: &str) -> Result<(String, AuthUser), LoginError> {
        let key = (username.trim().to_ascii_lowercase(), ip.to_string());
        if let Some(seconds) = self.blocked_for(&key) {
            return Err(LoginError::Locked(seconds));
        }
        let Some(user) = self.users.authenticate(username, password) else {
            self.failed_attempt(key);
            return Err(LoginError::Invalid);
        };
        self.clear_attempts(&key);
        Ok((self.start_session(&user, true), user.auth()))
    }

    /// Opens a session for a user just created by the setup flow (no password check needed).
    pub fn start_session(&self, user: &crate::users::UserView, _secure: bool) -> String {
        let session = uuid::Uuid::new_v4().simple().to_string();
        let now = Instant::now();
        let mut sessions = self.sessions_write();
        sessions.retain(|_, s| s.expires > now);
        sessions.insert(session.clone(), Session { user_id: user.id.clone(), expires: now + self.ttl });
        session
    }

    /// The authenticated identity for a request, from a session cookie or an API token.
    pub fn user_from_headers(&self, headers: &HeaderMap) -> Option<AuthUser> {
        if let Some(token) = bearer_token(headers) {
            if let Some(user) = self.users.authenticate_token(token) {
                return Some(user.auth());
            }
            return None;
        }
        let session = session_from_headers(headers)?;
        let user_id = {
            let sessions = self.sessions_read();
            let entry = sessions.get(&session)?;
            if entry.expires <= Instant::now() {
                return None;
            }
            entry.user_id.clone()
        };
        let user = self.users.get(&user_id)?;
        if !user.enabled {
            return None;
        }
        Some(user.auth())
    }

    pub fn logout(&self, session: &str) {
        self.sessions_write().remove(session);
    }

    /// Drops every session of a user, e.g. after a password change or a role change.
    pub fn invalidate_user(&self, id: &str) {
        self.sessions_write().retain(|_, s| s.user_id != id);
    }

    /// Whether the browser reached us over HTTPS, directly or through the proxy.
    pub fn secure_request(&self, headers: &HeaderMap) -> bool {
        self.secure_cookie
            || headers
                .get("x-forwarded-proto")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|proto| proto.eq_ignore_ascii_case("https"))
    }

    pub fn cookie(&self, session: &str, secure: bool) -> String {
        self.cookie_value(session, self.ttl.as_secs(), secure)
    }

    pub fn cleared_cookie(&self, secure: bool) -> String {
        self.cookie_value("", 0, secure)
    }

    fn cookie_value(&self, session: &str, max_age: u64, secure: bool) -> String {
        let mut value = format!("{COOKIE}={session}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}");
        if secure {
            value.push_str("; Secure");
        }
        value
    }

    fn blocked_for(&self, key: &(String, String)) -> Option<u64> {
        let attempts = self.attempts.lock().unwrap_or_else(|p| p.into_inner());
        let attempt = attempts.get(key)?;
        let until = attempt.blocked_until?;
        let now = Instant::now();
        if until <= now {
            return None;
        }
        Some(until.duration_since(now).as_secs() + 1)
    }

    fn failed_attempt(&self, key: (String, String)) {
        let mut attempts = self.attempts.lock().unwrap_or_else(|p| p.into_inner());
        if attempts.len() > 4096 {
            let now = Instant::now();
            attempts.retain(|_, a| a.blocked_until.is_some_and(|t| t > now) || a.last.is_some_and(|t| now.duration_since(t) < Duration::from_secs(3600)));
        }
        let attempt = attempts.entry(key).or_default();
        attempt.failures += 1;
        attempt.last = Some(Instant::now());
        if attempt.failures >= MAX_FAILURES {
            let extra = (attempt.failures - MAX_FAILURES).min(5);
            let seconds = (30u64 << extra).min(MAX_BLOCK_SECS);
            attempt.blocked_until = Some(Instant::now() + Duration::from_secs(seconds));
        }
    }

    fn clear_attempts(&self, key: &(String, String)) {
        self.attempts.lock().unwrap_or_else(|p| p.into_inner()).remove(key);
    }

    fn read_bootstrap(&self) -> RwLockReadGuard<'_, Option<String>> {
        self.bootstrap.read().unwrap_or_else(|p| p.into_inner())
    }

    fn write_bootstrap(&self) -> RwLockWriteGuard<'_, Option<String>> {
        self.bootstrap.write().unwrap_or_else(|p| p.into_inner())
    }

    fn sessions_read(&self) -> RwLockReadGuard<'_, HashMap<String, Session>> {
        self.sessions.read().unwrap_or_else(|p| p.into_inner())
    }

    fn sessions_write(&self) -> RwLockWriteGuard<'_, HashMap<String, Session>> {
        self.sessions.write().unwrap_or_else(|p| p.into_inner())
    }
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    value.strip_prefix("Bearer ").or_else(|| value.strip_prefix("bearer ")).map(str::trim)
}

pub fn session_from_headers(headers: &HeaderMap) -> Option<String> {
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
    let prefix = format!("{COOKIE}=");
    for part in cookies.split(';') {
        if let Some(value) = part.trim().strip_prefix(&prefix) {
            return Some(value.to_string());
        }
    }
    None
}

/// Records the peer address for the audit trail. `X-Forwarded-For` is trusted only from the
/// loopback address, which is where the Caddy sidecar connects from; a remote client cannot forge
/// its own identity.
pub async fn client_ip(ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, mut request: Request, next: Next) -> Response {
    let mut ip = addr.ip().to_string();
    if addr.ip().is_loopback()
        && let Some(forwarded) = headers
            .get("x-forwarded-for")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(',').next())
            .map(str::trim)
            .filter(|value| !value.is_empty())
    {
        ip = forwarded.to_string();
    }
    request.extensions_mut().insert(ClientIp(ip));
    next.run(request).await
}

/// Middleware for the protected API routes: session cookie or API token, then `AuthUser`.
pub async fn require_auth(State(app): State<AppState>, mut request: Request, next: Next) -> Response {
    match app.auth.user_from_headers(request.headers()) {
        Some(user) => {
            request.extensions_mut().insert(user);
            next.run(request).await
        }
        None => (StatusCode::UNAUTHORIZED, Json(json!({"error": "unauthorized"}))).into_response(),
    }
}

/// Middleware for the admin-only routes, applied inside [`require_auth`].
pub async fn require_admin(State(app): State<AppState>, request: Request, next: Next) -> Response {
    let Some(user) = request.extensions().get::<AuthUser>().cloned() else {
        return (StatusCode::UNAUTHORIZED, Json(json!({"error": "unauthorized"}))).into_response();
    };
    if user.role.is_admin() {
        return next.run(request).await;
    }
    let ip = request.extensions().get::<ClientIp>().map(|c| c.0.clone()).unwrap_or_else(|| "-".into());
    app.audit.record(
        crate::audit::Entry::ok(&format!("denied:{}", request.uri().path()))
            .by(Some(&user), &ip)
            .result("denied")
            .detail("admins only"),
    );
    (StatusCode::FORBIDDEN, Json(json!({"error": "admins only"}))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::Role;
    use std::path::PathBuf;

    fn users() -> (Arc<Users>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("etchray-auth-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        (Arc::new(Users::load_or_new(&dir).unwrap()), dir)
    }

    #[test]
    fn the_bootstrap_token_only_works_before_the_first_account() {
        let (users, dir) = users();
        let token_file = dir.join("admin-token");
        std::fs::write(&token_file, "print-me").unwrap();
        let auth = Auth::new(users.clone(), Some("print-me".into()), Some(token_file.clone()), 1, false);

        assert!(auth.verify_bootstrap("print-me"));
        assert!(!auth.verify_bootstrap("wrong"));

        users.create("alice", "Alice", "correct horse battery", Role::Admin, None).unwrap();
        assert!(!auth.verify_bootstrap("print-me"), "the token is disabled once setup is complete");

        auth.complete_bootstrap();
        assert!(!token_file.exists(), "the token file is removed");
        assert!(auth.login("alice", "correct horse battery", "127.0.0.1").is_ok());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_session_carries_the_role_and_dies_with_the_user() {
        let (users, dir) = users();
        users.create("alice", "Alice", "correct horse battery", Role::Admin, None).unwrap();
        let auth = Auth::new(users.clone(), None, None, 1, false);
        let (session, user) = auth.login("alice", "correct horse battery", "127.0.0.1").unwrap();
        assert!(user.role.is_admin());

        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, format!("{COOKIE}={session}").parse().unwrap());
        assert_eq!(auth.user_from_headers(&headers).unwrap().username, "alice");

        auth.invalidate_user(&user.id);
        assert!(auth.user_from_headers(&headers).is_none(), "the session is gone");

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn api_tokens_work_as_bearer_credentials() {
        let (users, dir) = users();
        let user = users.create("alice", "Alice", "correct horse battery", Role::User, None).unwrap();
        let (token, _) = users.create_token(&user.id, "script").unwrap();
        let auth = Auth::new(users.clone(), None, None, 1, false);

        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, format!("Bearer {token}").parse().unwrap());
        assert_eq!(auth.user_from_headers(&headers).unwrap().role, Role::User);

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn repeated_failures_lock_the_account_out_for_a_while() {
        let (users, dir) = users();
        users.create("alice", "Alice", "correct horse battery", Role::Admin, None).unwrap();
        let auth = Auth::new(users.clone(), None, None, 1, false);
        for _ in 0..MAX_FAILURES {
            assert!(matches!(auth.login("alice", "guess", "10.0.0.9"), Err(LoginError::Invalid)));
        }
        assert!(matches!(auth.login("alice", "correct horse battery", "10.0.0.9"), Err(LoginError::Locked(_))));
        assert!(auth.login("alice", "correct horse battery", "10.0.0.10").is_ok(), "other addresses are unaffected");
        std::fs::remove_dir_all(dir).ok();
    }
}
