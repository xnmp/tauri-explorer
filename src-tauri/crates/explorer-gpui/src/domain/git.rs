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
}
