//! `git_discard` through the Tauri command and the platform core
//! (`explorer_platform::git_discard`): restores, untracked removals and every
//! refusal, checked against native Git (src-tauri/CLAUDE.md § Git discard tests).
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

use crate::error::AppError;
use crate::git::{collect_status, GitStatusCode};

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write(dir: &Path, rel: &str, contents: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, contents).unwrap();
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

/// A repository with the tracked files in `files`, committed.
fn repo(files: &[(&str, &str)]) -> TempDir {
    let d = TempDir::new().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    // The product's own git subprocesses read the host's config, and
    // Windows runners set core.autocrlf=true globally, which would
    // check fixture text out with CRLF line endings.
    git(d.path(), &["config", "core.autocrlf", "false"]);
    for (rel, contents) in files {
        write(d.path(), rel, contents);
    }
    git(d.path(), &["add", "-A"]);
    git(d.path(), &["commit", "-q", "-m", "init"]);
    d
}

fn discard(dir: &Path, paths: &[&str]) -> Result<(), AppError> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(crate::git::git_discard(
            dir.to_str().unwrap().to_string(),
            paths.iter().map(|p| p.to_string()).collect(),
            None,
        ))
}

fn message(err: AppError) -> String {
    format!("{err:?}")
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// #1604: the link is replaced by the tracked file; its target, outside
/// or inside the repository, is never written.
#[cfg(unix)]
#[test]
fn discarding_a_file_replaced_by_a_symlink_never_writes_the_target() {
    let outside = TempDir::new().unwrap();
    let secret = outside.path().join("secret.json");
    fs::write(&secret, "SECRET\n").unwrap();
    let d = repo(&[("config.json", "{\"a\":1}\n"), ("sibling.txt", "orig\n")]);
    write(d.path(), "sibling.txt", "SIBLING EDIT\n");

    fs::remove_file(d.path().join("config.json")).unwrap();
    symlink(&secret, &d.path().join("config.json"));
    discard(d.path(), &["config.json"]).unwrap();
    assert_eq!(read(&secret), "SECRET\n");
    let restored = d.path().join("config.json");
    assert!(!fs::symlink_metadata(&restored)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(read(&restored), "{\"a\":1}\n");

    fs::remove_file(&restored).unwrap();
    symlink(Path::new("sibling.txt"), &restored);
    discard(d.path(), &["config.json"]).unwrap();
    assert_eq!(read(&d.path().join("sibling.txt")), "SIBLING EDIT\n");
    assert_eq!(read(&restored), "{\"a\":1}\n");
    assert!(!fs::symlink_metadata(&restored)
        .unwrap()
        .file_type()
        .is_symlink());
}

/// #1606: restoring a deleted file must not remove untracked files that
/// now live in a directory at its path; an empty directory is fine.
#[test]
fn discarding_a_deleted_file_refuses_to_replace_a_non_empty_directory() {
    let d = repo(&[("a", "tracked\n")]);
    fs::remove_file(d.path().join("a")).unwrap();
    write(d.path(), "a/q", "UNTRACKED\n");

    let err = message(discard(d.path(), &["a"]).unwrap_err());
    assert!(err.contains("'a'") && err.contains("directory"), "{err}");
    assert_eq!(read(&d.path().join("a/q")), "UNTRACKED\n");

    fs::remove_file(d.path().join("a/q")).unwrap();
    discard(d.path(), &["a"]).unwrap();
    assert_eq!(read(&d.path().join("a")), "tracked\n");
}

/// A file now standing where a tracked file's parent directory was would
/// be deleted to restore the tracked file.
#[test]
fn discarding_refuses_to_delete_a_file_in_place_of_a_parent_directory() {
    let d = repo(&[("d/f", "tracked\n")]);
    fs::remove_dir_all(d.path().join("d")).unwrap();
    write(d.path(), "d", "PRECIOUS\n");
    let err = message(discard(d.path(), &["d/f"]).unwrap_err());
    assert!(err.contains("'d'"), "{err}");
    assert_eq!(read(&d.path().join("d")), "PRECIOUS\n");
}

#[cfg(unix)]
#[test]
fn discarding_never_follows_a_symlinked_parent_out_of_the_repository() {
    let outside = TempDir::new().unwrap();
    fs::write(outside.path().join("f"), "OUTSIDE F\n").unwrap();
    fs::write(outside.path().join("secret.txt"), "SECRET\n").unwrap();
    let d = repo(&[("d/f", "tracked\n")]);

    // Tracked path below a directory replaced by a symlink.
    fs::remove_dir_all(d.path().join("d")).unwrap();
    symlink(outside.path(), &d.path().join("d"));
    let err = message(discard(d.path(), &["d/f"]).unwrap_err());
    assert!(err.contains("symbolic link"), "{err}");
    assert_eq!(read(&outside.path().join("f")), "OUTSIDE F\n");

    // Untracked-looking path through an untracked symlink.
    symlink(outside.path(), &d.path().join("link"));
    assert!(discard(d.path(), &["link/secret.txt"]).is_err());
    assert_eq!(read(&outside.path().join("secret.txt")), "SECRET\n");
}

#[cfg(unix)]
#[test]
fn removing_an_untracked_symlink_removes_only_the_link() {
    let outside = TempDir::new().unwrap();
    fs::write(outside.path().join("keep.txt"), "KEEP\n").unwrap();
    let d = repo(&[("base.txt", "1\n")]);
    symlink(outside.path(), &d.path().join("dirlink"));
    symlink(&outside.path().join("keep.txt"), &d.path().join("filelink"));
    symlink(Path::new("/nonexistent/target"), &d.path().join("dangling"));

    discard(d.path(), &["dirlink", "filelink", "dangling"]).unwrap();

    for link in ["dirlink", "filelink", "dangling"] {
        assert!(fs::symlink_metadata(d.path().join(link)).is_err(), "{link}");
    }
    assert_eq!(read(&outside.path().join("keep.txt")), "KEEP\n");
}

#[test]
fn absolute_and_escaping_paths_are_rejected_without_side_effects() {
    let outside = TempDir::new().unwrap();
    let victim = outside.path().join("victim.txt");
    fs::write(&victim, "VICTIM\n").unwrap();
    let d = repo(&[("a.txt", "1\n")]);
    write(d.path(), "a.txt", "EDIT\n");
    let rel_escape = format!(
        "../{}/victim.txt",
        outside.path().file_name().unwrap().to_str().unwrap()
    );
    for bad in [
        victim.to_str().unwrap(),
        rel_escape.as_str(),
        "..",
        ".",
        "./a.txt",
        "",
        ".git/config",
    ] {
        let err = discard(d.path(), &[bad, "a.txt"]).expect_err(bad);
        assert!(matches!(err, AppError::InvalidPath(_)), "{bad:?}: {err:?}");
    }
    assert_eq!(read(&victim), "VICTIM\n");
    // Nothing in the batch ran.
    assert_eq!(read(&d.path().join("a.txt")), "EDIT\n");
    assert!(d.path().join(".git/config").exists());
}

#[test]
fn removing_a_directory_that_holds_tracked_files_is_refused() {
    let d = repo(&[("dir/tracked.txt", "T\n")]);
    write(d.path(), "dir/untracked.txt", "U\n");
    let err = message(discard(d.path(), &["dir"]).unwrap_err());
    assert!(err.contains("tracked"), "{err}");
    assert_eq!(read(&d.path().join("dir/tracked.txt")), "T\n");
    assert_eq!(read(&d.path().join("dir/untracked.txt")), "U\n");
}

/// #1605: a moved-and-edited file is listed as the deleted source plus the
/// untracked destination, and discarding the rows as shown restores the
/// source without touching the destination's edits.
#[test]
fn worktree_rename_is_two_rows_whose_discards_do_what_they_say() {
    let d = repo(&[("old.txt", "line1\nline2\nline3\nline4\n")]);
    fs::rename(d.path().join("old.txt"), d.path().join("new.txt")).unwrap();
    write(d.path(), "new.txt", "line1\nline2\nline3\nline4\nEDIT\n");

    let repo = crate::git_common::open_repo(d.path()).unwrap();
    let status = collect_status(&repo).unwrap();
    let rows: Vec<(&str, GitStatusCode)> = status
        .changes
        .iter()
        .map(|e| (e.path.as_str(), e.status))
        .collect();
    assert_eq!(rows, [("old.txt", GitStatusCode::Deleted)]);
    let untracked: Vec<&str> = status.untracked.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(untracked, ["new.txt"]);

    discard(d.path(), &["old.txt"]).unwrap();
    assert_eq!(
        read(&d.path().join("old.txt")),
        "line1\nline2\nline3\nline4\n"
    );
    assert_eq!(
        read(&d.path().join("new.txt")),
        "line1\nline2\nline3\nline4\nEDIT\n"
    );
}

/// A `/` names a directory, as status writes a nested repository's row.
#[test]
fn a_trailing_slash_requires_a_directory() {
    let d = repo(&[("base.txt", "1\n")]);
    write(d.path(), "plain", "P\n");
    assert!(discard(d.path(), &["plain/"]).is_err());
    assert_eq!(read(&d.path().join("plain")), "P\n");
    write(d.path(), "dir/x", "X\n");
    discard(d.path(), &["dir/"]).unwrap();
    assert!(!d.path().join("dir").exists());
}

fn discard_racing(
    dir: &Path,
    paths: &[&str],
    after_planning: impl FnOnce(),
) -> Result<(), AppError> {
    let repo = crate::git_common::open_repo(dir).unwrap();
    let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
    crate::git_discard::discard_paths_with(&repo, &paths, false, after_planning, || {})
}

/// A failure to install the index after checkout restored the work tree
/// is reported as that partial discard, naming the path (#1617 review).
#[test]
fn a_failure_to_install_the_index_after_checkout_names_what_happened() {
    let d = repo(&[("a", "1\n")]);
    git(d.path(), &["config", "core.autocrlf", "false"]);
    write(d.path(), "a", "EDIT\n");
    let index_path = d.path().join(".git/index");
    let repo = crate::git_common::open_repo(d.path()).unwrap();
    let err = crate::git_discard::discard_paths_with(
        &repo,
        &["a".to_string()],
        false,
        || {},
        // A non-empty directory cannot be replaced by a rename.
        || {
            fs::remove_file(&index_path).unwrap();
            fs::create_dir(&index_path).unwrap();
            fs::write(index_path.join("x"), "").unwrap();
        },
    )
    .unwrap_err();
    let err = message(err);
    assert!(err.contains("cannot discard 'a'"), "{err}");
    assert!(err.contains("work tree was restored"), "{err}");
    assert_eq!(read(&d.path().join("a")), "1\n");
    crate::git_index_lock::tests::assert_no_leftovers(&d.path().join(".git"));
}

/// `core.ignorecase` must not turn a Remove of the untracked `A` into a
/// restore of the tracked, edited `a`, nor let a staged change to one
/// case variant decide for the other (#1589 review).
#[test]
fn case_variants_under_ignorecase_are_distinct_paths() {
    let d = repo(&[("a", "1\n")]);
    git(d.path(), &["config", "core.ignorecase", "true"]);
    write(d.path(), "a", "EDIT\n");
    write(d.path(), "A", "UNTRACKED\n");
    if read(&d.path().join("a")) != "EDIT\n" {
        eprintln!(
            "SKIPPED case_variants_under_ignorecase_are_distinct_paths: the temporary \
             directory is on a case-insensitive file system, where `a` and `A` are one file"
        );
        return;
    }

    discard(d.path(), &["A"]).unwrap();
    assert!(fs::symlink_metadata(d.path().join("A")).is_err());
    assert_eq!(read(&d.path().join("a")), "EDIT\n");

    let d = repo(&[("b", "1\n"), ("B", "1\n")]);
    git(d.path(), &["config", "core.ignorecase", "true"]);
    write(d.path(), "b", "STAGED\n");
    git(d.path(), &["add", "b"]);
    write(d.path(), "B", "EDIT\n");
    discard(d.path(), &["B"]).unwrap();
    assert_eq!(read(&d.path().join("B")), "1\n");
    assert_eq!(read(&d.path().join("b")), "STAGED\n");
    let err = message(discard(d.path(), &["b"]).unwrap_err());
    assert!(err.contains("staged"), "{err}");
}

/// #1618: an untracked path's parent swapped for a link to outside the
/// repository after planning must not be followed.
#[cfg(unix)]
#[test]
fn a_parent_swapped_for_a_symlink_after_planning_is_not_followed() {
    let outside = TempDir::new().unwrap();
    fs::create_dir(outside.path().join("inner")).unwrap();
    fs::write(outside.path().join("inner/victim"), "PRECIOUS\n").unwrap();
    let d = repo(&[("t", "1\n")]);
    write(d.path(), "t", "EDIT\n");
    write(d.path(), "u/inner/victim", "junk\n");

    let result = discard_racing(d.path(), &["t", "u/inner/victim"], || {
        fs::rename(d.path().join("u"), d.path().join("u.real")).unwrap();
        symlink(outside.path(), &d.path().join("u"));
    });
    assert_eq!(read(&outside.path().join("inner/victim")), "PRECIOUS\n");
    let err = message(result.unwrap_err());
    assert!(err.contains("symbolic link"), "{err}");
}

/// #1604 under a race: a tracked file replaced by a link after planning
/// is not written through.
#[cfg(unix)]
#[test]
fn a_tracked_file_swapped_for_a_symlink_after_planning_is_not_written_through() {
    let outside = TempDir::new().unwrap();
    let secret = outside.path().join("secret");
    fs::write(&secret, "SECRET\n").unwrap();
    let d = repo(&[("config.json", "{}\n")]);
    write(d.path(), "config.json", "EDIT\n");

    let _ = discard_racing(d.path(), &["config.json"], || {
        fs::remove_file(d.path().join("config.json")).unwrap();
        symlink(&secret, &d.path().join("config.json"));
    });
    assert_eq!(read(&secret), "SECRET\n");
}

/// An untracked directory that gains a repository after planning keeps it.
#[test]
fn a_repository_created_after_planning_is_not_removed() {
    let d = repo(&[("base.txt", "1\n")]);
    // Many siblings, so some precede `.git` in any directory order.
    let names: Vec<String> = (0..40).map(|i| format!("late/f{i:02}")).collect();
    for name in &names {
        write(d.path(), name, "WORK\n");
    }
    let result = discard_racing(d.path(), &["late"], || {
        git(&d.path().join("late"), &["init", "-q"]);
    });
    let err = message(result.unwrap_err());
    assert!(err.contains("late/.git"), "{err}");
    assert!(d.path().join("late/.git/HEAD").is_file());
    for name in &names {
        assert_eq!(read(&d.path().join(name)), "WORK\n", "{name} was removed");
    }
}

/// #1615: Remove never deletes a Git repository, wherever its `.git`
/// (directory or file) is, and names it.
#[test]
fn removing_a_directory_that_holds_a_repository_is_refused() {
    // Nested repository, as status lists it.
    let d = repo(&[("base.txt", "1\n")]);
    let sub = d.path().join("sub");
    fs::create_dir(&sub).unwrap();
    git(&sub, &["init", "-q"]);
    write(&sub, "wip", "UNCOMMITTED\n");
    let err = message(discard(d.path(), &["sub/"]).unwrap_err());
    assert!(err.contains("sub/.git"), "{err}");
    assert_eq!(read(&sub.join("wip")), "UNCOMMITTED\n");
    assert!(sub.join(".git").is_dir());
    // Without the trailing slash, and a path inside it.
    assert!(discard(d.path(), &["sub"]).is_err());
    let err = message(discard(d.path(), &["sub/wip"]).unwrap_err());
    assert!(err.contains("sub/.git"), "{err}");
    assert_eq!(read(&sub.join("wip")), "UNCOMMITTED\n");

    // Deeply nested repository inside an untracked directory.
    write(d.path(), "deep/a/b/note", "N\n");
    git(&d.path().join("deep/a/b"), &["init", "-q"]);
    let err = message(discard(d.path(), &["deep"]).unwrap_err());
    assert!(err.contains("deep/a/b/.git"), "{err}");
    assert_eq!(read(&d.path().join("deep/a/b/note")), "N\n");
}

#[test]
fn removing_a_linked_worktree_inside_the_repository_is_refused() {
    let d = repo(&[("a", "1\n")]);
    git(d.path(), &["worktree", "add", "-q", "-b", "other", "inwt"]);
    write(d.path(), "inwt/wip", "WORK\n");
    let repo = crate::git_common::open_repo(d.path()).unwrap();
    let rows: Vec<String> = collect_status(&repo)
        .unwrap()
        .untracked
        .iter()
        .map(|e| e.path.clone())
        .collect();
    assert_eq!(rows, ["inwt/"]);

    let err = message(discard(d.path(), &["inwt/"]).unwrap_err());
    assert!(err.contains("inwt/.git"), "{err}");
    assert_eq!(read(&d.path().join("inwt/wip")), "WORK\n");
    assert!(d.path().join("inwt/.git").is_file());
}

/// Ignored files are never listed as untracked, so a directory Remove that
/// would delete them is refused, naming one; nothing is deleted.
#[test]
fn removing_a_directory_that_holds_ignored_files_is_refused() {
    let d = repo(&[(".gitignore", "*.log\nbuild/\n")]);
    write(d.path(), "tmp/keep.txt", "K\n");
    write(d.path(), "tmp/debug.log", "LOG\n");
    let err = message(discard(d.path(), &["tmp"]).unwrap_err());
    assert!(err.contains("tmp/debug.log"), "{err}");
    assert_eq!(read(&d.path().join("tmp/keep.txt")), "K\n");
    assert_eq!(read(&d.path().join("tmp/debug.log")), "LOG\n");

    write(d.path(), "out/src.c", "C\n");
    write(d.path(), "out/build/x.o", "O\n");
    let err = message(discard(d.path(), &["out"]).unwrap_err());
    assert!(err.contains("out/build"), "{err}");
    assert_eq!(read(&d.path().join("out/build/x.o")), "O\n");

    // Without ignored content the directory goes.
    write(d.path(), "plain/a", "A\n");
    discard(d.path(), &["plain"]).unwrap();
    assert!(!d.path().join("plain").exists());
}

/// Restores `mode` on `path` when dropped, so a failed assertion still
/// leaves the temporary directory removable.
#[cfg(unix)]
struct ModeGuard(std::path::PathBuf, u32);

#[cfg(unix)]
impl ModeGuard {
    fn set(path: &Path, mode: u32, restore: u32) -> Self {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        Self(path.to_path_buf(), restore)
    }
}

#[cfg(unix)]
impl Drop for ModeGuard {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(self.1));
    }
}

