//! Git status presentation and Source Control panel rules, ported from
//! `src/lib/domain/{git,git-status-presentation,scm-sidebar,scm-tree}.ts` and
//! the commit admission in `src/lib/state/scm.svelte.ts`. Pure: the data
//! types are `explorer_platform::git_scm`'s plain status records.

pub use explorer_platform::git_badge_status::GitFileStatus;
pub use explorer_platform::git_scm::{GitFileEntry, GitStatusCode, GitStatusSummary};

/// One colour per status (`--git-<tone>` in `themes/git-status.css`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Modified,
    Added,
    Untracked,
    Deleted,
    Conflicted,
    Renamed,
    Copied,
    TypeChange,
    Ignored,
}

/// How a file-list entry shows its status (#1852): the tone that tints its
/// name, the chip letter beside it, and whether the name is dimmed instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Presentation {
    pub status: GitStatusCode,
    pub tone: Tone,
    /// `None` for ignored entries, which show no chip.
    pub letter: Option<&'static str>,
    pub dimmed: bool,
    /// Conflicts get an outlined, heavier chip.
    pub emphasis: bool,
}

/// The badge backend's status in the SCM vocabulary (same variants).
pub fn from_badge(status: GitFileStatus) -> GitStatusCode {
    match status {
        GitFileStatus::Modified => GitStatusCode::Modified,
        GitFileStatus::Added => GitStatusCode::Added,
        GitFileStatus::Deleted => GitStatusCode::Deleted,
        GitFileStatus::Renamed => GitStatusCode::Renamed,
        GitFileStatus::Copied => GitStatusCode::Copied,
        GitFileStatus::Untracked => GitStatusCode::Untracked,
        GitFileStatus::Ignored => GitStatusCode::Ignored,
        GitFileStatus::Conflicted => GitStatusCode::Conflicted,
        GitFileStatus::TypeChange => GitStatusCode::TypeChange,
    }
}

/// `gitStatusLetter` / `statusLetter`.
pub fn letter(status: GitStatusCode) -> &'static str {
    match status {
        GitStatusCode::Modified => "M",
        GitStatusCode::Added => "A",
        GitStatusCode::Deleted => "D",
        GitStatusCode::Renamed => "R",
        GitStatusCode::Copied => "C",
        GitStatusCode::Untracked => "U",
        GitStatusCode::Ignored => "I",
        GitStatusCode::Conflicted => "!",
        GitStatusCode::TypeChange => "T",
    }
}

pub fn tone(status: GitStatusCode) -> Tone {
    match status {
        GitStatusCode::Modified => Tone::Modified,
        GitStatusCode::Added => Tone::Added,
        GitStatusCode::Untracked => Tone::Untracked,
        GitStatusCode::Deleted => Tone::Deleted,
        GitStatusCode::Conflicted => Tone::Conflicted,
        GitStatusCode::Renamed => Tone::Renamed,
        GitStatusCode::Copied => Tone::Copied,
        GitStatusCode::TypeChange => Tone::TypeChange,
        GitStatusCode::Ignored => Tone::Ignored,
    }
}

/// `gitStatusPresentation`: `None` for a clean entry.
pub fn presentation(status: Option<GitStatusCode>) -> Option<Presentation> {
    let status = status?;
    let ignored = status == GitStatusCode::Ignored;
    Some(Presentation {
        status,
        tone: tone(status),
        letter: (!ignored).then(|| letter(status)),
        dimmed: ignored,
        emphasis: status == GitStatusCode::Conflicted,
    })
}

/// The SCM panel's sections, in the order it shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Merge,
    Staged,
    Changes,
    Untracked,
}

