//! Word boundaries for inline name editing (`domain/word-boundary.ts`,
//! #1746, `8b8cb3cd5`). A word is a run of letters, digits and combining
//! marks; every other character (whitespace, `.`, `_`, `-`, quotes,
//! brackets, `&`, `+`, `'`, …) separates words, so word movement stops on
//! both sides of a punctuation run. camelCase humps, acronym ends and
//! letter/digit changes are boundaries too. The text kit's own word motion
//! follows Unicode word segmentation, which keeps `notes_v2.txt` one word.
//!
//! Offsets are UTF-8 byte offsets on character boundaries.

use std::ops::Range;

use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory as _};

fn is_separator(c: char) -> bool {
    !matches!(
        c.general_category_group(),
        GeneralCategoryGroup::Letter | GeneralCategoryGroup::Number | GeneralCategoryGroup::Mark
    )
}

/// Whether a boundary lies before `chars[i]` (`isBoundary`).
fn is_boundary(chars: &[char], i: usize) -> bool {
    if i == 0 || i >= chars.len() {
        return true;
    }
    let (prev, curr) = (chars[i - 1], chars[i]);
    if is_separator(prev) != is_separator(curr) {
        return true;
    }
    if prev.is_ascii_lowercase() && curr.is_ascii_uppercase() {
        return true;
    }
    if prev.is_ascii_uppercase()
        && curr.is_ascii_uppercase()
        && chars.get(i + 1).is_some_and(char::is_ascii_lowercase)
    {
        return true;
    }
    prev.is_ascii_digit() != curr.is_ascii_digit() && !is_separator(prev) && !is_separator(curr)
}

/// The text's characters and the byte offset of each (plus the end).
fn indexed(text: &str) -> (Vec<char>, Vec<usize>) {
    let chars: Vec<char> = text.chars().collect();
    let mut offsets: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    offsets.push(text.len());
    (chars, offsets)
}

fn char_index(offsets: &[usize], byte: usize) -> usize {
    offsets.partition_point(|&o| o < byte)
}

/// The next boundary after byte offset `pos` (`findNextWordBoundary`).
pub fn next_boundary(text: &str, pos: usize) -> usize {
    let (chars, offsets) = indexed(text);
    let start = char_index(&offsets, pos);
    if start >= chars.len() {
        return text.len();
    }
    let mut i = start + 1;
    while i < chars.len() && !is_boundary(&chars, i) {
        i += 1;
    }
    offsets[i]
}

/// The previous boundary before byte offset `pos` (`findPrevWordBoundary`).
pub fn prev_boundary(text: &str, pos: usize) -> usize {
    let (chars, offsets) = indexed(text);
    let start = char_index(&offsets, pos);
    if start == 0 {
        return 0;
    }
    let mut i = start - 1;
    while i > 0 && !is_boundary(&chars, i) {
        i -= 1;
    }
    offsets[i]
}

/// A word command (`WordEditCommand`): Ctrl (Option on macOS) with an
/// arrow moves, with Backspace or Delete deletes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordEdit {
    Move { forward: bool },
    Delete { forward: bool },
}

/// What a word command does to a field (`applyWordEdit`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Select `range`; `reversed` puts the caret at its start.
    Select { range: Range<usize>, reversed: bool },
    /// Delete `range`, leaving the caret at its start.
    Delete(Range<usize>),
}

