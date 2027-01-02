//! Recycling by one rename (#2578).
//!
//! `IFileOperation` goes through a folder's whole tree to recycle it, which
//! on a spinning drive takes minutes. The Recycle Bin itself is a folder on
//! the item's own volume, `X:\$Recycle.Bin\<user's SID>`, holding a payload
//! and a record per item ([`super::recycle_record`]), so an item can go there
//! by one rename, whatever its size.
//!
//! [`Recycler::delete`] takes that way only where everything about it can be
//! proved beforehand, and leaves everything else to the Shell
//! ([`super::windows_restore::delete_item`]) with nothing changed. The order
//! makes an interruption harmless: the record is on disk before the item
//! moves, and the rename is a single step of the file system, so an item is
//! always either in its old place or in the bin with its record.
//!
//! No undo depends on which way was taken: both leave the same kind of item,
//! and its receipt is the same Shell parsing name.
use super::{
    file_identity,
    native_directory::Directory,
    object_id::ObjectId,
    recycle_record::{filetime, Record},
    trash_artifact::{TrashArtifact, TrashSuccess},
    windows_io::io_error,
    windows_paths::reserved_device,
    windows_restore::{delete_item, shell_filesystem_name, StaApartment, WindowsPathKey},
};
use crate::error::AppError;
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Write as _},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::Arc,
    time::SystemTime,
};
use windows::{
    core::{s, w, PCWSTR},
    Win32::{
        Foundation::{ERROR_SHARING_VIOLATION, HANDLE},
        Storage::FileSystem::{
            GetDriveTypeW, GetFinalPathNameByHandleW, GetVolumeInformationW,
            GetVolumeNameForVolumeMountPointW, DELETE, FILE_ACCESS_RIGHTS, FILE_ATTRIBUTE_OFFLINE,
            FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ, FILE_WRITE_DATA, VOLUME_NAME_DOS,
        },
        System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
        UI::Shell::{
            PathFindExtensionW, SHChangeNotify, SHGetSetSettings, SHQueryRecycleBinW, SHCNE_DELETE,
            SHCNE_ID, SHCNE_RMDIR, SHCNE_UPDATEDIR, SHCNF_PATHW, SHELLSTATEW, SHQUERYRBINFO,
            SSF_NOCONFIRMRECYCLE,
        },
    },
};

/// `GetDriveTypeW`'s answer for a drive that stays in the machine, which an
/// external hard disk also gives.
const DRIVE_FIXED: u32 = 3;
/// The Shell cannot restore to a longer path.
const MAX_PATH: usize = 260;

/// Known folders are marked read-only or system; the Shell has rules for them.
const KNOWN_FOLDER: u32 = FILE_ATTRIBUTE_READONLY.0 | FILE_ATTRIBUTE_SYSTEM.0;

/// Why the item was not renamed. Nothing was changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Declined {
    reason: String,
    /// The Shell must not have it either: the path names another item by now,
    /// or something in the folder is in use, which the Shell finds out only
    /// halfway through (#2606).
    settled: bool,
}

impl<T: Into<String>> From<T> for Declined {
    fn from(reason: T) -> Self {
        Self {
            reason: reason.into(),
            settled: false,
        }
    }
}

impl Declined {
    fn in_use(path: &Path) -> Self {
        Self {
            reason: format!(
                "{} is in use. Close the program that uses it, then try again",
                path.display()
            ),
            settled: true,
        }
    }
}

impl std::fmt::Display for Declined {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

/// One batch's deletions, on its own Shell thread.
pub struct Recycler {
    pub(super) apartment: StaApartment,
    /// By drive letter. Errors are kept too: a batch asks once.
    bins: HashMap<u8, Result<Bin, Declined>>,
}

/// A volume's Recycle Bin for this user.
pub struct Bin {
    folder: Directory,
    path: PathBuf,
    /// Bytes the bin may hold and holds, the latter as of the batch's start
    /// and with what the batch added.
    capacity: u64,
    used: u64,
}

impl Recycler {
    pub fn new() -> Result<Self, AppError> {
        Ok(Self {
            apartment: StaApartment::new()?,
            bins: HashMap::new(),
        })
    }