impl Section {
    pub const ALL: [Section; 4] = [
        Section::Merge,
        Section::Staged,
        Section::Changes,
        Section::Untracked,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Section::Merge => "Merge Changes",
            Section::Staged => "Staged Changes",
            Section::Changes => "Changes",
            Section::Untracked => "Untracked",
        }
    }

    /// Stable id fragment for element ids.
    pub fn key(self) -> &'static str {
        match self {
            Section::Merge => "merge",
            Section::Staged => "staged",
            Section::Changes => "changes",
            Section::Untracked => "untracked",
        }
    }

    pub fn rows(self, summary: &GitStatusSummary) -> &[GitFileEntry] {
        match self {
            Section::Merge => &summary.merge,
            Section::Staged => &summary.staged,
            Section::Changes => &summary.changes,
            Section::Untracked => &summary.untracked,
        }
    }

    /// The merge section is only shown while it has rows.
    pub fn always_shown(self) -> bool {
        self != Section::Merge
    }
}

/// A row action. Discard of an untracked file is "Remove" (it deletes the
/// file from disk).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAction {
    Stage,
    Unstage,
    Discard,
}

/// `canDiscardScmRow`: Changes rows (except intent-to-add additions, whose
/// action is Stage) and every untracked row; never staged or conflicted rows.
pub fn can_discard(section: Section, status: GitStatusCode) -> bool {
    match section {
        Section::Untracked => true,
        Section::Changes => status != GitStatusCode::Added,
        Section::Staged | Section::Merge => false,
    }
}

/// The actions a row offers, in display order (`ScmSection.svelte`).
pub fn row_actions(section: Section, status: GitStatusCode) -> Vec<RowAction> {
    match section {
        Section::Staged => vec![RowAction::Unstage],
        Section::Merge => vec![RowAction::Stage],
        Section::Changes | Section::Untracked => {
            let mut out = Vec::new();
            if can_discard(section, status) {
                out.push(RowAction::Discard);
            }
            out.push(RowAction::Stage);
            out
        }
    }
}

/// The paths a section-wide action sends: like a tree-view folder action, a
/// Discard skips rows that cannot be discarded so one intent-to-add file does
/// not get the whole batch refused (`discardableScmPaths`).
pub fn section_paths(section: Section, rows: &[GitFileEntry], action: RowAction) -> Vec<String> {
    rows.iter()
        .filter(|r| action != RowAction::Discard || can_discard(section, r.status))
        .map(|r| r.path.clone())
        .collect()
}

/// The section-wide actions (the tree view's folder actions applied to the
/// section root).
pub fn section_actions(section: Section) -> &'static [RowAction] {
    match section {
        Section::Staged => &[RowAction::Unstage],
        Section::Merge => &[RowAction::Stage],
        Section::Changes | Section::Untracked => &[RowAction::Discard, RowAction::Stage],
    }
}

/// `filterEntriesToDir` over repo-relative paths: rows inside
/// `relative_dir` (POSIX, empty at the repo root).
pub fn rows_in_dir<'a>(rows: &'a [GitFileEntry], relative_dir: &str) -> Vec<&'a GitFileEntry> {
    let dir = relative_dir.trim_matches('/');
    if dir.is_empty() {
        return rows.iter().collect();
    }
    rows.iter()
        .filter(|r| {
            r.path
                .strip_prefix(dir)
                .is_some_and(|rest| rest.starts_with('/'))
        })
        .collect()
}

/// `splitScmPath`: (directory, file name).
pub fn split_path(path: &str) -> (&str, &str) {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some((dir, name)) => (dir, name),
        None => ("", path),
    }
}

/// `canCommitScm`: commits are repo-wide (no folder scoping); conflicts block.
pub fn can_commit(summary: &GitStatusSummary, message: &str, amend: bool) -> bool {
    if !summary.is_repo || !summary.merge.is_empty() {
        return false;
    }
    amend || (!message.trim().is_empty() && !summary.staged.is_empty())
}

/// A commit the backend should run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitRequest {
    pub message: String,
    pub amend: bool,
}

/// The SCM store's commit admission: Ctrl+Enter with an empty message and
/// staged changes amends; otherwise the reasons git would refuse.
pub fn commit_request(
    summary: &GitStatusSummary,
    message: &str,
    amend: bool,
    force_amend: bool,
) -> Result<CommitRequest, String> {
    let msg = message.trim();
    if !summary.merge.is_empty() {
        return Err(format!(
            "Resolve {} conflicted file(s) before committing",
            summary.merge.len()
        ));
    }
    let has_staged = !summary.staged.is_empty();
    let amend = amend || (msg.is_empty() && has_staged && force_amend);
    if msg.is_empty() && !amend {
        return Err("Commit message cannot be empty".into());
    }
    if !has_staged && !amend {
        return Err("Nothing to commit \u{2014} stage some changes first".into());
    }
    Ok(CommitRequest {
        message: msg.to_string(),
        amend,
    })
}

