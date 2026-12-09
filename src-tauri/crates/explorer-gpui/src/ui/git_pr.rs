//! GitHub PR mutations per repository (`state/git-pr-mutations.svelte.ts`,
//! ADR 0005/0006): the outcome of a create, merge or approval belongs to the
//! repository, not to the graph that started it, so a graph closed and
//! reopened while `gh` runs still shows it in progress and then its result.
//! When a mutation ends, the repository's open PRs are read again and
//! published before it stops being busy, so every graph of the repository
//! shows fresh badges with the result. Graphs observe [`GitPrs`].

use std::collections::HashMap;

use gpui_kit::{App, Global};

use crate::domain::git_pr::{PrActionKind, PrMutation, PrResult};
use crate::model::github::{PrInfo, PrRequest};
use crate::ui::app_state::AppState;

/// Repositories kept while idle and unobserved; busy or uncertain outcomes
/// are never evicted.
const MAX_REPOS: usize = 64;

/// One repository's PR state.
#[derive(Debug, Clone, Default)]
pub struct RepoPrs {
    pub mutation: PrMutation,
    /// Bumped each time [`Self::prs`] is republished after a mutation.
    pub published: u64,
    /// The open PRs read after the last mutation.
    pub prs: Vec<PrInfo>,
}

#[derive(Default)]
pub struct GitPrs {
    repos: HashMap<String, RepoPrs>,
}

impl Global for GitPrs {}

/// The PR state of the repository at `root`.
pub fn repo(root: &str, cx: &App) -> RepoPrs {
    cx.try_global::<GitPrs>()
        .and_then(|prs| prs.repos.get(root).cloned())
        .unwrap_or_default()
}

fn entry<'a>(root: &str, cx: &'a mut App) -> &'a mut RepoPrs {
    let prs = cx.default_global::<GitPrs>();
    if !prs.repos.contains_key(root) && prs.repos.len() >= MAX_REPOS {
        let idle: Vec<String> = prs
            .repos
            .iter()
            .filter(|(_, r)| !r.mutation.retained())
            .map(|(k, _)| k.clone())
            .collect();
        for key in idle.into_iter().take(prs.repos.len() + 1 - MAX_REPOS) {
            prs.repos.remove(&key);
        }
    }
    prs.repos.entry(root.to_string()).or_default()
}

/// Forgets a settled, certain outcome (a new dialog opens).
pub fn clear(root: &str, cx: &mut App) {
    if cx
        .try_global::<GitPrs>()
        .is_some_and(|prs| prs.repos.contains_key(root))
    {
        entry(root, cx).mutation.clear();
    }
}

/// Runs `request` in the repository at `root` through `AppState::github`,
/// unless a mutation runs there or the last one is uncertain and
/// `checked_retry` is not set. Returns whether it started.
pub fn run(
    root: &str,
    kind: PrActionKind,
    request: PrRequest,
    checked_retry: bool,
    cx: &mut App,
) -> bool {
    if !entry(root, cx).mutation.begin(checked_retry) {
        return false;
    }
    let github = AppState::get(cx).github.clone();
    let pr_number = request.pr_number();
    let root = root.to_string();
    let job_root = root.clone();
    let work = crate::ui::mutations::tracked(
        async move {
            let outcome = github.act(job_root.clone(), request).await;
            // Badges follow the outcome before the repository stops being
            // busy; read only once the mutation has ended.
            let prs = github.open_prs(job_root).await;
            (outcome, prs)
        },
        cx,
    );
    cx.spawn(async move |cx| {
        let (outcome, prs) = work.await;
        cx.update(|cx| {
            let repo = entry(&root, cx);
            match outcome {
                Ok(output) => repo.mutation.succeed(PrResult {
                    kind,
                    output,
                    pr_number,
                }),
                Err(failure) => repo.mutation.fail(failure.message, failure.uncertain),
            }
            repo.prs = prs;
            repo.published += 1;
        });
    })
    .detach();
    true
}
