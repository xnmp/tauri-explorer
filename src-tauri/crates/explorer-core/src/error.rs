//! Pure error type for `explorer-core` (zero Tauri/UI dependencies).

use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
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

    #[error("{0}")]
    Other(String),
}

impl From<std::io::Error> for CoreError {
    fn from(error: std::io::Error) -> Self {
        use std::io::ErrorKind;
        match error.kind() {
            ErrorKind::NotFound => Self::NotFound(error.to_string()),
            ErrorKind::PermissionDenied => Self::PermissionDenied(error.to_string()),
            ErrorKind::AlreadyExists => Self::AlreadyExists(error.to_string()),
            _ => Self::Io(error),
        }
    }
}
