//! Shared native registration and recovery (`notify`). Lease ownership lives
//! separately (the app's `files/directory_watches.rs`); callbacks never lock
//! that registry or the filesystem service. Moved from the app with the
//! recursive search-cache coverage that uses it (#2046).
use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc, RwLock,
};
use std::time::{Duration, Instant};

pub type Callback = Box<dyn Fn(notify::Result<Event>) + Send + 'static>;
pub type Factory = Box<dyn Fn(Callback) -> notify::Result<Box<dyn Watcher + Send>> + Send>;
pub type Notify = Arc<dyn Fn(Notice) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Direct,
    Recursive,
}

pub enum Notice {
    Changed { path: PathBuf, names: bool },
    Lost(Vec<PathBuf>),
    Invalidated(Vec<PathBuf>),
    Restored { roots: Vec<PathBuf>, refresh: bool },
    Wake,
}

const ACTIVE: u8 = 1;
const FAULTED: u8 = 2;
const RETIRED: u8 = 4;
const DIRTY: u8 = 8;

fn changes_names(kind: EventKind, windows: bool) -> bool {
    // ReadDirectoryChangesW reports FILE_ACTION_MODIFIED as Modify(Any).
    // Names have separate add/remove/rename actions on this backend.
    if windows && kind == EventKind::Modify(notify::event::ModifyKind::Any) {
        return false;
    }
    !matches!(
        kind,
        EventKind::Modify(
            notify::event::ModifyKind::Data(_) | notify::event::ModifyKind::Metadata(_)
        )
    )
}

