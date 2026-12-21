//! Hover tooltips over GPUI's native `.tooltip(...)` with app theme tokens
//! and per-window popup-menu suppression ([`MenuGuard`]).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::*;

use crate::ui::theme::{hsla, Tokens};

/// Attaches a themed tooltip to an element.
pub trait TooltipExt: StatefulInteractiveElement + ParentElement + Sized {
    fn gtk_tooltip(self, text: impl Into<SharedString>) -> Self {
        attach(self, text.into(), Scope::Window)
    }

    /// Tooltip of a row inside an open menu (`menu`): shows while that menu
    /// is open even though other window tooltips are suppressed.
    fn menu_tooltip(self, text: impl Into<SharedString>, menu: &MenuGuard) -> Self {
        attach(self, text.into(), Scope::Menu(menu.id))
    }
}

impl<E: StatefulInteractiveElement + ParentElement + Sized> TooltipExt for E {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Window,
    Menu(u64),
}

fn attach<E: TooltipExt>(el: E, text: SharedString, scope: Scope) -> E {
    el.tooltip(move |window, cx| {
        let client = window.window_handle().window_id().as_u64();
        if Gate::admit(client, scope, cx) {
            let at = window.mouse_position();
            cx.new(|_| Tooltip {
                text: text.clone(),
                at,
            })
            .into()
        } else {
            cx.new(|_| Suppressed).into()
        }
    })
}

struct Tooltip {
    text: SharedString,
    at: Point<Pixels>,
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
        let cursor = Bounds::new(
            point(self.at.x + px(8.), self.at.y - px(20.)),
            size(px(0.), px(40.)),
        );
        anchored()
            .attach(cursor, Anchor::BottomCenter)
            .anchor(Anchor::TopCenter)
            .snap_to_window()
            .child(
                div()
                    .id("tooltip")
                    .test_support()
                    .max_w(px(420.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .bg(hsla(tk.t.acrylic.over(tk.t.background)))
                    .border_1()
                    .border_color(hsla(tk.t.surface_stroke.over(tk.t.background)))
                    .shadow_md()
                    .text_size(px(12.5))
                    .line_height(px(17.))
                    .font_weight(FontWeight::NORMAL)
                    .child(
                        div()
                            .id("tooltip-label")
                            .test_support()
                            .text_color(hsla(tk.t.text_primary))
                            .child(text.clone().test_text(text)),
                    ),
            )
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

pub fn pointer_moved(_window: &Window, _at: Point<Pixels>, _cx: &mut App) {}

pub fn pointer_left(_window: &Window, _cx: &mut App) {}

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
