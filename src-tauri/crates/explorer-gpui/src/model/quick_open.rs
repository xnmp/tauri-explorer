//! Quick Open search: a recursive walk from the active pane's directory
//! scored like the WebView shell (`src-tauri/src/search.rs` backend score +
//! `domain/quick-open-ranking.ts` re-rank).
//!
//! The backend's `search.rs` is Tauri-coupled (AppHandle event emission);
//! this walker reproduces its skip and scoring rules until Stage A adds an
//! event-sink seam and this calls it directly.

use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::domain::fuzzy::{filename_match_score, fuzzy_score, fuzzy_score_path};
use crate::domain::wire;
use crate::model::store::RecentEntry;

pub const RESULT_LIMIT: usize = 20;
/// Trailing debounce before the recursive walk (`QUICK_OPEN_SEARCH_DEBOUNCE_MS`,
/// #600). Local history matches render on every keystroke.
pub const SEARCH_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(150);
const HARD_SKIP_DIRS: &[&str] = &[
    ".git",
    ".svn",
    ".hg",
    "__pycache__",
    ".cache",
    ".npm",
    ".cargo",
    ".idea",
    ".vscode",
];
const DEFERRED_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "build",
    "dist",
    "out",
    ".venv",
    "venv",
];
const DEFERRED_PENALTY: f64 = 40.0;
const DEFERRED_SCAN_CAP: usize = 200_000;
const MAIN_SCAN_CAP: usize = 500_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub score: f64,
}

fn backend_score(
    query: &str,
    name: &str,
    rel: &str,
    depth: usize,
    is_dir: bool,
    deferred: bool,
) -> Option<f64> {
    let fuzzy = fuzzy_score(query, name);
    let q = query.to_lowercase();
    let base = if fuzzy > 0.0 {
        fuzzy
    } else if name.to_lowercase().contains(&q) || rel.to_lowercase().contains(&q) {
        1.0
    } else {
        return None;
    };
    let depth_bonus = (50.0 - 5.0 * (depth.max(1) - 1) as f64).max(0.0);
    let mut score = base + depth_bonus + if is_dir { 30.0 } else { 0.0 };
    if deferred && !name.eq_ignore_ascii_case(query) {
        score -= DEFERRED_PENALTY;
    }
    Some(score)
}

/// Searches under `root`; `frecency(path)` supplies the re-rank boost.
/// Stops early when `cancel` is set (a newer keystroke superseded it).
pub fn search(
    root: &Path,
    query: &str,
    frecency: impl Fn(&str) -> f64,
    cancel: &AtomicBool,
) -> Vec<Hit> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let query_lower = query.to_lowercase();
    let mut hits: Vec<Hit> = Vec::new();
    let mut deferred = VecDeque::new();
    let ctx = Walk {
        root,
        query,
        query_lower: &query_lower,
        frecency: &frecency,
        cancel,
    };
    ctx.run(
        VecDeque::from([(root.to_path_buf(), 1)]),
        MAIN_SCAN_CAP,
        Some(&mut deferred),
        &mut hits,
    );
    ctx.run(deferred, DEFERRED_SCAN_CAP, None, &mut hits);
    rank(hits)
}

type Queue = VecDeque<(std::path::PathBuf, usize)>;

struct Walk<'a, F: Fn(&str) -> f64> {
    root: &'a Path,
    query: &'a str,
    query_lower: &'a str,
    frecency: &'a F,
    cancel: &'a AtomicBool,
}

impl<F: Fn(&str) -> f64> Walk<'_, F> {
    /// Breadth-first walk of `queue`. In the primary pass `defer` collects
    /// heavy build/dependency dirs for a later, penalised pass.
    fn run(
        &self,
        mut queue: Queue,
        cap: usize,
        mut defer: Option<&mut Queue>,
        hits: &mut Vec<Hit>,
    ) {
        let is_deferred_pass = defer.is_none();
        let mut visited = 0usize;
        while let Some((dir, depth)) = queue.pop_front() {
            if self.cancel.load(Ordering::Relaxed) || visited >= cap {
                return;
            }
            let Ok(read) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in read.flatten() {
                visited += 1;
                // Match on display text (what the user types); identify by wire path.
                let name = wire::display(&wire::name_to_wire(&entry.file_name()));
                if name.starts_with('.') {
                    continue;
                }
                let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
                if is_dir && HARD_SKIP_DIRS.contains(&name.as_str()) {
                    continue;
                }
                let path = entry.path();
                if is_dir {
                    match defer.as_deref_mut() {
                        Some(d) if DEFERRED_DIRS.contains(&name.as_str()) => {
                            d.push_back((path.clone(), depth + 1))
                        }
                        _ => queue.push_back((path.clone(), depth + 1)),
                    }
                }
                let rel = path
                    .strip_prefix(self.root)
                    .map(|p| wire::display(&wire::to_wire(p)))
                    .unwrap_or_default();
                if let Some(score) =
                    backend_score(self.query, &name, &rel, depth, is_dir, is_deferred_pass)
                {
                    let path = wire::to_wire(&path);
                    let rerank = score
                        + ((self.frecency)(&path) * 50.0).round()
                        + f64::from(filename_match_score(&name, self.query_lower));
                    hits.push(Hit {
                        path,
                        name,
                        is_dir,
                        score: rerank,
                    });
                }
            }
        }
    }
}

