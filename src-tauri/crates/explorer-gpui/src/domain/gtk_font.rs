//! GTK's interface font family (KIT-B-R2): the WebView's `title` tooltip is
//! GTK's, its label in `gtk-font-name`, a Pango font description such as
//! `Adwaita Sans 11` or `Noto Sans Semi-Bold 10`.

/// The installed family `description` names: its first comma-separated
/// family, shortened a word at a time from the end (the size, then style
/// words such as `Semi-Bold`) until `installed` knows it. `None` when it
/// names none installed, an alias such as `Sans` included (use
/// [`alias_query`] to ask fontconfig).
pub fn family(description: &str, installed: impl Fn(&str) -> bool) -> Option<String> {
    let mut words: Vec<&str> = description.split(',').next()?.split_whitespace().collect();
    while !words.is_empty() {
        let name = words.join(" ");
        if installed(&name) {
            return Some(name);
        }
        words.pop();
    }
    None
}

/// The first family-bearing segment of `description` to pass to fontconfig
/// when [`family`] finds no installed match (an alias such as `Sans`,
/// `Sans-serif`, `Serif`, `Monospace`, or an uninstalled family). Returns
/// `None` when `description` names no family (empty, punctuation or size only).
pub fn alias_query(description: &str) -> Option<&str> {
    let first = description.split(',').next()?.trim();
    first.chars().any(char::is_alphabetic).then_some(first)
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
    fn a_description_names_its_installed_family_without_size_or_style() {
        let installed = |n: &str| ["Adwaita Sans", "Noto Sans", "Inter", "Source 3"].contains(&n);
        for (description, want) in [
            ("Adwaita Sans 11", Some("Adwaita Sans")),
            ("Noto Sans Semi-Bold Italic 10.5", Some("Noto Sans")),
            ("Noto Sans, Inter 10", Some("Noto Sans")),
            ("Inter, 11", Some("Inter")),
            ("  Inter  ", Some("Inter")),
            ("Source 3 Sans 9", Some("Source 3")),
            // An alias or a family that is not installed: none.
            ("Sans 10", None),
            ("Cantarell 11", None),
            ("11", None),
            ("", None),
            (",,, 10", None),
        ] {
            assert_eq!(
                family(description, installed).as_deref(),
                want,
                "{description:?}"
            );
        }
    }

    #[test]
    fn alias_query_keeps_a_family_bearing_prefix_and_skips_bare_sizes() {
        for (description, want) in [
            ("Sans 10", Some("Sans 10")),
            ("Sans Bold 11", Some("Sans Bold 11")),
            ("Sans, Inter 10", Some("Sans")),
            ("Cantarell 11", Some("Cantarell 11")),
            ("11", None),
            ("", None),
            (",,, 10", None),
            ("  10.5 ", None),
        ] {
            assert_eq!(alias_query(description), want, "{description:?}");
        }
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
