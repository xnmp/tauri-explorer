//! GitHub for the commit graph (#448, #459, #521, #1082, #1847): open PRs
//! for its badges, the repository identity a create dialog confirms, PR
//! mutations and failed-CI checks with their logs. [`Platform`] is the shared
//! `explorer_platform::github` (its TTL cache, cross-window mutation
//! admission and uncertain-outcome errors); the app installs it at startup
//! (`ui::run`). Tests install a fake: nothing here may reach GitHub or run
//! the user's `gh` from a test.

use std::future::Future;
use std::pin::Pin;

use explorer_platform::error::AppError;
use explorer_platform::github as platform;
pub use explorer_platform::github::{
    FailedCiCheck, PrComment, PrInfo, PrReviewComment, PrReviewThread,
};

use crate::model::platform::spawn;

pub type Reply<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// How "Merge PR" merges (`gh pr merge --squash|--merge|--rebase`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeMethod {
    Squash,
    Merge,
    Rebase,
}

impl MergeMethod {
    pub const ALL: [MergeMethod; 3] =
        [MergeMethod::Squash, MergeMethod::Merge, MergeMethod::Rebase];

    /// The dialog's option label.
    pub fn label(self) -> &'static str {
        match self {
            MergeMethod::Squash => "Squash",
            MergeMethod::Merge => "Merge commit",
            MergeMethod::Rebase => "Rebase",
        }
    }
}

/// A PR mutation, with the repository identity the dialog showed (the
/// platform rechecks it against the repository before spawning `gh`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrRequest {
    Create {
        repo_slug: String,
        head_branch: String,
        title: String,
        body: String,
        base: String,
    },
    Merge {
        repo_slug: String,
        pr_number: u64,
        method: MergeMethod,
    },
    Approve {
        repo_slug: String,
        pr_number: u64,
    },
}

impl PrRequest {
    pub fn repo_slug(&self) -> &str {
        match self {
            PrRequest::Create { repo_slug, .. }
            | PrRequest::Merge { repo_slug, .. }
            | PrRequest::Approve { repo_slug, .. } => repo_slug,
        }
    }

    pub fn pr_number(&self) -> Option<u64> {
        match self {
            PrRequest::Create { .. } => None,
            PrRequest::Merge { pr_number, .. } | PrRequest::Approve { pr_number, .. } => {
                Some(*pr_number)
            }
        }
    }

    fn into_platform(self) -> platform::PrAction {
        match self {
            PrRequest::Create {
                repo_slug,
                head_branch,
                title,
                body,
                base,
            } => platform::PrAction::Create {
                repo_slug,
                head_branch,
                title,
                body,
                base,
            },
            PrRequest::Merge {
                repo_slug,
                pr_number,
                method,
            } => platform::PrAction::Merge {
                repo_slug,
                pr_number,
                method: match method {
                    MergeMethod::Squash => platform::PrMergeMethod::Squash,
                    MergeMethod::Merge => platform::PrMergeMethod::Merge,
                    MergeMethod::Rebase => platform::PrMergeMethod::Rebase,
                },
            },
            PrRequest::Approve {
                repo_slug,
                pr_number,
            } => platform::PrAction::Approve {
                repo_slug,
                pr_number,
            },
        }
    }
}

/// A failed PR mutation. `uncertain`: GitHub may have applied it (the
/// platform's `pr_mutation_uncertain`), so a retry needs the user to check
/// GitHub first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrFailure {
    pub message: String,
    pub uncertain: bool,
}

impl From<AppError> for PrFailure {
    fn from(error: AppError) -> Self {
        let uncertain =
            matches!(&error, AppError::Service { code, .. } if code == "pr_mutation_uncertain");
        PrFailure {
            message: error.to_string(),
            uncertain,
        }
    }
}

