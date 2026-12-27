//! The file clipboard's rules, shared with the WebView
//! (`state/clipboard.svelte.ts`, `domain/paste-source.ts`). The clipboard
//! itself is `explorer-platform`'s process-wide worker (`model::clipboard`):
//! it mirrors Copy and Cut to the OS clipboard, numbers every change with a
//! revision, and leases a Cut to exactly one paste (#835, #865, #871).
//! This module decides what the shell shows and which source a paste uses.

use std::collections::BTreeSet;

use crate::domain::{paths, wire};

/// Copy or Cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Copy,
    Cut,
}

impl Op {
    /// The worker's spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Op::Copy => "copy",
            Op::Cut => "cut",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "copy" => Some(Op::Copy),
            "cut" => Some(Op::Cut),
            _ => None,
        }
    }
}

/// One observation of the worker (`NativeClipboardSnapshot`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Snapshot {
    pub revision: u64,
    /// The app's own entries (wire paths), or `None` when the clipboard
    /// holds another program's list or a consumed Cut.
    pub entries: Option<Vec<String>>,
    /// The OS clipboard's file list (wire paths).
    pub paths: Vec<String>,
    pub operation: Option<Op>,
    /// The Copy works in-app but the OS write failed.
    pub mirror_error: Option<String>,
}

/// What the app's clipboard holds, as the shell shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Content {
    /// Wire paths.
    pub paths: Vec<String>,
    pub op: Op,
}

impl Content {
    /// What it is called: the one file's name, or how many there are.
    pub fn label(&self) -> String {
        match self.paths.as_slice() {
            [one] => wire::display(paths::basename(one)),
            many => format!("{} items", many.len()),
        }
    }
}

/// What the clipboard card draws of the first file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lead {
    pub is_dir: bool,
    /// As [`crate::domain::thumbnails::ThumbKey::version`].
    pub version: (Option<i64>, u32, u64),
}

/// The files the clipboard card offers to paste (#2470): those of the last
/// Copy or Cut, or another program's, shown in folders they did not come
/// from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub content: Content,
    pub lead: Lead,
    /// The folders the files are in ([`paths::directory_key`]).
    sources: BTreeSet<String>,
    /// The folders a Copy was pasted into already.
    pasted: BTreeSet<String>,
    dismissed: bool,
}

impl Offer {
    /// `None` without files.
    pub fn new(content: Content, lead: Lead) -> Option<Self> {
        let sources: BTreeSet<String> = (content.paths.iter())
            .filter_map(|p| paths::parent(p))
            .map(|dir| paths::directory_key(&dir))
            .collect();
        (!sources.is_empty()).then_some(Self {
            content,
            lead,
            sources,
            pasted: BTreeSet::new(),
            dismissed: false,
        })
    }

    /// The first file (wire).
    pub fn first(&self) -> &str {
        &self.content.paths[0]
    }

    /// The name of the first file's folder.
    pub fn source_name(&self) -> String {
        let dir = paths::parent(self.first()).unwrap_or_default();
        match paths::basename(&dir) {
            "" => wire::display(&dir),
            name => wire::display(name),
        }
    }

    /// Whether `folder` (wire) shows the card: not the folder the files are
    /// all in, a copied folder itself, one they were pasted into, or one that
    /// takes no paste (the Recycle Bin).
    pub fn shows_in(&self, folder: &str) -> bool {
        if self.dismissed || folder.contains("://") || self.holds(folder) {
            return false;
        }
        let folder = paths::directory_key(folder);
        !self.pasted.contains(&folder) && self.sources.iter().any(|s| *s != folder)
    }

    /// Whether `folder` is, or is in, one of the files.
    fn holds(&self, folder: &str) -> bool {
        (self.content.paths.iter()).any(|file| paths::is_within(folder, file))
    }

    /// `files` were pasted into `folder` (wire). The clipboard may hold
    /// others by now: those are still to paste there.
    pub fn pasted_into(&mut self, files: &[String], folder: &str) {
        if self.content.paths == files {
            self.pasted.insert(paths::directory_key(folder));
        }
    }

    /// Hides the card until the clipboard changes.
    pub fn dismiss(&mut self) {
        self.dismissed = true;
    }
}

