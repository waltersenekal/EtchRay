//! Update checking and installation for EtchRay releases on GitHub.
//!
//! The check compares this build with the latest release. An available update can be installed
//! the same way this copy was installed: an AppImage or portable build replaces its own file, a
//! Debian package is installed with apt (asking for administrator permission), and the Windows
//! zip is applied by a small helper after EtchRay exits. Source builds are never overwritten.

use crate::build_info;
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The latest release page; also opens the newest published builds.
pub const RELEASES_URL: &str = "https://github.com/waltersenekal/EtchRay/releases/latest";
const LATEST_API: &str = "https://api.github.com/repos/waltersenekal/EtchRay/releases/latest";
const CHECKSUMS_NAME: &str = "SHA256SUMS.txt";

/// Files copied from a Windows release zip into the folder holding `etchray.exe`.
const WINDOWS_UPDATE_FILES: &[&str] =
    &["etchray.exe", "README.md", "CHANGELOG.md", "LICENSE", "NOTICE", "EtchRay-User-Manual.pdf", "BUILD-INFO.txt"];

/// One downloadable file attached to a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub url: String,
}

/// A release found on GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestRelease {
    /// Version without a leading `v`, e.g. "0.3.2".
    pub version: String,
    /// The release page to open in the browser.
    pub page: String,
    /// Files attached to this release.
    pub assets: Vec<ReleaseAsset>,
}

impl LatestRelease {
    fn asset(&self, name: &str) -> Option<&ReleaseAsset> {
        self.assets.iter().find(|asset| asset.name == name)
    }
}

/// What a check found when compared with this build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheck {
    /// A newer release is available.
    Newer(LatestRelease),
    /// This is the same version as the latest release.
    UpToDate { latest: String },
    /// This build is newer than the latest published release (for example a test build).
    Ahead { latest: String },
}

/// How this copy of EtchRay was installed, and therefore how it should be updated.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)] // installation kinds differ by platform
pub enum InstallMethod {
    /// Installed from the project's Debian package (`/usr/bin/etchray`).
    LinuxDeb { exe: PathBuf },
    /// Running from a Flatpak sandbox; updates come from Flatpak/Flathub, not this program.
    Flatpak { exe: PathBuf },
    /// Running from the AppImage file at this path.
    LinuxAppImage { appimage: PathBuf },
    /// Extracted from the portable Linux `.tar.gz`.
    LinuxPortable { exe: PathBuf },
    /// Extracted from the portable Windows `.zip`.
    WindowsPortable { exe: PathBuf },
    /// Installed with the Windows installer (`EtchRay-*-setup.exe`).
    WindowsInstaller { exe: PathBuf, install_dir: PathBuf, all_users: bool },
    /// A macOS `.app` bundle.
    #[allow(dead_code)]
    MacApp { app: PathBuf },
    /// Built from a source checkout; never overwrite the developer's build output.
    SourceBuild { exe: PathBuf },
    /// The installation couldn't be identified.
    #[allow(dead_code)]
    Unknown,
}

impl InstallMethod {
    /// A short name for the installation method shown in the update dialog.
    pub fn label(&self) -> &'static str {
        match self {
            Self::LinuxDeb { .. } => "Debian package (apt/dpkg)",
            Self::Flatpak { .. } => "Flatpak",
            Self::LinuxAppImage { .. } => "AppImage",
            Self::LinuxPortable { .. } => "portable Linux archive",
            Self::WindowsPortable { .. } => "portable Windows zip",
            Self::WindowsInstaller { all_users: true, .. } => "Windows installer (all users)",
            Self::WindowsInstaller { .. } => "Windows installer (this user)",
            Self::MacApp { .. } => "macOS app",
            Self::SourceBuild { .. } => "build from source",
            Self::Unknown => "unknown installation",
        }
    }

    /// Why this installation can't update itself, or an empty string when it can.
    pub fn unsupported_reason(&self) -> String {
        match self {
            Self::SourceBuild { .. } => {
                "This copy was compiled from source, so EtchRay won't overwrite it automatically. Update your checkout and rebuild, or download a release.".into()
            }
            Self::MacApp { .. } => {
                "Automatic updates aren't available for macOS builds yet. Download the latest release from GitHub.".into()
            }
            Self::Flatpak { .. } => {
                "This is the Flatpak build. Install updates through Flatpak — your software centre, `flatpak update` for a configured remote, or a newer released .flatpak bundle.".into()
            }
            Self::LinuxDeb { .. } if !self.auto_update_supported() => {
                "This is a Debian package, but pkexec isn't available to ask for administrator permission. Download the .deb from the release page and install it with apt.".into()
            }
            Self::Unknown => {
                "EtchRay couldn't tell how this copy was installed, so it won't replace it automatically. Download the latest release from GitHub.".into()
            }
            _ => String::new(),
        }
    }

    /// Whether EtchRay can install the update itself (possibly asking for administrator permission).
    pub fn auto_update_supported(&self) -> bool {
        match self {
            Self::LinuxDeb { .. } => debian_update_supported(),
            Self::LinuxAppImage { .. }
            | Self::LinuxPortable { .. }
            | Self::WindowsPortable { .. }
            | Self::WindowsInstaller { .. } => true,
            _ => false,
        }
    }

    /// The asset this installation needs from a release of `version`.
    pub fn asset_name(&self, version: &str) -> Option<String> {
        match self {
            Self::LinuxDeb { .. } => Some(format!("EtchRay-{version}-linux-x86_64.deb")),
            Self::LinuxAppImage { .. } => Some(format!("EtchRay-{version}-linux-x86_64.AppImage")),
            Self::LinuxPortable { .. } => Some(format!("EtchRay-{version}-linux-x86_64.tar.gz")),
            Self::WindowsPortable { .. } => Some(format!("EtchRay-{version}-windows-x86_64.zip")),
            Self::WindowsInstaller { .. } => Some(format!("EtchRay-{version}-windows-x86_64-setup.exe")),
            _ => None,
        }
    }
}

/// A symlink or desktop file that points at an AppImage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppImageLink {
    pub path: PathBuf,
    pub kind: AppImageLinkKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppImageLinkKind {
    Symlink,
    DesktopEntry,
}

/// What happened after a verified update was installed (or prepared).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallOutcome {
    /// The new files are in place; restarting starts the new version.
    Installed { version: String, restart: PathBuf },
    /// A versioned AppImage was placed beside the old one, waiting for the user to choose
    /// whether to remove the old file and retarget links.
    AppImage { version: String, old_path: PathBuf, new_path: PathBuf, links: Vec<AppImageLink> },
    /// The Windows helper is waiting for EtchRay to exit before replacing the executable.
    Staged { version: String },
}

