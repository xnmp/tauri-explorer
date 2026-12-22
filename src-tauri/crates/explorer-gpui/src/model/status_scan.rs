//! One working-tree status scan per repository change, shared by the git
//! graph's Uncommitted Changes row and the Source Control panel (#431, A:203;
//! `state/git-summary-cache.ts`).
//!
//! A repository change used to cost one full `git status` per consumer: the
//! graph's reload and the SCM panel's refresh each scanned the same tree.
//! Here a caller names the instant its information must postdate (its
//! *floor*: when it saw the change, or when it decided to refresh) and gets
//! the result of any scan that *started* at or after that floor: a finished
//! one, or one still running (it then waits for it). Otherwise it starts its
//! own. A scan that started before a change can have read the tree before
//! it, so it is never handed to a caller whose floor is the change; that is
//! the whole staleness rule, and no time-to-live is involved.
//!
//! Callers take their floor when they *receive* a change, before any
//! debounce, so the graph and the panel woken by the same watcher event
//! share one scan whichever starts it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use explorer_platform::git_scm::GitStatusSummary;

/// A scan's outcome, shared by everyone who waited for it.
pub type ScanResult = Arc<Result<GitStatusSummary, String>>;

/// Repositories whose last scan is kept; older idle ones are dropped.
const MAX_REPOS: usize = 64;

#[derive(Default)]
pub struct StatusScans {
    slots: Mutex<HashMap<String, Slot>>,
    runs: AtomicUsize,
}

#[derive(Default)]
struct Slot {
    /// The newest scan still running.
    running: Option<Arc<Flight>>,
    /// The newest finished scan: when it started, and what it read.
    last: Option<(Instant, ScanResult)>,
}

struct Flight {
    started: Instant,
    outcome: Mutex<Option<ScanResult>>,
    landed: Condvar,
}

impl Flight {
    fn wait(&self) -> ScanResult {
        let mut outcome = self.outcome.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(result) = outcome.as_ref() {
                return result.clone();
            }
            outcome = self.landed.wait(outcome).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// Publishes the owner's outcome when it is dropped, even by a panicking
/// scan, so no waiter is left blocked.
struct Publish<'a> {
    scans: &'a StatusScans,
    root: &'a str,
    flight: Arc<Flight>,
    result: Option<ScanResult>,
}

impl Drop for Publish<'_> {
    fn drop(&mut self) {
        let result = self
            .result
            .take()
            .unwrap_or_else(|| Arc::new(Err("The status scan failed".into())));
        {
            let mut slots = self.scans.lock();
            let slot = slots.entry(self.root.to_string()).or_default();
            if slot
                .running
                .as_ref()
                .is_some_and(|f| Arc::ptr_eq(f, &self.flight))
            {
                slot.running = None;
            }
            // An older scan that finishes after a newer one never replaces it.
            if slot
                .last
                .as_ref()
                .is_none_or(|(started, _)| *started <= self.flight.started)
            {
                slot.last = Some((self.flight.started, result.clone()));
            }
        }
        *self
            .flight
            .outcome
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(result);
        self.flight.landed.notify_all();
    }
}

impl StatusScans {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Slot>> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Blocking: the status of the repository whose work tree is `root`,
    /// from a scan that started at or after `floor`.
    pub fn scan(&self, root: &str, floor: Instant) -> ScanResult {
        self.scan_with(root, floor, || {
            crate::model::git::status_summary(root).map_err(|e| e.to_string())
        })
    }

    /// [`Self::scan`] with the scan itself supplied (tests).
    pub fn scan_with(
        &self,
        root: &str,
        floor: Instant,
        run: impl FnOnce() -> Result<GitStatusSummary, String>,
    ) -> ScanResult {
        let flight = {
            let mut slots = self.lock();
            if let Some(slot) = slots.get(root) {
                if let Some((started, result)) = &slot.last {
                    if *started >= floor {
                        return result.clone();
                    }
                }
                if let Some(flight) = &slot.running {
                    if flight.started >= floor {
                        let flight = flight.clone();
                        drop(slots);
                        return flight.wait();
                    }
                }
            }
            if slots.len() >= MAX_REPOS && !slots.contains_key(root) {
                prune(&mut slots);
            }
            let flight = Arc::new(Flight {
                started: Instant::now(),
                outcome: Mutex::new(None),
                landed: Condvar::new(),
            });
            slots.entry(root.to_string()).or_default().running = Some(flight.clone());
            flight
        };
        self.runs.fetch_add(1, Ordering::Relaxed);
        let mut publish = Publish {
            scans: self,
            root,
            flight,
            result: None,
        };
        let result: ScanResult = Arc::new(run());
        publish.result = Some(result.clone());
        drop(publish);
        result
    }

    /// The newest finished scan of `root`, however old, if it succeeded.
    pub fn last(&self, root: &str) -> Option<GitStatusSummary> {
        let slots = self.lock();
        let (_, result) = slots.get(root)?.last.as_ref()?;
        result.as_ref().as_ref().ok().cloned()
    }

