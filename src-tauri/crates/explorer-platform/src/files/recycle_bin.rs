//! Opens the operating system's Recycle Bin view (#660, #672, #757): Linux
//! asks FileManager1 for `trash:///` and, only when the service is definitely
//! unavailable, launches a registered graphical file manager on the absolute
//! Freedesktop `Trash/files` directory; Windows and macOS spawn their native
//! shell launcher. Moved from the app's `system.rs` (#2112) so any shell can
//! call it; the app's `open_recycle_bin` command forwards here.

use std::ffi::OsString;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::path::PathBuf;

use crate::error::AppError;

/// Reap a launcher child asynchronously so opening a native surface does not
/// accumulate zombies on Unix.
#[cfg(not(target_os = "linux"))]
fn reap_in_background(child: std::process::Child) {
    std::thread::spawn(move || {
        let mut child = child;
        let child_id = child.id();
        match child.wait() {
            Ok(status) if status.success() => {
                log::debug!("Recycle Bin launcher process {child_id} exited successfully");
            }
            Ok(status) => {
                log::warn!("Recycle Bin launcher process {child_id} exited with {status}");
            }
            Err(error) => {
                log::warn!("Failed to reap Recycle Bin launcher process {child_id}: {error}");
            }
        }
    });
}

/// Immutable, platform-specific command specification for the native recycle
/// bin surface. Keeping this separate from spawning makes the platform
/// contract testable without launching the host desktop during tests.
#[cfg(not(target_os = "linux"))]
#[derive(Debug, PartialEq, Eq)]
pub struct RecycleBinLauncher {
    pub program: &'static str,
    pub arguments: Vec<OsString>,
}

#[cfg(not(target_os = "linux"))]
fn recycle_bin_launcher() -> RecycleBinLauncher {
    #[cfg(target_os = "windows")]
    {
        RecycleBinLauncher {
            program: "explorer.exe",
            arguments: vec![OsString::from("shell:RecycleBinFolder")],
        }
    }

    #[cfg(target_os = "macos")]
    {
        RecycleBinLauncher {
            program: "open",
            arguments: vec![dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("/"))
                .join(".Trash")
                .into_os_string()],
        }
    }
}

#[cfg(target_os = "linux")]
fn linux_trash_files_directory_from(
    xdg_data_home: Option<OsString>,
    home_directory: Option<PathBuf>,
) -> Result<PathBuf, AppError> {
    if let Some(xdg_data_home) = xdg_data_home {
        let xdg_data_home = PathBuf::from(xdg_data_home);
        if xdg_data_home.is_absolute() && !xdg_data_home.as_os_str().is_empty() {
            return Ok(xdg_data_home.join("Trash/files"));
        }
    }

    home_directory
        .filter(|home| home.is_absolute())
        .map(|home| home.join(".local/share/Trash/files"))
        .ok_or_else(|| {
            AppError::Other("Cannot locate the user's Freedesktop Trash directory".to_string())
        })
}

#[cfg(target_os = "linux")]
fn linux_trash_files_directory() -> Result<PathBuf, AppError> {
    linux_trash_files_directory_from(std::env::var_os("XDG_DATA_HOME"), dirs::home_dir())
}

#[cfg(target_os = "linux")]
#[derive(Debug)]
enum FileManager1Failure {
    Unavailable(String),
    Uncertain(String),
}

#[cfg(target_os = "linux")]
fn file_manager1_service_unavailable(error: &zbus::Error) -> bool {
    let name = match error {
        zbus::Error::MethodError(name, _, _) => name.as_str(),
        zbus::Error::FDO(error) => {
            return matches!(
                error.as_ref(),
                zbus::fdo::Error::ServiceUnknown(_)
                    | zbus::fdo::Error::UnknownMethod(_)
                    | zbus::fdo::Error::UnknownObject(_)
                    | zbus::fdo::Error::UnknownInterface(_)
            );
        }
        _ => return false,
    };
    matches!(
        name,
        "org.freedesktop.DBus.Error.ServiceUnknown"
            | "org.freedesktop.DBus.Error.UnknownMethod"
            | "org.freedesktop.DBus.Error.UnknownObject"
            | "org.freedesktop.DBus.Error.UnknownInterface"
    )
}

