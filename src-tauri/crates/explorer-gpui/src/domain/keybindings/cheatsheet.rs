//! The list of shortcuts the cheatsheet dialog shows.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheatGroup {
    pub label: &'static str,
    /// `(command label, displayed shortcut)`, sorted by label.
    pub entries: Vec<(String, String)>,
}

/// Quick Open's own keys, which no command has and its list does not show
/// (#2567).
const QUICK_OPEN_KEYS: [(&str, &str); 2] = [
    ("Quick Open: Downvote Result", "ctrl-delete"),
    ("Quick Open: Show Debug Scores", "alt-d"),
];

/// The live cheatsheet: every available bound command plus the listed fixed
/// chords and Quick Open's own keys, grouped by category, groups and entries
/// sorted by label.
pub fn cheatsheet(overrides: &Overrides, available: impl Fn(CommandId) -> bool) -> Vec<CheatGroup> {
    let mut groups: Vec<CheatGroup> = Vec::new();
    for (id, keys) in bindings(overrides) {
        let primary = effective(overrides, id).as_deref() == Some(keys.as_str());
        if !available(id) || !(primary || CHEATSHEET_ALTS.contains(&id)) {
            continue;
        }
        let label = spec(id).category.label();
        let entry = (
            spec(id).label.to_string(),
            format_shortcut(&keys, FormatStyle::Label),
        );
        match groups.iter_mut().find(|g| g.label == label) {
            Some(g) => g.entries.push(entry),
            None => groups.push(CheatGroup {
                label,
                entries: vec![entry],
            }),
        }
    }
    let general = groups
        .iter_mut()
        .find(|g| g.label == Category::General.label());
    if let Some(general) = general {
        general.entries.extend(QUICK_OPEN_KEYS.map(|(label, keys)| {
            let keys = format_shortcut(keys, FormatStyle::Label);
            (label.to_string(), keys)
        }));
    }
    for g in &mut groups {
        g.entries.sort();
    }
    groups.sort_by_key(|g| g.label);
    groups
}

/// A group's heading and the room round it, counted in rows.
const HEADING_ROWS: usize = 2;

/// `groups` in up to two columns, read down one and then the other: the
/// first ends where the taller of the two is least tall.
pub fn columns(groups: &[CheatGroup], two: bool) -> Vec<&[CheatGroup]> {
    let rows = |groups: &[CheatGroup]| -> usize {
        (groups.iter())
            .map(|g| g.entries.len() + HEADING_ROWS)
            .sum()
    };
    let split = (1..groups.len())
        .filter(|_| two)
        .min_by_key(|&at| rows(&groups[..at]).max(rows(&groups[at..])));
    match split {
        Some(at) => vec![&groups[..at], &groups[at..]],
        None => vec![groups],
    }
}

#[cfg(test)]
mod column_tests {
    use super::{columns, CheatGroup};

    #[test]
    fn two_columns_are_as_even_as_whole_groups_allow() {
        let group = |label, n: usize| CheatGroup {
            label,
            entries: vec![(String::new(), String::new()); n],
        };
        let groups = [group("A", 12), group("B", 4), group("C", 9), group("D", 2)];
        let labels = |two| -> Vec<String> {
            (columns(&groups, two).iter())
                .map(|c| c.iter().map(|g| g.label).collect())
                .collect()
        };
        assert_eq!(labels(true), ["AB", "CD"]);
        assert_eq!(labels(false), ["ABCD"]);
        assert_eq!(columns(&groups[..1], true).len(), 1);
        assert_eq!(columns(&[], true), [&[] as &[CheatGroup]]);
    }
}