/// Permission tests mean nothing to root, which bypasses them.
#[cfg(unix)]
fn skip_as_root(test: &str) -> bool {
    // SAFETY: geteuid has no preconditions.
    let root = unsafe { libc::geteuid() } == 0;
    if root {
        eprintln!("SKIPPED {test}: running as root, which bypasses file permissions");
    }
    root
}

/// A search-only ancestor (a 0711 home directory) must not stop a Remove
/// or a typechange discard: only the repository and below are walked
/// without following links (review of #1618).
#[cfg(unix)]
#[test]
fn discard_works_below_a_search_only_ancestor() {
    if skip_as_root("discard_works_below_a_search_only_ancestor") {
        return;
    }
    let base = TempDir::new().unwrap();
    let home = base.path().join("home");
    let work = home.join("repo");
    fs::create_dir_all(&work).unwrap();
    git(&work, &["init", "-q", "-b", "main"]);
    write(&work, "a", "1\n");
    write(&work, "cfg", "C\n");
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "init"]);
    write(&work, "u.txt", "U\n");
    symlink(Path::new("nowhere"), &work.join("ulink"));
    fs::remove_file(work.join("cfg")).unwrap();
    symlink(Path::new("a"), &work.join("cfg"));

    let _guard = ModeGuard::set(&home, 0o311, 0o755);
    discard(&work, &["u.txt", "ulink", "cfg"]).unwrap();

    assert!(fs::symlink_metadata(work.join("u.txt")).is_err());
    assert!(fs::symlink_metadata(work.join("ulink")).is_err());
    let cfg = fs::symlink_metadata(work.join("cfg")).unwrap();
    assert!(cfg.file_type().is_file());
    assert_eq!(read(&work.join("cfg")), "C\n");
    assert_eq!(read(&work.join("a")), "1\n");
}

