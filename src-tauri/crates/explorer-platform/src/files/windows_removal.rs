//! Permanent removal of a folder tree on Windows, emptied on several threads
//! where the drive gains from it.
//!
//! The standard library's `remove_dir_all` finishes every folder: it never
//! follows a link, removes read-only entries, waits out files that are only
//! just being let go, and says what went wrong. The threads only leave it less
//! to do. They go by path, so each folder is held open while its entries are
//! removed: Windows then lets nobody rename or replace it, nor any folder
//! above it, and a path below it cannot be led elsewhere.
use super::parallel_io::{self, FanOut};
use rayon::iter::{IntoParallelIterator, ParallelIterator};
use std::{
    fs, io,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ, FILE_SHARE_WRITE,
};

/// Removes the folder `path`, which is not a link, and everything in it.
pub fn remove_tree(path: &Path) -> io::Result<()> {
    remove_with(path, parallel_io::for_folders(&[path]).as_ref())
}

fn remove_with(path: &Path, fan_out: Option<&FanOut>) -> io::Result<()> {
    let Some(fan_out) = fan_out else {
        return fs::remove_dir_all(path);
    };
    // No link above the folder is asked again once its real path is known.
    let Ok(path) = fs::canonicalize(path) else {
        return fs::remove_dir_all(path);
    };
    let ahead = Ahead {
        fan_out,
        failed: AtomicBool::new(false),
    };
    fan_out.run(|| ahead.empty(&path));
    fs::remove_dir_all(&path)
}

struct Ahead<'a> {
    fan_out: &'a FanOut,
    /// Something could not be removed: the rest is left to the caller, which
    /// meets it again and reports it.
    failed: AtomicBool,
}

impl Ahead<'_> {
    /// Removes what it can of the entries in `folder`.
    fn empty(&self, folder: &Path) {
        let Some(_open) = self.fan_out.open() else {
            return;
        };
        let Ok(_held) = hold(folder) else {
            return;
        };
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        entries
            .flatten()
            .collect::<Vec<_>>()
            .into_par_iter()
            .for_each(|entry| {
                if !self.failed.load(Ordering::Relaxed) && self.remove(&entry).is_err() {
                    self.failed.store(true, Ordering::Relaxed);
                }
            });
    }

    fn remove(&self, entry: &fs::DirEntry) -> io::Result<()> {
        let metadata = entry.metadata()?;
        // Links and cloud placeholders are left to `remove_dir_all`.
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Ok(());
        }
        let path = entry.path();
        let removed = if metadata.is_dir() {
            self.empty(&path);
            if self.failed.load(Ordering::Relaxed) {
                return Ok(());
            }
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        };
        match removed {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// Opens `folder` itself, which must not be a link, so that until it is closed
/// nobody can rename, replace or remove it.
fn hold(folder: &Path) -> io::Result<fs::File> {
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(folder)?;
    if held.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    Ok(held)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tree(at: PathBuf, depth: usize) -> PathBuf {
        fs::create_dir_all(at.join("empty")).unwrap();
        for file in 0..20 {
            fs::write(at.join(format!("f{file}")), "x").unwrap();
        }
        if depth > 0 {
            tree(at.join("deep"), depth - 1);
            tree(at.join("beside"), 0);
        }
        at
    }

    fn remove(path: &Path) -> io::Result<()> {
        remove_with(path, Some(&FanOut::for_tests()))
    }

    fn junction(link: &Path, target: &Path) {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([link, target])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }

    /// Deeper than folders are handed out at once, with a read-only file.
    #[test]
    fn removes_a_deep_tree_and_read_only_entries() {
        let root = tempfile::tempdir().unwrap();
        let doomed = fs::canonicalize(root.path()).unwrap().join("doomed");
        tree(doomed.clone(), 150);
        let read_only = doomed.join("deep").join("f0");
        let mut permissions = fs::metadata(&read_only).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&read_only, permissions).unwrap();

        remove(&doomed).unwrap();
        assert!(!doomed.exists());
    }

    #[test]
    fn a_junction_is_removed_and_what_it_leads_to_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let kept = tree(root.path().join("kept"), 1);
        let doomed = tree(root.path().join("doomed"), 1);
        junction(&doomed.join("link"), &kept);
        junction(&doomed.join("deep").join("link"), &kept);

        remove(&doomed).unwrap();
        assert!(!doomed.exists());
        assert!(kept.join("deep").join("f19").exists());
    }

    /// What the threads rely on: no path below a folder they are emptying can
    /// be led elsewhere.
    #[test]
    fn a_held_folder_and_those_above_it_cannot_be_renamed() {
        let root = tempfile::tempdir().unwrap();
        let above = tree(root.path().join("above"), 1);
        let folder = above.join("deep");
        let held = hold(&folder).unwrap();
        fs::rename(&folder, above.join("moved")).unwrap_err();
        fs::rename(&above, root.path().join("moved")).unwrap_err();
        fs::remove_file(folder.join("f0")).unwrap();
        drop(held);
        fs::rename(&above, root.path().join("moved")).unwrap();

        let link = root.path().join("link");
        junction(&link, &root.path().join("moved"));
        hold(&link).unwrap_err();
    }

    #[test]
    fn an_open_file_is_reported_and_removed_once_let_go() {
        let root = tempfile::tempdir().unwrap();
        let doomed = tree(root.path().join("doomed"), 3);
        let path = doomed.join("deep").join("f7");
        let open = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)
            .unwrap();
        remove(&doomed).unwrap_err();
        assert!(path.exists());
        drop(open);
        remove(&doomed).unwrap();
        assert!(!doomed.exists());
    }
}
