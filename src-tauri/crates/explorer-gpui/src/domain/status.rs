//! Status bar text (port of `StatusBar.svelte`).

use super::format::format_size;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KindCounts {
    pub folders: usize,
    pub files: usize,
    /// Sum of file sizes (folders carry no size).
    pub file_bytes: u64,
}

impl KindCounts {
    pub fn total(&self) -> usize {
        self.folders + self.files
    }
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn kind_split(c: &KindCounts) -> Option<String> {
    (c.folders > 0 && c.files > 0).then(|| {
        format!(
            "({}, {})",
            plural(c.folders, "folder"),
            plural(c.files, "file")
        )
    })
}

/// "12 items (2 folders, 10 files) — 3.4 MB"
pub fn listing_summary(listed: &KindCounts) -> String {
    let mut text = plural(listed.total(), "item");
    if let Some(split) = kind_split(listed) {
        text.push(' ');
        text.push_str(&split);
    }
    if listed.file_bytes > 0 {
        text.push_str(" \u{2014} ");
        text.push_str(&format_size(listed.file_bytes));
    }
    text
}

/// "3 selected (1 folder, 2 files) (1.2 MB)"; `None` with nothing selected.
pub fn selection_summary(selected: &KindCounts) -> Option<String> {
    if selected.total() == 0 {
        return None;
    }
    let mut text = format!("{} selected", selected.total());
    if let Some(split) = kind_split(selected) {
        text.push(' ');
        text.push_str(&split);
    }
    if selected.file_bytes > 0 {
        text.push_str(&format!(" ({})", format_size(selected.file_bytes)));
    }
    Some(text)
}

/// The status bar's path as `direction: rtl` shows it (`StatusBar.svelte`):
/// the bidi algorithm resolves a leading run of neutral characters (a path's
/// `/`) to the right-to-left paragraph direction, so it is drawn at the
/// right end ("/home/u" reads "home/u/"). The start then truncates first
/// (the caller ellipsises at the start), keeping the folder's tail.
pub fn rtl_path(path: &str) -> String {
    let lead = path
        .char_indices()
        .find(|(_, c)| c.is_alphanumeric())
        .map_or(path.len(), |(i, _)| i);
    if lead == 0 || lead == path.len() {
        return path.to_string();
    }
    let mut out = path[lead..].to_string();
    out.extend(path[..lead].chars().rev());
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_rtl_path_moves_its_leading_slash_to_the_end() {
        use super::rtl_path;
        assert_eq!(rtl_path("/home/u/proj"), "home/u/proj/");
        assert_eq!(rtl_path("/"), "/", "nothing to reorder");
        assert_eq!(rtl_path(""), "");
        assert_eq!(rtl_path("C:\\Users\\u"), "C:\\Users\\u", "starts strong");
        assert_eq!(rtl_path("/.config/x"), "config/x./");
        assert_eq!(rtl_path("/données/été"), "données/été/");
    }

    use super::*;

    #[test]
    fn listing_text() {
        assert_eq!(listing_summary(&KindCounts::default()), "0 items");
        assert_eq!(
            listing_summary(&KindCounts {
                folders: 1,
                files: 0,
                file_bytes: 0
            }),
            "1 item"
        );
        assert_eq!(
            listing_summary(&KindCounts {
                folders: 2,
                files: 1,
                file_bytes: 1536
            }),
            "3 items (2 folders, 1 file) \u{2014} 1.5 KB"
        );
    }

    #[test]
    fn selection_text() {
        assert_eq!(selection_summary(&KindCounts::default()), None);
        assert_eq!(
            selection_summary(&KindCounts {
                folders: 1,
                files: 0,
                file_bytes: 0
            })
            .unwrap(),
            "1 selected"
        );
        assert_eq!(
            selection_summary(&KindCounts {
                folders: 1,
                files: 2,
                file_bytes: 2048
            })
            .unwrap(),
            "3 selected (1 folder, 2 files) (2 KB)"
        );
    }
}
