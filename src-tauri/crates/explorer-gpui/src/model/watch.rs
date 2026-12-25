//! Directory change notifications behind a seam: `notify` in the app, a
//! manual source in tests. GPUI's deterministic test scheduler rejects
//! wakeups from foreign threads such as notify's inotify loop, so view tests
//! drive changes through `ManualWatcher` while [`NotifyWatcher`] is covered
//! by its own real-filesystem test below.

use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use explorer_core::dir_arena::DirArena;
use explorer_core::CoreError;
use explorer_platform::files::is_remote_mount;
use explorer_platform::files::search_watch::native_watcher;
use explorer_platform::files::watch_observation::{Mode, Notice, Observation};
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
    /// registration (`ManualWatcher::stall`). `None` starts it at once.
    pub gate: Option<futures::channel::oneshot::Receiver<()>>,
    /// The work blocks until the test lets it go (`ManualWatcher::hang`):
    /// like a stalled one, it does not keep a headless test from settling.
    pub waits_on_test: bool,
}

impl<W> PendingWatch<W> {
    /// Work that may start at once.
    pub fn ready(work: impl FnOnce() -> W + Send + 'static) -> Self {
        Self {
            work: Box::new(work),
            gate: None,
            waits_on_test: false,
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

    /// [`DirWatcher::registration`] for a folder whose preview alone is drawn.
    /// Its folder's listing already shows the changes that matter, so on a
    /// remote mount it is not looked at itself: a screen of them would be.
    fn preview_registration(&self, dir: &Path) -> PendingWatch {
        self.registration(dir)
    }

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

/// Real watcher. Every watch in the process goes through one registry
/// ([`shared`]): views on one directory share its native registration, and
/// the last guard to drop removes it. A directory is keyed by its canonical
/// path: inotify keeps one watch per inode in an instance, so two spellings
/// (a symlink and its target) registered apart would share one watch that
/// only the last spelling hears and either's removal ends. The key is taken
/// at registration: a symlink retargeted later keeps its old target's watch
/// until the pane's F5 registers it anew (WATCH-1).
///
/// Folder watches are the platform's direct [`Observation`], the one the
/// WebView's `fs_watcher` uses, one per filesystem: one native watcher for
/// every folder on it (Linux allows 128 inotify instances per user by
/// default; WATCH-1), watching each folder and its parent. A folder removed,
/// renamed away or replaced is reported (`Notice::Lost`), and so is the
/// registration that follows it to whatever then has the path
/// (`Notice::Restored`). An observation registers one folder at a time, so a
/// registration stuck in the kernel (a dead network mount) holds up its own
/// filesystem's later registrations, releases and recovery, and no other
/// filesystem's (DV2-R2).
///
/// A remote mount ([`is_remote_mount`]) reports no change made on the other
/// machine, so its worker also lists each folder a view lists there every
/// [`REMOTE_POLL`] and announces one that differs. Views hear that as any
/// other change: an unchanged folder costs them nothing.
///
/// Repository watches are recursive and must hear content edits, which the
/// platform's recursive observation (names only, for the search cache)
/// drops, so each repository root keeps its own native watcher ([`follow`]),
/// shared by every view on it as the WebView's git watch keeps one per
/// repository.
pub struct NotifyWatcher;

/// How often a remote mount's watched folders are listed. A mount that
/// caches its listings shows a change only once its own cache expires.
pub const REMOTE_POLL: Duration = Duration::from_secs(5);
/// The longest rest between two looks, however slow the last one was.
const REMOTE_POLL_MAX: Duration = Duration::from_secs(60);

impl DirWatcher for NotifyWatcher {
    fn watch(&self, dir: &Path) -> Option<(WatchGuard, Changes)> {
        shared().watch(Kind::Folder, dir, true)
    }

    fn preview_registration(&self, dir: &Path) -> PendingWatch {
        let dir = dir.to_path_buf();
        PendingWatch::ready(move || shared().watch(Kind::Folder, &dir, false))
    }

    fn registration(&self, dir: &Path) -> PendingWatch {
        let dir = dir.to_path_buf();
        PendingWatch::ready(move || NotifyWatcher.watch(&dir))
    }

    fn repo_registration(&self, root: &Path) -> PendingWatch {
        let root = root.to_path_buf();
        PendingWatch::ready(move || NotifyWatcher.watch_repo(&root))
    }

    /// The recursive registration walks the whole tree, so it runs on the
    /// watch's own thread.
    fn watch_repo(&self, root: &Path) -> Option<(WatchGuard, Changes)> {
        shared().watch(Kind::Repo, root, false)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Folder,
    Repo,
}

/// What a remote folder held when it was last listed; the error is whether it
/// was gone.
type Listing = Result<DirArena, bool>;

fn list(dir: &Path) -> Listing {
    crate::model::pane::read_listing(&crate::domain::wire::to_wire(dir))
        .map_err(|e| matches!(e, CoreError::NotFound(_)))
}

/// Which filesystem a directory is on: `st_dev`, or elsewhere a hash of
/// its path's root (a drive or a network share).
type DeviceId = u64;

type Key = (Kind, DeviceId, PathBuf);

/// Who hears each watched directory (a dropped [`Listener`]'s sender is
/// closed until its filesystem's worker prunes it). Native callbacks lock
/// only this, and nothing that blocks runs under it.
type Listeners = Arc<Mutex<HashMap<Key, Vec<UnboundedSender<()>>>>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn announce(listeners: &Listeners, key: Key) {
    for tx in lock(listeners).get(&key).into_iter().flatten() {
        let _ = tx.unbounded_send(());
    }
}

/// The directory `path` names now, as watched: its canonical path and its
/// filesystem. `None` when it is not a directory. It blocks on a hung
/// mount, so it runs before any lock.
#[cfg(unix)]
fn resolve(path: &Path) -> Option<(PathBuf, DeviceId)> {
    use std::os::unix::fs::MetadataExt as _;
    let canonical = path.canonicalize().ok()?;
    let meta = std::fs::metadata(&canonical).ok()?;
    meta.is_dir().then(|| (canonical, meta.dev()))
}

/// Windows spells a canonical path verbatim (`\\?\C:\…`), and `notify`
/// would report changes under that spelling, so the path is not canonicalised
/// but converged by the platform's directory identity (L:799).
#[cfg(not(unix))]
fn resolve(path: &Path) -> Option<(PathBuf, DeviceId)> {
    resolve_with(path, explorer_platform::files::directory_identity::resolve)
}

/// [`resolve`] with the identity function supplied. Spellings of one
/// directory (separators, drive or component case, trailing separator)
/// converge on one path, so they share one lease and one registry key
/// instead of owning one OS watch twice (`docs/lessons/799-...`).
#[cfg(any(not(unix), test))]
fn resolve_with(path: &Path, identity: impl Fn(&str) -> String) -> Option<(PathBuf, DeviceId)> {
    use std::hash::{Hash as _, Hasher as _};
    let path = crate::domain::wire::native(&identity(&crate::domain::wire::to_wire(path)));
    if !path.is_dir() {
        return None;
    }
    let mut volume = std::collections::hash_map::DefaultHasher::new();
    path.components().next().hash(&mut volume);
    Some((path, volume.finish()))
}

struct Shared {
    /// Locked only to find or add a filesystem.
    devices: Mutex<HashMap<DeviceId, Arc<Device>>>,
    listeners: Listeners,
}

/// The process's one watch registry.
fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| {
        #[cfg(target_os = "linux")]
        follow_mounts();
        Shared {
            devices: Mutex::default(),
            listeners: Listeners::default(),
        }
    })
}

/// A filesystem mounted over a watched folder (or above it), or unmounted
/// from under it, changes the directory its path names without an event
/// `notify` reports (it drops `IN_UNMOUNT`). On every change to the mount
/// points (the platform's mount-table watch), the folders at or under a
/// mount point that came or went register again where their paths now lead
/// ([`Shared::remounted`]); no other folder hears anything.
#[cfg(target_os = "linux")]
fn follow_mounts() {
    use explorer_platform::files::linux_mount_watch::MountTableWatch;
    crate::model::platform::spawn_detached(Box::pin(async move {
        let mountinfo = Path::new("/proc/self/mountinfo");
        match MountTableWatch::spawn_mount_points(mountinfo, |points| shared().remounted(points)) {
            Ok(_watch) => std::future::pending::<()>().await,
            Err(e) => log::warn!("mount-table watch did not start: {e}"),
        }
    }));
}

impl Shared {
    /// Mount `points` came or went: every filesystem's worker moves the
    /// folders it watches at or under one of them. Only Linux follows the
    /// mount table (`follow_mounts`).
    #[cfg(target_os = "linux")]
    fn remounted(&self, points: Vec<PathBuf>) {
        if points.is_empty() {
            return;
        }
        for device in lock(&self.devices).values() {
            lock(&device.remounted).extend(points.iter().cloned());
            let _ = device.wake.send(());
        }
    }

    /// Wakes every filesystem's worker (a listener went, on whichever
    /// filesystem it was moved to).
    fn wake_all(&self) {
        for device in lock(&self.devices).values() {
            let _ = device.wake.send(());
        }
    }

    /// The filesystem `id`'s registrations, made (with its worker) on first
    /// use and kept until its worker finds it idle.
    fn device(&self, id: DeviceId) -> Arc<Device> {
        lock(&self.devices)
            .entry(id)
            .or_insert_with(|| Device::start(id, self.listeners.clone()))
            .clone()
    }

    /// A listener on `path`'s shared watch, registering it natively if it
    /// is the first. `None` when `path` is not a directory now, or the
    /// platform refuses a repository. `look` asks for a remote folder to be
    /// listed regularly.
    fn watch(&self, kind: Kind, path: &Path, look: bool) -> Option<(WatchGuard, Changes)> {
        let (path, id) = resolve(path)?;
        // It would read every folder of a remote work tree to hear nothing.
        if kind == Kind::Repo && is_remote_mount(&path) {
            return None;
        }
        let (tx, rx) = unbounded();
        let registered = self.attach(kind, path, id, std::slice::from_ref(&tx), look);
        let listener = Listener(tx);
        registered.then(|| (WatchGuard(Box::new(listener)), rx))
    }

    /// Adds `senders` to the shared watch of `path` on filesystem `id`,
    /// registering it natively if it is the first; whether it registered
    /// (the platform can refuse a repository).
    fn attach(
        &self,
        kind: Kind,
        path: PathBuf,
        id: DeviceId,
        senders: &[UnboundedSender<()>],
        look: bool,
    ) -> bool {
        // Before the caller reads the folder, so a later poll sees what
        // changed since that read.
        let mut listing = (look && is_remote_mount(&path)).then(|| Arc::new(list(&path)));
        loop {
            let device = self.device(id);
            let mut native = lock(&device.native);
            // Its worker retired it, idle, since the lookup: look up anew.
            if native.retired {
                continue;
            }
            // Listening before registering: nothing the registration hears is lost.
            lock(&self.listeners)
                .entry((kind, id, path.clone()))
                .or_default()
                .extend(senders.iter().cloned());
            return match kind {
                // A folder's demand outlives a failed registration, as the
                // WebView's browsing `observe` does: the observation retries and
                // reports the folder changed once it watches it
                // (`Notice::Restored`), so no read goes unheard.
                Kind::Folder => {
                    let new = !native.watched.contains_key(&path);
                    let seen = native.watched.entry(path.clone()).or_default();
                    if seen.is_none() && listing.is_some() {
                        *seen = listing.take();
                        let _ = device.wake.send(());
                    }
                    if new {
                        if let Err(e) = native.folders.add(&path, true) {
                            log::debug!("watch on {} will retry: {e}", path.display());
                        }
                    }
                    true
                }
                Kind::Repo if native.repos.contains_key(&path) => true,
                Kind::Repo => {
                    let (heard, key) = (self.listeners.clone(), (Kind::Repo, id, path.clone()));
                    follow(&path, move || announce(&heard, key.clone()))
                        .map(|stop| native.repos.insert(path, stop))
                        .is_some()
                }
            };
        }
    }

    /// The listeners of folder `path`, which filesystem `old` no longer
    /// watches (a mount came or went at or above it): registered again where
    /// the path leads now, then told it changed. A folder that is gone is
    /// only told: its view re-reads it and finds it missing.
    fn rejoin(&self, path: PathBuf, senders: Vec<UnboundedSender<()>>) {
        if let Some((path, id)) = resolve(&path) {
            self.attach(Kind::Folder, path, id, &senders, true);
        }
        for tx in &senders {
            let _ = tx.unbounded_send(());
        }
        // A view closed since `settle` took its sender woke only the devices
        // that existed then: its new one prunes it now.
        self.wake_all();
    }
}

/// One filesystem's native registrations: held while one is made (it may
/// block), never by a native callback.
struct Native {
    folders: Observation,
    /// The folders `folders` watches for a listener, with the last listing of
    /// each that is looked at.
    watched: HashMap<PathBuf, Option<Arc<Listing>>>,
    repos: HashMap<PathBuf, StopOnDrop>,
    /// Out of the registry: it watched nothing and its worker ended.
    retired: bool,
}

/// One filesystem's registrations and the worker that releases and
/// recovers them, so a registration stuck there holds up no other
/// filesystem's.
struct Device {
    native: Mutex<Native>,
    /// Wakes the worker: a guard dropped, or the observation needs recovery.
    wake: std::sync::mpsc::Sender<()>,
    /// Mount points that came or went since the worker last settled.
    remounted: Mutex<Vec<PathBuf>>,
}

impl Device {
    fn start(id: DeviceId, listeners: Listeners) -> Arc<Self> {
        let (wake, woken) = std::sync::mpsc::channel();
        let (heard, waker) = (listeners.clone(), wake.clone());
        let folder = move |path| (Kind::Folder, id, path);
        let folders = Observation::new(
            Mode::Direct,
            Box::new(native_watcher),
            Arc::new(move |notice| match notice {
                Notice::Changed { path, .. } => announce(&heard, folder(path)),
                // Watching stopped (the folder's identity changed, or the
                // native watcher failed), or it resumed after such a gap.
                Notice::Lost(roots)
                | Notice::Restored {
                    roots,
                    refresh: true,
                } => {
                    for root in roots {
                        announce(&heard, folder(root));
                    }
                }
                Notice::Wake => {
                    let _ = waker.send(());
                }
                Notice::Invalidated(_) | Notice::Restored { .. } => {}
            }),
        );
        let device = Arc::new(Self {
            native: Mutex::new(Native {
                folders,
                watched: HashMap::new(),
                repos: HashMap::new(),
                retired: false,
            }),
            wake,
            remounted: Mutex::default(),
        });
        let worker = device.clone();
        let started = std::thread::Builder::new()
            .name("dir-watch".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut due: Option<Instant> = None;
                let mut poll_at: Option<Instant> = None;
                loop {
                    match due {
                        Some(at) => {
                            let _ =
                                woken.recv_timeout(at.saturating_duration_since(Instant::now()));
                        }
                        None if woken.recv().is_err() => return,
                        None => {}
                    }
                    while woken.try_recv().is_ok() {}
                    match worker.settle(id, &listeners) {
                        ControlFlow::Continue(next) => due = next,
                        ControlFlow::Break(()) => return,
                    }
                    poll_at = worker.poll(poll_at, id, &listeners);
                    due = due.into_iter().chain(poll_at).min();
                }
            });
        if let Err(e) = started {
            log::warn!("directory watch worker did not start: {e}");
        }
        device
    }

    /// Drops the native registrations nobody listens to any more, and runs
    /// the folder observation's due recovery; returns when more is due, or
    /// breaks once the filesystem watches nothing, leaving the registry.
    fn settle(&self, id: DeviceId, listeners: &Listeners) -> ControlFlow<(), Option<Instant>> {
        let mut native = lock(&self.native);
        let points = std::mem::take(&mut *lock(&self.remounted));
        let Native {
            folders,
            watched,
            repos,
            retired,
        } = &mut *native;
        // A folder at or under a mount point that came or went names another
        // directory now, maybe on another filesystem: it leaves this one, and
        // its listeners register again where its path leads, off this lock
        // (resolving the path can block on the new filesystem).
        for (dir, _) in
            watched.extract_if(|dir, _| points.iter().any(|point| dir.starts_with(point)))
        {
            let _ = folders.remove(&dir);
            let key = (Kind::Folder, id, dir.clone());
            let senders = lock(listeners).remove(&key).unwrap_or_default();
            drop(crate::model::platform::spawn_blocking(move || {
                shared().rejoin(dir, senders);
            }));
        }
        // This filesystem's listeners come only under `native`, so none
        // appears meanwhile; one that goes meanwhile wakes the worker again.
        let heard: HashSet<Key> = {
            let mut listeners = lock(listeners);
            listeners.retain(|_, list| {
                list.retain(|tx| !tx.is_closed());
                !list.is_empty()
            });
            listeners.keys().cloned().collect()
        };
        watched.retain(|dir, _| {
            let keep = heard.contains(&(Kind::Folder, id, dir.clone()));
            if !keep {
                // Forgotten even when the unwatch fails: the observation
                // then rebuilds without it.
                let _ = folders.remove(dir);
            }
            keep
        });
        repos.retain(|root, _| heard.contains(&(Kind::Repo, id, root.clone())));
        if watched.is_empty() && repos.is_empty() {
            // Lock order `native` then `devices`, never the reverse.
            *retired = true;
            lock(&shared().devices).remove(&id);
            return ControlFlow::Break(());
        }
        let now = Instant::now();
        if folders.next_work_at(now).is_some_and(|at| at <= now) {
            folders.maintain(now);
        }
        ControlFlow::Continue(folders.next_work_at(Instant::now()))
    }

    /// Lists the remote folders once `at` is due and announces those that
    /// changed; returns when to list them next, `None` with none to list. The
    /// lock is not held meanwhile: a listing blocks as long as its mount does.
    fn poll(&self, at: Option<Instant>, id: DeviceId, listeners: &Listeners) -> Option<Instant> {
        let folders: Vec<(PathBuf, Arc<Listing>)> = lock(&self.native)
            .watched
            .iter()
            .filter_map(|(dir, listing)| Some((dir.clone(), listing.clone()?)))
            .collect();
        let started = Instant::now();
        if folders.is_empty() {
            return None;
        }
        match at {
            None => return Some(started + REMOTE_POLL),
            Some(at) if at > started => return Some(at),
            Some(_) => {}
        }
        for (dir, last) in folders {
            let now = list(&dir);
            if now == *last {
                continue;
            }
            // One that cannot be read just now (the network went) keeps what
            // is drawn; once it is read again, a view that failed to is told.
            let unreadable = matches!(now, Err(false));
            if let Some(listing) = lock(&self.native).watched.get_mut(&dir) {
                *listing = Some(Arc::new(now));
            }
            if !unreadable {
                announce(listeners, (Kind::Folder, id, dir));
            }
        }
        // A slow mount is not kept busy: it rests longer than it worked.
        let ended = Instant::now();
        let rest = ((ended - started) * 10).clamp(REMOTE_POLL, REMOTE_POLL_MAX);
        Some(ended + rest)
    }
}

/// One view's hold on a shared watch: dropping it ends its changes at once
/// and wakes the workers, one of which drops the native registration if it
/// was the last. The drop never waits on a registration.
struct Listener(UnboundedSender<()>);

impl Drop for Listener {
    fn drop(&mut self) {
        self.0.close_channel();
        shared().wake_all();
    }
}

/// How often a repository watch checks that its root is still the
/// directory it registered on (one `stat`), in case a lost-root event
/// never came.
pub const ROOT_CHECK: std::time::Duration = std::time::Duration::from_millis(500);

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

/// One registration of a followed repository: its watcher (on the root and
/// its parent), the identity it was made for and whether the root itself
/// is watched.
struct Registration {
    _watcher: Option<notify::RecommendedWatcher>,
    identity: Option<(u64, u64)>,
    registered: bool,
}

/// Which directory a path names now ([`dir_identity`] in production).
type Identify = fn(&Path) -> Option<(u64, u64)>;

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
/// every [`ROOT_CHECK`] is only a backstop for events a backend drops.
/// The recursive registration walks the tree on the watch's own thread.
/// `None` when its thread does not start.
fn follow(root: &Path, report: impl Fn() + Send + Sync + 'static) -> Option<StopOnDrop> {
    follow_identified(root, dir_identity, report)
}

/// [`follow`] with the identity backstop's notion of "the same directory"
/// injected (tests pin it to model a reused inode).
fn follow_identified(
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

#[cfg(any(test, feature = "test-support"))]
mod manual {
    use super::*;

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
        /// Folders whose next registration blocks the thread that runs it.
        hang_next: Vec<PathBuf>,
        /// What the blocked registrations wait on.
        hung: Vec<std::sync::mpsc::Sender<()>>,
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

        /// The next registration of `dir` blocks the thread that runs it, as a
        /// `stat` or an inotify add on a hard mount that never answers does,
        /// until [`ManualWatcher::release`]; later ones run as usual (the mount
        /// was replaced at that path).
        pub fn hang(&self, dir: &Path) {
            self.inner().hang_next.push(dir.to_path_buf());
        }

        /// Lets `dir`'s stalled registrations finish, and every hung one.
        pub fn release(&self, dir: &Path) {
            let gates: Vec<_> = {
                let mut inner = self.inner();
                inner.hung.clear();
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
            let hung = {
                let mut inner = self.inner();
                let at = inner.hang_next.iter().position(|p| p == dir);
                at.map(|i| {
                    inner.hang_next.remove(i);
                    let (tx, rx) = std::sync::mpsc::channel::<()>();
                    inner.hung.push(tx);
                    rx
                })
            };
            let (watcher, dir) = (self.clone(), dir.to_path_buf());
            PendingWatch {
                waits_on_test: hung.is_some(),
                work: Box::new(move || {
                    if let Some(hung) = hung {
                        let _ = hung.recv();
                    }
                    watcher.watch(&dir)
                }),
                gate,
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
}

#[cfg(any(test, feature = "test-support"))]
pub use manual::ManualWatcher;

#[cfg(test)]
mod tests {

    /// L:799: case-only spellings of one directory share one watch identity.
    /// The fold stands in for the platform's Windows identity (tested there
    /// with Windows-shaped paths); a directory that is not there has none.
    #[test]
    fn spellings_of_one_directory_resolve_to_one_identity() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("Docs");
        std::fs::create_dir(&real).unwrap();
        let real_wire = crate::domain::wire::to_wire(&real);
        let fold = |spelling: &str| {
            if spelling.eq_ignore_ascii_case(&real_wire) {
                real_wire.clone()
            } else {
                spelling.to_owned()
            }
        };
        let upper = std::path::PathBuf::from(real_wire.to_uppercase());
        let lower = std::path::PathBuf::from(real_wire.to_lowercase());
        let a = super::resolve_with(&upper, fold).unwrap();
        let b = super::resolve_with(&lower, fold).unwrap();
        let c = super::resolve_with(&real, fold).unwrap();
        assert_eq!(a, b);
        assert_eq!(b, c);
        assert_eq!(c.0, real);
        assert!(super::resolve_with(&dir.path().join("gone"), fold).is_none());
    }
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

    /// DV2-R2 with one native watcher per filesystem: a registration stuck
    /// in the kernel (an `inotify_add_watch` on a dead network mount, in a
    /// view's registration or its worker's recovery) holds its filesystem's
    /// lock. Held here on a filesystem no folder is on, a folder elsewhere
    /// still registers and hears, since a view reads a folder only once its
    /// watch landed (SUB-2).
    #[test]
    fn a_registration_stuck_on_one_filesystem_holds_up_no_other() {
        let healthy = tempfile::tempdir().unwrap();
        let stuck = super::shared().device(u64::MAX);
        let (held_tx, held_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _native = super::lock(&stuck.native);
            held_tx.send(()).unwrap();
            let _ = done_rx.recv_timeout(Duration::from_secs(10));
        });
        held_rx.recv().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let dir = healthy.path().to_path_buf();
        std::thread::spawn(move || {
            let _ = tx.send((NotifyWatcher.registration(&dir).work)());
        });
        let landed = rx.recv_timeout(Duration::from_secs(2));
        let outcome = landed.map(|watched| {
            let (_guard, mut changes) = watched.expect("a healthy folder is watched");
            heard(
                &mut changes,
                healthy.path(),
                "a folder on a healthy filesystem",
            );
        });
        drop(done_tx);
        holder.join().unwrap();
        assert!(
            outcome.is_ok(),
            "a healthy folder's watch did not land while another filesystem's was stuck"
        );
    }

    /// A folder on a remote mount, whose changes made elsewhere the platform
    /// never reports (here: none is asked for), is listed when due and
    /// announced only when it differs from the last look.
    #[test]
    fn a_remote_folder_is_announced_when_a_look_finds_it_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        let listeners = super::Listeners::default();
        let device = super::Device::start(u64::MAX - 1, listeners.clone());
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let key = (super::Kind::Folder, u64::MAX - 1, path.clone());
        super::lock(&listeners).insert(key, vec![tx]);
        let look = |at| device.poll(at, u64::MAX - 1, &listeners);
        assert_eq!(look(Some(Instant::now())), None, "nothing to list");
        let listing = Some(super::Arc::new(super::list(&path)));
        super::lock(&device.native)
            .watched
            .insert(path.clone(), listing);

        let now = Instant::now();
        assert!(look(None).unwrap() >= now + super::REMOTE_POLL);
        assert!(look(Some(now)).unwrap() >= now + super::REMOTE_POLL);
        assert!(rx.try_recv().is_err(), "an unchanged folder was announced");

        std::fs::write(path.join("new.txt"), "x").unwrap();
        let later = Some(now + Duration::from_secs(60));
        assert_eq!(look(later), later);
        assert!(rx.try_recv().is_err(), "listed before it was due");
        look(Some(now));
        assert!(rx.try_recv().is_ok(), "the new file was not announced");
        look(Some(now));
        assert!(rx.try_recv().is_err(), "one change was announced twice");

        // After an outage a view that failed to read meanwhile is told.
        let unread = Some(super::Arc::new(Err(false)));
        super::lock(&device.native)
            .watched
            .insert(path.clone(), unread);
        look(Some(now));
        assert!(rx.try_recv().is_ok(), "its return was not announced");

        // The worker looks by itself once woken.
        std::fs::write(path.join("later.txt"), "x").unwrap();
        device.wake.send(()).unwrap();
        let deadline = Instant::now() + super::REMOTE_POLL * 3;
        while rx.try_recv().is_err() {
            assert!(Instant::now() < deadline, "the worker never looked");
            std::thread::sleep(Duration::from_millis(50));
        }

        std::fs::remove_dir_all(&path).unwrap();
        look(Some(now));
        assert!(rx.try_recv().is_ok(), "the folder's end was not announced");
    }

    /// A view closed while its folder moves to the filesystem mounted over
    /// it: `settle` took its sender, the view's drop closed it and woke only
    /// the devices that existed, then `rejoin` made the new one. That device
    /// must still drop the folder and retire. Mounts, so run alone in a
    /// private namespace: `unshare -Urm <lib test binary> --ignored --exact
    /// model::watch::tests::a_closed_sender_rejoined_leaves_no_registration`.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "mounts: run inside unshare -Urm"]
    fn a_closed_sender_rejoined_leaves_no_registration() {
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("moved");
        std::fs::create_dir(&dir).unwrap();
        let mounted = std::process::Command::new("mount")
            .args(["-t", "tmpfs", "watch", dir.to_str().unwrap()])
            .status()
            .is_ok_and(|s| s.success());
        if !mounted {
            return; // needs a private mount namespace
        }
        let (dir, id) = super::resolve(&dir).unwrap();
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        tx.close_channel();
        super::shared().rejoin(dir.clone(), vec![tx]);
        std::thread::sleep(Duration::from_millis(500));
        let left = super::shared()
            .devices
            .lock()
            .unwrap()
            .get(&id)
            .map(|d| super::lock(&d.native).watched.len());
        let _ = std::process::Command::new("umount").arg(&dir).status();
        assert_eq!(left, None, "a closed view's folder is still registered");
    }

    #[test]
    fn notify_watcher_stops_when_the_guard_drops() {
        let dir = tempfile::tempdir().unwrap();
        let (guard, mut rx) = NotifyWatcher.watch(dir.path()).expect("watch");
        drop(guard);
        // What was heard before the drop (any shared folder's loss reports
        // every folder changed) may still be read.
        while rx.try_recv().is_ok() {}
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
        reported(&mut rx, "the replacement");
        heard(&mut rx, &root.join("src"), "after replacement");
        heard(&mut rx, &root, "still observing");
        drop(guard);
    }

    /// Waits until `rx` hears anything (the replacement's own report).
    fn reported(rx: &mut super::Changes, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while rx.try_recv().is_err() {
            assert!(Instant::now() < deadline, "{what}: not reported");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The review's case: on ext4 `rm -rf d && mkdir d` usually reuses the
    /// inode, so only the removal event shows the watch was lost.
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

    /// A directory above the root's parent renamed away and made again: the
    /// native watches (on the root and its parent) follow the old
    /// directories and no event names the root, so only its identity shows it.
    /// Not on Windows, which refuses the rename while a directory inside is
    /// watched.
    #[cfg(not(windows))]
    #[test]
    fn repo_watch_follows_a_replaced_grandparent() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("work/team/repo");
        std::fs::create_dir_all(&root).unwrap();
        let (guard, mut rx) = NotifyWatcher.watch_repo(&root).expect("watch");
        heard(&mut rx, &root, "before replacement");

        std::fs::rename(base.path().join("work"), base.path().join("retired")).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        reported(&mut rx, "the replacement");
        heard(&mut rx, &root, "after replacement");
        drop(guard);
    }

    /// Repositories share no native watcher: closing one neither stops nor
    /// disturbs another's.
    #[test]
    fn dropping_one_repo_watch_leaves_another_undisturbed() {
        let base = tempfile::tempdir().unwrap();
        let (gone, kept) = (base.path().join("a/gone"), base.path().join("b/kept"));
        std::fs::create_dir_all(&gone).unwrap();
        std::fs::create_dir_all(&kept).unwrap();
        let (gone_guard, mut gone_rx) = NotifyWatcher.watch_repo(&gone).expect("watch");
        let (guard, mut rx) = NotifyWatcher.watch_repo(&kept).expect("watch");
        heard(&mut gone_rx, &gone, "the repository to close");
        heard(&mut rx, &kept, "the repository to keep");

        // Windows reports the probe's own writes late, a few at a time.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            std::thread::sleep(Duration::from_millis(500));
            if std::iter::from_fn(|| rx.try_recv().ok()).count() == 0 {
                break;
            }
            assert!(Instant::now() < deadline, "the kept watch never settles");
        }
        drop(gone_guard);
        std::thread::sleep(Duration::from_millis(500));
        assert!(
            rx.try_recv().is_err(),
            "the other repository's watch was lost and made again"
        );
        heard(&mut rx, &kept, "after the other closed");
        drop(guard);
    }

    /// A repository inside another: watching the inner one's parent (for its
    /// own removal) must not make the outer one's watch of that directory
    /// non-recursive.
    #[test]
    fn a_nested_repo_watch_keeps_the_outer_ones_new_directories() {
        let base = tempfile::tempdir().unwrap();
        let outer = base.path().join("outer");
        let inner = outer.join("libs/inner");
        std::fs::create_dir_all(&inner).unwrap();
        let (outer_guard, mut rx) = NotifyWatcher.watch_repo(&outer).expect("watch");
        heard(&mut rx, &outer.join("libs"), "the outer repository");
        let (inner_guard, mut inner_rx) = NotifyWatcher.watch_repo(&inner).expect("watch");
        heard(&mut inner_rx, &inner, "the inner repository");

        let made = outer.join("libs/made");
        std::fs::create_dir(&made).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        while rx.try_recv().is_ok() {}
        heard(&mut rx, &made, "a directory made beside the inner one");
        drop((outer_guard, inner_guard));
    }

    /// A tree the platform watches only in part (a directory it cannot
    /// read; the inotify watch limit fails the same way) keeps the part.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_partly_refused_repo_watch_keeps_what_it_got() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let sealed = dir.path().join("sealed");
        std::fs::create_dir(&sealed).unwrap();
        let mode = |bits| std::fs::set_permissions(&sealed, PermissionsExt::from_mode(bits));
        mode(0o000).unwrap();
        if std::fs::read_dir(&sealed).is_ok() {
            return; // running as root: nothing is refused
        }
        let (guard, mut rx) = NotifyWatcher.watch_repo(dir.path()).expect("watch");
        std::thread::sleep(Duration::from_millis(300));
        // Each retry of the refused part may report once or miss an edit;
        // a watched folder hears most of a steady run of them.
        let mut heard = 0;
        for n in 0..40 {
            while rx.try_recv().is_ok() {}
            std::fs::write(dir.path().join("probe.txt"), n.to_string()).unwrap();
            std::thread::sleep(Duration::from_millis(50));
            heard += usize::from(rx.try_recv().is_ok());
        }
        mode(0o700).unwrap();
        drop(guard);
        assert!(heard > 25, "{heard} of 40 edits in the readable part heard");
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
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let guard = super::follow_identified(&root, blind, move || {
            let _ = tx.unbounded_send(());
        })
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

        // Another test's folder lost on this filesystem makes every view on
        // it re-read (the shared watcher), so one quiet try of three shows a
        // sibling's change is not the dir's.
        let quiet = (0..3).any(|n| {
            while rx.try_recv().is_ok() {}
            std::fs::write(base.path().join("sibling.txt"), n.to_string()).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            rx.try_recv().is_err()
        });
        assert!(quiet, "a sibling's change is not the dir's");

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
}