/// FileManager1 addresses a file manager directly and can open its native
/// Trash view. Generic URI or directory MIME dispatch can select a terminal.
#[cfg(target_os = "linux")]
async fn show_linux_trash_with_file_manager1() -> Result<(), FileManager1Failure> {
    use std::time::Duration;

    let connection = tokio::time::timeout(Duration::from_secs(2), zbus::Connection::session())
        .await
        .map_err(|_| FileManager1Failure::Unavailable("Session bus connection timed out".into()))?
        .map_err(|error| FileManager1Failure::Unavailable(error.to_string()))?;

    let folders = vec!["trash:///"];
    let body = (folders, "");
    let call = connection.call_method(
        Some("org.freedesktop.FileManager1"),
        "/org/freedesktop/FileManager1",
        Some("org.freedesktop.FileManager1"),
        "ShowFolders",
        &body,
    );
    match tokio::time::timeout(Duration::from_secs(5), call).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(error)) if file_manager1_service_unavailable(&error) => {
            Err(FileManager1Failure::Unavailable(error.to_string()))
        }
        Ok(Err(error)) => Err(FileManager1Failure::Uncertain(error.to_string())),
        Err(_) => Err(FileManager1Failure::Uncertain(
            "File manager activation timed out; the window may still open".into(),
        )),
    }
}

#[cfg(target_os = "linux")]
fn is_graphical_file_manager(categories: Option<&str>, terminal: bool) -> bool {
    !terminal
        && categories.is_some_and(|categories| {
            categories
                .split(';')
                .any(|category| category == "FileManager")
        })
}

/// Launch only a desktop entry explicitly categorized as a graphical file
/// manager. Never fall back to generic xdg-open: it can select Kitty or Yazi.
#[cfg(target_os = "linux")]
fn launch_linux_trash_with_graphical_handler(directory: &std::path::Path) -> Result<(), AppError> {
    use gio::prelude::*;
    use std::collections::HashSet;

    let uri = url::Url::from_file_path(directory)
        .map_err(|_| AppError::Other("Trash path is not an absolute file URL".into()))?;
    let applications = gio::AppInfo::default_for_type("inode/directory", false)
        .into_iter()
        .chain(gio::AppInfo::recommended_for_type("inode/directory"))
        .chain(gio::AppInfo::all_for_type("inode/directory"));
    // The file manager must not inherit renderer variables the app set for
    // itself (#1079).
    let context = gio::AppLaunchContext::new();
    for name in crate::child_env::scrub_names() {
        context.unsetenv(name);
    }
    let mut seen = HashSet::new();
    let mut failures = Vec::new();
    for application in applications {
        let Some(id) = application.id() else {
            continue;
        };
        if !seen.insert(id.to_string())
            || !(application.supports_uris() || application.supports_files())
        {
            continue;
        }
        let Ok(desktop) = application.clone().downcast::<gio_unix::DesktopAppInfo>() else {
            continue;
        };
        if desktop.is_hidden()
            || !is_graphical_file_manager(
                desktop.categories().as_deref(),
                desktop.boolean("Terminal"),
            )
        {
            continue;
        }
        let result = if application.supports_uris() {
            application.launch_uris(&[uri.as_str()], Some(&context))
        } else {
            application.launch(&[gio::File::for_path(directory)], Some(&context))
        };
        match result {
            Ok(()) => {
                log::info!("Recycle Bin: opened with graphical file manager {id}");
                return Ok(());
            }
            Err(error) => failures.push(format!("{id}: {error}")),
        }
    }
    Err(AppError::Other(format!(
        "No graphical file manager could open Recycle Bin{}",
        if failures.is_empty() {
            String::new()
        } else {
            format!(": {}", failures.join("; "))
        }
    )))
}

/// Linux's two ways in, with the launchers injected so the choice between
/// them is testable without a session bus or a desktop: FileManager1's
/// answer decides. Only a definite "service unavailable" falls back to the
/// graphical handler on `directory`; an uncertain answer is an error, never
/// a second launch (it may have opened).
#[cfg(target_os = "linux")]
async fn open_linux_trash(
    directory: PathBuf,
    file_manager1: impl std::future::Future<Output = Result<(), FileManager1Failure>>,
    graphical_handler: impl FnOnce(&std::path::Path) -> Result<(), AppError> + Send + 'static,
) -> Result<(), AppError> {
    match file_manager1.await {
        Ok(()) => Ok(()),
        Err(FileManager1Failure::Unavailable(reason)) => {
            log::warn!(
                "Recycle Bin: FileManager1 unavailable ({reason}); trying graphical handler"
            );
            super::run_blocking(move || graphical_handler(&directory)).await
        }
        Err(FileManager1Failure::Uncertain(reason)) => Err(AppError::Other(format!(
            "Could not confirm whether Recycle Bin opened: {reason}"
        ))),
    }
}

