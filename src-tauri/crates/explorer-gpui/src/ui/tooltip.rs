//! Hover tooltips over GPUI's native `.tooltip(...)` with app theme tokens
//! and per-window popup-menu suppression ([`MenuGuard`]).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::{ElementExt, TestTextExt as _};
use gpui_kit::*;

use crate::ui::theme::{hsla, Tokens};

/// Attaches a themed tooltip to an element.
pub trait TooltipExt: StatefulInteractiveElement + ParentElement + Sized {
    fn gtk_tooltip(self, text: impl Into<SharedString>) -> Self {
        attach(self, text.into(), None, Scope::Window, under_pointer)
    }

    /// The tooltip of an icon that shows its name nowhere else: at once,
    /// beside the icon, `name` over `note`.
    fn name_tooltip(self, name: impl Into<SharedString>, note: Option<SharedString>) -> Self
    where
        Self: ElementExt,
    {
        let icon = Rc::new(Cell::new(Bounds::default()));
        let drawn = icon.clone();
        let el = self
            .on_prepaint(move |bounds, _, _| drawn.set(bounds))
            .tooltip_show_delay(Duration::ZERO);
        let place = move |_: &Window| Place::Beside(icon.get());
        attach(el, name.into(), note, Scope::Window, place)
    }

    /// Tooltip of a row inside an open menu (`menu`): shows while that menu
    /// is open even though other window tooltips are suppressed.
    fn menu_tooltip(self, text: impl Into<SharedString>, menu: &MenuGuard) -> Self {
        attach(self, text.into(), None, Scope::Menu(menu.id), under_pointer)
    }
}

impl<E: StatefulInteractiveElement + ParentElement + Sized> TooltipExt for E {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Window,
    Menu(u64),
}

#[derive(Debug, Clone, Copy)]
enum Place {
    Under(Point<Pixels>),
    Beside(Bounds<Pixels>),
}

fn under_pointer(window: &Window) -> Place {
    Place::Under(window.mouse_position())
}

fn attach<E: TooltipExt>(
    el: E,
    text: SharedString,
    note: Option<SharedString>,
    scope: Scope,
    place: impl Fn(&Window) -> Place + 'static,
) -> E {
    el.tooltip(move |window, cx| {
        let client = window.window_handle().window_id().as_u64();
        if Gate::admit(client, scope, cx) {
            let place = place(window);
            cx.new(|_| Tooltip {
                text: text.clone(),
                note: note.clone(),
                place,
            })
            .into()
        } else {
            cx.new(|_| Suppressed).into()
        }
    })
}

struct Tooltip {
    text: SharedString,
    note: Option<SharedString>,
    place: Place,
}

struct Suppressed;

impl Render for Suppressed {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let text = self.text.clone();
        let label = div()
            .id("tooltip-label")
            .test_support()
            .text_color(hsla(tk.t.text_primary))
            .child(text.clone().test_text(text));
        let frame = div()
            .id("tooltip")
            .test_support()
            .bg(hsla(tk.t.acrylic.over(tk.t.background)))
            .border_1()
            .border_color(hsla(tk.t.surface_stroke.over(tk.t.background)));
        match self.place {
            Place::Under(at) => {
                let cursor =
                    Bounds::new(point(at.x + px(8.), at.y - px(20.)), size(px(0.), px(40.)));
                let tip = frame
                    .max_w(px(420.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .shadow_md()
                    .text_size(px(12.5))
                    .line_height(px(17.))
                    .font_weight(FontWeight::NORMAL)
                    .child(label);
                anchored()
                    .attach(cursor, Anchor::BottomCenter)
                    .anchor(Anchor::TopCenter)
                    .snap_to_window()
                    .child(crate::ui::bevel::tip(tip, &tk))
            }
            Place::Beside(icon) => {
                // As far from the icon as its card stands.
                let reach = size(icon.size.width + tk.px(6.), icon.size.height);
                let note = self.note.clone().map(|note| {
                    div()
                        .id("tooltip-note")
                        .test_support()
                        .text_size(tk.text_px(11.))
                        .line_height(tk.px(15.))
                        .text_color(hsla(tk.t.text_secondary))
                        .child(note.clone().test_text(note))
                });
                let tip = frame
                    .max_w(tk.px(360.))
                    .px(tk.px(10.))
                    .py(tk.px(6.))
                    .rounded(tk.radius(6.))
                    .shadow(crate::ui::menus::flyout_shadow(&tk))
                    .flex()
                    .flex_col()
                    .gap(tk.px(1.))
                    .text_size(tk.text_px(12.5))
                    .line_height(tk.px(17.))
                    .child(label.font_weight(FontWeight::MEDIUM))
                    .children(note);
                anchored()
                    .attach(Bounds::new(icon.origin, reach), Anchor::RightCenter)
                    .anchor(Anchor::LeftCenter)
                    .snap_to_window_with_margin(px(8.))
                    .child(crate::ui::bevel::tip(tip, &tk))
            }
        }
    }
}

#[derive(Debug, Default)]
struct WindowGate {
    menus: Vec<u64>,
    next_menu: u64,
}

#[derive(Default)]
struct Gate(HashMap<u64, Rc<RefCell<WindowGate>>>);

impl Global for Gate {}

impl Gate {
    fn window(client: u64, cx: &mut App) -> Rc<RefCell<WindowGate>> {
        cx.default_global::<Gate>()
            .0
            .entry(client)
            .or_default()
            .clone()
    }

    fn get(client: u64, cx: &App) -> Option<Rc<RefCell<WindowGate>>> {
        cx.try_global::<Gate>()?.0.get(&client).cloned()
    }

    fn admit(client: u64, scope: Scope, cx: &App) -> bool {
        let Some(gate) = Self::get(client, cx) else {
            return true;
        };
        let g = gate.borrow();
        match scope {
            Scope::Window => g.menus.is_empty(),
            Scope::Menu(menu) => g.menus.contains(&menu),
        }
    }
}

pub fn forget(client: u64, cx: &mut App) {
    if let Some(gate) = cx.try_global::<Gate>() {
        if gate.0.contains_key(&client) {
            cx.global_mut::<Gate>().0.remove(&client);
        }
    }
}

pub fn menu_holds(window: &Window, cx: &App) -> bool {
    let client = window.window_handle().window_id().as_u64();
    Gate::get(client, cx).is_some_and(|g| !g.borrow().menus.is_empty())
}

pub fn tracks_window(client: u64, cx: &App) -> bool {
    cx.try_global::<Gate>()
        .is_some_and(|g| g.0.contains_key(&client))
}

/// Held by an open popup menu: while it lives, its window suppresses
/// non-menu tooltips.
#[derive(Debug)]
pub struct MenuGuard {
    gate: Rc<RefCell<WindowGate>>,
    id: u64,
}

impl MenuGuard {
    pub fn new(window: &Window, cx: &mut App) -> Self {
        let gate = Gate::window(window.window_handle().window_id().as_u64(), cx);
        let id = {
            let mut g = gate.borrow_mut();
            g.next_menu += 1;
            let id = g.next_menu;
            g.menus.push(id);
            id
        };
        MenuGuard { gate, id }
    }
}

impl Drop for MenuGuard {
    fn drop(&mut self) {
        let id = self.id;
        self.gate.borrow_mut().menus.retain(|m| *m != id);
    }
}
