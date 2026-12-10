//! The pane's remembered removable drive (`domain/drives.ts`
//! `nextRemovableRoot`, `ExplorerPane.svelte`'s drive effect): a pane
//! sitting on a removable drive keeps that drive's root while its path stays
//! under it, so once the drive is unplugged or ejected it shows "Removable
//! drive removed" instead of a listing error (`windows-fixes.spec.ts`).
//!
//! Inputs are directory keys (`paths::directory_key`), so one `/`
//! containment check covers every separator and case spelling.

use crate::domain::paths::directory_key;

/// True when `path` is `root` or lies under it (`isUnderRoot`). Both are
/// directory keys.
pub fn is_under_root(path: &str, root: &str) -> bool {
    if root == "/" {
        return path.starts_with('/');
    }
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// One fold step (`nextRemovableRoot`): under a present removable root,
/// remember the longest such root; otherwise keep the previous one while the
/// path is still under it (the drive went away: that memory is the
/// drive-gone state); anywhere else, forget it. Idempotent for fixed
/// inputs.
pub fn next_removable_root(
    previous: Option<&str>,
    path_key: &str,
    present_roots: &[String],
) -> Option<String> {
    if path_key.is_empty() {
        return None;
    }
    let present = present_roots
        .iter()
        .filter(|root| !root.is_empty() && is_under_root(path_key, root))
        .max_by_key(|root| root.len());
    if let Some(root) = present {
        return Some(root.clone());
    }
    previous
        .filter(|root| is_under_root(path_key, root))
        .map(str::to_string)
}

/// A drive as the fold needs it: its mount root (none for an unmounted
/// volume) and whether it is removable (`kind` removable or unknown, the
/// WebView's `removableRoots`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountedDrive {
    pub root: Option<String>,
    pub removable: bool,
}

/// The pane's next remembered root and whether its drive is gone: the
/// remembered root is absent from every mounted root (`mountedRoots`).
pub fn drive_state(
    previous: Option<&str>,
    path: &str,
    drives: &[MountedDrive],
) -> (Option<String>, bool) {
    let keys = |removable_only: bool| -> Vec<String> {
        drives
            .iter()
            .filter(|d| !removable_only || d.removable)
            .filter_map(|d| d.root.as_deref().map(directory_key))
            .collect()
    };
    let root = next_removable_root(previous, &directory_key(path), &keys(true));
    let gone = root.as_ref().is_some_and(|r| !keys(false).contains(r));
    (root, gone)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usb(root: Option<&str>) -> MountedDrive {
        MountedDrive {
            root: root.map(str::to_string),
            removable: true,
        }
    }

    #[test]
    fn containment_is_by_whole_path_segments() {
        assert!(is_under_root("/media/u/USB", "/media/u/USB"));
        assert!(is_under_root("/media/u/USB/docs", "/media/u/USB"));
        assert!(!is_under_root("/media/u/USB2", "/media/u/USB"));
        assert!(!is_under_root("/media/u", "/media/u/USB"));
        assert!(is_under_root("/anything", "/"));
    }

    #[test]
    fn a_pane_on_a_present_drive_remembers_its_longest_root() {
        let roots = ["/media".to_string(), "/media/u/USB".to_string()];
        assert_eq!(
            next_removable_root(None, "/media/u/USB/a", &roots).as_deref(),
            Some("/media/u/USB")
        );
    }

    #[test]
    fn the_root_is_kept_while_the_drive_is_gone_and_dropped_on_leaving() {
        let kept = next_removable_root(Some("/media/u/USB"), "/media/u/USB/a", &[]);
        assert_eq!(kept.as_deref(), Some("/media/u/USB"));
        assert_eq!(
            next_removable_root(Some("/media/u/USB"), "/home/u", &[]),
            None
        );
        assert_eq!(next_removable_root(Some("/media/u/USB"), "", &[]), None);
    }

    #[test]
    fn the_fold_is_idempotent() {
        let roots = ["/media/u/USB".to_string()];
        let once = next_removable_root(None, "/media/u/USB/x", &roots);
        let twice = next_removable_root(once.as_deref(), "/media/u/USB/x", &roots);
        assert_eq!(once, twice);
    }

    #[test]
    fn ejecting_the_drive_marks_it_gone_and_a_fixed_drive_never_is() {
        let path = "/media/u/USB/docs/";
        let (root, gone) = drive_state(None, path, &[usb(Some("/media/u/USB/"))]);
        assert_eq!(root.as_deref(), Some("/media/u/USB"));
        assert!(!gone);
        // Unmounted: the volume stays listed without a root.
        let (root, gone) = drive_state(root.as_deref(), path, &[usb(None)]);
        assert_eq!(root.as_deref(), Some("/media/u/USB"));
        assert!(gone);
        // Remounted.
        let (_, gone) = drive_state(root.as_deref(), path, &[usb(Some("/media/u/USB"))]);
        assert!(!gone);
        // A fixed drive is never remembered, so its loss is a listing error.
        let fixed = MountedDrive {
            root: Some("/mnt/data".into()),
            removable: false,
        };
        assert_eq!(drive_state(None, "/mnt/data/x", &[fixed]), (None, false));
    }

    #[test]
    fn windows_spellings_fold_to_one_key() {
        let (root, gone) = drive_state(None, "E:\\Photos", &[usb(Some("e:/"))]);
        assert_eq!(root.as_deref(), Some("e:"));
        assert!(!gone);
    }
}
