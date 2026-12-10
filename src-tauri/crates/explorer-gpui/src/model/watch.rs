//! Directory change notifications behind a seam: `notify` in the app, a
//! manual source in tests. GPUI's deterministic test scheduler rejects
//! wakeups from foreign threads such as notify's inotify loop, so view tests
//! drive changes through [`ManualWatcher`] while [`NotifyWatcher`] is covered
//! by its own real-filesystem test below.

use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};

/// One message per observed change burst; consumers debounce.
pub type Changes = UnboundedReceiver<()>;

/// Keeps a watch alive; dropping it stops notifications. It may be made
/// on a blocking pool and handed to the UI thread.
pub struct WatchGuard(#[allow(dead_code)] Box<dyn Any + Send>);

impl WatchGuard {
    /// Keeps `owner` (a watcher handle) alive as long as the guard.
    pub(crate) fn new(owner: Box<dyn Any + Send>) -> Self {
        Self(owner)
    }
}

/// A watch made by [`PendingWatch::work`].
pub type Watched = Option<(WatchGuard, Changes)>;

/// A registration that may block on the filesystem (a `stat`, the
/// platform's inotify or ReadDirectoryChangesW registration; a hung mount
/// holds either), as work for a blocking pool, never the UI thread
/// (`DirWatcher::registration`).
/// `W` is what the work makes: a directory watch ([`Watched`]) or a config
/// watch (`model::config_watch`). Run it with
/// `AppState::spawn_registration`, which awaits the gate and then the work
/// on the blocking pool.
pub struct PendingWatch<W = Watched> {
    pub work: Box<dyn FnOnce() -> W + Send>,
    /// Opens when the work may start: a test source's stalled
    /// registration ([`ManualWatcher::stall`]). `None` starts it at once.
    pub gate: Option<futures::channel::oneshot::Receiver<()>>,
    /// What the work registers (`"dir:<path>"`, `"repo:<path>"`): a second
    /// registration of the same target waits until the first one's work
    /// returns, so a hung mount holds one blocking thread however often
    /// its watch is asked for (`AppState::spawn_registration`). `None` is
    /// never held back.
    pub key: Option<String>,
}

impl<W> PendingWatch<W> {
    /// Work that may start at once.
    pub fn ready(work: impl FnOnce() -> W + Send + 'static) -> Self {
        Self {
            work: Box::new(work),
            gate: None,
            key: None,
        }
    }

    /// [`Self::ready`], one at a time per `key` (see [`Self::key`]).
    pub fn keyed(key: String, work: impl FnOnce() -> W + Send + 'static) -> Self {
        Self {
            key: Some(key),
            ..Self::ready(work)
        }
    }
}

/// One registration per target at a time ([`PendingWatch::key`]): a hung
/// mount then holds one blocking thread however often its watch is asked
/// for (`AppState::spawn_registration`).
#[derive(Clone, Default)]
pub struct RegistrationLocks(Arc<Mutex<InFlight>>);

/// Registration work running per target, each resolving when it lets go.
type InFlight = std::collections::HashMap<
    String,
    futures::future::Shared<futures::channel::oneshot::Receiver<()>>,
>;

impl RegistrationLocks {
    fn map(&self) -> std::sync::MutexGuard<'_, InFlight> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits until no registration of `key` runs, then holds `key` until
    /// the permit drops.
    pub async fn acquire(&self, key: String) -> RegistrationPermit {
        loop {
            let running = {
                let mut map = self.map();
                match map.get(&key) {
                    Some(running) => running.clone(),
                    None => {
                        let (done, rx) = futures::channel::oneshot::channel();
                        map.insert(key.clone(), futures::FutureExt::shared(rx));
                        return RegistrationPermit {
                            locks: self.clone(),
                            key,
                            done: Some(done),
                        };
                    }
                }
            };
            // Resolves when the holder lets go, however it does: the
            // permit frees the key before it wakes anyone, so this loop
            // never sees a released key still held.
            let _ = running.await;
        }
    }

    /// Whether a registration of `key` runs now.
    pub fn held(&self, key: &str) -> bool {
        self.map().contains_key(key)
    }
}

/// Holds a target's registration ([`RegistrationLocks::acquire`]).
/// Dropping it frees the target and wakes whoever waits for it, also when
/// the work panicked or was dropped before it ran: otherwise every waiter
/// would find the key still held by a holder that can never let go.
pub struct RegistrationPermit {
    locks: RegistrationLocks,
    key: String,
    done: Option<futures::channel::oneshot::Sender<()>>,
}

impl Drop for RegistrationPermit {
    fn drop(&mut self) {
        self.locks.map().remove(&self.key);
        if let Some(done) = self.done.take() {
            let _ = done.send(());
        }
    }
}

pub trait DirWatcher {
    /// Watches `dir` non-recursively. `None` when the platform refuses.
    /// Blocks while the registration does: call it off the UI thread, or
    /// use [`DirWatcher::registration`].
    fn watch(&self, dir: &Path) -> Option<(WatchGuard, Changes)>;

    /// [`DirWatcher::watch`] as work for a blocking pool.
    fn registration(&self, dir: &Path) -> PendingWatch;

    /// Watches a repository's whole work tree (and its `.git`), as the
    /// WebView's git watch does (`git_watch/target.rs`): reports every change
    /// except access and git's own lock-file churn. Blocks on the root's
    /// `stat`: use [`DirWatcher::repo_registration`] from the UI thread.
    fn watch_repo(&self, root: &Path) -> Option<(WatchGuard, Changes)>;

    /// [`DirWatcher::watch_repo`] as work for a blocking pool.
    fn repo_registration(&self, root: &Path) -> PendingWatch;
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
///
/// A native watch follows the directory it was registered on, not its path:
/// when the directory is renamed away or deleted and another takes its
/// path, the old watch hears nothing more (the WebView's `git-cache-lifetime`
/// "root replaced" case). Every watch here therefore also watches the
/// parent, treats a remove or rename of the directory (or an ancestor) as a
/// lost root, as `git_watch`'s `lost_root` does, and registers again on
/// whatever directory then has the path, reporting a change each time. On
/// ext4 `rm -rf d && mkdir d` reuses the inode, so identity alone cannot see
/// it; the identity poll every [`ROOT_CHECK`] is only a backstop for events
/// a backend drops.
pub struct NotifyWatcher;

impl DirWatcher for NotifyWatcher {
    fn watch(&self, dir: &Path) -> Option<(WatchGuard, Changes)> {
        let root = dir.to_path_buf();
        follow(dir, notify::RecursiveMode::NonRecursive, move |paths| {
            paths.is_empty() || paths.iter().any(|p| p.starts_with(&root))
        })
    }

    fn registration(&self, dir: &Path) -> PendingWatch {
        let dir = dir.to_path_buf();
        PendingWatch::keyed(format!("dir:{}", dir.display()), move || {
            NotifyWatcher.watch(&dir)
        })
    }

    fn repo_registration(&self, root: &Path) -> PendingWatch {
        let root = root.to_path_buf();
        PendingWatch::keyed(format!("repo:{}", root.display()), move || {
            NotifyWatcher.watch_repo(&root)
        })
    }

    /// The recursive registration walks the whole tree, so it runs on the
    /// watch's own thread.
    fn watch_repo(&self, root: &Path) -> Option<(WatchGuard, Changes)> {
        let filter_root = root.to_path_buf();
        follow(root, notify::RecursiveMode::Recursive, move |paths| {
            (paths.is_empty() || paths.iter().any(|p| p.starts_with(&filter_root)))
                && repo_change_is_relevant(&filter_root, paths)
        })
    }
}

/// How often a watch checks that its directory is still the one it
/// registered on (one `stat`), in case a lost-root event never came.
pub const ROOT_CHECK: std::time::Duration = std::time::Duration::from_millis(500);

/// What a watch's thread hears besides changes.
enum Ctl {
    /// The guard dropped.
    Stop,
    /// The directory (or an ancestor) was removed or renamed, seen by the
    /// registration of this generation.
    Lost(u64),
    /// A directory appeared at the path.
    Appeared(u64),
}

/// Stops a watch when dropped: nothing is reported from then on, and its
/// thread drops the native watch.
struct StopOnDrop(std::sync::mpsc::Sender<Ctl>, Stopped);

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

/// One registration of a followed directory: its watcher (on the root and
/// its parent), the identity it was made for and whether the root itself
/// is watched.
struct Registration {
    _watcher: Option<notify::RecommendedWatcher>,
    identity: Option<(u64, u64)>,
    registered: bool,
}

type Relevant = std::sync::Arc<dyn Fn(&[PathBuf]) -> bool + Send + Sync>;

/// Which directory a path names now ([`dir_identity`] in production).
type Identify = fn(&Path) -> Option<(u64, u64)>;

/// What every registration of one followed directory shares.
struct Followed {
    root: PathBuf,
    mode: notify::RecursiveMode,
    tx: UnboundedSender<()>,
    ctl: std::sync::mpsc::Sender<Ctl>,
    relevant: Relevant,
    stopped: Stopped,
    identify: Identify,
}

fn register(f: &Followed, generation: u64) -> Registration {
    use notify::Watcher as _;
    let (root, mode) = (&f.root, f.mode);
    let identity = (f.identify)(root);
    let (events, ctl, event_root, relevant, stopped) = (
        f.tx.clone(),
        f.ctl.clone(),
        root.clone(),
        f.relevant.clone(),
        f.stopped.clone(),
    );
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(event) = res else { return };
        if event.kind.is_access() || stopped.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        if lost_root(&event_root, &event) {
            let _ = ctl.send(Ctl::Lost(generation));
            let _ = events.unbounded_send(());
        } else if event.kind.is_create() && event.paths.contains(&event_root) {
            let _ = ctl.send(Ctl::Appeared(generation));
        } else if relevant(&event.paths) {
            let _ = events.unbounded_send(());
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
        .is_some_and(|w| w.watch(root, mode).is_ok());
    Registration {
        _watcher: watcher,
        identity,
        registered,
    }
}

/// Watches `root` (and its parent, for the root's own removal or return)
/// until the guard drops; see [`NotifyWatcher`]. `relevant` filters the
/// changes reported. A non-recursive watch registers before returning, so
/// no change after the call is missed; a recursive one walks the tree on
/// the watch's thread. `None` when `root` is not a directory now.
fn follow(
    root: &Path,
    mode: notify::RecursiveMode,
    relevant: impl Fn(&[PathBuf]) -> bool + Send + Sync + 'static,
) -> Option<(WatchGuard, Changes)> {
    follow_identified(root, mode, dir_identity, relevant)
}

/// [`follow`] with the identity backstop's notion of "the same directory"
/// injected (tests pin it to model a reused inode).
fn follow_identified(
    root: &Path,
    mode: notify::RecursiveMode,
    identify: Identify,
    relevant: impl Fn(&[PathBuf]) -> bool + Send + Sync + 'static,
) -> Option<(WatchGuard, Changes)> {
    if !root.is_dir() {
        return None;
    }
    let (tx, rx) = unbounded::<()>();
    let (ctl_tx, ctl_rx) = std::sync::mpsc::channel::<Ctl>();
    let stopped = Stopped::default();
    let guard = StopOnDrop(ctl_tx.clone(), stopped.clone());
    let followed = Followed {
        root: root.to_path_buf(),
        mode,
        tx,
        ctl: ctl_tx,
        relevant: std::sync::Arc::new(relevant),
        stopped,
        identify,
    };
    let first = match mode {
        notify::RecursiveMode::NonRecursive => {
            let first = register(&followed, 1);
            if !first.registered {
                return None;
            }
            Some(first)
        }
        notify::RecursiveMode::Recursive => None,
    };
    std::thread::Builder::new()
        .name("dir-watch".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let mut generation = 1u64;
            let f = followed;
            let mut current = first.unwrap_or_else(|| register(&f, 1));
            loop {
                loop {
                    match ctl_rx.recv_timeout(ROOT_CHECK) {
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
                    let _ = f.tx.unbounded_send(());
                }
            }
        })
        .ok()?;
    Some((WatchGuard(Box::new(guard)), rx))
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

type Watch = (PathBuf, UnboundedSender<()>);

/// Test watcher: changes are announced explicitly with [`ManualWatcher::changed`].
#[derive(Clone, Default)]
pub struct ManualWatcher {
    inner: Arc<Mutex<Manual>>,
}

#[derive(Default)]
struct Manual {
    watches: Vec<Watch>,
    /// Folders whose registrations wait, and the gates they wait on.
    stalled: Vec<(PathBuf, Vec<futures::channel::oneshot::Sender<()>>)>,
    /// Folders the watcher refuses.
    refused: Vec<PathBuf>,
    /// Registrations asked for, per folder.
    asked: std::collections::HashMap<PathBuf, usize>,
}

impl ManualWatcher {
    fn inner(&self) -> std::sync::MutexGuard<'_, Manual> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Announces a change in `dir`; returns how many live watches heard it.
    pub fn changed(&self, dir: &Path) -> usize {
        let mut inner = self.inner();
        inner.watches.retain(|(_, tx)| !tx.is_closed());
        inner
            .watches
            .iter()
            .filter(|(p, _)| p == dir)
            .filter(|(_, tx)| tx.unbounded_send(()).is_ok())
            .count()
    }

    /// How many watches on `dir` are still listened to (their receiver,
    /// which the watching task owns, alive): teardown tests check that a closed window let go of its own.
    pub fn live(&self, dir: &Path) -> usize {
        let mut inner = self.inner();
        inner.watches.retain(|(_, tx)| !tx.is_closed());
        inner.watches.iter().filter(|(p, _)| p == dir).count()
    }

    /// Registrations of `dir` hang, as on a hung mount, until
    /// [`ManualWatcher::release`]. One made on the calling thread
    /// ([`DirWatcher::watch`]) would block it: that panics.
    pub fn stall(&self, dir: &Path) {
        self.inner().stalled.push((dir.to_path_buf(), Vec::new()));
    }

    /// How many registrations of `dir` were asked for
    /// ([`DirWatcher::registration`], [`DirWatcher::repo_registration`]):
    /// a watch set that churns asks again and again.
    pub fn asked(&self, dir: &Path) -> usize {
        self.inner().asked.get(dir).copied().unwrap_or(0)
    }

    /// Lets `dir`'s stalled registrations finish.
    pub fn release(&self, dir: &Path) {
        let gates: Vec<_> = {
            let mut inner = self.inner();
            let (released, kept) = std::mem::take(&mut inner.stalled)
                .into_iter()
                .partition::<Vec<_>, _>(|(p, _)| p == dir);
            inner.stalled = kept;
            released.into_iter().flat_map(|(_, gates)| gates).collect()
        };
        for gate in gates {
            let _ = gate.send(());
        }
    }

    /// Whether registrations of `dir` fail (an exhausted inotify budget, a
    /// folder the platform cannot watch).
    pub fn refuse(&self, dir: &Path, refused: bool) {
        let mut inner = self.inner();
        inner.refused.retain(|p| p != dir);
        if refused {
            inner.refused.push(dir.to_path_buf());
        }
    }
}

impl DirWatcher for ManualWatcher {
    fn watch(&self, dir: &Path) -> Option<(WatchGuard, Changes)> {
        let mut inner = self.inner();
        assert!(
            !inner.stalled.iter().any(|(p, _)| p == dir),
            "a hung registration of {} would block the calling thread",
            dir.display()
        );
        if inner.refused.iter().any(|p| p == dir) {
            return None;
        }
        let (tx, rx) = unbounded();
        inner.watches.push((dir.to_path_buf(), tx));
        Some((WatchGuard(Box::new(())), rx))
    }

    fn registration(&self, dir: &Path) -> PendingWatch {
        *self.inner().asked.entry(dir.to_path_buf()).or_default() += 1;
        let gate = self.gate(dir);
        let (watcher, dir) = (self.clone(), dir.to_path_buf());
        PendingWatch {
            work: Box::new(move || watcher.watch(&dir)),
            gate,
            key: None,
        }
    }

    /// Announced with `changed(root)`.
    fn watch_repo(&self, root: &Path) -> Option<(WatchGuard, Changes)> {
        self.watch(root)
    }

    /// Stalls, refuses and counts like [`DirWatcher::registration`].
    fn repo_registration(&self, root: &Path) -> PendingWatch {
        self.registration(root)
    }
}

impl ManualWatcher {
    /// The gate a registration of `dir` waits on while `dir` is stalled.
    fn gate(&self, dir: &Path) -> Option<futures::channel::oneshot::Receiver<()>> {
        let mut inner = self.inner();
        inner
            .stalled
            .iter_mut()
            .find(|(p, _)| p == dir)
            .map(|(_, gates)| {
                let (tx, rx) = futures::channel::oneshot::channel();
                gates.push(tx);
                rx
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        repo_change_is_relevant, DirWatcher, ManualWatcher, NotifyWatcher, RegistrationLocks,
    };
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

    /// Waits until `rx` hears anything (the replacement's own report).
    fn reported(rx: &mut super::Changes, what: &str) {
        let deadline = Instant::now() + super::ROOT_CHECK * 4 + Duration::from_secs(2);
        while rx.try_recv().is_err() {
            assert!(Instant::now() < deadline, "{what}: not reported");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The review's case: on ext4 `rm -rf d && mkdir d` usually reuses the
    /// inode, so only the removal event shows the watch was lost. Whether
    /// the inode is reused here depends on what else the filesystem is
    /// doing, so the next test pins the identity to make that case certain.
    #[test]
    fn repo_watch_follows_a_deleted_and_recreated_root() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let (guard, mut rx) = NotifyWatcher.watch_repo(&root).expect("watch");
        heard(&mut rx, &root, "before deletion");

        std::fs::remove_dir_all(&root).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        reported(&mut rx, "the deletion");
        heard(&mut rx, &root, "after recreation");
        heard(&mut rx, &root, "still observing");
        drop(guard);
    }

    /// A replacement the identity poll cannot tell apart (a reused inode,
    /// modelled by an identity that only says whether a directory is
    /// there) is followed through the removal event alone.
    #[test]
    fn a_lost_root_is_followed_even_when_its_identity_is_unchanged() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let blind: super::Identify = |p| p.is_dir().then_some((0, 0));
        let filter_root = root.clone();
        let (guard, mut rx) = super::follow_identified(
            &root,
            notify::RecursiveMode::Recursive,
            blind,
            move |paths| paths.is_empty() || paths.iter().any(|p| p.starts_with(&filter_root)),
        )
        .expect("watch");
        heard(&mut rx, &root, "before deletion");

        std::fs::remove_dir_all(&root).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        reported(&mut rx, "the deletion");
        heard(&mut rx, &root, "after recreation");
        heard(&mut rx, &root, "still observing");
        drop(guard);
    }

    /// Pane directories (`watch`) follow a recreated or replaced directory
    /// too, and a sibling's change in the parent is not theirs.
    #[test]
    fn dir_watch_follows_a_recreated_or_replaced_dir_and_ignores_siblings() {
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("listed");
        std::fs::create_dir_all(&dir).unwrap();
        let (guard, mut rx) = NotifyWatcher.watch(&dir).expect("watch");
        heard(&mut rx, &dir, "before");

        std::fs::write(base.path().join("sibling.txt"), "x").unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            rx.try_recv().is_err(),
            "a sibling's change is not the dir's"
        );

        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        reported(&mut rx, "the deletion");
        heard(&mut rx, &dir, "after recreation");

        std::fs::rename(&dir, base.path().join("retired")).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        reported(&mut rx, "the rename");
        heard(&mut rx, &dir, "after replacement");
        drop(guard);
    }

    #[test]
    fn only_removing_or_renaming_the_root_or_an_ancestor_loses_it() {
        use notify::event::{CreateKind, ModifyKind, RemoveKind, RenameMode};
        use notify::{Event, EventKind};
        let root = PathBuf::from("/a/repo");
        let ev = |kind, p: &str| Event::new(kind).add_path(PathBuf::from(p));
        assert!(super::lost_root(
            &root,
            &ev(EventKind::Remove(RemoveKind::Folder), "/a/repo")
        ));
        assert!(super::lost_root(
            &root,
            &ev(EventKind::Remove(RemoveKind::Any), "/a")
        ));
        assert!(super::lost_root(
            &root,
            &ev(
                EventKind::Modify(ModifyKind::Name(RenameMode::From)),
                "/a/repo"
            )
        ));
        assert!(!super::lost_root(
            &root,
            &ev(EventKind::Remove(RemoveKind::File), "/a/repo/f")
        ));
        assert!(!super::lost_root(
            &root,
            &ev(EventKind::Remove(RemoveKind::Folder), "/a/other")
        ));
        assert!(!super::lost_root(
            &root,
            &ev(EventKind::Create(CreateKind::Folder), "/a/repo")
        ));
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

    /// Work that panics while it holds its target lets go of it: the next
    /// registration of that target runs its own work, and the waiters do
    /// not spin on a key nobody can release.
    #[test]
    fn a_panicking_registration_lets_the_next_one_of_its_target_run() {
        use futures::executor::block_on;
        let locks = RegistrationLocks::default();
        let permit = block_on(locks.acquire("dir:/x".into()));
        // A waiter queues behind the holder.
        let waiter = {
            let locks = locks.clone();
            std::thread::spawn(move || drop(block_on(locks.acquire("dir:/x".into()))))
        };
        std::thread::sleep(Duration::from_millis(50));
        assert!(!waiter.is_finished(), "the waiter waits for the holder");
        let panicked = std::thread::spawn(move || {
            let _held = permit;
            panic!("the registration work panicked");
        })
        .join();
        assert!(panicked.is_err());
        // Bounded: a waiter stuck on a key nobody releases fails here
        // instead of hanging the suite.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !waiter.is_finished() {
            assert!(
                Instant::now() < deadline,
                "the waiter never got the target after its holder panicked"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        waiter.join().expect("the waiter ran");
        assert!(!locks.held("dir:/x"), "nothing holds the target after");
        // And a later registration takes the target at once.
        drop(block_on(locks.acquire("dir:/x".into())));
    }

    /// A permit dropped before its work ran (the task cancelled while it
    /// waited for the pool) frees its target too; other targets never wait.
    #[test]
    fn a_permit_dropped_unused_frees_its_target_and_others_never_wait() {
        use futures::executor::block_on;
        let locks = RegistrationLocks::default();
        let held = block_on(locks.acquire("repo:/a".into()));
        drop(block_on(locks.acquire("repo:/b".into())));
        assert!(locks.held("repo:/a"));
        drop(held);
        assert!(!locks.held("repo:/a"));
        drop(block_on(locks.acquire("repo:/a".into())));
    }
}