/// Which source a Paste consumes (`selectPasteSource`, #865).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasteSource {
    /// The app's own Copy or Cut, at the revision a Cut must be claimed at.
    Internal {
        paths: Vec<String>,
        op: Op,
        revision: u64,
    },
    /// Files another program put on the OS clipboard: always a Copy.
    External {
        paths: Vec<String>,
    },
    None,
}

/// The app's entries win while the OS clipboard still mirrors them (a
/// non-empty path list), or when the OS clipboard cannot be read and the
/// entries are a Copy. A Cut is never pasted from app state alone: only the
/// mirrored OS clipboard proves no other program replaced it.
pub fn select_paste_source(snapshot: Option<&Snapshot>, read_failed: bool) -> PasteSource {
    if let Some(s) = snapshot {
        if let (Some(entries), Some(op)) = (&s.entries, s.operation) {
            if !s.paths.is_empty() || (read_failed && op == Op::Copy) {
                return PasteSource::Internal {
                    paths: entries.clone(),
                    op,
                    revision: s.revision,
                };
            }
        }
        if !s.paths.is_empty() {
            return PasteSource::External {
                paths: s.paths.clone(),
            };
        }
    }
    PasteSource::None
}

/// A message for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Info(String),
    Error(String),
}

/// What a Copy or Cut of `label` reports (`clipboard.svelte.ts` `publish`
/// and `copyToClipboard`): a failed OS write of a Copy still works in-app.
pub fn publish_notices(op: Op, label: &str, result: &Result<Snapshot, String>) -> Vec<Notice> {
    match (result, op) {
        (Ok(snapshot), _) => {
            let mut notices = Vec::new();
            if let Some(error) = &snapshot.mirror_error {
                notices.push(Notice::Error(format!(
                    "Copy works in-app, but the system clipboard failed: {error}"
                )));
            }
            let verb = match op {
                Op::Copy => "Copied",
                Op::Cut => "Cut",
            };
            notices.push(Notice::Info(format!("{verb}: {label}")));
            notices
        }
        (Err(error), Op::Cut) => vec![Notice::Error(format!("Cut failed: {error}"))],
        (Err(error), Op::Copy) => vec![Notice::Error(format!("System clipboard failed: {error}"))],
    }
}

/// Shown when another window or pane holds or already consumed the Cut.
pub const CUT_ALREADY_PASTED: &str = "Those cut items were already pasted elsewhere.";

/// Shown when the worker could not say whether this paste won the Cut: the
/// paste stops, and the Cut stays for another try.
pub fn claim_failed(error: &str) -> String {
    format!("Paste failed: {error}")
}

/// A Cut paste consumed the clipboard only if every source it tried reached
/// the destination: a skipped, failed or cancelled item returns the Cut, so
/// it can be pasted again (`session-operations.ts` `complete`).
pub fn cut_complete(attempted: usize, moved: usize, errors: usize, cancelled: bool) -> bool {
    errors == 0 && !cancelled && moved == attempted
}

/// The shell's view of the worker: the newest snapshot applied, plus an
/// optimistic Copy while its write is in flight (`clipboard.svelte.ts`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mirror {
    revision: u64,
    content: Option<Content>,
    /// Another program's files, while the app holds none of its own.
    external: Vec<String>,
    pending_copy: bool,
    latest_job: u64,
}

impl Mirror {
    /// Applies an observation. Older revisions never replace newer ones,
    /// and nothing replaces an optimistic Copy until its own write lands.
    pub fn apply(&mut self, snapshot: &Snapshot) -> bool {
        if snapshot.revision < self.revision || self.pending_copy {
            return false;
        }
        self.revision = snapshot.revision;
        self.content = match (&snapshot.entries, snapshot.operation) {
            (Some(paths), Some(op)) => Some(Content {
                paths: paths.clone(),
                op,
            }),
            _ => None,
        };
        self.external = match self.content {
            Some(_) => Vec::new(),
            None => snapshot.paths.clone(),
        };
        true
    }

    /// What Paste would take: the app's own Copy or Cut, or another
    /// program's files as a Copy.
    pub fn offered(&self) -> Option<Content> {
        self.content.clone().or_else(|| {
            (!self.external.is_empty()).then(|| Content {
                paths: self.external.clone(),
                op: Op::Copy,
            })
        })
    }