/// Foreseeable failures refuse the whole batch before anything changes,
/// naming the path (review of #1618).
#[cfg(unix)]
#[test]
fn a_foreseeable_failure_refuses_the_batch_before_any_change() {
    if skip_as_root("a_foreseeable_failure_refuses_the_batch_before_any_change") {
        return;
    }
    // A deleted tracked file to restore into a read-only directory.
    let d = repo(&[("a", "1\n"), ("ro/m", "1\n")]);
    write(d.path(), "a", "EDIT\n");
    fs::remove_file(d.path().join("ro/m")).unwrap();
    write(d.path(), "u.txt", "U\n");
    let guard = ModeGuard::set(&d.path().join("ro"), 0o555, 0o755);
    let err = message(discard(d.path(), &["a", "u.txt", "ro/m"]).unwrap_err());
    drop(guard);
    assert!(err.contains("ro/m"), "{err}");
    assert_eq!(read(&d.path().join("u.txt")), "U\n");
    assert_eq!(read(&d.path().join("a")), "EDIT\n");

    // An untracked file to remove from a read-only directory.
    write(d.path(), "zrod/f", "F\n");
    write(d.path(), "u1.txt", "U1\n");
    let guard = ModeGuard::set(&d.path().join("zrod"), 0o555, 0o755);
    let err = message(discard(d.path(), &["a", "u1.txt", "zrod/f"]).unwrap_err());
    drop(guard);
    assert!(err.contains("zrod/f"), "{err}");
    assert_eq!(read(&d.path().join("u1.txt")), "U1\n");
    assert_eq!(read(&d.path().join("zrod/f")), "F\n");
    assert_eq!(read(&d.path().join("a")), "EDIT\n");
}

