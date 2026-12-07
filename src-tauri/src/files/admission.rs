//! The one admission seam for file mutations: admit, bind, execute, retire.
//! Linux admits through the recovery coordinator; other hosts have none yet
//! (#772) and execute unadmitted. The fork, the `Admit` implementation and
//! `admitted_execute` are the platform's (#2043); the app resolves a window's
//! runtime here.
use crate::error::AppError;

#[cfg(all(test, target_os = "linux"))]
pub(crate) use explorer_platform::files::admission::admitted_execute;
pub(crate) use explorer_platform::files::admission::{changed, Runtime};

/// The application's runtime, managed once its storage path is known.
pub(crate) fn runtime(window: &tauri::Window) -> Result<Runtime, AppError> {
    #[cfg(target_os = "linux")]
    {
        use tauri::Manager;
        window
            .try_state::<Runtime>()
            .map(|runtime| runtime.inner().clone())
            .ok_or_else(|| AppError::Other("File recovery storage is unavailable".into()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;
        Ok(Runtime)
    }
}