    /// Moves `path` to the Recycle Bin, by a rename where that is safe.
    pub fn delete(&mut self, path: &Path) -> Result<TrashSuccess, AppError> {
        match self.rename_into_bin(path) {
            Ok(success) => Ok(success),
            Err(declined) if declined.settled => {
                Err(AppError::Other(format!("Nothing was deleted: {declined}")))
            }
            Err(reason) => {
                log::debug!("The Shell recycles an item: {reason}");
                self.count_in(path);
                delete_item(&self.apartment, path)
            }
        }
    }

    /// Keeps a bin's size true over what the Shell is about to put there.
    /// Asking the Shell again after each item would take longer the more the
    /// bin holds, so that is left for folders.
    fn count_in(&mut self, path: &Path) {
        let Some(letter) = drive_letter(path) else {
            return;
        };
        match (self.bins.get_mut(&letter), path.symlink_metadata()) {
            (Some(Ok(bin)), Ok(file)) if !file.is_dir() => {
                bin.used = bin.used.saturating_add(file.file_size());
            }
            (Some(Err(_)), _) => {}
            _ => {
                self.bins.remove(&letter);
            }
        }
    }

    /// The fast way alone. An `Err` changed nothing.
    pub fn rename_into_bin(&mut self, path: &Path) -> Result<TrashSuccess, Declined> {
        let letter = drive_letter(path).ok_or("not on a drive")?;
        // Cloud files hide what they are unless asked not to.
        let _exposed = Exposed::placeholders()?;
        let item = Item::seen(path)?;
        let bin = self
            .bins
            .entry(letter)
            .or_insert_with(|| Bin::of_drive(letter))
            .as_mut()
            .map_err(|reason| reason.clone())?;
        bin.take(item)
    }
}

pub(super) fn drive_letter(path: &Path) -> Option<u8> {
    match path.components().next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                Some(letter.to_ascii_uppercase())
            }
            _ => None,
        },
        _ => None,
    }
}

/// The root of drive `letter`, `X:\`, and the identity of its volume, if it is
/// a fixed NTFS one.
fn ntfs_volume(letter: u8) -> Result<(String, String), Declined> {
    let root = format!("{}:\\", letter as char);
    let root_z = wide(&root);
    let root_name = PCWSTR(root_z.as_ptr());
    // SAFETY: the name is NUL-terminated and outlives each call here, and
    // each buffer is passed with its length.
    if unsafe { GetDriveTypeW(root_name) } != DRIVE_FIXED {
        return Err("not a fixed local drive".into());
    }
    let mut file_system = [0u16; 32];
    unsafe { GetVolumeInformationW(root_name, None, None, None, None, Some(&mut file_system)) }
        .map_err(|error| format!("its volume is unknown: {error}"))?;
    if until_nul(&file_system) != wide_name("NTFS") {
        return Err("not NTFS".into());
    }
    // A `subst` drive has no volume of its own and fails here.
    let mut volume = [0u16; 64];
    unsafe { GetVolumeNameForVolumeMountPointW(root_name, &mut volume) }
        .map_err(|error| format!("not a volume: {error}"))?;
    let volume = String::from_utf16_lossy(until_nul(&volume));
    let id = volume
        .strip_prefix(r"\\?\Volume")
        .map(|id| id.trim_end_matches('\\'))
        .ok_or("its volume has no identity")?;
    Ok((root, id.to_string()))
}

/// This user's bin on the volume at `root`, open, and where it is.
fn own_folder(root: &str) -> Result<(Directory, PathBuf), Declined> {
    let sid = super::native_directory::user_sid()
        .map_err(|error| format!("the user is unknown: {error}"))?;
    let expected = PathBuf::from(root).join("$Recycle.Bin").join(sid);
    let folder = Directory::open_folder(&expected)
        .map_err(|error| format!("no Recycle Bin there yet: {error}"))?;
    // As the disk spells it, and not somewhere a link leads.
    let path = folder.final_path().map_err(|error| error.to_string())?;
    if !same_path(&path, &expected) {
        return Err("its Recycle Bin is a link".into());
    }
    Ok((folder, path))
}

/// Where this user's bin on drive `letter` is, whatever its settings.
pub(super) fn own_bin(letter: u8) -> Result<PathBuf, Declined> {
    let (root, _) = ntfs_volume(letter)?;
    own_folder(&root).map(|(_, path)| path)
}

