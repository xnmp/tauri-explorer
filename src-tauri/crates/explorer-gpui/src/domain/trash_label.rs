//! The user-facing name of the system trash (#1919, `domain/trash-label.ts`):
//! "Recycle Bin" on Windows, "Trash" elsewhere. Messages that name the trash
//! go through [`trash_text`]. (The sidebar row and the delete dialog say
//! "Recycle Bin" everywhere, as the WebView's do.)

/// Rewrites whole-word "Trash"/"trash" in a user-visible message for the
/// platform; elsewhere than Windows the text is unchanged.
pub fn trash_text(text: &str, windows: bool) -> String {
    if !windows {
        return text.to_string();
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut prev: Option<char> = None;
    while !rest.is_empty() {
        let word = ["Trash", "trash"].iter().find(|w| rest.starts_with(**w));
        if let Some(w) = word {
            let after = rest[w.len()..].chars().next();
            if !prev.is_some_and(is_word) && !after.is_some_and(is_word) {
                out.push_str("Recycle Bin");
                rest = &rest[w.len()..];
                prev = Some('n');
                continue;
            }
        }
        let c = rest.chars().next().expect("non-empty");
        out.push(c);
        prev = Some(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Why the terminal refuses a trash entry (`trash-drop.ts` `NO_PATH`).
pub const TRASH_HAS_NO_PATH: &str = "Items in the Trash have no file path until they are restored.";
/// Why the sidebar's other space refuses one (`DROP_ON_FOLDER`).
pub const TRASH_NEEDS_FOLDER: &str =
    "Drop items from the Trash onto a folder or bookmark to restore them there.";

/// [`trash_text`] for the platform the shell runs on.
pub fn platform_trash_text(text: &str) -> String {
    trash_text(text, cfg!(windows))
}

#[cfg(test)]
mod tests {
    use super::trash_text;

    #[test]
    fn windows_says_recycle_bin_and_others_keep_trash() {
        assert_eq!(
            trash_text("Moved to trash: a.txt", true),
            "Moved to Recycle Bin: a.txt"
        );
        assert_eq!(
            trash_text("Moved to trash: a.txt", false),
            "Moved to trash: a.txt"
        );
        assert_eq!(
            trash_text("Move to Trash failed", true),
            "Move to Recycle Bin failed"
        );
    }

    #[test]
    fn only_whole_words_are_rewritten() {
        assert_eq!(
            trash_text("trashcan.txt moved to trash", true),
            "trashcan.txt moved to Recycle Bin"
        );
        assert_eq!(trash_text("my_trash", true), "my_trash");
        assert_eq!(trash_text("", true), "");
        assert_eq!(trash_text("é trash é", true), "é Recycle Bin é");
    }
}
