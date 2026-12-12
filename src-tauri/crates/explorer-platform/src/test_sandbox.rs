//! The private XDG homes the unit-test process runs in (#2114,
//! `docs/lessons/2114-platform-tests-trash-topdir.md`).
//!
//! Before `main`, while the process still has a single thread, [`enter`]
//! points `XDG_DATA_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME` and
//! `XDG_STATE_HOME` at fresh directories of this process inside the system
//! temp directory, where `tempfile` makes every fixture. A fixture a test
//! trashes through `Context::new` (`git_trash_untracked`) therefore sits on
//! the private data home's filesystem and lands in the private home trash.
//! Trash on any other filesystem goes to that mount's topdir trash
//! (`/tmp/.Trash-$UID` when `/tmp` is its own filesystem), which the user's
//! Recycle Bin lists; and with the inherited data home, a fixture on the home
//! filesystem goes to the user's own trash.
//!
//! A variable that already names a directory inside the temp directory is
//! kept: a test that re-runs itself as a child with its own private profile
//! (the installed-plugin native fixtures, `/tmp/te-lifecycle-native.*`) has
//! already left the user's homes, and its guards check that path.
//!
//! Linux only: macOS and Windows trash through the OS and ignore the
//! variables.

use std::fs;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

struct Sandbox {
    /// `data/`, canonical: the private `XDG_DATA_HOME`.
    data: PathBuf,
    /// The data home the process inherited, for [`assert_trashed_privately`].
    inherited_data_home: Option<PathBuf>,
}

static SANDBOX: OnceLock<Sandbox> = OnceLock::new();

/// The sandbox folder's name in the temp directory: this prefix and the pid.
const PREFIX: &str = "explorer-platform-test-";

/// Runs before `main`.
///
/// SAFETY (`unsafe` is the `ctor` crate's marker for life before main): only
/// std's environment and filesystem calls run here, and no other thread
/// exists yet, so `set_var` cannot race a `getenv` from libtest or a test
/// thread. Tests read these values later and never change them.
#[ctor::ctor(unsafe)]
fn enter() {
    if let Err(e) = try_enter() {
        // Unwinding out of a constructor aborts without a message: say why
        // and stop before any test can reach the user's own homes.
        eprintln!("test_sandbox: cannot set up the private homes: {e}");
        std::process::abort();
    }
}

fn try_enter() -> Result<(), String> {
    let temp = fs::canonicalize(std::env::temp_dir()).map_err(|e| e.to_string())?;
    let already_private = |var: &str| {
        std::env::var_os(var)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .filter(|p| {
                let p = fs::canonicalize(p).unwrap_or_else(|_| p.clone());
                p != temp && (p.starts_with(&temp) || p.starts_with(std::env::temp_dir()))
            })
    };
    let kept_data_home = already_private("XDG_DATA_HOME");
    let inherited_data_home = if kept_data_home.is_some() {
        None
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")))
    };
    sweep(&temp);
    let root = temp.join(format!("{PREFIX}{}", std::process::id()));
    // A reused pid's leftovers; a symlink is removed, not followed.
    let _ = fs::remove_dir_all(&root);
    fs::create_dir(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    for (var, sub) in [
        ("XDG_DATA_HOME", "data"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_STATE_HOME", "state"),
    ] {
        let dir = root.join(sub);
        fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        if already_private(var).is_none() {
            std::env::set_var(var, &dir);
        }
    }
    let data = match kept_data_home {
        Some(kept) => {
            fs::create_dir_all(&kept).map_err(|e| format!("{}: {e}", kept.display()))?;
            fs::canonicalize(kept).map_err(|e| e.to_string())?
        }
        None => fs::canonicalize(root.join("data")).map_err(|e| e.to_string())?,
    };
    let dev = |p: &Path| fs::metadata(p).map(|m| m.dev()).map_err(|e| e.to_string());
    if dev(&std::env::temp_dir())? != dev(&data)? {
        return Err("the temp directory and the data home are on different filesystems".into());
    }
    SANDBOX
        .set(Sandbox {
            data,
            inherited_data_home,
        })
        .map_err(|_| "entered twice".to_string())
}

/// Removes earlier runs' sandboxes whose process has exited (no `/proc`
/// entry).
fn sweep(temp: &Path) {
    for entry in fs::read_dir(temp).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|n| n.strip_prefix(PREFIX)) else {
            continue;
        };
        if pid.parse::<u32>().is_ok() && !Path::new("/proc").join(pid).exists() {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn sandbox() -> &'static Sandbox {
    SANDBOX
        .get()
        .expect("test_sandbox's constructor ran before main")
}

/// The private home trash (`$XDG_DATA_HOME/Trash`).
pub fn home_trash() -> PathBuf {
    sandbox().data.join("Trash")
}

/// Fails unless the trash entry for a file under `fixture` is in the private
/// home trash, and fails if any trash outside the sandbox names `fixture`:
/// the inherited home trash, or the topdir trash of `fixture`'s own volume or
/// of `/tmp`'s. Those are only read, never changed. The fixture directory's
/// name is random, so it identifies this run's entries.
pub fn assert_trashed_privately(fixture: &Path) {
    let marker = fixture
        .file_name()
        .and_then(|n| n.to_str())
        .expect("a fixture directory with a name");
    let naming = |info: &Path| -> Vec<PathBuf> {
        fs::read_dir(info)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "trashinfo"))
            .filter(|p| {
                fs::read_to_string(p).is_ok_and(|text| {
                    text.lines()
                        .any(|l| l.starts_with("Path=") && l.contains(marker))
                })
            })
            .collect()
    };
    assert!(
        !naming(&home_trash().join("info")).is_empty(),
        "no entry for {} in the private home trash {}",
        fixture.display(),
        home_trash().display()
    );
    let uid = fs::metadata(&sandbox().data).unwrap().uid();
    let mut outside: Vec<PathBuf> = Vec::new();
    if let Some(home) = &sandbox().inherited_data_home {
        outside.push(home.join("Trash/info"));
    }
    let mut existing = fixture.to_path_buf();
    while !existing.exists() {
        existing.pop();
    }
    for start in [existing.as_path(), Path::new("/tmp")] {
        if let Some(top) = mount_top(start) {
            outside.push(top.join(format!(".Trash-{uid}/info")));
            outside.push(top.join(format!(".Trash/{uid}/info")));
        }
    }
    for info in outside {
        let leaked = naming(&info);
        assert!(
            leaked.is_empty(),
            "a test fixture was trashed outside the sandbox: {leaked:?}"
        );
    }
}

/// The topmost directory of `path`'s filesystem (its mount point).
fn mount_top(path: &Path) -> Option<PathBuf> {
    let mut top = fs::canonicalize(path).ok()?;
    let dev = fs::metadata(&top).ok()?.dev();
    while let Some(parent) = top.parent() {
        if fs::metadata(parent).ok()?.dev() != dev {
            break;
        }
        top = parent.to_path_buf();
    }
    Some(top)
}