/// Sort best first with the directory ×1.25 multiplier, dedupe, cap.
pub fn rank(mut hits: Vec<Hit>) -> Vec<Hit> {
    let effective = |h: &Hit| if h.is_dir { h.score * 1.25 } else { h.score };
    hits.sort_by(|a, b| {
        effective(b)
            .total_cmp(&effective(a))
            .then(a.path.len().cmp(&b.path.len()))
    });
    hits.dedup_by(|a, b| a.path == b.path);
    hits.truncate(RESULT_LIMIT);
    hits
}

/// Scores already-known paths (recents, frecency dirs) instantly while the
/// walk runs: `round(fuzzyScorePath*5) + nameBonus + frecency`.
pub fn score_known(query: &str, path: &str, is_dir: bool, frecency: f64) -> Option<Hit> {
    let fuzzy = fuzzy_score_path(query, path);
    if fuzzy <= 0.0 {
        return None;
    }
    let name = path.rsplit('/').next().unwrap_or(path).to_string();
    let score = (fuzzy * 5.0).round()
        + f64::from(filename_match_score(&name, &query.to_lowercase()))
        + (frecency * 50.0).round();
    Some(Hit {
        path: path.to_string(),
        name,
        is_dir,
        score,
    })
}

/// Matches the history against `query` (`matchHistoryEntries`): recent
/// files and folders first, then frecency folders, each path once even when
/// its recent entry missed. `frecency(path)` gives the live score. These
/// paths can lie anywhere, not only under the walked folder (A:162).
pub fn match_history(
    query: &str,
    recents: &[RecentEntry],
    frecency_paths: &[String],
    frecency: impl Fn(&str) -> f64,
) -> Vec<Hit> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let lower = query.to_lowercase();
    let mut seen = std::collections::HashSet::new();
    let candidates = recents
        .iter()
        .map(|e| (e.path.as_str(), e.is_dir))
        .chain(frecency_paths.iter().map(|p| (p.as_str(), true)));
    candidates
        .filter(|(path, _)| seen.insert(*path))
        .filter_map(|(path, is_dir)| score_known(&lower, path, is_dir, frecency(path)))
        .collect()
}

/// Walk hits first, then the extras they do not already hold, best first by
/// effective score and capped at [`RESULT_LIMIT`] (`mergeResultsByScore`).
pub fn merge(primary: Vec<Hit>, extras: Vec<Hit>) -> Vec<Hit> {
    let mut seen: std::collections::HashSet<String> =
        primary.iter().map(|h| h.path.clone()).collect();
    let mut all = primary;
    all.extend(extras.into_iter().filter(|h| seen.insert(h.path.clone())));
    let effective = |h: &Hit| if h.is_dir { h.score * 1.25 } else { h.score };
    all.sort_by(|a, b| effective(b).total_cmp(&effective(a)));
    all.truncate(RESULT_LIMIT);
    all
}

