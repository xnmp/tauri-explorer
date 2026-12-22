//! Where a launch goes (`src-tauri/src/window_launch.rs`,
//! `src/lib/domain/window-launch-plan.ts`, `native-launch.ts`).
//!
//! A second process of the same profile hands its launch to the running
//! one (`model::single_instance`), which opens it in a new window, or with
//! `--new-tab` as a tab of the window the user last focused (#1478). The
//! first process restores its session, its active pane moved to the launch
//! folder unless that folder says nothing (home or the root, `0b18a53d8`).

use serde::{Deserialize, Serialize};

/// One launch handed over by a secondary process (`LaunchRequest`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchRequest {
    /// An absolute wire path, resolved by the secondary process.
    pub path: String,
    /// Open as a tab of the target window instead of a new window.
    pub new_tab: bool,
}

/// The longest path a handed-over launch may carry (`Requests::push`).
pub const MAX_LAUNCH_PATH: usize = 8192;

impl LaunchRequest {
    /// Whether the running process should act on it: a non-empty path of
    /// bounded length without NUL (`Requests::push`).
    pub fn is_valid(&self) -> bool {
        !self.path.is_empty() && self.path.len() <= MAX_LAUNCH_PATH && !self.path.contains('\0')
    }
}

/// One open explorer window as a launch target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub id: u64,
    pub visible: bool,
    pub focused: bool,
}

/// The window that receives a handed-over launch (`choose_target`): the
/// focused visible window, else the most recently focused visible one
/// (`recent`, oldest first), else the visible one with the lowest id.
pub fn choose_target(candidates: &[Candidate], recent: &[u64]) -> Option<u64> {
    let mut eligible: Vec<&Candidate> = candidates.iter().filter(|c| c.visible).collect();
    eligible.sort_by_key(|c| c.id);
    eligible
        .iter()
        .find(|c| c.focused)
        .or_else(|| {
            recent
                .iter()
                .rev()
                .find_map(|id| eligible.iter().find(|c| c.id == *id))
        })
        .or_else(|| eligible.first())
        .map(|c| c.id)
}

/// The folder the restored session's active pane opens instead of its
/// saved one (`planWindowLaunch`'s `overridePath`): the launch folder,
/// unless it is home or the root, which name no place in particular.
pub fn session_override<'a>(launch_dir: Option<&'a str>, home: &str) -> Option<&'a str> {
    launch_dir.filter(|dir| {
        let key = |p: &str| {
            let t = p.trim_end_matches('/');
            if t.is_empty() {
                "/".to_string()
            } else {
                t.to_string()
            }
        };
        key(dir) != key(home) && key(dir) != "/"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(id: u64, visible: bool, focused: bool) -> Candidate {
        Candidate {
            id,
            visible,
            focused,
        }
    }

    #[test]
    fn the_focused_window_wins_then_the_last_focused_then_the_lowest() {
        let all = [c(3, true, false), c(1, true, false), c(2, true, true)];
        assert_eq!(choose_target(&all, &[3, 1]), Some(2), "focused");
        let none_focused = [c(3, true, false), c(1, true, false), c(2, true, false)];
        assert_eq!(
            choose_target(&none_focused, &[2, 3]),
            Some(3),
            "last focused"
        );
        assert_eq!(choose_target(&none_focused, &[]), Some(1), "lowest id");
        let hidden = [c(3, false, true), c(5, true, false)];
        assert_eq!(choose_target(&hidden, &[3]), Some(5), "hidden never");
        assert_eq!(choose_target(&[], &[1]), None);
    }

    #[test]
    fn requests_are_bounded() {
        let ok = LaunchRequest {
            path: "/home/u".into(),
            new_tab: false,
        };
        assert!(ok.is_valid());
        let nul = LaunchRequest {
            path: "/a\0b".into(),
            ..ok.clone()
        };
        assert!(!nul.is_valid());
        let long = LaunchRequest {
            path: "/".repeat(MAX_LAUNCH_PATH + 1),
            ..ok.clone()
        };
        assert!(!long.is_valid());
        let empty = LaunchRequest {
            path: String::new(),
            ..ok
        };
        assert!(!empty.is_valid());
    }

    #[test]
    fn home_and_the_root_never_override_the_saved_session() {
        assert_eq!(
            session_override(Some("/home/u/src"), "/home/u"),
            Some("/home/u/src")
        );
        assert_eq!(session_override(Some("/home/u"), "/home/u"), None);
        assert_eq!(session_override(Some("/home/u/"), "/home/u"), None);
        assert_eq!(session_override(Some("/"), "/home/u"), None);
        assert_eq!(session_override(None, "/home/u"), None);
    }
}