/// Messages from a background update installation.
#[derive(Debug, Clone)]
pub enum InstallEvent {
    Progress(String),
    Finished(Result<InstallOutcome, String>),
}

/// The helpers start from a staged executable with one of these command lines:
/// - `--apply-update <wait-pid> <staging-dir> <target-exe>` (portable zip)
/// - `--apply-installer-update <wait-pid> <installer-exe> <install-dir> <target-exe> <this-user|all-users>`
pub fn command_line() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next()?;
    let rest: Vec<OsString> = args.collect();
    let result = if mode == "--apply-update" {
        apply_update_args(&rest)
    } else if mode == "--apply-installer-update" {
        apply_installer_update_args(&rest)
    } else {
        return None;
    };
    let code = match result {
        Ok(()) => 0,
        Err(e) => {
            report_update_error(&e);
            1
        }
    };
    schedule_helper_cleanup();
    Some(code)
}

/// Removes the helper's temporary folder a moment after this process exits. This works even when
/// the newly launched build is an older release that doesn't know about the app's temp cleanup.
fn schedule_helper_cleanup() {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let Ok(current) = std::env::current_exe() else { return };
        let Some(dir) = current.parent() else { return };
        let Some(name) = dir.file_name().and_then(|name| name.to_str()) else { return };
        let Some(parent) = dir.parent() else { return };
        // Only our own generated folder names have this shape; they need no shell quoting.
        if !name.starts_with("etchray-update-") || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return;
        }
        // `ping` is used as the delay because `timeout` refuses redirected input.
        let script = format!("ping -n 3 127.0.0.1 >nul & rd /s /q {name}");
        let _ = std::process::Command::new("cmd")
            .args(["/D", "/C", &script])
            .current_dir(parent)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

fn apply_installer_update_args(args: &[OsString]) -> Result<(), String> {
    if args.len() != 5 {
        return Err("The Windows update helper was started with the wrong arguments.".into());
    }
    let pid = args[0].to_string_lossy().parse::<u32>().map_err(|_| "The Windows update helper got an invalid process id.".to_string())?;
    let installer = PathBuf::from(&args[1]);
    let install_dir = PathBuf::from(&args[2]);
    let target = PathBuf::from(&args[3]);
    let scope = match args[4].to_string_lossy().as_ref() {
        "all-users" => "/ALLUSERS",
        "this-user" => "/CURRENTUSER",
        _ => return Err("The Windows update helper got an invalid install scope.".into()),
    };
    wait_for_pid(pid);
    // Give Windows a moment to release the executable's file handle after the process ends.
    std::thread::sleep(Duration::from_millis(200));
    let mut command = std::process::Command::new(&installer);
    command
        .arg("/VERYSILENT")
        .arg("/SUPPRESSMSGBOXES")
        .arg("/NORESTART")
        .arg("/SP-")
        .arg(scope)
        .arg(format!("/DIR={}", install_dir.display()))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let status = command.status().map_err(|e| format!("Couldn't start the EtchRay installer: {e}"))?;
    if !status.success() {
        return Err(format!("The EtchRay installer failed (exit code {}).", status.code().unwrap_or(-1)));
    }
    let _ = fs::remove_file(&installer);
    if !target.is_file() {
        return Err(format!("The installer finished but {} wasn't found.", target.display()));
    }
    let mut launch = std::process::Command::new(&target);
    if let Some(dir) = target.parent() {
        launch.current_dir(dir);
    }
    launch
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("EtchRay was updated but couldn't start again: {e}"))?;
    Ok(())
}

fn apply_update_args(args: &[OsString]) -> Result<(), String> {
    if args.len() != 3 {
        return Err("The update helper was started with the wrong arguments.".into());
    }
    let pid = args[0].to_string_lossy().parse::<u32>().map_err(|_| "The update helper got an invalid process id.".to_string())?;
    let staging = PathBuf::from(&args[1]);
    let target = PathBuf::from(&args[2]);
    wait_for_pid(pid);
    // Give Windows a moment to release the executable's file handle after the process ends.
    std::thread::sleep(Duration::from_millis(200));
    apply_staged_update(&staging, &target)
}

fn report_update_error(error: &str) {
    #[cfg(windows)]
    {
        crate::startup::message_box("EtchRay update", &format!("EtchRay couldn't finish installing the update.\n\n{error}"), false, false);
    }
    #[cfg(not(windows))]
    {
        eprintln!("EtchRay update: {error}");
    }
}

#[cfg(windows)]
fn wait_for_pid(pid: u32) {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, ms: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const INFINITE: u32 = 0xFFFF_FFFF;
    // SAFETY: SYNCHRONIZE needs no special access and returns null if the process is already gone.
    let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        return;
    }
    // SAFETY: valid handle; waiting until the old EtchRay exits, then closing the handle.
    unsafe {
        WaitForSingleObject(handle, INFINITE);
        CloseHandle(handle);
    }
}

#[cfg(not(windows))]
fn wait_for_pid(_pid: u32) {}

fn version_parts(version: &str) -> Vec<u64> {
    let version = version.trim().trim_start_matches(['v', 'V']);
    let core = version.split(['-', '+']).next().unwrap_or(version);
    core.split('.').map(|part| part.parse::<u64>().unwrap_or(0)).collect()
}

/// Whether `latest` is a newer version than `current` (numeric dot comparison, ignoring a leading
/// `v` and pre-release/build suffixes).
pub fn is_newer(latest: &str, current: &str) -> bool {
    let mut a = version_parts(latest);
    let mut b = version_parts(current);
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}

fn check_json(text: &str, current: &str) -> Option<UpdateCheck> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let tag = value.get("tag_name")?.as_str()?.trim();
    let page = value
        .get("html_url")
        .and_then(|v| v.as_str())
        .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
        .unwrap_or(RELEASES_URL)
        .to_string();
    let assets = value
        .get("assets")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let name = item.get("name")?.as_str()?;
                    let url = item.get("browser_download_url")?.as_str()?;
                    url.starts_with("https://").then(|| ReleaseAsset { name: name.to_string(), url: url.to_string() })
                })
                .collect()
        })
        .unwrap_or_default();
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if is_newer(tag, current) {
        Some(UpdateCheck::Newer(LatestRelease { version, page, assets }))
    } else if is_newer(current, tag) {
        Some(UpdateCheck::Ahead { latest: version })
    } else {
        Some(UpdateCheck::UpToDate { latest: version })
    }
}

fn check_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(8))).build();
    ureq::Agent::new_with_config(config)
}

fn download_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(600)))
        .build();
    ureq::Agent::new_with_config(config)
}

fn user_agent() -> String {
    format!("EtchRay/{}", build_info::VERSION)
}

