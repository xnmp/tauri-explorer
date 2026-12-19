//! Recent files and folder frecency on the shared SQLite history (PICK2-R2):
//! the WebView's `state/shared-history.ts`, `api/history.ts`,
//! `recent-files.svelte.ts` and `frecency.svelte.ts` for this shell.
//!
//! Both shells keep one database, `explorer_platform::shared_history`
//! (`<data>/tauri-explorer/history.sqlite`, #2043), so an open, a downvote, a
//! prune or "Clear Recent Files" in one reaches the other.
//!
//! - Every change applies to this process's view at once ([`apply`], the
//!   store's own methods) and goes to the database as the WebView's
//!   mutation, keyed by `directoryKey` ([`key`]), with the WebView's names,
//!   kinds and millisecond timestamps.
//! - Changes reach the database in order, one at a time, off the UI thread
//!   ([`Link`], the WebView's per-renderer FIFO); each returns the database's
//!   snapshot, which replaces the view once no later change is waiting.
//! - A database that cannot be opened, is locked past its timeout or does
//!   not parse leaves the view as it is: the session goes on in memory.
//!
//! The palette's command history (PICK2-R1, #2178) is the same database's
//! `command_history` table ([`CommandAccess`]): each command run is recorded
//! there, the runs made while a flush is out going together in the next one,
//! and the list replaces `Store::command_frecency` as the folder lists do.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use explorer_platform::shared_history::model::{
    Collection, Mutation, ObservedEntry, RecentEntry as SharedRecent, Snapshot,
};

use crate::domain::frecency::CommandUse;
use crate::domain::paths;
use crate::model::store::{FrecencyEntry, RecentEntry, Store};

/// One blocking read-modify-write of the shared history: the mutation, if
/// any, applies, and the snapshot after it comes back.
pub type Access = Arc<dyn Fn(Option<Mutation>) -> Result<Snapshot, String> + Send + Sync>;

/// The database both shells use (`shared_history::store::default_path`).
pub fn platform() -> Access {
    Arc::new(|mutation| explorer_platform::shared_history::store::access_default(None, mutation))
}

/// A database at `path` (tests: a temp file).
pub fn at(path: PathBuf) -> Access {
    Arc::new(move |mutation| {
        explorer_platform::shared_history::store::access(&path, None, mutation)
    })
}

/// The shared history's identity of a path: `directoryKey`.
pub fn key(path: &str) -> String {
    crate::domain::open_history::key(path)
}

/// The history as this shell holds it: recents newest first, and the
/// folder frecency.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lists {
    pub recent: Vec<RecentEntry>,
    pub frecency: Vec<FrecencyEntry>,
}

impl Lists {
    pub fn of(store: &Store) -> Self {
        Self {
            recent: store.recent.clone(),
            frecency: store.frecency.clone(),
        }
    }

    /// The view of a database snapshot.
    pub fn from_snapshot(snapshot: Snapshot) -> Self {
        Self {
            recent: snapshot
                .recent
                .into_iter()
                .map(|e| RecentEntry {
                    is_dir: e.kind == "directory",
                    path: e.path,
                    revision: e.revision,
                })
                .collect(),
            frecency: snapshot
                .frecency
                .into_iter()
                .map(|e| FrecencyEntry {
                    path: e.path,
                    accesses: e.accesses.into_iter().map(|t| t as i64).collect(),
                    dismissed: e.dismissed_from_recent,
                    revision: e.revision,
                })
                .collect(),
        }
    }

    /// Makes `store` show these lists; whether that changed anything.
    pub fn show_in(self, store: &mut Store) -> bool {
        let changed = store.recent != self.recent || store.frecency != self.frecency;
        store.recent = self.recent;
        store.frecency = self.frecency;
        changed
    }
}

fn kind(is_dir: bool) -> &'static str {
    if is_dir {
        "directory"
    } else {
        "file"
    }
}

/// A change to the history.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// Quick Open's recent list gains `path` (`recentFilesStore.add`).
    Visit { path: String, is_dir: bool },
    /// A file was worked on: its folder gains frecency (`recordFileAction`).
    FileAction { file: String },
    /// Soft-downvote (`frecencyStore.downvote`); `dismiss` also hides the
    /// sidebar Recent row until the next use (`dismissRecent`).
    Downvote { path: String, dismiss: bool },
    /// `path` leaves Quick Open's recent list (`recentFilesStore.remove`).
    RemoveRecent { path: String },
    /// "Clear Recent Files" (`recentFilesStore.clear`): the recent list
    /// only; folder frecency, and so the sidebar's Recent, stays.
    ClearRecent,
    /// These paths were found missing (`pruneNonExistent`) by a probe of
    /// the entries in `seen`, the view when the probe started. Only those
    /// entries go, by the revisions seen then: one recorded again since
    /// (here or by the other shell) stays.
    Prune { missing: Vec<String>, seen: Lists },
}