    /// Starts a publish: a Copy shows at once; a Cut only once the worker
    /// proved it owns the OS clipboard. Returns the job's number.
    pub fn begin(&mut self, content: Content) -> u64 {
        self.latest_job += 1;
        self.pending_copy = content.op == Op::Copy;
        if self.pending_copy {
            self.content = Some(content);
        }
        self.latest_job
    }

    /// A publish ended: the latest job applies its snapshot (or, on failure,
    /// drops its optimistic Copy so the caller's reconcile shows the truth).
    /// Returns whether `job` was the latest.
    pub fn finish(&mut self, job: u64, snapshot: Option<&Snapshot>) -> bool {
        if job != self.latest_job {
            return false;
        }
        self.pending_copy = false;
        match snapshot {
            Some(s) => {
                self.apply(s);
            }
            None => self.content = None,
        }
        true
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn content(&self) -> Option<&Content> {
        self.content.as_ref()
    }

    /// Whether `path` (wire) is waiting to be moved: rows draw it dimmed.
    pub fn is_cut(&self, path: &str) -> bool {
        self.content
            .as_ref()
            .is_some_and(|c| c.op == Op::Cut && c.paths.iter().any(|p| p == path))
    }

    /// Whether `path` (wire) was copied to the clipboard: rows mark it
    /// (`.in-clipboard:not(.cut)`); a cut entry is dimmed instead.
    pub fn is_copied(&self, path: &str) -> bool {
        self.content
            .as_ref()
            .is_some_and(|c| c.op == Op::Copy && c.paths.iter().any(|p| p == path))
    }
}

/// Clipboard-image pastes still running (`clipboard-image-progress.svelte.ts`,
/// #722): each captured its folder and stays shown until its inspection,
/// read and write settle, whatever else happens meanwhile (other toasts,
/// overlapping pastes, navigation). Keyed by window, since each window
/// draws its own.
#[derive(Debug, Default)]
pub struct ImagePastes {
    next: u64,
    pending: Vec<(u64, u64, String)>,
}

impl ImagePastes {
    /// A paste into `directory` (wire) began in window `client`.
    pub fn begin(&mut self, client: u64, directory: String) -> u64 {
        let id = self.next;
        self.next += 1;
        self.pending.push((id, client, directory));
        id
    }

    /// Paste `id` settled; a second end changes nothing.
    pub fn end(&mut self, id: u64) -> bool {
        let before = self.pending.len();
        self.pending.retain(|(i, _, _)| *i != id);
        before != self.pending.len()
    }

