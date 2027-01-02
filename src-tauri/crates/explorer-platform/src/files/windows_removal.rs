//! Permanent removal of a folder tree on Windows, on several threads where the
//! drive gains from it.
//!
//! Like the standard library's `remove_dir_all`, the threads name each entry
//! within its open folder, so nothing they remove can be led elsewhere by a
//! link that appears meanwhile. Where one of them fails, `remove_dir_all` goes
//! through what is left: it waits for files that are only just being let go,
//! knows other ways to remove, and says what is wrong.
use super::{
    native_directory::Directory,
    parallel_io::{self, FanOut},
};
use rayon::iter::{IntoParallelIterator, ParallelIterator};
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

/// Removes the folder `path`, which is not a link, and everything in it.
pub fn remove_tree(path: &Path) -> io::Result<()> {
    remove_with(path, parallel_io::for_folders(&[path]).as_ref())
}

/// Removes the link `path` and not what it leads to, as the folder or the file
/// it says it is, else as the other: a WSL share's may say the wrong one. Why
/// the first failed is told (#2673).
pub fn remove_link(path: &Path) -> io::Result<()> {
    use std::os::windows::fs::FileTypeExt;
    let to_folder = fs::symlink_metadata(path)?.file_type().is_symlink_dir();
    let remove = |folder| match folder {
        true => fs::remove_dir(path),
        false => fs::remove_file(path),
    };
    remove(to_folder).or_else(|why| remove(!to_folder).map_err(|_| why))
}

pub fn remove_with(path: &Path, fan_out: Option<&FanOut>) -> io::Result<()> {
    let Some(fan_out) = fan_out else {
        return fs::remove_dir_all(path);
    };
    let folder = Directory::open_to_remove(path)?;
    if remove_on_threads(&folder, fan_out).is_ok() || folder.is_removed() {
        return Ok(());
    }
    // `remove_dir_all` looks the path up anew.
    if !folder.is_still_at(path) {
        return Err(io::Error::other(
            "The folder was moved or replaced while it was being deleted",
        ));
    }
    drop(folder);
    fs::remove_dir_all(path)
}

fn remove_on_threads(folder: &Directory, fan_out: &FanOut) -> io::Result<()> {
    let removal = Removal {
        fan_out,
        failed: AtomicBool::new(false),
    };
    fan_out.run(|| removal.empty(folder))?;
    folder.remove_self()
}

struct Removal<'a> {
    fan_out: &'a FanOut,
    /// Ends the work of every thread.
    failed: AtomicBool,
}