/// Another git process holding the index refuses the batch up front
/// instead of failing the checkout after the removals.
#[test]
fn a_held_index_lock_refuses_the_batch_before_any_change() {
    let d = repo(&[("a", "1\n")]);
    write(d.path(), "a", "EDIT\n");
    write(d.path(), "u.txt", "U\n");
    fs::write(d.path().join(".git/index.lock"), "").unwrap();
    let err = message(discard(d.path(), &["a", "u.txt"]).unwrap_err());
    assert!(err.contains("index.lock"), "{err}");
    assert_eq!(read(&d.path().join("u.txt")), "U\n");
    assert_eq!(read(&d.path().join("a")), "EDIT\n");
}

/// A `git add` run while a discard is between planning and writing the
/// index must never exit 0 and then vanish (#1617): the discard holds
/// `index.lock`, so git refuses and the restore still lands.
#[test]
fn a_concurrent_git_add_during_discard_is_never_silently_lost() {
    let d = repo(&[("a", "1\n")]);
    git(d.path(), &["config", "core.autocrlf", "false"]);
    write(d.path(), "a", "EDIT\n");
    write(d.path(), "concurrent.txt", "c\n");
    let mut concurrent = None;
    discard_racing(d.path(), &["a"], || {
        concurrent = Some(
            Command::new("git")
                .current_dir(d.path())
                .args(["add", "concurrent.txt"])
                .output()
                .unwrap(),
        );
    })
    .unwrap();
    let concurrent = concurrent.unwrap();
    let tracked = Command::new("git")
        .current_dir(d.path())
        .args(["ls-files"])
        .output()
        .unwrap();
    let tracked = String::from_utf8_lossy(&tracked.stdout).into_owned();
    assert!(
        !concurrent.status.success() || tracked.lines().any(|l| l == "concurrent.txt"),
        "git add exited 0 but concurrent.txt was lost:\n{tracked}"
    );
    assert!(
        String::from_utf8_lossy(&concurrent.stderr).contains("index.lock"),
        "{concurrent:?}"
    );
    assert_eq!(read(&d.path().join("a")), "1\n");
    crate::git_index_lock::tests::assert_no_leftovers(&d.path().join(".git"));
    git(d.path(), &["add", "concurrent.txt"]);
}