/// The graph's GitHub service.
pub trait GitHub: Send + Sync {
    /// Open PRs of the repository at `root`; empty when it has no GitHub
    /// remote, offline or rate-limited (the platform degrades, never fails).
    fn open_prs(&self, root: String) -> Reply<Vec<PrInfo>>;
    /// The `owner/name` a create dialog confirms.
    fn repo_slug(&self, root: String) -> Reply<Result<String, String>>;
    /// Runs a PR mutation; its output (a created PR's URL) on success.
    fn act(&self, root: String, request: PrRequest) -> Reply<Result<String, PrFailure>>;
    fn failed_checks(
        &self,
        root: String,
        pr_number: u64,
    ) -> Reply<Result<Vec<FailedCiCheck>, String>>;
    /// The failed output of one Actions job.
    fn check_log(&self, root: String, check: FailedCiCheck) -> Reply<Result<String, String>>;
}

/// The shared platform service.
pub struct Platform;

impl GitHub for Platform {
    fn open_prs(&self, root: String) -> Reply<Vec<PrInfo>> {
        let work = spawn(platform::git_open_prs(root));
        Box::pin(async move { work.await.unwrap_or_default() })
    }

    fn repo_slug(&self, root: String) -> Reply<Result<String, String>> {
        let work = spawn(platform::git_pr_context(root));
        Box::pin(async move {
            work.await
                .map(|context| context.repo_slug)
                .map_err(|e| e.to_string())
        })
    }

    fn act(&self, root: String, request: PrRequest) -> Reply<Result<String, PrFailure>> {
        let work = spawn(platform::git_pr_action(root, request.into_platform()));
        Box::pin(async move { work.await.map_err(PrFailure::from) })
    }

    fn failed_checks(
        &self,
        root: String,
        pr_number: u64,
    ) -> Reply<Result<Vec<FailedCiCheck>, String>> {
        let work = spawn(platform::git_failed_ci_checks(root, pr_number));
        Box::pin(async move { work.await.map_err(|e| e.to_string()) })
    }

    fn check_log(&self, root: String, check: FailedCiCheck) -> Reply<Result<String, String>> {
        let work = spawn(platform::git_failed_ci_check_log(root, check));
        Box::pin(async move { work.await.map(|log| log.log).map_err(|e| e.to_string()) })
    }
}

/// No GitHub: no badges, and every request refused. The default until the
/// app installs [`Platform`], so a test never reaches GitHub by accident.
pub struct Offline;

const OFFLINE: &str = "GitHub is not available";

impl GitHub for Offline {
    fn open_prs(&self, _: String) -> Reply<Vec<PrInfo>> {
        Box::pin(async { Vec::new() })
    }

    fn repo_slug(&self, _: String) -> Reply<Result<String, String>> {
        Box::pin(async { Err(OFFLINE.to_string()) })
    }

    fn act(&self, _: String, _: PrRequest) -> Reply<Result<String, PrFailure>> {
        Box::pin(async {
            Err(PrFailure {
                message: OFFLINE.into(),
                uncertain: false,
            })
        })
    }

    fn failed_checks(&self, _: String, _: u64) -> Reply<Result<Vec<FailedCiCheck>, String>> {
        Box::pin(async { Err(OFFLINE.to_string()) })
    }

    fn check_log(&self, _: String, _: FailedCiCheck) -> Reply<Result<String, String>> {
        Box::pin(async { Err(OFFLINE.to_string()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_platform_uncertain_code_marks_a_failure_uncertain() {
        let uncertain = PrFailure::from(AppError::Service {
            code: "pr_mutation_uncertain".into(),
            message: "GitHub may have applied this PR action".into(),
        });
        assert!(uncertain.uncertain);
        assert_eq!(uncertain.message, "GitHub may have applied this PR action");
        let busy = PrFailure::from(AppError::Service {
            code: "pr_mutation_busy".into(),
            message: "busy".into(),
        });
        assert!(!busy.uncertain);
        assert!(!PrFailure::from(AppError::Other("gh missing".into())).uncertain);
    }

    #[test]
    fn requests_name_their_repository_and_pr() {
        let merge = PrRequest::Merge {
            repo_slug: "o/r".into(),
            pr_number: 15,
            method: MergeMethod::Rebase,
        };
        assert_eq!(merge.repo_slug(), "o/r");
        assert_eq!(merge.pr_number(), Some(15));
        assert!(matches!(
            merge.into_platform(),
            platform::PrAction::Merge {
                pr_number: 15,
                method: platform::PrMergeMethod::Rebase,
                ..
            }
        ));
    }
}
