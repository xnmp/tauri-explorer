//! Canonical bijective conversion between native OS paths and wire strings (ADR 0031, #1592).
//!
//! Lives in `explorer-core` so both `explorer-core` and any UI shell (`explorer-tauri`,
//! future `explorer-gpui`) share one canonical path identity.

use crate::error::CoreError;
use std::borrow::Cow;
use std::ffi::OsStr;
use std::path::Path;

const FIRST_ESCAPE: u32 = 0xEF80;
const LAST_ESCAPE: u32 = 0xEFFF;
const ESCAPE_BASE: u32 = 0xEF00;

/// User-facing refusal for commands that do not support escaped names yet.
pub const UNSUPPORTED_ENCODING: &str =
    "This action does not support names with invalid text encoding yet";
const NON_CANONICAL: &str = "non-canonical path encoding";

fn is_reserved(c: char) -> bool {
    (FIRST_ESCAPE..=LAST_ESCAPE).contains(&(c as u32))
}

/// Whether `text` contains an escape (or a raw reserved character).
pub fn has_escape(text: &str) -> bool {
    text.as_bytes()
        .windows(2)
        .any(|pair| pair[0] == 0xEE && matches!(pair[1], 0xBE | 0xBF))
}

fn escape(byte: u8) -> char {
    debug_assert!(byte >= 0x80, "ASCII is never escaped");
    char::from_u32(ESCAPE_BASE + u32::from(byte)).expect("reserved block is scalar values")
}

/// Wire form of a native byte string.
pub fn encode_bytes(bytes: &[u8]) -> Cow<'_, str> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        if !has_escape(text) {
            return Cow::Borrowed(text);
        }
    }
    let mut out = String::with_capacity(bytes.len() + 8);
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if is_reserved(c) {
                let mut buffer = [0; 4];
                for &byte in c.encode_utf8(&mut buffer).as_bytes() {
                    out.push(escape(byte));
                }
            } else {
                out.push(c);
            }
        }
        out.extend(chunk.invalid().iter().map(|&byte| escape(byte)));
    }
    Cow::Owned(out)
}

/// The native bytes a wire string names, or `InvalidPath` for non-canonical input.
pub fn decode_bytes(wire: &str) -> Result<Cow<'_, [u8]>, CoreError> {
    if !has_escape(wire) {
        return Ok(Cow::Borrowed(wire.as_bytes()));
    }
    let mut bytes = Vec::with_capacity(wire.len());
    for c in wire.chars() {
        if is_reserved(c) {
            bytes.push((c as u32 - ESCAPE_BASE) as u8);
        } else {
            let mut buffer = [0; 4];
            bytes.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
        }
    }
    if encode_bytes(&bytes) != wire {
        return Err(CoreError::InvalidPath(NON_CANONICAL.into()));
    }
    Ok(Cow::Owned(bytes))
}

/// Wire form of a native name or path.
#[cfg(unix)]
pub fn encode(native: &OsStr) -> Cow<'_, str> {
    use std::os::unix::ffi::OsStrExt;
    encode_bytes(native.as_bytes())
}

#[cfg(not(unix))]
#[allow(clippy::disallowed_methods)]
pub fn encode(native: &OsStr) -> Cow<'_, str> {
    match native.to_string_lossy() {
        Cow::Borrowed(text) => encode_bytes(text.as_bytes()),
        Cow::Owned(text) => Cow::Owned(encode_bytes(text.as_bytes()).into_owned()),
    }
}

/// Wire form of a native path.
pub fn encode_path(path: &Path) -> Cow<'_, str> {
    encode(path.as_os_str())
}

/// Owned wire form, for code that stores a native path in a `String` field.
pub trait ToWire {
    fn to_wire(&self) -> String;
}

impl ToWire for OsStr {
    fn to_wire(&self) -> String {
        encode(self).into_owned()
    }
}

impl ToWire for Path {
    fn to_wire(&self) -> String {
        encode_path(self).into_owned()
    }
}

/// The native name or path a canonical wire string names.
#[cfg(unix)]
pub fn decode_name(wire: &str) -> Result<Cow<'_, OsStr>, CoreError> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    Ok(match decode_bytes(wire)? {
        Cow::Borrowed(bytes) => Cow::Borrowed(OsStr::from_bytes(bytes)),
        Cow::Owned(bytes) => Cow::Owned(std::ffi::OsString::from_vec(bytes)),
    })
}

#[cfg(not(unix))]
pub fn decode_name(wire: &str) -> Result<Cow<'_, OsStr>, CoreError> {
    Ok(match decode_bytes(wire)? {
        Cow::Borrowed(_) => Cow::Borrowed(OsStr::new(wire)),
        Cow::Owned(bytes) => Cow::Owned(
            String::from_utf8(bytes)
                .map_err(|_| CoreError::InvalidPath(UNSUPPORTED_ENCODING.into()))?
                .into(),
        ),
    })
}

/// The native path a canonical wire string names.
pub fn decode(wire: &str) -> Result<Cow<'_, Path>, CoreError> {
    Ok(match decode_name(wire)? {
        Cow::Borrowed(name) => Cow::Borrowed(Path::new(name)),
        Cow::Owned(name) => Cow::Owned(name.into()),
    })
}

/// Display text for a wire string (lossy, for messages/logs only; never an identity).
pub fn lossy(wire: &str) -> Cow<'_, str> {
    if !has_escape(wire) {
        return Cow::Borrowed(wire);
    }
    let mut out = String::with_capacity(wire.len());
    let mut run = Vec::new();
    for c in wire.chars() {
        if is_reserved(c) {
            run.push((c as u32 - ESCAPE_BASE) as u8);
            continue;
        }
        if !run.is_empty() {
            out.push_str(&String::from_utf8_lossy(&run));
            run.clear();
        }
        out.push(c);
    }
    out.push_str(&String::from_utf8_lossy(&run));
    Cow::Owned(out)
}

pub fn parent(wire: &str) -> Option<&str> {
    Path::new(wire)
        .parent()
        .map(|parent| parent.to_str().expect("wire prefix is valid UTF-8"))
}

pub fn file_name(wire: &str) -> Option<&str> {
    Path::new(wire)
        .file_name()
        .map(|name| name.to_str().expect("wire component is valid UTF-8"))
}

pub fn join(parent: &str, name: &str) -> String {
    Path::new(parent)
        .join(name)
        .into_os_string()
        .into_string()
        .expect("joined wire text is valid UTF-8")
}

pub fn native_text(wire: &str) -> Result<Cow<'_, str>, CoreError> {
    match decode_bytes(wire)? {
        Cow::Borrowed(_) => Ok(Cow::Borrowed(wire)),
        Cow::Owned(bytes) => String::from_utf8(bytes)
            .map(Cow::Owned)
            .map_err(|_| CoreError::InvalidPath(UNSUPPORTED_ENCODING.into())),
    }
}

pub fn refuse_escaped(wire: &str) -> Result<&str, CoreError> {
    if has_escape(wire) {
        return Err(CoreError::InvalidPath(UNSUPPORTED_ENCODING.into()));
    }
    Ok(wire)
}
