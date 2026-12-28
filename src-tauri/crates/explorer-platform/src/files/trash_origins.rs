//! Tauri Explorer's own record of where trashed items came from (#863).
//!
//! macOS keeps an item's original location private to Finder, so the Trash
//! view could not restore anything there. When the application trashes an
//! item itself, it now finds the item in the trash folder by its file
//! identity (a move to the Trash on the same volume keeps the inode) and
//! records the trashed path, original path and identity. Restore requires
//! that same identity at the trashed path, an existing original folder and
//! an unoccupied destination, then renames without replacement.
//!
//! The logic is portable Unix so Linux tests cover it; only macOS production
//! code records and restores through it.
use super::native_directory::Directory;
use crate::error::AppError;
use serde::{Deserialize, Serialize};
use std::{
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// Bound the record file; the oldest records are dropped first.
const MAX_RECORDS: usize = 10_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub trashed: PathBuf,
    pub original: PathBuf,
    pub device: u64,
    pub inode: u64,
    /// Change time of the trashed item after the move. Filesystems reuse
    /// inode numbers, so a replacement at the same path can share them.
    pub changed_seconds: i64,
    pub changed_nanos: i64,
    /// RFC 3339 deletion time.
    pub deleted_at: String,
}

impl Record {
    /// Whether `metadata` (of the entry at `trashed`) is the recorded item.
    pub fn matches(&self, metadata: &std::fs::Metadata) -> bool {
        metadata.dev() == self.device
            && metadata.ino() == self.inode
            && metadata.ctime() == self.changed_seconds
            && metadata.ctime_nsec() == self.changed_nanos
    }
}

/// One JSON file of records. Writers in this process are serialized; the file
/// is replaced atomically so a crash leaves the previous complete list.
pub struct Store {
    path: PathBuf,
}

static WRITE: Mutex<()> = Mutex::new(());

impl Store {
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    /// The application's record file.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn default_location() -> Option<Self> {
        dirs::data_local_dir()
            .filter(|path| path.is_absolute())
            .map(|path| {
                Self::at(
                    path.join("io.github.xnmp.tauri-explorer")
                        .join("trash-origins.json"),
                )
            })
    }

    /// Records whose trashed path still exists. A missing or unreadable file
    /// is an empty record set: listing must not fail because of it.
    pub fn load(&self) -> Vec<Record> {
        std::fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, records: &[Record]) -> io::Result<()> {
        let parent = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("record file has no folder"))?;
        std::fs::create_dir_all(parent)?;
        // Rewritten for every trashed item, so it is not flushed each time.
        crate::config::write_cache_at(&self.path, &serde_json::to_vec(records)?)
    }

    fn update(&self, change: impl FnOnce(&mut Vec<Record>)) -> io::Result<()> {
        let _guard = WRITE.lock().unwrap_or_else(|poison| poison.into_inner());
        let mut records = self.load();
        change(&mut records);
        // Forget items that have left the trash (emptied, restored elsewhere).
        records.retain(|record| std::fs::symlink_metadata(&record.trashed).is_ok());
        let excess = records.len().saturating_sub(MAX_RECORDS);
        records.drain(..excess);
        self.save(&records)
    }

    pub fn add(&self, record: Record) -> io::Result<()> {
        self.update(|records| {
            records.retain(|existing| existing.trashed != record.trashed);
            records.push(record);
        })
    }

    pub fn remove(&self, trashed: &Path) -> io::Result<()> {
        self.update(|records| records.retain(|record| record.trashed != trashed))
    }
}

/// Where macOS puts `path` when it is trashed: its own volume's trash, which
/// on the home volume is the one in `home`.
pub fn trash_folder(path: &Path, home: &Path) -> io::Result<PathBuf> {
    let parent = std::fs::canonicalize(path.parent().unwrap_or(path))?;
    let device = std::fs::metadata(&parent)?.dev();
    if std::fs::metadata(home)?.dev() == device {
        return Ok(home.join(".Trash"));
    }
    let on_volume = |folder: &&Path| std::fs::metadata(folder).is_ok_and(|m| m.dev() == device);
    let volume = parent.ancestors().take_while(on_volume).last();
    // SAFETY: getuid has no preconditions and cannot fail.
    let user = unsafe { libc::getuid() };
    Ok(volume
        .unwrap_or(&parent)
        .join(".Trashes")
        .join(user.to_string()))
}

/// Trash `path` with `trash`, then record where it landed in `trash_dir`.
/// The deletion result is authoritative: an item that cannot be found or
/// recorded is still trashed, only without an in-app restore destination
/// (`None`).
pub fn trash_recorded(
    path: &Path,
    trash_dir: &Path,
    store: &Store,
    trash: impl FnOnce(&Path) -> Result<(), AppError>,
) -> Result<Option<Record>, AppError> {
    let before = std::fs::symlink_metadata(path)?;
    // Restore walks folders without following symlinks, so record the
    // resolved folder (macOS `/tmp` is `/private/tmp`), keeping the leaf.
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(AppError::InvalidPath(path.display().to_string()));
    };
    let original = std::fs::canonicalize(parent)?.join(name);
    trash(path)?;
    let landed = std::fs::read_dir(trash_dir).ok().and_then(|entries| {
        entries
            .flatten()
            .map(|entry| entry.path())
            .find_map(|candidate| {
                std::fs::symlink_metadata(&candidate)
                    .ok()
                    .filter(|meta| meta.dev() == before.dev() && meta.ino() == before.ino())
                    .map(|meta| (candidate, meta))
            })
    });
    Ok(landed.map(|(trashed, landed)| {
        let record = Record {
            trashed,
            original,
            device: landed.dev(),
            inode: landed.ino(),
            changed_seconds: landed.ctime(),
            changed_nanos: landed.ctime_nsec(),
            deleted_at: chrono::Local::now().to_rfc3339(),
        };
        if let Err(error) = store.add(record.clone()) {
            log::warn!(
                "Trashed {}, but its origin was not recorded: {error}",
                path.display()
            );
        }
        record
    }))
}

/// Move the recorded item back to its original path. Refuses a changed item,
/// a missing original folder and an occupied destination without effects.
pub fn restore(record: &Record, store: &Store) -> Result<(), AppError> {
    let current = std::fs::symlink_metadata(&record.trashed)?;
    if !record.matches(&current) {
        return Err(AppError::Other(
            "The item in the Trash changed since it was listed; nothing was restored".into(),
        ));
    }
    let (Some(source_parent), Some(source_name)) =
        (record.trashed.parent(), record.trashed.file_name())
    else {
        return Err(AppError::InvalidPath(record.trashed.display().to_string()));
    };
    let (Some(target_parent), Some(target_name)) =
        (record.original.parent(), record.original.file_name())
    else {
        return Err(AppError::InvalidPath(record.original.display().to_string()));
    };
    let target_directory = Directory::open(target_parent).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            AppError::NotFound(format!(
                "The original folder {} no longer exists or its drive is not mounted. Restore or recreate that folder first.",
                target_parent.display()
            ))
        } else {
            error.into()
        }
    })?;
    Directory::open(source_parent)?
        .rename_to(source_name, &target_directory, target_name)
        .map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                AppError::AlreadyExists(format!(
                    "{} already exists. Rename or move it, then restore again.",
                    record.original.display()
                ))
            } else {
                error.into()
            }
        })?;
    if let Err(error) = store.remove(&record.trashed) {
        log::warn!(
            "Restored {}, but its record was not removed: {error}",
            record.original.display()
        );
    }
    Ok(())
}
