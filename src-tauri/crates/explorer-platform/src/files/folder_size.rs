//! How much a folder holds (#2635): the sizes of every file inside it, hidden
//! ones too. Measuring can take a while, so the caller can stop it at any time.

use super::photo_info::online_only;
use crate::load_diagnostics::filesystem::{filesystem_info, Category};
use std::fs::{self, Metadata};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// The bytes in `dir`. Links are not followed and other filesystems mounted
/// inside are left out; what cannot be read counts as nothing.
///
/// `None` when `stop` was set, `dir` is not a readable folder, or it is on a
/// filesystem that is not worth walking: a network's, or a kernel's made-up one.
pub fn folder_size(dir: &Path, stop: &AtomicBool) -> Option<u64> {
    if !worth_walking(dir) {
        return None;
    }
    let root = fs::symlink_metadata(dir).ok().filter(Metadata::is_dir)?;
    let mut total = 0u64;
    let mut listing = fs::read_dir(dir).ok()?;
    let mut folders = Vec::new();
    loop {
        for entry in listing.flatten() {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            // Of a link, the link itself.
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_dir() {
                total = total.saturating_add(metadata.len());
            } else if same_filesystem(&metadata, &root) && !online_only(&metadata) {
                folders.push(entry.path());
            }
        }
        listing = loop {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let Some(next) = folders.pop() else {
                return Some(total);
            };
            if let Ok(listing) = fs::read_dir(next) {
                break listing;
            }
        };
    }
}

/// Reads the mount table, not `dir`, which may be on a server that is gone.
fn worth_walking(dir: &Path) -> bool {
    // A name that is no text leads to the mount it is in as well.
    filesystem_info(&crate::wire_path::encode_path(dir)).is_none_or(|fs| {
        !matches!(fs.category, Category::Network | Category::NetworkFuse)
            && !matches!(fs.fs_type.as_deref(), Some("proc" | "sysfs" | "autofs"))
    })
}

/// Whether `folder` is on the filesystem `root` is on. Elsewhere than on Unix
/// a volume mounted in a folder is a link, which is not followed.
fn same_filesystem(folder: &Metadata, root: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        folder.dev() == root.dev()
    }
    #[cfg(not(unix))]
    {
        let _ = (folder, root);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(dir: &Path) -> Option<u64> {
        folder_size(dir, &AtomicBool::new(false))
    }

    #[test]
    fn a_folder_holds_what_is_at_every_depth_in_it() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(size(dir.path()), Some(0));
        let deep = dir.path().join("a/b/c");
        fs::create_dir_all(&deep).unwrap();
        fs::write(dir.path().join("top"), [0; 10]).unwrap();
        fs::write(dir.path().join(".hidden"), [0; 5]).unwrap();
        fs::write(deep.join("bottom"), [0; 100]).unwrap();
        assert_eq!(size(dir.path()), Some(115));
        assert_eq!(size(&dir.path().join("a")), Some(100));
    }

    #[test]
    fn what_is_no_folder_has_no_size() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, [0; 10]).unwrap();
        assert_eq!(size(&file), None);
        assert_eq!(size(&dir.path().join("missing")), None);
    }

    #[test]
    fn a_stopped_walk_has_no_answer() {
        let dir = tempfile::tempdir().unwrap();
        let stopped = || folder_size(dir.path(), &AtomicBool::new(true));
        assert_eq!(stopped(), None, "an empty folder");
        fs::write(dir.path().join("file"), [0; 10]).unwrap();
        assert_eq!(stopped(), None);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let (inside, outside) = (dir.path().join("in"), dir.path().join("out"));
        fs::create_dir(&inside).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("big"), [0; 100_000]).unwrap();
        // A link to the folder itself would never end.
        std::os::unix::fs::symlink(&inside, inside.join("loop")).unwrap();
        std::os::unix::fs::symlink(&outside, inside.join("away")).unwrap();
        assert!(size(&inside).unwrap() < 1000);
        assert_eq!(size(&inside.join("away")), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_kernels_folders_are_not_measured() {
        assert_eq!(size(Path::new("/proc")), None);
        assert_eq!(size(Path::new("/sys/kernel")), None);
    }
}
