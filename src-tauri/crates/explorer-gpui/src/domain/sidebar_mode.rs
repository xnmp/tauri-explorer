//! The sidebar's three styles (#2446): full, icons with names and icons only.
//! Which one a drag of its edge ends in, and the initials that stand for
//! entries whose icons look alike.

use unicode_segmentation::UnicodeSegmentation as _;

use crate::domain::panel_resize::SIDEBAR;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarMode {
    #[default]
    Full,
    /// An icon with a small name under it.
    Names,
    Icons,
}

impl SidebarMode {
    pub const ALL: [SidebarMode; 3] = [SidebarMode::Full, SidebarMode::Names, SidebarMode::Icons];

    /// A stored style; full for one it does not know.
    pub fn parse(stored: &str) -> SidebarMode {
        let known = |mode: &SidebarMode| mode.as_str() == stored;
        Self::ALL.into_iter().find(known).unwrap_or_default()
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SidebarMode::Full => "full",
            SidebarMode::Names => "names",
            SidebarMode::Icons => "icons",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SidebarMode::Full => "Full",
            SidebarMode::Names => "Icons with Names",
            SidebarMode::Icons => "Icons Only",
        }
    }

    /// The style's place among them, for its width to glide between.
    pub fn stand(self) -> f32 {
        match self {
            SidebarMode::Icons => 0.0,
            SidebarMode::Names => 1.0,
            SidebarMode::Full => 2.0,
        }
    }

    /// The width at `stand`, `full` being the full style's.
    pub fn width_between(stand: f32, full: f32) -> f32 {
        let (icons, names) = (44.0, 72.0);
        match stand.clamp(0.0, 2.0) {
            s if s <= 1.0 => icons + (names - icons) * s,
            s => names + (full - names) * (s - 1.0),
        }
    }

    /// A narrow style's width, in design px: it has no other.
    pub fn width(self) -> Option<f32> {
        match self {
            SidebarMode::Full => None,
            narrow => Some(Self::width_between(narrow.stand(), 0.0)),
        }
    }
}

/// Where the edge of a sidebar in `mode` stands at pointer width `raw`: the
/// style a release there leaves it in, and the full style's width. It is full,
/// at its least width if need be, down to halfway from that to the narrow
/// style's width; under that, narrow: as it was, or, collapsed, `narrow`.
pub fn dragged_to(mode: SidebarMode, narrow: SidebarMode, raw: f32) -> (SidebarMode, f32) {
    let strip = match mode {
        SidebarMode::Full => narrow,
        mode => mode,
    };
    let halfway = (strip.width().unwrap_or(SIDEBAR.min) + SIDEBAR.min) / 2.0;
    let to = if raw >= halfway {
        SidebarMode::Full
    } else {
        strip
    };
    (to, SIDEBAR.clamp(raw))
}

/// Two letters for `name`: the first of its first two words, or of its one
/// word, capitals. A letter is what the reader sees as one, so an emoji or an
/// accented letter stays whole.
pub fn initials(name: &str) -> String {
    let mut words = name
        .split(|c: char| c.is_whitespace() || "-_./\\()[]".contains(c))
        .filter(|word| !word.is_empty());
    let letters = |word: &str, n: usize| -> String { word.graphemes(true).take(n).collect() };
    let two = match (words.next(), words.next()) {
        (Some(first), Some(second)) => letters(first, 1) + &letters(second, 1),
        (Some(only), None) => letters(only, 2),
        (None, _) => letters(name.trim(), 2),
    };
    two.to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_are_stored_by_name_and_an_unknown_one_is_full() {
        for mode in SidebarMode::ALL {
            assert_eq!(SidebarMode::parse(mode.as_str()), mode);
        }
        for stored in ["", "Icons", "rail"] {
            assert_eq!(SidebarMode::parse(stored), SidebarMode::Full);
        }
    }

    #[test]
    fn each_style_stands_at_its_width() {
        let at = |mode: SidebarMode| SidebarMode::width_between(mode.stand(), 260.0);
        assert_eq!(at(SidebarMode::Full), 260.0);
        for mode in [SidebarMode::Names, SidebarMode::Icons] {
            assert_eq!(Some(at(mode)), mode.width());
        }
    }

    #[test]
    fn a_drag_past_halfway_changes_the_style_and_short_of_it_stops_at_the_least_width() {
        use SidebarMode::*;
        assert_eq!(dragged_to(Full, Names, 250.0), (Full, 250.0));
        assert_eq!(dragged_to(Full, Names, 180.0), (Full, 180.0));
        // Names is 72 wide and Icons 44, so halfway to 180 is 126 and 112.
        assert_eq!(dragged_to(Full, Names, 126.0), (Full, 180.0));
        assert_eq!(dragged_to(Full, Names, 125.0).0, Names);
        assert_eq!(dragged_to(Full, Icons, 112.0), (Full, 180.0));
        assert_eq!(dragged_to(Full, Icons, 111.0).0, Icons);
        assert_eq!(dragged_to(Names, Icons, 100.0).0, Names, "as it was");
        assert_eq!(dragged_to(Icons, Names, 112.0), (Full, 180.0));
        assert_eq!(dragged_to(Icons, Icons, 300.0), (Full, 300.0));
        assert_eq!(dragged_to(Icons, Icons, 900.0), (Full, 400.0));
    }

    #[test]
    fn initials_are_two_letters_of_any_name() {
        for (name, two) in [
            ("Projects", "PR"),
            ("my work", "MW"),
            ("tauri-explorer", "TE"),
            ("a_b_c", "AB"),
            ("x", "X"),
            ("données été", "DÉ"),
            ("文档 资料", "文资"),
            ("документы", "ДО"),
            ("👩‍👩‍👧 family", "👩‍👩‍👧F"),
            ("👍🏽", "👍🏽"),
            ("  spaced  out ", "SO"),
            (".config", "CO"),
            ("--", "--"),
            ("", ""),
        ] {
            assert_eq!(initials(name), two, "{name}");
        }
    }
}