impl Bin {
    /// The bin of drive `letter`, if the Shell has made one there and would
    /// put items in it.
    fn of_drive(letter: u8) -> Result<Self, Declined> {
        let (root, volume) = ntfs_volume(letter)?;
        let capacity = registry::capacity(&volume)?;
        if asks_first() {
            return Err("the user is to be asked first".into());
        }
        let (folder, path) = own_folder(&root)?;
        let root_z = wide(&root);
        let root_name = PCWSTR(root_z.as_ptr());
        let mut info = SHQUERYRBINFO {
            cbSize: size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: the name is NUL-terminated and outlives the call, as does
        // the structure, which tells its size.
        unsafe { SHQueryRecycleBinW(root_name, &mut info) }
            .map_err(|error| format!("its Recycle Bin's size is unknown: {error}"))?;
        let used = info.i64Size;
        Ok(Self {
            folder,
            path,
            capacity,
            used: u64::try_from(used).map_err(|_| "its Recycle Bin's size is unknown")?,
        })
    }

    fn take(&mut self, item: Item) -> Result<TrashSuccess, Declined> {
        let Item {
            parent,
            name,
            original,
            id,
            metadata,
        } = item;
        if same_path_or_inside(&original, self.path.parent().unwrap_or(&self.path)) {
            return Err("already in the Recycle Bin".into());
        }
        let extension = shell_extension(original.file_name().unwrap_or_default());
        let (size, below) = if metadata.is_dir() {
            tree(&original)?
        } else {
            (metadata.file_size(), 0)
        };
        // `\$R`, six letters and the extension.
        let payload = units(self.path.as_os_str()) + 9 + units(&extension);
        if units(original.as_os_str()).max(payload) + below + 1 > MAX_PATH {
            return Err("a path in it is too long for the Shell".into());
        }
        if self.used.saturating_add(size) > self.capacity {
            return Err("more than the Recycle Bin holds".into());
        }

        let record = Record {
            size,
            deleted_at: filetime(SystemTime::now()),
            path: original.as_os_str().encode_wide().collect(),
        }
        .encode()
        .ok_or("its path does not fit a record")?;
        let (payload, entry) = self.write_record(&record, &extension)?;
        // From here on the record is open without leave to delete it, so that
        // emptying the bin meanwhile cannot part it from its item.
        let moved =
            match identity(&original) {
                Ok(now) if now == id => parent.rename_to(&name, &self.folder, &payload).map_err(
                    |error| match held_file(&original, &metadata) {
                        Some(held) => Declined::in_use(&held),
                        None => format!("it could not be renamed: {error}").into(),
                    },
                ),
                _ => Err(Declined {
                    reason: "another item took its place meanwhile".into(),
                    settled: true,
                }),
            };
        if let Err(reason) = moved {
            entry.withdraw();
            return Err(reason);
        }
        drop(entry);
        self.used += size;

        let payload = self.path.join(payload);
        let removed = if metadata.is_dir() {
            SHCNE_RMDIR
        } else {
            SHCNE_DELETE
        };
        notify(removed, &original);
        notify(SHCNE_UPDATEDIR, &self.path);
        Ok(TrashSuccess {
            publication: None,
            artifact: Some(Arc::new(TrashArtifact::WindowsShell {
                parsing_name_utf16: plain(&payload).encode_wide().collect(),
            })),
            warning: None,
        })
    }

    /// Writes `record` to the disk under an unused name, and gives the name
    /// its item goes by.
    fn write_record(
        &self,
        record: &[u8],
        extension: &OsStr,
    ) -> Result<(OsString, Entry), Declined> {
        for _ in 0..8 {
            let id = random_id().map_err(|error| error.to_string())?;
            let name = |kind: &str| {
                let mut name = OsString::from(format!("${kind}{id}"));
                name.push(extension);
                name
            };
            let path = self.path.join(name("I"));
            let mut file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .share_mode(FILE_SHARE_READ.0)
                .open(&path)
            {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(format!("the Recycle Bin takes no record: {error}").into())
                }
                Ok(file) => file,
            };
            let written = file.write_all(record).and_then(|()| file.sync_all());
            let entry = Entry { file, path };
            if let Err(error) = written {
                entry.withdraw();
                return Err(format!("the record could not be written: {error}").into());
            }
            return Ok((name("R"), entry));
        }
        Err("no free name in the Recycle Bin".into())
    }
}

