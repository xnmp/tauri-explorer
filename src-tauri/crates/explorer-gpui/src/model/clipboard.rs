//! The OS file clipboard: `explorer-platform`'s process-wide worker, the one
//! the WebView uses (`clipboard_publish`, `clipboard_snapshot`,
//! `clipboard_claim_cut`, ...). It mirrors Copy and Cut to the system
//! clipboard (Wayland data-control or `wl-copy`, X11, macOS, Windows), so
//! files move to and from other programs, and it owns ordering and Cut
//! identity across every window (#835, #865, #871).
//!
//! [`OsClipboard`] is the seam. The app installs [`Platform`] at startup;
//! everything else (headless tests included) gets [`Memory`], an in-process
//! stand-in, so no test can touch the user's clipboard.

use std::future::Future;
use std::pin::Pin;
#[cfg(any(test, feature = "test-support"))]
use std::sync::{Arc, Mutex};

use crate::domain::clipboard::{Op, Snapshot};
use crate::domain::paths;
#[cfg(any(test, feature = "test-support"))]
use crate::model::LockExt;

pub type ClipFuture<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// The file clipboard's operations (the WebView's `os-clipboard.ts`).
pub trait OsClipboard {
    /// Publishes `paths` (wire) as a Copy or Cut. A Cut fails unless the
    /// worker proves it owns the OS clipboard.
    fn publish(&self, paths: Vec<String>, op: Op) -> ClipFuture<Snapshot>;
    /// Observes the clipboard, adopting another program's change.
    fn snapshot(&self) -> ClipFuture<Snapshot>;
    /// [`Self::snapshot`] for a look nobody asked for: `None` where reading
    /// would show (a permission prompt, a moved focus).
    fn observe(&self) -> ClipFuture<Option<Snapshot>>;
    /// Consumes the app's selection at `revision` (a finished Cut).
    fn compare_and_clear(&self, revision: u64) -> ClipFuture<bool>;
    /// Leases the Cut at `revision` to this paste; false if another has it.
    fn claim_cut(&self, revision: u64) -> ClipFuture<bool>;
    /// Returns an unfinished paste's Cut.
    fn release_cut(&self, revision: u64) -> ClipFuture<bool>;
    /// Follows a rename of one clipboard entry (`clipboard_rekey`).
    fn rekey(&self, revision: u64, old: String, new: String) -> ClipFuture<Option<Snapshot>>;
    /// Whether the clipboard holds an image.
    fn has_image(&self) -> ClipFuture<bool>;
    /// Saves the clipboard image into `dir` (wire); returns its path.
    fn paste_image(&self, dir: String) -> ClipFuture<String>;
}

/// The worker's entry for one path: what the WebView's `FileEntry` carries
/// that the worker reads (`path`), plus the name.
fn entry(path: &str) -> serde_json::Value {
    serde_json::json!({ "path": path, "name": paths::basename(path) })
}

fn from_platform(snapshot: explorer_platform::clipboard::FileClipboardSnapshot) -> Snapshot {
    let entries = snapshot.entries().map(|entries| {
        entries
            .iter()
            .filter_map(|e| e.get("path")?.as_str().map(str::to_string))
            .collect()
    });
    let operation = snapshot.operation().map(|op| match op {
        explorer_platform::clipboard::ClipboardOperation::Copy => Op::Copy,
        explorer_platform::clipboard::ClipboardOperation::Cut => Op::Cut,
    });
    Snapshot {
        revision: snapshot.revision(),
        entries,
        paths: snapshot.paths().to_vec(),
        operation,
        mirror_error: snapshot.mirror_error().map(str::to_string),
    }
}

/// The platform worker, run on the platform runtime.
pub struct Platform;

fn run<T: Send + 'static, E: std::fmt::Display + Send + 'static>(
    work: impl Future<Output = Result<T, E>> + Send + 'static,
) -> ClipFuture<T> {
    let job = crate::model::platform::spawn(work);
    Box::pin(async move { job.await.map_err(|e| e.to_string()) })
}

