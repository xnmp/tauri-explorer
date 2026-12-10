//! Who takes Tab. GPUI dispatches key bindings before key listeners, so the
//! window's Tab order (`Root`'s focus-next) runs before any field's
//! `on_key_down`. Elements that own Tab take it by binding precedence
//! instead, from a key context deeper than the window's:
//!
//! - [`FIELD`]: a field that may take Tab (the address bar's suggestions,
//!   AI Rename's hint). Its owner handles [`FieldTab`] and calls
//!   `cx.propagate()` when it has nothing to take, so the window's order
//!   applies.
//! - [`MODAL`]: a modal layer (`Modal.svelte`'s `trapTab`). Tab and
//!   Shift+Tab cycle among the Tab stops inside it, wrapping, and never
//!   leave it; with none inside, focus stays.

use gpui_kit::*;

/// The key context of a field that may take Tab.
pub const FIELD: &str = "TabField";
/// The key context of a modal layer that traps Tab.
pub const MODAL: &str = "TabTrap";

/// Tab or Shift+Tab in a [`FIELD`].
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct FieldTab {
    pub back: bool,
}

/// Tab or Shift+Tab in a [`MODAL`] layer.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct TrapTab {
    pub back: bool,
}

/// Stops tried before a trap gives up, a backstop only: a walk ends as
/// soon as it meets a stop twice or comes back to where it started.
const MAX_STEPS: usize = 512;

/// Registers both contexts' Tab bindings (`ui::init`).
pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FieldTab { back: false }, Some(FIELD)),
        KeyBinding::new("shift-tab", FieldTab { back: true }, Some(FIELD)),
        KeyBinding::new("tab", TrapTab { back: false }, Some(MODAL)),
        KeyBinding::new("shift-tab", TrapTab { back: true }, Some(MODAL)),
    ]);
}

/// `layer`'s key context: [`MODAL`], named so a trap knows its own layer
/// from another modal's.
fn modal_context(layer: &'static str) -> KeyContext {
    let mut context = KeyContext::default();
    context.add(MODAL);
    context.set("layer", layer);
    context
}

/// Makes `el` the modal layer `layer`: Tab and Shift+Tab inside it cycle
/// among its own stops (`trapTab`).
pub fn modal<E: InteractiveElement>(el: E, layer: &'static str) -> E {
    el.key_context(modal_context(layer))
        .on_action(move |a: &TrapTab, window, cx| trap(layer, a.back, window, cx))
}

/// Whether the focused element sits inside modal layer `layer`.
fn inside(layer: &'static str, window: &Window) -> bool {
    window
        .context_stack()
        .iter()
        .any(|c| c.contains(MODAL) && c.get("layer").is_some_and(|l| l.as_ref() == layer))
}

/// `trapTab`: moves focus to the next (or previous) Tab stop inside `layer`
/// in the window's order, wrapping round; with no stop inside, focus stays
/// where it was.
fn trap(layer: &'static str, back: bool, window: &mut Window, cx: &mut App) {
    let start = window.focused(cx);
    let found = walk(start.clone(), || {
        if back {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        (window.focused(cx), inside(layer, window))
    })
    .found;
    if !found {
        if let Some(start) = start {
            window.focus(&start, cx);
        }
    }
}

/// How a trap's walk through the window's order ended.
#[derive(Debug, PartialEq, Eq)]
struct Walk {
    /// It reached a stop inside the layer.
    found: bool,
    /// Steps taken.
    steps: usize,
}

/// Steps (`step` moves focus on and says where it landed and whether that
/// is inside the layer) until a stop inside the layer, or until the walk
/// meets a stop a second time, comes back to `start` or loses focus: the
/// window's whole order seen once, with none inside. A start that is no
/// Tab stop (a dialog's own root) never comes round again, so the repeat
/// ends that walk.
fn walk<T: PartialEq>(start: Option<T>, mut step: impl FnMut() -> (Option<T>, bool)) -> Walk {
    let mut seen: Vec<T> = Vec::new();
    for steps in 1..=MAX_STEPS {
        let (now, inside) = step();
        if inside {
            return Walk { found: true, steps };
        }
        match now {
            Some(now) if Some(&now) != start.as_ref() && !seen.contains(&now) => seen.push(now),
            _ => {
                return Walk {
                    found: false,
                    steps,
                }
            }
        }
    }
    Walk {
        found: false,
        steps: MAX_STEPS,
    }
}

#[cfg(test)]
mod tests {
    use super::{walk, Walk};

    /// A window order of `stops` stops (0..), wrapping, those in `inside`
    /// in the layer; focus starts at `start`, which may be no stop.
    fn order(stops: usize, start: usize, inside: &[usize]) -> Walk {
        let mut at = start;
        walk(Some(start), || {
            at = if at >= stops { 0 } else { (at + 1) % stops };
            (Some(at), inside.contains(&at))
        })
    }

    #[test]
    fn the_next_stop_inside_ends_the_walk() {
        assert_eq!(
            order(6, 0, &[3]),
            Walk {
                found: true,
                steps: 3
            }
        );
        assert_eq!(
            order(6, 4, &[1, 3]),
            Walk {
                found: true,
                steps: 3
            }
        );
    }

    #[test]
    fn a_layer_with_no_stops_costs_one_round_of_the_order() {
        // From a stop: back at the start after the round.
        assert_eq!(
            order(5, 2, &[]),
            Walk {
                found: false,
                steps: 5
            }
        );
        // From no stop (a dialog's root, 99): the first repeat ends it.
        assert_eq!(
            order(5, 99, &[]),
            Walk {
                found: false,
                steps: 6
            }
        );
        // An order with no stops at all: focus lost on the first step.
        assert_eq!(
            walk(Some(1), || (None::<usize>, false)),
            Walk {
                found: false,
                steps: 1
            }
        );
    }
}
