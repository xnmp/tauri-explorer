//! Name rules for create, rename and paste. Existence checks are injected so
//! the rules are testable without a filesystem.

/// Default name for a new entry: "New folder", "New folder 2", … (or
/// "New File", "New File 2", …), checked case-insensitively against `taken`
/// (InlineNewFolder.svelte).
pub fn next_new_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    (2u64..)
        .map(|n| format!("{base} {n}"))
        .find(|candidate| !taken(candidate))
        .expect("an unbounded counter always finds a free name")
}

/// `(base, extension_with_dot)`: dotfiles and directories keep their whole name.
pub fn split_extension(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// Paste-without-overwrite name: "a - Copy.txt", "a - Copy (2).txt", …
/// (port of the backend's `generate_copy_name`).
pub fn copy_name(source: &str, is_dir: bool, exists: impl Fn(&str) -> bool) -> String {
    let (base, ext) = split_extension(source, is_dir);
    let first = format!("{base} - Copy{ext}");
    if !exists(&first) {
        return first;
    }
    (2u64..)
        .map(|n| format!("{base} - Copy ({n}){ext}"))
        .find(|candidate| !exists(candidate))
        .expect("an unbounded counter always finds a free name")
}

/// Character range of `name` preselected when rename starts: the stem for
/// files with an extension, the whole name otherwise. Byte offsets.
pub fn rename_selection(name: &str, is_dir: bool) -> std::ops::Range<usize> {
    let (base, ext) = split_extension(name, is_dir);
    if ext.is_empty() {
        0..name.len()
    } else {
        0..base.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameCheck {
    /// Commit this trimmed name.
    Commit(String),
    /// Unchanged: close silently.
    Unchanged,
    /// Stay open and show this message inline.
    Invalid(String),
}

/// Validates the editor draft before touching the filesystem. Messages are the
/// WebView shell's strings (`use-inline-rename.svelte.ts`, `error.rs`).
pub fn check_rename(original: &str, draft: &str) -> RenameCheck {
    let name = draft.trim();
    if name.is_empty() {
        return RenameCheck::Invalid("Name cannot be empty".into());
    }
    if name == original {
        return RenameCheck::Unchanged;
    }
    check_new_name(name).map_or(RenameCheck::Commit(name.to_string()), RenameCheck::Invalid)
}

/// Shared validation for new and renamed entries; `None` when valid.
pub fn check_new_name(name: &str) -> Option<String> {
    if name.contains('/') || name.contains('\\') {
        return Some(format!("Name cannot contain path separators: {name}"));
    }
    if name == "." || name == ".." {
        return Some(format!("Invalid name: {name}"));
    }
    if name.contains('\0') {
        return Some(format!("Invalid name: {name}"));
    }
    None
}

/// A derived image's free name beside its source (`findAvailableFilename`):
/// `photo_edit.png`, then `photo_edit_2.png` … `_20`, then a timestamped
/// name. A name without an extension (or a dotfile) gets `.png`.
pub fn available_output_name(
    name: &str,
    suffix: &str,
    exists: impl Fn(&str) -> bool,
    now_ms: u64,
) -> String {
    let (base, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ".png"),
    };
    std::iter::once(format!("{base}{suffix}{ext}"))
        .chain((2..=20).map(|n| format!("{base}{suffix}_{n}{ext}")))
        .find(|candidate| !exists(candidate))
        .unwrap_or_else(|| format!("{base}{suffix}_{now_ms}{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_names_count_from_two_case_insensitively() {
        let taken = ["new folder", "New folder 2"];
        let is_taken = |n: &str| taken.iter().any(|t| t.eq_ignore_ascii_case(n));
        assert_eq!(next_new_name("New folder", is_taken), "New folder 3");
        assert_eq!(next_new_name("New File", is_taken), "New File");
    }

    #[test]
    fn copy_names_keep_extensions_and_dotfiles() {
        let none = |_: &str| false;
        assert_eq!(copy_name("a.txt", false, none), "a - Copy.txt");
        assert_eq!(copy_name(".bashrc", false, none), ".bashrc - Copy");
        assert_eq!(copy_name("v1.2", true, none), "v1.2 - Copy");
        let taken = |n: &str| n == "a - Copy.txt" || n == "a - Copy (2).txt";
        assert_eq!(copy_name("a.txt", false, taken), "a - Copy (3).txt");
    }

    #[test]
    fn rename_preselects_the_stem() {
        assert_eq!(rename_selection("photo.final.png", false), 0..11);
        assert_eq!(rename_selection(".env", false), 0..4);
        assert_eq!(rename_selection("my.dir", true), 0..6);
        assert_eq!(rename_selection("Ünïcödé.txt", false), 0.."Ünïcödé".len());
    }

    #[test]
    fn rename_validation_messages() {
        assert_eq!(
            check_rename("a", "   "),
            RenameCheck::Invalid("Name cannot be empty".into())
        );
        assert_eq!(check_rename("a", " a "), RenameCheck::Unchanged);
        assert_eq!(
            check_rename("a", "b/c"),
            RenameCheck::Invalid("Name cannot contain path separators: b/c".into())
        );
        assert_eq!(
            check_rename("a", ".."),
            RenameCheck::Invalid("Invalid name: ..".into())
        );
        assert_eq!(
            check_rename("a", " b.txt "),
            RenameCheck::Commit("b.txt".into())
        );
    }

    #[test]
    fn derived_outputs_take_the_first_free_suffix() {
        let taken = ["photo_edit.png", "photo_edit_2.png"];
        assert_eq!(
            available_output_name("photo.png", "_edit", |n| taken.contains(&n), 7),
            "photo_edit_3.png"
        );
        assert_eq!(
            available_output_name(".env", "_upscaled", |_| false, 7),
            ".env_upscaled.png"
        );
        assert_eq!(
            available_output_name("a.b.jpg", "_x", |_| true, 7),
            "a.b_x_7.jpg"
        );
    }
}
