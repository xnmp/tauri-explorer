//! The open history's state and persistence (`state/open-history.svelte.ts`,
//! #1525). One per process (every window shares `AppState`), so the
//! WebView's cross-window publication has no counterpart; the saved
//! document is still merged with what the WebView shell saved meanwhile.
//!
//! - Loads lazily (the first Date opened read or the first record), never
//!   at startup; a missing or corrupt document is an empty history.
//! - Saves are coalesced. A save re-reads the stored document, merges this
//!   process's view and replays the changes made since its last save, so a
//!   concurrent writer neither loses its opens nor resurrects deletions.
//! - The document is `explorer_platform::open_history`'s
//!   (`<data>/tauri-explorer/open-history.json`); [`Persistence`] is the seam.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use crate::domain::open_history::{self as domain, History, Op, CAPACITY};
use crate::model::LockExt;

/// Changes kept for replay; older ones are on disk in practice.
const MAX_UNSAVED: usize = 1_000;

pub type Reply<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// Reads and replaces the stored document.
#[derive(Clone)]
pub struct Persistence {
    pub read: Arc<dyn Fn() -> Reply<String> + Send + Sync>,
    pub write: Arc<dyn Fn(String) -> Reply<()> + Send + Sync>,
}

impl Persistence {
    /// The shared document both shells use, on the platform runtime.
    pub fn platform() -> Self {
        use explorer_platform::open_history::{read_open_history, write_open_history};
        Self {
            read: Arc::new(|| {
                Box::pin(async {
                    crate::model::platform::spawn(read_open_history())
                        .await
                        .map_err(|e| e.to_string())
                })
            }),
            write: Arc::new(|data| {
                Box::pin(async move {
                    crate::model::platform::spawn(write_open_history(data))
                        .await
                        .map_err(|e| e.to_string())
                })
            }),
        }
    }

