//! Directory change notifications behind a seam: `notify` in the app, a
//! manual source in tests. GPUI's deterministic test scheduler rejects
//! wakeups from foreign threads such as notify's inotify loop, so view tests
//! drive changes through [`ManualWatcher`] while [`NotifyWatcher`] is covered
//! by its own real-filesystem test below.

use std::any::Any;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};

/// One message per observed change burst; consumers debounce.
pub type Changes = UnboundedReceiver<()>;

/// Keeps a watch alive; dropping it stops notifications.
pub struct WatchGuard(#[allow(dead_code)] Box<dyn Any>);

impl WatchGuard {
    /// Keeps `owner` (a watcher handle) alive as long as the guard.
    pub(crate) fn new(owner: Box<dyn Any>) -> Self {
        Self(owner)
    }
}

pub trait DirWatcher {
    /// Watches `dir` non-recursively. `None` when the platform refuses.
    fn watch(&self, dir: &Path) -> Option<(WatchGuard, Changes)>;

    /// Watches a repository's whole work tree (and its `.git`), as the
    /// WebView's git watch does (`git_watch/target.rs`): reports every change
    /// except access and git's own lock-file churn.
    fn watch_repo(&self, root: &Path) -> Option<(WatchGuard, Changes)>;
}

/// Whether a change to `paths` under the repository at `root` can change
/// its status (`Target::relevant`): git's `*.lock` and `*~` temporaries
/// inside `.git` are not; anything else is.
pub fn repo_change_is_relevant(root: &Path, paths: &[PathBuf]) -> bool {
    if paths.is_empty() {
        return true;
    }
    let git_dir = root.join(".git");
    paths.iter().any(|path| {
        let name = path.as_os_str().as_encoded_bytes();
        let temporary = name.ends_with(b".lock") || name.ends_with(b"~");
        !(temporary && path.starts_with(&git_dir))
    })
}

/// Real watcher: reports every non-access event in the directory.
pub struct NotifyWatcher;

impl DirWatcher for NotifyWatcher {
    fn watch(&self, dir: &Path) -> Option<(WatchGuard, Changes)> {
        use notify::Watcher as _;
        let (tx, rx) = unbounded::<()>();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if res.is_ok_and(|e| !e.kind.is_access()) {
                let _ = tx.unbounded_send(());
            }
        })
        .ok()?;
        watcher
            .watch(dir, notify::RecursiveMode::NonRecursive)
            .ok()?;
        Some((WatchGuard(Box::new(watcher)), rx))
    }

    /// The recursive registration walks the whole tree, so it runs on its own
    /// thread; the watch lives until the guard drops.
    ///
    /// A native watch follows the directory it was registered on, not its
    /// path: when the root is renamed away or deleted and a new directory
    /// takes its place, the old watch hears nothing more (the WebView's
    /// `git-cache-lifetime` "root replaced" case). The thread checks the
    /// root's identity every [`ROOT_CHECK`] and, when it changes, registers
    /// again on the new directory and reports a change, so a mounted graph
    /// reloads and keeps observing.
    fn watch_repo(&self, root: &Path) -> Option<(WatchGuard, Changes)> {
        use notify::Watcher as _;
        let (tx, rx) = unbounded::<()>();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let root = root.to_path_buf();
        std::thread::Builder::new()
            .name("git-repo-watch".into())
            .spawn(move || {
                let mut replaced = false;
                loop {
                    let watched = dir_identity(&root);
                    let filter_root = root.clone();
                    let events = tx.clone();
                    let watcher =
                        notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                            if let Ok(event) = res {
                                if !event.kind.is_access()
                                    && repo_change_is_relevant(&filter_root, &event.paths)
                                {
                                    let _ = events.unbounded_send(());
                                }
                            }
                        })
                        .ok()
                        .and_then(|mut w| {
                            w.watch(&root, notify::RecursiveMode::Recursive).ok()?;
                            Some(w)
                        });
                    if replaced && watcher.is_some() {
                        // The new directory's state was never observed.
                        let _ = tx.unbounded_send(());
                    }
                    // Until the guard (the sender) drops, or the root's
                    // directory is no longer the one watched.
                    loop {
                        match stop_rx.recv_timeout(ROOT_CHECK) {
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                            _ => return,
                        }
                        let now = dir_identity(&root);
                        if now != watched || (watcher.is_none() && now.is_some()) {
                            break;
                        }
                    }
                    drop(watcher);
                    replaced = true;
                }
            })
            .ok()?;
        Some((WatchGuard(Box::new(stop_tx)), rx))
    }
}

/// How often a repository watch checks that its root is still the
/// directory it registered on (one `stat`).
pub const ROOT_CHECK: std::time::Duration = std::time::Duration::from_millis(500);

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

type Watch = (PathBuf, UnboundedSender<()>);

/// Test watcher: changes are announced explicitly with [`ManualWatcher::changed`].
#[derive(Clone, Default)]
pub struct ManualWatcher {
    watches: Rc<RefCell<Vec<Watch>>>,
}

impl ManualWatcher {
    /// Announces a change in `dir`; returns how many live watches heard it.
    pub fn changed(&self, dir: &Path) -> usize {
        let mut watches = self.watches.borrow_mut();
        watches.retain(|(_, tx)| !tx.is_closed());
        watches
            .iter()
            .filter(|(p, _)| p == dir)
            .filter(|(_, tx)| tx.unbounded_send(()).is_ok())
            .count()
    }

