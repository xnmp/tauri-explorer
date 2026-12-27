//! Several threads for work on trees of small files, where each file costs a
//! handful of system calls that a solid-state disk answers side by side. A
//! spinning disk answers them best in order, and what a network or FUSE mount
//! does with them is unknown, so both keep the one thread they had.

use super::native_directory::Directory;
use std::sync::atomic::{AtomicUsize, Ordering};

const MAX_THREADS: usize = 8;

/// Directories whose entries may be handed out at once. Each holds its
/// handles open, and one waiting for its entries takes on others' meanwhile,
/// so this bounds descriptors and stack alike.
const MAX_OPEN: usize = 32;

/// Threads for one operation; see [`for_storage_of`].
pub struct FanOut {
    pool: &'static rayon::ThreadPool,
    open: AtomicUsize,
}

/// A directory whose entries are handed out, until dropped.
pub struct Open<'a>(&'a AtomicUsize);

impl Drop for Open<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl FanOut {
    /// Runs `work`, whose rayon iterators then use these threads.
    pub fn run<T: Send>(&self, work: impl FnOnce() -> T + Send) -> T {
        self.pool.install(work)
    }

    /// Threads whatever the storage under the tests.
    #[cfg(test)]
    pub fn for_tests() -> Self {
        static POOL: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
        Self {
            pool: POOL.get_or_init(|| {
                rayon::ThreadPoolBuilder::new()
                    .num_threads(4)
                    .build()
                    .unwrap()
            }),
            open: AtomicUsize::new(0),
        }
    }

    /// Leave to hand out one more directory's entries; without it the caller
    /// goes through them itself.
    pub fn open(&self) -> Option<Open<'_>> {
        let open = Open(&self.open);
        (self.open.fetch_add(1, Ordering::Relaxed) < MAX_OPEN).then_some(open)
    }
}

/// Threads for work in all of `directories`, when each is on solid-state
/// storage or in memory.
pub fn for_storage_of(directories: &[&Directory]) -> Option<FanOut> {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    if !directories.iter().all(|d| answers_side_by_side(d)) {
        return None;
    }
    let pool = POOL
        .get_or_init(|| {
            let threads = std::thread::available_parallelism().map_or(1, usize::from);
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads.min(MAX_THREADS))
                .thread_name(|i| format!("file-tree-{i}"))
                // Trees are walked by recursion, up to 256 folders deep.
                .stack_size(16 * 1024 * 1024)
                .build()
                .ok()
        })
        .as_ref()?;
    Some(FanOut {
        pool,
        open: AtomicUsize::new(0),
    })
}

#[cfg(not(target_os = "linux"))]
fn answers_side_by_side(_: &Directory) -> bool {
    false
}

#[cfg(target_os = "linux")]
fn answers_side_by_side(directory: &Directory) -> bool {
    let Ok(Some(mount)) = directory.mount_id() else {
        return false;
    };
    std::fs::read_to_string("/proc/self/mountinfo")
        .is_ok_and(|table| mount_is_solid_state(&table, mount, rotational))
}

/// Whether mount `id` of `table` is in memory or on a device that is not
/// `rotational`. The device comes from the mount's source, since a btrfs
/// mount reports a device number of its own.
#[cfg(target_os = "linux")]
fn mount_is_solid_state(
    table: &str,
    id: u64,
    rotational: impl Fn(&std::path::Path) -> Option<bool>,
) -> bool {
    let id = id.to_string();
    let Some(line) = table.lines().find(|l| l.split(' ').next() == Some(&id)) else {
        return false;
    };
    let mut described = line.split(' ').skip_while(|field| *field != "-").skip(1);
    let (Some(filesystem), Some(source)) = (described.next(), described.next()) else {
        return false;
    };
    let source = super::drives::decode_mountinfo_field(source);
    filesystem == "tmpfs"
        || (source.starts_with("/dev/") && rotational(source.as_ref()) == Some(false))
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

    #[test]
    fn only_solid_state_and_memory_get_more_threads() {
        let table = "\
21 1 259:6 / / rw,relatime shared:1 - ext4 /dev/ssd rw
22 21 0:40 /@home /home rw shared:2 master:1 - btrfs /dev/mapper/my\\040ssd rw,subvol=/@home
23 21 8:1 / /mnt/disk rw - ext4 /dev/disk rw
24 21 0:50 / /mnt/nas rw - nfs4 nas:/export rw
25 21 0:51 / /run/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw
26 21 0:52 / /dev/shm rw - tmpfs tmpfs rw
27 21 8:2 / /mnt/gone rw - ext4 /dev/gone rw
28 21 8:2 / /mnt/cut rw - ext4
";
        let rotational = |source: &std::path::Path| match source.to_str().unwrap() {
            "/dev/ssd" | "/dev/mapper/my ssd" => Some(false),
            "/dev/disk" => Some(true),
            _ => None,
        };
        let fast: Vec<u64> = (20..30)
            .filter(|&id| mount_is_solid_state(table, id, rotational))
            .collect();
        assert_eq!(fast, [21, 22, 26]);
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