    /// An in-memory document (tests, and states without a config folder),
    /// returned with its handle.
    pub fn memory() -> (Self, Arc<Mutex<String>>) {
        let doc = Arc::new(Mutex::new(String::new()));
        let (r, w) = (doc.clone(), doc.clone());
        (
            Self {
                read: Arc::new(move || {
                    let text = r.lock_or_recover().clone();
                    Box::pin(async move { Ok(text) })
                }),
                write: Arc::new(move |data| {
                    *w.lock_or_recover() = data;
                    Box::pin(async { Ok(()) })
                }),
            },
            doc,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Load {
    #[default]
    NotStarted,
    Loading,
    Loaded,
}

#[derive(Debug, Default)]
pub struct OpenHistory {
    history: History,
    load: Load,
    /// Changes since the last save, replayed over the stored document.
    unsaved: Vec<Op>,
    /// This process has changes not written yet.
    dirty: bool,
    saving: bool,
    /// A coalesced save is waiting for its delay.
    scheduled: bool,
}

impl OpenHistory {
    /// Starts loading once: true when the caller must read the document and
    /// hand it to [`Self::loaded`].
    pub fn begin_load(&mut self) -> bool {
        if self.load != Load::NotStarted {
            return false;
        }
        self.load = Load::Loading;
        true
    }

    /// The stored document arrived (`""` when unreadable). Changes made
    /// before it did win over it.
    pub fn loaded(&mut self, stored: &str) {
        let stored = domain::parse(stored, CAPACITY);
        let merged = domain::merge(&stored, &self.history, CAPACITY);
        self.history = domain::replay(merged, &self.unsaved, CAPACITY);
        self.load = Load::Loaded;
    }

    pub fn is_loaded(&self) -> bool {
        self.load == Load::Loaded
    }

    pub fn last_opened(&self, path: &str) -> Option<i64> {
        domain::last_opened(&self.history, path)
    }

    /// Applies a change; true when a save should be scheduled.
    pub fn change(&mut self, op: Op) -> bool {
        domain::apply(&mut self.history, &op, CAPACITY);
        self.unsaved.push(op);
        let excess = self.unsaved.len().saturating_sub(MAX_UNSAVED);
        self.unsaved.drain(..excess);
        self.dirty = true;
        true
    }

    /// Asks for a save after the coalescing delay: true when the caller
    /// must start that delay (none is waiting yet).
    pub fn schedule(&mut self) -> bool {
        !std::mem::replace(&mut self.scheduled, true)
    }

    /// The delay ran out.
    pub fn delay_elapsed(&mut self) {
        self.scheduled = false;
    }

    /// Starts a save when one is due and none runs: the changes it replays.
    pub fn begin_save(&mut self) -> Option<Vec<Op>> {
        if !self.dirty || self.saving || !self.is_loaded() {
            return None;
        }
        self.saving = true;
        self.dirty = false;
        Some(std::mem::take(&mut self.unsaved))
    }

    /// The document to write: the stored one, merged with this view, with
    /// `replay` on top.
    pub fn document(&self, stored: &str, replay: &[Op]) -> History {
        let stored = domain::parse(stored, CAPACITY);
        domain::replay(
            domain::merge(&stored, &self.history, CAPACITY),
            replay,
            CAPACITY,
        )
    }

    /// The save of `written` (built from `replay`) finished. On success the
    /// history adopts what others saved meanwhile; on failure the changes
    /// are kept for the next save. True when another save is due.
    pub fn saved(&mut self, written: History, replay: Vec<Op>, ok: bool) -> bool {
        self.saving = false;
        if ok {
            let merged = domain::merge(&written, &self.history, CAPACITY);
            self.history = domain::replay(merged, &self.unsaved, CAPACITY);
        } else {
            let mut kept = replay;
            kept.append(&mut self.unsaved);
            let excess = kept.len().saturating_sub(MAX_UNSAVED);
            kept.drain(..excess);
            self.unsaved = kept;
            self.dirty = true;
            return false;
        }
        self.dirty
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(path: &str, at: i64) -> Op {
        Op::Open {
            path: path.into(),
            at,
        }
    }

    /// An open made before the stored document loaded survives the load.
    #[test]
    fn opens_before_the_load_win_over_the_stored_copy() {
        let mut h = OpenHistory::default();
        assert!(h.begin_load());
        assert!(!h.begin_load(), "once");
        h.change(open("/a", 50));
        h.loaded(r#"{"version":1,"entries":{"/a":10,"/b":20}}"#);
        assert_eq!(h.last_opened("/a"), Some(50));
        assert_eq!(h.last_opened("/b"), Some(20));
    }

    /// A save keeps what another writer saved meanwhile, and does not bring
    /// back what this process forgot.
    #[test]
    fn a_save_merges_the_stored_document_and_replays_its_changes() {
        let mut h = OpenHistory::default();
        h.begin_load();
        h.loaded(r#"{"version":1,"entries":{"/gone":5}}"#);
        h.change(open("/mine", 30));
        h.change(Op::Forget {
            paths: vec!["/gone".into()],
        });
        let replay = h.begin_save().expect("due");
        assert!(h.begin_save().is_none(), "one save at a time");
        let stored = r#"{"version":1,"entries":{"/gone":5,"/theirs":40}}"#;
        let doc = h.document(stored, &replay);
        assert_eq!(
            doc,
            History::from([("/mine".into(), 30), ("/theirs".into(), 40)])
        );
        assert!(!h.saved(doc, replay, true));
        assert_eq!(h.last_opened("/theirs"), Some(40), "adopted");
        assert_eq!(h.last_opened("/gone"), None);
    }

    #[test]
    fn a_failed_save_keeps_its_changes_for_the_next() {
        let mut h = OpenHistory::default();
        h.begin_load();
        h.loaded("");
        h.change(open("/a", 1));
        let replay = h.begin_save().unwrap();
        let doc = h.document("", &replay);
        h.change(open("/b", 2));
        assert!(!h.saved(doc, replay, false));
        let again = h.begin_save().expect("still due");
        assert_eq!(again, vec![open("/a", 1), open("/b", 2)]);
    }
}