/// What opening `path` records: a folder is a recent visit; a file is
/// also worked on, so its folder gains frecency.
pub fn opened(path: &str, is_dir: bool) -> Vec<Op> {
    let visit = Op::Visit {
        path: path.to_string(),
        is_dir,
    };
    if is_dir {
        vec![visit]
    } else {
        vec![
            Op::FileAction {
                file: path.to_string(),
            },
            visit,
        ]
    }
}

/// Most keys a removal names (`Document::apply`'s limit).
const MAX_OBSERVED: usize = 200;

/// Applies `op` to the view in `store` and returns the mutations that make
/// the same change in the shared history (the WebView's `enqueueHistory`
/// calls for it).
pub fn apply(store: &mut Store, op: &Op, now_ms: i64) -> Vec<Mutation> {
    match op {
        Op::Visit { path, is_dir } => {
            store.add_recent(path, *is_dir);
            vec![Mutation::Recent {
                key: key(path),
                entry: SharedRecent {
                    name: paths::basename(path).to_string(),
                    path: path.clone(),
                    kind: kind(*is_dir).into(),
                    timestamp: now_ms.max(0) as f64,
                    revision: 0,
                },
            }]
        }
        Op::FileAction { file } => {
            let Some(mut dir) = paths::parent(file) else {
                return Vec::new();
            };
            // `parentDir` keeps a drive root's slash (`C:/`, not the
            // drive-relative `C:`), so both shells store one spelling.
            if dir.len() == 2 && dir.ends_with(':') {
                dir.push('/');
            }
            store.record_access(&dir, now_ms);
            vec![Mutation::Access {
                key: key(&dir),
                path: dir,
                timestamp: now_ms.max(0) as f64,
            }]
        }
        Op::Downvote { path, dismiss } => {
            store.downvote(path, *dismiss);
            vec![Mutation::Downvote {
                key: key(path),
                dismiss: *dismiss,
            }]
        }
        Op::RemoveRecent { path } => {
            store.remove_recent(path);
            vec![Mutation::Remove {
                collection: Collection::Recent,
                keys: vec![key(path)],
            }]
        }
        Op::ClearRecent => {
            store.clear_recent();
            vec![Mutation::Clear {
                collection: Collection::Recent,
            }]
        }
        Op::Prune { missing, seen } => {
            let gone = |path: &str| missing.iter().any(|m| m == path);
            let recent: Vec<(String, u64)> = seen
                .recent
                .iter()
                .filter(|e| gone(&e.path))
                .map(|e| (e.path.clone(), e.revision))
                .collect();
            let frecency: Vec<(String, u64)> = seen
                .frecency
                .iter()
                .filter(|e| gone(&e.path))
                .map(|e| (e.path.clone(), e.revision))
                .collect();
            let observed = |list: &[(String, u64)], path: &str, revision: u64| {
                list.iter().any(|(p, r)| p == path && *r == revision)
            };
            store
                .recent
                .retain(|e| !observed(&recent, &e.path, e.revision));
            store
                .frecency
                .retain(|e| !observed(&frecency, &e.path, e.revision));
            let mut out = prunes(recent, || Collection::Recent);
            out.extend(prunes(frecency, || Collection::Frecency));
            out
        }
    }
}

/// `entries` (path, revision) as prunes of `collection`, at most
/// [`MAX_OBSERVED`] each.
fn prunes(entries: Vec<(String, u64)>, collection: impl Fn() -> Collection) -> Vec<Mutation> {
    let mut out = Vec::new();
    let mut rest: Vec<ObservedEntry> = entries
        .into_iter()
        .map(|(path, revision)| ObservedEntry {
            key: key(&path),
            revision,
        })
        .collect();
    while !rest.is_empty() {
        let tail = rest.split_off(rest.len().min(MAX_OBSERVED));
        out.push(Mutation::Prune {
            collection: collection(),
            entries: rest,
        });
        rest = tail;
    }
    out
}

/// A command `id` ran at Unix ms `at_ms`, not yet in the command history.
pub type CommandRecord = (String, i64);

