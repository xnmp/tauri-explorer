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
//! - Until the database is first reached, each request carries this
//!   process's lists as the seed (`gpui-state.json`'s history, as the
//!   WebView seeds from `localStorage`); the database takes a seed only
//!   while it has no history, so the seeding happens once.
//! - A database that cannot be opened, is locked past its timeout or does
//!   not parse leaves the view as it is: the session goes on in memory and
//!   `gpui-state.json` keeps mirroring it (`Store::handed_over`).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use explorer_platform::shared_history::model::{
    Collection, FrecencyEntry as SharedFrecency, Keyed, Mutation, ObservedEntry,
    RecentEntry as SharedRecent, Seed, Snapshot,
};

use crate::domain::paths;
use crate::model::store::{FrecencyEntry, RecentEntry, Store};

/// One blocking read-modify-write of the shared history: the seed applies
/// only to a database without history; the mutation, if any, then applies.
pub type Access =
    Arc<dyn Fn(Option<Seed>, Option<Mutation>) -> Result<Snapshot, String> + Send + Sync>;

/// The database both shells use (`shared_history::store::default_path`).
pub fn platform() -> Access {
    Arc::new(explorer_platform::shared_history::store::access_default)
}

/// A database at `path` (tests: a temp file).
pub fn at(path: PathBuf) -> Access {
    Arc::new(move |seed, mutation| {
        explorer_platform::shared_history::store::access(&path, seed, mutation)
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

    /// The seed for a database without history (`readSharedHistory`'s
    /// `{ key, entry }` pairs). This shell's recents carry no time, so they
    /// are dated a millisecond apart before `now_ms`, newest first, which
    /// keeps their order; a later spelling of a key already seeded is
    /// dropped, as the newer entry comes first.
    pub fn seed(&self, now_ms: i64) -> Seed {
        let mut seen = std::collections::HashSet::new();
        let recent = self
            .recent
            .iter()
            .enumerate()
            .filter(|(_, e)| seen.insert(key(&e.path)))
            .map(|(i, e)| Keyed {
                key: key(&e.path),
                entry: SharedRecent {
                    name: paths::basename(&e.path).to_string(),
                    path: e.path.clone(),
                    kind: kind(e.is_dir).into(),
                    timestamp: (now_ms - i as i64).max(0) as f64,
                    revision: 0,
                },
            })
            .collect();
        let mut seen = std::collections::HashSet::new();
        let frecency = self
            .frecency
            .iter()
            .filter(|e| seen.insert(key(&e.path)))
            .map(|e| Keyed {
                key: key(&e.path),
                entry: SharedFrecency {
                    path: e.path.clone(),
                    accesses: e.accesses.iter().map(|&t| t as f64).collect(),
                    revision: 0,
                    dismissed_from_recent: e.dismissed,
                },
            })
            .collect();
        Seed { recent, frecency }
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

/// One request to the database.
pub struct Job {
    /// This process's lists, while the database is unreached: the seed it
    /// sends, kept to record what was handed over. Every request carries
    /// it until one succeeds, so a failed first request cannot let a later
    /// one create the database without it.
    pub seed: Option<Lists>,
    /// The seeded recents are dated just before this (epoch ms): before
    /// any change made after the lists were taken.
    pub seed_at: i64,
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
    connected: bool,
    failing: bool,
}

/// What became of a reply.
#[derive(Debug, PartialEq)]
pub enum Landed {
    /// The snapshot is the newest the view can get: show it. `hand_over`
    /// is set when this reply is the first from the database.
    Show { hand_over: Option<Lists> },
    /// A later request is waiting; its reply will be shown instead.
    Superseded { hand_over: Option<Lists> },
    /// The database failed; `report` is set the first time in a row.
    Failed { report: bool },
}

impl Link {
    /// Whether the database has answered: the history lives there, not in
    /// `gpui-state.json`.
    pub fn connected(&self) -> bool {
        self.connected
    }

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

    /// The running request returned; `seed` is what it carried.
    pub fn landed(&mut self, ok: bool, seed: Option<Lists>) -> Landed {
        self.busy = false;
        if !ok {
            let report = !std::mem::replace(&mut self.failing, true);
            return Landed::Failed { report };
        }
        self.failing = false;
        let hand_over = if std::mem::replace(&mut self.connected, true) {
            None
        } else {
            seed
        };
        if self.queue.is_empty() {
            Landed::Show { hand_over }
        } else {
            Landed::Superseded { hand_over }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_with(recent: &[(&str, bool)], frecency: &[(&str, &[i64])]) -> Store {
        let mut store = Store::default();
        for (path, is_dir) in recent.iter().rev() {
            store.add_recent(path, *is_dir);
        }
        for (path, accesses) in frecency {
            for &t in *accesses {
                store.record_access(path, t);
            }
        }
        store
    }

    fn db() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.sqlite");
        (dir, path)
    }

    /// The seed keeps the recent order and the frecency, under the
    /// WebView's keys, names and kinds, so the database lists what the
    /// shell listed.
    #[test]
    fn a_seed_lists_what_the_shell_held() {
        let store = store_with(
            &[
                ("/w/new.txt", false),
                ("/w/dir", true),
                ("/w/old.md", false),
            ],
            &[("/w", &[1_000, 2_000])],
        );
        let (_dir, path) = db();
        let snap = explorer_platform::shared_history::store::access(
            &path,
            Some(Lists::of(&store).seed(10_000)),
            None,
        )
        .unwrap();
        let recent: Vec<(&str, &str, &str)> = snap
            .recent
            .iter()
            .map(|e| (e.path.as_str(), e.name.as_str(), e.kind.as_str()))
            .collect();
        assert_eq!(
            recent,
            [
                ("/w/new.txt", "new.txt", "file"),
                ("/w/dir", "dir", "directory"),
                ("/w/old.md", "old.md", "file"),
            ]
        );
        assert_eq!(snap.frecency.len(), 1);
        assert_eq!(snap.frecency[0].accesses, [1_000.0, 2_000.0]);
        let view = Lists::from_snapshot(snap);
        let mut shown = store.clone();
        view.clone().show_in(&mut shown);
        assert_eq!(
            shown.recent.iter().map(|e| &e.path).collect::<Vec<_>>(),
            store.recent.iter().map(|e| &e.path).collect::<Vec<_>>()
        );
        assert_eq!(
            shown.frecency_of("/w", 2_000),
            store.frecency_of("/w", 2_000)
        );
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
                snapshot = Some(access(None, Some(m)).unwrap());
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
        let snap = access(None, m.into_iter().next()).unwrap();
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
                Lists::from_snapshot(access(None, Some(m)).unwrap()).show_in(&mut store);
            }
        }
        // The probe starts with this view.
        let seen = Lists::of(&store);
        // Meanwhile another process records /gone again, and its snapshot
        // reaches the view before the probe's answer.
        let mut other = Store::default();
        for m in apply(&mut other, &visit("/gone"), 5) {
            Lists::from_snapshot(access(None, Some(m)).unwrap()).show_in(&mut store);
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
            snap = Some(access(None, Some(m)).unwrap());
        }
        let db = Lists::from_snapshot(snap.unwrap());
        assert_eq!(paths(&db.recent), ["/gone"], "and stored");
    }

    /// A file at a drive root ranks `C:/`, as `parentDir` names it, not the
    /// drive-relative `C:`.
    #[test]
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
            seed: Some(Lists::default()),
            seed_at: 1,
            mutation: None,
            done: None,
        };
        let mut link = Link::default();
        link.push(job());
        link.push(job());
        let first = link.take_next().unwrap();
        assert!(link.take_next().is_none(), "one at a time");
        assert_eq!(
            link.landed(false, first.seed),
            Landed::Failed { report: true }
        );
        let second = link.take_next().unwrap();
        link.push(job());
        assert!(!link.connected());
        assert_eq!(
            link.landed(true, second.seed),
            Landed::Superseded {
                hand_over: Some(Lists::default())
            }
        );
        assert!(link.connected());
        let third = link.take_next().unwrap();
        assert_eq!(
            link.landed(true, third.seed),
            Landed::Show { hand_over: None }
        );
    }
}