    /// How many scans actually ran (tests: one per change, not per consumer).
    pub fn runs(&self) -> usize {
        self.runs.load(Ordering::Relaxed)
    }
}

/// Drops the idle repositories with the oldest finished scans until there is
/// room for one more.
fn prune(slots: &mut HashMap<String, Slot>) {
    let mut idle: Vec<(Instant, String)> = slots
        .iter()
        .filter(|(_, s)| s.running.is_none())
        .map(|(root, s)| (s.last.as_ref().map(|(t, _)| *t), root.clone()))
        .map(|(t, root)| (t.unwrap_or_else(Instant::now), root))
        .collect();
    idle.sort();
    let excess = slots.len() + 1 - MAX_REPOS;
    for (_, root) in idle.into_iter().take(excess) {
        slots.remove(&root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    fn summary(branch: &str) -> Result<GitStatusSummary, String> {
        Ok(GitStatusSummary {
            is_repo: true,
            repo_root: Some("/r".into()),
            branch: Some(branch.into()),
            detached: false,
            staged: Vec::new(),
            changes: Vec::new(),
            untracked: Vec::new(),
            merge: Vec::new(),
            op_state: "clean".into(),
        })
    }

    fn branch(r: &ScanResult) -> String {
        r.as_ref().as_ref().unwrap().branch.clone().unwrap()
    }

    #[test]
    fn a_caller_whose_change_predates_a_finished_scan_reuses_it() {
        let scans = StatusScans::default();
        let change = Instant::now();
        let first = scans.scan_with("/r", change, || summary("a"));
        let second = scans.scan_with("/r", change, || summary("b"));
        assert_eq!(branch(&first), "a");
        assert_eq!(branch(&second), "a", "the scan started after the change");
        assert_eq!(scans.runs(), 1);
    }

    #[test]
    fn a_change_after_a_scan_started_forces_a_new_one() {
        let scans = StatusScans::default();
        scans.scan_with("/r", Instant::now(), || summary("old"));
        std::thread::sleep(Duration::from_millis(2));
        let change = Instant::now();
        let fresh = scans.scan_with("/r", change, || summary("new"));
        assert_eq!(branch(&fresh), "new");
        assert_eq!(scans.runs(), 2);
        // Later callers of the same change share the fresh one.
        assert_eq!(
            branch(&scans.scan_with("/r", change, || summary("x"))),
            "new"
        );
    }

    #[test]
    fn repositories_never_share_scans() {
        let scans = StatusScans::default();
        let at = Instant::now();
        scans.scan_with("/a", at, || summary("a"));
        assert_eq!(branch(&scans.scan_with("/b", at, || summary("b"))), "b");
    }

    #[test]
    fn concurrent_callers_join_the_running_scan() {
        let scans = Arc::new(StatusScans::default());
        let floor = Instant::now();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let owner = {
            let scans = scans.clone();
            std::thread::spawn(move || {
                scans.scan_with("/r", floor, move || {
                    started_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    summary("shared")
                })
            })
        };
        started_rx.recv().unwrap();
        let joiner = {
            let scans = scans.clone();
            std::thread::spawn(move || scans.scan_with("/r", floor, || summary("own")))
        };
        // The joiner is blocked on the running scan, not running its own.
        std::thread::sleep(Duration::from_millis(50));
        assert!(!joiner.is_finished());
        release_tx.send(()).unwrap();
        assert_eq!(branch(&owner.join().unwrap()), "shared");
        assert_eq!(branch(&joiner.join().unwrap()), "shared");
        assert_eq!(scans.runs(), 1);
    }

    #[test]
    fn a_change_during_a_running_scan_does_not_join_it() {
        let scans = Arc::new(StatusScans::default());
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let owner = {
            let scans = scans.clone();
            std::thread::spawn(move || {
                scans.scan_with("/r", Instant::now(), move || {
                    started_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    summary("before the change")
                })
            })
        };
        started_rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(2));
        let change = Instant::now();
        let after = scans.scan_with("/r", change, || summary("after the change"));
        assert_eq!(branch(&after), "after the change");
        release_tx.send(()).unwrap();
        owner.join().unwrap();
        // The older scan landing later never replaces the newer result.
        assert_eq!(
            branch(&scans.scan_with("/r", change, || summary("x"))),
            "after the change"
        );
        assert_eq!(scans.runs(), 2);
    }

    #[test]
    fn a_panicking_scan_releases_its_waiters() {
        let scans = Arc::new(StatusScans::default());
        let floor = Instant::now();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let owner = {
            let scans = scans.clone();
            std::thread::spawn(move || {
                scans.scan_with("/r", floor, move || {
                    started_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    panic!("scan blew up")
                })
            })
        };
        started_rx.recv().unwrap();
        let joiner = {
            let scans = scans.clone();
            std::thread::spawn(move || scans.scan_with("/r", floor, || summary("own")))
        };
        std::thread::sleep(Duration::from_millis(20));
        release_tx.send(()).unwrap();
        assert!(owner.join().is_err());
        let joined = joiner.join().unwrap();
        assert!(
            joined.as_ref().is_err(),
            "the waiter got an error, not a hang"
        );
    }
}