/// One blocking flush to the command history: `records` apply in order, and
/// the history after them comes back. `seed` is this shell's legacy history
/// (`Store::legacy_command_history`). An error says how many records had
/// applied before it.
pub type CommandAccess = Arc<
    dyn Fn(Option<Vec<CommandUse>>, &[CommandRecord]) -> Result<Vec<CommandUse>, (usize, String)>
        + Send
        + Sync,
>;

/// The command history both shells use (`store::default_path`).
pub fn platform_commands() -> CommandAccess {
    Arc::new(|seed, records| {
        let path = explorer_platform::shared_history::store::default_path().map_err(|e| (0, e))?;
        command_access(&path, seed, records)
    })
}

/// A command history at `path` (tests: a temp file).
pub fn commands_at(path: PathBuf) -> CommandAccess {
    Arc::new(move |seed, records| command_access(&path, seed, records))
}

/// The seed goes in whole while the table is empty (the store's import);
/// otherwise each legacy command the table lacks is recorded access by
/// access, and a command it already holds keeps the table's accesses.
fn command_access(
    path: &std::path::Path,
    seed: Option<Vec<CommandUse>>,
    records: &[CommandRecord],
) -> Result<Vec<CommandUse>, (usize, String)> {
    use explorer_platform::shared_history::model::CommandAccesses;
    use explorer_platform::shared_history::store;
    let seed = seed.unwrap_or_default();
    let imported = seed
        .iter()
        .map(|e| CommandAccesses {
            id: e.id.clone(),
            accesses: e.accesses.iter().map(|&t| t as f64).collect(),
        })
        .collect();
    let mut listed = store::list_command_history(path, imported).map_err(|e| (0, e))?;
    let held: std::collections::HashSet<String> = listed.iter().map(|e| e.id.clone()).collect();
    // The platform's `valid_command` and `valid_time`: an entry the store
    // refuses would fail every flush after it.
    let missing = seed.into_iter().filter(|e| {
        !held.contains(&e.id) && !e.id.is_empty() && e.id.len() <= 4096 && !e.id.contains('\0')
    });
    for entry in missing {
        let recent = &entry.accesses[entry.accesses.len().saturating_sub(10)..];
        for &at in recent.iter().filter(|&&at| at >= 0) {
            listed = store::record_command_access(path, entry.id.clone(), at as f64)
                .map_err(|e| (0, e))?;
        }
    }
    for (applied, (id, at_ms)) in records.iter().enumerate() {
        listed = store::record_command_access(path, id.clone(), (*at_ms).max(0) as f64)
            .map_err(|e| (applied, e))?;
    }
    Ok(listed
        .into_iter()
        .map(|e| CommandUse {
            id: e.id,
            accesses: e.accesses.into_iter().map(|t| t as i64).collect(),
        })
        .collect())
}

/// One request to the database.
pub struct Job {
    pub mutation: Option<Mutation>,
    /// Told whether the reply changed the view.
    pub done: Option<futures::channel::oneshot::Sender<bool>>,
}

/// The per-process queue to the database: one request at a time, in the
/// order they were made.
#[derive(Default)]
pub struct Link {
    queue: VecDeque<Job>,
    busy: bool,
    failing: bool,
}

/// What became of a reply.
#[derive(Debug, PartialEq)]
pub enum Landed {
    /// The snapshot is the newest the view can get: show it.
    Show,
    /// A later request is waiting; its reply will be shown instead.
    Superseded,
    /// The database failed; `report` is set the first time in a row.
    Failed { report: bool },
}

impl Link {
    pub fn push(&mut self, job: Job) {
        self.queue.push_back(job);
    }

    /// The next request to run, unless one is running.
    pub fn take_next(&mut self) -> Option<Job> {
        if self.busy {
            return None;
        }
        let job = self.queue.pop_front()?;
        self.busy = true;
        Some(job)
    }

