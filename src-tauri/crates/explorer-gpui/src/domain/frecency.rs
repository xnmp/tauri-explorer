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
/// future counts as now. Saturating, so a hand-edited timestamp far outside
/// the clock's range scores as the nearest representable age.
pub fn score(accesses: &[i64], now_ms: i64) -> f64 {
    accesses
        .iter()
        .map(|&ts| 1.0 / ((now_ms.saturating_sub(ts) as f64 / MS_PER_HOUR).max(0.0) + 1.0))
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

/// `trackCommandUsage`: `id` ran at `now_ms`. A new command joins the end
/// of the history, a known one keeps its place; then [`capped`].
pub fn track_command(history: &[CommandUse], id: &str, now_ms: i64) -> Vec<CommandUse> {
    let mut next: Vec<CommandUse> = history.to_vec();
    match next.iter_mut().find(|e| e.id == id) {
        Some(entry) => entry.accesses.push(now_ms),
        None => next.push(CommandUse {
            id: id.to_string(),
            accesses: vec![now_ms],
        }),
    }
    capped(next, now_ms)
}

/// The WebView's caps on a history: each command keeps its last ten
/// accesses, and past a hundred commands only the hundred best-scored at
/// `now_ms` stay, best first (`trackCommandUsage`'s eviction, which reorders
/// the history). A history within the caps is returned as it is. Applied on
/// every use and to the history read from disk, so a hand-edited or foreign
/// file cannot grow the scoring work without bound.
pub fn capped(mut history: Vec<CommandUse>, now_ms: i64) -> Vec<CommandUse> {
    for entry in &mut history {
        let skip = entry.accesses.len().saturating_sub(MAX_COMMAND_ACCESSES);
        entry.accesses.drain(..skip);
    }
    if history.len() > MAX_COMMAND_ENTRIES {
        // A stable sort, as `Array.prototype.sort` is.
        history.sort_by(|a, b| score(&b.accesses, now_ms).total_cmp(&score(&a.accesses, now_ms)));
        history.truncate(MAX_COMMAND_ENTRIES);
    }
    history
}

/// A command's place in the palette's history: its score now
/// (`getCommandFrecencyScore`) and its position in the history, which
/// orders equal scores (`getCommandsByFrecency` sorts the history stably).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Standing {
    pub score: f64,
    pub place: usize,
}

/// `id`'s [`Standing`], `None` for a command never run.
pub fn standing(history: &[CommandUse], id: &str, now_ms: i64) -> Option<Standing> {
    history
        .iter()
        .position(|e| e.id == id)
        .map(|place| Standing {
            score: score(&history[place].accesses, now_ms),
            place,
        })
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

    /// A command's standing is its score and its place in the history.
    #[test]
    fn standing_is_the_score_and_the_history_place() {
        let h = vec![
            CommandUse {
                id: "old".into(),
                accesses: vec![NOW - 24 * HOUR],
            },
            CommandUse {
                id: "hot".into(),
                accesses: vec![NOW, NOW - HOUR],
            },
        ];
        let hot = standing(&h, "hot", NOW).expect("run");
        assert!(close(hot.score, 1.5));
        assert_eq!(hot.place, 1);
        assert_eq!(standing(&h, "old", NOW).map(|s| s.place), Some(0));
        assert_eq!(standing(&h, "missing", NOW), None);
    }

    /// PICK2 review: a hand-edited timestamp at the ends of `i64` scores
    /// without overflowing (an access from the far past is worth ~0, one
    /// from the far future counts as now).
    #[test]
    fn extreme_timestamps_do_not_overflow() {
        assert!(score(&[i64::MIN], NOW) < 1e-9);
        assert!(score(&[i64::MIN], i64::MAX) < 1e-9);
        assert!(close(score(&[i64::MAX], NOW), 1.0));
        assert!(close(score(&[i64::MAX], i64::MIN), 1.0));
    }

    /// PICK2 review: a history read from disk is held to the WebView's
    /// caps: ten accesses a command, a hundred commands (the best-scored),
    /// and a history within them is untouched.
    #[test]
    fn an_oversized_history_is_capped() {
        let within = vec![CommandUse {
            id: "a".into(),
            accesses: vec![NOW - 2 * HOUR, NOW],
        }];
        assert_eq!(capped(within.clone(), NOW), within);
        let big: Vec<CommandUse> = (0..150)
            .map(|i| CommandUse {
                id: format!("c{i}"),
                // c149 is the freshest; each has 25 accesses.
                accesses: (0..25).map(|k| NOW - (150 - i) * HOUR - k).collect(),
            })
            .collect();
        let out = capped(big, NOW);
        assert_eq!(out.len(), MAX_COMMAND_ENTRIES);
        assert!(out.iter().all(|e| e.accesses.len() == MAX_COMMAND_ACCESSES));
        assert_eq!(out[0].id, "c149", "best first");
        assert!(!out.iter().any(|e| e.id == "c0"), "the stalest went");
        // The last ten accesses stay (the input's tail).
        let tail: Vec<i64> = (15..25).map(|k| NOW - HOUR - k).collect();
        assert_eq!(out[0].accesses, tail);
    }
}
