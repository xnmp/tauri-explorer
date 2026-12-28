//! Content search (Ctrl+Shift+F) result shaping: a port of
//! `src/lib/domain/content-search-flatten.ts` and the accumulation rules of
//! `composables/use-content-search.svelte.ts`. The search itself is
//! `explorer-platform`'s `content_search` (ripgrep), streamed by
//! `model::content_search`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Matches a file shows before its "N more matches..." row.
pub const COLLAPSED_LIMIT: usize = 5;
/// The backend cap on collected matches (`DEFAULT_MAX_RESULTS`).
pub const MAX_RESULTS: usize = 5000;
/// Typing pause before a search starts (`DEBOUNCE_MS`).
pub const DEBOUNCE: Duration = Duration::from_millis(200);

/// One match. Offsets are UTF-16 code units, as the backend reports them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub line_number: u64,
    pub column: u64,
    pub line_content: String,
    pub match_start: usize,
    pub match_end: usize,
}

/// One file and its matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileResult {
    pub path: String,
    pub relative_path: String,
    pub matches: Vec<Match>,
}

/// One rendered row (`FlattenedResult`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// A match; the first of its file carries the file header.
    Match {
        file: usize,
        index: usize,
        first_in_file: bool,
        total_in_file: usize,
    },
    /// "N more matches..." under a collapsed file.
    ShowMore { file: usize, hidden: usize },
    /// Filenames-only mode: one row per file; `first` is the match it
    /// opens at (`result.match.lineNumber`).
    File {
        file: usize,
        first: usize,
        total_in_file: usize,
    },
}

impl Row {
    pub fn file(&self) -> usize {
        match *self {
            Row::Match { file, .. } | Row::ShowMore { file, .. } | Row::File { file, .. } => file,
        }
    }
}

/// The accumulated results of one search.
#[derive(Debug, Clone, Default)]
pub struct Results {
    pub files: Vec<FileResult>,
    seen: HashSet<String>,
    pub files_searched: usize,
    pub total_matches: usize,
    /// Files whose matches are all shown.
    pub expanded: HashSet<String>,
}

impl Results {
    /// Adds a streamed batch; a file already received is not added again
    /// (dedup across batches). Returns how many files were new.
    pub fn ingest(
        &mut self,
        batch: Vec<FileResult>,
        files_searched: usize,
        total_matches: usize,
    ) -> usize {
        let before = self.files.len();
        for file in batch {
            if self.seen.insert(file.path.clone()) {
                self.files.push(file);
            }
        }
        self.files_searched = files_searched;
        self.total_matches = total_matches;
        self.files.len() - before
    }

    /// These, as a newer search of the same: what it found too stays in
    /// place, with what is new after it (searches find files in any order).
    pub fn refreshed(&self, mut newer: Results) -> Results {
        let old: HashMap<&str, usize> = (self
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.path.as_str(), i)))
        .collect();
        (newer.files).sort_by_key(|f| *old.get(f.path.as_str()).unwrap_or(&usize::MAX));
        newer.expanded = self.expanded.clone();
        newer
    }

    /// The file and line `row` stands for: the same in another search.
    pub fn place(&self, row: Row) -> Option<(&str, u64)> {
        let file = self.files.get(row.file())?;
        let index = match row {
            Row::Match { index, .. } => index,
            Row::File { first, .. } => first,
            Row::ShowMore { .. } => return Some((&file.path, u64::MAX)),
        };
        Some((&file.path, file.matches.get(index)?.line_number))
    }

    pub fn toggle_expanded(&mut self, path: &str) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_string());
        }
    }

    /// The rows for `filter` (case-insensitive substring of a line or the
    /// relative path), in full or filenames-only mode.
    pub fn rows(&self, filter: &str, files_only: bool) -> Vec<Row> {
        let filter = filter.to_lowercase();
        let mut rows = Vec::new();
        for (file_ix, file) in self.files.iter().enumerate() {
            rows.extend(flatten_file(
                file_ix,
                file,
                &filter,
                self.expanded.contains(&file.path),
                files_only,
            ));
        }
        rows
    }
}

