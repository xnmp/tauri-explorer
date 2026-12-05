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

#[cfg(test)]
mod tests {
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
