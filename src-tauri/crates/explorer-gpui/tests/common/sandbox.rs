//! The private homes every test binary that shares `common` runs in
//! (`docs/lessons/2022-gpui-tests-trash-topdir.md`).
//!
//! Before `main`, while the binary still has a single thread, [`enter`]
//! points `XDG_DATA_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME` and
//! `XDG_STATE_HOME` at fresh directories of this process inside the system
//! temp directory, where `tempfile` makes every fixture. A fixture the shell
//! trashes therefore sits on the private data home's filesystem and lands
//! in the private home trash. Trash on any other filesystem goes to that
//! mount's topdir trash (`/tmp/.Trash-$UID` when `/tmp` is its own
//! filesystem), which the user's Recycle Bin lists; and with the inherited
//! data home, a fixture on the home filesystem goes to the user's own trash.
//!
//! The fixtures stay in the temp directory rather than under Cargo's target
//! directory: that one sits inside this git repository, where every fixture
//! would be a subfolder of a repository, and its long paths overflow menus.
//!
//! macOS and Windows trash through the OS and ignore these variables: suites
//! that trash are Linux-only (`tests/ui/trash.rs`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

struct Sandbox {
    /// `data/`, canonical: the private `XDG_DATA_HOME`.
    data: PathBuf,
    /// The data home the process inherited, for [`assert_trashed_privately`].
    #[cfg(unix)]
    inherited_data_home: Option<PathBuf>,
}

static SANDBOX: OnceLock<Sandbox> = OnceLock::new();

/// The sandbox folders' name in the temp directory: this prefix and the pid.
const PREFIX: &str = "explorer-gpui-test-";

/// Runs before `main`.
///
/// SAFETY (`unsafe` is the `ctor` crate's marker for life before main):
/// only std's environment and filesystem calls run here, and no other
/// thread exists yet, so `set_var` cannot race a `getenv` from libtest, GPUI
/// or a platform thread. Tests read these values later and never change them.
#[ctor::ctor(unsafe)]
fn enter() {
    if let Err(e) = try_enter() {
        // Unwinding out of a constructor aborts without a message: say why
        // and stop before any test can reach the user's own homes.
        eprintln!("tests/common/sandbox: cannot set up the private homes: {e}");
        std::process::abort();
    }
}

fn try_enter() -> Result<(), String> {
    #[cfg(unix)]
    let inherited_data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")));
    let temp = explorer_gpui::domain::wire::canonicalize(std::env::temp_dir())
        .map_err(|e| e.to_string())?;
    sweep(&temp);
    let root = temp.join(format!("{PREFIX}{}", std::process::id()));
    // A reused pid's leftovers; a symlink is removed, not followed.
    let _ = fs::remove_dir_all(&root);
    fs::create_dir(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    for (var, sub) in [
        ("XDG_DATA_HOME", "data"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_STATE_HOME", "state"),
    ] {
        let dir = root.join(sub);
        fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::env::set_var(var, &dir);
    }
    // Git for Windows ships `core.autocrlf=true` in its system config, which
    // would turn the files the app's own git runs check out into CRLF.
    for (var, value) in [
        ("GIT_CONFIG_COUNT", "1"),
        ("GIT_CONFIG_KEY_0", "core.autocrlf"),
        ("GIT_CONFIG_VALUE_0", "false"),
    ] {
        std::env::set_var(var, value);
    }
    let data =
        explorer_gpui::domain::wire::canonicalize(root.join("data")).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let dev = |p: &Path| fs::metadata(p).map(|m| m.dev()).map_err(|e| e.to_string());
        if dev(&std::env::temp_dir())? != dev(&data)? {
            return Err("the temp directory and the data home are on different filesystems".into());
        }
    }
    explorer_gpui::ui::file_actions::set_default_trash_lister(private_trash_lister);
    SANDBOX
        .set(Sandbox {
            data,
            #[cfg(unix)]
            inherited_data_home,
        })
        .map_err(|_| "entered twice".to_string())
}

/// Removes earlier runs' sandboxes whose process has exited (Linux: no
/// `/proc` entry). Elsewhere they stay until the OS clears its temp dir.
fn sweep(temp: &Path) {
    if !cfg!(target_os = "linux") {
        return;
    }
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
        .expect("tests/common/sandbox's constructor ran before main")
}

/// The private `XDG_DATA_HOME`, canonical.
#[allow(dead_code)] // Only the suites that trash read it.
pub fn data_home() -> &'static Path {
    &sandbox().data
}

/// The private home trash (`$XDG_DATA_HOME/Trash`).
#[allow(dead_code)] // Only the suites that trash read it.
pub fn home_trash() -> PathBuf {
    data_home().join("Trash")
}

/// Fails unless the trash entry for a file under `fixture` is in the
/// private home trash, and fails if any trash outside the sandbox names
/// `fixture`: the inherited home trash, or the topdir trash of `fixture`'s
/// own volume or of `/tmp`'s. Those are only read, never changed. The
/// fixture's directory name is random, so it identifies this run's entries.
#[cfg(unix)]
#[allow(dead_code)] // Only the suites that trash call it.
pub fn assert_trashed_privately(fixture: &Path) {
    use std::os::unix::fs::MetadataExt as _;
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
    let uid = fs::metadata(data_home()).unwrap().uid();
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
#[cfg(unix)]
fn mount_top(path: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt as _;
    let mut top = explorer_gpui::domain::wire::canonicalize(path).ok()?;
    let dev = fs::metadata(&top).ok()?.dev();
    while let Some(parent) = top.parent() {
        if fs::metadata(parent).ok()?.dev() != dev {
            break;
        }
        top = parent.to_path_buf();
    }
    Some(top)
}

/// The Recycle Bin as every suite's `AppState` lists it: only the private
/// home trash (Linux), nothing elsewhere. The platform lists every mount's
/// trash, the user's included (`/tmp/.Trash-$UID`, removable and network
/// drives); a test that opened the bin would show, select and could
/// restore or purge the user's items. The listing registers its IDs as the
/// platform's does, so restore and purge work on what it shows.
fn private_trash_lister() -> explorer_gpui::ui::file_actions::TrashLister {
    std::rc::Rc::new(|| {
        Box::pin(async {
            #[cfg(target_os = "linux")]
            {
                use explorer_platform::files::freedesktop_trash::inventory::{
                    scan_sources, Source,
                };
                use explorer_platform::files::trash_inventory::{publish, Inventory};
                let source = Source {
                    root: home_trash(),
                    topdir: None,
                };
                let mut inventory = Inventory::default();
                scan_sources(&[source], &mut inventory);
                Ok(publish(inventory))
            }
            #[cfg(not(target_os = "linux"))]
            {
                Ok(explorer_gpui::model::trash::TrashListing {
                    entries: Vec::new(),
                    issues: Vec::new(),
                })
            }
        })
    })
}
