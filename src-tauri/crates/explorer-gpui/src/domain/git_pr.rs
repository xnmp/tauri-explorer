//! The commit graph's GitHub PR presentation and mutation state
//! (`domain/git-graph.ts` PR helpers, `domain/git-graph-create-pr.ts`,
//! `state/git-pr-mutations.svelte.ts`, `state/git-graph-pr-dialog.svelte.ts`;
//! #448, #459, #468, #521, #1082, #1847).

use std::collections::HashMap;

use crate::domain::format::compact_relative_time;

/// A PR badge's CI colour (`ciClassFor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ci {
    Success,
    Failure,
    Pending,
}

impl Ci {
    pub fn parse(status: Option<&str>) -> Option<Ci> {
        match status? {
            "success" => Some(Ci::Success),
            "failure" => Some(Ci::Failure),
            "pending" => Some(Ci::Pending),
            _ => None,
        }
    }
}

/// How a PR badge looks (`prBadgePresentation`): a draft takes no CI colour;
/// an approved PR shows ✓ and one with changes requested ±; a positive
/// comment count shows "🗨 n".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrBadge {
    pub ci: Option<Ci>,
    pub review_glyph: Option<&'static str>,
    pub comment_count: Option<u64>,
}

pub fn pr_badge(
    draft: bool,
    ci_status: Option<&str>,
    review_decision: Option<&str>,
    comment_count: Option<u64>,
) -> PrBadge {
    PrBadge {
        ci: if draft { None } else { Ci::parse(ci_status) },
        review_glyph: match review_decision {
            Some("approved") => Some("\u{2713}"),
            Some("changes_requested") => Some("\u{b1}"),
            _ => None,
        },
        comment_count: comment_count.filter(|n| *n > 0),
    }
}

/// The badge's label: "⇄ #n".
pub fn pr_badge_label(number: u64) -> String {
    format!("\u{21c4} #{number}")
}

/// The dropdown's CI line (`ciStatusLabel`); `None` omits it.
pub fn ci_status_label(status: Option<&str>) -> Option<&'static str> {
    match Ci::parse(status)? {
        Ci::Success => Some("Checks passing"),
        Ci::Failure => Some("Checks failing"),
        Ci::Pending => Some("Checks pending"),
    }
}

/// The dropdown's review line (`reviewDecisionLabel`); `None` omits it.
pub fn review_decision_label(decision: Option<&str>) -> Option<&'static str> {
    match decision? {
        "approved" => Some("Approved"),
        "changes_requested" => Some("Changes requested"),
        "review_required" => Some("Review required"),
        _ => None,
    }
}

/// The trimmed PR body, or `None` when there is nothing to show.
pub fn pr_description(body: Option<&str>) -> Option<String> {
    let trimmed = body?.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// "5d" for an ISO-8601 instant `now_ms` follows; `None` when malformed.
pub fn relative_time_from(created_at: Option<&str>, now_ms: i64) -> Option<String> {
    let then = chrono::DateTime::parse_from_rfc3339(created_at?).ok()?;
    Some(compact_relative_time(now_ms - then.timestamp_millis()))
}

/// One comment as the dropdown shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailComment {
    /// The author, or "(unknown)" for a deleted account.
    pub author: String,
    pub time: Option<String>,
    pub body: String,
}

/// The dropdown's comments (`prDetailComments`): author fallback, relative
/// time, trimmed bodies; empty bodies dropped.
pub fn detail_comments<'a>(
    comments: impl IntoIterator<Item = (Option<&'a str>, Option<&'a str>, &'a str)>,
    now_ms: i64,
) -> Vec<DetailComment> {
    comments
        .into_iter()
        .filter_map(|(author, created_at, body)| {
            let body = body.trim();
            (!body.is_empty()).then(|| DetailComment {
                author: author
                    .map(str::trim)
                    .filter(|a| !a.is_empty())
                    .unwrap_or("(unknown)")
                    .to_string(),
                time: relative_time_from(created_at, now_ms),
                body: body.to_string(),
            })
        })
        .collect()
}

/// A review comment's anchor: "path:line", "path", or nothing.
pub fn thread_anchor(path: Option<&str>, line: Option<u64>) -> Option<String> {
    let path = path?;
    Some(match line {
        Some(line) => format!("{path}:{line}"),
        None => path.to_string(),
    })
}

