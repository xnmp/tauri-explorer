//! GTK's interface font, read as GTK 3 reads it (KIT-B-R2): the WebView's
//! `title` tooltip is GTK's, so its label is in `gtk-font-name`, a Pango
//! font description such as `Adwaita Sans 11` or `Cantarell Bold 11`.
//! GTK takes it from `org.gnome.desktop.interface font-name` where the
//! schema is installed, else `gtk-3.0/settings.ini`, else `Sans 10`.

/// GTK 3's own `gtk-font-name` when nothing sets one.
pub const GTK_DEFAULT: &str = "Sans 10";

/// Pango's style, variant, weight, stretch and gravity words, which a
/// description lists between its families and its size.
const STYLE_WORDS: &[&str] = &[
    "normal",
    "roman",
    "oblique",
    "italic",
    "small-caps",
    "all-small-caps",
    "petite-caps",
    "all-petite-caps",
    "unicase",
    "title-caps",
    "thin",
    "ultra-light",
    "extra-light",
    "light",
    "semi-light",
    "demi-light",
    "book",
    "regular",
    "medium",
    "semi-bold",
    "demi-bold",
    "bold",
    "ultra-bold",
    "extra-bold",
    "heavy",
    "black",
    "ultra-black",
    "extra-black",
    "ultra-condensed",
    "extra-condensed",
    "condensed",
    "semi-condensed",
    "semi-expanded",
    "expanded",
    "extra-expanded",
    "ultra-expanded",
    "not-rotated",
    "south",
    "upside-down",
    "north",
    "rotated-left",
    "east",
    "rotated-right",
    "west",
];

/// The first family a Pango font description names, as
/// `pango_font_description_from_string` reads it: the size and then the
/// style words come off its end, and the families before them are a
/// comma list. `None` when it names no family.
pub fn family(description: &str) -> Option<&str> {
    fn is_sep(c: char) -> bool {
        c.is_whitespace() || c == ','
    }
    /// `s` without its last word, and that word.
    fn split_last(s: &str) -> Option<(&str, &str)> {
        let s = s.trim_end_matches(is_sep);
        let at = s
            .char_indices()
            .rev()
            .find(|&(_, c)| is_sep(c))
            .map_or(0, |(i, c)| i + c.len_utf8());
        (at < s.len()).then(|| (s[..at].trim_end_matches(is_sep), &s[at..]))
    }
    let mut rest = description.trim();
    if let Some((head, last)) = split_last(rest) {
        if last
            .strip_suffix("px")
            .unwrap_or(last)
            .parse::<f32>()
            .is_ok()
        {
            rest = head;
        }
    }
    while let Some((head, last)) = split_last(rest) {
        if !STYLE_WORDS.iter().any(|w| w.eq_ignore_ascii_case(last)) {
            break;
        }
        rest = head;
    }
    let first = rest.split(',').next()?.trim();
    (!first.is_empty()).then_some(first)
}

/// The string `gsettings get` printed (`'Adwaita Sans 11'`), unquoted.
pub fn gsettings_string(output: &str) -> Option<&str> {
    let s = output.trim();
    let s = s
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .or_else(|| s.strip_prefix('"').and_then(|s| s.strip_suffix('"')))?;
    (!s.trim().is_empty()).then_some(s)
}

/// `gtk-font-name` in a `settings.ini`'s `[Settings]` group.
pub fn settings_ini_font(ini: &str) -> Option<&str> {
    let mut in_settings = false;
    ini.lines().map(str::trim).find_map(|line| {
        if line.starts_with('[') {
            in_settings = line == "[Settings]";
            return None;
        }
        let (key, value) = line.split_once('=')?;
        let value = value.trim().trim_matches('"').trim();
        (in_settings && key.trim() == "gtk-font-name" && !value.is_empty()).then_some(value)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_names_its_first_family_without_size_or_style() {
        for (description, want) in [
            ("Adwaita Sans 11", Some("Adwaita Sans")),
            ("Cantarell Bold 11", Some("Cantarell")),
            (
                "Noto Sans CJK JP Semi-Bold Italic 10.5",
                Some("Noto Sans CJK JP"),
            ),
            ("DejaVu Sans, Noto Sans 10", Some("DejaVu Sans")),
            ("Ubuntu, 11", Some("Ubuntu")),
            ("Inter 14px", Some("Inter")),
            ("  Sans  ", Some("Sans")),
            ("Sans", Some("Sans")),
            // A family whose own name ends in a style word keeps it only
            // when Pango would: Pango strips it too.
            ("Fira Sans Book 10", Some("Fira Sans")),
            // Only the last word can be the size.
            ("Source 3 Sans", Some("Source 3 Sans")),
            ("11", None),
            ("Bold 11", None),
            ("", None),
            (",,, 10", None),
            // A multi-byte space splits words too, and does not panic.
            ("Noto\u{a0}Sans\u{3000}Bold\u{a0}10", Some("Noto\u{a0}Sans")),
        ] {
            assert_eq!(family(description), want, "{description:?}");
        }
    }

    #[test]
    fn gsettings_prints_a_quoted_string() {
        assert_eq!(
            gsettings_string("'Adwaita Sans 11'\n"),
            Some("Adwaita Sans 11")
        );
        assert_eq!(gsettings_string("\"Sans 10\""), Some("Sans 10"));
        assert_eq!(gsettings_string("''"), None);
        assert_eq!(gsettings_string("No such schema"), None);
        assert_eq!(gsettings_string(""), None);
    }

    #[test]
    fn settings_ini_names_the_font_in_its_settings_group() {
        let ini = "[Other]\ngtk-font-name=Wrong 9\n[Settings]\ngtk-theme-name=Adwaita\ngtk-font-name = Inter 10\n";
        assert_eq!(settings_ini_font(ini), Some("Inter 10"));
        assert_eq!(
            settings_ini_font("[Settings]\ngtk-font-name=\"Noto Sans 10\""),
            Some("Noto Sans 10")
        );
        assert_eq!(settings_ini_font("[Settings]\ngtk-font-name=\n"), None);
        assert_eq!(settings_ini_font("gtk-font-name=Loose 10"), None);
        assert_eq!(settings_ini_font("garbage\n[Settings\n=="), None);
    }
}
