//! Faults and power-loss snapshots around production filesystem boundaries.
//! SQLite retains real FULL-synchronous transactions. Entry durability and file
//! content durability are tracked independently, including partial writes. A
//! file created since its last sync has no durable object at all: a synced
//! directory entry cannot keep it, and a hard link to it shares that state
//! (#2053).
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
};
/// Native object identity (not path) so hard links and renames are recognised.
/// Mirrors the app's `files::model_file_identity` without depending on it.
#[cfg(unix)]
fn model_file_identity(path: &Path) -> std::io::Result<String> {
    use std::os::unix::fs::MetadataExt;
    let metadata = fs::File::open(path)?.metadata()?;
    Ok(format!("{}:{}", metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
fn model_file_identity(path: &Path) -> std::io::Result<String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let file = fs::File::open(path)?;
    // SAFETY: the handle is live for the call and the out-pointer is a valid
    // zeroed struct of the documented type.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(format!(
        "{}:{}:{}",
        info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
    ))
}

pub fn for_root(root: &Path) -> Arc<TestFs> {
    static ROOTS: OnceLock<Mutex<HashMap<PathBuf, Weak<TestFs>>>> = OnceLock::new();
    let mut roots = ROOTS.get_or_init(Default::default).lock().unwrap();
    roots.retain(|_, x| x.strong_count() > 0);
    if let Some(fs) = roots.get(root).and_then(Weak::upgrade) {
        return fs;
    }
    let fs = Arc::new(TestFs::default());
    fs.0.lock().unwrap().volatile = is_volatile(root);
    roots.insert(root.into(), Arc::downgrade(&fs));
    fs
}

/// Where a test profile's files live (#2047).
///
/// `Durable` is the ordinary temp directory, as every fixture used before
/// #2047, so on a disk-backed `TMPDIR` every production `fsync` and
/// FULL-synchronous SQLite commit pays its real cost. Any test that can call
/// [`TestFs::power_loss`] must use it. What survives a modelled power loss is
/// still decided by this oracle, so the tier is a policy boundary, not extra
/// assertion strength.
///
/// `Volatile` is for state-machine tests whose crashes are process deaths
/// (restart, injected checkpoint, rolled-back commit) and whose faults are
/// injected by this oracle. A process death never loses written data, so those
/// assertions cannot depend on `fsync` reaching the disk. On Linux the profile
/// lives on tmpfs (`/dev/shm`), where `fsync` returns without journal
/// commits; elsewhere, or when `/dev/shm` is unusable, it falls back to the
/// ordinary temp directory. Production code and its SQLite pragmas are the
/// same in both tiers. An oracle under a volatile profile refuses
/// `power_loss`, so a power-loss case can never run there unnoticed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Durable,
    Volatile,
}
/// A private test profile directory, removed on drop. See [`Tier`].
pub struct Profile {
    dir: tempfile::TempDir,
    /// Canonical path registered as volatile, removed again on drop.
    volatile: Option<PathBuf>,
}
impl Profile {
    pub fn new(tier: Tier) -> Self {
        let builder = || {
            let mut builder = tempfile::Builder::new();
            builder.prefix("te-profile.");
            builder
        };
        if tier == Tier::Durable {
            return Self {
                dir: builder().tempdir().unwrap(),
                volatile: None,
            };
        }
        let dir = tmpfs_dir(&builder()).unwrap_or_else(|| builder().tempdir().unwrap());
        let canonical = dunce::canonicalize(dir.path()).unwrap();
        volatile_roots().lock().unwrap().push(canonical.clone());
        Self {
            dir,
            volatile: Some(canonical),
        }
    }
    pub fn path(&self) -> &Path {
        self.dir.path()
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        if let Some(path) = &self.volatile {
            volatile_roots()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|p| p != path);
        }
    }
}
#[cfg(target_os = "linux")]
fn tmpfs_dir(builder: &tempfile::Builder) -> Option<tempfile::TempDir> {
    builder.tempdir_in("/dev/shm").ok()
}
#[cfg(not(target_os = "linux"))]
fn tmpfs_dir(_: &tempfile::Builder) -> Option<tempfile::TempDir> {
    None
}
fn volatile_roots() -> &'static Mutex<Vec<PathBuf>> {
    static VOLATILE: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();
    VOLATILE.get_or_init(Default::default)
}
fn is_volatile(root: &Path) -> bool {
    let root = dunce::canonicalize(root).unwrap_or_else(|_| root.into());
    volatile_roots()
        .lock()
        .unwrap()
        .iter()
        .any(|profile| root.starts_with(profile))
}

