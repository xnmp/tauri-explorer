//! Auto-enter single subfolder (`settings.autoEnterSingleSubdir`), the
//! descent `explorer.svelte.ts` resolves before it commits a navigation
//! (`resolveAutoEnterTarget`): while a folder's only visible entry is a
//! subfolder, go into it. The intermediate folders are only read, never
//! shown, and the jump is one history entry.

use super::paths;

/// Levels one descent may skip, against symlink loops (`guard < 64`).
pub const MAX_LEVELS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Descent {
    /// The folder to navigate to.
    pub path: String,
    /// How many single-subfolder levels were skipped to reach it.
    pub skipped: usize,
}

/// Descends from `start` while `only_subfolder` names the one subfolder a
/// folder holds (`None`: it holds anything else, or could not be read).
pub fn descend(start: &str, mut only_subfolder: impl FnMut(&str) -> Option<String>) -> Descent {
    let mut path = start.to_string();
    let mut skipped = 0;
    while skipped < MAX_LEVELS {
        let Some(child) = only_subfolder(&path) else {
            break;
        };
        path = child;
        skipped += 1;
    }
    Descent { path, skipped }
}

/// The one subfolder among a folder's visible entries (`(path, is_dir)`),
/// when it is the only entry there.
pub fn only_subfolder<T>(mut visible: impl Iterator<Item = (T, bool)>) -> Option<T> {
    match (visible.next(), visible.next()) {
        (Some((path, true)), None) => Some(path),
        _ => None,
    }
}

/// The info toast after a descent landed (`Entered X (skipped …)`); none
/// when nothing was skipped.
pub fn entered_toast(descent: &Descent) -> Option<String> {
    let levels = match descent.skipped {
        0 => return None,
        1 => "subfolder".to_string(),
        n => format!("{n} subfolders"),
    };
    Some(format!(
        "Entered {} (skipped {levels})",
        paths::basename(&descent.path)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn tree(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn a_chain_of_single_subfolders_is_skipped_to_its_end() {
        let chain = tree(&[("/r", "/r/a"), ("/r/a", "/r/a/b"), ("/r/a/b", "/r/a/b/c")]);
        let d = descend("/r", |p| chain.get(p).cloned());
        assert_eq!(
            d,
            Descent {
                path: "/r/a/b/c".into(),
                skipped: 3
            }
        );
        assert_eq!(
            entered_toast(&d).as_deref(),
            Some("Entered c (skipped 3 subfolders)")
        );
    }

    #[test]
    fn a_folder_with_anything_else_stops_the_descent_and_says_nothing() {
        let d = descend("/r", |_| None);
        assert_eq!(d.path, "/r");
        assert_eq!(entered_toast(&d), None);
        let one = descend("/r", |p| (p == "/r").then(|| "/r/only".to_string()));
        assert_eq!(
            entered_toast(&one).as_deref(),
            Some("Entered only (skipped subfolder)")
        );
    }

    #[test]
    fn a_loop_stops_after_the_guard() {
        let d = descend("/r", |p| Some(format!("{p}/x")));
        assert_eq!(d.skipped, MAX_LEVELS);
    }

    #[test]
    fn only_a_lone_folder_is_entered() {
        assert_eq!(only_subfolder([("/r/a", true)].into_iter()), Some("/r/a"));
        assert_eq!(only_subfolder([("/r/f", false)].into_iter()), None);
        assert_eq!(
            only_subfolder([("/r/a", true), ("/r/b", true)].into_iter()),
            None
        );
        assert_eq!(only_subfolder(std::iter::empty::<(&str, bool)>()), None);
    }
}
