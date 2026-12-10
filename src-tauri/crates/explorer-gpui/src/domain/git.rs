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
/// file from disk). Archive, Trash and Ignore are offered on untracked rows
/// only (`ScmSection.svelte`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAction {
    Stage,
    Unstage,
    Discard,
    Archive,
    Trash,
    Ignore,
}

impl RowAction {
    /// Stable id fragment for element ids.
    pub fn key(self) -> &'static str {
        match self {
            RowAction::Stage => "stage",
            RowAction::Unstage => "unstage",
            RowAction::Discard => "discard",
            RowAction::Archive => "archive",
            RowAction::Trash => "trash",
            RowAction::Ignore => "ignore",
        }
    }

    /// The button's tooltip on a file row (`folder`: on a tree folder).
    pub fn title(self, section: Section, folder: bool) -> String {
        let untracked = section == Section::Untracked;
        match (self, folder) {
            (RowAction::Stage, false) => "Stage".into(),
            (RowAction::Stage, true) => "Stage folder".into(),
            (RowAction::Unstage, false) => "Unstage".into(),
            (RowAction::Unstage, true) => "Unstage folder".into(),
            (RowAction::Discard, false) if untracked => "Remove file".into(),
            (RowAction::Discard, false) => "Discard changes".into(),
            (RowAction::Discard, true) if untracked => "Remove folder".into(),
            (RowAction::Discard, true) => "Discard folder changes".into(),
            (RowAction::Archive, _) => "Archive to .archive".into(),
            (RowAction::Trash, _) => trash_text("Move to Trash"),
            (RowAction::Ignore, false) => "Add to .gitignore".into(),
            (RowAction::Ignore, true) => "Add folder to .gitignore".into(),
        }
    }

    /// Discard and Remove change the working tree irrecoverably.
    pub fn destructive(self) -> bool {
        self == RowAction::Discard
    }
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

/// The actions a row offers, in display order (`ScmSection.svelte`'s
/// `fileActions`; the history button is the view's own).
pub fn row_actions(section: Section, status: GitStatusCode) -> Vec<RowAction> {
    match section {
        Section::Staged => vec![RowAction::Unstage],
        Section::Merge => vec![RowAction::Stage],
        Section::Changes | Section::Untracked => {
            let mut out = Vec::new();
            if can_discard(section, status) {
                out.push(RowAction::Discard);
            }
            if section == Section::Untracked {
                out.extend([RowAction::Archive, RowAction::Trash, RowAction::Ignore]);
            }
            out.push(RowAction::Stage);
            out
        }
    }
}

/// A tree folder's actions, in display order (`folder-actions`). Discard
/// is shown only while the folder has a discardable row (the caller checks
/// [`section_paths`]).
pub fn folder_actions(section: Section) -> &'static [RowAction] {
    match section {
        Section::Staged => &[RowAction::Unstage],
        Section::Merge => &[RowAction::Stage],
        Section::Changes => &[RowAction::Discard, RowAction::Stage],
        Section::Untracked => &[
            RowAction::Discard,
            RowAction::Archive,
            RowAction::Trash,
            RowAction::Ignore,
            RowAction::Stage,
        ],
    }
}

/// The paths a folder or section-wide action sends: a Discard skips rows
/// that cannot be discarded so one intent-to-add file does not get the
/// whole batch refused (`discardableScmPaths`).
pub fn section_paths(section: Section, rows: &[GitFileEntry], action: RowAction) -> Vec<String> {
    rows.iter()
        .filter(|r| action != RowAction::Discard || can_discard(section, r.status))
        .map(|r| r.path.clone())
        .collect()
}

/// The section header's actions, shown on hover: Stage or Unstage every
/// row of the section. Destructive actions stay on rows and folders, behind
/// their confirmation, as in the WebView (whose headers have none).
pub fn section_actions(section: Section) -> &'static [RowAction] {
    match section {
        Section::Staged => &[RowAction::Unstage],
        Section::Merge | Section::Changes | Section::Untracked => &[RowAction::Stage],
    }
}

/// "Recycle Bin" for "Trash" on Windows (`trashText`, #1919).
pub fn trash_text(text: &str) -> String {
    trash_text_for(text, cfg!(windows))
}

