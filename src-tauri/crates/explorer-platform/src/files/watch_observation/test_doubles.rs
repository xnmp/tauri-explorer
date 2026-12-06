//! Test doubles for native observation (#2046): `NativeHarness`, an injected
//! `notify` watcher factory whose registrations, failures, faults and blocking
//! a test controls, and exact-path change receipts (`subscribe_changes`) that
//! acknowledge a recursive invalidation after the native callback delivered
//! it. Compiled for this crate's tests and, through the `test-support`
//! feature, for the app's fs-watcher tests.

use super::{Callback, Factory, Mode};
use notify::{Config, Error, Event, EventHandler, RecursiveMode, Watcher, WatcherKind};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub enum Failure {
    Generic,
    Missing,
    WatchLimit,
}

impl Failure {
    pub(crate) fn error(self) -> Error {
        match self {
            Self::Generic => Error::generic("injected observation failure"),
            Self::Missing => Error::path_not_found(),
            Self::WatchLimit => Error::new(notify::ErrorKind::MaxFilesWatch),
        }
    }
}

enum DuringWatch {
    Error,
    Event(Event),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeOperation {
    Factory(usize),
    Watch(usize, PathBuf, RecursiveMode),
    Unwatch(usize, PathBuf),
    Drop(usize),
}

#[derive(Default)]
pub(crate) struct NativeState {
    next_generation: usize,
    pub(crate) callbacks: HashMap<usize, Arc<Mutex<Callback>>>,
    registrations: HashMap<usize, HashMap<PathBuf, RecursiveMode>>,
    factory_failures: VecDeque<Failure>,
    watch_failures: HashMap<PathBuf, VecDeque<Failure>>,
    during_watch: HashMap<PathBuf, VecDeque<DuringWatch>>,
    operations: Vec<NativeOperation>,
    gates: HashMap<PathBuf, (mpsc::Sender<()>, mpsc::Receiver<()>)>,
}

#[derive(Clone, Default)]
pub struct NativeHarness(pub(crate) Arc<Mutex<NativeState>>);

impl NativeHarness {
    pub fn factory(&self) -> Factory {
        let shared = Arc::clone(&self.0);
        Box::new(move |callback| {
            let mut state = shared.lock().unwrap();
            let generation = state.next_generation;
            state.next_generation += 1;
            state
                .callbacks
                .insert(generation, Arc::new(Mutex::new(callback)));
            state.registrations.insert(generation, HashMap::new());
            state.operations.push(NativeOperation::Factory(generation));
            if let Some(failure) = state.factory_failures.pop_front() {
                state.registrations.remove(&generation);
                return Err(failure.error());
            }
            drop(state);
            Ok(Box::new(FakeWatcher {
                generation,
                state: Arc::clone(&shared),
            }) as Box<dyn Watcher + Send>)
        })
    }

    pub fn fail_factory_once(&self, failure: Failure) {
        self.0.lock().unwrap().factory_failures.push_back(failure);
    }

    pub fn fail_watch_once(&self, path: &Path, failure: Failure) {
        self.0
            .lock()
            .unwrap()
            .watch_failures
            .entry(path.to_path_buf())
            .or_default()
            .push_back(failure);
    }

    pub fn block_successful_watch_once(
        &self,
        path: &Path,
    ) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        self.0
            .lock()
            .unwrap()
            .gates
            .insert(path.to_path_buf(), (entered_tx, release_rx));
        (entered_rx, release_tx)
    }

    pub fn exhaust_watch_limit_once(&self, path: &Path) {
        self.fail_watch_once(path, Failure::WatchLimit);
    }

    pub fn error_during_watch_once(&self, path: &Path) {
        self.0
            .lock()
            .unwrap()
            .during_watch
            .entry(path.to_path_buf())
            .or_default()
            .push_back(DuringWatch::Error);
    }

    pub fn event_during_watch_once(&self, path: &Path, event: Event) {
        self.0
            .lock()
            .unwrap()
            .during_watch
            .entry(path.to_path_buf())
            .or_default()
            .push_back(DuringWatch::Event(event));
    }

    pub fn emit(&self, generation: usize, event: notify::Result<Event>) {
        let callback = self.0.lock().unwrap().callbacks[&generation].clone();
        (callback.lock().unwrap())(event);
    }

    pub fn latest_generation(&self) -> usize {
        self.0.lock().unwrap().next_generation - 1
    }

    pub fn generation_count(&self) -> usize {
        self.0.lock().unwrap().next_generation
    }

    pub fn registrations(&self, generation: usize) -> HashMap<PathBuf, RecursiveMode> {
        self.0
            .lock()
            .unwrap()
            .registrations
            .get(&generation)
            .cloned()
            .unwrap_or_default()
    }

    pub fn watch_count(&self, path: &Path) -> usize {
        self.0
            .lock()
            .unwrap()
            .operations
            .iter()
            .filter(|op| matches!(op, NativeOperation::Watch(_, watched, _) if watched == path))
            .count()
    }

