//! Following one repository's folder, through its removal and replacement.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::repo_change_is_relevant;

/// How often a repository watch checks that its root is still the
/// directory it registered on (one `stat`), in case a lost-root event
/// never came.
const ROOT_BACKSTOP: std::time::Duration = std::time::Duration::from_secs(2);
/// The same while there is no such directory to watch.
const ROOT_CHECK: std::time::Duration = std::time::Duration::from_millis(500);

/// What a repository watch's thread hears besides changes.
enum Ctl {
    /// The registry dropped it.
    Stop,
    /// The root (or an ancestor) was removed or renamed, seen by the
    /// registration of this generation.
    Lost(u64),
    /// A directory appeared at the path.
    Appeared(u64),
}

/// Stops a repository watch when dropped: nothing is reported from then
/// on, and its thread drops the native watch.
pub(super) struct StopOnDrop(std::sync::mpsc::Sender<Ctl>, Stopped);

type Stopped = std::sync::Arc<std::sync::atomic::AtomicBool>;

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.1.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = self.0.send(Ctl::Stop);
    }
}

/// Whether `event` removes or renames `root` or one of its ancestors
/// (`git_watch::Target::lost_root`).
pub fn lost_root(root: &Path, event: &notify::Event) -> bool {
    (event.kind.is_remove()
        || matches!(
            event.kind,
            notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
        ))
        && event.paths.iter().any(|path| root.starts_with(path))
}

/// One registration of a followed repository: its watcher (on the root and
/// its parent), the identity it was made for and whether the root itself
/// is watched.
struct Registration {
    _watcher: Option<notify::RecommendedWatcher>,
    identity: Option<(u64, u64)>,
    registered: bool,
}

/// Which directory a path names now ([`dir_identity`] in production).
pub(super) type Identify = fn(&Path) -> Option<(u64, u64)>;

/// What every registration of one followed repository shares.
struct Followed {
    root: PathBuf,
    report: Arc<dyn Fn() + Send + Sync>,
    ctl: std::sync::mpsc::Sender<Ctl>,
    stopped: Stopped,
    identify: Identify,
}

fn register(f: &Followed, generation: u64) -> Registration {
    use notify::Watcher as _;
    let root = &f.root;
    let identity = (f.identify)(root);
    let (report, ctl, event_root, stopped) = (
        f.report.clone(),
        f.ctl.clone(),
        root.clone(),
        f.stopped.clone(),
    );
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(event) = res else { return };
        if event.kind.is_access() || stopped.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let paths = &event.paths;
        if lost_root(&event_root, &event) {
            let _ = ctl.send(Ctl::Lost(generation));
            report();
        } else if event.kind.is_create() && paths.contains(&event_root) {
            let _ = ctl.send(Ctl::Appeared(generation));
        } else if (paths.is_empty() || paths.iter().any(|p| p.starts_with(&event_root)))
            && repo_change_is_relevant(&event_root, paths)
        {
            report();
        }
    })
    .ok();
    // The parent first: a root that vanishes between the two registrations
    // is then still heard coming back.
    if let (Some(w), Some(parent)) = (watcher.as_mut(), root.parent()) {
        let _ = w.watch(parent, notify::RecursiveMode::NonRecursive);
    }
    let registered = watcher
        .as_mut()
        .is_some_and(|w| w.watch(root, notify::RecursiveMode::Recursive).is_ok());
    Registration {
        _watcher: watcher,
        identity,
        registered,
    }
}

/// Watches the repository at `root` recursively (and its parent, for the
/// root's own removal or return) until the result drops, calling `report`
/// for every relevant change. A native watch follows the directory it was
/// registered on, not its path: when the root is renamed away or deleted
/// and another directory takes its path, the old watch hears nothing more
/// (the WebView's `git-cache-lifetime` "root replaced" case). So a remove
/// or rename of the root (or an ancestor) is a lost root, as `git_watch`'s
/// `lost_root` is, and the watch registers again on whatever directory then
/// has the path, reporting a change each time. On ext4 `rm -rf d && mkdir
/// d` reuses the inode, so identity alone cannot see it; the identity poll
/// every [`ROOT_BACKSTOP`] is only for events a backend drops, or that no
/// watched folder has (an ancestor further up was renamed).
/// The recursive registration walks the tree on the watch's own thread.
/// `None` when its thread does not start.
pub(super) fn follow(root: &Path, report: impl Fn() + Send + Sync + 'static) -> Option<StopOnDrop> {
    follow_identified(root, dir_identity, report)
}

/// [`follow`] with the identity backstop's notion of "the same directory"
/// injected (tests pin it to model a reused inode).
pub(super) fn follow_identified(
    root: &Path,
    identify: Identify,
    report: impl Fn() + Send + Sync + 'static,
) -> Option<StopOnDrop> {
    let (ctl_tx, ctl_rx) = std::sync::mpsc::channel::<Ctl>();
    let stopped = Stopped::default();
    let guard = StopOnDrop(ctl_tx.clone(), stopped.clone());
    let followed = Followed {
        root: root.to_path_buf(),
        report: Arc::new(report),
        ctl: ctl_tx,
        stopped,
        identify,
    };
    std::thread::Builder::new()
        .name("repo-watch".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let mut generation = 1u64;
            let f = followed;
            let mut current = register(&f, generation);
            loop {
                loop {
                    // Without a watch of its own there may be nothing to hear
                    // of the folder's return from.
                    let check = match current.registered {
                        true => ROOT_BACKSTOP,
                        false => ROOT_CHECK,
                    };
                    match ctl_rx.recv_timeout(check) {
                        Ok(Ctl::Stop) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                            return
                        }
                        Ok(Ctl::Lost(g)) if g == generation => break,
                        Ok(Ctl::Appeared(g)) if g == generation && !current.registered => break,
                        Ok(_) => {}
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            let now = (f.identify)(&f.root);
                            if now != current.identity || (!current.registered && now.is_some()) {
                                break;
                            }
                        }
                    }
                }
                drop(current);
                generation += 1;
                current = register(&f, generation);
                if current.registered && !f.stopped.load(std::sync::atomic::Ordering::SeqCst) {
                    // The new directory's state was never observed.
                    (f.report)();
                }
            }
        })
        .ok()?;
    Some(guard)
}

/// Which directory `path` names now: device and inode on Unix, creation
/// time elsewhere; `None` when nothing is there.
fn dir_identity(path: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_dir() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        Some((meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let created = meta
            .created()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .unwrap_or_default();
        Some((created.as_secs(), u64::from(created.subsec_nanos())))
    }
}