impl OsClipboard for Platform {
    fn publish(&self, paths: Vec<String>, op: Op) -> ClipFuture<Snapshot> {
        use explorer_platform::clipboard::clipboard_publish;
        let entries = paths.iter().map(|p| entry(p)).collect();
        // Every window of this process shares one state, so the worker's
        // "clipboard changed" notification has nobody else to tell.
        let job = run(clipboard_publish(entries, op.as_str().into(), |_| {}));
        Box::pin(async move { Ok(from_platform(job.await?)) })
    }

    fn snapshot(&self) -> ClipFuture<Snapshot> {
        let job = run(explorer_platform::clipboard::clipboard_snapshot());
        Box::pin(async move { Ok(from_platform(job.await?)) })
    }

    fn observe(&self) -> ClipFuture<Option<Snapshot>> {
        let silent = crate::model::platform::spawn(async {
            Ok::<_, String>(explorer_platform::clipboard::clipboard_reads_silently().await)
        });
        Box::pin(async move {
            if !silent.await? {
                return Ok(None);
            }
            Platform.snapshot().await.map(Some)
        })
    }

    fn compare_and_clear(&self, revision: u64) -> ClipFuture<bool> {
        run(explorer_platform::clipboard::clipboard_compare_and_clear(
            revision,
        ))
    }

    fn claim_cut(&self, revision: u64) -> ClipFuture<bool> {
        run(explorer_platform::clipboard::clipboard_claim_cut(revision))
    }

    fn release_cut(&self, revision: u64) -> ClipFuture<bool> {
        run(explorer_platform::clipboard::clipboard_release_cut(
            revision,
        ))
    }

    fn rekey(&self, revision: u64, old: String, new: String) -> ClipFuture<Option<Snapshot>> {
        let job = run(explorer_platform::clipboard::clipboard_rekey(
            revision,
            old,
            entry(&new),
        ));
        Box::pin(async move { Ok(job.await?.map(from_platform)) })
    }

    fn has_image(&self) -> ClipFuture<bool> {
        if crate::model::parity_hold::active() {
            return ready(Ok(true));
        }
        run(explorer_platform::clipboard::clipboard_has_image())
    }

    fn paste_image(&self, dir: String) -> ClipFuture<String> {
        if crate::model::parity_hold::active() {
            return Box::pin(std::future::pending());
        }
        run(explorer_platform::clipboard::clipboard_paste_image(dir))
    }
}

#[cfg(any(test, feature = "test-support"))]
mod memory {
    use super::*;

    /// An in-process clipboard with the worker's revision and Cut-lease rules
    /// (`coordinator.rs`), for tests and as the default. Tests act as "another
    /// program" through [`Memory::replace_externally`] and friends.
    #[derive(Clone, Default)]
    pub struct Memory {
        state: Arc<Mutex<MemoryState>>,
        /// Serializes overlapping `publish` calls in FIFO queue order, matching
        /// `explorer-platform`'s clipboard worker (#835).
        publish_queue: Arc<futures::lock::Mutex<()>>,
    }

    type PublishGate = (
        futures::channel::oneshot::Sender<()>,
        futures::channel::oneshot::Receiver<()>,
    );

    #[derive(Default)]
    struct MemoryState {
        revision: u64,
        selection: Option<(Vec<String>, Op)>,
        paths: Vec<String>,
        leased: Option<u64>,
        unreadable: bool,
        refuse_cut: Option<String>,
        claim_error: Option<String>,
        image: Option<Vec<u8>>,
        image_probe_error: Option<String>,
        image_paste_error: Option<String>,
        image_gate: Option<futures::channel::oneshot::Receiver<()>>,
        publish_gates: std::collections::HashMap<String, PublishGate>,
    }

    impl MemoryState {
        fn current(&self) -> Snapshot {
            Snapshot {
                revision: self.revision,
                entries: self.selection.as_ref().map(|(p, _)| p.clone()),
                paths: self.paths.clone(),
                operation: self.selection.as_ref().map(|(_, op)| *op),
                mirror_error: None,
            }
        }
    }

