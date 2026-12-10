//! Spring-loaded folder peeks (`src/lib/domain/spring-load.ts`, #1242):
//! holding a drag over a closed folder for [`SPRING_LOAD_DELAY`] opens a
//! temporary peek; leaving both the folder and its peek closes it, and so
//! does the drag ending. A pure state machine over plain observations; the
//! view owns the timer.
//!
//! One machine per pane: the WebView's `pane` field is the pane that owns
//! the state here, and an observation outside the pane has no anchors.
//!
//! "Inside" is identity, not geometry (lesson 1242): an observation lists the
//! paths of the rows and peek surfaces under the point, and the point is
//! inside an open peek when one of them is its folder or lies below it.

use std::time::Duration;

use crate::domain::folder_peek::PeekCapability;
use crate::domain::paths;

/// Hover time before a closed folder springs open (`SPRING_LOAD_DELAY_MS`).
pub const SPRING_LOAD_DELAY: Duration = Duration::from_millis(600);

/// Temporary peeks open at once; deeper springs are refused past it, so a
/// drag wandering down a deep tree cannot grow the projection without end.
pub const SPRING_CAP: usize = 16;

/// A folder row under the pointer, with what decides whether it may spring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpringFolder {
    pub path: String,
    /// 0 for an entry of the pane's current folder.
    pub depth: usize,
    pub capability: PeekCapability,
    /// Already open as an ordinary (user-expanded) peek.
    pub expanded: bool,
    /// It is one of the dragged items or lies inside one: a folder never
    /// springs open over or inside itself. The caller answers it only for
    /// the folder under the point, so a drag of many items costs nothing
    /// per move elsewhere.
    pub dragged: bool,
}