/// [`trash_text`] for a given platform: whole words "Trash"/"trash" only.
pub fn trash_text_for(text: &str, windows: bool) -> String {
    if !windows {
        return text.to_string();
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['T', 't']) {
        let (before, tail) = rest.split_at(at);
        out.push_str(before);
        let whole = tail.get(1..5) == Some("rash")
            && !out.chars().next_back().is_some_and(word)
            && !tail[5..].chars().next().is_some_and(word);
        if whole {
            out.push_str("Recycle Bin");
            rest = &tail[5..];
        } else {
            out.push_str(&tail[..1]);
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// One path, or "N files" (`countLabel`).
fn count_label(paths: &[String]) -> String {
    match paths {
        [one] => one.clone(),
        _ => format!("{} files", paths.len()),
    }
}

/// "N item(s)" (`itemCount`).
pub fn item_count(n: usize) -> String {
    format!("{n} item{}", if n == 1 { "" } else { "s" })
}

/// The Discard / Remove confirmation (`ScmSidebarView.svelte`): title,
/// body and the danger button's label. Untracked files are deleted from
/// disk, which the copy says (A:041).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscardPrompt {
    pub title: String,
    /// `.scm-confirm-body`: the subject and the consequence are strong.
    pub body: Vec<crate::domain::dialog::Span>,
    pub ok: &'static str,
}

pub fn discard_prompt(paths: &[String], untracked: bool) -> DiscardPrompt {
    use crate::domain::dialog::Span;
    let n = paths.len();
    let subject = count_label(paths);
    if untracked {
        DiscardPrompt {
            title: if n == 1 {
                "Remove untracked file?".into()
            } else {
                format!("Remove {n} untracked files?")
            },
            body: vec![
                Span::strong(subject),
                Span::plain(" will be "),
                Span::strong("permanently deleted from disk"),
                Span::plain(" \u{2014} this is not just an unstage and cannot be undone."),
            ],
            ok: "Remove File",
        }
    } else {
        DiscardPrompt {
            title: if n == 1 {
                "Discard change?".into()
            } else {
                format!("Discard {n} changes?")
            },
            body: vec![
                Span::plain("Working-tree changes to "),
                Span::strong(subject),
                Span::plain(" will be reverted. This cannot be undone."),
            ],
            ok: "Discard Changes",
        }
    }
}

/// The toast after a Discard / Remove (`scm-sidebar-actions.ts`).
pub fn discard_outcome(
    paths: &[String],
    untracked: bool,
    result: &Result<(), String>,
) -> (bool, String) {
    match result {
        Ok(()) if untracked => (true, format!("Removed {}", count_label(paths))),
        Ok(()) => (true, format!("Discarded changes in {}", count_label(paths))),
        Err(e) if untracked => (false, format!("Remove failed: {e}")),
        Err(e) => (false, format!("Discard failed: {e}")),
    }
}

/// A working-tree diff operation from the preview (`preview-diff-actions.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffOp {
    Stage,
    Unstage,
    Discard,
    StageHunk,
    UnstageHunk,
    DiscardHunk,
}

impl DiffOp {
    /// The failure toast's prefix: "Stage failed", "Stage hunk failed".
    pub fn label(self) -> &'static str {
        match self {
            DiffOp::Stage => "Stage",
            DiffOp::Unstage => "Unstage",
            DiffOp::Discard => "Discard",
            DiffOp::StageHunk => "Stage hunk",
            DiffOp::UnstageHunk => "Unstage hunk",
            DiffOp::DiscardHunk => "Discard hunk",
        }
    }
}

/// What the open diff does once an operation on its file landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffFollow {
    Stay,
    /// Show the file's staged (`true`) or unstaged diff instead.
    Open(bool),
    Close,
}

/// `createPreviewDiffActions`: the diff follows its file across the index,
/// so a stage never leaves an empty "unstaged" diff. A hunk operation only
/// switches sides when it exhausted the side shown; `summary` is the
/// repository-wide status after the operation.
pub fn diff_follow(op: DiffOp, path: &str, summary: &GitStatusSummary) -> DiffFollow {
    let has = |rows: &[GitFileEntry]| rows.iter().any(|e| e.path == path);
    let staged = has(&summary.staged);
    let unstaged = has(&summary.changes);
    match op {
        DiffOp::Stage if staged => DiffFollow::Open(true),
        DiffOp::Unstage if unstaged || has(&summary.untracked) => DiffFollow::Open(false),
        DiffOp::Discard => DiffFollow::Close,
        DiffOp::StageHunk if !unstaged && staged => DiffFollow::Open(true),
        DiffOp::UnstageHunk if !staged && unstaged => DiffFollow::Open(false),
        DiffOp::DiscardHunk if !unstaged => DiffFollow::Close,
        _ => DiffFollow::Stay,
    }
}

/// The in-progress operation the banner's Abort undoes (`abortByOp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpAbort {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

