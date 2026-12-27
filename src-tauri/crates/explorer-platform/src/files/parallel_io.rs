//! Several threads for work on trees of small files, where each file costs a
//! handful of system calls that a solid-state disk answers side by side. A
//! spinning disk answers them best in order, and what a network or FUSE mount
//! does with them is unknown, so both keep the one thread they had.

#[cfg(unix)]
use super::native_directory::Directory;
#[cfg(target_os = "linux")]
use super::trash_mounts::{Mount, MountSnapshot};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex, MutexGuard, PoisonError,
};

/// Directories whose entries may be handed out at once. Each holds its
/// handles open, and one waiting for its entries takes on others' meanwhile,
/// so with [`FanOut::alone`] this bounds descriptors and stack alike.
const MAX_OPEN: usize = 128;

#[cfg(any(target_os = "linux", windows))]
const MAX_THREADS: usize = 8;

/// One operation's threads; see [`for_storage_of`]. They are its own, so
/// that no operation waits for another's work.
pub struct FanOut {
    pool: rayon::ThreadPool,
    open: AtomicUsize,
    alone: Mutex<()>,
}

/// A directory whose entries are handed out, until dropped.
pub struct Open<'a>(&'a AtomicUsize);

impl Drop for Open<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl FanOut {
    #[cfg(any(target_os = "linux", windows))]
    fn for_this_machine() -> Option<Self> {
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        Self::new(threads.min(MAX_THREADS))
    }

    #[cfg(any(test, target_os = "linux", windows))]
    fn new(threads: usize) -> Option<Self> {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("file-tree-{i}"))
            // Trees are walked by recursion, as deep as a path can be.
            .stack_size(16 * 1024 * 1024)
            .build()
            .ok()?;
        Some(Self {
            pool,
            open: AtomicUsize::new(0),
            alone: Mutex::new(()),
        })
    }

    /// Runs `work`, whose rayon iterators then use these threads.
    pub fn run<T: Send>(&self, work: impl FnOnce() -> T + Send) -> T {
        self.pool.install(work)
    }

    /// Threads whatever the storage under the tests.
    #[cfg(test)]
    pub fn for_tests() -> Self {
        Self::new(4).unwrap()
    }

    /// Leave to hand out one more directory's entries.
    pub fn open(&self) -> Option<Open<'_>> {
        let open = Open(&self.open);
        (self.open.fetch_add(1, Ordering::Relaxed) < MAX_OPEN).then_some(open)
    }

    /// Without [`Self::open`], a tree that holds descriptors for each of its
    /// levels is gone through by one thread at a time, handing out nothing.
    #[cfg_attr(windows, allow(dead_code))]
    pub fn alone(&self) -> MutexGuard<'_, ()> {
        self.alone.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Threads for work in all of `directories`, when each is on solid-state
/// storage or in memory.
#[cfg(target_os = "linux")]
pub fn for_storage_of(directories: &[&Directory]) -> Option<FanOut> {
    let mounts = MountSnapshot::read().ok()?;
    let answers_side_by_side = |directory: &&Directory| {
        let id = directory.mount_id().ok().flatten();
        let mut mounts = mounts.mounts().iter();
        mounts
            .find(|mount| Some(mount.id) == id)
            .is_some_and(|mount| is_solid_state(mount, rotational))
    };
    if !directories.iter().all(answers_side_by_side) {
        return None;
    }
    FanOut::for_this_machine()
}

#[cfg(all(unix, not(target_os = "linux")))]
pub fn for_storage_of(_: &[&Directory]) -> Option<FanOut> {
    None
}

/// Threads for work in all of `folders`, when Windows says of each one's local
/// drive that it has no seek penalty.
#[cfg(windows)]
pub fn for_folders(folders: &[&std::path::Path]) -> Option<FanOut> {
    folders
        .iter()
        .all(|folder| seek_penalty(folder).is_ok_and(|penalty| !penalty))
        .then(FanOut::for_this_machine)
        .flatten()
}

/// Elsewhere [`for_storage_of`] answers for the walks that use threads.
#[cfg(not(windows))]
pub fn for_folders(_: &[&std::path::Path]) -> Option<FanOut> {
    None
}

/// What the drive `folder` is really on, past links and `subst`, says of
/// itself. A network share has no volume to ask, so it is an error.
#[cfg(windows)]
fn seek_penalty(folder: &std::path::Path) -> std::io::Result<bool> {
    use super::windows_io::io_error;
    use std::{
        ffi::OsString,
        fs::{File, OpenOptions},
        io,
        mem::size_of,
        os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
        ptr,
    };
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            GetFinalPathNameByHandleW, FILE_FLAG_BACKUP_SEMANTICS, VOLUME_NAME_GUID,
        },
        System::{
            Ioctl::{
                PropertyStandardQuery, StorageDeviceSeekPenaltyProperty,
                DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY,
                STORAGE_PROPERTY_QUERY,
            },
            IO::DeviceIoControl,
        },
    };

    // Asking about a drive needs no right to read it.
    let open = |path: &std::path::Path| -> io::Result<File> {
        OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(path)
    };
    let folder = open(folder)?;
    let mut name = vec![0u16; 32 * 1024];
    // SAFETY: the handle is open and the buffer is writable at its full length.
    let length = unsafe {
        GetFinalPathNameByHandleW(HANDLE(folder.as_raw_handle()), &mut name, VOLUME_NAME_GUID)
    } as usize;
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    // `\\?\Volume{...}\folder`: the volume is what the brace ends.
    let end = name[..length.min(name.len())]
        .iter()
        .position(|unit| *unit == u16::from(b'}'))
        .ok_or(io::ErrorKind::Unsupported)?;
    let volume = open(OsString::from_wide(&name[..=end]).as_ref())?;
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut answer = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let mut returned = 0;
    // SAFETY: both structures live through this synchronous call and are
    // passed with their own sizes.
    unsafe {
        DeviceIoControl(
            HANDLE(volume.as_raw_handle()),
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(ptr::from_ref(&query).cast()),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(ptr::from_mut(&mut answer).cast()),
            size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
            Some(&mut returned),
            None,
        )
    }
    .map_err(io_error)?;
    if (returned as usize) < size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(answer.IncursSeekPenalty)
}

