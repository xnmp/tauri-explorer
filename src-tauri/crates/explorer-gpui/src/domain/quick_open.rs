//! Quick Open ranking: a port of `src/lib/domain/quick-open-ranking.ts`.
//!
//! The recursive walk and its scores come from `explorer-platform`'s
//! `search` (shared with the WebView, `model::quick_open` streams it). This
//! module adds what the WebView adds on top of the backend: frecency and the
//! filename bonus, the local matches (recent and frecent paths, the active
//! pane's own entries) and the bounded merge. Every function is a pure
//! transform, so the ordering rules are tested here.

use std::collections::HashSet;
use std::time::Duration;

use crate::domain::fuzzy::{filename_match_score, fuzzy_score_path};

/// Rows Quick Open shows for a query (`QUICK_OPEN_RESULT_LIMIT`, #651).
pub const RESULT_LIMIT: usize = 20;
/// Rows of the empty-query Recent list (`recentResults.slice(0, 10)`).
pub const RECENT_LIMIT: usize = 10;
/// Trailing pause before the recursive walk (`QUICK_OPEN_SEARCH_DEBOUNCE_MS`,
/// #600). Local matches render on every keystroke.
pub const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);
/// The points visits come close to but never reach: half the smallest
/// filename bonus, so they order like matches and do not lift a folder that
/// matches only in its path over one whose name does (#2514). The WebView adds
/// 50 a visit without a limit.
pub const FRECENCY_LIMIT: f64 = 50.0;
/// Directories rank ×1.25 (`DIRECTORY_BONUS`).
pub const DIRECTORY_BONUS: f64 = 1.25;
/// The Recycle Bin's wire path (`TRASH_PATH`).
pub const TRASH_ROOT: &str = "trash://";

/// One ranked row.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub score: f64,
    /// What `score` is made of, for the debug view (Alt+D).
    pub parts: ScoreParts,
}

/// A score's parts (`QuickOpen.svelte`'s debug breakdown): the fuzzy or
/// backend base, the filename bonus and the frecency points. Their sum is
/// the score; the effective score multiplies a folder's by 1.25.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ScoreParts {
    pub base: f64,
    pub name: f64,
    pub frecency: f64,
}

/// The debug breakdown's lines (`.debug-breakdown`): the effective score,
/// then each non-zero part, `recent` for an unscored Recent row, and the
/// folder multiplier.
pub fn debug_lines(hit: &Hit) -> Vec<String> {
    let p = hit.parts;
    let mut out = vec![format!("{}", effective_score(hit).round())];
    if p.base > 0.0 {
        out.push(format!("fuzzy:{}", p.base));
    }
    if p.name > 0.0 {
        out.push(format!("name:{}", p.name));
    }
    if p.frecency > 0.0 {
        out.push(format!("frec:{}", p.frecency));
    }
    if p.base == 0.0 && p.name == 0.0 && p.frecency == 0.0 {
        out.push("recent".into());
    }
    if hit.is_dir {
        out.push(format!("dir:\u{d7}{DIRECTORY_BONUS}"));
    }
    out
}

/// The access history after a downvote (`penalizeAccesses`, #438): the
/// oldest half stays, the newest (heaviest) accesses go, so the score falls
/// now and recovers with the next real use. A single access leaves none
/// (the entry is dropped).
pub fn penalize_accesses(accesses: &[i64]) -> Vec<i64> {
    if accesses.len() <= 1 {
        return Vec::new();
    }
    let mut oldest_first = accesses.to_vec();
    oldest_first.sort_unstable();
    oldest_first.truncate(oldest_first.len() / 2);
    oldest_first
}

/// The frecency key a downvoted result penalises (`frecencyKeyForResult`):
/// a folder itself, a file's folder.
pub fn downvote_key(hit: &Hit) -> String {
    if hit.is_dir {
        hit.path.clone()
    } else {
        crate::domain::paths::parent(&hit.path).unwrap_or_else(|| hit.path.clone())
    }
}

/// One hit as the shared backend scored it (`SearchResult`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendHit {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub score: u32,
}

