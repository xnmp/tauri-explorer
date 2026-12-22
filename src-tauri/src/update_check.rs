//! Update check (#185) and signed self-update (#1679).
//!
//! `prepare_update` runs on demand from the frontend (which throttles it to
//! once per day). When the user allows automatic updates and this install can
//! replace itself (`eligibility`), the signed updater manifest is checked and
//! the update downloaded in the background (`self_update`); the frontend then
//! offers a restart. Otherwise, or if that path fails, a single GET of the
//! update channel's manifest powers the notify-only notice.
//!
//! The update-channel policy (eligibility, release order, the notice and its
//! manifest fetch) lives in `explorer_platform::update_check` (#2040). The
//! signed self-update, the install facts read from Tauri's bundle metadata and
//! the two commands stay here.

mod self_update;

pub use self_update::SelfUpdateJob;

use crate::error::AppError;
use explorer_platform::update_check as platform;
pub(crate) use platform::is_github_url;
// `self_update` reads these as `super::…`.
#[cfg(target_os = "linux")]
use platform::restart_fds;
use platform::{eligibility, release_order, system_updater, UpdateOffer, RELEASE_TAG_URL};
use self_update::Prepared;
use tauri::{AppHandle, State};

/// Find a newer release. With `auto_install` and a self-updatable install,
/// download and verify it so the frontend can offer a restart; otherwise (or
/// if the signed path fails) report it as a notice.
#[tauri::command]
pub async fn prepare_update(
    app: AppHandle,
    job: State<'_, SelfUpdateJob>,
    auto_install: bool,
) -> Result<Option<UpdateOffer>, AppError> {
    let (eligibility, system_updater) = tokio::task::spawn_blocking(|| {
        let facts = self_update::gather_install_facts();
        (
            eligibility::classify(&facts),
            system_updater::detect(&facts),
        )
    })
    .await
    .map_err(|e| AppError::Other(format!("Task join error: {}", e)))?;
    if auto_install {
        match eligibility {
            eligibility::Eligibility::SelfUpdate => match job.prepare(&app).await {
                Ok(Prepared::Ready { version }) => {
                    return Ok(Some(UpdateOffer {
                        url: format!("{RELEASE_TAG_URL}{version}"),
                        version,
                        ready: true,
                        system_updater: None,
                    }));
                }
                Ok(Prepared::UpToDate) => return Ok(None),
                // A release without updater artifacts, a network failure, or
                // a bad signature: still tell the user a release exists.
                Err(e) => log::warn!("Update(self-update-unavailable): {e}"),
            },
            eligibility::Eligibility::NotifyOnly(reason) => {
                log::info!("Update(notify-only): {reason:?}");
            }
        }
    }
    let notice = platform::latest_release_notice(env!("CARGO_PKG_VERSION")).await?;
    Ok(notice.map(|offer| UpdateOffer {
        system_updater,
        ..offer
    }))
}

/// Apply the update `prepare_update` downloaded, then relaunch. On Windows
/// the installer takes over and this never returns.
#[tauri::command]
pub async fn install_update(app: AppHandle, job: State<'_, SelfUpdateJob>) -> Result<(), AppError> {
    job.install(&app).await
}

#[cfg(test)]
mod tests {
    use super::platform::CHANNEL_MANIFEST_URL;

    #[test]
    fn channel_url_is_the_updater_endpoint() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(
            config["plugins"]["updater"]["endpoints"],
            serde_json::json!([CHANNEL_MANIFEST_URL])
        );
    }
}