/// What is under the drag point.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpringObservation {
    /// Paths of the rows and peek surfaces containing the point (empty when
    /// the point is outside the pane).
    pub anchors: Vec<String>,
    pub folder: Option<SpringFolder>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpringState {
    /// Open temporary peeks, outer first.
    pub open: Vec<String>,
    /// The folder whose delay is running.
    pub pending: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpringEvent {
    Hover(SpringObservation),
    /// The delay of `target` ran out.
    Elapsed(String),
    /// The drag ended (drop, cancel), or the pane navigated.
    End,
}

impl SpringState {
    pub fn is_idle(&self) -> bool {
        self.open.is_empty() && self.pending.is_none()
    }

    pub fn is_open(&self, path: &str) -> bool {
        self.open.iter().any(|p| p == path)
    }
}

/// Whether the point lies inside `target`'s folder row or peek.
fn inside(target: &str, observation: &SpringObservation) -> bool {
    observation
        .anchors
        .iter()
        .any(|anchor| paths::is_within(anchor, target))
}

/// The folder under the pointer, if it may spring open now.
fn candidate(open: &[String], observation: &SpringObservation) -> Option<String> {
    let folder = observation.folder.as_ref()?;
    if folder.expanded || folder.path.is_empty() {
        return None;
    }
    // Tiles panels show top-level folders only; Details and List nest.
    match folder.capability {
        PeekCapability::None => return None,
        PeekCapability::TopLevel if folder.depth != 0 => return None,
        _ => {}
    }
    if folder.dragged {
        return None;
    }
    if open.len() >= SPRING_CAP || open.contains(&folder.path) {
        return None;
    }
    Some(folder.path.clone())
}

/// `stepSpringLoad`.
pub fn step(state: &SpringState, event: SpringEvent) -> SpringState {
    match event {
        SpringEvent::End => SpringState::default(),
        SpringEvent::Elapsed(target) => {
            if state.pending.as_deref() != Some(target.as_str()) {
                return state.clone();
            }
            let mut open = state.open.clone();
            open.push(target);
            SpringState {
                open,
                pending: None,
            }
        }
        SpringEvent::Hover(observation) => {
            // Leaving a peek closes it and every temporary peek opened
            // inside it.
            let closed: Vec<&String> = state
                .open
                .iter()
                .filter(|target| !inside(target, &observation))
                .collect();
            let open: Vec<String> = state
                .open
                .iter()
                .filter(|target| !closed.iter().any(|gone| paths::is_within(target, gone)))
                .cloned()
                .collect();
            let next = candidate(&open, &observation);
            let pending = if next == state.pending {
                state.pending.clone()
            } else {
                next
            };
            SpringState { open, pending }
        }
    }
}

/// `springPeekDropFolder`: `folder` when it is a temporary peek or lies
/// inside one, walking up through `parent_of` (None past the listing's top
/// level). Bounded, so a malformed parent chain cannot loop.
pub fn spring_drop_folder(
    folder: &str,
    temporary: &[String],
    parent_of: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    if temporary.is_empty() {
        return None;
    }
    let mut at = Some(folder.to_string());
    for _ in 0..=SPRING_CAP * 16 {
        let Some(path) = at else { break };
        if temporary.contains(&path) {
            return Some(folder.to_string());
        }
        at = parent_of(&path);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_folder_counts_only_inside_a_temporary_peek() {
        let open = vec!["/r/a".to_string()];
        let parent = |p: &str| match p {
            "/r/a/b" => Some("/r/a".to_string()),
            "/r/a/b/c" => Some("/r/a/b".to_string()),
            _ => None,
        };
        assert_eq!(
            spring_drop_folder("/r/a", &open, parent).as_deref(),
            Some("/r/a")
        );
        assert_eq!(
            spring_drop_folder("/r/a/b/c", &open, parent).as_deref(),
            Some("/r/a/b/c")
        );
        assert_eq!(spring_drop_folder("/r/z", &open, parent), None, "outside");
        assert_eq!(spring_drop_folder("/r/a", &[], parent), None, "no springs");
        // A cyclic chain ends.
        let cycle = |p: &str| Some(if p == "/x" { "/y" } else { "/x" }.to_string());
        assert_eq!(spring_drop_folder("/x", &open, cycle), None);
    }

    fn folder(path: &str, depth: usize) -> SpringFolder {
        SpringFolder {
            path: path.into(),
            depth,
            capability: PeekCapability::Tree,
            expanded: false,
            dragged: false,
        }
    }

    fn over(anchors: &[&str], folder: Option<SpringFolder>) -> SpringEvent {
        SpringEvent::Hover(SpringObservation {
            anchors: anchors.iter().map(|a| a.to_string()).collect(),
            folder,
        })
    }

    fn open_after_delay(state: &SpringState, path: &str) -> SpringState {
        let armed = step(state, over(&[path], Some(folder(path, 0))));
        assert_eq!(armed.pending.as_deref(), Some(path));
        step(&armed, SpringEvent::Elapsed(path.into()))
    }

    #[test]
    fn a_closed_folder_opens_only_when_its_own_delay_runs_out() {
        let s = step(
            &SpringState::default(),
            over(&["/r/a"], Some(folder("/r/a", 0))),
        );
        assert_eq!(s.pending.as_deref(), Some("/r/a"));
        assert!(s.open.is_empty(), "nothing opens before the delay");
        // Moving to another folder re-arms; the old delay is stale.
        let s = step(&s, over(&["/r/b"], Some(folder("/r/b", 0))));
        assert_eq!(
            step(&s, SpringEvent::Elapsed("/r/a".into())),
            s,
            "a stale timer changes nothing"
        );
        let s = step(&s, SpringEvent::Elapsed("/r/b".into()));
        assert_eq!(s.open, ["/r/b"]);
        assert_eq!(s.pending, None);
    }

    #[test]
    fn crossing_into_the_peek_keeps_it_and_leaving_both_closes_it() {
        let s = open_after_delay(&SpringState::default(), "/r/a");
        // A file row inside the peek: its path lies below the folder.
        let s = step(&s, over(&["/r/a/one.txt"], None));
        assert_eq!(s.open, ["/r/a"]);
        // The peek's own surface (a card, a panel) is named by its folder.
        let s = step(&s, over(&["/r/a"], None));
        assert_eq!(s.open, ["/r/a"]);
        // A sibling whose name shares the prefix is outside.
        let s = step(&s, over(&["/r/ab"], None));
        assert!(s.open.is_empty());
    }

    #[test]
    fn a_nested_spring_closes_with_its_outer_peek_but_not_the_reverse() {
        let s = open_after_delay(&SpringState::default(), "/r/a");
        let armed = step(&s, over(&["/r/a/n"], Some(folder("/r/a/n", 1))));
        let s = step(&armed, SpringEvent::Elapsed("/r/a/n".into()));
        assert_eq!(s.open, ["/r/a", "/r/a/n"]);
        // Leaving the inner peek for the outer's rows keeps the outer one.
        let s2 = step(&s, over(&["/r/a/one.txt"], None));
        assert_eq!(s2.open, ["/r/a"]);
        // Leaving the outer closes everything opened inside it.
        let s3 = step(&s, over(&["/r/z.txt"], None));
        assert!(s3.open.is_empty());
    }

    #[test]
    fn refusals_follow_the_webview() {
        let idle = SpringState::default();
        // Already a user peek.
        let mut f = folder("/r/a", 0);
        f.expanded = true;
        assert_eq!(step(&idle, over(&["/r/a"], Some(f))).pending, None);
        // Tiles panels do not nest.
        let mut f = folder("/r/a/n", 1);
        f.capability = PeekCapability::TopLevel;
        assert_eq!(step(&idle, over(&["/r/a/n"], Some(f))).pending, None);
        let mut f = folder("/r/a", 0);
        f.capability = PeekCapability::TopLevel;
        assert_eq!(
            step(&idle, over(&["/r/a"], Some(f))).pending.as_deref(),
            Some("/r/a")
        );
        // Folder Peek off.
        let mut f = folder("/r/a", 0);
        f.capability = PeekCapability::None;
        assert_eq!(step(&idle, over(&["/r/a"], Some(f))).pending, None);
        // A dragged folder never springs over itself or inside itself.
        let mut f = folder("/r/a/n", 1);
        f.dragged = true;
        assert_eq!(step(&idle, over(&["/r/a/n"], Some(f))).pending, None);
    }

    #[test]
    fn the_end_closes_everything_and_the_cap_bounds_the_springs() {
        let mut s = SpringState::default();
        let mut path = String::from("/r");
        for depth in 0..SPRING_CAP + 3 {
            path.push_str("/d");
            let armed = step(&s, over(&[&path], Some(folder(&path, depth))));
            s = step(&armed, SpringEvent::Elapsed(path.clone()));
        }
        assert_eq!(s.open.len(), SPRING_CAP);
        let ended = step(&s, SpringEvent::End);
        assert!(ended.is_idle());
    }

    #[test]
    fn leaving_the_pane_closes_and_disarms() {
        let s = open_after_delay(&SpringState::default(), "/r/a");
        let s = step(&s, over(&["/r/a"], Some(folder("/r/b", 0))));
        let s = step(&s, over(&[], None));
        assert!(s.is_idle());
    }
}
