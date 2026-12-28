//! Unified error type for all Tauri commands.
//! Issue: tauri-kjg8

use serde::Serialize;
use thiserror::Error;

/// Application-wide error type for Tauri commands.
///
/// All `#[tauri::command]` handlers should return `Result<T, AppError>`
/// instead of `Result<T, String>` for consistent error handling.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("Path not found: {0}")]
    NotFound(String),

    #[error("Permission denied: {0}")]
    PermissionDenied(String),

    #[error("Path already exists: {0}")]
    AlreadyExists(String),

    #[error("Invalid path: {0}")]
    InvalidPath(String),

    #[error("IO error: {0}")]
    Io(std::io::Error),

    /// The worker exited without reporting whether its operation committed.
    /// Mutation callers must reconcile potential effects rather than infer
    /// that an ordinary filesystem error left the destination unchanged.
    #[error("Background task failed: {0}")]
    WorkerFailed(String),

    #[error("File operation may have changed files: {0}")]
    MutationUncertain(String),

    /// Moving to trash was refused before any effect because the item's
    /// volume has no usable trash (#1550). The renderer may offer a confirmed
    /// permanent deletion instead; it never happens implicitly.
    #[error("Trash unavailable: {0}")]
    TrashUnavailable(String),

    #[error("{message}")]
    Service { code: String, message: String },

    /// The user stopped the operation. Told apart by this variant, never by
    /// its text: any error can name a path with "cancelled" in it (#2547).
    #[error("{0}")]
    Cancelled(String),

    #[error("{0}")]
    Other(String),
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        use std::io::ErrorKind;
        match e.kind() {
            ErrorKind::NotFound => AppError::NotFound(e.to_string()),
            ErrorKind::PermissionDenied => AppError::PermissionDenied(e.to_string()),
            ErrorKind::AlreadyExists => AppError::AlreadyExists(e.to_string()),
            _ => AppError::Io(e),
        }
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(2))?;
        let kind = match self {
            AppError::NotFound(_) => "not_found",
            AppError::PermissionDenied(_) => "permission_denied",
            AppError::AlreadyExists(_) => "already_exists",
            AppError::InvalidPath(_) => "invalid_path",
            AppError::Io(_) => "io",
            AppError::WorkerFailed(_) => "worker_failed",
            AppError::MutationUncertain(_) => "mutation_uncertain",
            AppError::TrashUnavailable(_) => "trash_unavailable",
            AppError::Service { code, .. } => code.as_str(),
            AppError::Cancelled(_) => "cancelled",
            AppError::Other(_) => "other",
        };
        map.serialize_entry("kind", kind)?;
        map.serialize_entry("message", &self.to_string())?;
        map.end()
    }
}

/// A failed owned process run, classified by whether the program could have
/// executed. Callers that must not replay side effects rely on this split.
#[derive(Debug)]
pub enum ProcessRunError {
    /// Refused or failed before the program was executed: it had no effects.
    NotStarted(AppError),
    /// The program was spawned; whatever it did is unknown.
    Started(AppError),
}

impl ProcessRunError {
    pub fn into_error(self) -> AppError {
        match self {
            Self::NotStarted(cause) | Self::Started(cause) => cause,
        }
    }
}

impl AppError {
    pub fn service_code(&self) -> &str {
        match self {
            Self::Service { code, .. } => code,
            Self::MutationUncertain(_) => "mutation_uncertain",
            Self::NotFound(_) => "not_found",
            Self::PermissionDenied(_) => "permission_denied",
            Self::Io(_) => "storage_unavailable",
            _ => "service_unavailable",
        }
    }
}

impl From<String> for AppError {
    fn from(s: String) -> Self {
        AppError::Other(s)
    }
}

impl From<&str> for AppError {
    fn from(s: &str) -> Self {
        AppError::Other(s.to_string())
    }
}

/// A blocking worker that panicked or was cancelled never reported a result.
impl From<tokio::task::JoinError> for AppError {
    fn from(error: tokio::task::JoinError) -> Self {
        AppError::WorkerFailed(error.to_string())
    }
}

impl From<explorer_core::CoreError> for AppError {
    fn from(e: explorer_core::CoreError) -> Self {
        match e {
            explorer_core::CoreError::NotFound(m) => AppError::NotFound(m),
            explorer_core::CoreError::PermissionDenied(m) => AppError::PermissionDenied(m),
            explorer_core::CoreError::AlreadyExists(m) => AppError::AlreadyExists(m),
            explorer_core::CoreError::InvalidPath(m) => AppError::InvalidPath(m),
            explorer_core::CoreError::Io(err) => AppError::Io(err),
            explorer_core::CoreError::Other(m) => AppError::Other(m),
        }
    }
}