    pub fn operations(&self) -> Vec<NativeOperation> {
        self.0.lock().unwrap().operations.clone()
    }
}

struct FakeWatcher {
    generation: usize,
    state: Arc<Mutex<NativeState>>,
}

impl Watcher for FakeWatcher {
    fn new<F: EventHandler>(_event_handler: F, _config: Config) -> notify::Result<Self>
    where
        Self: Sized,
    {
        Err(Error::generic("use the injected factory"))
    }

    fn watch(&mut self, path: &Path, mode: RecursiveMode) -> notify::Result<()> {
        let (during, failure, callback) = {
            let mut state = self.state.lock().unwrap();
            state.operations.push(NativeOperation::Watch(
                self.generation,
                path.to_path_buf(),
                mode,
            ));
            let during = state
                .during_watch
                .get_mut(path)
                .and_then(VecDeque::pop_front);
            let failure = state
                .watch_failures
                .get_mut(path)
                .and_then(VecDeque::pop_front);
            let callback = state.callbacks[&self.generation].clone();
            (during, failure, callback)
        };
        match during {
            Some(DuringWatch::Error) => {
                (callback.lock().unwrap())(Err(Error::generic("fault during registration")));
            }
            Some(DuringWatch::Event(event)) => (callback.lock().unwrap())(Ok(event)),
            None => {}
        }
        if let Some(failure) = failure {
            return Err(failure.error());
        }
        let gate = self.state.lock().unwrap().gates.remove(path);
        if let Some((entered, release)) = gate {
            entered.send(()).unwrap();
            release.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        self.state
            .lock()
            .unwrap()
            .registrations
            .get_mut(&self.generation)
            .unwrap()
            .insert(path.to_path_buf(), mode);
        Ok(())
    }

    fn unwatch(&mut self, path: &Path) -> notify::Result<()> {
        let mut state = self.state.lock().unwrap();
        state.operations.push(NativeOperation::Unwatch(
            self.generation,
            path.to_path_buf(),
        ));
        if state
            .registrations
            .get_mut(&self.generation)
            .is_some_and(|registrations| registrations.remove(path).is_some())
        {
            Ok(())
        } else {
            Err(Error::watch_not_found())
        }
    }

    fn kind() -> WatcherKind
    where
        Self: Sized,
    {
        WatcherKind::NullWatcher
    }
}

impl Drop for FakeWatcher {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap();
        state.registrations.remove(&self.generation);
        state
            .operations
            .push(NativeOperation::Drop(self.generation));
    }
}

struct ChangeSubscription {
    id: u64,
    path: PathBuf,
    mode: Mode,
    sender: mpsc::Sender<Instant>,
}

static CHANGE_SUBSCRIPTIONS: Mutex<Vec<ChangeSubscription>> = Mutex::new(Vec::new());
static NEXT_SUBSCRIPTION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// An exact-path receipt after the native callback has invalidated the cache.
/// This acknowledges a particular write; it is not a native-stream drain fence.
pub struct ChangeReceipt {
    id: u64,
    pub(crate) receiver: mpsc::Receiver<Instant>,
}

/// Hang guard, not a latency budget: a loaded CI machine can delay the native
/// callback by many seconds, so this only bounds a write that is never observed.
const ACK_HANG_GUARD: Duration = Duration::from_secs(30);
const _: () = assert!(
    ACK_HANG_GUARD.as_secs() >= 30,
    "hang guard must be at least 30 s"
);

impl ChangeReceipt {
    pub fn wait_after(&self, write_started: Instant) {
        wait_for_acknowledgement(&self.receiver, write_started, ACK_HANG_GUARD);
    }
}

pub(crate) fn wait_for_acknowledgement(
    receiver: &mpsc::Receiver<Instant>,
    write_started: Instant,
    hang_guard: Duration,
) {
    let deadline = Instant::now() + hang_guard;
    loop {
        let observed_at = receiver
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("specific filesystem write was not acknowledged by recursive observation");
        if observed_at >= write_started {
            return;
        }
    }
}

impl Drop for ChangeReceipt {
    fn drop(&mut self) {
        CHANGE_SUBSCRIPTIONS
            .lock()
            .unwrap()
            .retain(|subscription| subscription.id != self.id);
    }
}

pub fn subscribe_changes(path: &Path, mode: Mode) -> ChangeReceipt {
    let (sender, receiver) = mpsc::channel();
    let id = NEXT_SUBSCRIPTION.fetch_add(1, Ordering::Relaxed);
    CHANGE_SUBSCRIPTIONS
        .lock()
        .unwrap()
        .push(ChangeSubscription {
            id,
            path: path.to_path_buf(),
            mode,
            sender,
        });
    ChangeReceipt { id, receiver }
}

pub(crate) fn record_change(mode: Mode, paths: &[PathBuf], observed_at: Instant) {
    for subscription in CHANGE_SUBSCRIPTIONS.lock().unwrap().iter() {
        if subscription.mode == mode && paths.contains(&subscription.path) {
            let _ = subscription.sender.send(observed_at);
        }
    }
}