struct Source {
    // A new source latches faults before activation. Retired sources reject new
    // callbacks; an already accepted callback may finish conservative invalidation.
    state: AtomicU8,
    // Desired roots, including missing ones: a surviving parent registration
    // must still recognize recreation of an uncovered child.
    roots: RwLock<HashSet<PathBuf>>,
    // The requested spellings: a symlink root is removed or renamed at its
    // entry in its own parent, not at its target.
    spelled: Spelled,
    mode: Mode,
    content_edits: bool,
    notify: Notify,
}
impl Source {
    fn new(
        roots: HashSet<PathBuf>,
        spelled: Spelled,
        mode: Mode,
        content_edits: bool,
        notify: Notify,
    ) -> Arc<Self> {
        Arc::new(Self {
            state: AtomicU8::new(0),
            roots: RwLock::new(roots),
            spelled,
            mode,
            content_edits,
            notify,
        })
    }
    fn healthy(&self) -> bool {
        self.state.load(Ordering::Acquire) == ACTIVE
    }
    fn faulted(&self) -> bool {
        self.state.load(Ordering::Acquire) & FAULTED != 0
    }
    fn retire(&self) {
        self.state.store(RETIRED, Ordering::Release);
    }
    fn activate(&self) -> Option<bool> {
        let mut state = self.state.load(Ordering::Acquire);
        loop {
            if state & (ACTIVE | FAULTED | RETIRED) != 0 {
                return None;
            }
            match self.state.compare_exchange_weak(
                state,
                ACTIVE,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(state & DIRTY != 0),
                Err(current) => state = current,
            }
        }
    }
    /// Preserve relevant callbacks received while native registration is still
    /// being installed. If activation wins the race, deliver the event normally.
    fn defer_change(&self) -> bool {
        let mut state = self.state.load(Ordering::Acquire);
        loop {
            if state & (ACTIVE | FAULTED | RETIRED) != 0 {
                return false;
            }
            match self.state.compare_exchange_weak(
                state,
                state | DIRTY,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(current) => state = current,
            }
        }
    }
    fn fault(&self) {
        let previous = self.state.fetch_or(FAULTED, Ordering::AcqRel);
        if previous == ACTIVE {
            let roots = self.roots.read().unwrap().iter().cloned().collect();
            (self.notify)(Notice::Lost(roots));
            (self.notify)(Notice::Wake);
        }
    }
    fn event(&self, result: notify::Result<Event>) {
        self.event_received(result, self.state.load(Ordering::Acquire));
    }
    fn event_received(&self, result: notify::Result<Event>, received_state: u8) {
        #[cfg(any(test, feature = "test-support"))]
        let observed_at = Instant::now();
        if received_state & RETIRED != 0 {
            return;
        }
        let event = match result {
            Ok(event) => event,
            Err(error) => {
                log::warn!("Directory observation error: {error}");
                self.fault();
                return;
            }
        };
        log::debug!(target: "tauri_explorer_lib::native_watch_diagnostics",
            "directory event source={:p} mode={:?} state={} roots={:?} event={:?} rescan={}",
            self, self.mode, self.state.load(Ordering::Acquire),
            self.roots.read().unwrap(), event, event.need_rescan());
        if event.need_rescan() || (event.paths.is_empty() && !event.kind.is_access()) {
            log::debug!(target: "tauri_explorer_lib::native_watch_diagnostics",
                "directory source={:p} classification=fault-rescan-or-empty", self);
            self.fault();
            return;
        }
        if event.kind.is_access() {
            return;
        }
        // Preserve root identity for content/metadata notifications, including
        // Windows' generic modification action. Unknown actions stay conservative.
        let names = changes_names(event.kind, cfg!(target_os = "windows"));
        let roots = self.roots.read().unwrap();
        let mut changed = HashSet::new();
        if cfg!(target_os = "windows")
            && received_state & ACTIVE == 0
            && event.kind == EventKind::Modify(notify::event::ModifyKind::Any)
        {
            // Before root registration, the parent can be our only observer.
            // A root timestamp change may cover child churn in that gap. Keep
            // a catch-up scan without declaring identity lost. Use the normal
            // delivery path if activation wins before we can latch DIRTY.
            changed.extend(
                event
                    .paths
                    .iter()
                    .filter(|path| roots.contains(*path))
                    .cloned(),
            );
        }
        let registration_change = !changed.is_empty();
        let spelled = self.spelled.read().unwrap();
        let root_or_parent = names
            && event.paths.iter().any(|path| {
                roots
                    .iter()
                    .chain(spelled.values().map(|spelled| &spelled.entry))
                    .any(|root| root == path || root.parent() == Some(path.as_path()))
            });
        drop(spelled);
        if root_or_parent {
            log::debug!(target: "tauri_explorer_lib::native_watch_diagnostics",
                "directory source={:p} classification=fault-root-or-parent", self);
            drop(roots);
            self.fault();
            return;
        }
        if self.mode == Mode::Recursive && !self.content_edits && !names && !registration_change {
            return;
        }
        for path in &event.paths {
            match self.mode {
                Mode::Direct => {
                    if let Some(parent) = path.parent().filter(|parent| roots.contains(*parent)) {
                        changed.insert(parent.to_path_buf());
                    }
                }
                Mode::Recursive => {
                    if roots.iter().any(|root| path.starts_with(root)) {
                        changed.insert(path.clone());
                    }
                }
            }
        }
        drop(roots);
        let names = names || registration_change;
        if !changed.is_empty() && self.defer_change() {
            log::debug!(target: "tauri_explorer_lib::native_watch_diagnostics",
                "directory source={:p} classification=deferred changed={changed:?}", self);
            return;
        }
        log::debug!(target: "tauri_explorer_lib::native_watch_diagnostics",
            "directory source={:p} classification=deliver-or-ignore state={} changed={changed:?}",
            self, self.state.load(Ordering::Acquire));
        for path in changed {
            if !self.healthy() {
                break;
            }
            #[cfg(any(test, feature = "test-support"))]
            let delivered_path = path.clone();
            (self.notify)(Notice::Changed { path, names });
            #[cfg(any(test, feature = "test-support"))]
            if names {
                let paths = match self.mode {
                    Mode::Recursive => vec![delivered_path],
                    Mode::Direct => event
                        .paths
                        .iter()
                        .filter(|path| path.parent() == Some(delivered_path.as_path()))
                        .cloned()
                        .collect(),
                };
                test_doubles::record_change(self.mode, &paths, observed_at);
            }
        }
    }
}

#[derive(Clone)]
struct Retry {
    at: Instant,
    failures: u32,
}
impl Retry {
    fn after(previous: Option<&Self>, now: Instant) -> Self {
        let failures = previous.map_or(1, |retry| retry.failures.saturating_add(1));
        Self {
            at: now + Duration::from_millis(100 * (1u64 << failures.min(8))),
            failures,
        }
    }
}

/// Read-only health retains the callback's live fault/retirement state, so
/// publishing a snapshot never hides a native error that arrives afterward.
pub struct Coverage {
    source: Arc<Source>,
    /// Covered spellings.
    covered: HashSet<PathBuf>,
}