/// Asks GitHub for the latest release and how it relates to this build.
pub fn check_result() -> Result<UpdateCheck, String> {
    let agent = check_agent();
    let text = fetch_text(&agent, LATEST_API)?;
    check_json(&text, build_info::VERSION).ok_or_else(|| "GitHub's answer had no release version".into())
}

/// Asks GitHub for the latest release and returns it only when it is newer than this build.
/// Network/API failures are silently ignored: checking for updates must never disturb startup.
pub fn check() -> Option<LatestRelease> {
    match check_result().ok()? {
        UpdateCheck::Newer(latest) => Some(latest),
        UpdateCheck::UpToDate { .. } | UpdateCheck::Ahead { .. } => None,
    }
}

fn fetch_text(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err("Refusing to download an update over an insecure address.".into());
    }
    let mut response = agent
        .get(url)
        .header("User-Agent", &user_agent())
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!("GitHub answered HTTP {status}"));
    }
    response.body_mut().read_to_string().map_err(|e| e.to_string())
}

/// Tells how this running copy was installed.
pub fn detect_install_method() -> InstallMethod {
    let exe = std::env::current_exe().unwrap_or_default();
    // Resolve symlinks on Linux so replacing a linked AppImage updates the real file. On Windows,
    // keep the ordinary path: canonicalize adds the \\?\ prefix, which CreateProcess dislikes.
    let exe = if cfg!(target_os = "linux") { fs::canonicalize(&exe).unwrap_or(exe) } else { exe };
    if is_source_build(&exe) {
        return InstallMethod::SourceBuild { exe };
    }
    #[cfg(target_os = "linux")]
    {
        if crate::desktop::is_flatpak() {
            return InstallMethod::Flatpak { exe };
        }
        if let Some(appimage) = appimage_path() {
            return InstallMethod::LinuxAppImage { appimage };
        }
        if is_deb_owned(&exe) {
            return InstallMethod::LinuxDeb { exe };
        }
        InstallMethod::LinuxPortable { exe }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some((install_dir, all_users)) = windows_installer_dir(&exe) {
            return InstallMethod::WindowsInstaller { exe, install_dir, all_users };
        }
        InstallMethod::WindowsPortable { exe }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(app) = mac_app_bundle(&exe) {
            return InstallMethod::MacApp { app };
        }
        InstallMethod::Unknown
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = exe;
        InstallMethod::Unknown
    }
}

fn is_source_build(exe: &Path) -> bool {
    cfg!(debug_assertions) || is_cargo_build_output(exe)
}

fn is_cargo_build_output(exe: &Path) -> bool {
    let Some(parent) = exe.parent() else { return false };
    let profile = parent.file_name().and_then(|n| n.to_str());
    let target = parent.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str());
    if matches!(profile, Some("debug" | "release")) && target == Some("target") {
        return true;
    }
    // Cargo leaves a `.d` dependency file beside the binary, including when CARGO_TARGET_DIR points elsewhere.
    exe.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| exe.with_file_name(format!("{name}.d")).is_file())
}

