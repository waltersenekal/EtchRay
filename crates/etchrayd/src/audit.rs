//! Append-only audit trail: one JSON object per line in `audit.log`.
//!
//! Every action that changes something, every attempt that was refused, and every authentication
//! event is written here. There is deliberately no API to edit or delete entries; rotation only
//! moves whole files aside. The trail is readable by admins through `/api/v1/audit`.

use crate::users::AuthUser;
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Rotate when the current file would grow past this.
const MAX_BYTES: u64 = 10 * 1024 * 1024;
/// Files kept after rotation (`audit.log` plus `audit.1.log` … `audit.5.log`).
const KEEP: usize = 5;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub ip: String,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// `ok`, `denied` or `failed`.
    pub result: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Entry {
    pub fn ok(action: &str) -> Self {
        Self { at: crate::farm::now_string(), actor: None, role: None, ip: "-".into(), action: action.into(), target: None, result: "ok".into(), detail: None }
    }

    pub fn by(mut self, user: Option<&AuthUser>, ip: &str) -> Self {
        if let Some(user) = user {
            self.actor = Some(user.username.clone());
            self.role = Some(user.role.label().to_string());
        }
        self.ip = ip.to_string();
        self
    }

    pub fn ip(mut self, ip: &str) -> Self {
        self.ip = ip.to_string();
        self
    }

    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }

    pub fn result(mut self, result: &str) -> Self {
        self.result = result.into();
        self
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

pub struct Audit {
    dir: PathBuf,
    max_bytes: u64,
    state: Mutex<State>,
}

struct State {
    file: Option<File>,
    size: u64,
}

impl Audit {
    pub fn open(dir: &Path) -> Result<Self, String> {
        Self::open_with_limit(dir, MAX_BYTES)
    }

    fn open_with_limit(dir: &Path, max_bytes: u64) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let path = dir.join("audit.log");
        create_private(&path).map_err(|e| format!("cannot create {}: {e}", path.display()))?;
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        Ok(Self { dir: dir.to_path_buf(), max_bytes, state: Mutex::new(State { file: None, size }) })
    }

    /// Appends one entry. Failing to write the trail never fails the action that was taken; the
    /// error goes to stderr so it is visible in the container log.
    pub fn record(&self, entry: Entry) {
        let Ok(mut line) = serde_json::to_string(&entry) else { return };
        line.push('\n');
        if let Err(error) = self.append(&line) {
            let _ = writeln!(std::io::stderr(), "etchrayd: cannot write the audit trail: {error}");
        }
    }

    fn append(&self, line: &str) -> std::io::Result<()> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.size + line.len() as u64 > self.max_bytes {
            self.rotate(&mut state)?;
        }
        if state.file.is_none() {
            state.file = Some(open_append(&self.path(0))?);
        }
        let file = state.file.as_mut().expect("opened above");
        file.write_all(line.as_bytes())?;
        file.flush()?;
        state.size += line.len() as u64;
        Ok(())
    }

    /// Shifts the files along and starts a fresh `audit.log`. Caller holds the state lock.
    fn rotate(&self, state: &mut State) -> std::io::Result<()> {
        state.file = None;
        for index in (1..KEEP).rev() {
            let _ = std::fs::rename(self.path(index), self.path(index + 1));
        }
        let _ = std::fs::rename(self.path(0), self.path(1));
        create_private(&self.path(0))?;
        state.size = 0;
        Ok(())
    }

    fn path(&self, index: usize) -> PathBuf {
        if index == 0 {
            self.dir.join("audit.log")
        } else {
            self.dir.join(format!("audit.{index}.log"))
        }
    }

    /// Newest first. `limit` is capped by the caller; filters are exact matches except `query`,
    /// which is a case-insensitive substring of action, target or detail.
    pub fn recent(&self, limit: usize, actor: Option<&str>, result: Option<&str>, query: Option<&str>) -> Vec<Entry> {
        let query = query.map(|q| q.to_ascii_lowercase());
        let mut out = Vec::new();
        for index in 0..=KEEP {
            let Ok(text) = std::fs::read_to_string(self.path(index)) else { continue };
            for line in text.lines().rev() {
                if out.len() >= limit {
                    return out;
                }
                let Ok(entry) = serde_json::from_str::<Entry>(line) else { continue };
                if actor.is_some_and(|a| entry.actor.as_deref() != Some(a)) {
                    continue;
                }
                if result.is_some_and(|r| entry.result != r) {
                    continue;
                }
                if let Some(query) = &query {
                    let haystack = format!(
                        "{} {} {}",
                        entry.action,
                        entry.target.as_deref().unwrap_or(""),
                        entry.detail.as_deref().unwrap_or("")
                    )
                    .to_ascii_lowercase();
                    if !haystack.contains(query.as_str()) {
                        continue;
                    }
                }
                out.push(entry);
            }
        }
        out
    }
}

fn open_append(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn create_private(path: &Path) -> std::io::Result<()> {
    if !path.exists() {
        open_append(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(actor: &str, action: &str, result: &str) -> Entry {
        Entry { actor: Some(actor.into()), result: result.into(), ..Entry::ok(action) }
    }

    #[test]
    fn entries_are_read_back_newest_first_and_filtered() {
        let dir = std::env::temp_dir().join(format!("etchray-audit-{}", uuid::Uuid::new_v4().simple()));
        let audit = Audit::open_with_limit(&dir, 1_000_000).unwrap();
        audit.record(entry("alice", "job.start", "ok"));
        audit.record(entry("bob", "job.start", "denied"));
        audit.record(entry("alice", "machine.add", "ok"));

        let all = audit.recent(10, None, None, None);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].action, "machine.add");
        assert_eq!(all[2].action, "job.start");

        let alice = audit.recent(10, Some("alice"), None, None);
        assert_eq!(alice.len(), 2);
        let denied = audit.recent(10, None, Some("denied"), None);
        assert_eq!(denied.len(), 1);
        assert_eq!(denied[0].actor.as_deref(), Some("bob"));
        let found = audit.recent(10, None, None, Some("machine"));
        assert_eq!(found.len(), 1);

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_file_rotates_and_old_entries_stay_readable() {
        let dir = std::env::temp_dir().join(format!("etchray-audit-{}", uuid::Uuid::new_v4().simple()));
        // Small enough to rotate several times with 40 entries, large enough that the six files
        // kept by the rotation policy still hold all of them.
        let audit = Audit::open_with_limit(&dir, 1_200).unwrap();
        for i in 0..40 {
            audit.record(entry("alice", &format!("action.number.{i}"), "ok"));
        }
        assert!(dir.join("audit.1.log").exists(), "a rotation happened");
        let recent = audit.recent(100, None, None, None);
        assert_eq!(recent.len(), 40);
        assert_eq!(recent[0].action, "action.number.39", "the newest entry is first");
        assert_eq!(recent[39].action, "action.number.0", "the oldest entry is still there");
        std::fs::remove_dir_all(dir).ok();
    }
}
