//! Path ↔ string boundary (ADR 0031). The shell keeps every path as a wire
//! string — identity for UTF-8, escaped bytes otherwise — so a non-UTF-8
//! name still names the same file. Filesystem calls take [`native`]; UI text
//! takes [`display`]; native paths become strings only through [`to_wire`].

use std::borrow::Cow;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use explorer_core::wire_path;

/// The native path a wire string names. A malformed escape (never produced
/// by [`to_wire`]) is taken literally rather than dropped.
pub fn native(wire: &str) -> PathBuf {
    wire_path::decode(wire)
        .map(Cow::into_owned)
        .unwrap_or_else(|_| PathBuf::from(wire))
}

/// The native file name a wire name denotes.
pub fn native_name(wire: &str) -> std::ffi::OsString {
    wire_path::decode_name(wire)
        .map(Cow::into_owned)
        .unwrap_or_else(|_| wire.into())
}

pub fn to_wire(path: &Path) -> String {
    wire_path::encode_path(path).into_owned()
}

pub fn name_to_wire(name: &OsStr) -> String {
    wire_path::encode(name).into_owned()
}

/// Display text (lossy): for labels, toasts and the text clipboard only.
pub fn display(wire: &str) -> String {
    wire_path::lossy(wire).into_owned()
}

#[cfg(test)]
mod tests {
    use super::{display, native, to_wire};
    use std::path::Path;

    #[test]
    fn utf8_paths_are_identity() {
        assert_eq!(to_wire(Path::new("/a/b c.txt")), "/a/b c.txt");
        assert_eq!(native("/a/b c.txt"), Path::new("/a/b c.txt"));
        assert_eq!(display("/a/ü"), "/a/ü");
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_names_round_trip_and_display_lossily() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let raw = Path::new(OsStr::from_bytes(b"/tmp/bad\xffname"));
        let wire = to_wire(raw);
        assert_ne!(wire, display(&wire), "the wire form is not display text");
        assert_eq!(native(&wire), raw, "decoding restores the exact bytes");
        assert!(display(&wire).contains('\u{FFFD}'));
    }
}