/// Branch line text: `HEAD@<short oid>` when detached, else the branch.
pub fn branch_label(summary: &GitStatusSummary) -> String {
    let branch = summary.branch.as_deref().unwrap_or("main");
    if summary.detached {
        format!("HEAD@{branch}")
    } else {
        branch.to_string()
    }
}

/// `gitOpStateLabel`; empty when no operation is in progress.
pub fn op_label(op_state: &str) -> &'static str {
    match op_state {
        "merge" => "Merge",
        "rebase" => "Rebase",
        "cherry_pick" => "Cherry-pick",
        "revert" => "Revert",
        _ => "",
    }
}

// ── SCM filter (`domain/scm-filter.ts`, #517) ────────────────────────────

/// Whether a query narrows anything (blank does not).
pub fn scm_filter_active(query: &str) -> bool {
    !query.trim().is_empty()
}

/// `filterScmEntries`: entries fuzzy-matching `query` (Quick Open's path
/// scorer), best first; ties keep git's order. A blank query keeps all.
pub fn filter_scm_entries<'a>(
    entries: Vec<&'a GitFileEntry>,
    query: &str,
) -> Vec<&'a GitFileEntry> {
    if !scm_filter_active(query) {
        return entries;
    }
    let q = query.trim();
    let mut scored: Vec<(f64, &GitFileEntry)> = entries
        .into_iter()
        .map(|e| (crate::domain::fuzzy::fuzzy_score_path(q, &e.path), e))
        .filter(|(score, _)| *score > 0.0)
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().map(|(_, e)| e).collect()
}

/// `ScmEmptyState`: what an empty list says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScmEmpty {
    None,
    Clean,
    NoMatch,
}

/// `scmEmptyState`: a filter miss only when the filter emptied the list; a
/// stale query over a clean folder still reads as clean.
pub fn scm_empty_state(pending_before: usize, visible_after: usize, query: &str) -> ScmEmpty {
    if visible_after > 0 {
        ScmEmpty::None
    } else if scm_filter_active(query) && pending_before > 0 {
        ScmEmpty::NoMatch
    } else {
        ScmEmpty::Clean
    }
}

/// `showScmFilterInput`: shown with something to filter, and always while a
/// query is live (or it could not be seen or cleared).
pub fn show_scm_filter(pending_before: usize, query: &str) -> bool {
    pending_before > 0 || scm_filter_active(query)
}

/// `statusClass` and its colours (`ScmSection.svelte`): the SCM panel's
/// status letter is the status colour mixed 75/25 with the primary text,
/// so it reads on dark and light alike; untracked reads as an addition and
/// ignored is tertiary text. The file list's chips keep the `--git-*`
/// colours instead.
pub fn scm_letter_color(
    status: GitStatusCode,
    t: &crate::domain::theme::ThemeTokens,
) -> crate::domain::theme::Rgba {
    let text = &t.status_text;
    let base = match status {
        GitStatusCode::Modified | GitStatusCode::TypeChange => text.caution,
        GitStatusCode::Added | GitStatusCode::Untracked => text.success,
        GitStatusCode::Deleted | GitStatusCode::Conflicted => text.critical,
        GitStatusCode::Renamed | GitStatusCode::Copied => text.accent,
        GitStatusCode::Ignored => return t.text_tertiary,
    };
    base.mix(t.text_primary, 75.0)
}

/// One line of the SCM panel's tree view (`buildTree` + `treeNode`): a
/// folder or a file, at its depth.
#[derive(Debug, Clone, PartialEq)]
pub enum ScmTreeRow {
    Folder {
        depth: usize,
        name: String,
        /// Repo-relative directory: its collapse key.
        dir: String,
        /// Every file under it, for the folder's actions.
        paths: Vec<String>,
        expanded: bool,
    },
    File {
        depth: usize,
        entry: GitFileEntry,
    },
}

