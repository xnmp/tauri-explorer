//! The Tiles name's line breaking (`EntryNameLabel.svelte` `.name-tiles`):
//! `white-space: normal`, `word-break: break-word` and `overflow-wrap:
//! break-word` (a word only breaks when it cannot fit a line of its own),
//! `-webkit-line-clamp: 2` with `text-overflow: ellipsis`.
//!
//! Lines break after a space, a hyphen or an ellipsis (`distinct_name`). A word wider than a whole line
//! breaks at the character that overflows ("word_counts" then ".rs"). When
//! text is left over, the last kept line is its natural line (so "planning "
//! of "planning documents" gives "planning…"), and the ellipsis replaces
//! trailing characters of that line until it fits ("longer folder" gives
//! "longer fold…"). Lengths share one unit; `measure` is the text width.

/// The ellipsis the clamp appends.
const ELLIPSIS: &str = "…";

/// The chunks a break may follow: each ends after a space run, a hyphen or an
/// ellipsis inside the name.
fn chunks(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let end = i + c.len_utf8();
        let breaks_here = match c {
            '-' => chars.peek().is_some_and(|&(_, n)| n != '-' && n != ' '),
            '…' => chars.peek().is_some(),
            ' ' => chars.peek().is_none_or(|&(_, n)| n != ' '),
            _ => false,
        };
        if breaks_here {
            out.push(&text[start..end]);
            start = end;
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// The longest prefix of `s` (at least one character) that fits `width`.
fn longest_fitting_prefix(s: &str, width: f32, measure: &dyn Fn(&str) -> f32) -> usize {
    let mut end = 0;
    for (i, c) in s.char_indices() {
        let next = i + c.len_utf8();
        if end > 0 && measure(s[..next].trim_end()) > width {
            break;
        }
        end = next;
    }
    end
}

/// Every natural line of `text` in a box `width` wide, before any clamp.
///
/// Stops once `limit` lines are made: a caller that clamps never needs the
/// rest of a huge name laid out.
pub fn natural_lines(
    text: &str,
    width: f32,
    limit: usize,
    measure: &dyn Fn(&str) -> f32,
) -> Vec<String> {
    let width = usable(width);
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for chunk in chunks(text) {
        let mut rest = chunk;
        loop {
            if lines.len() >= limit {
                return lines;
            }
            let candidate = format!("{line}{rest}");
            if measure(candidate.trim_end()) <= width {
                line = candidate;
                break;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                continue;
            }
            // Wider than a line of its own: break where it overflows.
            let at = longest_fitting_prefix(rest, width, measure);
            lines.push(rest[..at].to_string());
            rest = &rest[at..];
            if rest.is_empty() {
                break;
            }
        }
    }
    if !line.is_empty() && lines.len() < limit {
        lines.push(line);
    }
    lines
}

/// A width that is not a positive number holds no text.
fn usable(width: f32) -> f32 {
    if width.is_finite() && width > 0.0 {
        width
    } else {
        0.0
    }
}

/// The label's lines: at most `max_lines`, the last carrying the ellipsis
/// when text was left over. Trailing spaces never show.
pub fn lay_out(
    text: &str,
    width: f32,
    max_lines: usize,
    measure: &dyn Fn(&str) -> f32,
) -> Vec<String> {
    let width = usable(width);
    let mut lines = natural_lines(text, width, max_lines + 1, measure);
    let overflow = lines.len() > max_lines;
    lines.truncate(max_lines);
    let last = lines.len().saturating_sub(1);
    for (i, line) in lines.iter_mut().enumerate() {
        *line = line.trim_end().to_string();
        if overflow && i == last {
            while !line.is_empty() && measure(&format!("{line}{ELLIPSIS}")) > width {
                line.pop();
            }
            line.push_str(ELLIPSIS);
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10 units a character, 4 for a space: a stand-in for a proportional
    /// font, so a word's width differs from its character count.
    fn measure(s: &str) -> f32 {
        s.chars().map(|c| if c == ' ' { 4.0 } else { 10.0 }).sum()
    }

    fn lines(text: &str, width: f32) -> Vec<String> {
        lay_out(text, width, 2, &measure)
    }

    #[test]
    fn a_word_that_fits_a_line_alone_moves_whole_to_the_next_line() {
        // "Photography" (110) fits 120; the box could take "Photograph" and
        // the WebView still keeps the word whole.
        assert_eq!(
            lines("Photography Archive", 120.0),
            ["Photography", "Archive"]
        );
    }

    #[test]
    fn a_word_wider_than_the_line_breaks_where_it_overflows() {
        // "word_counts" (110) fits, the "." (10) does not: ".rs" follows.
        assert_eq!(lines("word_counts.rs", 114.0), ["word_counts", ".rs"]);
        assert_eq!(lines("abcdefghij", 40.0), ["abcd", "efg…"]);
    }

    #[test]
    fn lines_break_after_hyphens() {
        assert_eq!(
            lines("explorer-demo-repo", 100.0),
            ["explorer-", "demo-repo"]
        );
    }

    #[test]
    fn leftover_text_ends_the_natural_second_line_with_an_ellipsis() {
        // Line 2 is "planning " alone: "planning…", not "planning d…".
        assert_eq!(
            lines("Quarterly planning documents with a long name", 100.0),
            ["Quarterly", "planning…"]
        );
    }

    #[test]
    fn an_ellipsis_that_does_not_fit_trims_the_line_to_make_room() {
        // Line 2 "longer folder" (124) fits 126, but the ellipsis (10) does not.
        assert_eq!(
            lines("An even longer folder name that goes on", 126.0),
            ["An even", "longer folde…"]
        );
    }

    #[test]
    fn short_names_stay_on_one_line_and_empty_names_have_no_lines() {
        assert_eq!(lines("Empty folder", 120.0), ["Empty folder"]);
        assert!(lines("", 100.0).is_empty());
    }

    #[test]
    fn degenerate_widths_terminate_one_character_per_line() {
        assert_eq!(lines("abc", 0.0), ["a", "…"]);
        assert_eq!(lines("abc", f32::NAN), ["a", "…"]);
        assert_eq!(lines("abc", -5.0), ["a", "…"]);
        assert_eq!(lay_out("abc", 5.0, 0, &measure), Vec::<String>::new());
    }

    #[test]
    fn a_huge_name_is_capped_at_two_lines() {
        let long = "x".repeat(100_000);
        let out = lines(&long, 100.0);
        assert_eq!(out.len(), 2);
        assert!(out[1].ends_with('…'));
    }

    #[test]
    fn spaces_never_start_or_end_a_line() {
        for l in lines("aa  bb   cc dd ee ff gg", 60.0) {
            assert_eq!(l.trim(), l);
        }
    }
}