    /// The folders `client`'s pastes are writing into, oldest first.
    pub fn pending(&self, client: u64) -> Vec<(u64, String)> {
        self.pending
            .iter()
            .filter(|(_, c, _)| *c == client)
            .map(|(i, _, d)| (*i, d.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(revision: u64, entries: Option<&[&str]>, paths: &[&str], op: Option<Op>) -> Snapshot {
        Snapshot {
            revision,
            entries: entries.map(|e| e.iter().map(|s| s.to_string()).collect()),
            paths: paths.iter().map(|s| s.to_string()).collect(),
            operation: op,
            mirror_error: None,
        }
    }

    #[test]
    fn the_apps_own_entries_win_while_the_os_clipboard_mirrors_them() {
        let s = snap(3, Some(&["/a"]), &["/a"], Some(Op::Cut));
        assert_eq!(
            select_paste_source(Some(&s), false),
            PasteSource::Internal {
                paths: vec!["/a".into()],
                op: Op::Cut,
                revision: 3
            }
        );
    }

    #[test]
    fn another_programs_files_paste_as_a_copy() {
        let s = snap(4, None, &["/x", "/y"], None);
        assert_eq!(
            select_paste_source(Some(&s), false),
            PasteSource::External {
                paths: vec!["/x".into(), "/y".into()]
            }
        );
    }

    #[test]
    fn an_unreadable_os_clipboard_keeps_a_copy_but_never_a_cut() {
        let copy = snap(2, Some(&["/a"]), &[], Some(Op::Copy));
        assert!(matches!(
            select_paste_source(Some(&copy), true),
            PasteSource::Internal { op: Op::Copy, .. }
        ));
        assert_eq!(select_paste_source(Some(&copy), false), PasteSource::None);
        let cut = snap(2, Some(&["/a"]), &[], Some(Op::Cut));
        assert_eq!(select_paste_source(Some(&cut), true), PasteSource::None);
        assert_eq!(select_paste_source(None, true), PasteSource::None);
        assert_eq!(
            select_paste_source(Some(&snap(1, None, &[], None)), false),
            PasteSource::None
        );
    }

    #[test]
    fn a_cut_is_consumed_only_when_every_item_moved() {
        assert!(cut_complete(2, 2, 0, false));
        assert!(!cut_complete(2, 1, 0, false), "one was skipped");
        assert!(!cut_complete(2, 2, 1, false));
        assert!(!cut_complete(2, 2, 0, true));
        assert!(cut_complete(0, 0, 0, false), "nothing left to move");
    }

    #[test]
    fn copied_entries_are_marked_until_the_clipboard_changes() {
        let mut m = Mirror::default();
        assert!(m.apply(&snap(1, Some(&["/a", "/b"]), &["/a", "/b"], Some(Op::Copy))));
        assert!(m.is_copied("/a") && m.is_copied("/b") && !m.is_copied("/c"));
        assert!(!m.is_cut("/a"));
        assert!(m.apply(&snap(2, Some(&["/c"]), &["/c"], Some(Op::Cut))));
        assert!(!m.is_copied("/a") && !m.is_copied("/c"));
        assert!(m.apply(&snap(3, None, &[], None)));
        assert!(!m.is_copied("/a"));
    }

    #[test]
    fn older_snapshots_never_replace_newer_ones() {
        let mut m = Mirror::default();
        assert!(m.apply(&snap(5, Some(&["/a"]), &["/a"], Some(Op::Cut))));
        assert!(m.is_cut("/a") && !m.is_cut("/b"));
        assert!(!m.is_copied("/a"), "a cut entry is not marked copied");
        assert!(!m.apply(&snap(4, None, &[], None)), "stale");
        assert!(m.is_cut("/a"));
        assert!(
            m.apply(&snap(6, None, &["/a"], None)),
            "replaced externally"
        );
        assert_eq!(m.content(), None);
    }

    #[test]
    fn a_copy_shows_at_once_and_holds_until_its_write_lands() {
        let mut m = Mirror::default();
        let job = m.begin(Content {
            paths: vec!["/a".into()],
            op: Op::Copy,
        });
        assert_eq!(m.content().map(|c| c.op), Some(Op::Copy));
        assert!(
            !m.apply(&snap(9, None, &["/z"], None)),
            "held while pending"
        );
        assert!(m.finish(job, Some(&snap(10, Some(&["/a"]), &["/a"], Some(Op::Copy)))));
        assert_eq!(m.revision(), 10);
        assert_eq!(m.content().unwrap().paths, ["/a"]);
    }

    #[test]
    fn a_cut_shows_only_once_proven_and_a_superseded_job_is_ignored() {
        let mut m = Mirror::default();
        let first = m.begin(Content {
            paths: vec!["/a".into()],
            op: Op::Cut,
        });
        assert_eq!(m.content(), None, "not dimmed before the worker proves it");
        let second = m.begin(Content {
            paths: vec!["/b".into()],
            op: Op::Copy,
        });
        assert!(!m.finish(first, Some(&snap(1, Some(&["/a"]), &["/a"], Some(Op::Cut)))));
        assert_eq!(m.content().unwrap().paths, ["/b"], "the newer copy stays");
        assert!(m.finish(second, None), "a failed write");
        assert_eq!(m.content(), None);
    }

    const LEAD: Lead = Lead {
        is_dir: false,
        version: (Some(1), 0, 1),
    };

    fn offer(paths: &[&str]) -> Offer {
        let content = Content {
            paths: paths.iter().map(|p| p.to_string()).collect(),
            op: Op::Copy,
        };
        Offer::new(content, LEAD).unwrap()
    }

    #[test]
    fn an_offer_shows_away_from_the_files_folder() {
        let o = offer(&["/home/u/Downloads/a.jpg"]);
        assert!(o.shows_in("/home/u/Pictures") && o.shows_in("/home/u"));
        assert!(!o.shows_in("/home/u/Downloads"));
        assert!(!o.shows_in("/home/u/Downloads/"), "a trailing slash");
        assert!(!o.shows_in("trash://"), "nothing pastes there");
        assert_eq!(o.source_name(), "Downloads");
        assert_eq!(o.content.label(), "a.jpg");
    }

    #[test]
    fn a_copied_folder_is_not_offered_inside_itself() {
        let o = offer(&["/a/trip"]);
        assert!(!o.shows_in("/a/trip") && !o.shows_in("/a/trip/day 1"));
        assert!(o.shows_in("/a/trip 2"));
        let o = offer(&["/a/1", "/b/trip"]);
        assert!(!o.shows_in("/b/trip"), "nor when it is not the first");
    }

    #[test]
    fn files_of_several_folders_show_in_each_of_them() {
        let o = offer(&["/a/1", "/b/2"]);
        assert!(o.shows_in("/a") && o.shows_in("/b"));
        assert_eq!(o.content.label(), "2 items");
    }

    #[test]
    fn a_pasted_offer_stays_away_there_and_a_dismissed_one_everywhere() {
        let mut o = offer(&["/a/1"]);
        // An earlier paste of other files ends.
        o.pasted_into(&["/a/2".into()], "/b");
        assert!(o.shows_in("/b"));
        o.pasted_into(&["/a/1".into()], "/b/");
        assert!(!o.shows_in("/b") && o.shows_in("/c"));
        o.dismiss();
        assert!(!o.shows_in("/c"));
    }

    #[test]
    fn files_at_the_root_and_an_empty_list() {
        assert_eq!(offer(&["/a"]).source_name(), "/");
        let none = Content {
            paths: Vec::new(),
            op: Op::Copy,
        };
        assert_eq!(Offer::new(none, LEAD), None);
    }

    #[test]
    fn another_programs_files_are_offered_until_the_app_copies() {
        let mut m = Mirror::default();
        assert_eq!(m.offered(), None);
        assert!(m.apply(&snap(1, None, &["/x"], None)));
        let offered = m.offered().unwrap();
        assert_eq!((offered.paths, offered.op), (vec!["/x".into()], Op::Copy));
        assert_eq!(m.content(), None, "rows do not mark them");
        assert!(m.apply(&snap(2, Some(&["/a"]), &["/a"], Some(Op::Cut))));
        assert_eq!(m.offered().unwrap().op, Op::Cut);
        assert!(m.apply(&snap(3, None, &[], None)));
        assert_eq!(m.offered(), None);
    }

    #[test]
    fn publishing_reports_like_the_webview() {
        let ok = Ok(snap(1, Some(&["/a"]), &["/a"], Some(Op::Copy)));
        assert_eq!(
            publish_notices(Op::Copy, "a", &ok),
            [Notice::Info("Copied: a".into())]
        );
        let mirror_failed = Ok(Snapshot {
            mirror_error: Some("wl-copy is not installed".into()),
            ..snap(1, Some(&["/a"]), &[], Some(Op::Copy))
        });
        assert_eq!(
            publish_notices(Op::Copy, "2 items", &mirror_failed),
            [
                Notice::Error(
                    "Copy works in-app, but the system clipboard failed: wl-copy is not installed"
                        .into()
                ),
                Notice::Info("Copied: 2 items".into())
            ]
        );
        let refused = Err("Could not verify native Cut clipboard ownership".to_string());
        assert_eq!(
            publish_notices(Op::Cut, "a", &refused),
            [Notice::Error(
                "Cut failed: Could not verify native Cut clipboard ownership".into()
            )]
        );
        assert_eq!(
            publish_notices(Op::Copy, "a", &Err("x".into())),
            [Notice::Error("System clipboard failed: x".into())]
        );
    }

    #[test]
    fn ops_round_trip_the_worker_spelling() {
        for op in [Op::Copy, Op::Cut] {
            assert_eq!(Op::parse(op.as_str()), Some(op));
        }
        assert_eq!(Op::parse("move"), None);
    }

    #[test]
    fn image_pastes_stay_until_each_settles_in_their_own_window() {
        let mut p = ImagePastes::default();
        let a = p.begin(1, "/music".into());
        let b = p.begin(1, "/pictures".into());
        let c = p.begin(2, "/other".into());
        assert_eq!(
            p.pending(1),
            vec![(a, "/music".to_string()), (b, "/pictures".to_string())]
        );
        assert!(p.end(a));
        assert!(!p.end(a), "settles once");
        assert_eq!(p.pending(1), vec![(b, "/pictures".to_string())]);
        assert_eq!(p.pending(2), vec![(c, "/other".to_string())]);
    }
}
