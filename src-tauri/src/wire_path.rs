//! Canonical native-path ↔ wire-string conversion (ADR 0031, #1592).
//!
//! The pure implementation lives in `explorer_core::wire_path` so both
//! `explorer-core` and `explorer-tauri` share one bijective path identity.

use crate::error::AppError;
use std::borrow::Cow;
use std::ffi::OsStr;
use std::path::Path;

pub(crate) use explorer_core::wire_path::{
    encode, encode_bytes, encode_path, file_name, has_escape, join, lossy, parent, ToWire,
    UNSUPPORTED_ENCODING,
};

pub(crate) fn decode_bytes(wire: &str) -> Result<Cow<'_, [u8]>, AppError> {
    explorer_core::wire_path::decode_bytes(wire).map_err(AppError::from)
}

pub(crate) fn decode_name(wire: &str) -> Result<Cow<'_, OsStr>, AppError> {
    explorer_core::wire_path::decode_name(wire).map_err(AppError::from)
}

pub(crate) fn decode(wire: &str) -> Result<Cow<'_, Path>, AppError> {
    explorer_core::wire_path::decode(wire).map_err(AppError::from)
}

pub(crate) fn native_text(wire: &str) -> Result<Cow<'_, str>, AppError> {
    explorer_core::wire_path::native_text(wire).map_err(AppError::from)
}

pub(crate) fn refuse_escaped(wire: &str) -> Result<&str, AppError> {
    explorer_core::wire_path::refuse_escaped(wire).map_err(AppError::from)
}

#[cfg(test)]
#[path = "../test_support/wire_path_test.rs"]
mod tests;
