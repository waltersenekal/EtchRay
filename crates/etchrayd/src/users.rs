//! User accounts: password hashes, roles and API tokens.
//!
//! Stored in `users.json` in the data folder, readable only by the service user and replaced
//! atomically. A corrupt file is a hard error on purpose: treating it as "no users" would re-open
//! the bootstrap flow (and the bootstrap token) to anyone who can reach the console.
//!
//! Passwords are argon2id hashes. API tokens are 64 random hex characters, stored as SHA-256 so a
//! leaked file does not hand out working credentials; the plaintext is shown once when created.

use crate::farm::now_string;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

/// Short enough to type, long enough that an argon2id hash is worth more than the words.
pub const MIN_PASSWORD: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Admin,
    User,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::User => "user",
        }
    }

    pub fn is_admin(self) -> bool {
        matches!(self, Role::Admin)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub username: String,
    pub name: String,
    pub role: Role,
    pub enabled: bool,
    pub created_at: String,
    pub created_by: Option<String>,
    pub last_login: Option<String>,
    pub password_hash: String,
    #[serde(default)]
    pub tokens: Vec<ApiToken>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiToken {
    pub id: String,
    pub label: String,
    /// SHA-256 of the token, hex. The token itself is never stored.
    pub hash: String,
    pub created_at: String,
}

/// What the API and the console may see: never the password hash or the token hashes.
/// The identity a request carries after authentication. Role changes take effect on the next
/// request because it is read from the store, not from the session.
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: String,
    pub username: String,
    pub name: String,
    pub role: Role,
}

#[derive(Debug, Clone, Serialize)]
pub struct UserView {
    pub id: String,
    pub username: String,
    pub name: String,
    pub role: Role,
    pub enabled: bool,
    pub created_at: String,
    pub created_by: Option<String>,
    pub last_login: Option<String>,
    pub tokens: Vec<TokenView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TokenView {
    pub id: String,
    pub label: String,
    pub created_at: String,
}

impl UserView {
    pub fn auth(&self) -> AuthUser {
        AuthUser { id: self.id.clone(), username: self.username.clone(), name: self.name.clone(), role: self.role }
    }
}

impl User {
    fn view(&self) -> UserView {
        UserView {
            id: self.id.clone(),
            username: self.username.clone(),
            name: self.name.clone(),
            role: self.role,
            enabled: self.enabled,
            created_at: self.created_at.clone(),
            created_by: self.created_by.clone(),
            last_login: self.last_login.clone(),
            tokens: self.tokens.iter().map(|t| TokenView { id: t.id.clone(), label: t.label.clone(), created_at: t.created_at.clone() }).collect(),
        }
    }
}

pub struct Users {
    path: PathBuf,
    inner: RwLock<Vec<User>>,
}

impl Users {
    /// Loads `users.json`, or starts with no users on a fresh install.
    pub fn load_or_new(data: &Path) -> Result<Self, String> {
        let path = data.join("users.json");
        let users = if path.exists() {
            let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?
        } else {
            Vec::new()
        };
        Ok(Self { path, inner: RwLock::new(users) })
    }

    pub fn is_empty(&self) -> bool {
        self.read().is_empty()
    }

    pub fn list(&self) -> Vec<UserView> {
        self.read().iter().map(User::view).collect()
    }

    pub fn get(&self, id: &str) -> Option<UserView> {
        self.read().iter().find(|u| u.id == id).map(User::view)
    }

    /// Checks a username and password. Disabled users cannot log in.
    pub fn authenticate(&self, username: &str, password: &str) -> Option<UserView> {
        let username = normalize(username);
        let (user, hash) = {
            let users = self.read();
            let user = users.iter().find(|u| u.username == username && u.enabled)?;
            (user.clone(), user.password_hash.clone())
        };
        if !verify_password(&hash, password) {
            return None;
        }
        self.touch_login(&user.id);
        Some(user.view())
    }

