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

/// The wire name an edit of `original`'s display text means. Display text
/// cannot spell bytes that are not text, so what the edit left alone at
/// either end keeps its own bytes: `bad\xff.txt` renamed to `bad\u{FFFD}.md`
/// is `bad\xff.md`. The rest is taken as typed.
pub fn edited_name(original: &str, draft: &str) -> String {
    let typed = |text: &str| wire_path::encode_bytes(text.as_bytes()).into_owned();
    let Ok(bytes) = wire_path::decode_bytes(original) else {
        return typed(draft);
    };
    // Each shown character with the bytes it stands for.
    let shown: Vec<(char, &[u8])> = bytes
        .utf8_chunks()
        .flat_map(|chunk| {
            let valid = chunk.valid();
            let invalid = chunk.invalid();
            valid
                .char_indices()
                .map(move |(at, c)| (c, &valid.as_bytes()[at..at + c.len_utf8()]))
                .chain((!invalid.is_empty()).then_some((char::REPLACEMENT_CHARACTER, invalid)))
        })
        .collect();
    let draft: Vec<char> = draft.chars().collect();
    let same = |(a, b): &(&(char, &[u8]), &char)| a.0 == **b;
    let head = shown.iter().zip(&draft).take_while(same).count();
    let tail = shown[head..]
        .iter()
        .rev()
        .zip(draft[head..].iter().rev())
        .take_while(same)
        .count();
    let kept = |part: &[(char, &[u8])]| part.iter().flat_map(|(_, b)| b.to_vec()).collect();
    let middle: String = draft[head..draft.len() - tail].iter().collect();
    let name: [Vec<u8>; 3] = [
        kept(&shown[..head]),
        middle.into_bytes(),
        kept(&shown[shown.len() - tail..]),
    ];
    wire_path::encode_bytes(&name.concat()).into_owned()
}

/// `std::fs::canonicalize` with the Windows verbatim prefix removed where
/// the plain form names the same file (`dunce::canonicalize`): the form the
/// shell shows, stores and compares. Identical to `canonicalize` elsewhere.
pub fn canonicalize(path: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    let resolved = std::fs::canonicalize(path)?;
    Ok(native(&without_verbatim_prefix(&to_wire(&resolved))))
}

/// `path` without a Windows verbatim prefix when the plain form names the
/// same file, as `dunce::simplified` decides: `\\?\C:\x` becomes `C:\x`
/// and `\\?\UNC\srv\share\x` becomes `\\srv\share\x`. `canonicalize`
/// returns verbatim paths on Windows; the shell shows, stores and compares
/// plain ones (home, the session). A path the plain form would change (too
/// long, a `.`/`..` or reserved DOS name, a trailing dot or space, a `/`)
/// keeps its prefix. Pure text, so every platform tests it.
pub fn without_verbatim_prefix(path: &str) -> Cow<'_, str> {
    const MAX_PATH: usize = 260;
    let plain = if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        let mut parts = rest.splitn(3, '\\');
        let (Some(server), Some(share)) = (parts.next(), parts.next()) else {
            return Cow::Borrowed(path);
        };
        if server.is_empty() || share.is_empty() {
            return Cow::Borrowed(path);
        }
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        let drive = bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'\\';
        if !drive {
            return Cow::Borrowed(path);
        }
        rest.to_string()
    } else {
        return Cow::Borrowed(path);
    };
    let tail = plain
        .strip_prefix(r"\\")
        .map(|unc| unc.splitn(3, '\\').nth(2).unwrap_or(""))
        .unwrap_or(&plain[3..]);
    let safe = plain.len() < MAX_PATH
        && !plain.contains('/')
        && tail
            .split('\\')
            .enumerate()
            .all(|(i, part)| plain_component(part, i == 0 && tail.is_empty()));
    if safe {
        Cow::Owned(plain)
    } else {
        Cow::Borrowed(path)
    }
}

/// Whether a component means the same with and without `\\?\`.
fn plain_component(part: &str, root: bool) -> bool {
    if part.is_empty() {
        return root;
    }
    if part == "." || part == ".." || part.ends_with('.') || part.ends_with(' ') {
        return false;
    }
    let stem = part.split('.').next().unwrap_or(part).trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    let reserved = matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ((upper.starts_with("COM") || upper.starts_with("LPT"))
        && upper.len() == 4
        && upper.as_bytes()[3].is_ascii_digit());
    !reserved
}

#[cfg(test)]
mod tests {
    use super::{display, edited_name, native, to_wire, without_verbatim_prefix};
    use explorer_core::wire_path;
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

    #[test]
    fn an_edit_keeps_the_bytes_it_did_not_touch() {
        let wire = |bytes: &[u8]| wire_path::encode_bytes(bytes).into_owned();
        let cases: [(&[u8], &str, &[u8]); 9] = [
            (b"bad\xff.txt", "bad\u{FFFD}.md", b"bad\xff.md"),
            (b"bad\xff.txt", "good\u{FFFD}.txt", b"good\xff.txt"),
            (b"bad\xff.txt", "bad.txt", b"bad.txt"),
            (b"bad\xff.txt", "new.txt", b"new.txt"),
            (b"a\xffb\xfec", "a\u{FFFD}X\u{FFFD}c", b"a\xffX\xfec"),
            (b"\xff\xff", "\u{FFFD}", b"\xff"),
            (b"plain.txt", "\u{FFFD}.txt", "\u{FFFD}.txt".as_bytes()),
            // Typed characters the wire form reserves are escaped.
            (b"plain", "p\u{EFFF}n", "p\u{EFFF}n".as_bytes()),
            // Joining a lead byte to its continuation makes one letter.
            (b"\xc3-\xa9", "\u{FFFD}\u{FFFD}", "\u{e9}".as_bytes()),
        ];
        for (original, draft, expected) in cases {
            assert_eq!(
                edited_name(&wire(original), draft),
                wire(expected),
                "{original:?} edited to {draft:?}"
            );
        }
    }

    #[test]
    fn verbatim_windows_paths_become_plain_when_that_names_the_same_file() {
        let plain = |p: &str| without_verbatim_prefix(p).into_owned();
        assert_eq!(plain(r"\\?\C:\Users\u"), r"C:\Users\u");
        assert_eq!(plain(r"\\?\C:\"), r"C:\", "a drive root");
        assert_eq!(plain(r"\\?\UNC\srv\share\dir"), r"\\srv\share\dir");
        assert_eq!(plain(r"\\?\UNC\srv\share"), r"\\srv\share");
        // Unchanged: not verbatim, or the plain form would differ.
        for kept in [
            "/home/u",
            r"C:\Users\u",
            r"\\?\Volume{1234}\dir",
            r"\\?\C:\dir\CON",
            r"\\?\C:\dir\nul.txt",
            r"\\?\C:\dir\com1",
            r"\\?\C:\trailing.",
            r"\\?\C:\trailing ",
            r"\\?\C:\a\..\b",
            r"\\?\C:\a\\b",
            r"\\?\C:\a/b",
            r"\\?\UNC\srv",
            r"\\?\UNC\\share",
            r"\\?\C:",
            "",
        ] {
            assert_eq!(plain(kept), kept, "{kept:?}");
        }
        let long = format!(r"\\?\C:\{}", "a".repeat(300));
        assert_eq!(plain(&long), long, "past MAX_PATH only the prefix works");
        assert_eq!(plain(r"\\?\C:\console\com10"), r"C:\console\com10");
    }
}
