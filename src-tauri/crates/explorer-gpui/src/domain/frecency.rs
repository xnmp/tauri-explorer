//! Frecency (frequency + recency) maths, the WebView's zoxide-style ranking
//! (`state/frecency.svelte.ts` `computeFrecencyScore`), and the command
//! palette's command history (`state/commands.svelte.ts`: `trackCommandUsage`,
//! `getCommandsByFrecency`, `getCommandFrecencyScore`;
//! `domain/command-score.ts` `commandFrecencyPoints`). Pure: the store keeps
//! the entries and passes the time in.

use serde::{Deserialize, Serialize};

const MS_PER_HOUR: f64 = 3_600_000.0;

/// `commands.svelte.ts` `MAX_COMMAND_ENTRIES`.
pub const MAX_COMMAND_ENTRIES: usize = 100;
/// `commands.svelte.ts` `MAX_ACCESSES`.
pub const MAX_COMMAND_ACCESSES: usize = 10;

/// `computeFrecencyScore`: Σ 1 / (hours since access + 1); an access in the
/// future counts as now.
pub fn score(accesses: &[i64], now_ms: i64) -> f64 {
    accesses
        .iter()
        .map(|&ts| 1.0 / (((now_ms - ts) as f64 / MS_PER_HOUR).max(0.0) + 1.0))
        .sum()
}

/// One command's history (`CommandFrecencyEntry`: the WebView command id and
/// its access times in Unix ms, oldest first), in the WebView's
/// `command-frecency` shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandUse {
    pub id: String,
    pub accesses: Vec<i64>,
}

/// `trackCommandUsage`: `id` ran at `now_ms`. Its last ten accesses are
/// kept; past a hundred commands only the hundred best-scored stay, best
/// first.
pub fn track_command(history: &[CommandUse], id: &str, now_ms: i64) -> Vec<CommandUse> {
    let mut next: Vec<CommandUse> = history.to_vec();
    match next.iter_mut().find(|e| e.id == id) {
        Some(entry) => {
            let keep = MAX_COMMAND_ACCESSES - 1;
            let skip = entry.accesses.len().saturating_sub(keep);
            entry.accesses = entry.accesses[skip..]
                .iter()
                .copied()
                .chain([now_ms])
                .collect();
        }
        None => next.push(CommandUse {
            id: id.to_string(),
            accesses: vec![now_ms],
        }),
    }
    if next.len() > MAX_COMMAND_ENTRIES {
        // A stable sort, as `Array.prototype.sort` is.
        next.sort_by(|a, b| score(&b.accesses, now_ms).total_cmp(&score(&a.accesses, now_ms)));
        next.truncate(MAX_COMMAND_ENTRIES);
    }
    next
}

/// `getCommandFrecencyScore`: 0 for a command never run.
pub fn command_score(history: &[CommandUse], id: &str, now_ms: i64) -> f64 {
    history
        .iter()
        .find(|e| e.id == id)
        .map_or(0.0, |e| score(&e.accesses, now_ms))
}

/// `getCommandsByFrecency` before its availability filter: the ids with a
/// positive score, best first (ties keep the history's order).
pub fn ranked_commands(history: &[CommandUse], now_ms: i64) -> Vec<(String, f64)> {
    let mut ranked: Vec<(String, f64)> = history
        .iter()
        .map(|e| (e.id.clone(), score(&e.accesses, now_ms)))
        .filter(|(_, s)| *s > 0.0)
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked
}

/// `commandFrecencyPoints`: a typed query's frecency bonus, capped so it
/// never outweighs text relevance.
pub fn command_points(frecency: f64) -> u32 {
    (frecency * 10.0).round().clamp(0.0, 30.0) as u32
}