/// Row subtitle: just the name for direct children of `cwd`, else the full path.
pub fn display_path(full: &str, cwd: &str) -> String {
    let prefix = format!("{}/", cwd.trim_end_matches('/'));
    match full.strip_prefix(&prefix) {
        Some(rest) if !rest.contains('/') => rest.to_string(),
        _ => full.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        for dir in [
            "src/components",
            ".git/objects",
            "node_modules/react",
            "docs",
        ] {
            fs::create_dir_all(p.join(dir)).unwrap();
        }
        for f in [
            "src/main.rs",
            "src/components/button.rs",
            ".git/objects/main.rs",
            "node_modules/react/main.js",
            "README.md",
            ".hidden_main.rs",
        ] {
            fs::write(p.join(f), b"").unwrap();
        }
        d
    }

    #[test]
    fn finds_matches_and_skips_hidden_and_vcs_dirs() {
        let d = tree();
        let hits = search(d.path(), "main", |_| 0.0, &AtomicBool::new(false));
        let names: Vec<_> = hits
            .iter()
            .map(|h| {
                h.path
                    .strip_prefix(&wire::to_wire(d.path()))
                    .unwrap()
                    .to_string()
            })
            .collect();
        assert!(names.contains(&"/src/main.rs".to_string()));
        assert!(!names
            .iter()
            .any(|n| n.contains(".git") || n.contains(".hidden")));
        let deferred = names.iter().position(|n| n.contains("node_modules"));
        let primary = names.iter().position(|n| n == "/src/main.rs");
        assert!(
            deferred.is_some() && primary < deferred,
            "deferred dirs rank below primary hits"
        );
    }

    #[test]
    fn exact_names_and_frecency_rank_first() {
        let d = tree();
        let readme = wire::to_wire(&d.path().join("README.md"));
        let hits = search(d.path(), "readme.md", |_| 0.0, &AtomicBool::new(false));
        assert_eq!(hits[0].path, readme);
        let boosted = wire::to_wire(&d.path().join("src/components/button.rs"));
        let hits = search(
            d.path(),
            "rs",
            |p| if p == boosted { 10.0 } else { 0.0 },
            &AtomicBool::new(false),
        );
        assert_eq!(hits[0].path, boosted);
    }

    #[test]
    fn cancelled_and_empty_queries_return_nothing() {
        let d = tree();
        assert!(search(d.path(), "main", |_| 0.0, &AtomicBool::new(true)).is_empty());
        assert!(search(d.path(), "  ", |_| 0.0, &AtomicBool::new(false)).is_empty());
        assert!(search(
            Path::new("/definitely/missing"),
            "x",
            |_| 0.0,
            &AtomicBool::new(false)
        )
        .is_empty());
    }

    fn recent(path: &str, is_dir: bool) -> RecentEntry {
        RecentEntry {
            path: path.into(),
            is_dir,
        }
    }

    #[test]
    fn history_matches_reach_outside_the_walked_folder() {
        let recents = [
            recent("/home/u/Pictures/Wallpaper", true),
            recent("/srv/notes.txt", false),
        ];
        let frecency = [
            "/home/u/Pictures/Wallpaper".to_string(),
            "/opt/wally".to_string(),
        ];
        let hits = match_history("wall", &recents, &frecency, |_| 0.0);
        let paths: Vec<&str> = hits.iter().map(|h| h.path.as_str()).collect();
        assert_eq!(
            paths,
            ["/home/u/Pictures/Wallpaper", "/opt/wally"],
            "each path once, files that miss left out"
        );
        assert!(match_history("  ", &recents, &frecency, |_| 0.0).is_empty());
    }

    #[test]
    fn frecency_lifts_a_history_match() {
        let frecency = ["/a/project-x".to_string(), "/b/project-y".to_string()];
        let hits = match_history("project", &[], &frecency, |p| {
            if p == "/b/project-y" {
                2.0
            } else {
                0.0
            }
        });
        let merged = merge(Vec::new(), hits);
        assert_eq!(merged[0].path, "/b/project-y");
    }

    #[test]
    fn merge_keeps_the_walk_hit_and_caps_the_list() {
        let hit = |path: &str, score: f64| Hit {
            path: path.into(),
            name: path.into(),
            is_dir: false,
            score,
        };
        let merged = merge(vec![hit("/x", 10.0)], vec![hit("/x", 99.0), hit("/y", 5.0)]);
        assert_eq!(merged, [hit("/x", 10.0), hit("/y", 5.0)]);
        let many = (0..50).map(|i| hit(&format!("/{i}"), i as f64)).collect();
        assert_eq!(merge(many, Vec::new()).len(), RESULT_LIMIT);
    }

    #[test]
    fn display_paths() {
        assert_eq!(display_path("/a/b/c.txt", "/a/b"), "c.txt");
        assert_eq!(display_path("/a/b/d/c.txt", "/a/b"), "/a/b/d/c.txt");
        assert!(score_known("dl", "/home/u/Downloads", true, 0.0).is_some());
        assert!(score_known("zz", "/home/u/Downloads", true, 0.0).is_none());
    }
}
