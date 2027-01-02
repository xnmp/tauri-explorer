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
    /// Counts one more entry; a folder's size is not counted.
    pub fn add(&mut self, is_dir: bool, size: u64) {
        if is_dir {
            self.folders += 1;
        } else {
            self.files += 1;
            self.file_bytes = self.file_bytes.saturating_add(size);
        }
    }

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

/// A status-bar item: `head` in the item's colour and `detail`, from its
/// leading space on, in `.status-detail`'s `--text-tertiary`
/// (`StatusBar.svelte`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusItem {
    pub head: String,
    pub detail: String,
}

impl StatusItem {
    pub fn text(&self) -> String {
        format!("{}{}", self.head, self.detail)
    }
}

/// "12 items" + " (2 folders, 10 files) — 3.4 MB"
pub fn listing_summary(listed: &KindCounts) -> StatusItem {
    let mut detail = String::new();
    if let Some(split) = kind_split(listed) {
        detail.push(' ');
        detail.push_str(&split);
    }
    if listed.file_bytes > 0 {
        detail.push_str(" \u{2014} ");
        detail.push_str(&format_size(listed.file_bytes));
    }
    StatusItem {
        head: plural(listed.total(), "item"),
        detail,
    }
}

/// "3 selected" + " (1 folder, 2 files) (1.2 MB)"; `None` with nothing
/// selected.
pub fn selection_summary(selected: &KindCounts) -> Option<StatusItem> {
    if selected.total() == 0 {
        return None;
    }
    let mut detail = String::new();
    if let Some(split) = kind_split(selected) {
        detail.push(' ');
        detail.push_str(&split);
    }
    if selected.file_bytes > 0 {
        detail.push_str(&format!(" ({})", format_size(selected.file_bytes)));
    }
    Some(StatusItem {
        head: format!("{} selected", selected.total()),
        detail,
    })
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
        assert_eq!(listing_summary(&KindCounts::default()).text(), "0 items");
        assert_eq!(
            listing_summary(&KindCounts {
                folders: 1,
                files: 0,
                file_bytes: 0
            })
            .text(),
            "1 item"
        );
        assert_eq!(
            listing_summary(&KindCounts {
                folders: 2,
                files: 1,
                file_bytes: 1536
            }),
            StatusItem {
                head: "3 items".into(),
                detail: " (2 folders, 1 file) \u{2014} 1.5 KB".into()
            }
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
            .unwrap()
            .text(),
            "1 selected"
        );
        assert_eq!(
            selection_summary(&KindCounts {
                folders: 1,
                files: 2,
                file_bytes: 2048
            })
            .unwrap(),
            StatusItem {
                head: "3 selected".into(),
                detail: " (1 folder, 2 files) (2 KB)".into()
            }
        );
    }
}