impl Coverage {
    pub fn healthy(&self, path: &Path) -> bool {
        self.source.healthy() && self.covered.contains(path)
    }
}

/// Where a requested spelling is registered (PLAT-2). inotify keeps one
/// watch per inode in an instance, and `notify` reports it under the spelling
/// added last, so two spellings of one directory (a symlink and its target, or
/// a root and another root's parent through a symlink) shared one watch that
/// only one spelling heard and either's removal ended.
#[derive(Clone)]
struct Spelling {
    /// The directory's native path. Linux uses the canonical path, resolved
    /// again at every rebuild; a bind mount is a second canonical path and
    /// still aliases.
    key: PathBuf,
    /// The spelling's name in its native parent, whose watch reports the
    /// spelling removed or renamed (a symlink root's own link).
    entry: PathBuf,
}

/// Windows and macOS keep the spelling: Windows canonicalises to verbatim
/// `\\?\` paths that `notify` would report under, and inotify is Linux's.
fn spelling(path: &Path) -> Spelling {
    #[cfg(target_os = "linux")]
    {
        let entry = match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => parent
                .canonicalize()
                .map_or_else(|_| path.to_path_buf(), |parent| parent.join(name)),
            _ => path.to_path_buf(),
        };
        let key = path.canonicalize().unwrap_or_else(|_| entry.clone());
        Spelling { key, entry }
    }
    #[cfg(not(target_os = "linux"))]
    Spelling {
        key: path.to_path_buf(),
        entry: path.to_path_buf(),
    }
}

/// Each requested spelling's registration, shared with the callbacks.
type Spelled = Arc<RwLock<HashMap<PathBuf, Spelling>>>;

/// Names every requested spelling in a notice about native keys: exactly for
/// roots, and by prefix for the paths a recursive observation reports.
fn spelled(mode: Mode, spelled: Spelled, notify: Notify) -> Notify {
    Arc::new(move |notice| {
        let spell = |paths: &[PathBuf], prefix: bool| -> HashSet<PathBuf> {
            let spelled = spelled.read().unwrap();
            let mut spellings = HashSet::new();
            for (spelling, Spelling { key, .. }) in spelled.iter() {
                for path in paths {
                    match path.strip_prefix(key) {
                        Ok(rest) if rest.as_os_str().is_empty() => {
                            spellings.insert(spelling.clone());
                        }
                        Ok(rest) if prefix => {
                            spellings.insert(spelling.join(rest));
                        }
                        _ => {}
                    }
                }
            }
            spellings
        };
        let roots = |roots: Vec<PathBuf>| spell(&roots, false).into_iter().collect();
        match notice {
            Notice::Changed { path, names } => {
                for path in spell(&[path], mode == Mode::Recursive) {
                    notify(Notice::Changed { path, names });
                }
            }
            Notice::Lost(lost) => notify(Notice::Lost(roots(lost))),
            Notice::Invalidated(invalid) => notify(Notice::Invalidated(roots(invalid))),
            Notice::Restored {
                roots: restored,
                refresh,
            } => notify(Notice::Restored {
                roots: roots(restored),
                refresh,
            }),
            Notice::Wake => notify(Notice::Wake),
        }
    })
}

fn covers(
    physical: &HashMap<PathBuf, RecursiveMode>,
    path: &Path,
    mode: RecursiveMode,
) -> bool {
    physical
        .get(path)
        .is_some_and(|&current| current == RecursiveMode::Recursive || current == mode)
}

