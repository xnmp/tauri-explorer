//! Canonical native-path ↔ wire-string conversion (ADR 0031, #1592).
//!
//! The pure implementation lives in `explorer_core::wire_path` so both
//! `explorer-core` and `explorer-tauri` share one bijective path identity.

use crate::error::AppError;
use std::borrow::Cow;
use std::ffi::OsStr;
use std::path::Path;

pub use explorer_core::wire_path::{
    encode, encode_bytes, encode_path, file_name, has_escape, join, lossy, parent, ToWire,
    UNSUPPORTED_ENCODING,
};

pub fn decode_bytes(wire: &str) -> Result<Cow<'_, [u8]>, AppError> {
    explorer_core::wire_path::decode_bytes(wire).map_err(AppError::from)
}

pub fn decode_name(wire: &str) -> Result<Cow<'_, OsStr>, AppError> {
    explorer_core::wire_path::decode_name(wire).map_err(AppError::from)
}

pub fn decode(wire: &str) -> Result<Cow<'_, Path>, AppError> {
    explorer_core::wire_path::decode(wire).map_err(AppError::from)
}

pub fn native_text(wire: &str) -> Result<Cow<'_, str>, AppError> {
    explorer_core::wire_path::native_text(wire).map_err(AppError::from)
}

/// `path` for a consumer that takes text and opens it itself (a command
/// argument, a plugin's JSON): refused when it is not text, never altered.
pub fn text_path(path: &Path) -> Result<&str, AppError> {
    path.to_str()
        .ok_or_else(|| AppError::InvalidPath(UNSUPPORTED_ENCODING.into()))
}

#[cfg(test)]
#[path = "../test_support/wire_path_test.rs"]
mod tests;
