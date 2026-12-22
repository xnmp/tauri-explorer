//! Update-channel policy (#185, #1679), shared by every shell (#2040).
//!
//! Which installs may replace themselves (`eligibility`), release order across
//! the 1.28 → 0.28 version reset (`release_order`), descriptor hygiene before
//! an update relaunch (`restart_fds`) and the notify-only notice. The Tauri
//! app keeps the signed self-update (`tauri-plugin-updater`), the install
//! facts it reads from Tauri's bundle metadata, and its two commands in
//! `src-tauri/src/update_check.rs`.
//!
//! Both paths read the `update-channel` release's `latest-alpha.json`, never
//! `releases/latest`: there every release serves the v1.28.2 bridge's
//! `latest.json`, so 1.x installs, which compare plain versions, still find
//! the bridge release after the reset to the 0.28 alpha line (#1783, #1972).

pub mod eligibility;
pub mod release_order;
#[cfg(target_os = "linux")]
pub mod restart_fds;
pub mod system_updater;

use crate::error::AppError;
use release_order::is_newer;
use serde::{Deserialize, Serialize};
use system_updater::SystemUpdater;

/// The newest release's signed updater manifest; also
/// `plugins.updater.endpoints` in tauri.conf.json.
pub const CHANNEL_MANIFEST_URL: &str =
    "https://github.com/xnmp/tauri-explorer/releases/download/update-channel/latest-alpha.json";
pub const RELEASE_TAG_URL: &str = "https://github.com/xnmp/tauri-explorer/releases/tag/v";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOffer {
    /// Latest version, without the leading `v`.
    pub version: String,
    /// Release page to open in the browser.
    pub url: String,
    /// Downloaded and verified: `install_update` applies it on restart.
    /// False means notify-only (view the release page).
    pub ready: bool,
    /// What installs the release instead, when that is known (#2001).
    pub system_updater: Option<SystemUpdater>,
}

/// The signed updater manifest (`latest-alpha.json`, Tauri's static format).
/// The notice reads only `version`; `self_update` reads the platform entries.
#[derive(Debug, Clone, Deserialize)]
pub struct ChannelManifest {
    pub version: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub platforms: std::collections::HashMap<String, PlatformEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlatformEntry {
    pub url: String,
    /// Base64 of the minisign signature file.
    pub signature: String,
}

/// The notice for the channel's `version`, if it was released after
/// `current`. The version becomes part of a URL opened in the browser, so
/// anything but a plain SemVer string is rejected.
fn channel_notice(version: &str, current: &str) -> Result<Option<UpdateOffer>, AppError> {
    let version = version.trim_start_matches('v');
    if !is_plain_version(version) {
        return Err(AppError::Other(format!(
            "Update channel reported an invalid version: {version:?}"
        )));
    }
    Ok(is_newer(version, current).then(|| UpdateOffer {
        version: version.to_string(),
        url: format!("{RELEASE_TAG_URL}{version}"),
        ready: false,
        system_updater: None,
    }))
}

/// A plain SemVer-shaped string: safe in a URL or a file name.
pub fn is_plain_version(version: &str) -> bool {
    !version.is_empty()
        && version.starts_with(|c: char| c.is_ascii_digit())
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
}

/// True only for URLs on github.com itself (the release page we may open in
/// the user's browser). Also used by crash_report's "Report on GitHub" flow.
pub fn is_github_url(url: &str) -> bool {
    url.starts_with("https://github.com/")
}

/// The notify-only path: the update channel's release, if newer than
/// `current_version` (the shell's own `CARGO_PKG_VERSION`).
pub async fn latest_release_notice(
    current_version: &'static str,
) -> Result<Option<UpdateOffer>, AppError> {
    crate::executor::spawn_blocking(move || {
        let manifest =
            fetch_manifest(&crate::http_timeouts::bounded_agent(), CHANNEL_MANIFEST_URL)?;
        channel_notice(&manifest.version, current_version)
    })
    .await
    .map_err(|e| AppError::Other(format!("Task join error: {}", e)))?
}

pub(crate) fn fetch_manifest(agent: &ureq::Agent, url: &str) -> Result<ChannelManifest, AppError> {
    agent
        .get(url)
        .header("User-Agent", "tauri-explorer-update-check")
        .call()
        .map_err(|e| AppError::Other(format!("Update check failed: {}", e)))?
        .body_mut()
        .read_json()
        .map_err(|e| AppError::Other(format!("Update check parse failed: {}", e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalled_manifest_server_fails_within_the_timeout() {
        let server = crate::http_timeouts::test_support::stalled_server();
        let agent = crate::http_timeouts::bounded_agent_with(
            std::time::Duration::from_millis(500),
            std::time::Duration::from_millis(800),
        );
        let started = std::time::Instant::now();
        let result = fetch_manifest(&agent, &format!("http://{}/m.json", server.addr));
        assert!(result.is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn channel_notice_offers_only_a_later_release() {
        let offer = channel_notice("0.28.0", "1.28.2").unwrap().unwrap();
        assert_eq!(offer.version, "0.28.0");
        assert_eq!(
            offer.url,
            "https://github.com/xnmp/tauri-explorer/releases/tag/v0.28.0"
        );
        assert!(!offer.ready);
        assert!(channel_notice("1.28.2", "1.28.2").unwrap().is_none());
        assert!(channel_notice("1.28.2", "0.28.0").unwrap().is_none());
        assert!(channel_notice("v0.28.1", "0.28.0").unwrap().is_some());
    }

    #[test]
    fn channel_notice_rejects_versions_unsafe_in_a_url() {
        for bad in [
            "",
            "v",
            "../../evil",
            "1.0.0/../x",
            "1.0.0?x=1",
            "1.0 0",
            "latest",
        ] {
            assert!(channel_notice(bad, "0.0.1").is_err(), "{bad:?}");
        }
    }

    #[test]
    fn release_url_pinned_to_github() {
        assert!(is_github_url(
            "https://github.com/xnmp/tauri-explorer/releases/tag/v1.0.1"
        ));
        assert!(!is_github_url("https://evil.example/phish"));
        assert!(!is_github_url("http://github.com/xnmp/tauri-explorer"));
        assert!(!is_github_url("https://github.com.evil.example/x"));
    }
}