/// Native registration keyed by [`Spelling::key`]: `desired`, `physical`,
/// `covered`, `missing` and the source's roots hold keys, and every notice
/// names the requested spellings.
pub struct Observation {
    mode: Mode,
    content_edits: bool,
    factory: Factory,
    /// Translates key notices into spellings.
    notify: Notify,
    spelled: Spelled,
    source: Arc<Source>,
    watcher: Option<Box<dyn Watcher + Send>>,
    desired: HashSet<PathBuf>,
    physical: HashMap<PathBuf, RecursiveMode>,
    covered: HashSet<PathBuf>,
    missing: HashMap<PathBuf, Retry>,
    rebuild_retry: Option<Retry>,
    registration_admission: Box<dyn Fn(&Path) -> bool + Send>,
}
impl Observation {
    pub fn coverage(&self) -> Coverage {
        Coverage {
            source: self.source.clone(),
            covered: self
                .spelled
                .read()
                .unwrap()
                .iter()
                .filter(|(_, spelled)| self.covered.contains(&spelled.key))
                .map(|(spelling, _)| spelling.clone())
                .collect(),
        }
    }
    pub fn new(mode: Mode, factory: Factory, notify: Notify) -> Self {
        Self::with_options(mode, false, factory, notify)
    }
    /// Recursive observation that keeps content/metadata edits (not only
    /// directory-entry name changes) and watches each root's parent so a root
    /// removal or rename faults and recovers the watch.
    pub fn new_recursive_all(factory: Factory, notify: Notify) -> Self {
        Self::with_options(Mode::Recursive, true, factory, notify)
    }
    fn with_options(mode: Mode, content_edits: bool, factory: Factory, notify: Notify) -> Self {
        let spellings = Spelled::default();
        let notify = spelled(mode, spellings.clone(), notify);
        Self {
            mode,
            content_edits,
            factory,
            source: Source::new(
                HashSet::new(),
                spellings.clone(),
                mode,
                content_edits,
                notify.clone(),
            ),
            notify,
            spelled: spellings,
            watcher: None,
            desired: HashSet::new(),
            physical: HashMap::new(),
            covered: HashSet::new(),
            missing: HashMap::new(),
            rebuild_retry: None,
            registration_admission: Box::new(|_| true),
        }
    }
    /// The recursive worker supplies live demand checks. Native recovery can
    /// install many roots in one operation, so admission belongs at each root.
    pub fn set_registration_admission(&mut self, admit: impl Fn(&Path) -> bool + Send + 'static) {
        self.registration_admission = Box::new(admit);
    }