/// Applies `command` to `text` with `selection` (caret at its start when
/// `reversed`); `extend` is Shift held with a move.
pub fn apply(
    text: &str,
    selection: Range<usize>,
    reversed: bool,
    command: WordEdit,
    extend: bool,
) -> Outcome {
    let Range { start, end } = selection;
    match command {
        WordEdit::Delete { forward } => {
            if start != end {
                return Outcome::Delete(start..end);
            }
            let target = if forward {
                next_boundary(text, end)
            } else {
                prev_boundary(text, start)
            };
            Outcome::Delete(target.min(start)..target.max(start))
        }
        WordEdit::Move { forward } => {
            let backward = reversed && start != end;
            let caret = match (extend, backward, forward) {
                (true, true, _) => start,
                (true, false, _) => end,
                (false, _, true) => end,
                (false, _, false) => start,
            };
            let next = if forward {
                next_boundary(text, caret)
            } else {
                prev_boundary(text, caret)
            };
            if !extend {
                return Outcome::Select {
                    range: next..next,
                    reversed: false,
                };
            }
            let anchor = if backward { end } else { start };
            if next < anchor {
                Outcome::Select {
                    range: next..anchor,
                    reversed: true,
                }
            } else {
                Outcome::Select {
                    range: anchor..next,
                    reversed: false,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn right(text: &str) -> Vec<usize> {
        let mut stops = Vec::new();
        let mut pos = 0;
        while pos < text.len() {
            pos = next_boundary(text, pos);
            stops.push(pos);
        }
        stops
    }

    fn left(text: &str) -> Vec<usize> {
        let mut stops = Vec::new();
        let mut pos = text.len();
        while pos > 0 {
            pos = prev_boundary(text, pos);
            stops.push(pos);
        }
        stops
    }

    /// `word-boundary.test.ts`: separators, camelCase, acronyms, digits.
    #[test]
    fn words_stop_where_the_webviews_do() {
        assert_eq!(right("hello_world"), [5, 6, 11]);
        assert_eq!(left("hello_world"), [6, 5, 0]);
        assert_eq!(right("file.txt"), [4, 5, 8]);
        assert_eq!(left("file.txt"), [5, 4, 0]);
        assert_eq!(next_boundary("my-file-name", 3), 7);
        assert_eq!(prev_boundary("my-file-name", 12), 8);
        assert_eq!(right("camelCase"), [5, 9]);
        assert_eq!(right("XMLParser"), [3, 9]);
        assert_eq!(left("XMLParser"), [3, 0]);
        assert_eq!(right("file123name"), [4, 7, 11]);
        assert_eq!(left("file123name"), [7, 4, 0]);
        assert_eq!(next_boundary("abc", 3), 3);
        assert_eq!(prev_boundary("abc", 0), 0);
        assert_eq!(right(""), Vec::<usize>::new());
    }

    /// #1746: every punctuation character separates, a run is one
    /// separator, and accented and non-Latin letters stay inside words.
    #[test]
    fn every_punctuation_character_separates_words() {
        for sep in [
            "'", "!", "&", "+", "@", "#", "~", ";", "=", ",", "%", "$", "^", "`", "\u{2014}",
            "\u{b7}",
        ] {
            let text = format!("one{sep}two");
            let after = 3 + sep.len();
            assert_eq!(right(&text), [3, after, text.len()], "{text}");
            assert_eq!(left(&text), [after, 3, 0], "{text}");
        }
        assert_eq!(
            right("Tom's - draft (v2)!.txt"),
            [3, 4, 5, 8, 13, 15, 16, 17, 20, 23]
        );
        assert_eq!(next_boundary("café-crème", 0), "café".len());
        assert_eq!(next_boundary("日本語.txt", 0), "日本語".len());
        // A combining mark stays inside its word.
        assert_eq!(next_boundary("cafe\u{301}-x", 0), "cafe\u{301}".len());
    }

    /// `applyWordEdit`: moves collapse, Shift extends from the caret's end
    /// and flips past the anchor, deletes take the word or the selection.
    #[test]
    fn word_commands_move_extend_and_delete() {
        let text = "notes_v2.txt";
        let mv = |sel: Range<usize>, reversed, forward, extend| {
            apply(text, sel, reversed, WordEdit::Move { forward }, extend)
        };
        let select = |range: Range<usize>, reversed| Outcome::Select { range, reversed };
        assert_eq!(mv(12..12, false, false, false), select(9..9, false));
        assert_eq!(mv(0..5, false, true, false), select(6..6, false));
        assert_eq!(mv(0..5, false, false, false), select(0..0, false));
        assert_eq!(mv(9..9, false, false, true), select(8..9, true));
        assert_eq!(mv(8..9, true, false, true), select(7..9, true));
        assert_eq!(mv(7..9, true, true, true), select(8..9, true));
        assert_eq!(mv(6..7, false, true, true), select(6..8, false));
        let del = |sel: Range<usize>, forward| {
            apply(text, sel, false, WordEdit::Delete { forward }, false)
        };
        assert_eq!(del(12..12, false), Outcome::Delete(9..12));
        assert_eq!(del(0..0, true), Outcome::Delete(0..5));
        assert_eq!(del(2..4, false), Outcome::Delete(2..4));
        assert_eq!(del(0..0, false), Outcome::Delete(0..0));
    }
}
