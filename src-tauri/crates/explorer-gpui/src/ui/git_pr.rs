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
use crate::domain::paths::directory_key;
use crate::model::github::{PrInfo, PrRequest};
use crate::ui::app_state::AppState;

/// Repositories kept while idle and not shown by a graph; busy or uncertain
/// outcomes, and repositories a graph shows, are never evicted.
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

/// PR state by repository, keyed by [`directory_key`] (`directoryKey`), so
/// every spelling of one work tree shares its outcome.
#[derive(Default)]
pub struct GitPrs {
    repos: HashMap<String, RepoPrs>,
    /// How many graphs show each repository.
    shown: HashMap<String, usize>,
    /// When each repository was last touched, for least-recently-used
    /// eviction.
    used: HashMap<String, u64>,
    clock: u64,
}

impl Global for GitPrs {}

impl GitPrs {
    fn get(&self, root: &str) -> Option<&RepoPrs> {
        self.repos.get(&directory_key(root))
    }

    /// The repository's state, made room for by evicting the least
    /// recently used idle repositories no graph shows once [`MAX_REPOS`]
    /// are held.
    fn entry(&mut self, root: &str) -> &mut RepoPrs {
        let key = directory_key(root);
        if !self.repos.contains_key(&key) && self.repos.len() >= MAX_REPOS {
            let excess = self.repos.len() + 1 - MAX_REPOS;
            let mut idle: Vec<(u64, String)> = self
                .repos
                .iter()
                .filter(|(k, r)| !r.mutation.retained() && !self.shown.contains_key(*k))
                .map(|(k, _)| (self.used.get(k).copied().unwrap_or(0), k.clone()))
                .collect();
            idle.sort_unstable();
            for (_, k) in idle.into_iter().take(excess) {
                self.repos.remove(&k);
                self.used.remove(&k);
            }
        }
        self.clock += 1;
        self.used.insert(key.clone(), self.clock);
        self.repos.entry(key).or_default()
    }

    fn show(&mut self, root: &str) {
        *self.shown.entry(directory_key(root)).or_default() += 1;
    }

    fn hide(&mut self, root: &str) {
        let key = directory_key(root);
        if let Some(n) = self.shown.get_mut(&key) {
            *n -= 1;
            if *n == 0 {
                self.shown.remove(&key);
            }
        }
    }
}

/// The PR state of the repository at `root`.
pub fn repo(root: &str, cx: &App) -> RepoPrs {
    cx.try_global::<GitPrs>()
        .and_then(|prs| prs.get(root).cloned())
        .unwrap_or_default()
}

fn entry<'a>(root: &str, cx: &'a mut App) -> &'a mut RepoPrs {
    cx.default_global::<GitPrs>().entry(root)
}

/// A graph of `root` opened: its PR state is kept while shown.
pub fn show(root: &str, cx: &mut App) {
    cx.default_global::<GitPrs>().show(root);
}

/// Whether a graph shows `root` (its PR state is then never evicted).
pub fn shown(root: &str, cx: &App) -> bool {
    cx.try_global::<GitPrs>()
        .is_some_and(|prs| prs.shown.contains_key(&directory_key(root)))
}

/// A graph of `root` closed.
pub fn hide(root: &str, cx: &mut App) {
    if cx.has_global::<GitPrs>() {
        cx.global_mut::<GitPrs>().hide(root);
    }
}

/// Forgets a settled, certain outcome (a new dialog opens).
pub fn clear(root: &str, cx: &mut App) {
    if cx
        .try_global::<GitPrs>()
        .is_some_and(|prs| prs.get(root).is_some())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn busy(prs: &mut GitPrs, root: &str) {
        assert!(prs.entry(root).mutation.begin(false));
    }

    #[test]
    fn every_spelling_of_a_repository_shares_its_state() {
        let mut prs = GitPrs::default();
        busy(&mut prs, "/home/u/repo/");
        assert!(prs.get("/home/u/repo").is_some_and(|r| r.mutation.busy));
        busy(&mut prs, "C:\\Work\\Repo");
        assert!(prs.get("c:/work/repo/").is_some_and(|r| r.mutation.busy));
        assert!(prs.get("/home/U/repo").is_none(), "POSIX case differs");
    }

    #[test]
    fn eviction_spares_busy_and_shown_repositories() {
        let mut prs = GitPrs::default();
        busy(&mut prs, "/busy");
        prs.show("/shown/");
        prs.entry("/shown");
        for i in 0..MAX_REPOS * 2 {
            prs.entry(&format!("/idle/{i}"));
            assert!(prs.repos.len() <= MAX_REPOS, "bounded at {i}");
        }
        assert!(prs.get("/busy").is_some_and(|r| r.mutation.busy));
        assert!(prs.get("/shown").is_some(), "a graph shows it");

        prs.hide("/shown");
        for i in 0..MAX_REPOS {
            prs.entry(&format!("/later/{i}"));
        }
        assert!(prs.get("/shown").is_none(), "evictable once hidden");
        assert!(prs.get("/busy").is_some());
    }

    #[test]
    fn a_repository_stays_shown_until_its_last_graph_closes() {
        let mut prs = GitPrs::default();
        prs.show("/r");
        prs.show("/r/");
        prs.hide("/r");
        prs.entry("/r");
        for i in 0..MAX_REPOS * 2 {
            prs.entry(&format!("/idle/{i}"));
        }
        assert!(prs.get("/r").is_some(), "one graph still shows it");
        prs.hide("/r");
        prs.hide("/r"); // an extra hide is harmless
        assert!(prs.shown.is_empty());
    }
}