    /// How many watches on `dir` are still listened to (their receiver,
    /// which the watching task owns, alive): teardown tests check that a closed window let go of its own.
    pub fn live(&self, dir: &Path) -> usize {
        let mut watches = self.watches.borrow_mut();
        watches.retain(|(_, tx)| !tx.is_closed());
        watches.iter().filter(|(p, _)| p == dir).count()
    }
}

impl DirWatcher for ManualWatcher {
    fn watch(&self, dir: &Path) -> Option<(WatchGuard, Changes)> {
        let (tx, rx) = unbounded();
        self.watches.borrow_mut().push((dir.to_path_buf(), tx));
        Some((WatchGuard(Box::new(())), rx))
    }

    /// Announced with `changed(root)`.
    fn watch_repo(&self, root: &Path) -> Option<(WatchGuard, Changes)> {
        self.watch(root)
    }
}

#[cfg(test)]
mod tests {
    use super::{repo_change_is_relevant, DirWatcher, ManualWatcher, NotifyWatcher};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    #[test]
    fn notify_watcher_reports_an_external_create() {
        let dir = tempfile::tempdir().unwrap();
        let (_guard, mut rx) = NotifyWatcher.watch(dir.path()).expect("watch");
        std::fs::write(dir.path().join("new.txt"), "x").unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(()) = rx.try_recv() {
                return;
            }
            assert!(Instant::now() < deadline, "no change event within 5s");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn notify_watcher_stops_when_the_guard_drops() {
        let dir = tempfile::tempdir().unwrap();
        let (guard, mut rx) = NotifyWatcher.watch(dir.path()).expect("watch");
        drop(guard);
        std::fs::write(dir.path().join("late.txt"), "x").unwrap();
        std::thread::sleep(Duration::from_millis(200));
        // The sender lives in the dropped watcher: the stream ends, no event.
        assert!(!matches!(rx.try_recv(), Ok(())));
    }

    #[test]
    fn repo_watch_reports_an_edit_in_a_subfolder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("deep/er")).unwrap();
        let (guard, mut rx) = NotifyWatcher.watch_repo(dir.path()).expect("watch");
        // Registration runs on its own thread; retry the edit until heard.
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut n = 0;
        loop {
            std::fs::write(dir.path().join("deep/er/f.txt"), n.to_string()).unwrap();
            n += 1;
            std::thread::sleep(Duration::from_millis(50));
            if let Ok(()) = rx.try_recv() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "no event from a nested edit within 5s"
            );
        }
        drop(guard);
    }

    /// Writes in `dir` until `rx` hears one, within 5 s; then drains.
    fn heard(rx: &mut super::Changes, dir: &std::path::Path, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut n = 0;
        loop {
            std::fs::write(dir.join("probe.txt"), n.to_string()).unwrap();
            n += 1;
            std::thread::sleep(Duration::from_millis(50));
            if let Ok(()) = rx.try_recv() {
                break;
            }
            assert!(Instant::now() < deadline, "{what}: nothing heard within 5s");
        }
        std::thread::sleep(Duration::from_millis(100));
        while rx.try_recv().is_ok() {}
    }

    /// `git-cache-lifetime.spec.ts`, "recovers observation after the
    /// repository root is replaced": a new directory at the root's path is
    /// watched again, and keeps being watched.
    #[test]
    fn repo_watch_follows_a_replaced_root() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("repo");
        std::fs::create_dir_all(root.join("src")).unwrap();
        let (guard, mut rx) = NotifyWatcher.watch_repo(&root).expect("watch");
        heard(&mut rx, &root.join("src"), "before replacement");

        std::fs::rename(&root, base.path().join("retired")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        // The replacement itself is reported once the new root is watched.
        let deadline = Instant::now() + super::ROOT_CHECK * 4 + Duration::from_secs(2);
        loop {
            if let Ok(()) = rx.try_recv() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the replacement was not reported"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        heard(&mut rx, &root.join("src"), "after replacement");
        heard(&mut rx, &root, "still observing");
        drop(guard);
    }

    #[test]
    fn git_lock_churn_is_not_a_repo_change() {
        let root = PathBuf::from("/r");
        let relevant = |p: &str| repo_change_is_relevant(&root, &[PathBuf::from(p)]);
        assert!(!relevant("/r/.git/index.lock"));
        assert!(!relevant("/r/.git/refs/heads/main.lock"));
        assert!(relevant("/r/.git/index"), "the index itself changed");
        assert!(relevant("/r/.git/HEAD"));
        assert!(
            relevant("/r/build.lock"),
            "a work-tree file named .lock is content"
        );
        assert!(relevant("/r/src/a.rs"));
        assert!(
            repo_change_is_relevant(&root, &[]),
            "unknown paths: assume relevant"
        );
        assert!(repo_change_is_relevant(
            &root,
            &[
                PathBuf::from("/r/.git/index.lock"),
                PathBuf::from("/r/.git/index")
            ]
        ));
    }

    #[test]
    fn manual_watcher_targets_live_watches_of_that_dir() {
        let w = ManualWatcher::default();
        let (_g1, mut a) = w.watch("/a".as_ref()).unwrap();
        let (_g2, b) = w.watch("/b".as_ref()).unwrap();
        drop(b);
        assert_eq!(w.changed("/a".as_ref()), 1);
        assert_eq!(w.changed("/b".as_ref()), 0, "dropped receivers are pruned");
        assert!(a.try_recv().is_ok());
    }
}
