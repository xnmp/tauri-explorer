//! Removing an item from the Recycle Bin with our own removal (#2599).
//!
//! The Shell goes through everything in a folder several times to purge it.
//! What an item in the bin consists of is known, though (`recycle_record.rs`):
//! the item itself, `$R…`, and its record, `$I…`. [`purge`] removes the two
//! where it can prove that this is what they are, and leaves everything else
//! to the Shell with nothing changed.
//!
//! The item goes before its record. The Shell lists a record as long as its
//! item exists, so what is left after an interruption can be purged again.
use super::{
    recycle_record::Record,
    trash_artifact::{TrashArtifact, TrashSuccess},
    windows_recycle::{
        drive_letter, notify, open_itself, own_bin, refuse_special, same_path, Declined, Exposed,
    },
    windows_removal::remove_tree,
    windows_restore::{self, StaApartment},
};
use crate::error::AppError;
use std::{
    ffi::OsString,
    fs,
    io::{self, Read as _},
    os::windows::{
        ffi::OsStringExt as _,
        fs::{FileTypeExt as _, MetadataExt as _, OpenOptionsExt as _},
    },
    path::{Path, PathBuf},
};
use windows::Win32::{
    Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT, UI::Shell::SHCNE_UPDATEDIR,
};

// In shlobj_core.h, but not in the crate's bindings.
windows::core::link!("shell32.dll" "system" fn SHUpdateRecycleBinIcon());

/// More than any record holds.
const LONGEST_RECORD: u64 = 128 * 1024;

/// An item of this user's bin, with its record.
struct Entry {
    item: PathBuf,
    is_folder: bool,
    record: PathBuf,
    bin: PathBuf,
}

/// Remove the exact Recycle Bin item, never its original path: by our own
/// removal where that is safe, else through the Shell.
pub fn purge_exact(
    apartment: &StaApartment,
    artifact: &TrashArtifact,
) -> Result<TrashSuccess, AppError> {
    if let TrashArtifact::WindowsShell { parsing_name_utf16 } = artifact {
        match purge(Path::new(&OsString::from_wide(parsing_name_utf16))) {
            Ok(done) => return done,
            Err(declined) => log::debug!("The Shell purges an item: {declined}"),
        }
    }
    windows_restore::purge_exact(apartment, artifact)
}

/// Removes the item the Shell calls `parsing_name`, which for one in the bin is
/// its path. `Err` leaves it to the Shell: nothing was changed.
fn purge(parsing_name: &Path) -> Result<Result<TrashSuccess, AppError>, Declined> {
    let entry = Entry::proved(parsing_name)?;
    let done = entry.remove();
    notify(SHCNE_UPDATEDIR, &entry.bin);
    // SAFETY: takes nothing.
    unsafe { SHUpdateRecycleBinIcon() };
    Ok(done)
}

impl Entry {
    fn proved(item: &Path) -> Result<Self, Declined> {
        let letter = drive_letter(item).ok_or("not on a drive")?;
        let name = item.file_name().and_then(|name| name.to_str());
        let id = name
            .and_then(|name| name.strip_prefix("$R"))
            .filter(|id| !id.is_empty())
            .ok_or("not named as an item of the Recycle Bin")?;
        // Cloud files hide what they are unless asked not to.
        let _exposed = Exposed::placeholders()?;
        let bin = own_bin(letter)?;
        if !item.parent().is_some_and(|parent| same_path(parent, &bin)) {
            return Err("not at the top of this user's Recycle Bin".into());
        }
        // From here on by the bin's own path, which no link is in.
        let entry = Self {
            item: bin.join(format!("$R{id}")),
            record: bin.join(format!("$I{id}")),
            is_folder: false,
            bin,
        };
        let metadata = open_itself(&entry.item)
            .and_then(|item| item.metadata())
            .map_err(|error| format!("it does not open: {error}"))?;
        refuse_special(metadata.file_attributes())?;
        if !is_record(&entry.record).map_err(|error| format!("its record: {error}"))? {
            return Err("it has no record".into());
        }
        Ok(Self {
            is_folder: metadata.is_dir(),
            ..entry
        })
    }

    fn remove(&self) -> Result<TrashSuccess, AppError> {
        let removed = match self.is_folder {
            true => remove_tree(&self.item),
            false => fs::remove_file(&self.item),
        };
        match removed {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                let what = format!("The item is still in the Recycle Bin: {error}");
                // A folder may have lost some of what was in it.
                return Err(match self.is_folder {
                    true => AppError::MutationUncertain(what),
                    false => AppError::Other(what),
                });
            }
            // Something inside it may have been what was not found.
            Err(_) if self.item.symlink_metadata().is_ok() => {
                let what = "The item changed while it was removed from the Recycle Bin";
                return Err(AppError::MutationUncertain(what.into()));
            }
            _ => {}
        }
        // Without its item the Shell does not list it.
        if let Err(error) = fs::remove_file(&self.record) {
            log::warn!("A record without an item stays in the Recycle Bin: {error}");
        }
        Ok(TrashSuccess::default())
    }
}

/// Whether `path` is a file, not a link, that holds a record.
fn is_record(path: &Path) -> io::Result<bool> {
    let kind = path.symlink_metadata()?.file_type();
    if kind.is_symlink_file() || !kind.is_file() {
        return Ok(false);
    }
    let mut bytes = Vec::new();
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?
        .take(LONGEST_RECORD)
        .read_to_end(&mut bytes)?;
    Ok(Record::decode(&bytes).is_some())
}

#[cfg(test)]
#[path = "../../test_support/windows_purge.rs"]
mod tests;
