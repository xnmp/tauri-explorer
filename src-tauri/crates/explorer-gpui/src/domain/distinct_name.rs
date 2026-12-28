//! Cuts a long name on the text it shares with its neighbours, not on the
//! part that tells them apart (#2496): "Acme Consulting - Invoice for
//! services - October 2026.txt" beside November's reads "Acme…October 2026.txt".
//!
//! In name order, the name that shares the longest start with a given one is
//! next to it, so one pass finds where each starts to differ
//! ([`diff_points`]). Only a drawn name is then shortened ([`shorten`]); what
//! is still too long is cut at its end as any other.

use std::borrow::Cow;

use unicode_segmentation::UnicodeSegmentation as _;

const ELLIPSIS: char = '…';
/// The most of a name's first word that is kept.
const LEAD: usize = 8;

/// The byte of each of the `len` names where it stops being the start of a
/// neighbour in name order; 0 for one that shares nothing.
pub fn diff_points<'a>(len: usize, name: impl Fn(usize) -> &'a [u8]) -> Vec<u32> {
    let mut order: Vec<u32> = (0..len as u32).collect();
    order.sort_unstable_by_key(|&i| name(i as usize));
    let mut points = vec![0; len];
    for pair in order.windows(2) {
        let [a, b] = [pair[0] as usize, pair[1] as usize];
        let same = name(a).iter().zip(name(b)).take_while(|(a, b)| a == b);
        let shared = same.count() as u32;
        points[a] = shared.max(points[a]);
        points[b] = shared;
    }
    points
}

/// `name` as it is shown where it does not all fit: its first word and what
/// follows the start it shares with a neighbour, up to `diff_at`. The name
/// itself when it fits, when an end cut shows the difference already, or when
/// even this would not show it.
pub fn shorten<'a>(name: &'a str, diff_at: usize, fits: &dyn Fn(&str) -> bool) -> Cow<'a, str> {
    let whole = Cow::Borrowed(name);
    if diff_at == 0 || is_rtl(name) || fits(name) {
        return whole;
    }
    let chars: Vec<(usize, &str)> = name.grapheme_indices(true).collect();
    // The character that differs, or the last of a name its neighbour goes on
    // from, and where it ends.
    let at = chars.partition_point(|(i, _)| *i <= diff_at) - 1;
    let (differs, end) = (chars[at].0, chars[at].0 + chars[at].1.len());
    if fits(&format!("{}{ELLIPSIS}", &name[..end])) {
        return whole;
    }
    let is_word = |c: &str| c.chars().next().is_some_and(char::is_alphanumeric);
    let first = chars.iter().position(|(_, c)| is_word(c)).unwrap_or(0);
    let past = chars[first..].iter().position(|(_, c)| !is_word(c));
    let lead_end = first + past.unwrap_or(chars.len()).min(LEAD);
    let Some(&(lead, _)) = chars.get(lead_end) else {
        return whole;
    };
    let cut = |from: usize, to: usize| format!("{}{ELLIPSIS}{}", &name[..lead], &name[from..to]);
    let shows = |from: usize| fits(&format!("{}{ELLIPSIS}", cut(from, end)));
    // From the earliest word that leaves the rest whole, else from the word
    // that differs, else from the difference itself.
    let words: Vec<usize> = (lead_end + 1..=at)
        .filter(|&i| is_word(chars[i].1) && !is_word(chars[i - 1].1))
        .map(|i| chars[i].0)
        .collect();
    let from = (words.iter().copied().find(|&i| fits(&cut(i, name.len()))))
        .or(words.last().copied().filter(|&i| shows(i)))
        .or(Some(differs).filter(|&i| i > lead && shows(i)));
    from.map_or(whole, |from| Cow::Owned(cut(from, name.len())))
}

/// A cut in right-to-left text reorders its halves round the ellipsis.
fn is_rtl(name: &str) -> bool {
    name.chars().any(|c| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}' | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(names: &[&str]) -> Vec<u32> {
        diff_points(names.len(), |i| names[i].as_bytes())
    }

    /// Each name as shown in `room` characters.
    fn shown(names: &[&str], room: usize) -> Vec<String> {
        let fits = |s: &str| s.graphemes(true).count() <= room;
        let points = points(names);
        (names.iter().zip(points))
            .map(|(name, at)| shorten(name, at as usize, &fits).into_owned())
            .collect()
    }

    #[test]
    fn a_long_name_keeps_its_first_word_and_what_differs() {
        let months = ["October", "November", "December"]
            .map(|m| format!("Acme Consulting - Invoice for services - {m} 2026.txt"));
        let months = months.each_ref().map(String::as_str);
        let wanted = ["October", "November", "December"].map(|m| format!("Acme…{m} 2026.txt"));
        assert_eq!(shown(&months, 24), wanted);
        // The rest is cut at its end, past the month's first letters.
        assert_eq!(shown(&months, 12), wanted);

        let chapters = ["Design Notes chapter 10.md", "Design Notes chapter 11.md"];
        // As many whole words as there is room for.
        assert_eq!(shown(&chapters, 20)[0], "Design…chapter 10.md");
        assert_eq!(shown(&chapters, 13)[0], "Design…10.md");
    }

    #[test]
    fn a_name_an_end_cut_already_tells_apart_is_left_alone() {
        let early = [
            "Report 1 - a long shared rest",
            "Report 2 - a long shared rest",
        ];
        let alone = ["alpha with a long name", "beta with a long name"];
        let fitting = ["Acme Consulting October", "Acme Consulting November"];
        let rtl = ["דוח כספי חודשי - אוקטובר", "דוח כספי חודשי - נובמבר"];
        let tiny = ["Acme Consulting October", "Acme Consulting November"];
        for (names, room) in [(early, 12), (alone, 8), (fitting, 40), (rtl, 10), (tiny, 3)] {
            assert_eq!(shown(&names, room), names);
        }
    }

    #[test]
    fn a_difference_deep_in_one_word_is_shown_from_itself() {
        let ids = ["photo-aaaaaaaaaaaaaaaaaaaa1", "photo-aaaaaaaaaaaaaaaaaaaa2"];
        assert_eq!(shown(&ids, 9), ["photo…1", "photo…2"]);
    }

    #[test]
    fn a_name_its_neighbour_goes_on_from_shows_its_end() {
        let names = ["Acme Consulting - April", "Acme Consulting - April 2"];
        assert_eq!(shown(&names, 14), ["Acme…April", "Acme…April 2"]);
    }

    #[test]
    fn a_cut_never_splits_a_character() {
        // Families that differ inside one emoji, and an accent of its own.
        let names = [
            "e\u{301}te\u{301} long shared start 👨\u{200d}👩\u{200d}👧 a.png",
            "e\u{301}te\u{301} long shared start 👨\u{200d}👩\u{200d}👦 b.png",
        ];
        assert_eq!(
            shown(&names, 14),
            [
                "e\u{301}te\u{301}…start 👨\u{200d}👩\u{200d}👧 a.png",
                "e\u{301}te\u{301}…start 👨\u{200d}👩\u{200d}👦 b.png"
            ]
        );
    }

    #[test]
    fn points_do_not_depend_on_the_order_listed() {
        assert_eq!(points(&[]), Vec::<u32>::new());
        assert_eq!(points(&["ab", "", "b", "a", "abc"]), [2, 0, 0, 1, 2]);
    }
}