/// Whether `mount` is in memory or on a device that is not `rotational`. The
/// device comes from the mount's source, since a btrfs mount reports a device
/// number of its own.
#[cfg(target_os = "linux")]
fn is_solid_state(mount: &Mount, rotational: impl Fn(&std::path::Path) -> Option<bool>) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let filesystem = mount.filesystem.as_bytes();
    filesystem == b"tmpfs"
        || (!filesystem.starts_with(b"fuse")
            && mount.source.starts_with("/dev")
            && rotational(&mount.source) == Some(false))
}

/// What the kernel says of the disk that block device `source` is on.
#[cfg(target_os = "linux")]
fn rotational(source: &std::path::Path) -> Option<bool> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let metadata = std::fs::metadata(source).ok()?;
    if !metadata.file_type().is_block_device() {
        return None;
    }
    let device = metadata.rdev();
    let block = std::path::PathBuf::from(format!(
        "/sys/dev/block/{}:{}",
        libc::major(device),
        libc::minor(device)
    ));
    // A partition's queue is its disk's.
    ["queue/rotational", "../queue/rotational"]
        .iter()
        .find_map(|file| std::fs::read_to_string(block.join(file)).ok())
        .map(|value| value.trim() != "0")
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// A big copy must not hold up a small delete started after it.
    #[test]
    fn an_operation_does_not_wait_for_another() {
        let temporary = tempfile::tempdir().unwrap();
        let directory = Directory::open(temporary.path()).unwrap();
        let Some(long) = for_storage_of(&[&directory]) else {
            return; // The temp folder is on a spinning disk.
        };
        let (finish, finished) = std::sync::mpsc::channel::<()>();
        let finished = Mutex::new(finished);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                long.run(|| {
                    rayon::broadcast(|_| {
                        let _ = finished.lock().unwrap().recv();
                    })
                })
            });
            let (done, short) = std::sync::mpsc::channel();
            scope.spawn(move || {
                let directory = Directory::open(temporary.path()).unwrap();
                for_storage_of(&[&directory]).unwrap().run(|| ());
                done.send(()).unwrap();
            });
            let short = short.recv_timeout(std::time::Duration::from_secs(5));
            drop(finish);
            short.expect("the second operation waited for the first");
        });
    }

    #[test]
    fn only_solid_state_and_memory_get_more_threads() {
        let rotational = |source: &std::path::Path| match source.to_str().unwrap() {
            "/dev/ssd" => Some(false),
            "/dev/disk" => Some(true),
            _ => None,
        };
        let fast = |filesystem: &str, source: &str| {
            let mount = Mount {
                id: 1,
                parent_id: 0,
                root: "/".into(),
                mount_point: "/mnt".into(),
                filesystem: filesystem.into(),
                source: source.into(),
            };
            is_solid_state(&mount, rotational)
        };
        assert!(fast("ext4", "/dev/ssd"));
        assert!(fast("tmpfs", "tmpfs"));
        assert!(!fast("ext4", "/dev/disk"));
        assert!(!fast("ext4", "/dev/gone"));
        assert!(!fast("nfs4", "nas:/export"));
        assert!(!fast("fuse.gvfsd-fuse", "gvfsd-fuse"));
        assert!(!fast("fuseblk", "/dev/ssd"));
    }

    #[test]
    fn so_many_directories_are_handed_out_at_once() {
        let fan_out = FanOut::for_tests();
        let mut open: Vec<_> = (0..MAX_OPEN).map(|_| fan_out.open().unwrap()).collect();
        assert!(fan_out.open().is_none());
        assert!(fan_out.open().is_none());
        open.pop();
        assert!(fan_out.open().is_some());
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use std::path::Path;

    /// Whatever the drive under the temp folder is. Some virtual ones do not
    /// know the question.
    #[test]
    fn a_local_drive_is_asked_whether_it_seeks() {
        const INVALID_FUNCTION: i32 = 1;
        const GEN_FAILURE: i32 = 31;
        const NOT_SUPPORTED: i32 = 50;
        let temporary = tempfile::tempdir().unwrap();
        let answer = seek_penalty(temporary.path());
        println!("seek penalty: {answer:?}");
        let threads = for_folders(&[temporary.path()]).is_some();
        match answer {
            Ok(penalty) => assert_eq!(threads, !penalty),
            Err(error) => {
                assert!(!threads);
                let code = error.raw_os_error();
                let unknown = [INVALID_FUNCTION, GEN_FAILURE, NOT_SUPPORTED];
                assert!(unknown.map(Some).contains(&code), "{error}");
            }
        }
    }

    #[test]
    fn a_share_and_a_missing_folder_get_no_threads() {
        let temporary = tempfile::tempdir().unwrap();
        assert!(for_folders(&[&temporary.path().join("missing")]).is_none());

        // The same folder through the machine's own administrative share,
        // which only an administrator can open.
        let real = std::fs::canonicalize(temporary.path()).unwrap();
        let real = real.to_str().unwrap().trim_start_matches(r"\\?\");
        let share = format!(r"\\localhost\{}", real.replacen(':', "$", 1));
        if std::fs::metadata(&share).is_ok() {
            println!("asked a share");
            seek_penalty(Path::new(&share)).unwrap_err();
        }
    }
}
