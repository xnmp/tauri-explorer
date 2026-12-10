//! Per-key merge writes of a JSON config object (#2093).
//!
//! `settings.json` and the `plugin.<id>.json` storage documents have more
//! than one writer: every window of the WebView shell, the native GPUI shell,
//! the user's editor and dotfile or sync tools. A writer that saves its whole
//! in-memory object overwrites whatever another writer changed since it last
//! read the file. So a shell sends only the keys it changed, and this module
//! applies them to the file as it is now:
//!
//! 1. take the directory's merge lock (`.config-merge.lock` beside the path
//!    the shell names, an OS advisory lock), which every shell's merges share;
//! 2. read the file. A missing file starts from the writer's `seed` (its whole
//!    document) or `{}`; an existing blank file is refused unless a seed is
//!    given, because an editor saving in place truncates before it writes;
//!    anything that is not a JSON object is refused, never replaced;
//! 3. apply the removals, the sets, then the fills to that object;
//! 4. stage the result in an owner-only temp file beside the canonical target
//!    and flush it;
//! 5. re-read the file and compare its bytes with step 2; if another writer
//!    changed it in between, drop the staged file and start again from step 2
//!    (at most [`MAX_ATTEMPTS`] times); otherwise rename over the target and
//!    flush the directory.
//!
//! Two mechanisms, because there are two kinds of writer. The shells take the
//! lock, so their merges never interleave: comparison alone lets two writers
//! that start within one fsync of each other both pass, since each one's
//! first read predates the other's rename. Editors and sync tools take no
//! lock; the byte comparison catches their writes, needs only plain reads on
//! Linux, macOS and Windows, and does not depend on mtime resolution (FAT's
//! 2 s, a same-size rewrite in one tick). Against those writers a window
//! remains between the final comparison and the rename, and a writer that
//! saves in place can also be caught between its truncate and its write.

use crate::config::StagedWrite;
use crate::config_paths::resolve_write_target;
use serde_json::{Map, Value};
use std::io::Read;
use std::path::Path;

/// Largest config file this reads and merges; a bigger one is refused, not
/// replaced. The WebView caps a settings blob far lower.
pub const MAX_CONFIG_BYTES: u64 = 4 * 1024 * 1024;

/// Read-merge-compare rounds before giving up on a file that keeps changing.
pub const MAX_ATTEMPTS: usize = 8;

/// The merge lock file, in the directory of the path a shell names (the
/// config dir), never beside a symlink's target in the user's dotfiles.
pub const LOCK_FILE_NAME: &str = ".config-merge.lock";

/// How long a merge waits for another process's merge before giving up.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The keys one writer changed: `remove` is applied first, then `set`, then
/// `fill`, which only adds keys the file does not hold (a cache promoted into
/// a file another writer may have just created). `seed` is the writer's whole
/// document, the starting point only when the file is missing or blank: a
/// file deleted or emptied while a shell runs comes back whole, not as the
/// one key that changed.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct ConfigChanges {
    #[serde(default)]
    pub set: Map<String, Value>,
    #[serde(default)]
    pub remove: Vec<String>,
    #[serde(default)]
    pub fill: Map<String, Value>,
    #[serde(default)]
    pub seed: Option<Map<String, Value>>,
}

impl ConfigChanges {
    pub fn is_empty(&self) -> bool {
        self.set.is_empty() && self.remove.is_empty() && self.fill.is_empty()
    }

