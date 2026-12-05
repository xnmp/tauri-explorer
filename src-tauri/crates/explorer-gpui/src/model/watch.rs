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

pub trait DirWatcher {
    /// Watches `dir` non-recursively. `None` when the platform refuses.
    fn watch(&self, dir: &Path) -> Option<(WatchGuard, Changes)>;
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
}

impl DirWatcher for ManualWatcher {
    fn watch(&self, dir: &Path) -> Option<(WatchGuard, Changes)> {
        let (tx, rx) = unbounded();
        self.watches.borrow_mut().push((dir.to_path_buf(), tx));
        Some((WatchGuard(Box::new(())), rx))
    }
}

#[cfg(test)]
mod tests {
    use super::{DirWatcher, ManualWatcher, NotifyWatcher};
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
