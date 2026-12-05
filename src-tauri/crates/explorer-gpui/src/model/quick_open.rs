//! Quick Open's recursive search: `explorer-platform`'s streaming search, the
//! one the WebView uses (`start_streaming_search`), so the walk, its skip
//! rules, the deferred build-output pass and the backend score are shared.
//! Ranking on top of it is `domain::quick_open`.
//!
//! Each search gets its own channel, so a stream can only ever carry its own
//! search's events: the WebView's id correlation (#1581) holds by
//! construction. Dropping the [`Stream`], or the future [`start`] returns at
//! any point, cancels the backend walk (#600, #615): the cancellation guard
//! is created on the platform runtime together with the search, so a start
//! that resolves after its caller left still cancels the orphan.
//!
//! The shell has no recursive watcher, so it passes `Unwatched` coverage:
//! every search walks fresh and none publishes a cached listing. The
//! WebView's cached listing needs the Tauri app's `files::fs_watcher`
//! coverage (#651, #1007), which is not shared yet.

use std::future::Future;

use explorer_platform::search::{self, SearchResultsEvent, SearchResultsSink, Unwatched};
use futures::channel::mpsc;

use crate::domain::quick_open::{BackendHit, RESULT_LIMIT};

static COVERAGE: Unwatched = Unwatched;

/// One published snapshot: the backend's current top hits.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    pub results: Vec<BackendHit>,
    /// The final snapshot (`done`); later ones never arrive.
    pub done: bool,
    pub total_scanned: usize,
}

/// A running search. Dropping it cancels the walk.
pub struct Stream {
    pub events: mpsc::UnboundedReceiver<Batch>,
    search: SearchGuard,
}

impl Stream {
    /// The backend search id (for tests and diagnostics).
    pub fn search_id(&self) -> u64 {
        self.search.0
    }
}

/// Cancels its backend search when dropped.
struct SearchGuard(u64);

impl Drop for SearchGuard {
    fn drop(&mut self) {
        cancel(self.0);
    }
}

fn cancel(search_id: u64) {
    // A registry flag: the future is ready at once, on any thread.
    let _ = futures::executor::block_on(search::cancel_search(search_id));
}

struct ChannelSink(mpsc::UnboundedSender<Batch>);

impl SearchResultsSink for ChannelSink {
    fn publish(&self, event: SearchResultsEvent) {
        let id = event.search_id;
        let batch = Batch {
            results: event
                .results
                .into_iter()
                .map(|r| BackendHit {
                    is_dir: r.kind == "directory",
                    path: r.path,
                    name: r.name,
                    score: r.score,
                })
                .collect(),
            done: event.done,
            total_scanned: event.total_scanned,
        };
        // Nobody listens any more: stop the walk at its next entry.
        if self.0.unbounded_send(batch).is_err() {
            cancel(id);
        }
    }
}

/// Starts a streaming search for `query` under `root` (a wire path), capped
/// at [`RESULT_LIMIT`] rows. Fails for a missing root or one that is not a
/// folder (the Recycle Bin's `trash://`).
pub fn start(query: String, root: String) -> impl Future<Output = Result<Stream, String>> {
    let (tx, events) = mpsc::unbounded();
    let started = crate::model::platform::spawn(async move {
        search::start_streaming_search(ChannelSink(tx), &COVERAGE, query, root, RESULT_LIMIT, None)
            .await
            .map(SearchGuard)
            .map_err(|e| e.to_string())
    });
    async move {
        let search = started.await?;
        Ok(Stream { events, search })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt as _;
    use std::fs;
    use std::time::Duration;

    fn tree() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        for dir in [
            "src/components",
            ".git/objects",
            "node_modules/react",
            "docs",
        ] {
            fs::create_dir_all(p.join(dir)).unwrap();
        }
        for f in [
            "src/main.rs",
            "src/components/button.rs",
            ".git/objects/main.rs",
            "node_modules/react/main.js",
            "README.md",
            ".hidden_main.rs",
        ] {
            fs::write(p.join(f), b"").unwrap();
        }
        d
    }

    fn root(d: &tempfile::TempDir) -> String {
        crate::domain::wire::to_wire(&fs::canonicalize(d.path()).unwrap())
    }

    /// Runs a search to its final snapshot, within 10 s.
    fn final_batch(query: &str, root: &str) -> Batch {
        let (tx, rx) = std::sync::mpsc::channel();
        let (query, root) = (query.to_string(), root.to_string());
        std::thread::spawn(move || {
            futures::executor::block_on(async move {
                let mut stream = start(query, root).await.expect("started");
                while let Some(batch) = stream.events.next().await {
                    if batch.done {
                        tx.send(batch).ok();
                        return;
                    }
                }
            })
        });
        rx.recv_timeout(Duration::from_secs(10))
            .expect("a final batch")
    }

    fn relative(batch: &Batch, root: &str) -> Vec<String> {
        batch
            .results
            .iter()
            .map(|h| h.path.strip_prefix(root).unwrap().to_string())
            .collect()
    }

    #[test]
    fn the_shared_walk_skips_hidden_and_vcs_and_ranks_build_output_last() {
        let d = tree();
        let root = root(&d);
        let batch = final_batch("main", &root);
        let found = relative(&batch, &root);
        assert!(found.contains(&"/src/main.rs".to_string()), "{found:?}");
        assert!(!found
            .iter()
            .any(|n| n.contains(".git") || n.contains(".hidden")));
        let deferred = found.iter().position(|n| n.contains("node_modules"));
        let primary = found.iter().position(|n| n == "/src/main.rs");
        assert!(deferred.is_some() && primary < deferred, "{found:?}");
        assert!(batch.total_scanned > 0);
    }

    #[test]
    fn a_missing_or_virtual_root_fails_to_start() {
        let err = |root: &str| futures::executor::block_on(start("x".into(), root.into())).err();
        assert!(err("/definitely/missing/root").is_some());
        assert!(err("trash://").is_some());
    }

    /// Dropping the stream mid-walk cancels the backend search: its worker
    /// suppresses the completion instead of publishing it (#600).
    #[test]
    fn dropping_the_stream_cancels_the_walk() {
        let d = tree();
        let root = root(&d);
        let gate = search::install_stream_gate_for_test(&crate::domain::wire::native(&root));
        let stream = futures::executor::block_on(start("main".into(), root)).unwrap();
        let id = stream.search_id();
        gate.started.wait();
        drop(stream);
        gate.release.wait();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let phases: Vec<_> = search::stream_trace::phases(id)
                .iter()
                .map(|p| p.name)
                .collect();
            if phases.contains(&"completion-suppressed") {
                assert!(!phases.contains(&"completion-published"), "{phases:?}");
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "never settled: {phases:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
