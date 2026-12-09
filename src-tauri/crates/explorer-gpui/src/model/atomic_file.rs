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
    let written = file.write_all(bytes).and_then(|()| file.flush());
    drop(file);
    written
        .and_then(|()| std::fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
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
