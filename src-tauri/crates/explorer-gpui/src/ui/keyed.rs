//! A keyboard control drawn by a view that keeps no state for it: a Tab
//! stop kept across frames (`window.use_keyed_state`), drawing the page's
//! `:focus-visible` ring (a 2px `--focus-stroke-outer` outline inset by its
//! width) under keyboard focus, and pressed by Enter and Space as the page's
//! element takes them ([`Keys`]). A pointer click presses it too, and a
//! pointer press leaves the keyboard where it was (the list), as the page's
//! pane click hands focus back there.

use std::rc::Rc;

use gpui_kit::*;

use crate::domain::button_keys::{ButtonKeys, KeyOutcome};
use crate::ui::theme::Tokens;

/// What a control does when pressed.
pub type Press = Rc<dyn Fn(&mut Window, &mut App)>;

/// How a control takes Enter and Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keys {
    /// A `<button>` (`domain::button_keys`): Enter presses on its press,
    /// Space once on its release.
    Button,
    /// A `tabindex="0"` element whose `onkeydown` presses on either key's
    /// press (a sidebar location, a window tab).
    KeyDown,
    /// A `tabindex="0"` element whose `onkeydown` presses on Enter only
    /// (an SCM file row).
    Enter,
    /// An `<input type="checkbox">`: a button's Space, and no Enter.
    Checkbox,
}

/// A control's Tab stop: its element id (unique in the window), its ring's
/// corner radius, how it takes its keys, and whether a pointer click
/// presses it too (not where the element takes the pointer itself, as a
/// window tab does).
pub struct Stop {
    pub id: SharedString,
    pub radius: Pixels,
    pub keys: Keys,
    pub click: bool,
}

/// The stop kept across frames, and the Space that armed it.
struct State {
    handle: FocusHandle,
    keys: ButtonKeys<()>,
}

fn act(outcome: KeyOutcome, press: &Press, window: &mut Window, cx: &mut App) {
    match outcome {
        KeyOutcome::Press => {
            cx.stop_propagation();
            press(window, cx);
        }
        KeyOutcome::Consume => cx.stop_propagation(),
        KeyOutcome::Pass => {}
    }
}

/// A view's method as a control's [`Press`].
pub fn press<V: 'static>(
    cx: &Context<V>,
    f: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Press {
    let view = cx.weak_entity();
    Rc::new(move |w, cx| {
        view.update(cx, |this, cx| f(this, w, cx)).ok();
    })
}

/// Makes `el` the control `stop`, running `press` on its keys and, with
/// `stop.click`, on a pointer click (a click stops there: a crumb's must not
/// reach the bar).
pub fn control<E: StatefulInteractiveElement + ParentElement>(
    el: E,
    stop: Stop,
    press: Press,
    tk: &Tokens,
    window: &mut Window,
    cx: &mut App,
) -> E {
    control_on(el, None, stop, press, tk, window, cx)
}

/// [`control`] on a Tab stop its view keeps (`handle`), so the view can
/// focus it itself (an SCM row the arrows select).
pub fn control_on<E: StatefulInteractiveElement + ParentElement>(
    el: E,
    handle: Option<&FocusHandle>,
    stop: Stop,
    press: Press,
    tk: &Tokens,
    window: &mut Window,
    cx: &mut App,
) -> E {
    let key = SharedString::from(format!("keyed-stop-{}", stop.id));
    let state = window.use_keyed_state(ElementId::Name(key), cx, |_, cx| State {
        handle: cx.focus_handle().tab_stop(true),
        keys: ButtonKeys::default(),
    });
    let handle = handle
        .cloned()
        .unwrap_or_else(|| state.read(cx).handle.clone());
    // An armed Space drops when the control loses focus.
    let focused = handle.is_focused(window);
    state.update(cx, |s, _| {
        s.keys = crate::ui::button_focus(std::mem::take(&mut s.keys), window, |_| focused)
    });
    let ring = crate::ui::pane::FocusRing::focus_visible(&handle, window, cx).then(|| {
        div()
            .id("control-ring")
            .test_support()
            .absolute()
            .inset_0()
            .rounded(stop.radius)
            .border(tk.px(2.))
            .border_color(tk.c(|t| t.focus_stroke))
    });
    let (keys, click) = (stop.keys, stop.click);
    let (on_down, on_up, on_click) = (press.clone(), press.clone(), press);
    let (down_state, up_state) = (state.clone(), state);
    el.track_focus(&handle)
        .key_context(crate::ui::actions::CONTROL)
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_key_down(move |e: &KeyDownEvent, window, cx| {
            let k = &e.keystroke;
            let modified = k.modifiers.modified();
            let outcome = match keys {
                Keys::KeyDown if matches!(k.key.as_str(), "enter" | "space") && !modified => {
                    KeyOutcome::Press
                }
                Keys::Enter if k.key == "enter" && !modified => KeyOutcome::Press,
                Keys::KeyDown | Keys::Enter => KeyOutcome::Pass,
                Keys::Checkbox if k.key == "enter" => KeyOutcome::Pass,
                Keys::Button | Keys::Checkbox => down_state.update(cx, |s, _| {
                    let (next, outcome) =
                        std::mem::take(&mut s.keys).key_down((), &k.key, modified, e.is_held);
                    s.keys = next;
                    outcome
                }),
            };
            act(outcome, &on_down, window, cx);
        })
        .on_key_up(move |e: &KeyUpEvent, window, cx| {
            if matches!(keys, Keys::Button | Keys::Checkbox) {
                let outcome = up_state.update(cx, |s, _| {
                    let (next, outcome) = std::mem::take(&mut s.keys).key_up((), &e.keystroke.key);
                    s.keys = next;
                    outcome
                });
                act(outcome, &on_up, window, cx);
            }
        })
        // Its keys press it above; GPUI's own keyboard click would again,
        // and must not stop Space's release on its way to them.
        .on_click(move |e, window, cx| {
            if click && crate::ui::pointer_click(e) {
                cx.stop_propagation();
                on_click(window, cx)
            }
        })
        .children(ring)
}