/// One of the active pane's own top-level entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

/// A recent file or folder (`QuickOpenRecentEntry`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentEntry {
    pub path: String,
    pub is_dir: bool,
}

/// Integer ranking points from a frecency score: more for each visit, by less
/// and less, up to [`FRECENCY_LIMIT`].
pub fn frecency_points(frecency: f64) -> f64 {
    (FRECENCY_LIMIT * (1.0 - 1.0 / (frecency + 1.0))).round()
}

/// The score rows are ordered by (`effectiveScore`).
pub fn effective_score(hit: &Hit) -> f64 {
    if hit.is_dir {
        hit.score * DIRECTORY_BONUS
    } else {
        hit.score
    }
}

/// The comparison key of a path (`directoryKey`): one per folder, whatever
/// a Windows path's case or separators (C:aebf309f7).
fn key(path: &str) -> String {
    crate::domain::paths::directory_key(path)
}

fn is_trash_root(path: &str) -> bool {
    path.strip_prefix("trash:")
        .is_some_and(|rest| rest.trim_start_matches('/').is_empty())
}

fn basename(path: &str) -> &str {
    let trimmed = match path.trim_end_matches('/') {
        "" => path,
        trimmed => trimmed,
    };
    trimmed.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Sorts best first by effective score. The sort is stable, as the
/// WebView's `Array#sort`, so equal scores keep their arrival order.
fn sort_best_first(hits: &mut [Hit]) {
    hits.sort_by(|a, b| effective_score(b).total_cmp(&effective_score(a)));
}

/// `round(fuzzy × 5) + filename bonus + frecency points`: the score of a
/// path the user already knows (recents, frecency, the pane's entries).
fn known_score(fuzzy: f64, name: &str, query_lower: &str, frecency: f64) -> f64 {
    let p = known_parts(fuzzy, name, query_lower, frecency);
    p.base + p.name + p.frecency
}

fn known_parts(fuzzy: f64, name: &str, query_lower: &str, frecency: f64) -> ScoreParts {
    ScoreParts {
        base: (fuzzy * 5.0).round(),
        name: f64::from(filename_match_score(name, query_lower)),
        frecency: frecency_points(frecency),
    }
}

/// Recent and frecent paths that match `query` (`matchHistoryEntries`): recent
/// entries first, then frecency folders, each path once even when its recent
/// entry missed. These can lie anywhere, not only under the walked folder
/// (A:162). The Recycle Bin is offered only once it has frecency, and is
/// matched as "Recycle Bin Trash".
pub fn match_history(
    query: &str,
    recents: &[RecentEntry],
    frecency_paths: &[String],
    frecency: impl Fn(&str) -> f64,
) -> Vec<Hit> {
    let lower = query.to_lowercase();
    if lower.trim().is_empty() {
        return Vec::new();
    }
    let trash_hidden = frecency(TRASH_ROOT) <= 0.0;
    let mut seen = HashSet::new();
    let candidates = recents
        .iter()
        .map(|e| (e.path.as_str(), e.is_dir))
        .chain(frecency_paths.iter().map(|p| (p.as_str(), true)));
    let mut matched = Vec::new();
    for (path, is_dir) in candidates {
        let trash = is_trash_root(path);
        if (trash && trash_hidden) || !seen.insert(key(path)) {
            continue;
        }
        let name = if trash { "Recycle Bin" } else { basename(path) };
        let haystack = if trash { "Recycle Bin Trash" } else { path };
        let fuzzy = fuzzy_score_path(&lower, haystack);
        if fuzzy > 0.0 {
            matched.push(Hit {
                path: path.to_string(),
                name: name.to_string(),
                is_dir,
                score: known_score(fuzzy, name, &lower, frecency(path)),
                parts: known_parts(fuzzy, name, &lower, frecency(path)),
            });
        }
    }
    matched
}

/// The folders alone that match `query`, best first: recent and frecent ones
/// and `places`, which need no visit to be found (the home screen, #2488).
pub fn match_folders(
    query: &str,
    recents: &[RecentEntry],
    places: &[String],
    frecency: impl Fn(&str) -> f64,
    limit: usize,
) -> Vec<Hit> {
    let folders: Vec<RecentEntry> = recents.iter().filter(|e| e.is_dir).cloned().collect();
    let found = match_history(query, &folders, places, frecency);
    merge(found, Vec::new(), limit)
}

/// The active pane's own entries that match (`matchPaneEntries`, #385): the
/// folder's own children are findable at once, whatever the walk does.
pub fn match_pane_entries(query: &str, entries: &[PaneEntry]) -> Vec<Hit> {
    let lower = query.to_lowercase();
    if lower.trim().is_empty() {
        return Vec::new();
    }
    entries
        .iter()
        .filter_map(|entry| {
            let name_bonus = filename_match_score(&entry.name, &lower);
            let fuzzy = fuzzy_score_path(&lower, &entry.name);
            (fuzzy > 0.0 || name_bonus > 0).then(|| Hit {
                path: entry.path.clone(),
                name: entry.name.clone(),
                is_dir: entry.is_dir,
                score: known_score(fuzzy, &entry.name, &lower, 0.0),
                parts: known_parts(fuzzy, &entry.name, &lower, 0.0),
            })
        })
        .collect()
}

/// Backend hits re-ranked with frecency and the filename bonus, best first
/// (`rankBackendResults`).
pub fn rank_backend(
    results: &[BackendHit],
    query: &str,
    frecency: impl Fn(&str) -> f64,
) -> Vec<Hit> {
    let lower = query.to_lowercase();
    let mut hits: Vec<Hit> = results
        .iter()
        .map(|r| {
            let parts = ScoreParts {
                base: f64::from(r.score),
                name: f64::from(filename_match_score(&r.name, &lower)),
                frecency: frecency_points(frecency(&r.path)),
            };
            Hit {
                path: r.path.clone(),
                name: r.name.clone(),
                is_dir: r.is_dir,
                score: parts.base + parts.frecency + parts.name,
                parts,
            }
        })
        .collect();
    sort_best_first(&mut hits);
    hits
}

/// `primary` plus the `extras` it does not already hold (deduplicated among
/// themselves too), best first, capped at `limit` (`mergeResultsByScore`).
pub fn merge(primary: Vec<Hit>, extras: Vec<Hit>, limit: usize) -> Vec<Hit> {
    let mut seen: HashSet<String> = primary.iter().map(|h| key(&h.path)).collect();
    let mut all = primary;
    all.extend(extras.into_iter().filter(|h| seen.insert(key(&h.path))));
    sort_best_first(&mut all);
    all.truncate(limit);
    all
}

/// The empty-query Recent list (`recentQuickOpenResults`, first
/// [`RECENT_LIMIT`]): the Recycle Bin only once it has frecency.
pub fn recent_results(recents: &[RecentEntry], frecency: impl Fn(&str) -> f64) -> Vec<Hit> {
    recents
        .iter()
        .filter(|e| !is_trash_root(&e.path) || frecency(&e.path) > 0.0)
        .take(RECENT_LIMIT)
        .map(|e| Hit {
            name: if is_trash_root(&e.path) {
                "Recycle Bin".to_string()
            } else {
                basename(&e.path).to_string()
            },
            path: e.path.clone(),
            is_dir: e.is_dir,
            score: 0.0,
            parts: ScoreParts::default(),
        })
        .collect()
}

/// A row's path line (`quickOpenDisplayPath`): relative to `cwd` for anything
/// under it, the full path otherwise.
pub fn display_path(full: &str, cwd: &str) -> String {
    let cwd = key(cwd);
    if cwd.is_empty() || cwd == "/" {
        return full.to_string();
    }
    // A Windows key differs from its forward-slash spelling only by case:
    // the spelling's prefix of the key's length is compared by key.
    let spelled = if full.starts_with('/') && !full.starts_with("//") {
        full.to_string()
    } else {
        full.replace('\\', "/")
    };
    match spelled
        .get(..cwd.len())
        .filter(|head| key(head) == cwd)
        .and_then(|_| spelled[cwd.len()..].strip_prefix('/'))
    {
        Some(rest) if !rest.is_empty() => rest.to_string(),
        _ => full.to_string(),
    }
}

/// The folder a row is in, as [`display_path`] spells it: empty for what is
/// right in `cwd`.
pub fn display_folder(full: &str, cwd: &str) -> String {
    let shown = display_path(full, cwd);
    let trimmed = shown.trim_end_matches(['/', '\\']);
    match trimmed.rfind(['/', '\\']) {
        Some(0) => trimmed[..1].to_string(),
        Some(at) => trimmed[..at].to_string(),
        None => String::new(),
    }
}

/// Keeps a highlight inside `len` rows (`clampSelection`).
pub fn clamp_selection(index: usize, len: usize) -> usize {
    if index >= len {
        len.saturating_sub(1)
    } else {
        index
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(path: &str, is_dir: bool, score: f64) -> Hit {
        Hit {
            path: path.into(),
            name: basename(path).into(),
            is_dir,
            score,
            parts: ScoreParts {
                base: score,
                ..ScoreParts::default()
            },
        }
    }

    fn backend(path: &str, is_dir: bool, score: u32) -> BackendHit {
        BackendHit {
            path: path.into(),
            name: basename(path).into(),
            is_dir,
            score,
        }
    }

    fn recent(path: &str, is_dir: bool) -> RecentEntry {
        RecentEntry {
            path: path.into(),
            is_dir,
        }
    }

    /// Backend 100 + prefix bonus 150 + 38 for visits; a folder's
    /// (90 + exact 200) × 1.25 is more.
    #[test]
    fn backend_hits_take_frecency_and_the_filename_bonus() {
        let ranked = rank_backend(
            &[
                backend("/r/a/notes", true, 90),
                backend("/r/notes.md", false, 100),
            ],
            "Notes",
            |p| if p == "/r/notes.md" { 3.0 } else { 0.0 },
        );
        assert_eq!(ranked[1].path, "/r/notes.md");
        assert_eq!(ranked[1].score, 100.0 + 150.0 + 38.0);
        // The folder: 90 + exact 200 = 290, ×1.25 = 362.5.
        let ranked = rank_backend(
            &[
                backend("/r/notes.md", false, 100),
                backend("/r/a/notes", true, 90),
            ],
            "notes",
            |_| 0.0,
        );
        assert_eq!(ranked[0].path, "/r/a/notes", "directories rank ×1.25");
        assert_eq!(effective_score(&ranked[0]), 362.5);
    }

    #[test]
    fn debug_lines_break_the_score_down() {
        let ranked = rank_backend(&[backend("/r/a/notes", true, 90)], "notes", |_| 2.0);
        let lines = debug_lines(&ranked[0]);
        assert_eq!(
            lines,
            ["404", "fuzzy:90", "name:200", "frec:33", "dir:\u{d7}1.25"]
        );
        let recent = recent_results(&[recent("/r/x.txt", false)], |_| 0.0);
        assert_eq!(debug_lines(&recent[0]), ["0", "recent"]);
    }

    #[test]
    fn a_downvote_keeps_the_oldest_half_and_targets_the_folder() {
        assert_eq!(penalize_accesses(&[5, 1, 4, 2, 3]), [1, 2]);
        assert_eq!(penalize_accesses(&[7]), Vec::<i64>::new(), "dropped");
        assert_eq!(penalize_accesses(&[]), Vec::<i64>::new());
        assert_eq!(downvote_key(&hit("/a/b.txt", false, 1.0)), "/a");
        assert_eq!(downvote_key(&hit("/a/c", true, 1.0)), "/a/c");
    }

    #[test]
    fn equal_scores_keep_their_arrival_order() {
        let merged = merge(
            vec![hit("/b", false, 10.0), hit("/a", false, 10.0)],
            vec![hit("/c", false, 10.0)],
            RESULT_LIMIT,
        );
        let paths: Vec<_> = merged.iter().map(|h| h.path.as_str()).collect();
        assert_eq!(paths, ["/b", "/a", "/c"], "a stable sort, no path tiebreak");
    }

    #[test]
    fn merge_dedupes_extras_against_primary_and_themselves_and_caps() {
        let merged = merge(
            vec![hit("/x", false, 10.0)],
            vec![
                hit("/x/", false, 99.0),
                hit("/y", false, 5.0),
                hit("/y", false, 7.0),
            ],
            RESULT_LIMIT,
        );
        assert_eq!(merged, [hit("/x", false, 10.0), hit("/y", false, 5.0)]);
        let many = (0..50)
            .map(|i| hit(&format!("/{i}"), false, f64::from(i)))
            .collect();
        let capped = merge(many, Vec::new(), RESULT_LIMIT);
        assert_eq!(capped.len(), RESULT_LIMIT);
        assert_eq!(capped[0].path, "/49");
        assert!(merge(Vec::new(), Vec::new(), RESULT_LIMIT).is_empty());
    }

    #[test]
    fn history_matches_reach_outside_the_walked_folder_once_each() {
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
        assert_eq!(paths, ["/home/u/Pictures/Wallpaper", "/opt/wally"]);
        assert!(match_history("  ", &recents, &frecency, |_| 0.0).is_empty());
    }

    /// A:110 / A:126: the filename bonus lifts ~/Pictures over a folder that
    /// only matches in its path.
    #[test]
    fn a_filename_match_outranks_a_path_only_match() {
        let frecency = [
            "/home/u/Pictures/Wallpaper".to_string(),
            "/home/u/Pictures".to_string(),
        ];
        let hits = merge(
            Vec::new(),
            match_history("pictures", &[], &frecency, |_| 0.0),
            20,
        );
        assert_eq!(hits[0].path, "/home/u/Pictures");
    }

    /// The same however often the other was just opened (#2514): ten visits,
    /// all the store keeps, in the last moment.
    #[test]
    fn visits_do_not_lift_a_path_only_match_over_a_filename_match() {
        let folders = [
            "/home/u/Repos/app",
            "/home/u/Reports/2026",
            "/home/u/Documents/Reports",
        ]
        .map(String::from);
        let visited = |p: &str| if p.ends_with("/Reports") { 0.0 } else { 10.0 };
        for query in ["rep", "report", "reports", "port"] {
            let hits = match_folders(query, &[], &folders, visited, 9);
            assert_eq!(hits[0].path, "/home/u/Documents/Reports", "{query}");
            assert!(hits.len() > 1, "{query}: the others match in their path");
        }
    }

    #[test]
    fn more_visits_lead_among_like_matches() {
        let folders = ["/a/notes", "/b/notes", "/c/notes"].map(String::from);
        let visits = |p: &str| match p {
            "/a/notes" => 0.04,
            "/b/notes" => 9.0,
            _ => 5.0,
        };
        let hits = match_folders("notes", &[], &folders, visits, 9);
        let paths: Vec<_> = hits.iter().map(|h| h.path.as_str()).collect();
        assert_eq!(paths, ["/b/notes", "/c/notes", "/a/notes"]);
        assert!(frecency_points(f64::INFINITY) <= FRECENCY_LIMIT);
    }

    #[test]
    fn the_recycle_bin_needs_frecency_to_be_offered() {
        let recents = [recent(TRASH_ROOT, true)];
        assert!(match_history("recycle", &recents, &[], |_| 0.0).is_empty());
        assert!(recent_results(&recents, |_| 0.0).is_empty());
        let worked_in = |p: &str| if p == TRASH_ROOT { 1.0 } else { 0.0 };
        let hits = match_history("trash", &recents, &[], worked_in);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "Recycle Bin");
        assert_eq!(recent_results(&recents, worked_in)[0].name, "Recycle Bin");
    }

    #[test]
    fn pane_entries_match_by_name_or_fuzzily() {
        let entries = [
            PaneEntry {
                name: "Downloads".into(),
                path: "/h/Downloads".into(),
                is_dir: true,
            },
            PaneEntry {
                name: "notes.txt".into(),
                path: "/h/notes.txt".into(),
                is_dir: false,
            },
        ];
        let hits = match_pane_entries("dl", &entries);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "/h/Downloads");
        assert!(hits[0].is_dir);
        let exact = match_pane_entries("notes.txt", &entries);
        assert!(
            exact[0].score >= 200.0,
            "exact name bonus: {}",
            exact[0].score
        );
        assert!(match_pane_entries("zzz", &entries).is_empty());
        assert!(match_pane_entries("", &entries).is_empty());
    }

    #[test]
    fn the_recent_list_is_capped_at_ten() {
        let recents: Vec<_> = (0..30).map(|i| recent(&format!("/r/{i}"), false)).collect();
        let list = recent_results(&recents, |_| 0.0);
        assert_eq!(list.len(), RECENT_LIMIT);
        assert_eq!(list[0].name, "0");
    }

    /// C:aebf309f7: a path the search spells with backslashes and the
    /// history with forward slashes (or another case) is one row.
    #[test]
    fn one_windows_folder_in_two_spellings_is_listed_once() {
        let merged = merge(
            vec![hit("C:\\Users\\me\\Repo", true, 5.0)],
            vec![hit("c:/users/me/repo/", true, 4.0)],
            10,
        );
        assert_eq!(merged.len(), 1);
        let recents = [
            RecentEntry {
                path: "C:\\Users\\me\\Repo".into(),
                is_dir: true,
            },
            RecentEntry {
                path: "c:/users/me/repo".into(),
                is_dir: true,
            },
        ];
        assert_eq!(match_history("repo", &recents, &[], |_| 0.0).len(), 1);
    }

    #[test]
    fn display_paths_are_relative_under_the_folder() {
        // C:aebf309f7: Windows spellings of one folder (case, separators).
        assert_eq!(
            display_path("C:\\Users\\Me\\docs\\a.txt", "c:/users/me"),
            "docs/a.txt"
        );
        assert_eq!(display_path("/a/b/c.txt", "/a/b"), "c.txt");
        assert_eq!(display_path("/a/b/d/c.txt", "/a/b/"), "d/c.txt");
        assert_eq!(display_path("/a/bc/c.txt", "/a/b"), "/a/bc/c.txt");
        assert_eq!(display_path("/x/c.txt", "/"), "/x/c.txt");
        assert_eq!(display_path("/a/b", "/a/b"), "/a/b");
    }

    #[test]
    fn selection_clamps_into_the_list() {
        assert_eq!(clamp_selection(5, 3), 2);
        assert_eq!(clamp_selection(1, 3), 1);
        assert_eq!(clamp_selection(4, 0), 0);
    }

    #[test]
    fn huge_and_odd_inputs_do_not_panic() {
        let long = "a".repeat(5000);
        let entries = [PaneEntry {
            name: long.clone(),
            path: format!("/{long}"),
            is_dir: false,
        }];
        assert_eq!(match_pane_entries("a", &entries).len(), 1);
        assert!(match_history("İ", &[recent("/İstanbul", true)], &[], |_| 0.0).len() <= 1);
        let ranked = rank_backend(&[backend("/x", false, u32::MAX)], "x", |_| f64::MAX);
        assert!(ranked[0].score.is_finite() || ranked[0].score.is_infinite());
    }

    #[test]
    fn folders_match_without_the_files_and_the_most_visited_leads() {
        let recents = [
            RecentEntry {
                path: "/w/report.md".into(),
                is_dir: false,
            },
            RecentEntry {
                path: "/w/reports".into(),
                is_dir: true,
            },
        ];
        let places = ["/a/reports-old".to_string(), "/w/reports".to_string()];
        let often = |p: &str| if p == "/a/reports-old" { 40.0 } else { 0.0 };
        let found = |query: &str, limit| {
            let hits = match_folders(query, &recents, &places, often, limit);
            hits.into_iter().map(|h| h.path).collect::<Vec<_>>()
        };
        assert_eq!(found("rep", 9), ["/a/reports-old", "/w/reports"]);
        assert_eq!(found("rep", 1), ["/a/reports-old"]);
        assert!(found("  ", 9).is_empty());
    }
}