/// What is to be deleted, as far as it can be judged without its bin.
struct Item {
    parent: Directory,
    name: OsString,
    /// The record keeps the long name on the disk, not a short alias.
    original: PathBuf,
    id: ObjectId,
    metadata: Metadata,
}

impl Item {
    fn seen(path: &Path) -> Result<Self, Declined> {
        let name = path.file_name().ok_or("a drive's root")?;
        let parent = path.parent().ok_or("a drive's root")?;
        if leaves_shell_grammar(name) {
            return Err("a name the Shell cannot restore".into());
        }
        // Refuses a link or a cloud folder at any level.
        let parent = Directory::open(parent)
            .map_err(|error| format!("its folder does not open plainly: {error}"))?;
        let item = open_itself(path).map_err(|error| format!("it does not open: {error}"))?;
        let metadata = item.metadata().map_err(|error| error.to_string())?;
        // On a file, read-only is only an attribute.
        let marked = match metadata.is_dir() {
            true => KNOWN_FOLDER,
            false => FILE_ATTRIBUTE_SYSTEM.0,
        };
        if metadata.file_attributes() & marked != 0 {
            return Err("a system item".into());
        }
        refuse_special(metadata.file_attributes())?;
        if !metadata.is_dir() && may_run(path) {
            return Err("it is in use as a program".into());
        }
        let original = final_path(&item).map_err(|error| error.to_string())?;
        if !same_path(&original, path) || original.file_name().is_none() {
            return Err("it is not where its path says".into());
        }
        Ok(Self {
            parent,
            name: name.to_owned(),
            id: file_identity::of_file(&item).map_err(|error| error.to_string())?,
            original,
            metadata,
        })
    }
}

fn identity(path: &Path) -> io::Result<ObjectId> {
    file_identity::of_file(&open_itself(path)?)
}

/// Whether `path` may be a program or library that runs. Windows would rename
/// it all the same, where the Shell refuses to delete it. Nothing is written.
fn may_run(path: &Path) -> bool {
    let opened = OpenOptions::new()
        .access_mode(FILE_WRITE_DATA.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path);
    match opened {
        Ok(_) => false,
        Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32) => true,
        // One that cannot be written tells nothing.
        Err(_) => is_program(path),
    }
}

fn is_program(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        ["exe", "dll", "com", "scr"]
            .iter()
            .any(|program| extension.eq_ignore_ascii_case(program))
    })
}

/// Whether "Display delete confirmation dialog" is on, which is the Shell's
/// to show.
fn asks_first() -> bool {
    let mut state = SHELLSTATEW::default();
    // SAFETY: the function is Unicode only and fills a SHELLSTATEW, whatever
    // its declaration says; the structure outlives the call.
    unsafe { SHGetSetSettings(Some((&raw mut state).cast()), SSF_NOCONFIRMRECYCLE, false) };
    // The third flag of the structure is `fNoConfirmRecycle`.
    state._bitfield1 & 0b100 == 0
}

/// The extension with its dot as the Shell tells it, which puts it on the
/// bin's names: `.gitignore` is all extension, and `1. some title` has none.
fn shell_extension(name: &OsStr) -> OsString {
    let mut name: Vec<u16> = name.encode_wide().collect();
    name.push(0);
    // SAFETY: the name is NUL-terminated and outlives the answer, which points
    // into it.
    unsafe {
        let extension = PathFindExtensionW(PCWSTR(name.as_ptr()));
        OsString::from_wide(extension.as_wide())
    }
}

/// A record whose item is not in the bin yet.
struct Entry {
    file: File,
    path: PathBuf,
}

impl Entry {
    fn withdraw(self) {
        drop(self.file);
        if let Err(error) = fs::remove_file(&self.path) {
            log::warn!("A record without an item stays in the Recycle Bin: {error}");
        }
    }
}