/// Open PRs by head branch (`indexPrsByBranch`): when several share a
/// branch, the lowest number wins.
pub fn index_by_branch<T>(
    prs: impl IntoIterator<Item = T>,
    head: impl Fn(&T) -> &str,
    number: impl Fn(&T) -> u64,
) -> HashMap<String, T> {
    let mut by_branch: HashMap<String, T> = HashMap::new();
    for pr in prs {
        let keep = by_branch
            .get(head(&pr))
            .is_none_or(|existing| number(&pr) < number(existing));
        if keep {
            by_branch.insert(head(&pr).to_string(), pr);
        }
    }
    by_branch
}

/// The `owner/name` of a PR's `https://github.com/owner/name/pull/n` page
/// (`prRepositorySlug`); `None` for any other URL.
pub fn pr_repository_slug(html_url: &str, number: u64) -> Option<String> {
    let rest = html_url.strip_prefix("https://github.com/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    let valid = parts.len() == 4
        && !parts[0].is_empty()
        && !parts[1].is_empty()
        && parts[2] == "pull"
        && parts[3] == number.to_string()
        && !parts[0].contains(['@', ':', '?', '#'])
        && !parts[1].contains(['@', ':', '?', '#']);
    valid.then(|| format!("{}/{}", parts[0], parts[1]))
}

/// The "Create pull request…" entry of a branch menu (`createPrMenuItem`):
/// only a menu scoped to a local branch offers it; disabled, with its reason,
/// while a PR action runs or when the branch already has an open PR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatePrItem {
    pub branch: String,
    pub disabled: Option<String>,
}

pub fn create_pr_item(
    scoped_branch: Option<&str>,
    action_busy: bool,
    open_pr: Option<u64>,
) -> Option<CreatePrItem> {
    let branch = scoped_branch?.to_string();
    let disabled = if action_busy {
        Some("A GitHub PR action is in progress".to_string())
    } else {
        open_pr.map(|n| format!("PR #{n} is already open"))
    };
    Some(CreatePrItem { branch, disabled })
}

/// Which PR action a dialog confirms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrActionKind {
    Create,
    Merge,
    Approve,
}

impl PrActionKind {
    pub fn title(self) -> &'static str {
        match self {
            PrActionKind::Create => "Create pull request",
            PrActionKind::Merge => "Merge pull request",
            PrActionKind::Approve => "Approve pull request",
        }
    }

    pub fn button(self) -> &'static str {
        match self {
            PrActionKind::Create => "Create PR",
            PrActionKind::Merge => "Merge PR",
            PrActionKind::Approve => "Approve PR",
        }
    }
}

/// A completed PR action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrResult {
    pub kind: PrActionKind,
    pub output: String,
    pub pr_number: Option<u64>,
}

impl PrResult {
    /// The status strip's report. A merge is "requested" (GitHub may queue
    /// it), never claimed as merged.
    pub fn status(&self) -> String {
        let n = self.pr_number.unwrap_or_default();
        match self.kind {
            PrActionKind::Create => format!("PR created: {}", self.output),
            PrActionKind::Merge => {
                format!("Merge requested for PR #{n}; GitHub may queue it.")
            }
            PrActionKind::Approve => format!("PR #{n} approved"),
        }
    }
}

/// One repository's PR mutation outcome (`git-pr-mutations.svelte.ts`):
/// owned per repository so it outlives the graph that started it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrMutation {
    pub busy: bool,
    pub error: Option<String>,
    pub result: Option<PrResult>,
    /// The last failure may have been applied by GitHub.
    pub uncertain: bool,
}

impl PrMutation {
    /// Starts a mutation unless one runs, or the last one is uncertain and
    /// the user has not confirmed they checked GitHub.
    pub fn begin(&mut self, checked_retry: bool) -> bool {
        if self.busy || (self.uncertain && !checked_retry) {
            return false;
        }
        *self = PrMutation {
            busy: true,
            ..PrMutation::default()
        };
        true
    }

    pub fn succeed(&mut self, result: PrResult) {
        *self = PrMutation {
            result: Some(result),
            ..PrMutation::default()
        };
    }

    pub fn fail(&mut self, message: String, uncertain: bool) {
        *self = PrMutation {
            error: Some(message),
            uncertain,
            ..PrMutation::default()
        };
    }

