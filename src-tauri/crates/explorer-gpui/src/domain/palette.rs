//! What the palettes show besides their results (#2567): which part of a name
//! the query matched, and the groups of the command palette's empty list.

use std::ops::Range;

use crate::domain::commands::{Category, Score};

/// Commands under "Recent" in the empty palette. The rest of the used ones
/// are found under their category.
pub const RECENT_ROWS: usize = 5;

/// A heading of the empty palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Recent,
    Of(Category),
}

impl Section {
    pub fn label(self) -> &'static str {
        match self {
            Section::Recent => "Recent",
            Section::Of(category) => category.label(),
        }
    }
}

/// The empty palette's rows in groups: the [`RECENT_ROWS`] most used first,
/// then the others by category, each group in the order `rows` has. `rows` is
/// ranked by use, as `commands::search_scored` leaves an empty query.
pub fn grouped<T>(
    rows: Vec<(T, Score)>,
    category: impl Fn(&T) -> Category,
) -> Vec<(Section, T, Score)> {
    let mut out: Vec<(Section, T, Score)> = rows
        .into_iter()
        .enumerate()
        .map(|(i, (row, score))| {
            let section = if i < RECENT_ROWS && score.frecency > 0 {
                Section::Recent
            } else {
                Section::Of(category(&row))
            };
            (section, row, score)
        })
        .collect();
    out.sort_by_key(|(section, ..)| match section {
        Section::Recent => 0,
        Section::Of(category) => 1 + *category as usize,
    });
    out
}

/// The parts of `label` that `query` matched, as byte ranges in order. Each
/// word of the query marks where it stands in the label, at the start of a
/// word if it can, else the letters it is spelled by. `elsewhere` answers
/// whether something other than the label explains a word (a synonym, the
/// category, the shortcut): scattered letters then mean nothing and are not
/// marked.
pub fn matched(label: &str, query: &str, elsewhere: impl Fn(&str) -> bool) -> Vec<Range<usize>> {
    // One lowercase letter per letter, so that places in it are places in
    // the label.
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let chars: Vec<(usize, char)> = label.char_indices().map(|(i, c)| (i, lower(c))).collect();
    let mut marked = vec![false; chars.len()];
    let whole: Vec<char> = query.trim().chars().map(lower).collect();
    let find = |word: &[char]| -> Option<usize> {
        let at = |i: usize| chars[i..i + word.len()].iter().map(|(_, c)| c).eq(word);
        let starts_word = |i: usize| i == 0 || !chars[i - 1].1.is_alphanumeric();
        let last = chars.len().checked_sub(word.len())?;
        (0..=last)
            .find(|&i| starts_word(i) && at(i))
            .or_else(|| (0..=last).find(|&i| at(i)))
    };
    if whole.is_empty() {
        return Vec::new();
    }
    if let Some(at) = find(&whole) {
        marked[at..at + whole.len()].fill(true);
    } else {
        for text in query.split_whitespace() {
            let word: Vec<char> = text.chars().map(lower).collect();
            if let Some(at) = find(&word) {
                marked[at..at + word.len()].fill(true);
            } else if !elsewhere(&text.to_lowercase()) {
                let mut from = 0;
                let letters: Option<Vec<usize>> = word
                    .iter()
                    .map(|want| {
                        let i = from + chars[from..].iter().position(|(_, c)| c == want)?;
                        from = i + 1;
                        Some(i)
                    })
                    .collect();
                for i in letters.into_iter().flatten() {
                    marked[i] = true;
                }
            }
        }
    }
    let end = |i: usize| chars.get(i + 1).map_or(label.len(), |(at, _)| *at);
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (i, _) in marked.iter().enumerate().filter(|(_, on)| **on) {
        match ranges.last_mut() {
            Some(range) if range.end == chars[i].0 => range.end = end(i),
            _ => ranges.push(chars[i].0..end(i)),
        }
    }
    ranges
}

/// [`matched`] in the name of an entry of `folder`. The query is matched
/// against the whole path, so what it says before its last separator, or finds
/// in the folder, is not looked for in the name's scattered letters.
pub fn matched_name(name: &str, folder: &str, query: &str) -> Vec<Range<usize>> {
    let typed = query.rsplit(['/', '\\']).next().unwrap_or(query);
    let folder = folder.to_lowercase();
    matched(name, typed, |word| folder.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_not_marked_for_what_its_folder_matched() {
        let marks = |name: &str, folder, query| -> Vec<String> {
            let ranges = matched_name(name, folder, query);
            ranges.into_iter().map(|r| name[r].to_string()).collect()
        };
        assert!(marks("domain-choices.ts", "docs", "docs").is_empty());
        assert_eq!(marks("docs.md", "docs", "docs"), ["docs"]);
        assert_eq!(marks("theme.ts", "src", "src/theme"), ["theme"]);
        assert_eq!(marks("theme.ts", "src", "src\\th"), ["th"]);
        assert!(marks("theme.ts", "src", "src/").is_empty());
        assert_eq!(marks("theme-picker.ts", "src", "tp"), ["t", "p"]);
    }

    fn marks(label: &str, query: &str) -> Vec<String> {
        matched(label, query, |_| false)
            .into_iter()
            .map(|r| label[r].to_string())
            .collect()
    }

    #[test]
    fn a_word_of_the_query_marks_its_place_in_the_label() {
        assert_eq!(marks("Switch Theme...", "theme"), ["Theme"]);
        assert_eq!(marks("Toggle Hidden Files", "file tog"), ["Tog", "File"]);
        assert_eq!(marks("New Folder", "new fol"), ["New Fol"]);
        assert_eq!(
            matched("Reset Set", "set", |_| false).first(),
            Some(&(6..9)),
            "the start of a word before the middle of one"
        );
        assert!(marks("New Folder", "  ").is_empty());
        assert!(marks("Go", "golonger").is_empty());
    }

    #[test]
    fn scattered_letters_are_marked_only_when_nothing_else_explains_them() {
        assert_eq!(marks("Toggle Status Bar", "tsb"), ["T", "S", "B"]);
        // "Zoom In" is found by its synonym "font size".
        assert!(matched("Zoom In", "font size", |_| true).is_empty());
        // Letters that are not all there mark none.
        assert!(marks("Undo", "unx").is_empty());
    }

    #[test]
    fn places_hold_for_letters_of_any_size() {
        assert_eq!(marks("Größe Élan İx", "élan"), ["Élan"]);
        assert_eq!(marks("資料.txt", "料.t"), ["料.t"]);
        assert_eq!(marks("İx", "x"), ["x"]);
    }

    #[test]
    fn the_empty_list_is_the_recent_commands_then_the_categories() {
        let row = |name: &'static str, category, frecency| {
            let score = Score {
                frecency,
                ..Score::default()
            };
            ((name, category), score)
        };
        let mut rows: Vec<_> = (0..7)
            .map(|i| row(["a", "b", "c", "d", "e", "f", "g"][i], Category::View, 9))
            .collect();
        rows.push(row("plugin", Category::Plugins, 0));
        rows.push(row("open", Category::File, 0));
        rows.push(row("view", Category::View, 0));
        let shown: Vec<_> = grouped(rows, |r| r.1)
            .into_iter()
            .map(|(section, row, _)| (section.label(), row.0))
            .collect();
        assert_eq!(
            shown,
            [
                ("Recent", "a"),
                ("Recent", "b"),
                ("Recent", "c"),
                ("Recent", "d"),
                ("Recent", "e"),
                ("File", "open"),
                ("View", "f"),
                ("View", "g"),
                ("View", "view"),
                ("Plugins", "plugin"),
            ]
        );
    }
}