/// A failure after earlier removals names the failing path and how many
/// items were already removed.
#[test]
fn a_mid_batch_failure_names_the_path_and_what_was_already_removed() {
    let d = repo(&[("a", "1\n")]);
    write(d.path(), "u1.txt", "U1\n");
    write(d.path(), "zz/f", "F\n");
    let err = message(
        discard_racing(d.path(), &["u1.txt", "zz/f"], || {
            fs::remove_file(d.path().join("zz/f")).unwrap();
            fs::create_dir(d.path().join("zz/f")).unwrap();
        })
        .unwrap_err(),
    );
    assert!(err.contains("'zz/f'"), "{err}");
    assert!(err.contains("1 other item"), "{err}");
    assert!(fs::symlink_metadata(d.path().join("u1.txt")).is_err());
    assert!(d.path().join("zz/f").is_dir());
}

/// A repository whose `*.txt` files pass through a `tr` filter driver:
/// stored lower-case, checked out upper-case, as `git checkout` writes
/// them. The local `core.autocrlf` overrides Windows runners' global one.
fn filtered_repo() -> TempDir {
    let d = TempDir::new().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    git(d.path(), &["config", "core.autocrlf", "false"]);
    git(d.path(), &["config", "filter.upper.smudge", "tr a-z A-Z"]);
    git(d.path(), &["config", "filter.upper.clean", "tr A-Z a-z"]);
    write(d.path(), ".gitattributes", "*.txt filter=upper\n");
    write(d.path(), "f.txt", "hello\n");
    write(d.path(), "gone.txt", "bye\n");
    write(d.path(), "staged.txt", "s\n");
    write(d.path(), "plain.md", "plain\n");
    git(d.path(), &["add", "-A"]);
    git(d.path(), &["commit", "-q", "-m", "init"]);
    d
}