#[cfg(target_os = "windows")]
fn windows_installer_dir(exe: &Path) -> Option<(PathBuf, bool)> {
    // A per-user install writes its marker under HKCU; an all-users install writes it under HKLM.
    for (root, all_users) in [("HKCU", false), ("HKLM", true)] {
        let Ok(output) = std::process::Command::new("reg")
            .args(["query", &format!(r"{root}\Software\EtchRay"), "/v", "InstallDir"])
            .output()
        else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let Some(install_dir) = text.lines().find_map(|line| {
            let line = line.trim();
            if !line.starts_with("InstallDir") {
                return None;
            }
            let (_, value) = line.split_once("REG_SZ")?;
            Some(PathBuf::from(value.trim()))
        }) else {
            continue;
        };
        let installed_exe = install_dir.join("etchray.exe");
        let same = match (fs::canonicalize(&installed_exe), fs::canonicalize(exe)) {
            (Ok(a), Ok(b)) => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
            _ => installed_exe.to_string_lossy().eq_ignore_ascii_case(&exe.to_string_lossy()),
        };
        if same {
            return Some((install_dir, all_users));
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn appimage_path() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("APPIMAGE")?);
    if !path.is_absolute() {
        return None;
    }
    let path = fs::canonicalize(path).ok()?;
    path.is_file().then_some(path)
}

#[cfg(target_os = "linux")]
fn is_deb_owned(exe: &Path) -> bool {
    let Ok(output) = std::process::Command::new("dpkg-query").args(["-S"]).arg(exe).output() else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let exe_text = exe.to_string_lossy();
    String::from_utf8_lossy(&output.stdout).lines().any(|line| {
        let Some((packages, paths)) = line.split_once(':') else { return false };
        let package_owns = packages.split(',').any(|package| package.trim() == "etchray");
        let path_matches = paths.split(',').any(|path| path.trim() == exe_text);
        package_owns && path_matches
    })
}

#[cfg(target_os = "macos")]
fn mac_app_bundle(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents" && app.extension()? == "app").then(|| app.to_path_buf())
}

#[cfg(target_os = "linux")]
enum DebPrivilege {
    Pkexec(PathBuf),
    Direct,
}

#[cfg(target_os = "linux")]
fn deb_privilege() -> Option<DebPrivilege> {
    if let Some(pkexec) = find_in_path("pkexec") {
        return Some(DebPrivilege::Pkexec(pkexec));
    }
    if is_root() {
        return Some(DebPrivilege::Direct);
    }
    None
}

#[cfg(target_os = "linux")]
fn debian_update_supported() -> bool {
    deb_privilege().is_some() && find_in_path("apt-get").is_some()
}

#[cfg(not(target_os = "linux"))]
fn debian_update_supported() -> bool {
    false
}

#[cfg(target_os = "linux")]
fn is_root() -> bool {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    // SAFETY: plain libc call with no arguments or pointers.
    unsafe { geteuid() == 0 }
}

#[cfg(target_os = "linux")]
fn find_in_path(name: &str) -> Option<PathBuf> {
    let candidate = std::env::var_os("PATH")
        .and_then(|paths| std::env::split_paths(&paths).map(|dir| dir.join(name)).find(|candidate| candidate.is_file()))
        .or_else(|| ["/usr/bin", "/bin"].iter().map(|dir| Path::new(dir).join(name)).find(|candidate| candidate.is_file()))?;
    // pkexec needs a fully qualified program path.
    Some(fs::canonicalize(&candidate).unwrap_or(candidate))
}

/// Downloads, verifies and installs `release` using `method`, reporting progress through `progress`.
pub fn install(release: &LatestRelease, method: &InstallMethod, progress: &(dyn Fn(&str) + Send + Sync)) -> Result<InstallOutcome, String> {
    if !method.auto_update_supported() {
        let reason = method.unsupported_reason();
        return Err(if reason.is_empty() { "Automatic updates aren't available for this installation.".into() } else { reason });
    }
    let asset_name = method.asset_name(&release.version).ok_or_else(|| "Automatic updates aren't available for this installation.".to_string())?;
    let asset = release.asset(&asset_name).ok_or_else(|| format!("Release {} has no {asset_name}.", release.version))?;
    let checksums_url = release
        .asset(CHECKSUMS_NAME)
        .map(|asset| asset.url.as_str())
        .ok_or_else(|| format!("Release {} has no {CHECKSUMS_NAME}, so the download can't be verified.", release.version))?;
    progress("Fetching checksums…");
    let agent = download_agent();
    let checksums = fetch_text(&agent, checksums_url)?;
    let expected = checksum_for(&checksums, &asset_name).ok_or_else(|| format!("{CHECKSUMS_NAME} has no entry for {asset_name}."))?;

    match method {
        InstallMethod::LinuxAppImage { appimage } => {
            let new_path = appimage
                .parent()
                .ok_or_else(|| format!("Couldn't find the folder holding {}.", appimage.display()))?
                .join(&asset_name);
            progress(&format!("Downloading {asset_name}…"));
            let temp = sibling_temp(&new_path)?;
            if let Err(e) = download_verified(&agent, &asset.url, &temp, &expected, &asset_name) {
                let _ = fs::remove_file(&temp);
                return Err(e);
            }
            progress("Installing update…");
            if let Err(e) = make_executable_and_rename(&temp, &new_path) {
                let _ = fs::remove_file(&temp);
                return Err(e);
            }
            if new_path == *appimage {
                return Ok(InstallOutcome::Installed { version: release.version.clone(), restart: appimage.clone() });
            }
            progress("Checking links…");
            let links = find_appimage_links(appimage);
            Ok(InstallOutcome::AppImage { version: release.version.clone(), old_path: appimage.clone(), new_path, links })
        }
        InstallMethod::LinuxPortable { exe } => {
            progress(&format!("Downloading {asset_name}…"));
            let temp = sibling_temp(exe)?;
            if let Err(e) = download_verified(&agent, &asset.url, &temp, &expected, &asset_name) {
                let _ = fs::remove_file(&temp);
                return Err(e);
            }
            progress("Installing update…");
            if let Err(e) = make_executable_and_rename(&temp, exe) {
                let _ = fs::remove_file(&temp);
                return Err(e);
            }
            Ok(InstallOutcome::Installed { version: release.version.clone(), restart: exe.clone() })
        }
        InstallMethod::LinuxDeb { exe } => {
            let temp = TempDir::new("etchray-update-")?;
            let deb = temp.path().join(&asset_name);
            progress(&format!("Downloading {asset_name}…"));
            download_verified(&agent, &asset.url, &deb, &expected, &asset_name)?;
            progress("Installing the Debian package… administrator permission may be requested.");
            install_deb(&deb, exe)?;
            Ok(InstallOutcome::Installed { version: release.version.clone(), restart: exe.clone() })
        }
        InstallMethod::WindowsPortable { exe } => {
            let temp = TempDir::new("etchray-update-")?;
            let archive = temp.path().join(&asset_name);
            progress(&format!("Downloading {asset_name}…"));
            download_verified(&agent, &asset.url, &archive, &expected, &asset_name)?;
            progress("Extracting the update archive…");
            extract_windows_zip(&archive, temp.path())?;
            let _ = fs::remove_file(&archive);
            progress("Starting the update helper…");
            // Run the helper from a copy of the *running* EtchRay build, not the new build: a
            // historical release may not know the --apply-update mode, while the running build
            // already does. The helper waits for this process to exit, swaps in the new files and
            // starts the new executable.
            let current = std::env::current_exe().map_err(|e| format!("Couldn't find the running EtchRay executable: {e}"))?;
            let helper = temp.path().join("etchray-update-helper.exe");
            fs::copy(&current, &helper).map_err(|e| format!("Couldn't prepare the update helper: {e}"))?;
            spawn_windows_helper(&helper, temp.path(), exe)?;
            temp.keep();
            Ok(InstallOutcome::Staged { version: release.version.clone() })
        }
        InstallMethod::WindowsInstaller { exe, install_dir, all_users } => {
            let temp = TempDir::new("etchray-update-")?;
            let installer = temp.path().join(&asset_name);
            progress(&format!("Downloading {asset_name}…"));
            download_verified(&agent, &asset.url, &installer, &expected, &asset_name)?;
            progress("Preparing the Windows installer…");
            let current = std::env::current_exe().map_err(|e| format!("Couldn't find the running EtchRay executable: {e}"))?;
            let helper = temp.path().join("etchray-update-helper.exe");
            fs::copy(&current, &helper).map_err(|e| format!("Couldn't prepare the update helper: {e}"))?;
            spawn_windows_installer_helper(&helper, &installer, install_dir, exe, *all_users)?;
            temp.keep();
            Ok(InstallOutcome::Staged { version: release.version.clone() })
        }
        _ => Err("Automatic updates aren't available for this installation.".into()),
    }
}

/// Parses `SHA256SUMS.txt` and returns the lowercase SHA-256 for `name`.
fn checksum_for(text: &str, name: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let file = parts.next()?.trim_start_matches('*');
        if file == name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(text, "{byte:02x}");
    }
    text
}

#[cfg(test)]
fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn download_verified(agent: &ureq::Agent, url: &str, destination: &Path, expected: &str, asset_name: &str) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("Refusing to download an update over an insecure address.".into());
    }
    let mut response = agent
        .get(url)
        .header("User-Agent", &user_agent())
        .call()
        .map_err(|e| format!("Couldn't download {asset_name}: {e}"))?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!("GitHub answered HTTP {status} while downloading {asset_name}."));
    }
    let mut out = File::create(destination).map_err(|e| format!("Couldn't write the update to {}: {e}", destination.display()))?;
    let mut hasher = Sha256::new();
    let mut reader = response.body_mut().as_reader();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader.read(&mut buffer).map_err(|e| format!("Couldn't download {asset_name}: {e}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        out.write_all(&buffer[..read]).map_err(|e| format!("Couldn't save the update: {e}"))?;
    }
    out.flush().map_err(|e| format!("Couldn't save the update: {e}"))?;
    let actual = hex(&hasher.finalize());
    if !actual.eq_ignore_ascii_case(expected) {
        drop(out);
        let _ = fs::remove_file(destination);
        return Err(format!("The downloaded {asset_name} failed its SHA-256 check (expected {expected}, got {actual}). The update was not installed."));
    }
    Ok(())
}

/// A temporary file beside `target`, so the final rename stays on the same filesystem.
fn sibling_temp(target: &Path) -> Result<PathBuf, String> {
    let parent = target.parent().ok_or_else(|| format!("Couldn't find the folder holding {}.", target.display()))?;
    let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("etchray");
    Ok(parent.join(format!(".{name}.etchray-update-{}.tmp", std::process::id())))
}