/// One file's rows (`flattenFile`), then reduced to its header row in
/// filenames-only mode (`!isShowMore && isFirstInFile`).
fn flatten_file(
    file_ix: usize,
    file: &FileResult,
    filter_lower: &str,
    expanded: bool,
    files_only: bool,
) -> Vec<Row> {
    let path_matches = file.relative_path.to_lowercase().contains(filter_lower);
    let kept: Vec<usize> = file
        .matches
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            filter_lower.is_empty()
                || path_matches
                || m.line_content.to_lowercase().contains(filter_lower)
        })
        .map(|(i, _)| i)
        .collect();
    if kept.is_empty() {
        return Vec::new();
    }
    let total = kept.len();
    if files_only {
        return vec![Row::File {
            file: file_ix,
            first: kept[0],
            total_in_file: total,
        }];
    }
    let shown = if expanded {
        total
    } else {
        total.min(COLLAPSED_LIMIT)
    };
    let mut rows: Vec<Row> = kept[..shown]
        .iter()
        .enumerate()
        .map(|(i, &index)| Row::Match {
            file: file_ix,
            index,
            first_in_file: i == 0,
            total_in_file: total,
        })
        .collect();
    if !expanded && total > COLLAPSED_LIMIT {
        rows.push(Row::ShowMore {
            file: file_ix,
            hidden: total - COLLAPSED_LIMIT,
        });
    }
    rows
}

/// The byte offset of UTF-16 offset `units` in `s`, clamped to `s` and to a
/// char boundary (a backend offset can never split a char or overrun).
pub fn utf16_to_byte(s: &str, units: usize) -> usize {
    let mut seen = 0;
    for (byte, c) in s.char_indices() {
        if seen >= units {
            return byte;
        }
        seen += c.len_utf16();
    }
    s.len()
}

/// A line split around its match (`highlightMatch`): before, match, after.
pub fn highlight(line: &str, start16: usize, end16: usize) -> (&str, &str, &str) {
    let start = utf16_to_byte(line, start16);
    let end = utf16_to_byte(line, end16.max(start16)).max(start);
    (&line[..start], &line[start..end], &line[end..])
}

/// The line as the WebView shows it: `.line-content` is `white-space:
/// nowrap`, so CSS collapses every run of spaces, tabs and line breaks to one
/// space and drops it at the line's start and end, across the `<mark>`
/// boundary too. Returns before, match and after, collapsed.
pub fn display_parts(line: &str, start16: usize, end16: usize) -> (String, String, String) {
    let (before, mark, after) = highlight(line, start16, end16);
    let mut parts = [String::new(), String::new(), String::new()];
    // At the line's start a space is dropped, as after another space.
    let mut after_space = true;
    for (part, src) in parts.iter_mut().zip([before, mark, after]) {
        for c in src.chars() {
            if matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
                if !after_space {
                    part.push(' ');
                }
                after_space = true;
            } else {
                part.push(c);
                after_space = false;
            }
        }
    }
    // A collapsed space left at the line's end is dropped too.
    if after_space {
        if let Some(last) = parts.iter_mut().rev().find(|p| !p.is_empty()) {
            last.pop();
        }
    }
    let [before, mark, after] = parts;
    (before, mark, after)
}

/// The footer's stats (`N matches in M files`), shown once files arrived.
pub fn stats(total_matches: usize, file_count: usize) -> Option<String> {
    (file_count > 0).then(|| {
        format!(
            "{} matches in {} files",
            crate::domain::format::grouped(total_matches),
            file_count
        )
    })
}