/// What a folder holds, if all of it is plain local data, and how much longer
/// than its own the longest path in it is. Links count for nothing and are not
/// followed.
fn tree(root: &Path) -> Result<(u64, usize), Declined> {
    let mut size = 0u64;
    let mut longest = units(root.as_os_str());
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let unreadable = |error: io::Error| format!("a folder in it cannot be read: {error}");
        let above = units(folder.as_os_str()) + 1;
        for entry in fs::read_dir(&folder).map_err(unreadable)? {
            let entry = entry.map_err(unreadable)?;
            let name = entry.file_name();
            if leaves_shell_grammar(&name) || is_reserved(&name) {
                return Err("a name in it that the Shell cannot restore".into());
            }
            longest = longest.max(above + units(&name));
            // Both come with the listing; nothing more is read.
            let metadata = entry.metadata().map_err(unreadable)?;
            let kind = metadata.file_type();
            if kind.is_symlink_dir() {
                // A folder where another volume is mounted looks like a junction.
                let target = fs::read_link(entry.path()).map_err(unreadable)?;
                if crate::wire_path::encode_path(&target).contains("Volume{") {
                    return Err("another volume is mounted in it".into());
                }
            } else if kind.is_symlink_file() {
                // Its target stays.
            } else {
                refuse_special(metadata.file_attributes())?;
                if kind.is_dir() {
                    if metadata.file_attributes() & KNOWN_FOLDER != 0 {
                        return Err("a system folder in it".into());
                    }
                    folders.push(entry.path());
                } else if is_program(name.as_ref()) && may_run(&entry.path()) {
                    return Err(match is_held(&entry.path(), FILE_WRITE_DATA) {
                        true => Declined::in_use(&entry.path()),
                        false => "a program in it may be in use".into(),
                    });
                } else {
                    size = size.saturating_add(metadata.file_size());
                }
            }
        }
    }
    Ok((size, longest - units(root.as_os_str())))
}

/// The first file in the folder `root` that a program has open without leave
/// to delete it, which is why Windows would not rename the folder. Links are
/// not followed. An item that is no folder is left to the Shell, which either
/// takes the whole of it or nothing.
fn held_file(root: &Path, metadata: &Metadata) -> Option<PathBuf> {
    let mut folders = match metadata.is_dir() {
        true => vec![root.to_path_buf()],
        false => vec![],
    };
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(path);
                continue;
            }
            if is_held(&path, DELETE) {
                return Some(path);
            }
        }
    }
    None
}

/// Whether the way a program has `path` open, or runs it, denies `access`.
fn is_held(path: &Path, access: FILE_ACCESS_RIGHTS) -> bool {
    OpenOptions::new()
        .access_mode(access.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .is_err_and(|error| error.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32))
}

fn units(name: &OsStr) -> usize {
    name.encode_wide().count()
}

/// Links, cloud placeholders and whatever else a driver answers for.
pub(super) fn refuse_special(attributes: u32) -> Result<(), Declined> {
    let special = FILE_ATTRIBUTE_REPARSE_POINT.0
        | FILE_ATTRIBUTE_OFFLINE.0
        | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;
    if attributes & special != 0 {
        return Err("a link or a cloud file".into());
    }
    Ok(())
}

/// Windows shows a program cloud placeholders as plain files unless the
/// thread asks to see them.
pub(super) struct Exposed {
    set: SetCompatibility,
    before: i8,
}

type SetCompatibility = unsafe extern "system" fn(i8) -> i8;
const PHCM_EXPOSE_PLACEHOLDERS: i8 = 2;

impl Exposed {
    pub(super) fn placeholders() -> Result<Self, Declined> {
        let unknown = "this Windows does not tell cloud files apart";
        // SAFETY: ntdll is part of every process; the function has the type
        // that ntifs.h documents and changes only the calling thread.
        unsafe {
            let ntdll = GetModuleHandleW(w!("ntdll.dll")).map_err(|_| unknown)?;
            let set = GetProcAddress(ntdll, s!("RtlSetThreadPlaceholderCompatibilityMode"))
                .ok_or(unknown)?;
            let set: SetCompatibility = std::mem::transmute(set);
            let before = set(PHCM_EXPOSE_PLACEHOLDERS);
            if before < 0 {
                return Err(unknown.into());
            }
            Ok(Self { set, before })
        }
    }
}

impl Drop for Exposed {
    fn drop(&mut self) {
        // SAFETY: as when it was set; the guard stays on its thread.
        unsafe { (self.set)(self.before) };
    }
}