#[cfg(unix)]
fn make_executable_and_rename(source: &Path, target: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(source).map_err(|e| format!("Couldn't read the downloaded update: {e}"))?.permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(source, permissions).map_err(|e| format!("Couldn't mark the update executable: {e}"))?;
    fs::rename(source, target).map_err(|e| format!("Couldn't replace {}: {e}", target.display()))
}

#[cfg(not(unix))]
fn make_executable_and_rename(source: &Path, target: &Path) -> Result<(), String> {
    fs::rename(source, target).map_err(|e| format!("Couldn't replace {}: {e}", target.display()))
}

#[cfg(target_os = "linux")]
fn install_deb(deb: &Path, _exe: &Path) -> Result<(), String> {
    let privilege = deb_privilege().ok_or_else(|| {
        "Updating the Debian package needs administrator permission, but pkexec isn't available. Download the .deb from the release page and install it with apt."
            .to_string()
    })?;
    let apt = find_in_path("apt-get").ok_or_else(|| "apt-get isn't available, so the Debian package couldn't be installed automatically.".to_string())?;
    let deb_path = deb.to_str().ok_or_else(|| "The update path isn't valid UTF-8.".to_string())?;
    let apt_args = [
        "install",
        "-y",
        "-o",
        "Dpkg::Use-Pty=0",
        "-o",
        "Dpkg::Options::=--force-confdef",
        "-o",
        "Dpkg::Options::=--force-confold",
        "--",
    ];
    let output = match privilege {
        DebPrivilege::Pkexec(ref pkexec) => std::process::Command::new(pkexec)
            .arg(&apt)
            .args(apt_args)
            .arg(deb_path)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("Couldn't start pkexec: {e}"))?,
        DebPrivilege::Direct => std::process::Command::new(&apt)
            .env("DEBIAN_FRONTEND", "noninteractive")
            .args(apt_args)
            .arg(deb_path)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("Couldn't start apt-get: {e}"))?,
    };
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let detail = if !stderr.trim().is_empty() { stderr.trim() } else { stdout.trim() };
    if matches!(output.status.code(), Some(126) | Some(127)) && matches!(privilege, DebPrivilege::Pkexec(_)) {
        let message = if output.status.code() == Some(126) {
            "Administrator permission was cancelled, so the package wasn't updated."
        } else {
            "Administrator permission could not be obtained, so the package wasn't updated."
        };
        return Err(if detail.is_empty() { message.to_string() } else { format!("{message}\n{}", tail(detail, 400)) });
    }
    if detail.is_empty() {
        Err("apt-get couldn't install the update.".into())
    } else {
        Err(format!("apt-get couldn't install the update: {}", tail(detail, 600)))
    }
}

#[cfg(not(target_os = "linux"))]
fn install_deb(_deb: &Path, _exe: &Path) -> Result<(), String> {
    Err("Debian packages can only be installed on Linux.".into())
}

#[cfg(target_os = "linux")]
fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut start = text.len() - max;
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &text[start..])
}

fn extract_windows_zip(archive_path: &Path, destination: &Path) -> Result<(), String> {
    let file = File::open(archive_path).map_err(|e| format!("Couldn't open the update archive: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("The update archive is damaged: {e}"))?;
    let mut found_exe = false;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|e| format!("The update archive is damaged: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        // Only the basename matters: the release folder name changes with the version and a
        // path from the archive must never be able to write outside the staging folder.
        let entry_name = entry.name().map_err(|e| format!("The update archive is damaged: {e}"))?;
        let name = entry_name.rsplit(['/', '\\']).next().unwrap_or("").to_string();
        if !WINDOWS_UPDATE_FILES.contains(&name.as_str()) {
            continue;
        }
        let out_path = destination.join(&name);
        if out_path.exists() {
            return Err(format!("The update archive contains more than one {name}."));
        }
        let mut out = File::create(&out_path).map_err(|e| format!("Couldn't unpack {name}: {e}"))?;
        io::copy(&mut entry, &mut out).map_err(|e| format!("Couldn't unpack {name}: {e}"))?;
        if name == "etchray.exe" {
            found_exe = true;
        }
    }
    if !found_exe {
        return Err("The update archive has no etchray.exe.".into());
    }
    Ok(())
}

#[cfg(windows)]
fn spawn_windows_helper(helper: &Path, staging_dir: &Path, target_exe: &Path) -> Result<(), String> {
    if !helper.is_file() {
        return Err("Couldn't prepare the update helper.".into());
    }
    let mut command = std::process::Command::new(helper);
    command
        .arg("--apply-update")
        .arg(std::process::id().to_string())
        .arg(staging_dir)
        .arg(target_exe)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command.spawn().map(|_| ()).map_err(|e| format!("Couldn't start the update helper: {e}"))
}

#[cfg(not(windows))]
fn spawn_windows_helper(_helper: &Path, _staging_dir: &Path, _target_exe: &Path) -> Result<(), String> {
    Err("Windows updates can only be applied on Windows.".into())
}

#[cfg(windows)]
fn spawn_windows_installer_helper(helper: &Path, installer: &Path, install_dir: &Path, target_exe: &Path, all_users: bool) -> Result<(), String> {
    let mut command = std::process::Command::new(helper);
    command
        .arg("--apply-installer-update")
        .arg(std::process::id().to_string())
        .arg(installer)
        .arg(install_dir)
        .arg(target_exe)
        .arg(if all_users { "all-users" } else { "this-user" })
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command.spawn().map(|_| ()).map_err(|e| format!("Couldn't start the update helper: {e}"))
}

#[cfg(not(windows))]
fn spawn_windows_installer_helper(_helper: &Path, _installer: &Path, _install_dir: &Path, _target_exe: &Path, _all_users: bool) -> Result<(), String> {
    Err("Windows updates can only be applied on Windows.".into())
}

/// Runs inside the staged new executable after EtchRay exits: swaps in the new files and starts
/// the new version.
fn apply_staged_update(staging: &Path, target: &Path) -> Result<(), String> {
    let staged_exe = staging.join("etchray.exe");
    if !staged_exe.is_file() {
        return Err("The staged update has no etchray.exe.".into());
    }
    let target_dir = target.parent().ok_or_else(|| format!("Couldn't find the folder holding {}.", target.display()))?;
    for name in WINDOWS_UPDATE_FILES.iter().filter(|name| **name != "etchray.exe") {
        let source = staging.join(name);
        if source.is_file() {
            // Documentation is best effort: an open manual shouldn't stop the program updating.
            let _ = fs::copy(&source, target_dir.join(name));
        }
    }
    let file_name = target.file_name().and_then(|name| name.to_str()).unwrap_or("etchray.exe");
    let backup = target_dir.join(format!("{file_name}.old"));
    let _ = fs::remove_file(&backup);
    if target.exists() {
        fs::rename(target, &backup).map_err(|e| format!("Couldn't move the old executable aside: {e}"))?;
    }
    if let Err(e) = fs::copy(&staged_exe, target) {
        if backup.exists() {
            let _ = fs::rename(&backup, target);
        }
        return Err(format!("Couldn't install the new executable: {e}"));
    }
    let mut command = std::process::Command::new(target);
    command.current_dir(target_dir).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    match command.spawn() {
        Ok(_) => {
            let _ = fs::remove_file(&backup);
            cleanup_staging_except_helper(staging);
            Ok(())
        }
        Err(e) => {
            let _ = fs::remove_file(target);
            if backup.exists() {
                let _ = fs::rename(&backup, target);
            }
            Err(format!("Couldn't start the updated EtchRay: {e}"))
        }
    }
}

fn cleanup_staging_except_helper(staging: &Path) {
    let helper_name = std::env::current_exe().ok().and_then(|path| path.file_name().map(|name| name.to_os_string()));
    let Ok(entries) = fs::read_dir(staging) else { return };
    for entry in entries.flatten() {
        if helper_name.as_deref() == Some(entry.file_name().as_os_str()) {
            continue;
        }
        let path = entry.path();
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            let _ = fs::remove_dir_all(path);
        } else {
            let _ = fs::remove_file(path);
        }
    }
}

/// Removes temporary update folders left behind by helpers from an earlier run. Called on a
/// normal launch on Windows, after a short delay so the helper that started this copy has exited.
pub fn schedule_temp_cleanup() {
    #[cfg(windows)]
    {
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(2));
            let Ok(entries) = fs::read_dir(std::env::temp_dir()) else { return };
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name.to_str().is_some_and(|name| name.starts_with("etchray-update-")) {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        });
    }
}

