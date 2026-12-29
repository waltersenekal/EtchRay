//! Keeps the computer from automatically sleeping while a laser job or motion is active.
//!
//! Opt-in (`ViewPrefs::keep_awake`, off by default). Long jobs over USB serial can be dropped
//! when the system suspends or hibernates, so while enabled and active the process holds an OS
//! sleep inhibitor. The coordinator and state machine are testable with a fake backend.
//!
//! The state machine and platform approach follow KizamuBeam's `keep_awake.rs`
//! (GPL-3.0-or-later; see NOTICE), simplified for EtchRay's single boolean preference.

use std::sync::Mutex;

/// Abstract OS backend so the state machine can be tested without touching host power policy.
pub trait KeepAwakeBackend: Send {
    fn apply(&mut self, active: bool);
}

struct State<B: KeepAwakeBackend> {
    enabled: bool,
    active: bool,
    applied: bool,
    backend: B,
}

impl<B: KeepAwakeBackend> State<B> {
    fn refresh(&mut self) {
        let want = self.enabled && self.active;
        if want != self.applied {
            self.backend.apply(want);
            self.applied = want;
        }
    }
}

/// Thread-safe coordinator between the user preference and the machine activity state.
pub struct KeepAwake<B: KeepAwakeBackend = PlatformBackend> {
    inner: Mutex<State<B>>,
}

impl Default for KeepAwake<PlatformBackend> {
    fn default() -> Self {
        Self::with_backend(PlatformBackend::default())
    }
}

impl<B: KeepAwakeBackend> KeepAwake<B> {
    pub fn with_backend(backend: B) -> Self {
        Self {
            inner: Mutex::new(State { enabled: false, active: false, applied: false, backend }),
        }
    }

    /// Updates both the user preference and whether a job or motion is active. Only changes the
    /// OS inhibitor when the effective state changes.
    pub fn update(&self, enabled: bool, active: bool) {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        st.enabled = enabled;
        st.active = active;
        st.refresh();
    }
}

/// Whether a controller's reported state means a job or motion is active (Run, Jog, Home, or a
/// non-zero Ruida status word). Hold/pause stays active while the job is running, and callers
/// also pass `job_running` separately.
pub fn state_is_moving(state: &str) -> bool {
    let s = state.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return u64::from_str_radix(hex, 16).unwrap_or(0) != 0;
    }
    matches!(s.to_ascii_lowercase().split(':').next().unwrap_or(""), "run" | "jog" | "home" | "home:0" | "busy" | "engraving")
}

// ---------- Platform backend ----------

#[cfg(target_os = "windows")]
mod platform {
    use super::KeepAwakeBackend;
    use std::ffi::c_void;

    const POWER_REQUEST_CONTEXT_VERSION: u32 = 0;
    const POWER_REQUEST_CONTEXT_SIMPLE_STRING: u32 = 1;
    const POWER_REQUEST_SYSTEM_REQUIRED: u32 = 1;