/// The bin's settings, as Explorer's Recycle Bin properties keep them.
mod registry {
    use super::{wide, Declined};
    use windows_sys::Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{
            RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD,
        },
    };

    const VOLUMES: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume";
    const POLICIES: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";

    /// Bytes the bin of `volume` (`{GUID}`) may hold.
    pub fn capacity(volume: &str) -> Result<u64, Declined> {
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for policy in ["NoRecycleFiles", "RecycleBinSize", "ConfirmFileDelete"] {
                if read(hive, POLICIES, policy)?.is_some() {
                    return Err("a policy governs the Recycle Bin".into());
                }
            }
        }
        let key = format!(r"{VOLUMES}\{volume}");
        admitted(
            read(HKEY_CURRENT_USER, &key, "NukeOnDelete")?,
            read(HKEY_CURRENT_USER, &key, "MaxCapacity")?,
        )
    }

    pub fn admitted(nuke: Option<u32>, megabytes: Option<u32>) -> Result<u64, Declined> {
        match (nuke, megabytes) {
            (Some(0), Some(megabytes)) => Ok(u64::from(megabytes) << 20),
            (Some(0) | None, _) => Err("the Recycle Bin's settings are unknown".into()),
            _ => Err("the drive deletes for good".into()),
        }
    }

    fn read(hive: HKEY, key: &str, value: &str) -> Result<Option<u32>, Declined> {
        let (key, value) = (wide(key), wide(value));
        let mut data = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: both names are NUL-terminated and outlive the call, and
        // `data` is a writable DWORD of `size` bytes.
        let status = unsafe {
            RegGetValueW(
                hive,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut data as *mut u32).cast(),
                &mut size,
            )
        };
        match status {
            ERROR_SUCCESS => Ok(Some(data)),
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
            _ => Err("the Recycle Bin's settings cannot be read".into()),
        }
    }
}

/// Opens `path` itself, not what a link there leads to.
pub(super) fn open_itself(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)
}

/// Where the open `file` is, with every name as the disk has it.
pub fn final_path(file: &File) -> io::Result<PathBuf> {
    let mut name = vec![0u16; 32 * 1024];
    // SAFETY: the handle is open and the buffer is writable at its full length.
    let length = unsafe {
        GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), &mut name, VOLUME_NAME_DOS)
    } as usize;
    if length == 0 || length > name.len() {
        return Err(io_error(windows::core::Error::from_thread()));
    }
    Ok(plain(OsString::from_wide(&name[..length]).as_ref()).into())
}

/// Without `\\?\` before a drive.
fn plain(path: &Path) -> OsString {
    let mut name = shell_filesystem_name(path);
    name.pop();
    OsString::from_wide(&name)
}

pub(super) fn same_path(left: &Path, right: &Path) -> bool {
    WindowsPathKey::new(left)
        .compare(&WindowsPathKey::new(right))
        .is_ok_and(|ordering| ordering.is_eq())
}

fn same_path_or_inside(path: &Path, folder: &Path) -> bool {
    path.ancestors().any(|above| same_path(above, folder))
}

/// `nul`, `aux.txt` and the like, which name a device for the Shell.
fn is_reserved(name: &OsStr) -> bool {
    reserved_device(&name.encode_wide().collect::<Vec<_>>())
}

/// The Shell drops a trailing dot or space, so it would look elsewhere.
fn leaves_shell_grammar(name: &OsStr) -> bool {
    let last = name.encode_wide().last();
    last == Some(u16::from(b'.')) || last == Some(u16::from(b' '))
}

fn random_id() -> io::Result<String> {
    const LETTERS: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut bytes = [0u8; 6];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(bytes
        .iter()
        .map(|byte| LETTERS[usize::from(byte % 32)] as char)
        .collect())
}

pub(super) fn notify(event: SHCNE_ID, path: &Path) {
    let name = shell_filesystem_name(path);
    // SAFETY: the name is NUL-terminated; the Shell copies it.
    unsafe { SHChangeNotify(event, SHCNF_PATHW, Some(name.as_ptr().cast()), None) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn wide_name(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn until_nul(units: &[u16]) -> &[u16] {
    &units[..units.iter().position(|u| *u == 0).unwrap_or(units.len())]
}

#[cfg(test)]
#[path = "../../test_support/windows_recycle.rs"]
pub(super) mod tests;