#[derive(Default)]
pub struct TestFs(Mutex<State>);
#[derive(Default)]
struct State {
    /// Set for roots under a [`Tier::Volatile`] profile.
    volatile: bool,
    checkpoint: Option<&'static str>,
    checkpoint_hits: BTreeMap<&'static str, u64>,
    unlink: bool,
    sync: bool,
    removed: BTreeMap<PathBuf, Vec<u8>>,
    removed_aliases: BTreeMap<PathBuf, (String, Vec<PathBuf>)>,
    entries: BTreeMap<PathBuf, Entry>,
    /// Durable contents of each written path; `None` while the file object
    /// created since the last barrier has never been synced.
    contents: BTreeMap<PathBuf, Option<Vec<u8>>>,
}
#[derive(Clone)]
enum Entry {
    Missing,
    Directory,
    File(Vec<u8>),
}
fn is_data_path(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == "stdout" || name == "stderr")
        || path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == "bytes" || name == "stages")
}
impl TestFs {
    pub fn crash_at(&self, name: &'static str) {
        self.0.lock().unwrap().checkpoint = Some(name);
    }
    pub fn checkpoint_hits(&self, name: &'static str) -> u64 {
        *self
            .0
            .lock()
            .unwrap()
            .checkpoint_hits
            .get(name)
            .unwrap_or(&0)
    }
    pub fn checkpoint(&self, name: &'static str) -> super::rules::Result<()> {
        let mut state = self.0.lock().unwrap();
        *state.checkpoint_hits.entry(name).or_default() += 1;
        if state.checkpoint == Some(name) {
            state.checkpoint = None;
            return Err(crate::error::AppError::Other(format!(
                "injected aggregate crash: {name}"
            )));
        }
        Ok(())
    }
    /// Call before a real creation or write. An absent entry may disappear even
    /// after its contents are synced until its parent directory is synced.
    pub fn before_mutation(&self, path: &Path) {
        let mut state = self.0.lock().unwrap();
        if path.is_dir() {
            return;
        }
        let content = path.exists().then(|| fs::read(path).unwrap_or_default());
        if content.is_none() {
            state.entries.entry(path.into()).or_insert(Entry::Missing);
        }
        state.contents.entry(path.into()).or_insert(content);
    }
    pub fn created(&self, path: &Path) {
        let mut state = self.0.lock().unwrap();
        state.entries.entry(path.into()).or_insert(Entry::Missing);
        state.contents.entry(path.into()).or_insert(None);
    }
    pub fn file_synced(&self, path: &Path) {
        self.0.lock().unwrap().contents.remove(path);
    }
    /// Call after `fs::hard_link(source, target)`. Both names reach one file
    /// object, so the target is exactly as durable as the source was: linking
    /// never flushes data, and an unsynced source leaves the target unsynced.
    pub fn linked(&self, source: &Path, target: &Path) {
        let mut state = self.0.lock().unwrap();
        match state.contents.get(source).cloned() {
            Some(content) => state.contents.insert(target.into(), content),
            None => state.contents.remove(target),
        };
    }
    pub fn before_rename(&self, source: &Path, target: &Path) {
        let mut state = self.0.lock().unwrap();
        for path in [source, target] {
            let entry = if path.is_dir() {
                Entry::Directory
            } else if let Ok(bytes) = fs::read(path) {
                Entry::File(bytes)
            } else {
                Entry::Missing
            };
            state.entries.entry(path.into()).or_insert(entry);
        }
    }
    pub fn possible_file_identity(&self, path: &Path) -> String {
        model_file_identity(path).unwrap_or_else(|_| {
            self.0
                .lock()
                .unwrap()
                .removed_aliases
                .get(path)
                .map(|(id, _)| id.clone())
                .unwrap_or_else(|| format!("path:{}", path.display()))
        })
    }
    pub fn unflushed_data_paths(&self) -> Vec<(PathBuf, u64)> {
        let state = self.0.lock().unwrap();
        let mut paths = BTreeMap::new();
        let contents = state
            .contents
            .iter()
            .map(|(path, bytes)| (path, bytes.as_deref().unwrap_or_default()));
        for (path, bytes) in state
            .removed
            .iter()
            .map(|(path, bytes)| (path, bytes.as_slice()))
            .chain(contents)
        {
            if is_data_path(path) {
                paths
                    .entry(path.clone())
                    .and_modify(|len: &mut u64| *len = (*len).max(bytes.len() as u64))
                    .or_insert(bytes.len() as u64);
            }
        }
        for (path, entry) in &state.entries {
            if let Entry::File(bytes) = entry {
                if is_data_path(path) {
                    paths
                        .entry(path.clone())
                        .and_modify(|len| *len = (*len).max(bytes.len() as u64))
                        .or_insert(bytes.len() as u64);
                }
            }
        }
        paths.into_iter().collect()
    }
    pub fn contains_unflushed_data(&self, bytes: &[u8]) -> bool {
        let state = self.0.lock().unwrap();
        state
            .removed
            .iter()
            .any(|(p, v)| is_data_path(p) && v == bytes)
            || state
                .contents
                .iter()
                .any(|(p, v)| is_data_path(p) && v.as_deref() == Some(bytes))
            || state
                .entries
                .iter()
                .any(|(p, v)| is_data_path(p) && matches!(v, Entry::File(v) if v == bytes))
    }
    pub fn faults(&self, unlink: bool, sync: bool) {
        let mut state = self.0.lock().unwrap();
        state.unlink = unlink;
        state.sync = sync;
    }
    pub fn unlink(&self, path: &Path) -> std::io::Result<()> {
        let mut state = self.0.lock().unwrap();
        if state.unlink {
            return Err(std::io::Error::other("injected unlink failure"));
        }
        let bytes = match state.contents.get(path) {
            Some(content) => content.clone(),
            None => fs::read(path).ok(),
        };
        // A never-synced file object cannot return, whatever its entry did.
        let newly_created = matches!(state.entries.get(path), Some(Entry::Missing))
            || matches!(state.contents.get(path), Some(None));
        let identity = model_file_identity(path).ok();
        let aliases = identity
            .as_ref()
            .map(|id| {
                fs::read_dir(path.parent().unwrap())
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| entry.ok())
                    .map(|e| e.path())
                    .filter(|other| {
                        other != path && model_file_identity(other).ok().as_ref() == Some(id)
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        fs::remove_file(path)?;
        if !newly_created {
            if let Some(identity) = identity {
                state
                    .removed_aliases
                    .entry(path.into())
                    .or_insert((identity, aliases));
            }
            if let Some(bytes) = bytes {
                state.removed.entry(path.into()).or_insert(bytes);
            }
        }
        Ok(())
    }
    pub fn sync(&self, dir: &Path) -> std::io::Result<()> {
        self.sync_in(dir, true)
    }
    /// Artifact cleanup faults do not inject a separate lifecycle-index fault.
    pub fn sync_lifecycle(&self, dir: &Path) -> std::io::Result<()> {
        self.sync_in(dir, false)
    }
    fn sync_in(&self, dir: &Path, inject: bool) -> std::io::Result<()> {
        let mut state = self.0.lock().unwrap();
        if inject && state.sync {
            return Err(std::io::Error::other("injected directory sync failure"));
        }
        crate::durable_dir::sync(dir)?;
        state.removed.retain(|p, _| p.parent() != Some(dir));
        state.removed_aliases.retain(|p, _| p.parent() != Some(dir));
        state.entries.retain(|p, _| p.parent() != Some(dir));
        state
            .contents
            .retain(|p, _| p.parent() != Some(dir) || p.exists());
        Ok(())
    }
    pub fn power_loss(&self) {
        // Checked before taking the state lock so the refusal cannot poison
        // the oracle for teardown.
        let volatile = self.0.lock().unwrap().volatile;
        assert!(
            !volatile,
            "power loss on a volatile test profile: a power-loss case must use Tier::Durable (#2047)"
        );
        let mut state = self.0.lock().unwrap();
        let entries = std::mem::take(&mut state.entries);
        // Discard absent-at-barrier descendants before their parents.
        for (path, entry) in entries.iter().rev() {
            if matches!(entry, Entry::Missing) {
                if path.is_dir() {
                    let _ = fs::remove_dir_all(path);
                } else {
                    let _ = fs::remove_file(path);
                }
            }
        }
        for (path, entry) in entries {
            match entry {
                Entry::Missing => {}
                Entry::Directory => {
                    fs::create_dir_all(path).unwrap();
                }
                Entry::File(bytes) => {
                    if let Some(parent) = path.parent() {
                        fs::create_dir_all(parent).unwrap();
                    }
                    fs::write(path, bytes).unwrap();
                }
            }
        }
        for (path, content) in std::mem::take(&mut state.contents) {
            if path.is_file() {
                match content {
                    Some(bytes) => fs::write(path, bytes).unwrap(),
                    None => fs::remove_file(path).unwrap(),
                }
            }
        }
        let aliases = std::mem::take(&mut state.removed_aliases);
        let mut restored_ids = BTreeMap::<String, String>::new();
        let mut restored_sources = BTreeMap::<String, PathBuf>::new();
        for (path, bytes) in std::mem::take(&mut state.removed) {
            let source = aliases.get(&path).and_then(|(identity, paths)| {
                if let Some(source) = restored_sources.get(identity) {
                    return Some(source);
                }
                let expected = restored_ids.get(identity).unwrap_or(identity);
                paths.iter().find(|p| {
                    model_file_identity(p).ok().as_ref() == Some(expected)
                        && fs::read(p).ok().as_ref() == Some(&bytes)
                })
            });
            if let Some(source) = source {
                fs::hard_link(source, &path).unwrap();
            } else {
                fs::write(&path, bytes).unwrap();
            }
            if let Some((old, _)) = aliases.get(&path) {
                restored_sources.entry(old.clone()).or_insert(path.clone());
                restored_ids.insert(old.clone(), model_file_identity(&path).unwrap());
            }
        }
        state.unlink = false;
        state.sync = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_durable_profile_store_can_lose_power() {
        let open = |profile: &Profile| {
            super::super::Store::open(
                profile.path().join("service-state"),
                super::super::model::Limits::default(),
            )
            .unwrap()
        };
        let durable = Profile::new(Tier::Durable);
        open(&durable).test_fs.power_loss();
        let volatile = Profile::new(Tier::Volatile);
        let store = open(&volatile);
        let refused =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| store.test_fs.power_loss()));
        assert!(refused.is_err(), "a volatile profile accepted power loss");
        // The refusal leaves the oracle usable for the rest of the test.
        store
            .test_fs
            .sync(&volatile.path().join("service-state"))
            .unwrap();
        drop(store);
        drop(volatile);
        // Unregistered on drop: a later store at an unrelated root is durable.
        let later = Profile::new(Tier::Durable);
        open(&later).test_fs.power_loss();
    }
    #[test]
    fn interrupted_hard_link_cleanup_restores_one_physical_object() {
        let root = tempfile::tempdir().unwrap();
        let oracle = TestFs::default();
        let pending = root.path().join("original.pending");
        let published = root.path().join("original.bin");
        fs::write(&pending, b"sole original").unwrap();
        fs::hard_link(&pending, &published).unwrap();
        oracle.unlink(&pending).unwrap();
        oracle.unlink(&published).unwrap();
        oracle.power_loss();
        assert_eq!(
            model_file_identity(&pending).unwrap(),
            model_file_identity(&published).unwrap()
        );
        assert_eq!(fs::read(&pending).unwrap(), b"sole original");
    }

    #[test]
    fn file_sync_does_not_durably_create_its_directory_entry() {
        let root = tempfile::tempdir().unwrap();
        let oracle = TestFs::default();
        let path = root.path().join("stdout");
        oracle.before_mutation(&path);
        fs::write(&path, b"paid image").unwrap();
        crate::durable_dir::sync_file(&path).unwrap();
        oracle.file_synced(&path);
        oracle.power_loss();
        assert!(!path.exists());
    }
    #[test]
    fn durable_entry_with_unsynced_partial_write_restores_previous_contents() {
        let root = tempfile::tempdir().unwrap();
        let oracle = TestFs::default();
        let path = root.path().join("stdout");
        oracle.before_mutation(&path);
        fs::write(&path, b"paid image").unwrap();
        crate::durable_dir::sync_file(&path).unwrap();
        oracle.file_synced(&path);
        oracle.sync(root.path()).unwrap();
        oracle.before_mutation(&path);
        fs::write(&path, b"partial").unwrap();
        oracle.power_loss();
        assert_eq!(fs::read(path).unwrap(), b"paid image");
    }
    #[test]
    fn directory_sync_does_not_imply_file_content_sync() {
        let root = tempfile::tempdir().unwrap();
        let oracle = TestFs::default();
        let path = root.path().join("stdout");
        oracle.before_mutation(&path);
        fs::write(&path, b"paid image").unwrap();
        crate::durable_dir::sync_file(&path).unwrap();
        oracle.file_synced(&path);
        oracle.sync(root.path()).unwrap();
        oracle.before_mutation(&path);
        fs::write(&path, b"partial").unwrap();
        oracle.sync(root.path()).unwrap();
        oracle.power_loss();
        assert_eq!(fs::read(path).unwrap(), b"paid image");
    }
    #[test]
    fn directory_sync_never_keeps_a_file_that_was_never_synced() {
        let root = tempfile::tempdir().unwrap();
        let oracle = TestFs::default();
        let path = root.path().join("stdout");
        oracle.before_mutation(&path);
        fs::write(&path, b"partial").unwrap();
        oracle.sync(root.path()).unwrap();
        oracle.power_loss();
        assert!(!path.exists());
    }
    #[test]
    fn hard_link_to_an_unsynced_file_is_not_durable_after_the_source_unlinks() {
        let root = tempfile::tempdir().unwrap();
        let oracle = TestFs::default();
        let pending = root.path().join("a.pending");
        let target = root.path().join("a.bin");
        oracle.before_mutation(&pending);
        fs::write(&pending, b"sealed").unwrap();
        oracle.before_mutation(&target);
        fs::hard_link(&pending, &target).unwrap();
        oracle.linked(&pending, &target);
        oracle.sync(root.path()).unwrap();
        oracle.unlink(&pending).unwrap();
        oracle.sync(root.path()).unwrap();
        oracle.power_loss();
        assert!(!pending.exists() && !target.exists());
    }
    #[test]
    fn hard_link_to_a_synced_file_is_durable_once_its_entry_is() {
        let root = tempfile::tempdir().unwrap();
        let oracle = TestFs::default();
        let pending = root.path().join("a.pending");
        let target = root.path().join("a.bin");
        oracle.before_mutation(&pending);
        fs::write(&pending, b"sealed").unwrap();
        crate::durable_dir::sync_file(&pending).unwrap();
        oracle.file_synced(&pending);
        oracle.before_mutation(&target);
        fs::hard_link(&pending, &target).unwrap();
        oracle.linked(&pending, &target);
        oracle.sync(root.path()).unwrap();
        oracle.unlink(&pending).unwrap();
        oracle.sync(root.path()).unwrap();
        oracle.power_loss();
        assert!(!pending.exists());
        assert_eq!(fs::read(target).unwrap(), b"sealed");
    }
    #[test]
    fn unflushed_rename_restores_both_original_names_and_contents() {
        let root = tempfile::tempdir().unwrap();
        let oracle = TestFs::default();
        let source = root.path().join("source");
        let target = root.path().join("target");
        fs::write(&source, b"new").unwrap();
        fs::write(&target, b"old").unwrap();
        oracle.before_rename(&source, &target);
        fs::rename(&source, &target).unwrap();
        oracle.power_loss();
        assert_eq!(fs::read(source).unwrap(), b"new");
        assert_eq!(fs::read(target).unwrap(), b"old");
    }
    #[test]
    fn unflushed_creation_then_unlink_never_resurrects_a_new_file() {
        let root = tempfile::tempdir().unwrap();
        let oracle = TestFs::default();
        let path = root.path().join("stdout");
        oracle.before_mutation(&path);
        fs::write(&path, b"partial").unwrap();
        oracle.unlink(&path).unwrap();
        oracle.power_loss();
        assert!(!path.exists());
    }
}