/// The empty palette's score for a command (`CommandPalette.svelte:61`,
/// `Math.round(frecency * 100)`).
pub fn empty_query_points(frecency: f64) -> u32 {
    (frecency * 100.0).round().max(0.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;
    const NOW: i64 = 1_700_000_000_000;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-5
    }

    /// `tests/state/frecency.test.ts` `computeFrecencyScore`.
    #[test]
    fn scores_follow_the_webviews_frecency_tests() {
        assert_eq!(score(&[], NOW), 0.0);
        assert!(close(score(&[NOW], NOW), 1.0));
        assert!(close(score(&[NOW - HOUR], NOW), 0.5));
        assert!(close(score(&[NOW - 24 * HOUR], NOW), 1.0 / 25.0));
        assert!(close(score(&[NOW, NOW - HOUR], NOW), 1.5));
        assert!(score(&[NOW - HOUR], NOW) > score(&[NOW - 48 * HOUR], NOW));
        assert!(score(&[NOW, NOW, NOW], NOW) > score(&[NOW], NOW));
        // A future timestamp counts as now.
        assert!(close(score(&[NOW + HOUR], NOW), 1.0));
    }

    /// `tests/domain/command-score.test.ts`: the bonus is ten points per
    /// unit of frecency, rounded, capped at 30.
    #[test]
    fn command_points_are_capped_at_thirty() {
        assert_eq!(command_points(0.0), 0);
        assert_eq!(command_points(0.04), 0);
        assert_eq!(command_points(0.5), 5);
        assert_eq!(command_points(1.5), 15);
        assert_eq!(command_points(1000.0), 30);
        assert_eq!(empty_query_points(1.5), 150);
        assert_eq!(empty_query_points(0.5), 50);
        assert_eq!(empty_query_points(0.0), 0);
    }

    #[test]
    fn tracking_appends_and_keeps_the_last_ten_accesses() {
        let h = track_command(&[], "view.zoomIn", NOW);
        assert_eq!(
            h,
            [CommandUse {
                id: "view.zoomIn".into(),
                accesses: vec![NOW]
            }]
        );
        let h = (1..=12).fold(h, |h, i| track_command(&h, "view.zoomIn", NOW + i));
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].accesses, (3..=12).map(|i| NOW + i).collect::<Vec<_>>());
        // The input is untouched.
        let before = h.clone();
        let _ = track_command(&before, "file.rename", NOW);
        assert_eq!(before, h);
    }

    #[test]
    fn past_a_hundred_commands_the_lowest_scored_goes() {
        // 100 commands run an hour ago, then a new one now: the full list
        // keeps the new one (score 1) and drops one of the 0.5s.
        let h: Vec<CommandUse> = (0..100)
            .map(|i| CommandUse {
                id: format!("c{i}"),
                accesses: vec![NOW - HOUR],
            })
            .collect();
        let next = track_command(&h, "fresh", NOW);
        assert_eq!(next.len(), MAX_COMMAND_ENTRIES);
        assert_eq!(next[0].id, "fresh");
        assert!(!next.iter().any(|e| e.id == "c99"));
        // A stale command loses to one run twice.
        let h: Vec<CommandUse> = (0..100)
            .map(|i| CommandUse {
                id: format!("c{i}"),
                accesses: if i == 7 {
                    vec![NOW - 100 * HOUR]
                } else {
                    vec![NOW - HOUR, NOW - HOUR]
                },
            })
            .collect();
        let next = track_command(&h, "fresh", NOW);
        assert!(!next.iter().any(|e| e.id == "c7"));
        assert!(next.iter().any(|e| e.id == "fresh"));
    }

    #[test]
    fn ranking_is_best_first_and_skips_nothing_scored() {
        let h = vec![
            CommandUse {
                id: "old".into(),
                accesses: vec![NOW - 24 * HOUR],
            },
            CommandUse {
                id: "never".into(),
                accesses: vec![],
            },
            CommandUse {
                id: "hot".into(),
                accesses: vec![NOW, NOW - HOUR],
            },
            CommandUse {
                id: "warm".into(),
                accesses: vec![NOW - HOUR],
            },
        ];
        let ids: Vec<String> = ranked_commands(&h, NOW)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(ids, ["hot", "warm", "old"]);
        assert!(close(command_score(&h, "hot", NOW), 1.5));
        assert_eq!(command_score(&h, "missing", NOW), 0.0);
    }
}