#[derive(Default)]
struct TreeNode {
    name: String,
    dir: String,
    children: Vec<TreeNode>,
    files: Vec<GitFileEntry>,
}

impl TreeNode {
    fn paths(&self, out: &mut Vec<String>) {
        out.extend(self.files.iter().map(|f| f.path.clone()));
        for c in &self.children {
            c.paths(out);
        }
    }

    fn flatten(
        &self,
        depth: usize,
        collapsed: &std::collections::HashSet<String>,
        filter_active: bool,
        out: &mut Vec<ScmTreeRow>,
    ) {
        for child in &self.children {
            // While filtering every folder shows expanded, so no match
            // hides inside a collapsed one.
            let expanded = filter_active || !collapsed.contains(&child.dir);
            let mut paths = Vec::new();
            child.paths(&mut paths);
            out.push(ScmTreeRow::Folder {
                depth,
                name: child.name.clone(),
                dir: child.dir.clone(),
                paths,
                expanded,
            });
            if expanded {
                child.flatten(depth + 1, collapsed, filter_active, out);
            }
        }
        out.extend(self.files.iter().map(|f| ScmTreeRow::File {
            depth,
            entry: f.clone(),
        }));
    }
}

/// A section's rows grouped by folder, folders before files at each level
/// and both in the rows' order; `collapsed` folders hide what is in them.
pub fn scm_tree_rows(
    rows: &[GitFileEntry],
    collapsed: &std::collections::HashSet<String>,
    filter_active: bool,
) -> Vec<ScmTreeRow> {
    let mut root = TreeNode::default();
    for row in rows {
        let parts: Vec<&str> = row.path.split('/').filter(|p| !p.is_empty()).collect();
        let mut cursor = &mut root;
        for segment in parts.iter().take(parts.len().saturating_sub(1)) {
            let ix = match cursor.children.iter().position(|c| c.name == *segment) {
                Some(ix) => ix,
                None => {
                    let dir = if cursor.dir.is_empty() {
                        segment.to_string()
                    } else {
                        format!("{}/{segment}", cursor.dir)
                    };
                    cursor.children.push(TreeNode {
                        name: segment.to_string(),
                        dir,
                        ..TreeNode::default()
                    });
                    cursor.children.len() - 1
                }
            };
            cursor = &mut cursor.children[ix];
        }
        cursor.files.push(row.clone());
    }
    let mut out = Vec::new();
    root.flatten(0, collapsed, filter_active, &mut out);
    out
}

#[cfg(test)]
mod scm_tree_tests {
    use std::collections::HashSet;

    use super::*;
    use crate::domain::theme::{Rgba, DARK};

    fn entry(path: &str) -> GitFileEntry {
        GitFileEntry {
            path: path.into(),
            old_path: None,
            status: GitStatusCode::Modified,
        }
    }

