//! Several threads for work on trees of small files, where each file costs a
//! handful of system calls that a solid-state disk answers side by side. A
//! spinning disk answers them best in order, and what a network or FUSE mount
//! does with them is unknown, so both keep the one thread they had.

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
    #[cfg(any(test, target_os = "linux"))]
    fn new(threads: usize) -> Option<Self> {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("file-tree-{i}"))
            // Trees are walked by recursion, up to 256 folders deep.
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
    pub fn alone(&self) -> MutexGuard<'_, ()> {
        self.alone.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Threads for work in all of `directories`, when each is on solid-state
/// storage or in memory.
#[cfg(target_os = "linux")]
pub fn for_storage_of(directories: &[&Directory]) -> Option<FanOut> {
    const MAX_THREADS: usize = 8;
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
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    FanOut::new(threads.min(MAX_THREADS))
}

#[cfg(not(target_os = "linux"))]
pub fn for_storage_of(_: &[&Directory]) -> Option<FanOut> {
    None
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
