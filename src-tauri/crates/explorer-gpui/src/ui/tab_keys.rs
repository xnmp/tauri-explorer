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

/// Stops tried before a trap gives up (a full cycle of the window's order
/// ends it sooner).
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
    for _ in 0..MAX_STEPS {
        if back {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        if inside(layer, window) {
            return;
        }
        let now = window.focused(cx);
        if now.is_none() || now == start {
            break;
        }
    }
    if let Some(start) = start {
        window.focus(&start, cx);
    }
}