    fn shape(rows: &[ScmTreeRow]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                ScmTreeRow::Folder {
                    depth,
                    name,
                    expanded,
                    ..
                } => format!("{depth}:{name}/{}", if *expanded { "" } else { "+" }),
                ScmTreeRow::File { depth, entry } => format!("{depth}:{}", entry.path),
            })
            .collect()
    }

    #[test]
    fn rows_group_by_folder_folders_first_and_collapse() {
        let rows = [
            entry("README.md"),
            entry("src/util.rs"),
            entry("src/ui/view.rs"),
            entry("docs/a.md"),
        ];
        let tree = scm_tree_rows(&rows, &HashSet::new(), false);
        assert_eq!(
            shape(&tree),
            [
                "0:src/",
                "1:ui/",
                "2:src/ui/view.rs",
                "1:src/util.rs",
                "0:docs/",
                "1:docs/a.md",
                "0:README.md"
            ]
        );
        match &tree[0] {
            ScmTreeRow::Folder { dir, paths, .. } => {
                assert_eq!(dir, "src");
                assert_eq!(paths, &["src/util.rs", "src/ui/view.rs"]);
            }
            other => panic!("{other:?}"),
        }
        let collapsed = HashSet::from(["src".to_string()]);
        assert_eq!(
            shape(&scm_tree_rows(&rows, &collapsed, false)),
            ["0:src/+", "0:docs/", "1:docs/a.md", "0:README.md"]
        );
        // A filter shows every folder open.
        assert_eq!(scm_tree_rows(&rows, &collapsed, true).len(), 7);
        assert!(scm_tree_rows(&[], &HashSet::new(), false).is_empty());
    }

    #[test]
    fn status_letters_mix_the_status_colour_with_the_text() {
        let t = DARK;
        let m = scm_letter_color(GitStatusCode::Modified, &t);
        assert_eq!(m, t.status_text.caution.mix(t.text_primary, 75.0));
        // A theme's `--system-caution-text` wins over `--system-caution`.
        let mut shaded = t;
        shaded.status_text.caution = Rgba::hex(0x123456);
        assert_eq!(
            scm_letter_color(GitStatusCode::Modified, &shaded),
            Rgba::hex(0x123456).mix(t.text_primary, 75.0)
        );
        assert_eq!(
            scm_letter_color(GitStatusCode::Untracked, &t),
            scm_letter_color(GitStatusCode::Added, &t),
            "untracked reads as an addition"
        );
        assert_eq!(
            scm_letter_color(GitStatusCode::Ignored, &t),
            t.text_tertiary
        );
        assert_ne!(m, t.git.modified, "not the file list's chip colour");
        let _: Rgba = m;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, status: GitStatusCode) -> GitFileEntry {
        GitFileEntry {
            path: path.into(),
            old_path: None,
            status,
        }
    }

    fn summary() -> GitStatusSummary {
        GitStatusSummary {
            is_repo: true,
            branch: Some("main".into()),
            ..Default::default()
        }
    }

    #[test]
    fn presentation_matches_the_webview_table() {
        assert_eq!(presentation(None), None);
        let m = presentation(Some(GitStatusCode::Modified)).unwrap();
        assert_eq!(
            (m.letter, m.tone, m.dimmed),
            (Some("M"), Tone::Modified, false)
        );
        let u = presentation(Some(GitStatusCode::Untracked)).unwrap();
        assert_eq!(u.letter, Some("U"));
        let ignored = presentation(Some(GitStatusCode::Ignored)).unwrap();
        assert_eq!(
            (ignored.letter, ignored.dimmed),
            (None, true),
            "no chip, dimmed"
        );
        let c = presentation(Some(GitStatusCode::Conflicted)).unwrap();
        assert_eq!((c.letter, c.emphasis), (Some("!"), true));
        assert_eq!(letter(GitStatusCode::TypeChange), "T");
        assert_eq!(from_badge(GitFileStatus::Renamed), GitStatusCode::Renamed);
    }

    #[test]
    fn row_actions_follow_the_section_and_status() {
        use RowAction::*;
        assert_eq!(
            row_actions(Section::Staged, GitStatusCode::Modified),
            [Unstage]
        );
        assert_eq!(
            row_actions(Section::Merge, GitStatusCode::Conflicted),
            [Stage]
        );
        assert_eq!(
            row_actions(Section::Changes, GitStatusCode::Modified),
            [Discard, Stage]
        );
        // Intent-to-add: Stage only (the backend refuses to discard it).
        assert_eq!(row_actions(Section::Changes, GitStatusCode::Added), [Stage]);
        assert_eq!(
            row_actions(Section::Untracked, GitStatusCode::Untracked),
            [Discard, Stage]
        );
    }

    #[test]
    fn section_discard_skips_undiscardable_rows() {
        let rows = [
            entry("a.txt", GitStatusCode::Modified),
            entry("new.txt", GitStatusCode::Added),
        ];
        assert_eq!(
            section_paths(Section::Changes, &rows, RowAction::Discard),
            ["a.txt"]
        );
        assert_eq!(
            section_paths(Section::Changes, &rows, RowAction::Stage),
            ["a.txt", "new.txt"]
        );
    }

    #[test]
    fn rows_in_dir_scopes_to_the_browsed_folder() {
        let rows = [
            entry("root.txt", GitStatusCode::Modified),
            entry("sub/a.txt", GitStatusCode::Modified),
            entry("sub/deep/b.txt", GitStatusCode::Modified),
            entry("subway.txt", GitStatusCode::Modified),
        ];
        let paths = |dir: &str| -> Vec<&str> {
            rows_in_dir(&rows, dir)
                .iter()
                .map(|r| r.path.as_str())
                .collect()
        };
        assert_eq!(paths("").len(), 4);
        assert_eq!(
            paths("sub"),
            ["sub/a.txt", "sub/deep/b.txt"],
            "no sibling prefix match"
        );
        assert_eq!(paths("sub/deep/"), ["sub/deep/b.txt"]);
        assert!(paths("missing").is_empty());
    }

    #[test]
    fn split_path_separates_dir_and_name() {
        assert_eq!(split_path("a/b/c.txt"), ("a/b", "c.txt"));
        assert_eq!(split_path("c.txt"), ("", "c.txt"));
        assert_eq!(split_path("nested/"), ("", "nested/"));
    }

    #[test]
    fn commit_admission_matches_the_store() {
        let mut s = summary();
        assert_eq!(
            commit_request(&s, "msg", false, false),
            Err("Nothing to commit \u{2014} stage some changes first".into())
        );
        s.staged.push(entry("a.txt", GitStatusCode::Modified));
        assert_eq!(
            commit_request(&s, "   ", false, false),
            Err("Commit message cannot be empty".into())
        );
        assert_eq!(
            commit_request(&s, "  fix  ", false, false),
            Ok(CommitRequest {
                message: "fix".into(),
                amend: false
            })
        );
        // Ctrl+Enter with an empty message amends.
        assert_eq!(
            commit_request(&s, "", false, true).map(|r| r.amend),
            Ok(true)
        );
        assert!(can_commit(&s, "fix", false));
        assert!(!can_commit(&s, "", false));
        s.merge.push(entry("c.txt", GitStatusCode::Conflicted));
        assert!(!can_commit(&s, "fix", true), "conflicts block even amend");
        assert_eq!(
            commit_request(&s, "fix", false, false),
            Err("Resolve 1 conflicted file(s) before committing".into())
        );
        assert!(
            !can_commit(&GitStatusSummary::default(), "x", true),
            "not a repo"
        );
    }

    #[test]
    fn branch_and_operation_labels() {
        let mut s = summary();
        assert_eq!(branch_label(&s), "main");
        s.detached = true;
        s.branch = Some("abc1234".into());
        assert_eq!(branch_label(&s), "HEAD@abc1234");
        assert_eq!(op_label("cherry_pick"), "Cherry-pick");
        assert_eq!(op_label("clean"), "");
    }

    #[test]
    fn the_scm_filter_narrows_fuzzily_and_says_why_a_list_is_empty() {
        let m = GitStatusCode::Modified;
        let rows = [
            entry("src/index.css", m),
            entry("src/App.tsx", m),
            entry("logo.svg", m),
        ];
        let all: Vec<&GitFileEntry> = rows.iter().collect();
        let paths = |v: Vec<&GitFileEntry>| v.iter().map(|e| e.path.clone()).collect::<Vec<_>>();
        assert_eq!(paths(filter_scm_entries(all.clone(), "  ")).len(), 3);
        assert_eq!(
            paths(filter_scm_entries(all.clone(), "idx")),
            ["src/index.css"]
        );
        assert!(filter_scm_entries(all, "zzzz").is_empty());
        assert_eq!(scm_empty_state(3, 0, "zzzz"), ScmEmpty::NoMatch);
        assert_eq!(
            scm_empty_state(0, 0, "logo"),
            ScmEmpty::Clean,
            "stale query, clean tree"
        );
        assert_eq!(scm_empty_state(3, 1, "logo"), ScmEmpty::None);
        assert!(show_scm_filter(0, "logo"), "a live query keeps its field");
        assert!(!show_scm_filter(0, ""));
    }
}
