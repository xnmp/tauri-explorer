//! Whole-file writes that a reader, a crash or a second writer never sees
//! half done: the bytes go to a temp file beside the target, then a rename
//! replaces it.
//!
//! Every write takes its own temp name (`.<name>.tmp-<pid>-<seq>`, created
//! with `create_new`), as the platform's config writes do
//! (`explorer_platform::config`). A fixed `<name>.tmp` let two writers, in
//! two processes or two threads of one, rename each other's half-written
//! file into place or fail the rename after the other took it (W-R1).
//!
//! The temp file is synced before the rename, and the folder after it where
//! the platform can (Unix), so a power loss leaves the old contents or the
//! new ones, never an empty file the rename already put in place.
//!
//! A corrupt file is never quietly replaced: [`set_aside`] moves it to
//! `<name>.corrupt-<time>` so a reset loses nothing (W-R1).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// Writes `bytes` to `path` through a temp file of this write's own and a
/// rename, creating the parent folder. The temp file goes away on failure.
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("the file has no parent folder"))?;
    std::fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("the path has no file name"))?;
    let (tmp, mut file) = loop {
        let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let candidate = dir.join(suffixed(
            ".",
            name,
            &format!(".tmp-{}-{seq}", std::process::id()),
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => break (candidate, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let written = file
        .write_all(bytes)
        .and_then(|()| file.flush())
        .and_then(|()| file.sync_all());
    drop(file);
    written
        .and_then(|()| std::fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })?;
    sync_dir(dir);
    Ok(())
}

/// Makes the rename in `dir` durable (Unix: `fsync` on the folder). Best
/// effort once the rename is done: the new contents are already in place
/// and synced, and some filesystems refuse a folder sync, so a failure is
/// logged rather than reported as a failed write. Windows cannot open a
/// folder as a file without backup semantics; NTFS journals the rename.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Err(e) = std::fs::File::open(dir).and_then(|d| d.sync_all()) {
        log::warn!("{} could not be synced: {e}", dir.display());
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// How old a temp file must be before [`sweep_stale_temps`] takes it for
/// a crashed write's: a live write holds its temp file for milliseconds,
/// and another process (macOS and Windows have no single instance) may be
/// writing one now.
pub const STALE_TEMP_AGE: std::time::Duration = std::time::Duration::from_secs(60);

/// Removes the temp files [`write`] left for `path` (`.<name>.tmp-*`)
/// when a crash stopped it before the rename, once they are older than
/// [`STALE_TEMP_AGE`]. Best effort: an error leaves the file.
pub fn sweep_stale_temps(path: &Path) {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let prefix = suffixed(".", name, ".tmp-");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !starts_with(&entry.file_name(), &prefix) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age >= STALE_TEMP_AGE);
        if stale && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether `name` begins with `prefix`, byte for byte on Unix.
fn starts_with(name: &std::ffi::OsStr, prefix: &std::ffi::OsStr) -> bool {
    name.as_encoded_bytes()
        .starts_with(prefix.as_encoded_bytes())
}

/// Moves the unusable file at `path` aside to `<name>.corrupt-<unix ms>`
/// (a numbered suffix if that exists) and returns where it went.
pub fn set_aside(path: &Path, now_ms: i64) -> std::io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("the path has no file name"))?;
    let mut target = path.with_file_name(suffixed("", name, &format!(".corrupt-{now_ms}")));
    let mut n = 1;
    while target.exists() {
        target = path.with_file_name(suffixed("", name, &format!(".corrupt-{now_ms}-{n}")));
        n += 1;
    }
    std::fs::rename(path, &target)?;
    Ok(target)
}

/// Whether [`set_aside`] ever moved a file of `path`'s name aside: proof
/// that the file existed, even while it is missing between another
/// process's set-aside and its next write.
pub fn was_set_aside(path: &Path) -> bool {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return false;
    };
    let prefix = suffixed("", name, ".corrupt-");
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|entry| starts_with(&entry.file_name(), &prefix))
    })
}

/// `prefix` + `name` + `suffix`, without passing `name` through UTF-8.
fn suffixed(prefix: &str, name: &std::ffi::OsStr, suffix: &str) -> std::ffi::OsString {
    let mut out = std::ffi::OsString::from(prefix);
    out.push(name);
    out.push(suffix);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leftovers(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.unwrap().file_name().to_str().map(str::to_owned))
            .filter(|n| n.contains(".tmp"))
            .collect()
    }

    /// W-R1: concurrent writers of one file (two shell processes, or a
    /// deferred session write racing a synchronous one) each finish, and
    /// the file always holds one writer's whole payload. With one fixed
    /// temp name a writer renamed the other's half-written file, or found
    /// its own temp file already renamed away (ENOENT).
    #[test]
    fn concurrent_writers_never_share_a_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gpui-state.json");
        let payloads: Vec<Vec<u8>> = (0..8u8)
            .map(|i| {
                format!("{{\"writer\":{i},\"pad\":\"{}\"}}", "x".repeat(64 * 1024)).into_bytes()
            })
            .collect();
        let threads: Vec<_> = payloads
            .iter()
            .cloned()
            .map(|bytes| {
                let path = path.clone();
                std::thread::spawn(move || {
                    for _ in 0..40 {
                        write(&path, &bytes).expect("every write lands");
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let on_disk = std::fs::read(&path).unwrap();
        assert!(
            payloads.contains(&on_disk),
            "the file is one writer's whole payload"
        );
        assert!(
            leftovers(dir.path()).is_empty(),
            "{:?}",
            leftovers(dir.path())
        );
    }

    #[test]
    fn a_failed_write_leaves_no_temp_file_and_the_old_contents() {
        let dir = tempfile::tempdir().unwrap();
        // A folder where the file should be: the rename fails.
        let path = dir.path().join("state.json");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("inside"), b"kept").unwrap();
        assert!(write(&path, b"new").is_err());
        assert!(leftovers(dir.path()).is_empty());
        assert_eq!(std::fs::read(path.join("inside")).unwrap(), b"kept");
    }

    #[test]
    fn set_aside_keeps_every_corrupt_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gpui-state.json");
        std::fs::write(&path, b"{one").unwrap();
        let first = set_aside(&path, 42).unwrap();
        assert_eq!(first.file_name().unwrap(), "gpui-state.json.corrupt-42");
        std::fs::write(&path, b"{two").unwrap();
        let second = set_aside(&path, 42).unwrap();
        assert_ne!(
            first, second,
            "a second corrupt file never replaces the first"
        );
        assert_eq!(std::fs::read(&first).unwrap(), b"{one");
        assert_eq!(std::fs::read(&second).unwrap(), b"{two");
        assert!(!path.exists());
    }
}