impl Removal<'_> {
    fn empty(&self, folder: &Directory) -> io::Result<()> {
        let names = folder.names(usize::MAX)?;
        let remove = |name: OsString| {
            if self.failed.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            self.remove(folder, &name)
                .inspect_err(|_| self.failed.store(true, Ordering::Relaxed))
        };
        match self.fan_out.open() {
            Some(_open) => names.into_par_iter().try_for_each(remove),
            None => names.into_iter().try_for_each(remove),
        }
    }

    fn remove(&self, folder: &Directory, name: &OsStr) -> io::Result<()> {
        match folder.remove(name) {
            Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => {
                let child = folder.child_to_remove(name)?;
                self.empty(&child)?;
                child.remove_self()
            }
            // Someone else removed it.
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::windows::fs::OpenOptionsExt, path::PathBuf};
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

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

    /// Without the second look that `remove_dir_all` takes.
    fn remove_at_once(path: &Path) {
        let folder = Directory::open_to_remove(path).unwrap();
        remove_on_threads(&folder, &FanOut::for_tests()).unwrap();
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

        remove_at_once(&doomed);
        assert!(!doomed.exists());
    }

    #[test]
    fn a_junction_is_removed_and_what_it_leads_to_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let kept = tree(root.path().join("kept"), 1);
        let doomed = tree(root.path().join("doomed"), 1);
        junction(&doomed.join("link"), &kept);
        junction(&doomed.join("deep").join("link"), &kept);

        remove_at_once(&doomed);
        assert!(!doomed.exists());
        assert!(kept.join("deep").join("f19").exists());
    }

    /// Between being chosen and being opened, a folder can become a link.
    #[test]
    fn a_folder_that_became_a_link_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let kept = tree(root.path().join("kept"), 1);
        let link = root.path().join("doomed");
        junction(&link, &kept);

        remove(&link).unwrap_err();
        assert!(kept.join("deep").join("f19").exists());
    }

    /// A build tool can put a new folder in the chosen one's place.
    #[test]
    fn a_folder_put_in_the_place_of_the_chosen_one_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let doomed = tree(root.path().join("doomed"), 1);
        let chosen = Directory::open_to_remove(&doomed).unwrap();
        assert!(chosen.is_still_at(&doomed));
        fs::rename(&doomed, root.path().join("moved")).unwrap();
        assert!(!chosen.is_still_at(&doomed));
        tree(doomed.clone(), 1);
        assert!(!chosen.is_still_at(&doomed));

        remove_on_threads(&chosen, &FanOut::for_tests()).unwrap();
        drop(chosen);
        assert!(!root.path().join("moved").exists());
        assert!(doomed.join("deep").join("f19").exists());
    }

    #[test]
    fn a_folder_that_another_program_removed_counts_as_removed() {
        let root = tempfile::tempdir().unwrap();
        let doomed = tree(root.path().join("doomed"), 1);
        let chosen = Directory::open_to_remove(&doomed).unwrap();
        assert!(!chosen.is_removed());
        fs::remove_dir_all(&doomed).unwrap();
        assert!(chosen.is_removed());
    }

    /// A folder being emptied can be turned into a junction in place once it
    /// is empty; nothing may then be removed through it.
    #[test]
    fn a_folder_that_becomes_a_link_while_open_leads_nowhere() {
        let root = tempfile::tempdir().unwrap();
        let kept = tree(root.path().join("kept"), 1);
        let doomed = root.path().join("doomed");
        fs::create_dir(&doomed).unwrap();
        let open = Directory::open_to_remove(&doomed).unwrap();
        make_junction_of(&doomed, &kept);
        assert!(doomed.join("f0").exists(), "it leads to the kept folder");

        open.remove(OsStr::new("f0")).unwrap_err();
        assert!(open.child_to_remove(OsStr::new("deep")).is_err());
        assert!(kept.join("f0").exists());
        assert!(kept.join("deep").join("f19").exists());
    }

    /// Sets a mount point on the empty `folder`, which others have open.
    fn make_junction_of(folder: &Path, target: &Path) {
        use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};
        use windows::Win32::{
            Foundation::HANDLE,
            Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT},
            System::{Ioctl::FSCTL_SET_REPARSE_POINT, IO::DeviceIoControl},
        };
        const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
        let target = fs::canonicalize(target).unwrap();
        let target = target.to_str().unwrap().replacen(r"\\?\", r"\??\", 1);
        let name: Vec<u8> = OsStr::new(&target)
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect();
        let length = name.len() as u16;
        let mut data = Vec::new();
        data.extend(IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
        data.extend((8 + length + 4).to_le_bytes());
        data.extend(0u16.to_le_bytes());
        // The substitute name, then an empty print name, both zero-ended.
        for part in [0, length, length + 2, 0] {
            data.extend(part.to_le_bytes());
        }
        data.extend(name);
        data.extend([0; 4]);
        let handle = fs::OpenOptions::new()
            .write(true)
            .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
            .open(folder)
            .unwrap();
        // SAFETY: the handle is open and the buffer is passed with its size.
        unsafe {
            DeviceIoControl(
                HANDLE(handle.as_raw_handle()),
                FSCTL_SET_REPARSE_POINT,
                Some(data.as_ptr().cast()),
                data.len() as u32,
                None,
                0,
                Some(&mut 0),
                None,
            )
        }
        .unwrap();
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
        let error = remove(&doomed).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(32), "in use: {error}");
        assert!(path.exists());
        drop(open);
        remove(&doomed).unwrap();
        assert!(!doomed.exists());
    }
}
