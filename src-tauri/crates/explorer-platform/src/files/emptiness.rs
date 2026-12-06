//! Lazy folder-emptiness probe (#129). Listings leave `is_empty` unset, and the
//! shell asks this probe only for directories it shows, to ghost empty folders.

use std::fs;
use std::path::Path;

/// Whether `dir` has no entries visible under the `include_hidden` rule
/// (hidden means dot-prefixed). The probe stops at the first visible entry.
/// An unreadable path, or a path that is not a directory, counts as not empty,
/// so a folder is never ghosted on a guess.
pub fn directory_is_empty(dir: &Path, include_hidden: bool) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    !entries
        .flatten()
        .any(|entry| include_hidden || entry.file_name().as_encoded_bytes().first() != Some(&b'.'))
}

#[cfg(test)]
mod tests {
    use super::directory_is_empty;
    use std::fs;

    #[test]
    fn an_empty_directory_is_empty_under_either_rule() {
        let dir = tempfile::tempdir().unwrap();
        assert!(directory_is_empty(dir.path(), false));
        assert!(directory_is_empty(dir.path(), true));
    }

    #[test]
    fn hidden_entries_count_only_when_hidden_files_are_shown() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".hidden"), b"x").unwrap();
        assert!(directory_is_empty(dir.path(), false));
        assert!(!directory_is_empty(dir.path(), true));
    }

    #[test]
    fn a_visible_entry_makes_it_non_empty() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("child")).unwrap();
        assert!(!directory_is_empty(dir.path(), false));
        assert!(!directory_is_empty(dir.path(), true));
    }

    #[test]
    fn missing_paths_and_files_are_not_reported_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!directory_is_empty(&dir.path().join("missing"), false));
        let file = dir.path().join("file.txt");
        fs::write(&file, b"x").unwrap();
        assert!(!directory_is_empty(&file, false));
    }
}