    pub fn apply_to(&self, object: &mut Map<String, Value>) {
        for key in &self.remove {
            object.remove(key);
        }
        for (key, value) in &self.set {
            object.insert(key.clone(), value.clone());
        }
        for (key, value) in &self.fill {
            object.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
}

#[derive(Debug)]
pub enum MergeError {
    /// The file exists but could not be read; it was left alone.
    Unreadable(std::io::Error),
    /// The file is larger than [`MAX_CONFIG_BYTES`]; it was left alone.
    TooLarge,
    /// The file is not a JSON object (corrupt or hand-broken); it was left
    /// alone, so the user's text is not replaced by a writer's guess.
    NotAnObject,
    /// The file exists but is empty, perhaps truncated by an editor that is
    /// about to write it, and the change carried no seed; it was left alone.
    Empty,
    /// Another writer changed the file during every attempt; nothing written.
    Contended,
    /// Staging or renaming failed; the file is unchanged.
    Write(std::io::Error),
}

impl std::fmt::Display for MergeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable(e) => {
                write!(f, "the file could not be read ({e}); not overwriting it")
            }
            Self::TooLarge => write!(
                f,
                "the file is larger than {MAX_CONFIG_BYTES} bytes; not overwriting it"
            ),
            Self::NotAnObject => write!(f, "the file is not a JSON object; not overwriting it"),
            Self::Empty => write!(f, "the file is empty; not overwriting it"),
            Self::Contended => write!(
                f,
                "the file kept changing during {MAX_ATTEMPTS} attempts; nothing was written"
            ),
            Self::Write(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for MergeError {}

/// Apply `changes` to the JSON object in `path` (through any symlink chain,
/// to its canonical target) and return the file's resulting text. A change
/// that leaves the object as it is writes nothing and returns the current
/// text, so a no-op save does not wake config watchers.
pub fn merge_write_at(path: &Path, changes: &ConfigChanges) -> Result<String, MergeError> {
    let _lock = MergeLock::acquire(path)?;
    let target = resolve_write_target(path).map_err(MergeError::Unreadable)?;
    for _ in 0..MAX_ATTEMPTS {
        let before = read_snapshot(&target)?;
        let current = existing_object(before.as_deref())?;
        let mut merged = match (&current, &before) {
            (Some(object), _) => object.clone(),
            (None, Some(_)) => changes.seed.clone().ok_or(MergeError::Empty)?,
            (None, None) => changes.seed.clone().unwrap_or_default(),
        };
        changes.apply_to(&mut merged);
        match (&current, before) {
            (Some(object), Some(bytes)) if *object == merged => {
                return String::from_utf8(bytes).map_err(|_| MergeError::NotAnObject);
            }
            (None, None) if merged.is_empty() => return Ok(String::new()),
            (_, before_bytes) => {
                let text = serde_json::to_string_pretty(&Value::Object(merged))
                    .map_err(|e| MergeError::Write(std::io::Error::other(e)))?;
                if text.len() as u64 > MAX_CONFIG_BYTES {
                    return Err(MergeError::TooLarge);
                }
                let staged =
                    StagedWrite::stage(&target, text.as_bytes()).map_err(MergeError::Write)?;
                #[cfg(any(test, feature = "test-support"))]
                hooks::before_commit(&target);
                if read_snapshot(&target)? != before_bytes {
                    // Dropping `staged` removes its temp file.
                    continue;
                }
                staged.commit().map_err(MergeError::Write)?;
                return Ok(text);
            }
        }
    }
    Err(MergeError::Contended)
}

/// The directory's merge lock, held until dropped. An OS advisory lock
/// (`flock`, `LockFileEx`), so it is released if the process dies.
struct MergeLock(std::fs::File);

impl MergeLock {
    fn acquire(path: &Path) -> Result<Self, MergeError> {
        let dir = path
            .parent()
            .ok_or_else(|| MergeError::Write(std::io::Error::other("Config path has no parent")))?;
        let mut options = std::fs::OpenOptions::new();
        options.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let file = options
            .open(dir.join(LOCK_FILE_NAME))
            .map_err(MergeError::Write)?;
        let deadline = std::time::Instant::now() + LOCK_WAIT;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self(file)),
                Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(std::fs::TryLockError::WouldBlock) => return Err(MergeError::Contended),
                Err(std::fs::TryLockError::Error(e)) => return Err(MergeError::Write(e)),
            }
        }
    }
}

impl Drop for MergeLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// The file's bytes, `None` when it does not exist.
pub(crate) fn read_snapshot(target: &Path) -> Result<Option<Vec<u8>>, MergeError> {
    let file = match std::fs::File::open(target) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(MergeError::Unreadable(e)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(MergeError::Unreadable)?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(MergeError::TooLarge);
    }
    Ok(Some(bytes))
}

/// The object an existing, non-blank snapshot holds; `None` for a missing
/// or blank file, which the caller decides about.
pub(crate) fn existing_object(
    bytes: Option<&[u8]>,
) -> Result<Option<Map<String, Value>>, MergeError> {
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    // Windows editors (PowerShell 5, older Notepad) prefix a UTF-8 BOM; the
    // rewritten file drops it.
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    match serde_json::from_slice::<Value>(bytes) {
        Ok(Value::Object(map)) => Ok(Some(map)),
        _ => Err(MergeError::NotAnObject),
    }
}

/// Test seam: runs between staging and the final comparison, where a
/// concurrent writer's edit is the one the comparison must catch.
#[cfg(any(test, feature = "test-support"))]
pub mod hooks {
    use std::cell::RefCell;
    use std::path::Path;

    type Hook = Box<dyn FnMut(&Path)>;

    thread_local! {
        static BEFORE_COMMIT: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    /// Install `hook` for merges on this thread until the guard drops.
    pub fn set_before_commit(hook: impl FnMut(&Path) + 'static) -> HookGuard {
        BEFORE_COMMIT.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
        HookGuard(())
    }

    #[must_use = "the hook is removed when this guard drops"]
    pub struct HookGuard(());

    impl Drop for HookGuard {
        fn drop(&mut self) {
            BEFORE_COMMIT.with(|slot| *slot.borrow_mut() = None);
        }
    }

    pub(super) fn before_commit(target: &Path) {
        let hook = BEFORE_COMMIT.with(|slot| slot.borrow_mut().take());
        if let Some(mut hook) = hook {
            hook(target);
            BEFORE_COMMIT.with(|slot| {
                let mut slot = slot.borrow_mut();
                if slot.is_none() {
                    *slot = Some(hook);
                }
            });
        }
    }
}

#[cfg(test)]
#[path = "../test_support/config_merge_test.rs"]
mod tests;