    /// The running request returned.
    pub fn landed(&mut self, ok: bool) -> Landed {
        self.busy = false;
        if !ok {
            let report = !std::mem::replace(&mut self.failing, true);
            return Landed::Failed { report };
        }
        self.failing = false;
        if self.queue.is_empty() {
            Landed::Show
        } else {
            Landed::Superseded
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.sqlite");
        (dir, path)
    }

    /// Each change is the WebView's mutation for it: the database then
    /// holds what the view shows.
    #[test]
    fn every_change_reaches_the_database_as_the_view_shows_it() {
        let (_dir, path) = db();
        let access = at(path);
        let mut store = Store::default();
        let ops = [
            Op::Visit {
                path: "/w/a.txt".into(),
                is_dir: false,
            },
            Op::FileAction {
                file: "/w/a.txt".into(),
            },
            Op::FileAction {
                file: "/w/a.txt".into(),
            },
            Op::FileAction {
                file: "/x/b.txt".into(),
            },
            Op::Visit {
                path: "/x".into(),
                is_dir: true,
            },
            Op::Downvote {
                path: "/w".into(),
                dismiss: true,
            },
            Op::RemoveRecent { path: "/x".into() },
        ];
        let mut snapshot = None;
        for (i, op) in ops.iter().enumerate() {
            for m in apply(&mut store, op, 1_000 * (i as i64 + 1)) {
                snapshot = Some(access(Some(m)).unwrap());
            }
        }
        let db = Lists::from_snapshot(snapshot.unwrap());
        assert_eq!(
            db.recent.iter().map(|e| &e.path).collect::<Vec<_>>(),
            store.recent.iter().map(|e| &e.path).collect::<Vec<_>>()
        );
        let by_path = |l: &Lists| {
            let mut v: Vec<_> = l
                .frecency
                .iter()
                .map(|e| (e.path.clone(), e.accesses.clone(), e.dismissed))
                .collect();
            v.sort();
            v
        };
        assert_eq!(by_path(&db), by_path(&Lists::of(&store)));
        // Clearing recents leaves the frecency.
        let m = apply(&mut store, &Op::ClearRecent, 9_000);
        let snap = access(m.into_iter().next()).unwrap();
        assert!(snap.recent.is_empty());
        assert_eq!(snap.frecency.len(), 2);
    }

    /// A prune names the revisions the view had when the existence probe
    /// started: an entry recorded again while the probe ran (here or by the
    /// other shell, even once that record's snapshot is shown) stays, in
    /// the database and in the view; one untouched since goes from both.
    #[test]
    fn a_prune_spares_an_entry_recorded_again_since_the_check() {
        let (_dir, path) = db();
        let access = at(path);
        let mut store = Store::default();
        let visit = |p: &str| Op::Visit {
            path: p.into(),
            is_dir: true,
        };
        for (i, p) in ["/gone", "/also-gone"].into_iter().enumerate() {
            for m in apply(&mut store, &visit(p), i as i64 + 1) {
                Lists::from_snapshot(access(Some(m)).unwrap()).show_in(&mut store);
            }
        }
        // The probe starts with this view.
        let seen = Lists::of(&store);
        // Meanwhile another process records /gone again, and its snapshot
        // reaches the view before the probe's answer.
        let mut other = Store::default();
        for m in apply(&mut other, &visit("/gone"), 5) {
            Lists::from_snapshot(access(Some(m)).unwrap()).show_in(&mut store);
        }
        let prune = apply(
            &mut store,
            &Op::Prune {
                missing: vec!["/gone".into(), "/also-gone".into()],
                seen,
            },
            6,
        );
        let paths = |l: &[RecentEntry]| l.iter().map(|e| e.path.clone()).collect::<Vec<_>>();
        assert_eq!(
            paths(&store.recent),
            ["/gone"],
            "the new record stays shown"
        );
        let mut snap = None;
        for m in prune {
            snap = Some(access(Some(m)).unwrap());
        }
        let db = Lists::from_snapshot(snap.unwrap());
        assert_eq!(paths(&db.recent), ["/gone"], "and stored");
    }

    /// A file at a drive root ranks `C:/`, as `parentDir` names it, not the
    /// drive-relative `C:`.
    #[test]
    #[cfg(not(windows))] // Windows' own grammar already spells the root `C:\`.
    fn a_drive_root_file_ranks_the_root_with_its_slash() {
        let mut store = Store::default();
        let sent = apply(
            &mut store,
            &Op::FileAction {
                file: "C:/f.txt".into(),
            },
            1,
        );
        assert_eq!(store.frecency[0].path, "C:/");
        assert!(
            matches!(&sent[..], [Mutation::Access { path, key, .. }] if path == "C:/" && key == "c:")
        );
    }

    #[test]
    fn the_link_runs_one_request_at_a_time_and_shows_only_the_newest_reply() {
        let job = || Job {
            mutation: None,
            done: None,
        };
        let mut link = Link::default();
        link.push(job());
        link.push(job());
        assert!(link.take_next().is_some());
        assert!(link.take_next().is_none(), "one at a time");
        assert_eq!(link.landed(false), Landed::Failed { report: true });
        assert!(link.take_next().is_some());
        link.push(job());
        assert_eq!(link.landed(true), Landed::Superseded);
        assert!(link.take_next().is_some());
        assert_eq!(link.landed(true), Landed::Show);
    }
}