/// #1616: Discard writes what `git checkout` writes, running the smudge
/// filter (for Git LFS, the file rather than its pointer text), and
/// leaves the index matching the restored files.
#[test]
fn discarding_runs_the_smudge_filter_like_git_checkout() {
    let d = filtered_repo();
    write(d.path(), "f.txt", "edited\n");
    fs::remove_file(d.path().join("gone.txt")).unwrap();
    write(d.path(), "staged.txt", "staged edit\n");
    git(d.path(), &["add", "staged.txt"]);
    write(d.path(), "plain.md", "EDIT\n");

    discard(d.path(), &["f.txt", "gone.txt", "plain.md"]).unwrap();
    assert_eq!(read(&d.path().join("f.txt")), "HELLO\n");
    assert_eq!(read(&d.path().join("gone.txt")), "BYE\n");
    assert_eq!(read(&d.path().join("plain.md")), "plain\n");

    let repo = crate::git_common::open_repo(d.path()).unwrap();
    let paths: Vec<String> = vec!["staged.txt".into()];
    crate::git_discard::discard_paths(&repo, &paths, true).unwrap();
    assert_eq!(read(&d.path().join("staged.txt")), "S\n");

    // Force a stat-cache miss without changing the restored content.
    // The contract must not depend on checkout/status sharing a timestamp.
    fs::OpenOptions::new()
        .write(true)
        .open(d.path().join("staged.txt"))
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1))
        .unwrap();
    // libgit2 cannot run the external clean filter: on a stat-cache miss
    // it compares the smudged bytes with the blob and reports a false edit.
    // Native Git is the oracle for both the index and filtered worktree.
    let status = Command::new("git")
        .current_dir(d.path())
        .args(["status", "--porcelain=v1", "--untracked-files=all"])
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");
    assert!(
        status.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&status.stdout)
    );
}

/// #1604 still holds on the git CLI route: a filtered file replaced by a
/// symlink is restored in place of the link, never through it.
#[cfg(unix)]
#[test]
fn a_filtered_file_replaced_by_a_symlink_is_not_written_through() {
    let outside = TempDir::new().unwrap();
    let secret = outside.path().join("secret.txt");
    fs::write(&secret, "secret\n").unwrap();
    let d = filtered_repo();
    fs::remove_file(d.path().join("f.txt")).unwrap();
    symlink(&secret, &d.path().join("f.txt"));

    discard(d.path(), &["f.txt"]).unwrap();
    assert_eq!(read(&secret), "secret\n");
    let restored = d.path().join("f.txt");
    assert!(fs::symlink_metadata(&restored)
        .unwrap()
        .file_type()
        .is_file());
    assert_eq!(read(&restored), "HELLO\n");
}

#[test]
fn discarding_a_missing_untracked_path_is_a_no_op() {
    let d = repo(&[("a.txt", "1\n")]);
    discard(d.path(), &["gone.txt"]).unwrap();
    assert_eq!(read(&d.path().join("a.txt")), "1\n");
}