    /// Checks an API token; returns the user it belongs to.
    pub fn authenticate_token(&self, token: &str) -> Option<UserView> {
        let hash = hex(&Sha256::digest(token.as_bytes()));
        self.read()
            .iter()
            .find(|u| u.enabled && u.tokens.iter().any(|t| constant_time_eq(t.hash.as_bytes(), hash.as_bytes())))
            .map(User::view)
    }

    pub fn create(&self, username: &str, name: &str, password: &str, role: Role, created_by: Option<&str>) -> Result<UserView, String> {
        let username = check_username(username)?;
        check_password(password)?;
        let name = if name.trim().is_empty() { username.clone() } else { name.trim().to_string() };
        let hash = hash_password(password)?;

        let mut guard = self.write();
        if guard.iter().any(|u| u.username == username) {
            return Err(format!("a user named {username:?} already exists"));
        }
        let user = User {
            id: format!("u-{}", short_uuid()),
            username,
            name,
            role,
            enabled: true,
            created_at: now_string(),
            created_by: created_by.map(str::to_string),
            last_login: None,
            password_hash: hash,
            tokens: Vec::new(),
        };
        let mut next = guard.clone();
        next.push(user.clone());
        self.commit(&mut guard, next)?;
        Ok(user.view())
    }

    /// Changes a user. Refuses to leave the farm without an enabled admin.
    pub fn update(&self, id: &str, patch: UserPatch) -> Result<UserView, String> {
        if let Some(password) = &patch.password {
            check_password(password)?;
        }
        let hash = match &patch.password {
            Some(password) => Some(hash_password(password)?),
            None => None,
        };
        let name = patch.name.as_ref().map(|n| n.trim().to_string()).filter(|n| !n.is_empty());

        let mut guard = self.write();
        if !guard.iter().any(|u| u.id == id) {
            return Err("no such user".into());
        }
        let mut next = guard.clone();
        let index = next.iter().position(|u| u.id == id).expect("checked above");
        let was_admin = next[index].role.is_admin();
        let was_enabled = next[index].enabled;
        let admins = enabled_admins(&next);
        if let Some(role) = patch.role
            && was_admin && !role.is_admin() && was_enabled && admins <= 1
        {
            return Err("that would leave the farm without an enabled admin".into());
        }
        if let Some(enabled) = patch.enabled
            && !enabled && was_admin && was_enabled && admins <= 1
        {
            return Err("that would leave the farm without an enabled admin".into());
        }
        let target = &mut next[index];
        if let Some(name) = name {
            target.name = name;
        }
        if let Some(hash) = hash {
            target.password_hash = hash;
            target.tokens.clear();
        }
        if let Some(role) = patch.role {
            target.role = role;
        }
        if let Some(enabled) = patch.enabled {
            target.enabled = enabled;
        }
        let view = next[index].view();
        self.commit(&mut guard, next)?;
        Ok(view)
    }

    pub fn delete(&self, id: &str) -> Result<UserView, String> {
        let mut guard = self.write();
        let Some(index) = guard.iter().position(|u| u.id == id) else {
            return Err("no such user".into());
        };
        let removed = guard[index].clone();
        if removed.enabled && removed.role.is_admin() && enabled_admins(&guard) <= 1 {
            return Err("that would leave the farm without an enabled admin".into());
        }
        let mut next = guard.clone();
        next.remove(index);
        self.commit(&mut guard, next)?;
        Ok(removed.view())
    }

    /// Recovery: sets a new password by username and re-enables the account. The daemon must be
    /// stopped while this runs through the CLI.
    pub fn reset_password(&self, username: &str, password: &str) -> Result<(), String> {
        check_password(password)?;
        let username = normalize(username);
        let hash = hash_password(password)?;
        let mut guard = self.write();
        let Some(index) = guard.iter().position(|u| u.username == username) else {
            return Err(format!("no user named {username:?}"));
        };
        let mut next = guard.clone();
        next[index].password_hash = hash;
        next[index].tokens.clear();
        next[index].enabled = true;
        self.commit(&mut guard, next)
    }