    impl Memory {
        fn with<R>(&self, f: impl FnOnce(&mut MemoryState) -> R) -> R {
            f(&mut self.state.lock_or_recover())
        }

        /// Another program put `paths` (wire) on the clipboard.
        pub fn replace_externally(&self, paths: Vec<String>) {
            self.with(|s| {
                s.revision += 1;
                s.selection = None;
                s.paths = paths;
            });
        }

        /// The OS file list, as another program would read it.
        pub fn os_paths(&self) -> Vec<String> {
            self.with(|s| s.paths.clone())
        }

        /// Reads fail (no clipboard tool, no session).
        pub fn set_unreadable(&self, unreadable: bool) {
            self.with(|s| s.unreadable = unreadable);
        }

        /// Cut is refused, as on a backend that cannot prove ownership.
        pub fn refuse_cut(&self, reason: Option<&str>) {
            self.with(|s| s.refuse_cut = reason.map(str::to_string));
        }

        /// Claiming a Cut fails (the worker is gone).
        pub fn fail_claims(&self, error: Option<&str>) {
            self.with(|s| s.claim_error = error.map(str::to_string));
        }

        /// Another program copied a PNG image.
        pub fn set_image(&self, png: Option<Vec<u8>>) {
            self.with(|s| s.image = png);
        }

        /// Asking whether the clipboard holds an image fails.
        pub fn fail_image_probe(&self, error: Option<&str>) {
            self.with(|s| s.image_probe_error = error.map(str::to_string));
        }

        /// Saving the clipboard image fails.
        pub fn fail_image_paste(&self, error: Option<&str>) {
            self.with(|s| s.image_paste_error = error.map(str::to_string));
        }

        /// The next image probe or paste waits until the returned sender fires
        /// (or is dropped), as a slow clipboard read would.
        pub fn hold_image_paste(&self) -> futures::channel::oneshot::Sender<()> {
            let (tx, rx) = futures::channel::oneshot::channel();
            self.with(|s| s.image_gate = Some(rx));
            tx
        }

        /// Holds the next `publish` whose first path equals `path` (wire) after it
        /// enters the FIFO publish queue and before it writes to the clipboard.
        /// The returned receiver fires when the publish reaches the head of the
        /// queue; send on (or drop) the sender to let it complete.
        pub fn hold_publish(
            &self,
            path: &str,
        ) -> (
            futures::channel::oneshot::Receiver<()>,
            futures::channel::oneshot::Sender<()>,
        ) {
            let (started_tx, started_rx) = futures::channel::oneshot::channel();
            let (release_tx, release_rx) = futures::channel::oneshot::channel();
            self.with(|s| {
                s.publish_gates
                    .insert(path.to_string(), (started_tx, release_rx));
            });
            (started_rx, release_tx)
        }
    }

    impl OsClipboard for Memory {
        fn publish(&self, paths: Vec<String>, op: Op) -> ClipFuture<Snapshot> {
            let this = self.clone();
            Box::pin(async move {
                let _turn = this.publish_queue.lock().await;
                let gate = paths
                    .first()
                    .and_then(|first| this.with(|s| s.publish_gates.remove(first)));
                if let Some((started_tx, release_rx)) = gate {
                    let _ = started_tx.send(());
                    let _ = release_rx.await;
                }
                this.with(|s| {
                    if paths.is_empty() {
                        return Err("No paths to copy".into());
                    }
                    if let (Op::Cut, Some(reason)) = (op, &s.refuse_cut) {
                        return Err(reason.clone());
                    }
                    s.revision += 1;
                    s.paths = paths.clone();
                    s.selection = Some((paths, op));
                    Ok(s.current())
                })
            })
        }

        fn snapshot(&self) -> ClipFuture<Snapshot> {
            ready(self.with(|s| {
                if s.unreadable {
                    return Err("wl-paste is not installed".into());
                }
                Ok(s.current())
            }))
        }

