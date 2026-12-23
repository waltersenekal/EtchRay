//! Startup check for a newer EtchRay release on GitHub.

use crate::build_info;
use std::time::Duration;

/// The latest release page; also opens the newest published builds.
pub const RELEASES_URL: &str = "https://github.com/waltersenekal/EtchRay/releases/latest";
const LATEST_API: &str = "https://api.github.com/repos/waltersenekal/EtchRay/releases/latest";

/// A release found on GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestRelease {
    /// Version without a leading `v`, e.g. "0.3.2".
    pub version: String,
    /// The release page to open in the browser.
    pub page: String,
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
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if is_newer(tag, current) {
        Some(UpdateCheck::Newer(LatestRelease { version, page }))
    } else if is_newer(current, tag) {
        Some(UpdateCheck::Ahead { latest: version })
    } else {
        Some(UpdateCheck::UpToDate { latest: version })
    }
}

/// Asks GitHub for the latest release and how it relates to this build.
pub fn check_result() -> Result<UpdateCheck, String> {
    let config = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(8))).build();
    let agent = ureq::Agent::new_with_config(config);
    let mut response = agent
        .get(LATEST_API)
        .header("User-Agent", concat!("EtchRay/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!("GitHub answered HTTP {status}"));
    }
    let text = response.body_mut().read_to_string().map_err(|e| e.to_string())?;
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
}
