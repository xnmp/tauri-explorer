//! Fuzzy scoring for Quick Open. Port of `src/lib/domain/fuzzy-score.ts`
//! (fzy / VS Code style): prefix, separator, word-boundary and camelCase
//! bonuses, growing consecutive-run bonus, exact-case bonus, slight
//! preference for shorter candidates. Returns 0 when `query` is not a
//! case-insensitive subsequence of `candidate`.

fn fold(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

fn char_bonus(candidate: &[char], ci: usize) -> f64 {
    if ci == 0 {
        return 8.0;
    }
    let prev = candidate[ci - 1];
    if prev == '/' || prev == '\\' {
        return 7.0;
    }
    if matches!(prev, '_' | '-' | '.' | ' ') {
        return 5.0;
    }
    let cur = candidate[ci];
    if cur.is_uppercase() && prev.is_lowercase() {
        return 3.0;
    }
    0.0
}

pub fn fuzzy_score(query: &str, candidate: &str) -> f64 {
    if query.is_empty() {
        return 0.0;
    }
    let q_raw: Vec<char> = query.chars().collect();
    let c_raw: Vec<char> = candidate.chars().collect();
    let q: Vec<char> = q_raw.iter().copied().map(fold).collect();
    let c: Vec<char> = c_raw.iter().copied().map(fold).collect();
    let mut qi = 0;
    for &ch in &c {
        if qi < q.len() && ch == q[qi] {
            qi += 1;
        }
    }
    if qi != q.len() {
        return 0.0;
    }
    let (q_len, c_len) = (q.len(), c.len());
    let mut prev = vec![0f64; c_len];
    let mut prev_consec = vec![0f64; c_len];
    for qi in 0..q_len {
        let mut cur = vec![0f64; c_len];
        let mut cur_consec = vec![0f64; c_len];
        let mut best_so_far = f64::NEG_INFINITY;
        for ci in qi..c_len {
            if c[ci] != q[qi] {
                cur[ci] = best_so_far;
                continue;
            }
            let mut bonus = 1.0 + char_bonus(&c_raw, ci);
            if q_raw[qi] == c_raw[ci] {
                bonus += 1.0;
            }
            let mut from_prev = bonus;
            if qi > 0 && ci > 0 {
                let consecutive = if prev_consec[ci - 1] > 0.0 {
                    prev_consec[ci - 1] + bonus + (qi.min(5) as f64)
                } else {
                    f64::NEG_INFINITY
                };
                let non_consecutive = prev[ci - 1] + bonus;
                from_prev = consecutive.max(non_consecutive);
            }
            cur_consec[ci] = from_prev;
            cur[ci] = best_so_far.max(from_prev);
            best_so_far = cur[ci];
        }
        prev = cur;
        prev_consec = cur_consec;
    }
    let best = prev.iter().copied().fold(0.0, f64::max);
    if best > 0.0 {
        (best - c_len as f64 * 0.02).max(0.01)
    } else {
        0.0
    }
}

/// Path score weighting filename matches 1.5× over full-path matches.
pub fn fuzzy_score_path(query: &str, path: &str) -> f64 {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    (fuzzy_score(query, name) * 1.5).max(fuzzy_score(query, path))
}

/// Exact (200) > prefix (150) > substring (100) filename bonus.
pub fn filename_match_score(name: &str, query_lower: &str) -> u32 {
    let name = name.to_lowercase();
    if name == query_lower {
        200
    } else if name.starts_with(query_lower) {
        150
    } else if name.contains(query_lower) {
        100
    } else {
        0
    }
}

/// Ranks `paths` for `query`, best first; filename bonus then fuzzy score,
/// ties broken by shorter path. Non-matches are dropped.
pub fn rank_paths<'a>(
    query: &str,
    paths: impl IntoIterator<Item = &'a str>,
    limit: usize,
) -> Vec<&'a str> {
    let query_lower = query.to_lowercase();
    let mut scored: Vec<(f64, &str)> = paths
        .into_iter()
        .filter_map(|p| {
            let fuzzy = fuzzy_score_path(query, p);
            if fuzzy <= 0.0 {
                return None;
            }
            let name = p.rsplit(['/', '\\']).next().unwrap_or(p);
            Some((
                fuzzy + f64::from(filename_match_score(name, &query_lower)),
                p,
            ))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then(a.1.len().cmp(&b.1.len()))
            .then(a.1.cmp(b.1))
    });
    scored.into_iter().take(limit).map(|(_, p)| p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_subsequence_scores_zero() {
        assert_eq!(fuzzy_score("xyz", "readme.md"), 0.0);
        assert_eq!(fuzzy_score("", "readme.md"), 0.0);
    }

    #[test]
    fn prefix_and_boundaries_beat_scattered_matches() {
        assert!(fuzzy_score("rd", "readme") < fuzzy_score("re", "readme"));
        assert!(fuzzy_score("fb", "foo_bar") > fuzzy_score("fb", "fxxbxx"));
        assert!(fuzzy_score("fb", "fooBar") > fuzzy_score("fb", "foobar"));
    }

    #[test]
    fn filename_matches_outrank_directory_matches() {
        let ranked = rank_paths(
            "pictures",
            ["/home/u/Pictures/Wallpaper", "/home/u/Pictures"],
            10,
        );
        assert_eq!(
            ranked,
            vec!["/home/u/Pictures", "/home/u/Pictures/Wallpaper"]
        );
    }

    #[test]
    fn unicode_does_not_misalign() {
        assert!(fuzzy_score("stan", "İstanbul") > 0.0);
        assert!(fuzzy_score("über", "Übersicht.txt") > 0.0);
    }

    #[test]
    fn very_long_candidates_keep_a_positive_score() {
        let long = format!("{}a", "x".repeat(10_000));
        assert!(fuzzy_score("a", &long) >= 0.01);
    }
}