pub fn op_abort(op_state: &str) -> Option<OpAbort> {
    match op_state {
        "merge" => Some(OpAbort::Merge),
        "rebase" => Some(OpAbort::Rebase),
        "cherry_pick" => Some(OpAbort::CherryPick),
        "revert" => Some(OpAbort::Revert),
        _ => None,
    }
}

/// `nextScmSelection`: the row an Up/Down step selects. From no (or a
/// vanished) selection, Down starts at the first row and Up at the last;
/// otherwise it clamps at the ends.
pub fn next_scm_selection<T: PartialEq + Clone>(
    rows: &[T],
    selected: Option<&T>,
    down: bool,
) -> Option<T> {
    if rows.is_empty() {
        return None;
    }
    let at = selected.and_then(|s| rows.iter().position(|r| r == s));
    let next = match at {
        None if down => 0,
        None => rows.len() - 1,
        Some(i) if down => (i + 1).min(rows.len() - 1),
        Some(i) => i.saturating_sub(1),
    };
    rows.get(next).cloned()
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

/// `.section-header` and `.row`: 22px each (`ScmSection.svelte`).
pub const SCM_LINE: f32 = 22.;
/// `.row-list { padding: 0 4px 4px }`: the space each list (the section's,
/// and in the tree view every expanded folder's nested `.tree-list`, which
/// takes `.row-list`'s padding since that rule comes later) leaves under
/// its last line.
pub const SCM_LIST_END: f32 = 4.;

/// The heights of an SCM section's lines in design px, its header first
/// and then one per row at `depths` (all 0 in the flat list), each with
/// the space of the lists that end under it: a row closes one list for
/// every level the next row climbs, and the last row closes its own and
/// every enclosing one, the section's own included. An expanded section
/// with no rows still draws its empty list's 4px; a collapsed one is its
/// header alone.
pub fn scm_section_heights(expanded: bool, depths: &[usize]) -> Vec<f32> {
    if !expanded {
        return vec![SCM_LINE];
    }
    let header = SCM_LINE + if depths.is_empty() { SCM_LIST_END } else { 0. };
    let rows = depths.iter().enumerate().map(|(i, &depth)| {
        let closed = match depths.get(i + 1) {
            Some(&next) => depth.saturating_sub(next),
            None => depth + 1,
        };
        SCM_LINE + SCM_LIST_END * closed as f32
    });
    std::iter::once(header).chain(rows).collect()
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
    fn scm_lines_leave_each_ending_lists_padding_under_them() {
        // Collapsed: the header alone; expanded with no rows: its empty
        // list's 4px under the header.
        assert_eq!(scm_section_heights(false, &[0, 1]), vec![22.]);
        assert_eq!(scm_section_heights(true, &[]), vec![26.]);
        // Flat: the list ends under the last row.
        assert_eq!(
            scm_section_heights(true, &[0, 0, 0]),
            vec![22., 22., 22., 26.]
        );
        // src/ (src/App.svelte, src/lib/ (index.css)), README.md: the lib
        // and src lists end under index.css, the section's under README.
        assert_eq!(
            scm_section_heights(true, &[0, 1, 1, 2, 0]),
            vec![22., 22., 22., 22., 30., 26.]
        );
        // A tree ending three levels deep closes all four lists.
        assert_eq!(
            scm_section_heights(true, &[0, 1, 2, 3]),
            vec![22., 22., 22., 22., 38.]
        );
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
            [Discard, Archive, Trash, Ignore, Stage]
        );
        assert_eq!(folder_actions(Section::Changes), [Discard, Stage]);
        assert_eq!(
            section_actions(Section::Changes),
            [Stage],
            "no destructive header action"
        );
        assert_eq!(Discard.title(Section::Untracked, false), "Remove file");
        assert_eq!(
            Discard.title(Section::Changes, true),
            "Discard folder changes"
        );
        assert_eq!(
            Ignore.title(Section::Untracked, true),
            "Add folder to .gitignore"
        );
    }

    #[test]
    fn trash_reads_recycle_bin_on_windows_whole_words_only() {
        assert_eq!(trash_text_for("Move to Trash", false), "Move to Trash");
        assert_eq!(trash_text_for("Move to Trash", true), "Move to Recycle Bin");
        assert_eq!(
            trash_text_for("Move to Trash failed: trash is full", true),
            "Move to Recycle Bin failed: Recycle Bin is full"
        );
        assert_eq!(trash_text_for("Trashed trashy", true), "Trashed trashy");
        assert_eq!(trash_text_for("", true), "");
    }

    /// The confirmation copy (A:041): a Remove says the files leave the
    /// disk; a Discard says the changes are reverted.
    #[test]
    fn discard_prompts_and_outcomes_name_what_happens() {
        let one = ["src/a.txt".to_string()];
        let two = ["a".to_string(), "b".to_string()];
        let p = discard_prompt(&one, true);
        assert_eq!(p.title, "Remove untracked file?");
        assert!(crate::domain::dialog::plain(&p.body)
            .starts_with("src/a.txt will be permanently deleted from disk"));
        assert_eq!(p.ok, "Remove File");
        let p = discard_prompt(&two, false);
        assert_eq!(p.title, "Discard 2 changes?");
        assert_eq!(
            crate::domain::dialog::plain(&p.body),
            "Working-tree changes to 2 files will be reverted. This cannot be undone."
        );
        assert_eq!(p.ok, "Discard Changes");
        assert_eq!(
            discard_prompt(&two, true).title,
            "Remove 2 untracked files?"
        );
        assert_eq!(
            discard_outcome(&one, false, &Ok(())),
            (true, "Discarded changes in src/a.txt".into())
        );
        assert_eq!(
            discard_outcome(&two, true, &Err("x".into())),
            (false, "Remove failed: x".into())
        );
        assert_eq!(item_count(1), "1 item");
        assert_eq!(item_count(3), "3 items");
    }

    /// `preview-diff-actions.ts`: the diff follows its file across the
    /// index, and a hunk switches sides only when it emptied the side shown.
    #[test]
    fn the_diff_follows_its_file_after_an_operation() {
        let mut s = summary();
        s.staged = vec![entry("f", GitStatusCode::Modified)];
        assert_eq!(diff_follow(DiffOp::Stage, "f", &s), DiffFollow::Open(true));
        assert_eq!(
            diff_follow(DiffOp::StageHunk, "f", &s),
            DiffFollow::Open(true)
        );
        assert_eq!(diff_follow(DiffOp::UnstageHunk, "f", &s), DiffFollow::Stay);
        assert_eq!(diff_follow(DiffOp::DiscardHunk, "f", &s), DiffFollow::Close);
        s.changes = vec![entry("f", GitStatusCode::Modified)];
        assert_eq!(
            diff_follow(DiffOp::StageHunk, "f", &s),
            DiffFollow::Stay,
            "both sides"
        );
        assert_eq!(diff_follow(DiffOp::DiscardHunk, "f", &s), DiffFollow::Stay);
        assert_eq!(
            diff_follow(DiffOp::Unstage, "f", &s),
            DiffFollow::Open(false)
        );
        s.staged.clear();
        assert_eq!(
            diff_follow(DiffOp::UnstageHunk, "f", &s),
            DiffFollow::Open(false)
        );
        assert_eq!(
            diff_follow(DiffOp::Stage, "f", &s),
            DiffFollow::Stay,
            "the stage failed"
        );
        assert_eq!(diff_follow(DiffOp::Discard, "f", &s), DiffFollow::Close);
        s.changes.clear();
        s.untracked = vec![entry("f", GitStatusCode::Untracked)];
        assert_eq!(
            diff_follow(DiffOp::Unstage, "f", &s),
            DiffFollow::Open(false)
        );
        assert_eq!(DiffOp::StageHunk.label(), "Stage hunk");
    }

    #[test]
    fn abort_follows_the_operation_in_progress() {
        assert_eq!(op_abort("merge"), Some(OpAbort::Merge));
        assert_eq!(op_abort("rebase"), Some(OpAbort::Rebase));
        assert_eq!(op_abort("cherry_pick"), Some(OpAbort::CherryPick));
        assert_eq!(op_abort("revert"), Some(OpAbort::Revert));
        assert_eq!(op_abort("clean"), None);
    }

    /// `nextScmSelection`: Down from nothing starts at the top, Up at the
    /// bottom, and steps clamp at both ends; a vanished selection restarts.
    #[test]
    fn arrow_keys_step_and_clamp_the_selection() {
        let rows = ["a", "b", "c"];
        assert_eq!(next_scm_selection(&rows, None, true), Some("a"));
        assert_eq!(next_scm_selection(&rows, None, false), Some("c"));
        assert_eq!(next_scm_selection(&rows, Some(&"a"), true), Some("b"));
        assert_eq!(next_scm_selection(&rows, Some(&"c"), true), Some("c"));
        assert_eq!(next_scm_selection(&rows, Some(&"a"), false), Some("a"));
        assert_eq!(next_scm_selection(&rows, Some(&"gone"), false), Some("c"));
        assert_eq!(next_scm_selection::<&str>(&[], None, true), None);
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
