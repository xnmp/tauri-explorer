//! Opened Unix directories provide one-component, handle-relative filesystem access.
//! Callers own policy (permissions, journals, retention); this module owns syscalls.
use std::{
    ffi::{CStr, CString, OsStr, OsString},
    fs::{File, Metadata},
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::OpenOptionsExt,
        },
    },
    path::{Component, Path, PathBuf},
};

use super::Directory;

impl Directory {
    pub fn open(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Directory path must be absolute",
            ));
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW)
            .open(Path::new("/"))?;
        let mut directory = Self { file };
        for component in path.components() {
            match component {
                Component::RootDir => {}
                Component::Normal(name) => directory = directory.open_existing(name)?,
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Directory path is not normalized",
                    ));
                }
            }
        }
        Ok(directory)
    }

    /// Walk like [`Self::open`] with search-only handles, so a writable but
    /// unreadable directory can still anchor `*at` namespace operations.
    /// The handle cannot enumerate entries.
    #[cfg(target_os = "linux")]
    pub fn open_searchable(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Directory path must be absolute",
            ));
        }
        let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW;
        let mut directory = Self {
            file: std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(flags)
                .open(Path::new("/"))?,
        };
        for component in path.components() {
            match component {
                Component::RootDir => {}
                Component::Normal(name) => directory = directory.open_relative(name, flags)?,
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Directory path is not normalized",
                    ));
                }
            }
        }
        Ok(directory)
    }

    /// The directory currently containing this one. Callers must verify its
    /// identity: `..` follows wherever the retained directory now resides.
    pub fn open_parent(&self) -> io::Result<Self> {
        self.open_raw(
            c"..",
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    }

    #[cfg(target_os = "linux")]
    fn open_relative(&self, name: &OsStr, flags: libc::c_int) -> io::Result<Self> {
        self.open_raw(&native_name(name)?, flags)
    }

    fn open_raw(&self, name: &CStr, flags: libc::c_int) -> io::Result<Self> {
        // SAFETY: name is terminated and the returned descriptor is uniquely owned.
        let descriptor = unsafe { libc::openat(self.file.as_raw_fd(), name.as_ptr(), flags) };
        if descriptor < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self {
                file: unsafe { File::from_raw_fd(descriptor) },
            })
        }
    }

    pub fn open_existing(&self, name: &OsStr) -> io::Result<Self> {
        let name = native_name(name)?;
        // SAFETY: name is terminated and the returned descriptor is uniquely owned.
        let descriptor = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            )
        };
        if descriptor < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self {
                file: unsafe { File::from_raw_fd(descriptor) },
            })
        }
    }

    pub fn create_file(&self, name: &OsStr) -> io::Result<File> {
        let name = native_name(name)?;
        // SAFETY: name is terminated and the returned descriptor is uniquely owned.
        let descriptor = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                0o600,
            )
        };
        if descriptor < 0 {
            return Err(io::Error::last_os_error());
        }
        let file = unsafe { File::from_raw_fd(descriptor) };
        restore_owner_access(&file, 0o600)?;
        Ok(file)
    }

    pub fn open_file(&self, name: &OsStr) -> io::Result<File> {
        let name = native_name(name)?;
        // SAFETY: name is terminated and the returned descriptor is uniquely owned.
        let descriptor = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            )
        };
        if descriptor < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(unsafe { File::from_raw_fd(descriptor) })
        }
    }

    pub fn metadata(&self) -> io::Result<Metadata> {
        self.file.metadata()
    }

    /// Distinguish bind mounts that expose the same device/inode. None means
    /// STATX_MNT_ID is unavailable here (see [`mount_id_unavailable`]).
    #[cfg(target_os = "linux")]
    pub fn mount_id(&self) -> io::Result<Option<u64>> {
        self.statx_mount_id(c"", libc::AT_EMPTY_PATH)
    }

    /// The mount of one entry, without following a final symlink. A lookup
    /// crosses into a mount, so a mount point reports the mounted root's id.
    #[cfg(target_os = "linux")]
    pub fn entry_mount_id(&self, name: &OsStr) -> io::Result<Option<u64>> {
        self.statx_mount_id(
            &native_name(name)?,
            libc::AT_SYMLINK_NOFOLLOW | libc::AT_NO_AUTOMOUNT,
        )
    }

    /// Whether an entry is the root of a mount other than this directory's.
    /// `rename(2)` refuses such an entry with EBUSY.
    #[cfg(target_os = "linux")]
    pub fn is_mount_root(&self, name: &OsStr) -> io::Result<bool> {
        use std::os::unix::fs::MetadataExt;
        #[allow(clippy::unnecessary_cast)] // st_dev's width differs across libc targets.
        let entry = MountIdentity {
            device: self.stat(name)?.st_dev as u64,
            mount: self.entry_mount_id(name)?,
        };
        let parent = MountIdentity {
            device: self.metadata()?.dev(),
            mount: self.mount_id()?,
        };
        Ok(entry.is_other_mount(parent))
    }

    #[cfg(target_os = "linux")]
    fn statx_mount_id(&self, name: &CStr, flags: libc::c_int) -> io::Result<Option<u64>> {
        let mut stat = std::mem::MaybeUninit::<libc::statx>::zeroed();
        // SAFETY: the owned descriptor and terminated name are valid for the
        // call; stat is writable storage for one statx record.
        let result = unsafe {
            libc::statx(
                self.file.as_raw_fd(),
                name.as_ptr(),
                flags,
                libc::STATX_MNT_ID,
                stat.as_mut_ptr(),
            )
        };
        if result == 0 {
            // SAFETY: successful statx initialized stat.
            let stat = unsafe { stat.assume_init() };
            return Ok((stat.stx_mask & libc::STATX_MNT_ID != 0).then_some(stat.stx_mnt_id));
        }
        let error = io::Error::last_os_error();
        if mount_id_unavailable(&error) {
            Ok(None)
        } else {
            Err(error)
        }
    }

    pub fn entry_exists(&self, name: &OsStr) -> io::Result<bool> {
        match self.stat(name) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub fn stat(&self, name: &OsStr) -> io::Result<libc::stat> {
        let name = native_name(name)?;
        let mut stat = std::mem::MaybeUninit::<libc::stat>::zeroed();
        // SAFETY: the descriptor is owned, name is terminated, and stat is writable.
        let result = unsafe {
            libc::fstatat(
                self.file.as_raw_fd(),
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful fstatat initialized stat.
        Ok(unsafe { stat.assume_init() })
    }

    /// Exclusive creation only. Existing directories require separate admission.
    pub fn create_directory(&self, name: &OsStr) -> io::Result<Self> {
        let directory = self.mkdir(name, 0o700)?;
        restore_owner_access(&directory.file, 0o700)?;
        Ok(directory)
    }

    /// Create ordinary user directories with the requested mode subject to umask.
    #[cfg(target_os = "linux")]
    pub fn create_directory_with_mode(&self, name: &OsStr, mode: libc::mode_t) -> io::Result<Self> {
        self.mkdir(name, mode)
    }

    /// Exclusive private creation without opening, for callers that must
    /// distinguish "not created" from "created but not opened". An error
    /// always means nothing was created.
    pub fn make_directory(&self, name: &OsStr) -> io::Result<()> {
        let native = native_name(name)?;
        // SAFETY: the descriptor and terminated name remain valid during mkdirat.
        if unsafe { libc::mkdirat(self.file.as_raw_fd(), native.as_ptr(), 0o700) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // Created: a failure to restore owner access cannot be returned as an
        // error, which would claim nothing exists. The caller opens and
        // verifies the directory, and reports it as residue if that fails.
        if let Err(error) = self
            .open_existing(name)
            .and_then(|directory| restore_owner_access(&directory.file, 0o700))
        {
            log::debug!("Could not restore owner access to a new private directory: {error}");
        }
        Ok(())
    }

    fn mkdir(&self, name: &OsStr, mode: libc::mode_t) -> io::Result<Self> {
        let native = native_name(name)?;
        // SAFETY: the descriptor and terminated name remain valid during mkdirat.
        if unsafe { libc::mkdirat(self.file.as_raw_fd(), native.as_ptr(), mode) } != 0 {
            return Err(io::Error::last_os_error());
        }
        self.open_existing(name)
    }

    pub fn rename_to(
        &self,
        source: &OsStr,
        target_directory: &Self,
        target: &OsStr,
    ) -> io::Result<()> {
        let source = native_name(source)?;
        let target = native_name(target)?;
        // SAFETY: owned descriptors and terminated names remain valid for the syscall.
        #[cfg(target_os = "linux")]
        let result = unsafe {
            libc::renameat2(
                self.file.as_raw_fd(),
                source.as_ptr(),
                target_directory.file.as_raw_fd(),
                target.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        #[cfg(target_os = "macos")]
        let result = unsafe {
            libc::renameatx_np(
                self.file.as_raw_fd(),
                source.as_ptr(),
                target_directory.file.as_raw_fd(),
                target.as_ptr(),
                libc::RENAME_EXCL,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// [`Self::rename_to`], also where the filesystem has no exclusive rename
    /// (an rclone mount, #2108). For entries that no recovery journal tracks:
    /// a journaled move probes for the exclusive rename and refuses without it.
    #[cfg(target_os = "linux")]
    pub fn rename_new(
        &self,
        source: &OsStr,
        target_directory: &Self,
        target: &OsStr,
    ) -> io::Result<()> {
        match self.rename_to(source, target_directory, target) {
            Err(error)
                if error.raw_os_error().is_some_and(
                    crate::files::recovery::move_capability_model::unsupported_exclusive_rename,
                ) =>
            {
                self.rename_reserved(source, target_directory, target)
            }
            result => result,
        }
    }

    /// Claims `target` with an exclusive create, then renames over that empty
    /// claim, so an entry that was there first is never replaced. A folder
    /// needs no claim: a plain rename refuses a file or a folder with contents.
    #[cfg(target_os = "linux")]
    pub(in crate::files) fn rename_reserved(
        &self,
        source: &OsStr,
        target_directory: &Self,
        target: &OsStr,
    ) -> io::Result<()> {
        let rename = || {
            let source = native_name(source)?;
            let target = native_name(target)?;
            // SAFETY: owned descriptors and terminated names remain valid for the syscall.
            let result = unsafe {
                libc::renameat(
                    self.file.as_raw_fd(),
                    source.as_ptr(),
                    target_directory.file.as_raw_fd(),
                    target.as_ptr(),
                )
            };
            if result == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        };
        if self.stat(source)?.st_mode & libc::S_IFMT == libc::S_IFDIR {
            if target_directory.entry_exists(target)? {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            return rename();
        }
        drop(target_directory.create_file(target)?);
        rename().inspect_err(|_| {
            let empty = target_directory
                .stat(target)
                .is_ok_and(|s| s.st_mode & libc::S_IFMT == libc::S_IFREG && s.st_size == 0);
            if empty {
                if let Err(error) = target_directory.unlink(target, false) {
                    log::warn!(
                        "Could not remove the claim on {}: {error}",
                        target.display()
                    );
                }
            }
        })
    }

    /// Whether the effective identity may unlink entries here: write and search
    /// on this retained descriptor, including ACLs and read-only mounts. Advisory
    /// preflight only; the later unlink still makes the authoritative decision.
    pub fn permits_entry_removal(&self) -> io::Result<()> {
        // SAFETY: the owned descriptor and constant terminated component are valid.
        let result = unsafe {
            libc::faccessat(
                self.file.as_raw_fd(),
                c".".as_ptr(),
                libc::W_OK | libc::X_OK,
                libc::AT_EACCESS,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// Does not follow a symlink. Directory removal must be requested explicitly.
    pub fn unlink(&self, name: &OsStr, directory: bool) -> io::Result<()> {
        let name = native_name(name)?;
        let flags = if directory { libc::AT_REMOVEDIR } else { 0 };
        // SAFETY: owned descriptor and terminated name remain valid during unlinkat.
        if unsafe { libc::unlinkat(self.file.as_raw_fd(), name.as_ptr(), flags) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// Enumerate through a fresh open description without buffering the directory.
    pub fn entries(&self) -> io::Result<Entries> {
        // SAFETY: the constant name is terminated and the descriptor is owned.
        let descriptor = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                c".".as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            )
        };
        if descriptor < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fdopendir takes ownership only on success.
        let stream = unsafe { libc::fdopendir(descriptor) };
        if stream.is_null() {
            let error = io::Error::last_os_error();
            // SAFETY: fdopendir failed; this function still owns the descriptor.
            unsafe { libc::close(descriptor) };
            return Err(error);
        }
        Ok(Entries {
            stream,
            finished: false,
        })
    }

    /// Bounded collection for callers whose whole namespace must be validated.
    pub fn names(&self, maximum: usize) -> io::Result<Vec<OsString>> {
        let mut names = Vec::new();
        for name in self.entries()? {
            let name = name?;
            if names.len() == maximum {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Directory exceeds its entry limit",
                ));
            }
            names.push(name);
        }
        Ok(names)
    }

    /// Read literal link text, including non-Unicode and dangling targets.
    pub fn read_link(&self, name: &OsStr, maximum: usize) -> io::Result<OsString> {
        let name = native_name(name)?;
        let limit = maximum.checked_add(1).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Link target budget overflows")
        })?;
        let mut bytes = vec![0; limit.min(128)];
        loop {
            // SAFETY: owned descriptor, terminated name and writable buffer remain valid.
            let length = unsafe {
                libc::readlinkat(
                    self.file.as_raw_fd(),
                    name.as_ptr(),
                    bytes.as_mut_ptr().cast(),
                    bytes.len(),
                )
            };
            if length < 0 {
                return Err(io::Error::last_os_error());
            }
            let length = length as usize;
            if length > maximum {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Link target exceeds its byte limit",
                ));
            }
            if length < bytes.len() {
                bytes.truncate(length);
                return Ok(OsString::from_vec(bytes));
            }
            bytes.resize(bytes.len().saturating_mul(2).min(limit), 0);
        }
    }

    /// Exclusive creation; the target text is data and is never resolved here.
    pub fn create_symlink(&self, name: &OsStr, target: &OsStr) -> io::Result<()> {
        let name = native_name(name)?;
        let target = CString::new(target.as_bytes()).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Link target contains a NUL byte",
            )
        })?;
        // SAFETY: the descriptor and both terminated strings remain valid for symlinkat.
        if unsafe { libc::symlinkat(target.as_ptr(), self.file.as_raw_fd(), name.as_ptr()) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub fn sync(&self) -> io::Result<()> {
        self.file.sync_all()
    }

    #[cfg(target_os = "linux")]
    pub fn path(&self) -> io::Result<PathBuf> {
        std::fs::read_link(format!("/proc/self/fd/{}", self.file.as_raw_fd()))
    }

    pub fn name_max(&self) -> io::Result<usize> {
        // SAFETY: fpathconf only reads the valid descriptor.
        let value = unsafe { libc::fpathconf(self.file.as_raw_fd(), libc::_PC_NAME_MAX) };
        if value < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(value as usize)
        }
    }
}

/// One independent native directory stream. An error ends iteration permanently.
pub struct Entries {
    stream: *mut libc::DIR,
    finished: bool,
}

impl Iterator for Entries {
    type Item = io::Result<OsString>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }
        loop {
            // SAFETY: errno is thread-local; this owner exclusively retains the stream.
            let entry = unsafe {
                #[cfg(target_os = "linux")]
                {
                    *libc::__errno_location() = 0;
                }
                #[cfg(target_os = "macos")]
                {
                    *libc::__error() = 0;
                }
                libc::readdir(self.stream)
            };
            if entry.is_null() {
                let error = io::Error::last_os_error();
                self.finished = true;
                return (error.raw_os_error() != Some(0)).then_some(Err(error));
            }
            // SAFETY: this readdir name remains terminated and valid until next().
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if !matches!(name, b"." | b"..") {
                return Some(Ok(OsString::from_vec(name.to_vec())));
            }
        }
    }
}

impl Drop for Entries {
    fn drop(&mut self) {
        // SAFETY: fdopendir transferred this uniquely owned stream to Entries.
        unsafe { libc::closedir(self.stream) };
    }
}

/// A mount identity observation: its device, and its mount id when the
/// kernel reports one.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug)]
struct MountIdentity {
    device: u64,
    mount: Option<u64>,
}

#[cfg(target_os = "linux")]
impl MountIdentity {
    /// Mount ids decide when both are known: a bind mount keeps its device.
    /// Otherwise only a device change reveals a mount, and a bind mount of the
    /// same filesystem stays undetectable.
    fn is_other_mount(self, parent: Self) -> bool {
        match (self.mount, parent.mount) {
            (Some(entry), Some(parent)) => entry != parent,
            _ => self.device != parent.device,
        }
    }
}

/// STATX_MNT_ID is unavailable rather than failed: an old kernel rejects
/// statx (ENOSYS) or its mask (EINVAL), and some seccomp profiles reject
/// statx itself (EPERM). Callers then fall back to device comparison instead
/// of refusing every operation that asks.
#[cfg(target_os = "linux")]
fn mount_id_unavailable(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::ENOSYS | libc::EINVAL | libc::EPERM)
    )
}

/// Creation modes are filtered by the process umask. Private storage requires
/// the owner access it requested, so restore only owner bits a umask removed
/// (for example umask 0277). Filesystems that synthesize modes, such as FAT or
/// CIFS, already report owner access and are never chmod-ed here.
#[allow(clippy::unnecessary_cast)] // Darwin mode_t is u16.
fn restore_owner_access(file: &File, requested: u32) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let owner = requested & 0o700;
    let mode = file.metadata()?.mode();
    if mode & owner == owner {
        return Ok(());
    }
    let restored = (mode & 0o7777) | owner;
    // SAFETY: the descriptor is owned by `file` for the duration of the call.
    if unsafe { libc::fchmod(file.as_raw_fd(), restored as libc::mode_t) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn native_name(name: &OsStr) -> io::Result<CString> {
    if !is_name(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected one filesystem name",
        ));
    }
    CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Name contains a NUL byte"))
}

pub fn is_name(name: &OsStr) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes != b"."
        && bytes != b".."
        && !bytes.contains(&b'/')
        && !bytes.contains(&0)
}

#[cfg(test)]
#[path = "../../../test_support/native_directory.rs"]
mod tests;