    pub fn healthy(&self, path: &Path) -> bool {
        let key = self.key(path);
        key.is_some_and(|key| self.healthy_key(&key))
    }
    fn healthy_key(&self, key: &Path) -> bool {
        self.source.healthy() && self.covered.contains(key)
    }
    fn key(&self, spelling: &Path) -> Option<PathBuf> {
        let spelled = self.spelled.read().unwrap();
        spelled.get(spelling).map(|spelled| spelled.key.clone())
    }
    /// Forgets `spelling`: its key, and whether no spelling names that key now.
    fn unspell(&mut self, spelling: &Path) -> Option<(PathBuf, bool)> {
        let mut spelled = self.spelled.write().unwrap();
        let key = spelled.remove(spelling)?.key;
        let last = !spelled.values().any(|spelled| spelled.key == key);
        Some((key, last))
    }
    /// Admission is by spelling: a key is admitted while any of its spellings is.
    fn admitted(&self, key: &Path) -> bool {
        let spelled = self.spelled.read().unwrap();
        let mut spellings = spelled
            .iter()
            .filter(|(_, spelled)| spelled.key == key)
            .map(|(spelling, _)| spelling.as_path())
            .peekable();
        match spellings.peek() {
            Some(_) => spellings.any(|path| (self.registration_admission)(path)),
            None => (self.registration_admission)(key),
        }
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn needs_work(&self) -> bool {
        self.next_work_at(Instant::now()).is_some()
    }
    pub fn next_work_at(&self, now: Instant) -> Option<Instant> {
        if self.desired.is_empty() {
            return None;
        }
        if self.source.faulted() || self.watcher.is_none() {
            return Some(self.rebuild_retry.as_ref().map_or(now, |retry| retry.at));
        }
        self.missing.values().map(|retry| retry.at).min()
    }
    pub fn add(&mut self, spelling: &Path, retain_failed: bool) -> notify::Result<()> {
        if !(self.registration_admission)(spelling) {
            return Err(unavailable(spelling));
        }
        let key = self.key(spelling);
        let new = key.is_none();
        let key = key.unwrap_or_else(|| {
            let spelled = self::spelling(spelling);
            let key = spelled.key.clone();
            self.spelled
                .write()
                .unwrap()
                .insert(spelling.to_path_buf(), spelled);
            key
        });
        let path = key.as_path();
        self.desired.insert(key.clone());
        self.source.roots.write().unwrap().insert(key.clone());
        let now = Instant::now();
        // A new spelling of a covered key still installs: its parent may be
        // another directory, and its coverage is announced as any install's.
        let result = if !new && self.healthy_key(path) {
            Ok(())
        } else if self.watcher.is_none() || self.source.faulted() {
            if self
                .rebuild_retry
                .as_ref()
                .is_some_and(|retry| retry.at > now)
            {
                Err(unavailable(path))
            } else {
                self.rebuild(now, self.source.faulted()).and_then(|()| {
                    if self.healthy_key(path) {
                        Ok(())
                    } else {
                        Err(unavailable(path))
                    }
                })
            }
        } else if self.missing.get(path).is_some_and(|retry| retry.at > now) {
            Err(unavailable(path))
        } else {
            self.install(path, now, false)
        };
        if result.is_err() && new && !retain_failed {
            let _ = self.remove(spelling);
        }
        result
    }
    fn required(&self, root: &Path) -> Vec<(PathBuf, RecursiveMode)> {
        if self.mode == Mode::Recursive && !self.content_edits {
            return vec![(root.to_path_buf(), RecursiveMode::Recursive)];
        }
        // The root's parent and each spelling's (a symlink's own).
        let spelled = self.spelled.read().unwrap();
        let entries = spelled
            .values()
            .filter(|spelled| spelled.key == root)
            .map(|spelled| spelled.entry.as_path());
        let mut paths: Vec<(PathBuf, RecursiveMode)> = Vec::new();
        for parent in std::iter::once(root)
            .chain(entries)
            .filter_map(Path::parent)
        {
            if !parent.as_os_str().is_empty() && !paths.iter().any(|(path, _)| path == parent) {
                paths.push((parent.to_path_buf(), RecursiveMode::NonRecursive));
            }
        }
        let root_mode = match self.mode {
            Mode::Direct => RecursiveMode::NonRecursive,
            Mode::Recursive => RecursiveMode::Recursive,
        };
        paths.push((root.to_path_buf(), root_mode));
        paths
    }
    fn install(&mut self, path: &Path, now: Instant, refresh: bool) -> notify::Result<()> {
        if !self.admitted(path) {
            return Err(unavailable(path));
        }
        for (physical, mode) in self.required(path) {
            if covers(&self.physical, &physical, mode) {
                continue;
            }
            let result = self.watcher.as_mut().unwrap().watch(&physical, mode);
            log::debug!(target: "tauri_explorer_lib::native_watch_diagnostics",
                "directory install source={:p} root={path:?} physical={physical:?} mode={mode:?} state={} result={result:?}",
                Arc::as_ptr(&self.source), self.source.state.load(Ordering::Acquire));
            if let Err(error) = result {
                let retry = Retry::after(self.missing.get(path), now);
                self.missing.insert(path.to_path_buf(), retry);
                // Recursive installation can fail after installing descendants.
                // Reconstruct the shared watcher rather than advertise partial coverage.
                if self.mode == Mode::Recursive {
                    self.source.fault();
                }
                (self.notify)(Notice::Wake);
                return Err(error);
            }
            self.physical.insert(physical, mode);
        }
        if self.source.faulted() {
            return Err(unavailable(path));
        }
        (self.notify)(Notice::Invalidated(vec![path.to_path_buf()]));
        self.covered.insert(path.to_path_buf());
        self.missing.remove(path);
        (self.notify)(Notice::Restored {
            roots: vec![path.to_path_buf()],
            refresh,
        });
        Ok(())
    }
    /// Batch retirement avoids rebuilding other obsolete overlapping roots.
    pub fn remove_recursive_roots(&mut self, spellings: &[PathBuf]) -> notify::Result<()> {
        assert_eq!(self.mode, Mode::Recursive);
        let keys: Vec<PathBuf> = spellings
            .iter()
            .filter_map(|spelling| self.unspell(spelling))
            .filter_map(|(key, last)| last.then_some(key))
            .collect();
        let mut changed = false;
        for path in &keys {
            changed |= self.desired.remove(path);
            self.source.roots.write().unwrap().remove(path);
            self.covered.remove(path);
            self.missing.remove(path);
        }
        if !changed {
            return Ok(());
        }
        if !self.desired.is_empty() {
            self.source.fault();
        }
        self.rebuild(Instant::now(), false)
    }

    pub fn remove(&mut self, spelling: &Path) -> notify::Result<()> {
        if self.mode == Mode::Recursive {
            return self.remove_recursive_roots(&[spelling.to_path_buf()]);
        }
        let Some((key, last)) = self.unspell(spelling) else {
            return Ok(());
        };
        if last {
            self.desired.remove(&key);
            self.source.roots.write().unwrap().remove(&key);
            self.covered.remove(&key);
            self.missing.remove(&key);
        }
        if self.desired.is_empty() {
            self.source.retire();
            self.watcher = None;
            self.physical.clear();
            self.rebuild_retry = None;
            return Ok(());
        }
        let needed: HashSet<PathBuf> = self
            .desired
            .iter()
            .flat_map(|root| self.required(root))
            .map(|(path, _)| path)
            .collect();
        let obsolete: Vec<PathBuf> = self
            .physical
            .keys()
            .filter(|path| !needed.contains(*path))
            .cloned()
            .collect();
        for path in obsolete {
            match self.watcher.as_mut().unwrap().unwatch(&path) {
                Ok(()) => {
                    self.physical.remove(&path);
                }
                Err(error) if matches!(error.kind, notify::ErrorKind::WatchNotFound) => {
                    self.physical.remove(&path);
                }
                Err(error) => {
                    self.source.fault();
                    return Err(error);
                }
            }
        }
        Ok(())
    }
    pub fn maintain(&mut self, now: Instant) {
        if self.source.faulted() || self.watcher.is_none() {
            if self
                .rebuild_retry
                .as_ref()
                .is_none_or(|retry| retry.at <= now)
            {
                let _ = self.rebuild(now, true);
            }
            return;
        }
        let due: Vec<PathBuf> = self
            .missing
            .iter()
            .filter(|(_, retry)| retry.at <= now)
            .map(|(path, _)| path.clone())
            .collect();
        for path in due {
            let _ = self.install(&path, now, true);
            if self.source.faulted() {
                break;
            }
        }
    }
    pub fn reset(&mut self, spellings: Vec<PathBuf>) -> notify::Result<()> {
        self.resolve(spellings);
        self.source.fault();
        self.rebuild(Instant::now(), true)
    }
    /// Registers `spellings` under their current keys. Every rebuild resolves
    /// them again (#2140), so a symlink root follows its link: a retargeted
    /// link watches its new target and a removed one is missing, not covered.
    /// Resolution runs before the lock: callbacks read the map.
    fn resolve(&mut self, spellings: impl IntoIterator<Item = PathBuf>) {
        let spelled: HashMap<_, _> = spellings
            .into_iter()
            .map(|path| {
                let spelled = spelling(&path);
                (path, spelled)
            })
            .collect();
        self.desired = spelled
            .values()
            .map(|spelled| spelled.key.clone())
            .collect();
        *self.spelled.write().unwrap() = spelled;
    }
    fn rebuild(&mut self, now: Instant, refresh: bool) -> notify::Result<()> {
        let spellings: Vec<PathBuf> = self.spelled.read().unwrap().keys().cloned().collect();
        self.resolve(spellings);
        if self.desired.is_empty() {
            self.source.retire();
            self.watcher = None;
            self.physical.clear();
            self.covered.clear();
            self.missing.clear();
            self.rebuild_retry = None;
            return Ok(());
        }
        // A failed recursive add can leave partial descendants. Discard that
        // candidate, exclude its failing root, and recover healthy siblings on a
        // fresh watcher. Each restart excludes one root, bounding the work.
        // An incremental recursive failure faults the shared source so its
        // partial OS registrations can be discarded. Rebuild healthy siblings
        // immediately, but do not turn that cleanup into a retry before the
        // failed root's deadline (especially after watch-limit exhaustion).
        let mut excluded: HashMap<_, _> = self
            .missing
            .iter()
            .filter(|(root, retry)| {
                self.mode == Mode::Recursive && retry.at > now && self.desired.contains(*root)
            })
            .map(|(root, retry)| (root.clone(), retry.clone()))
            .collect();
        let mut attempted = HashSet::new();
        loop {
            let source = Source::new(
                self.desired.clone(),
                self.spelled.clone(),
                self.mode,
                self.content_edits,
                self.notify.clone(),
            );
            log::debug!(target: "tauri_explorer_lib::native_watch_diagnostics",
                "directory rebuild source={:p} previous={:p} mode={:?} desired={:?} refresh={refresh}",
                Arc::as_ptr(&source), Arc::as_ptr(&self.source), self.mode, self.desired);
            let callback_source = source.clone();
            let built = (self.factory)(Box::new(move |event| callback_source.event(event)));
            let mut watcher = match built {
                Ok(watcher) => watcher,
                Err(error) => {
                    source.retire();
                    self.defer_rebuild(now);
                    return Err(error);
                }
            };
            let mut physical = HashMap::new();
            let mut covered = HashSet::new();
            let mut missing = excluded.clone();
            let mut roots: Vec<_> = self
                .desired
                .iter()
                .filter(|root| !excluded.contains_key(*root))
                .collect();
            // Try untested roots before rewalking successful trees. With stable
            // registration outcomes, each successful tree is revisited only in
            // the final candidate. Changing failures can require further walks.
            roots.sort_by_key(|root| {
                (
                    attempted.contains(*root),
                    !self.missing.contains_key(*root),
                    *root,
                )
            });
            let mut partial = None;
            for root in roots {
                if !self.admitted(root) {
                    continue;
                }
                let mut complete = true;
                for (path, mode) in self.required(root) {
                    if covers(&physical, &path, mode) {
                        continue;
                    }
                    let result = watcher.watch(&path, mode);
                    log::debug!(target: "tauri_explorer_lib::native_watch_diagnostics",
                        "directory register source={:p} root={root:?} physical={path:?} mode={mode:?} state={} result={result:?}",
                        Arc::as_ptr(&source), source.state.load(Ordering::Acquire));
                    if let Err(error) = result {
                        log::warn!(
                            "Directory observation registration failed for {}: {error}",
                            root.display()
                        );
                        // Even PathNotFound may refer to a descendant removed
                        // after part of a recursive tree was installed.
                        if self.mode == Mode::Recursive {
                            partial = Some(root.clone());
                            break;
                        }
                        complete = false;
                        break;
                    }
                    physical.insert(path, mode);
                }
                if partial.is_some() {
                    break;
                }
                if complete {
                    attempted.insert(root.clone());
                    covered.insert(root.clone());
                } else {
                    missing.insert(root.clone(), Retry::after(self.missing.get(root), now));
                }
            }
            if let Some(root) = partial {
                source.retire();
                drop(watcher);
                let retry = Retry::after(self.missing.get(&root), now);
                excluded.insert(root, retry);
                continue;
            }
            if source.faulted() {
                source.retire();
                self.defer_rebuild(now);
                return Err(notify::Error::generic("Observation failed during recovery"));
            }
            // Epochs advance before coverage becomes visible; callbacks during
            // installation request a catch-up refresh after successful activation.
            (self.notify)(Notice::Invalidated(covered.iter().cloned().collect()));
            let Some(dirty) = source.activate() else {
                log::debug!(target: "tauri_explorer_lib::native_watch_diagnostics",
                    "directory activation failed source={:p} state={}",
                    Arc::as_ptr(&source), source.state.load(Ordering::Acquire));
                source.retire();
                self.defer_rebuild(now);
                return Err(notify::Error::generic(
                    "Observation failed during activation",
                ));
            };
            self.source.retire();
            self.source = source;
            self.watcher = Some(watcher);
            self.physical = physical;
            self.covered = covered;
            self.missing = missing;
            self.rebuild_retry = None;
            log::debug!(target: "tauri_explorer_lib::native_watch_diagnostics",
                "directory restored source={:p} covered={:?} missing={:?} refresh={refresh} dirty={dirty}",
                Arc::as_ptr(&self.source), self.covered, self.missing.keys());
            (self.notify)(Notice::Restored {
                roots: self.covered.iter().cloned().collect(),
                refresh: refresh || dirty,
            });
            if !self.missing.is_empty() {
                (self.notify)(Notice::Wake);
            }
            return Ok(());
        }
    }
    fn defer_rebuild(&mut self, now: Instant) {
        self.rebuild_retry = Some(Retry::after(self.rebuild_retry.as_ref(), now));
        (self.notify)(Notice::Wake);
    }
}
impl Drop for Observation {
    fn drop(&mut self) {
        self.source.retire();
    }
}
fn unavailable(path: &Path) -> notify::Error {
    notify::Error::generic(&format!("Observation unavailable for {}", path.display()))
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_doubles;

#[cfg(test)]
#[path = "../../test_support/watch_observation.rs"]
mod tests;