    /// Creates a token for a user and returns the plaintext, which is never shown again.
    pub fn create_token(&self, user_id: &str, label: &str) -> Result<(String, TokenView), String> {
        // Two full UUIDs: 64 hex characters, 256 bits of randomness.
        let token = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
        let record = ApiToken {
            id: format!("t-{}", short_uuid()),
            label: if label.trim().is_empty() { "API token".to_string() } else { label.trim().to_string() },
            hash: hex(&Sha256::digest(token.as_bytes())),
            created_at: now_string(),
        };
        let mut guard = self.write();
        let Some(index) = guard.iter().position(|u| u.id == user_id) else {
            return Err("no such user".into());
        };
        let mut next = guard.clone();
        next[index].tokens.push(record.clone());
        self.commit(&mut guard, next)?;
        Ok((token, TokenView { id: record.id, label: record.label, created_at: record.created_at }))
    }

    pub fn revoke_token(&self, user_id: &str, token_id: &str) -> Result<(), String> {
        let mut guard = self.write();
        let Some(index) = guard.iter().position(|u| u.id == user_id) else {
            return Err("no such user".into());
        };
        let mut next = guard.clone();
        let before = next[index].tokens.len();
        next[index].tokens.retain(|t| t.id != token_id);
        if next[index].tokens.len() == before {
            return Err("no such token".into());
        }
        self.commit(&mut guard, next)
    }

    fn touch_login(&self, id: &str) {
        let mut guard = self.write();
        if let Some(user) = guard.iter_mut().find(|u| u.id == id) {
            user.last_login = Some(now_string());
        }
        let snapshot = guard.clone();
        // A failed write must not cost the login; the timestamp is carried into the next save.
        if write_file(&self.path, &snapshot).is_err() {
            // The in-memory value is still right, so keep it.
        }
    }

    fn commit(&self, guard: &mut RwLockWriteGuard<'_, Vec<User>>, next: Vec<User>) -> Result<(), String> {
        write_file(&self.path, &next)?;
        **guard = next;
        Ok(())
    }

    fn read(&self) -> RwLockReadGuard<'_, Vec<User>> {
        self.inner.read().unwrap_or_else(|p| p.into_inner())
    }

    fn write(&self) -> RwLockWriteGuard<'_, Vec<User>> {
        self.inner.write().unwrap_or_else(|p| p.into_inner())
    }
}

/// Fields a user edit may change; `None` leaves the field alone.
#[derive(Debug, Default)]
pub struct UserPatch {
    pub name: Option<String>,
    pub role: Option<Role>,
    pub enabled: Option<bool>,
    pub password: Option<String>,
}

fn enabled_admins(users: &[User]) -> usize {
    users.iter().filter(|u| u.enabled && u.role.is_admin()).count()
}

fn normalize(username: &str) -> String {
    username.trim().to_ascii_lowercase()
}

fn check_username(username: &str) -> Result<String, String> {
    let username = normalize(username);
    if username.len() < 3 || username.len() > 32 {
        return Err("the username must be 3 to 32 characters".into());
    }
    if !username.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-') {
        return Err("the username may only contain letters, digits, '.', '_' and '-'".into());
    }
    Ok(username)
}

fn check_password(password: &str) -> Result<(), String> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(format!("the password must be at least {MIN_PASSWORD} characters"));
    }
    Ok(())
}

fn hash_password(password: &str) -> Result<String, String> {
    use argon2::password_hash::SaltString;
    use argon2::{Argon2, PasswordHasher};
    // A UUIDv4 is 122 random bits, plenty for a salt, and avoids another random-number dependency.
    let salt = SaltString::encode_b64(uuid::Uuid::new_v4().as_bytes()).map_err(|e| format!("cannot make a salt: {e}"))?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|e| format!("cannot hash the password: {e}"))
}