/// Open the operating system's recycle-bin UI rather than treating the bin as
/// an ordinary directory. Windows exposes it as a shell namespace, while
/// Linux and macOS provide a desktop-visible trash location. Blocking work
/// runs on the platform executor.
pub async fn open_recycle_bin() -> Result<(), AppError> {
    #[cfg(target_os = "linux")]
    {
        open_linux_trash(
            linux_trash_files_directory()?,
            show_linux_trash_with_file_manager1(),
            launch_linux_trash_with_graphical_handler,
        )
        .await
    }

    #[cfg(not(target_os = "linux"))]
    {
        super::run_blocking(|| {
            let launcher = recycle_bin_launcher();
            log::info!(
                "Recycle Bin: launching native surface via {} {:?}",
                launcher.program,
                launcher.arguments
            );
            let mut command = std::process::Command::new(launcher.program);
            command.args(&launcher.arguments);
            crate::child_env::scrub_command(&mut command);
            match command.spawn() {
                Ok(child) => {
                    let child_id = child.id();
                    log::info!("Recycle Bin: native surface launch started as process {child_id}");
                    reap_in_background(child);
                    Ok(())
                }
                Err(error) => {
                    log::error!(
                        "Recycle Bin: failed to launch {} {:?}: {error}",
                        launcher.program,
                        launcher.arguments
                    );
                    Err(AppError::Io(error))
                }
            }
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn recycle_bin_launcher_uses_the_freedesktop_deleted_files_directory() {
        let directory = super::linux_trash_files_directory().unwrap();
        assert!(directory.is_absolute());
        assert!(directory.ends_with("Trash/files"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn recycle_bin_launcher_uses_the_windows_shell_namespace() {
        let launcher = super::recycle_bin_launcher();

        assert_eq!(launcher.program, "explorer.exe");
        assert_eq!(
            launcher.arguments,
            vec![std::ffi::OsString::from("shell:RecycleBinFolder")]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn recycle_bin_launcher_uses_the_macos_trash_directory() {
        let launcher = super::recycle_bin_launcher();

        assert_eq!(launcher.program, "open");
        assert_eq!(
            launcher.arguments,
            vec![dirs::home_dir()
                .unwrap_or_else(|| std::path::PathBuf::from("/"))
                .join(".Trash")
                .into_os_string()]
        );
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_opener {
    use super::*;
    use std::sync::{Arc, Mutex};

    type Launches = Arc<Mutex<Vec<PathBuf>>>;

    fn launcher(
        launches: &Launches,
        answer: Result<(), String>,
    ) -> impl FnOnce(&std::path::Path) -> Result<(), AppError> + Send + 'static {
        let launches = launches.clone();
        move |dir| {
            launches.lock().unwrap().push(dir.to_path_buf());
            answer.map_err(AppError::Other)
        }
    }

    /// #660: FileManager1 answering means the graphical handler is never
    /// started (a second window would open beside the first).
    #[tokio::test]
    async fn file_manager1_opening_the_trash_launches_no_handler() {
        let launches = Launches::default();
        let result = open_linux_trash(
            PathBuf::from("/data/Trash/files"),
            async { Ok(()) },
            launcher(&launches, Ok(())),
        )
        .await;
        assert!(result.is_ok());
        assert!(launches.lock().unwrap().is_empty());
    }

    /// #757: a definitely-absent FileManager1 falls back to the graphical
    /// handler on the absolute Trash/files directory, and its failure is
    /// reported. A Trash that was never created (nothing trashed yet, so no
    /// directory) is still launched on, from the XDG data home alone.
    #[tokio::test]
    async fn an_unavailable_file_manager1_falls_back_to_the_graphical_handler() {
        let data = tempfile::tempdir().unwrap();
        let directory = linux_trash_files_directory_from(Some(data.path().into()), None).unwrap();
        assert!(!directory.exists(), "an empty, never-created Trash");
        let launches = Launches::default();
        let result = open_linux_trash(
            directory.clone(),
            async { Err(FileManager1Failure::Unavailable("no service".into())) },
            launcher(&launches, Ok(())),
        )
        .await;
        assert!(result.is_ok());
        assert_eq!(
            launches.lock().unwrap().as_slice(),
            std::slice::from_ref(&directory)
        );

        let launches = Launches::default();
        let failed = open_linux_trash(
            directory,
            async { Err(FileManager1Failure::Unavailable("no service".into())) },
            launcher(&launches, Err("No graphical file manager".into())),
        )
        .await;
        assert!(failed
            .unwrap_err()
            .to_string()
            .contains("No graphical file manager"));
    }

    /// An uncertain FileManager1 answer (timeout) may have opened a window:
    /// the opener reports it and launches nothing else.
    #[tokio::test]
    async fn an_uncertain_file_manager1_answer_never_falls_back() {
        let launches = Launches::default();
        let result = open_linux_trash(
            PathBuf::from("/data/Trash/files"),
            async { Err(FileManager1Failure::Uncertain("timed out".into())) },
            launcher(&launches, Ok(())),
        )
        .await;
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Could not confirm whether Recycle Bin opened: timed out"));
        assert!(launches.lock().unwrap().is_empty());
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../test_support/issue_660_recycle_bin.rs"]
mod issue_660_recycle_bin;

#[cfg(all(test, target_os = "linux"))]
#[path = "../../test_support/issue_660_primary_launcher.rs"]
mod issue_660_primary_launcher;