/// Finds symlinks and `.desktop` files that point at the old AppImage.
pub fn find_appimage_links(old_path: &Path) -> Vec<AppImageLink> {
    use std::collections::BTreeSet;
    let old = fs::canonicalize(old_path).unwrap_or_else(|_| old_path.to_path_buf());
    let mut dirs = Vec::new();
    if let Some(parent) = old.parent() {
        dirs.push(parent.to_path_buf());
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            if !dir.as_os_str().is_empty() {
                dirs.push(dir);
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        for relative in [".local/bin", "bin", ".local/share/applications", ".kde/share/applications"] {
            dirs.push(home.join(relative));
        }
        dirs.extend(xdg_desktop_dirs(&home));
    }
    let mut seen = BTreeSet::new();
    let mut links = Vec::new();
    let old_texts = appimage_old_texts(&old);
    for dir in dirs {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let raw = entry.path();
            let path = if raw.is_absolute() { raw } else { std::env::current_dir().map(|cwd| cwd.join(&raw)).unwrap_or(raw) };
            if !seen.insert(path.clone()) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else { continue };
            if meta.file_type().is_symlink() {
                if fs::canonicalize(&path).ok().as_deref() == Some(old.as_path()) {
                    links.push(AppImageLink { path, kind: AppImageLinkKind::Symlink });
                }
            } else if meta.is_file() && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("desktop")) {
                if let Ok(text) = fs::read_to_string(&path)
                    && old_texts.iter().any(|old| text.contains(old.as_str()))
                {
                    links.push(AppImageLink { path, kind: AppImageLinkKind::DesktopEntry });
                }
            }
        }
    }
    links.sort_by(|a, b| a.path.cmp(&b.path));
    links
}

/// The user's configured desktop folder, from XDG user-dirs (localized names such as Büro or
/// Schreibtisch are common), falling back to ~/Desktop.
fn xdg_desktop_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let config = home.join(".config").join("user-dirs.dirs");
    if let Ok(text) = fs::read_to_string(config) {
        for line in text.lines() {
            let line = line.trim();
            let Some(rest) = line.strip_prefix("XDG_DESKTOP_DIR=") else { continue };
            let rest = rest.trim().trim_matches('"');
            if let Some(relative) = rest.strip_prefix("$HOME/") {
                dirs.push(home.join(relative));
            } else if rest.starts_with('/') {
                dirs.push(PathBuf::from(rest));
            }
            break;
        }
    }
    if dirs.is_empty() {
        dirs.push(home.join("Desktop"));
    }
    dirs
}

/// Applies the user's choices after a versioned AppImage update: retarget links first, then
/// remove the old file, so a failed link update never leaves links pointing at a deleted file.
pub fn apply_appimage_changes(
    old_path: &Path,
    new_path: &Path,
    links: &[AppImageLink],
    update_links: bool,
    remove_old: bool,
) -> Result<(), String> {
    if update_links {
        for link in links {
            match link.kind {
                AppImageLinkKind::Symlink => update_symlink(&link.path, new_path)?,
                AppImageLinkKind::DesktopEntry => update_desktop_entry(&link.path, old_path, new_path)?,
            }
        }
        refresh_desktop_caches(links);
    }
    if remove_old && old_path != new_path {
        fs::remove_file(old_path).map_err(|e| format!("Couldn't remove old AppImage {}: {e}", old_path.display()))?;
    }
    Ok(())
}