fn verify_password(hash: &str, password: &str) -> bool {
    use argon2::{Argon2, PasswordHash, PasswordVerifier};
    let Ok(parsed) = PasswordHash::new(hash) else { return false };
    Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok()
}

/// Compares two byte strings without an early exit, so a wrong password or token does not leak
/// its prefix through timing.
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn short_uuid() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Writes the file with mode 0600 via a temporary file, so a crash never truncates the accounts.
fn write_file(path: &Path, users: &[User]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(users).map_err(|e| format!("cannot encode users: {e}"))?;
    let tmp = path.with_extension("json.saving");
    {
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        file.write_all(json.as_bytes()).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot replace {}: {e}", path.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (Users, PathBuf) {
        let dir = std::env::temp_dir().join(format!("etchray-users-{}", short_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        (Users::load_or_new(&dir).unwrap(), dir)
    }

    #[test]
    fn a_password_login_survives_a_reload() {
        let (users, dir) = temp_store();
        let created = users.create("alice", "Alice", "correct horse battery", Role::Admin, None).unwrap();
        assert!(users.authenticate("alice", "correct horse battery").is_some());
        assert!(users.authenticate("ALICE", "correct horse battery").is_some(), "usernames are case-insensitive");
        assert!(users.authenticate("alice", "wrong horse battery").is_none());

        let reloaded = Users::load_or_new(&dir).unwrap();
        assert!(reloaded.authenticate("alice", "correct horse battery").is_some());
        assert_eq!(reloaded.list()[0].id, created.id);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn usernames_and_passwords_are_checked() {
        let (users, dir) = temp_store();
        assert!(users.create("al", "Al", "correct horse battery", Role::User, None).is_err());
        assert!(users.create("alice", "Alice", "short", Role::User, None).is_err());
        assert!(users.create("alice", "Alice", "correct horse battery", Role::User, None).is_ok());
        assert!(users.create("Alice", "Alice again", "correct horse battery", Role::User, None).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_last_admin_cannot_be_removed_or_demoted() {
        let (users, dir) = temp_store();
        let admin = users.create("alice", "Alice", "correct horse battery", Role::Admin, None).unwrap();
        assert!(users.update(&admin.id, UserPatch { enabled: Some(false), ..Default::default() }).is_err());
        assert!(users.update(&admin.id, UserPatch { role: Some(Role::User), ..Default::default() }).is_err());
        assert!(users.delete(&admin.id).is_err());

        let second = users.create("bob", "Bob", "correct horse battery", Role::Admin, None).unwrap();
        assert!(users.update(&admin.id, UserPatch { enabled: Some(false), ..Default::default() }).is_ok());
        assert!(users.delete(&second.id).is_err(), "the disabled one is the only enabled admin");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn api_tokens_authenticate_and_revoke() {
        let (users, dir) = temp_store();
        let user = users.create("alice", "Alice", "correct horse battery", Role::User, None).unwrap();
        let (token, record) = users.create_token(&user.id, "laptop").unwrap();
        assert!(users.authenticate_token(&token).is_some());
        assert!(users.authenticate_token("nope").is_none());

        users.revoke_token(&user.id, &record.id).unwrap();
        assert!(users.authenticate_token(&token).is_none());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_password_change_revokes_tokens_and_sessions() {
        let (users, dir) = temp_store();
        let user = users.create("alice", "Alice", "correct horse battery", Role::User, None).unwrap();
        let (token, _) = users.create_token(&user.id, "laptop").unwrap();
        users.update(&user.id, UserPatch { password: Some("a different long password".into()), ..Default::default() }).unwrap();
        assert!(users.authenticate_token(&token).is_none());
        assert!(users.authenticate("alice", "a different long password").is_some());
        std::fs::remove_dir_all(dir).ok();
    }
}