/// The status line while a search runs.
pub fn progress(files_searched: usize, total_matches: usize) -> String {
    format!(
        "Searching... {} files scanned, {} matches",
        crate::domain::format::grouped(files_searched),
        crate::domain::format::grouped(total_matches)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(line: &str, start: usize, end: usize) -> (String, String, String) {
        display_parts(line, start, end)
    }

    fn owned(a: &str, b: &str, c: &str) -> (String, String, String) {
        (a.into(), b.into(), c.into())
    }

    #[test]
    fn lines_show_with_whitespace_collapsed_as_css_does() {
        assert_eq!(
            parts("    // TODO: fix", 7, 11),
            owned("// ", "TODO", ": fix"),
            "indentation dropped"
        );
        assert_eq!(parts("a\t\t  b  TODO", 8, 12), owned("a b ", "TODO", ""));
        assert_eq!(
            parts("x   TODO   y  ", 4, 8),
            owned("x ", "TODO", " y"),
            "inner runs collapse, the end is trimmed"
        );
        // A run spanning the mark boundary leaves one space, before it.
        assert_eq!(parts("a  \t b", 2, 4), owned("a ", "", "b"));
        assert_eq!(parts("   ", 0, 3), owned("", "", ""), "blank line");
        assert_eq!(parts("", 0, 0), owned("", "", ""));
        // Offsets past the line clamp (`highlight`).
        assert_eq!(parts("ab", 5, 9), owned("ab", "", ""));
        // Only the CSS collapsible set: a no-break space stays.
        assert_eq!(parts("\u{a0}x", 1, 2), owned("\u{a0}", "x", ""));
    }

    fn m(line: u64, content: &str) -> Match {
        Match {
            line_number: line,
            column: 1,
            line_content: content.into(),
            match_start: 0,
            match_end: 1,
        }
    }

    fn file(path: &str, n: usize) -> FileResult {
        FileResult {
            path: format!("/r/{path}"),
            relative_path: path.into(),
            matches: (0..n)
                .map(|i| m(i as u64 + 1, &format!("line {i}")))
                .collect(),
        }
    }

    #[test]
    fn a_file_shows_five_matches_then_a_more_row_until_expanded() {
        let mut results = Results::default();
        results.ingest(vec![file("a.ts", 7), file("b.py", 1)], 10, 8);
        let rows = results.rows("", false);
        assert_eq!(rows.len(), 5 + 1 + 1);
        assert_eq!(rows[5], Row::ShowMore { file: 0, hidden: 2 });
        assert!(matches!(
            rows[0],
            Row::Match {
                first_in_file: true,
                total_in_file: 7,
                ..
            }
        ));
        assert!(matches!(
            rows[1],
            Row::Match {
                first_in_file: false,
                ..
            }
        ));
        results.toggle_expanded("/r/a.ts");
        let rows = results.rows("", false);
        assert_eq!(rows.len(), 7 + 1);
        assert!(!rows.iter().any(|r| matches!(r, Row::ShowMore { .. })));
        results.toggle_expanded("/r/a.ts");
        assert_eq!(results.rows("", false).len(), 7);
    }

    #[test]
    fn filenames_only_keeps_one_row_per_file_with_its_count() {
        let mut results = Results::default();
        results.ingest(vec![file("a.ts", 7), file("b.py", 1)], 10, 8);
        assert_eq!(
            results.rows("", true),
            [
                Row::File {
                    file: 0,
                    first: 0,
                    total_in_file: 7
                },
                Row::File {
                    file: 1,
                    first: 0,
                    total_in_file: 1
                }
            ]
        );
    }

    #[test]
    fn the_filter_matches_lines_or_the_path_case_insensitively() {
        let mut results = Results::default();
        results.ingest(
            vec![
                FileResult {
                    path: "/r/main.py".into(),
                    relative_path: "main.py".into(),
                    matches: vec![m(1, "def greet()"), m(2, "print(x)")],
                },
                FileResult {
                    path: "/r/index.ts".into(),
                    relative_path: "index.ts".into(),
                    matches: vec![m(1, "greet()")],
                },
            ],
            2,
            3,
        );
        let rows = results.rows("DEF", false);
        assert_eq!(rows.len(), 1, "only the matching line");
        let rows = results.rows("MAIN", false);
        assert_eq!(rows.len(), 2, "a path match keeps every line of the file");
        assert!(results.rows("nothing", false).is_empty());
    }

    #[test]
    fn batches_dedupe_files_and_take_the_latest_counts() {
        let mut results = Results::default();
        assert_eq!(results.ingest(vec![file("a", 1)], 5, 1), 1);
        assert_eq!(results.ingest(vec![file("a", 3), file("b", 1)], 9, 2), 1);
        assert_eq!(results.files.len(), 2);
        assert_eq!(results.files[0].matches.len(), 1, "the first copy stays");
        assert_eq!((results.files_searched, results.total_matches), (9, 2));
    }

    #[test]
    fn highlights_split_on_utf16_offsets() {
        assert_eq!(highlight("say greet now", 4, 9), ("say ", "greet", " now"));
        // "é" is one UTF-16 unit but two bytes; the emoji is two units.
        assert_eq!(highlight("é greet", 2, 7), ("é ", "greet", ""));
        assert_eq!(highlight("😀greet", 2, 7), ("😀", "greet", ""));
        // Out of range or reversed offsets clamp instead of panicking.
        assert_eq!(highlight("abc", 10, 20), ("abc", "", ""));
        assert_eq!(highlight("abc", 2, 1), ("ab", "", "c"));
        assert_eq!(highlight("", 0, 3), ("", "", ""));
    }

    #[test]
    fn stats_and_progress_read_like_the_webview() {
        assert_eq!(stats(2, 2).as_deref(), Some("2 matches in 2 files"));
        assert_eq!(stats(1500, 3).as_deref(), Some("1,500 matches in 3 files"));
        assert_eq!(stats(0, 0), None);
        assert_eq!(
            progress(12345, 7),
            "Searching... 12,345 files scanned, 7 matches"
        );
    }
}