        fn observe(&self) -> ClipFuture<Option<Snapshot>> {
            let read = self.snapshot();
            Box::pin(async move { read.await.map(Some) })
        }

        fn compare_and_clear(&self, revision: u64) -> ClipFuture<bool> {
            ready(Ok(self.with(|s| {
                if s.revision != revision || s.selection.is_none() {
                    return false;
                }
                s.revision += 1;
                s.selection = None;
                true
            })))
        }

        fn claim_cut(&self, revision: u64) -> ClipFuture<bool> {
            ready(self.with(|s| {
                if let Some(error) = &s.claim_error {
                    return Err(error.clone());
                }
                let is_cut = matches!(s.selection, Some((_, Op::Cut)));
                if !is_cut || s.revision != revision || s.leased == Some(revision) {
                    return Ok(false);
                }
                s.leased = Some(revision);
                Ok(true)
            }))
        }

        fn release_cut(&self, revision: u64) -> ClipFuture<bool> {
            ready(Ok(self.with(|s| {
                if s.revision != revision || s.leased != Some(revision) {
                    return false;
                }
                s.leased = None;
                true
            })))
        }

        fn rekey(&self, revision: u64, old: String, new: String) -> ClipFuture<Option<Snapshot>> {
            ready(Ok(self.with(|s| {
                if s.revision != revision {
                    return None;
                }
                let (entries, _) = s.selection.as_mut()?;
                let at = entries.iter().position(|p| *p == old)?;
                entries[at] = new.clone();
                let at = s.paths.iter().position(|p| *p == old)?;
                s.paths[at] = new;
                s.revision += 1;
                Some(s.current())
            })))
        }

        fn has_image(&self) -> ClipFuture<bool> {
            let gate = self.with(|s| s.image_gate.take());
            let state = self.clone();
            Box::pin(async move {
                if let Some(gate) = gate {
                    gate.await.ok();
                }
                state.with(|s| match &s.image_probe_error {
                    Some(e) => Err(e.clone()),
                    None => Ok(s.image.is_some()),
                })
            })
        }

        fn paste_image(&self, dir: String) -> ClipFuture<String> {
            let gate = self.with(|s| s.image_gate.take());
            let state = self.clone();
            Box::pin(async move {
                if let Some(gate) = gate {
                    gate.await.ok();
                }
                let (image, error) = state.with(|s| (s.image.clone(), s.image_paste_error.clone()));
                if let Some(e) = error {
                    return Err(e);
                }
                match image {
                    None => Err("No image data in clipboard".into()),
                    Some(bytes) => {
                        let path = crate::domain::wire::native(&dir).join("img-clipboard.png");
                        std::fs::write(&path, bytes)
                            .map(|()| crate::domain::wire::to_wire(&path))
                            .map_err(|e| format!("Failed to write image: {e}"))
                    }
                }
            })
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use memory::Memory;

fn ready<T: Send + 'static>(value: Result<T, String>) -> ClipFuture<T> {
    Box::pin(std::future::ready(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;

    /// The double keeps the worker's lease rules: one paste per Cut, and a
    /// released Cut can be claimed again.
    #[test]
    fn memory_leases_a_cut_to_one_paste() {
        let m = Memory::default();
        let s = block_on(m.publish(vec!["/a".into()], Op::Cut)).unwrap();
        assert!(block_on(m.claim_cut(s.revision)).unwrap());
        assert!(!block_on(m.claim_cut(s.revision)).unwrap(), "held");
        assert!(block_on(m.release_cut(s.revision)).unwrap());
        assert!(block_on(m.claim_cut(s.revision)).unwrap(), "returned");
        assert!(block_on(m.compare_and_clear(s.revision)).unwrap());
        let after = block_on(m.snapshot()).unwrap();
        assert_eq!((after.entries, after.paths), (None, vec!["/a".to_string()]));
        assert!(!block_on(m.claim_cut(after.revision)).unwrap(), "consumed");
    }
}
