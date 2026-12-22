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

/// User-facing refusal where a name must be text: arguments of other programs,
/// paths plugins open themselves.
pub const UNSUPPORTED_ENCODING: &str =
    "This action does not support names with invalid text encoding";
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

/// `as_encoded_bytes` is UTF-8 with each unpaired surrogate as its own three
/// bytes (WTF-8), so a name that is not valid UTF-16 escapes those bytes.
#[cfg(not(unix))]
pub fn encode(native: &OsStr) -> Cow<'_, str> {
    encode_bytes(native.as_encoded_bytes())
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
        Cow::Owned(bytes) => Cow::Owned(native_from_encoded(bytes)?),
    })
}

#[cfg(not(unix))]
fn native_from_encoded(bytes: Vec<u8>) -> Result<std::ffi::OsString, CoreError> {
    let bytes = match String::from_utf8(bytes) {
        Ok(text) => return Ok(text.into()),
        Err(error) => error.into_bytes(),
    };
    #[cfg(windows)]
    if let Some(wide) = wtf8_to_wide(&bytes) {
        use std::os::windows::ffi::OsStringExt;
        let native = std::ffi::OsString::from_wide(&wide);
        // A surrogate pair spelled as two halves is another name's encoding.
        if native.as_encoded_bytes() == bytes {
            return Ok(native);
        }
    }
    drop(bytes);
    Err(CoreError::InvalidPath(UNSUPPORTED_ENCODING.into()))
}

/// The UTF-16 a WTF-8 byte string stands for; `None` when it is not WTF-8.
#[cfg(any(windows, test))]
fn wtf8_to_wide(mut bytes: &[u8]) -> Option<Vec<u16>> {
    let mut wide = Vec::with_capacity(bytes.len());
    loop {
        let valid = match std::str::from_utf8(bytes) {
            Ok(text) => {
                wide.extend(text.encode_utf16());
                return Some(wide);
            }
            Err(error) => error.valid_up_to(),
        };
        let (text, rest) = bytes.split_at(valid);
        wide.extend(std::str::from_utf8(text).ok()?.encode_utf16());
        let [0xED, high @ 0xA0..=0xBF, low @ 0x80..=0xBF, tail @ ..] = rest else {
            return None;
        };
        wide.push(0xD000 | u16::from(high & 0x3F) << 6 | u16::from(low & 0x3F));
        bytes = tail;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wtf8_becomes_the_utf16_it_stands_for() {
        let cases: [(&[u8], Option<&[u16]>); 6] = [
            (b"a.txt", Some(&[0x61, 0x2E, 0x74, 0x78, 0x74])),
            (b"a\xED\xA0\x80b", Some(&[0x61, 0xD800, 0x62])),
            (b"\xED\xBF\xBF", Some(&[0xDFFF])),
            ("\u{1F600}".as_bytes(), Some(&[0xD83D, 0xDE00])),
            (b"a\xFF", None),
            (b"\xED\xA0", None),
        ];
        for (bytes, wide) in cases {
            assert_eq!(wtf8_to_wide(bytes).as_deref(), wide, "{bytes:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn unpaired_surrogates_round_trip() {
        use std::os::windows::ffi::OsStringExt;
        for units in [&[0x61, 0xD800, 0x62][..], &[0xDFFF], &[0xDC00, 0xD800]] {
            let native = std::ffi::OsString::from_wide(units);
            let wire = encode(&native).into_owned();
            assert_eq!(decode_name(&wire).unwrap().as_ref(), native, "{units:x?}");
        }
        // D83D DE00 as two halves is not how U+1F600 is encoded.
        let halves = encode_bytes(b"\xED\xA0\xBD\xED\xB8\x80").into_owned();
        assert!(decode_name(&halves).is_err());
    }
}