/// Refresh the desktop-entry database and KDE's menu cache so clicking an updated application
/// shortcut uses the new path immediately instead of a cached one.
fn refresh_desktop_caches(links: &[AppImageLink]) {
    #[cfg(target_os = "linux")]
    {
        use std::collections::BTreeSet;
        let mut dirs = BTreeSet::new();
        for link in links {
            if link.kind == AppImageLinkKind::DesktopEntry {
                if let Some(parent) = link.path.parent() {
                    dirs.insert(parent.to_path_buf());
                }
            }
        }
        if let Some(tool) = find_in_path("update-desktop-database") {
            for dir in &dirs {
                run_quiet(&tool, &[std::ffi::OsStr::new("-q"), dir.as_os_str()]);
            }
        }
        for name in ["kbuildsycoca6", "kbuildsycoca5", "kbuildsycoca"] {
            if let Some(tool) = find_in_path(name) {
                run_quiet(&tool, &[std::ffi::OsStr::new("--noincremental")]);
                break;
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = links;
    }
}

#[cfg(target_os = "linux")]
fn run_quiet(command: &Path, args: &[&std::ffi::OsStr]) {
    use std::process::Stdio;
    let Ok(mut child) = std::process::Command::new(command)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(unix)]
fn update_symlink(link: &Path, new_path: &Path) -> Result<(), String> {
    use std::os::unix::fs::symlink;
    let original = fs::read_link(link).map_err(|e| format!("Couldn't read link {}: {e}", link.display()))?;
    let target = if original.is_absolute() {
        new_path.to_path_buf()
    } else {
        let parent = link.parent().ok_or_else(|| format!("Couldn't find the folder holding {}", link.display()))?;
        relative_path(parent, new_path)
    };
    let parent = link.parent().ok_or_else(|| format!("Couldn't find the folder holding {}", link.display()))?;
    let name = link.file_name().and_then(|name| name.to_str()).unwrap_or("etchray");
    let temp = parent.join(format!(".{name}.etchray-update-{}.link", std::process::id()));
    let _ = fs::remove_file(&temp);
    symlink(&target, &temp).map_err(|e| format!("Couldn't update link {}: {e}", link.display()))?;
    if let Err(e) = fs::rename(&temp, link) {
        let _ = fs::remove_file(&temp);
        return Err(format!("Couldn't update link {}: {e}", link.display()));
    }
    Ok(())
}

#[cfg(not(unix))]
fn update_symlink(link: &Path, _new_path: &Path) -> Result<(), String> {
    Err(format!("Couldn't update link {} on this platform.", link.display()))
}

#[cfg(unix)]
fn relative_path(from: &Path, to: &Path) -> PathBuf {
    use std::path::Component;
    let from_parts: Vec<Component<'_>> = from.components().collect();
    let to_parts: Vec<Component<'_>> = to.components().collect();
    let mut common = 0;
    while common < from_parts.len() && common < to_parts.len() && from_parts[common] == to_parts[common] {
        common += 1;
    }
    let mut out = PathBuf::new();
    for _ in common..from_parts.len() {
        out.push("..");
    }
    for part in &to_parts[common..] {
        out.push(part.as_os_str());
    }
    out
}

fn appimage_old_texts(old_path: &Path) -> Vec<String> {
    let mut texts = vec![old_path.to_string_lossy().into_owned()];
    if let Some(raw) = std::env::var_os("APPIMAGE") {
        let raw_text = raw.to_string_lossy().into_owned();
        let canonical = fs::canonicalize(&raw).ok();
        if !raw_text.is_empty() && canonical.as_deref() == Some(old_path) && !texts.contains(&raw_text) {
            texts.push(raw_text);
        }
    }
    texts
}

fn update_desktop_entry(file: &Path, old_path: &Path, new_path: &Path) -> Result<(), String> {
    let mut text = fs::read_to_string(file).map_err(|e| format!("Couldn't read {}: {e}", file.display()))?;
    let new_text = new_path.to_string_lossy();
    for old_text in appimage_old_texts(old_path) {
        if !old_text.is_empty() && text.contains(&old_text) {
            text = text.replace(&old_text, &new_text);
        }
    }
    fs::write(file, text).map_err(|e| format!("Couldn't update {}: {e}", file.display()))
}

/// A temporary directory removed on drop unless [`TempDir::keep`] is called.
struct TempDir {
    path: Option<PathBuf>,
}

impl TempDir {
    fn new(prefix: &str) -> Result<Self, String> {
        let base = std::env::temp_dir();
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        for attempt in 0..100u32 {
            let path = base.join(format!("{prefix}{}-{stamp}-{attempt}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path: Some(path) }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("Couldn't create the update folder {}: {e}", path.display())),
            }
        }
        Err("Couldn't create a temporary folder for the update.".into())
    }

    fn path(&self) -> &Path {
        self.path.as_deref().expect("temporary directory was kept")
    }

    fn keep(mut self) {
        self.path = None;
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("v0.3.2", "0.3.1"));
        assert!(is_newer("0.3.10", "0.3.2"));
        assert!(is_newer("0.4.0", "0.3.9"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("v0.3.1", "0.3.1"));
        assert!(!is_newer("0.3.0", "0.3.1"));
        assert!(!is_newer("0.3.1-beta", "0.3.1"));
    }

    #[test]
    fn releases_are_classified_against_the_running_version() {
        let newer = r#"{"tag_name":"v0.3.2","html_url":"https://github.com/waltersenekal/EtchRay/releases/tag/v0.3.2"}"#;
        let found = check_json(newer, "0.3.1").expect("release");
        let UpdateCheck::Newer(found) = found else { panic!("expected newer") };
        assert_eq!(found.version, "0.3.2");
        assert_eq!(found.page, "https://github.com/waltersenekal/EtchRay/releases/tag/v0.3.2");
        let same = r#"{"tag_name":"v0.3.1","html_url":"https://github.com/waltersenekal/EtchRay/releases/tag/v0.3.1"}"#;
        assert_eq!(check_json(same, "0.3.1"), Some(UpdateCheck::UpToDate { latest: "0.3.1".into() }));
        assert_eq!(check_json(same, "1.0.30"), Some(UpdateCheck::Ahead { latest: "0.3.1".into() }));
    }

    #[test]
    fn release_assets_are_parsed_and_only_https_is_kept() {
        let json = r#"{
            "tag_name":"v0.4.0",
            "html_url":"https://github.com/waltersenekal/EtchRay/releases/tag/v0.4.0",
            "assets":[
                {"name":"EtchRay-0.4.0-linux-x86_64.AppImage","browser_download_url":"https://github.com/x/y.AppImage"},
                {"name":"SHA256SUMS.txt","browser_download_url":"http://insecure.example/SHA256SUMS.txt"}
            ]
        }"#;
        let UpdateCheck::Newer(found) = check_json(json, "0.3.5").expect("release") else { panic!("expected newer") };
        assert_eq!(found.assets, vec![ReleaseAsset { name: "EtchRay-0.4.0-linux-x86_64.AppImage".into(), url: "https://github.com/x/y.AppImage".into() }]);
        assert!(found.asset("SHA256SUMS.txt").is_none());
    }

    #[test]
    fn checksums_are_parsed_by_file_name() {
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let text = format!("0000000000000000000000000000000000000000000000000000000000000000  other.zip\n{hash} *EtchRay-0.4.0-windows-x86_64.zip\n");
        assert_eq!(checksum_for(&text, "EtchRay-0.4.0-windows-x86_64.zip").as_deref(), Some(hash));
        assert_eq!(checksum_for(&text, "missing.zip"), None);
    }

    #[test]
    fn sha256_matches_the_standard_vector() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn install_methods_choose_the_matching_release_asset() {
        let appimage = InstallMethod::LinuxAppImage { appimage: PathBuf::from("/home/me/EtchRay.AppImage") };
        assert_eq!(appimage.asset_name("0.4.0").as_deref(), Some("EtchRay-0.4.0-linux-x86_64.AppImage"));
        let deb = InstallMethod::LinuxDeb { exe: PathBuf::from("/usr/bin/etchray") };
        assert_eq!(deb.asset_name("0.4.0").as_deref(), Some("EtchRay-0.4.0-linux-x86_64.deb"));
        let portable = InstallMethod::LinuxPortable { exe: PathBuf::from("/opt/etchray/etchray") };
        assert_eq!(portable.asset_name("0.4.0").as_deref(), Some("EtchRay-0.4.0-linux-x86_64.tar.gz"));
        let windows = InstallMethod::WindowsPortable { exe: PathBuf::from("C:/EtchRay/etchray.exe") };
        assert_eq!(windows.asset_name("0.4.0").as_deref(), Some("EtchRay-0.4.0-windows-x86_64.zip"));
        let installer = InstallMethod::WindowsInstaller {
            exe: PathBuf::from("C:/Users/me/AppData/Local/Programs/EtchRay/etchray.exe"),
            install_dir: PathBuf::from("C:/Users/me/AppData/Local/Programs/EtchRay"),
            all_users: false,
        };
        assert_eq!(installer.asset_name("0.4.0").as_deref(), Some("EtchRay-0.4.0-windows-x86_64-setup.exe"));
        assert!(installer.auto_update_supported());
        let source = InstallMethod::SourceBuild { exe: PathBuf::from("/src/target/release/etchray") };
        assert_eq!(source.asset_name("0.4.0"), None);
        assert!(!source.auto_update_supported());
        assert!(!source.unsupported_reason().is_empty());
        let flatpak = InstallMethod::Flatpak { exe: PathBuf::from("/app/bin/etchray") };
        assert_eq!(flatpak.label(), "Flatpak");
        assert_eq!(flatpak.asset_name("0.4.0"), None);
        assert!(!flatpak.auto_update_supported());
        assert!(flatpak.unsupported_reason().contains("Flatpak"));
    }

    #[test]
    fn source_build_paths_are_not_overwritten() {
        assert!(is_cargo_build_output(Path::new("/home/me/EtchRay/target/release/etchray")));
        assert!(is_cargo_build_output(Path::new("/home/me/EtchRay/target/debug/etchray")));
        assert!(!is_cargo_build_output(Path::new("/home/me/Apps/EtchRay/etchray")));
        assert!(is_source_build(Path::new("/home/me/EtchRay/target/release/etchray")));
    }

    #[cfg(unix)]
    #[test]
    fn portable_update_replaces_the_executable_and_keeps_it_executable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("etchray-update-test-").expect("temp dir");
        let target = dir.path().join("etchray");
        let downloaded = dir.path().join(".etchray.tmp");
        fs::write(&target, b"old").expect("old exe");
        fs::write(&downloaded, b"new").expect("new exe");
        make_executable_and_rename(&downloaded, &target).expect("replace");
        assert_eq!(fs::read(&target).expect("read exe"), b"new");
        assert_eq!(fs::metadata(&target).expect("metadata").permissions().mode() & 0o777, 0o755);
        assert!(!downloaded.exists());
    }

    #[cfg(unix)]
    #[test]
    fn staged_update_swaps_files_and_starts_the_new_copy() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("etchray-update-test-").expect("temp dir");
        let install = dir.path().join("app");
        let staging = dir.path().join("staging");
        fs::create_dir(&install).expect("app dir");
        fs::create_dir(&staging).expect("staging dir");
        let target = install.join("etchray");
        fs::write(&target, b"old").expect("old exe");
        let staged_exe = staging.join("etchray.exe");
        let marker = dir.path().join("started");
        fs::write(&staged_exe, format!("#!/bin/sh\necho started > '{}'\n", marker.display())).expect("staged exe");
        fs::set_permissions(&staged_exe, fs::Permissions::from_mode(0o755)).expect("chmod");
        fs::write(staging.join("README.md"), b"new readme").expect("readme");
        apply_staged_update(&staging, &target).expect("apply");
        assert!(fs::read(&target).expect("target").starts_with(b"#!/bin/sh"));
        assert_eq!(fs::read(install.join("README.md")).expect("readme"), b"new readme");
        assert!(!install.join("etchray.old").exists());
        for _ in 0..100 {
            if marker.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(marker.exists(), "the updated executable was not started");
    }

    #[cfg(unix)]
    #[test]
    fn appimage_update_keeps_versioned_name_and_retargets_links() {
        use std::os::unix::fs::symlink;
        let dir = TempDir::new("etchray-update-test-").expect("temp dir");
        let old = dir.path().join("EtchRay-0.3.0-linux-x86_64.AppImage");
        let new = dir.path().join("EtchRay-0.3.5-linux-x86_64.AppImage");
        fs::write(&old, b"old").expect("old appimage");
        fs::write(&new, b"new").expect("new appimage");
        let link = dir.path().join("etchray");
        symlink("EtchRay-0.3.0-linux-x86_64.AppImage", &link).expect("symlink");
        let desktop = dir.path().join("etchray.desktop");
        fs::write(&desktop, format!("[Desktop Entry]\nExec=\"{}\" %F\n", old.display())).expect("desktop file");
        let links = find_appimage_links(&old);
        assert!(links.iter().any(|entry| entry.path == link && entry.kind == AppImageLinkKind::Symlink));
        assert!(links.iter().any(|entry| entry.path == desktop && entry.kind == AppImageLinkKind::DesktopEntry));
        apply_appimage_changes(&old, &new, &links, true, true).expect("apply");
        assert!(!old.exists());
        assert_eq!(fs::read_link(&link).expect("link target"), PathBuf::from("EtchRay-0.3.5-linux-x86_64.AppImage"));
        assert!(fs::read_to_string(&desktop).expect("desktop").contains(&new.display().to_string()));
    }

    #[test]
    fn windows_zip_extracts_only_release_files() {
        let dir = TempDir::new("etchray-update-test-").expect("temp dir");
        let archive_path = dir.path().join("update.zip");
        {
            let file = File::create(&archive_path).expect("zip file");
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            zip.start_file("EtchRay-0.4.0-windows-x86_64/etchray.exe", options).expect("add exe");
            zip.write_all(b"new exe").expect("write exe");
            zip.start_file("EtchRay-0.4.0-windows-x86_64/README.md", options).expect("add readme");
            zip.write_all(b"readme").expect("write readme");
            zip.start_file("../outside.txt", options).expect("add outside");
            zip.write_all(b"must not be written").expect("write outside");
            zip.finish().expect("finish zip");
        }
        let out = dir.path().join("out");
        fs::create_dir(&out).expect("out dir");
        extract_windows_zip(&archive_path, &out).expect("extract");
        assert_eq!(fs::read(out.join("etchray.exe")).expect("exe"), b"new exe");
        assert_eq!(fs::read(out.join("README.md")).expect("readme"), b"readme");
        assert!(!out.join("outside.txt").exists());
        assert!(!dir.path().join("outside.txt").exists());
    }
}
