//! Content search's stream: `explorer-platform`'s ripgrep search, the one
//! the WebView uses (`start_content_search`). As with Quick Open
//! (`model::quick_open`), each search owns its channel, so events can never
//! cross searches (#1581), and dropping the [`Stream`] or the pending
//! [`start`] cancels the backend search (#1579's late-cancel race cannot
//! arise: nothing is shared between runs).

use std::future::Future;

use explorer_platform::content_search::{self, ContentSearchEvent};
use futures::channel::mpsc;

use crate::domain::content_search::{FileResult, Match, MAX_RESULTS};

/// The options the dialog toggles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    pub case_sensitive: bool,
    pub regex: bool,
}

/// One streamed batch of new files and the running totals.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    pub files: Vec<FileResult>,
    pub done: bool,
    pub files_searched: usize,
    pub total_matches: usize,
    /// A failure mid-run (`error`), reported with `done`.
    pub error: Option<String>,
}

/// A running search. Dropping it cancels the backend search.
pub struct Stream {
    pub events: mpsc::UnboundedReceiver<Batch>,
    search: SearchGuard,
}

impl Stream {
    pub fn search_id(&self) -> u64 {
        self.search.0
    }
}

struct SearchGuard(u64);

impl Drop for SearchGuard {
    fn drop(&mut self) {
        cancel(self.0);
    }
}

fn cancel(search_id: u64) {
    let _ = futures::executor::block_on(content_search::cancel_content_search(search_id));
}

fn batch(event: ContentSearchEvent) -> Batch {
    Batch {
        files: event
            .results
            .into_iter()
            .map(|r| FileResult {
                path: r.path,
                relative_path: r.relative_path,
                matches: r
                    .matches
                    .into_iter()
                    .map(|m| Match {
                        line_number: m.line_number,
                        column: m.column,
                        line_content: m.line_content,
                        match_start: m.match_start,
                        match_end: m.match_end,
                    })
                    .collect(),
            })
            .collect(),
        done: event.done,
        files_searched: event.files_searched,
        total_matches: event.total_matches,
        error: event.error,
    }
}

/// Starts a search for `query` under `root` (a wire path). Fails for an
/// empty query, an invalid regex, or a root that is missing or not a folder.
pub fn start(
    query: String,
    root: String,
    options: Options,
) -> impl Future<Output = Result<Stream, String>> {
    let (tx, events) = mpsc::unbounded();
    let started = crate::model::platform::spawn(async move {
        content_search::start_content_search(
            query,
            root,
            options.case_sensitive,
            options.regex,
            MAX_RESULTS,
            move |event: ContentSearchEvent| {
                let id = event.search_id;
                // Nobody listens any more: stop searching.
                if tx.unbounded_send(batch(event)).is_err() {
                    cancel(id);
                }
            },
        )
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

    fn run(query: &str, root: &str, options: Options) -> Result<Vec<Batch>, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let (query, root) = (query.to_string(), root.to_string());
        std::thread::spawn(move || {
            futures::executor::block_on(async move {
                let mut stream = match start(query, root, options).await {
                    Ok(stream) => stream,
                    Err(e) => return tx.send(Err(e)).unwrap(),
                };
                let mut batches = Vec::new();
                while let Some(batch) = stream.events.next().await {
                    let done = batch.done;
                    batches.push(batch);
                    if done {
                        break;
                    }
                }
                tx.send(Ok(batches)).unwrap();
            })
        });
        rx.recv_timeout(Duration::from_secs(10))
            .expect("search finished")
    }

    fn fixture() -> (tempfile::TempDir, String) {
        let d = tempfile::tempdir().unwrap();
        let root = crate::domain::wire::canonicalize(d.path()).unwrap();
        fs::create_dir(root.join("project")).unwrap();
        fs::write(
            root.join("project/index.ts"),
            "export const greet = () => 1;\n",
        )
        .unwrap();
        fs::write(root.join("project/main.py"), "def greet():\n    return 1\n").unwrap();
        fs::write(root.join("project/Upper.txt"), "GREET loudly\n").unwrap();
        (d, crate::domain::wire::to_wire(&root))
    }

    fn files(batches: &[Batch]) -> Vec<String> {
        let mut out: Vec<String> = batches
            .iter()
            // The platform reports native separators; compare in one spelling.
            .flat_map(|b| b.files.iter().map(|f| f.relative_path.replace('\\', "/")))
            .collect();
        out.sort();
        out
    }

    #[test]
    fn finds_matches_with_case_and_regex_options() {
        let (_d, root) = fixture();
        let found = run("greet", &root, Options::default()).unwrap();
        assert_eq!(
            files(&found),
            ["project/Upper.txt", "project/index.ts", "project/main.py"]
        );
        let last = found.last().unwrap();
        assert!(last.done && last.error.is_none());
        assert_eq!(last.total_matches, 3);
        let cased = run(
            "greet",
            &root,
            Options {
                case_sensitive: true,
                regex: false,
            },
        )
        .unwrap();
        assert_eq!(files(&cased), ["project/index.ts", "project/main.py"]);
        let regex = run(
            "def \\w+",
            &root,
            Options {
                case_sensitive: false,
                regex: true,
            },
        )
        .unwrap();
        assert_eq!(files(&regex), ["project/main.py"]);
        let m = &regex
            .iter()
            .flat_map(|b| b.files.clone())
            .next()
            .unwrap()
            .matches[0];
        assert_eq!(&m.line_content[m.match_start..m.match_end], "def greet");
    }

    #[test]
    fn an_invalid_regex_or_root_fails_to_start() {
        let (_d, root) = fixture();
        let err = run(
            "(",
            &root,
            Options {
                case_sensitive: false,
                regex: true,
            },
        )
        .unwrap_err();
        assert!(err.contains("Invalid search pattern"), "{err}");
        assert!(run("x", "/definitely/missing", Options::default()).is_err());
        assert!(run("", &root, Options::default()).is_err());
    }
}