    #[repr(C)]
    struct ReasonContext {
        version: u32,
        flags: u32,
        simple_reason_string: *const u16,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn PowerCreateRequest(context: *const ReasonContext) -> *mut c_void;
        fn PowerSetRequest(power_request: *mut c_void, request_type: u32) -> i32;
        fn PowerClearRequest(power_request: *mut c_void, request_type: u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    #[derive(Default)]
    pub struct PlatformBackend {
        handle: Option<usize>,
        held: bool,
    }

    impl PlatformBackend {
        fn ensure_handle(&mut self) -> Option<*mut c_void> {
            if let Some(h) = self.handle {
                return Some(h as *mut c_void);
            }
            let reason: Vec<u16> = "EtchRay: laser job running".encode_utf16().chain(std::iter::once(0)).collect();
            let ctx = ReasonContext {
                version: POWER_REQUEST_CONTEXT_VERSION,
                flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
                simple_reason_string: reason.as_ptr(),
            };
            // SAFETY: `ctx` and `reason` live for this call; Windows copies the string.
            let handle = unsafe { PowerCreateRequest(&ctx) };
            let invalid = handle.is_null() || handle == (-1isize as *mut c_void);
            if invalid {
                return None;
            }
            self.handle = Some(handle as usize);
            Some(handle)
        }
    }

    impl KeepAwakeBackend for PlatformBackend {
        fn apply(&mut self, active: bool) {
            if !active && self.handle.is_none() {
                return;
            }
            let Some(handle) = self.ensure_handle() else { return };
            if active && !self.held {
                // SAFETY: `handle` is a valid PowerRequest handle owned by `self`.
                if unsafe { PowerSetRequest(handle, POWER_REQUEST_SYSTEM_REQUIRED) } != 0 {
                    self.held = true;
                }
            } else if !active && self.held {
                if unsafe { PowerClearRequest(handle, POWER_REQUEST_SYSTEM_REQUIRED) } != 0 {
                    self.held = false;
                }
            }
        }
    }

    impl Drop for PlatformBackend {
        fn drop(&mut self) {
            self.apply(false);
            if let Some(h) = self.handle.take() {
                // SAFETY: `h` came from `PowerCreateRequest` and has not been closed yet.
                unsafe {
                    CloseHandle(h as *mut c_void);
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::KeepAwakeBackend;
    use std::process::{Child, Command, Stdio};

    #[derive(Default)]
    pub struct PlatformBackend {
        child: Option<Child>,
    }

    impl PlatformBackend {
        fn stop(&mut self) {
            if let Some(mut child) = self.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    impl KeepAwakeBackend for PlatformBackend {
        fn apply(&mut self, active: bool) {
            self.stop();
            if !active {
                return;
            }
            let pid = std::process::id().to_string();
            self.child = Command::new("caffeinate")
                .args(["-i", "-w", &pid])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok();
        }
    }

    impl Drop for PlatformBackend {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::KeepAwakeBackend;
    use std::process::{Child, Command, Stdio};

    #[derive(Default)]
    pub struct PlatformBackend {
        child: Option<Child>,
    }

    impl PlatformBackend {
        fn stop(&mut self) {
            if let Some(mut child) = self.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    impl KeepAwakeBackend for PlatformBackend {
        fn apply(&mut self, active: bool) {
            self.stop();
            if !active {
                return;
            }
            self.child = Command::new("systemd-inhibit")
                .args([
                    "--what=idle:sleep",
                    "--who=EtchRay",
                    "--why=Laser job running",
                    "--mode=block",
                    "sleep",
                    "infinity",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok();
        }
    }

    impl Drop for PlatformBackend {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
mod platform {
    use super::KeepAwakeBackend;

    #[derive(Default)]
    pub struct PlatformBackend;

    impl KeepAwakeBackend for PlatformBackend {
        fn apply(&mut self, _active: bool) {}
    }
}

pub use platform::PlatformBackend;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct MockBackend {
        log: Arc<Mutex<Vec<bool>>>,
    }

    impl KeepAwakeBackend for MockBackend {
        fn apply(&mut self, active: bool) {
            self.log.lock().unwrap().push(active);
        }
    }

    #[test]
    fn stays_off_by_default() {
        let mock = MockBackend::default();
        let ka = KeepAwake::with_backend(mock.clone());
        ka.update(false, true);
        ka.update(false, false);
        assert!(mock.log.lock().unwrap().is_empty());
    }

    #[test]
    fn activates_when_enabled_and_active_and_releases_when_idle() {
        let mock = MockBackend::default();
        let ka = KeepAwake::with_backend(mock.clone());
        ka.update(true, false);
        ka.update(true, true);
        ka.update(true, true);
        ka.update(true, false);
        assert_eq!(*mock.log.lock().unwrap(), vec![true, false]);
    }

    #[test]
    fn turning_the_preference_off_releases_immediately() {
        let mock = MockBackend::default();
        let ka = KeepAwake::with_backend(mock.clone());
        ka.update(true, true);
        ka.update(false, true);
        assert_eq!(*mock.log.lock().unwrap(), vec![true, false]);
    }

    #[test]
    fn moving_states_are_recognised() {
        assert!(state_is_moving("Run"));
        assert!(state_is_moving("Jog"));
        assert!(state_is_moving("Home"));
        assert!(state_is_moving("Busy"));
        assert!(state_is_moving("0x1"));
        assert!(!state_is_moving("Idle"));
        assert!(!state_is_moving("Hold:0"));
        assert!(!state_is_moving("0x0"));
    }
}