    /// Forgets a settled, certain outcome (opening a new dialog).
    pub fn clear(&mut self) {
        if !self.busy && !self.uncertain {
            self.error = None;
            self.result = None;
        }
    }

    /// Whether this outcome must outlive an unobserved, idle repository.
    pub fn retained(&self) -> bool {
        self.busy || self.uncertain
    }

    /// The status strip's line, when it shows one: progress, else the result.
    pub fn status(&self) -> Option<String> {
        if self.busy {
            return Some("GitHub PR action in progress\u{2026}".into());
        }
        self.result.as_ref().map(PrResult::status)
    }
}

/// Whether a PR dialog's submit is refused: while busy, after an uncertain
/// failure until the user confirms they checked GitHub, and for a create
/// until title and base are filled.
pub fn submit_blocked(
    mutation: &PrMutation,
    retry_acknowledged: bool,
    kind: PrActionKind,
    title: &str,
    base: &str,
) -> bool {
    mutation.busy
        || (mutation.uncertain && !retry_acknowledged)
        || (kind == PrActionKind::Create && (title.trim().is_empty() || base.trim().is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badges_follow_ci_review_and_comments_and_drafts_take_no_ci_colour() {
        assert_eq!(
            pr_badge(false, Some("failure"), Some("approved"), Some(3)),
            PrBadge {
                ci: Some(Ci::Failure),
                review_glyph: Some("\u{2713}"),
                comment_count: Some(3)
            }
        );
        let draft = pr_badge(true, Some("success"), Some("changes_requested"), Some(0));
        assert_eq!(draft.ci, None);
        assert_eq!(draft.review_glyph, Some("\u{b1}"));
        assert_eq!(draft.comment_count, None);
        assert_eq!(pr_badge(false, Some("weird"), None, None).ci, None);
        assert_eq!(pr_badge_label(15), "\u{21c4} #15");
    }

    #[test]
    fn dropdown_lines_omit_unknown_states() {
        assert_eq!(ci_status_label(Some("pending")), Some("Checks pending"));
        assert_eq!(ci_status_label(None), None);
        assert_eq!(
            review_decision_label(Some("review_required")),
            Some("Review required")
        );
        assert_eq!(review_decision_label(Some("")), None);
        assert_eq!(pr_description(Some("  \n ")), None);
        assert_eq!(pr_description(Some(" body \n")), Some("body".into()));
        assert_eq!(pr_description(None), None);
    }

    #[test]
    fn comments_fall_back_to_unknown_authors_and_drop_empty_bodies() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-01-10T00:00:00Z")
            .unwrap()
            .timestamp_millis();
        let shown = detail_comments(
            [
                (Some("ana"), Some("2026-01-05T00:00:00Z"), " Nice work \n"),
                (None, Some("not a date"), "orphan"),
                (Some("  "), None, "blank author"),
                (Some("bo"), Some("2026-01-09T00:00:00Z"), "   "),
            ],
            now,
        );
        assert_eq!(
            shown,
            vec![
                DetailComment {
                    author: "ana".into(),
                    time: Some("5d".into()),
                    body: "Nice work".into()
                },
                DetailComment {
                    author: "(unknown)".into(),
                    time: None,
                    body: "orphan".into()
                },
                DetailComment {
                    author: "(unknown)".into(),
                    time: None,
                    body: "blank author".into()
                },
            ]
        );
        assert_eq!(
            relative_time_from(Some("2026-01-11T00:00:00Z"), now),
            Some("now".into())
        );
    }

    #[test]
    fn thread_anchors_name_path_and_line() {
        assert_eq!(
            thread_anchor(Some("src/a.rs"), Some(42)),
            Some("src/a.rs:42".into())
        );
        assert_eq!(
            thread_anchor(Some("src/a.rs"), None),
            Some("src/a.rs".into())
        );
        assert_eq!(thread_anchor(None, Some(1)), None);
    }

    #[test]
    fn the_lowest_pr_number_wins_a_branch() {
        let index = index_by_branch(
            vec![("feat", 9u64), ("feat", 4), ("main", 2), ("feat", 7)],
            |p| p.0,
            |p| p.1,
        );
        assert_eq!(index["feat"].1, 4);
        assert_eq!(index["main"].1, 2);
        assert_eq!(index.len(), 2);
    }

    #[test]
    fn repository_slugs_come_only_from_github_pull_urls() {
        assert_eq!(
            pr_repository_slug("https://github.com/o/r/pull/15", 15),
            Some("o/r".into())
        );
        assert_eq!(
            pr_repository_slug("https://github.com/o/r/pull/16", 15),
            None
        );
        assert_eq!(
            pr_repository_slug("http://github.com/o/r/pull/15", 15),
            None
        );
        assert_eq!(pr_repository_slug("https://evil.com/o/r/pull/15", 15), None);
        assert_eq!(
            pr_repository_slug("https://github.com/o/r/issues/15", 15),
            None
        );
        assert_eq!(
            pr_repository_slug("https://github.com/o/r/pull/15/files", 15),
            None
        );
        assert_eq!(
            pr_repository_slug("https://github.com//r/pull/15", 15),
            None
        );
        assert_eq!(pr_repository_slug("", 15), None);
    }

    #[test]
    fn create_is_offered_only_for_a_branch_and_explains_why_it_is_disabled() {
        assert_eq!(create_pr_item(None, false, None), None);
        assert_eq!(
            create_pr_item(Some("release"), false, None),
            Some(CreatePrItem {
                branch: "release".into(),
                disabled: None
            })
        );
        assert_eq!(
            create_pr_item(Some("feature"), false, Some(7))
                .unwrap()
                .disabled,
            Some("PR #7 is already open".into())
        );
        assert_eq!(
            create_pr_item(Some("feature"), true, Some(7))
                .unwrap()
                .disabled,
            Some("A GitHub PR action is in progress".into())
        );
    }

    fn approved() -> PrResult {
        PrResult {
            kind: PrActionKind::Approve,
            output: String::new(),
            pr_number: Some(15),
        }
    }

    #[test]
    fn a_mutation_runs_once_at_a_time_and_an_uncertain_one_needs_a_checked_retry() {
        let mut m = PrMutation::default();
        assert!(m.begin(false));
        assert_eq!(
            m.status(),
            Some("GitHub PR action in progress\u{2026}".into())
        );
        assert!(!m.begin(true), "busy");
        m.fail("GitHub may have applied this".into(), true);
        assert!(m.retained());
        m.clear();
        assert_eq!(
            m.error.as_deref(),
            Some("GitHub may have applied this"),
            "kept"
        );
        assert!(!m.begin(false), "uncertain until checked");
        assert!(m.begin(true));
        m.succeed(approved());
        assert_eq!(m.status(), Some("PR #15 approved".into()));
        assert!(!m.retained());
        m.clear();
        assert_eq!(m, PrMutation::default());
    }

    #[test]
    fn statuses_never_claim_a_merge_happened() {
        let merge = PrResult {
            kind: PrActionKind::Merge,
            output: "queued".into(),
            pr_number: Some(15),
        };
        assert_eq!(
            merge.status(),
            "Merge requested for PR #15; GitHub may queue it."
        );
        assert!(!merge.status().contains("merged"));
        let create = PrResult {
            kind: PrActionKind::Create,
            output: "https://github.com/o/r/pull/99".into(),
            pr_number: None,
        };
        assert_eq!(
            create.status(),
            "PR created: https://github.com/o/r/pull/99"
        );
    }

    #[test]
    fn submit_needs_title_and_base_for_a_create_and_a_check_after_uncertainty() {
        let idle = PrMutation::default();
        assert!(submit_blocked(
            &idle,
            false,
            PrActionKind::Create,
            " ",
            "main"
        ));
        assert!(submit_blocked(&idle, false, PrActionKind::Create, "t", ""));
        assert!(!submit_blocked(
            &idle,
            false,
            PrActionKind::Create,
            "t",
            "main"
        ));
        assert!(!submit_blocked(&idle, false, PrActionKind::Approve, "", ""));
        let uncertain = PrMutation {
            uncertain: true,
            ..PrMutation::default()
        };
        assert!(submit_blocked(
            &uncertain,
            false,
            PrActionKind::Approve,
            "",
            ""
        ));
        assert!(!submit_blocked(
            &uncertain,
            true,
            PrActionKind::Approve,
            "",
            ""
        ));
    }
}
