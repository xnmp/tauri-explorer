//! The one process-wide Git network operation (`state/git-graph-refresh.ts`
//! `runGitNetworkOperation`, #528, ADR 0006): a fetch, pull or push that a
//! graph banner shows and a Cancel button stops.
//!
//! Only one runs at a time; a second is refused with "Git {label} is already
//! running". A pull's fast-forward phase is not cancellable: the platform
//! reports it, the banner turns to "Finishing Git pull…" and the Cancel
//! button goes, even if a cancel was already requested (the local
//! fast-forward is never interrupted, so a late cancel still yields the pull
//! and its undo receipt).

/// The running operation, as its banner shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkOperation {
    /// The platform cancellation id (`git_actions::cancel_git_network_operation`).
    pub task_id: u64,
    /// The repository root it runs in: only graphs of that repository show it.
    pub repo: String,
    /// "fetch", "pull" or "push to {remote}".
    pub label: String,
    /// Whether cancelling still stops it.
    pub cancellable: bool,
    /// A cancel was sent and the operation has not ended yet.
    pub cancelling: bool,
}

/// The label of a remote-branch delete (`git push <remote> --delete`).
pub fn push_label(remote: &str) -> String {
    format!("push to {remote}")
}

/// The post-checkout pull offer (#377): "The remote is ahead of '{branch}'
/// by {n} commit(s). Pull now?"
pub fn pull_offer_text(branch: &str, behind: usize) -> String {
    let plural = if behind == 1 { "" } else { "s" };
    format!("The remote is ahead of '{branch}' by {behind} commit{plural}. Pull now?")
}

/// Starts `label` in `repo` unless another operation runs.
pub fn admit(
    active: Option<&NetworkOperation>,
    task_id: u64,
    repo: &str,
    label: &str,
) -> Result<NetworkOperation, String> {
    if let Some(running) = active {
        return Err(format!("Git {} is already running", running.label));
    }
    Ok(NetworkOperation {
        task_id,
        repo: repo.to_string(),
        label: label.to_string(),
        cancellable: true,
        cancelling: false,
    })
}

impl NetworkOperation {
    /// The banner's text.
    pub fn banner(&self) -> String {
        if self.cancellable {
            format!("Git {} in progress\u{2026}", self.label)
        } else {
            format!("Finishing Git {}\u{2026}", self.label)
        }
    }

    /// The Cancel button's accessible name.
    pub fn cancel_label(&self) -> String {
        format!("Cancel {}", self.label)
    }

    /// The Cancel button's caption.
    pub fn cancel_caption(&self) -> &'static str {
        if self.cancelling {
            "Cancelling\u{2026}"
        } else {
            "Cancel"
        }
    }

    /// Whether the banner offers Cancel at all.
    pub fn shows_cancel(&self) -> bool {
        self.cancellable
    }

    /// A phase event for `task_id`: a stale id changes nothing; leaving the
    /// cancellable phase also clears a pending cancel (it can no longer act).
    pub fn with_phase(&self, task_id: u64, cancellable: bool) -> NetworkOperation {
        if task_id != self.task_id {
            return self.clone();
        }
        NetworkOperation {
            cancellable,
            cancelling: cancellable && self.cancelling,
            ..self.clone()
        }
    }

    /// Cancel pressed: the id to cancel, once, while cancelling can still
    /// act; `None` when it cannot or a cancel is already on its way.
    pub fn request_cancel(&mut self) -> Option<u64> {
        if !self.cancellable || self.cancelling {
            return None;
        }
        self.cancelling = true;
        Some(self.task_id)
    }
}

/// Whether an operation's error is its cancellation (the platform's
/// `NETWORK_CANCELLED` and `REMOTE_DELETE_CANCELLED`): shown as information,
/// not as a failure.
pub fn is_cancellation(message: &str) -> bool {
    message
        .to_ascii_lowercase()
        .contains("git network operation cancelled")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(label: &str) -> NetworkOperation {
        admit(None, 7, "/r", label).unwrap()
    }

    #[test]
    fn a_second_operation_is_refused_while_one_runs() {
        let fetch = running("fetch");
        assert_eq!(
            admit(Some(&fetch), 8, "/other", "pull"),
            Err("Git fetch is already running".into())
        );
        let push = running(&push_label("origin"));
        assert_eq!(
            admit(Some(&push), 9, "/r", "fetch"),
            Err("Git push to origin is already running".into())
        );
    }

    #[test]
    fn banner_and_cancel_follow_the_phase() {
        let mut pull = running("pull");
        assert_eq!(pull.banner(), "Git pull in progress\u{2026}");
        assert_eq!(pull.cancel_label(), "Cancel pull");
        assert_eq!(pull.cancel_caption(), "Cancel");
        assert!(pull.shows_cancel());

        assert_eq!(pull.request_cancel(), Some(7));
        assert_eq!(pull.cancel_caption(), "Cancelling\u{2026}");
        assert_eq!(pull.request_cancel(), None, "one cancel per operation");

        // The late fast-forward phase: no Cancel, finishing text, the
        // pending cancel dropped.
        let finishing = pull.with_phase(7, false);
        assert_eq!(finishing.banner(), "Finishing Git pull\u{2026}");
        assert!(!finishing.shows_cancel());
        assert!(!finishing.cancelling);
        let mut finishing = finishing;
        assert_eq!(finishing.request_cancel(), None);
    }

    #[test]
    fn the_pull_offer_counts_commits() {
        assert_eq!(
            pull_offer_text("main", 1),
            "The remote is ahead of 'main' by 1 commit. Pull now?"
        );
        assert_eq!(
            pull_offer_text("feat/x", 3),
            "The remote is ahead of 'feat/x' by 3 commits. Pull now?"
        );
    }

    #[test]
    fn a_stale_phase_event_changes_nothing() {
        let pull = running("pull");
        assert_eq!(pull.with_phase(8, false), pull);
    }

    #[test]
    fn cancellation_errors_are_recognised_case_insensitively() {
        assert!(is_cancellation("git network operation cancelled"));
        assert!(is_cancellation(
            "Git network operation cancelled; remote branch may already have been deleted"
        ));
        assert!(!is_cancellation("fatal: could not read from remote"));
        assert!(!is_cancellation(""));
    }

    #[test]
    fn the_platform_cancellation_messages_are_recognised() {
        assert!(is_cancellation(
            explorer_platform::git_graph_ops::NETWORK_CANCELLED
        ));
        assert!(is_cancellation(
            explorer_platform::git_graph_ops::REMOTE_DELETE_CANCELLED
        ));
    }
}
