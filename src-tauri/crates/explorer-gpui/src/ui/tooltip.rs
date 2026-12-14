//! Hover tooltips (backlog `KIT-9`). The WebView has no tooltip of its own:
//! it sets `title=` and WebKitGTK shows a GTK 3 tooltip, which the page
//! cannot style. GPUI cannot show a GTK tooltip, so this draws the one the
//! WebView shows on Linux, from GTK 3.24's built-in Adwaita theme (read
//! from the CSS and the `GtkTooltipWindow` template inside
//! `libgtk-3.so.0` 3.24.32, the toolkit WebKit2GTK 4.1 uses):
//!
//! - `tooltip.background { background-color: rgba(0, 0, 0, 0.8); border:
//!   1px solid rgba(255, 255, 255, 0.1) }`, `tooltip { border-radius: 5px }`
//!   (dark and light Adwaita alike);
//! - `tooltip * { padding: 4px; color: white }` on the window's box and
//!   label, inside the template's 6px box margins: 14px from the window's
//!   edge to the text on every side, its 1px border included (the capture
//!   measures 13px inside the border, PIX-4(o));
//! - the label wraps at `max-width-chars` 70, in the GTK font (11pt, about
//!   14.7px, on the default and the measured setup);
//! - GTK's hover timeout, 500ms (`gtk-tooltip-timeout`'s default), which is
//!   GPUI's own tooltip delay; a press or the pointer leaving hides it
//!   (GPUI's tooltip machinery, as GTK).
//!
//! GTK places it centred under the cursor's image (PIX-2(o), PIX-4(o)):
//! its top [`Look::below`] under the pointer and its centre
//! [`Look::right`] right of it, or above the box when it does not fit
//! below, and inside the window (GTK's popup can leave it).
//!
//! KIT-B-R2: the label's `text-shadow: 0 1px black` is a black copy of it
//! 1px lower, under it (GPUI has no text shadow; GTK's has no blur), and
//! it is in GTK's font family ([`GtkFamily`]). The tooltip is the
//! toolkit's, so the app's zoom does not scale it. The kit's tooltip
//! (a popover bubble with a ring and shadow) appears nowhere.
//!
//! GTK's showing rules, which GPUI's machinery lacks (KIT-B-R11): a press
//! hides the tooltip and none shows on that widget again until the pointer
//! leaves it and comes back, and none shows while a popup menu has the
//! pointer grab. GPUI hides a shown tooltip on a press but lets one still
//! waiting for its delay appear, and shows it again on the next move. So
//! every tooltip is attached through [`TooltipExt`], which keeps the rules
//! per window ([`Gate`]):
//!
//! - a target is the element itself: [`TooltipExt`] adds a box over it
//!   (`Target`), whose global element id names it and whose bounds GPUI
//!   lays out with it; its text plays no part, so a toggle whose title
//!   changes on its press stays held and same-titled neighbours are apart;
//! - a press on a target holds it until the pointer leaves its bounds (the
//!   window's own pointer moves say so, `ui::workspace` `pointer_modality`,
//!   whether or not a tooltip was built on the way); a held target builds
//!   an empty tooltip, which GPUI keeps "shown" while the pointer stays;
//! - while a menu holds a [`MenuGuard`], only that menu's own targets
//!   ([`TooltipExt::menu_tooltip`]) show one: the WebView's menus are HTML,
//!   so a disabled row's `title` (`ContextMenu.svelte:477`) shows over its
//!   menu while the window-wide backdrop hides every `title` under it.
//!
//! Not kept: a tooltip GPUI built empty while a menu was open stays empty
//! until the pointer leaves its target, where GTK would show it on the
//! next move once the menu closed.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::*;

#[cfg(target_os = "linux")]
use crate::domain::gtk_font;
use crate::domain::theme::Rgba;
use crate::ui::theme::hsla;

/// A GTK tooltip's measured look (logical px, unscaled by the app zoom).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub fill: Rgba,
    pub stroke: Rgba,
    pub text: Rgba,
    pub radius: f32,
    /// Border to text, every side: 13px, so the box is 14px a side round
    /// the label (the WebView's tooltip-hover capture: 136x45 round a
    /// 106x15 ink box whose side bearings are 1px each; PIX-4(o)).
    pub padding: f32,
    /// 11pt.
    pub font: f32,
    /// Pango's line for it (the capture's 45px box less 28: 17px, where
    /// the normal line rounds to 18).
    pub line: f32,
    /// `max-width-chars: 70` at Pango's approximate character width
    /// (about half an em).
    pub max_width: f32,
    /// How far under the pointer the tooltip's top sits, and how far right
    /// of it its centre: GTK hangs it under the cursor image, a 24px arrow
    /// whose hotspot is 4px in from its top left (the capture, the same in
    /// runs 2026-12-13-143452 and 2026-12-14-125409: top 21px under the
    /// pointer, centre 8px right of it; PIX-4(o)).
    pub below: f32,
    pub right: f32,
}

pub const LOOK: Look = Look {
    fill: Rgba(0, 0, 0, 204),
    stroke: Rgba(255, 255, 255, 26),
    text: Rgba(255, 255, 255, 255),
    radius: 5.,
    padding: 13.,
    font: 11. * 96. / 72.,
    line: 17.,
    max_width: 70. * (11. * 96. / 72.) * 0.5,
    below: 21.,
    right: 8.,
};

/// Attaches GTK's tooltip to an element (every tooltip in the shell goes
/// through here, so [`Gate`]'s rules hold for all of them).
pub trait TooltipExt: StatefulInteractiveElement + ParentElement + Sized {
    /// The element's `title`: `text` after GTK's hover delay.
    fn gtk_tooltip(self, text: impl Into<SharedString>) -> Self {
        attach(self, text.into(), Scope::Window)
    }

    /// The `title` of a row inside the menu `menu` holds: it shows while
    /// that menu is open, as the WebView's HTML menu shows its rows'.
    fn menu_tooltip(self, text: impl Into<SharedString>, menu: &MenuGuard) -> Self {
        attach(self, text.into(), Scope::Menu(menu.id))
    }
}

impl<E: StatefulInteractiveElement + ParentElement + Sized> TooltipExt for E {}

/// Where a target sits: in the window, or inside the menu with this id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Window,
    Menu(u64),
}

/// A target's identity: its `Target` box's global element id, filled in
/// when GPUI lays the element out (before any tooltip of it is built).
type Key = Rc<RefCell<Option<GlobalElementId>>>;

fn attach<E: TooltipExt>(el: E, text: SharedString, scope: Scope) -> E {
    let key: Key = Rc::default();
    let built = key.clone();
    el.tooltip(move |window, cx| {
        let target = built.borrow().clone();
        let client = window.window_handle().window_id().as_u64();
        if Gate::admit(client, target.as_ref(), scope, cx) {
            let at = window.mouse_position();
            cx.new(|_| Tooltip {
                text: text.clone(),
                at,
            })
            .into()
        } else {
            cx.new(|_| Held).into()
        }
    })
    .child(Target { key })
}

/// A tooltip's text, drawn as GTK draws it.
struct Tooltip {
    text: SharedString,
    /// The pointer when it showed: GTK's tooltip stays put.
    at: Point<Pixels>,
}

/// A tooltip GTK would not show: nothing drawn.
struct Held;

impl Render for Held {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The box over a tooltip's element (absolute, inset 0, drawing nothing):
/// it names the target, follows its bounds, and holds it on a press.
struct Target {
    key: Key,
}

impl Element for Target {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Some("tooltip-target".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            position: Position::Absolute,
            inset: Edges::all(px(0.).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Option<Hitbox> {
        *self.key.borrow_mut() = Some(id?.clone());
        Some(window.insert_hitbox(bounds, HitboxBehavior::Normal))
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        _: &mut App,
    ) {
        let (Some(id), Some(hitbox)) = (id.cloned(), hitbox.take()) else {
            return;
        };
        let client = window.window_handle().window_id().as_u64();
        // A press on the target (not on something drawn over it) holds it.
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && hitbox.is_hovered_at(e.position, window) {
                Gate::press(client, &id, bounds, cx);
            }
        });
    }
}

/// One window's tooltip rules state.
#[derive(Debug, Default)]
struct WindowGate {
    /// Pressed targets and their bounds at the press: held until the
    /// pointer is outside them. Only targets under the pointer stay (every
    /// move drops the rest), so this is as long as targets nest.
    held: Vec<(GlobalElementId, Bounds<Pixels>)>,
    /// The ids of the menus open in the window ([`MenuGuard`]).
    menus: Vec<u64>,
    next_menu: u64,
}

impl WindowGate {
    /// The pointer is at `at`: targets it left are no longer held.
    fn pointer_at(&mut self, at: Point<Pixels>) {
        self.held.retain(|(_, bounds)| bounds.contains(&at));
    }
}

/// GTK's tooltip rules per window, by window id. An entry is made only for
/// a live window (its events, layout and menus) and [`forget`] drops a
/// closed window's; a menu that outlives its window keeps its window's
/// state alive only through its own handle, never in the map.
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

    /// Whether the tooltip of `target` (in `scope`), due now, shows.
    fn admit(client: u64, target: Option<&GlobalElementId>, scope: Scope, cx: &App) -> bool {
        let Some(gate) = Self::get(client, cx) else {
            return true;
        };
        let g = gate.borrow();
        if target.is_some_and(|t| g.held.iter().any(|(h, _)| h == t)) {
            return false;
        }
        // A menu takes the pointer: only its own rows' tooltips show.
        match scope {
            Scope::Window => g.menus.is_empty(),
            Scope::Menu(menu) => g.menus.contains(&menu),
        }
    }

    /// `target` was pressed: held while the pointer stays in `bounds`.
    fn press(client: u64, target: &GlobalElementId, bounds: Bounds<Pixels>, cx: &mut App) {
        let gate = Self::window(client, cx);
        let mut g = gate.borrow_mut();
        match g.held.iter_mut().find(|(h, _)| h == target) {
            Some(held) => held.1 = bounds,
            None => g.held.push((target.clone(), bounds)),
        }
    }
}

/// The pointer moved to `at` in `window`: a held target it left lets go,
/// whether or not a tooltip was built for it meanwhile.
pub fn pointer_moved(window: &Window, at: Point<Pixels>, cx: &mut App) {
    let client = window.window_handle().window_id().as_u64();
    if let Some(gate) = Gate::get(client, cx) {
        gate.borrow_mut().pointer_at(at);
    }
}

/// The pointer left `window`: it left every target.
pub fn pointer_left(window: &Window, cx: &mut App) {
    let client = window.window_handle().window_id().as_u64();
    if let Some(gate) = Gate::get(client, cx) {
        gate.borrow_mut().held.clear();
    }
}

/// The window closed: its state goes.
pub fn forget(client: u64, cx: &mut App) {
    if let Some(gate) = cx.try_global::<Gate>() {
        if gate.0.contains_key(&client) {
            cx.global_mut::<Gate>().0.remove(&client);
        }
    }
}

/// Whether a menu holds back `window`'s tooltips (tests).
pub fn menu_holds(window: &Window, cx: &App) -> bool {
    let client = window.window_handle().window_id().as_u64();
    Gate::get(client, cx).is_some_and(|g| !g.borrow().menus.is_empty())
}

/// Whether the rules keep any state for window `client` (tests: a closed
/// window keeps none).
pub fn tracks_window(client: u64, cx: &App) -> bool {
    cx.try_global::<Gate>()
        .is_some_and(|g| g.0.contains_key(&client))
}

/// Held by an open popup menu (the file menu and its kin, the tab menu,
/// the history menu, the git graph's menus): while it lives, its window
/// shows no tooltip but its own rows' ([`TooltipExt::menu_tooltip`]), as
/// GTK shows none while a menu has the pointer grab and the WebView's
/// menus lay a window-wide backdrop over every `title`. Keep it inside the
/// menu's own state, so it goes when the menu does.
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
        // The window's state, or what is left of a closed window's: never
        // the map, so a late drop revives nothing.
        let id = self.id;
        self.gate.borrow_mut().menus.retain(|m| *m != id);
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = LOOK;
        let text = self.text.clone();
        // The cursor's box, `below` round the pointer: the tooltip hangs
        // centred under it, or sits over it when there is no room below.
        let cursor = Bounds::new(
            point(self.at.x + px(l.right), self.at.y - px(l.below)),
            size(px(0.), px(2. * l.below)),
        );
        anchored()
            .attach(cursor, Anchor::BottomCenter)
            .anchor(Anchor::TopCenter)
            .snap_to_window()
            .child(
                div()
                    .id("tooltip")
                    .test_support()
                    .max_w(px(l.max_width))
                    .p(px(l.padding))
                    .rounded(px(l.radius))
                    .bg(hsla(l.fill))
                    .border_1()
                    .border_color(hsla(l.stroke))
                    .text_size(px(l.font))
                    // GTK's own tooltip, not page text: no tracking.
                    .letter_spacing(px(0.))
                    .line_height(px(l.line))
                    .font_weight(FontWeight::NORMAL)
                    .font_family(gtk_family(cx))
                    .child(
                        div()
                            .relative()
                            .child(
                                div()
                                    .id("tooltip-shadow")
                                    .absolute()
                                    .top(px(1.))
                                    .left_0()
                                    .right_0()
                                    .text_color(hsla(SHADOW))
                                    .child(text.clone().test_text(text.clone())),
                            )
                            .child(
                                div()
                                    .id("tooltip-label")
                                    .test_support()
                                    .relative()
                                    .text_color(hsla(l.text))
                                    .child(text.clone().test_text(text)),
                            ),
                    ),
            )
    }
}

/// `tooltip * { text-shadow: 0 1px black }`.
const SHADOW: Rgba = Rgba(0, 0, 0, 255);

/// GTK's interface font family, which its tooltip label is in, once
/// [`resolve_gtk_family`] has found it; the shell's UI face until then, and
/// wherever none is set (tests, macOS, Windows).
pub struct GtkFamily(pub SharedString);

impl Global for GtkFamily {}

fn gtk_family(cx: &App) -> SharedString {
    cx.try_global::<GtkFamily>()
        .map_or_else(|| crate::ui::theme::UI_FONT.into(), |f| f.0.clone())
}

/// Reads `gtk-font-name` off the UI thread at startup, as GTK 3 reads it:
/// the desktop portal's `org.gnome.desktop.interface font-name` (GSettings,
/// as GPUI reads the cursor theme), else `gtk-3.0/settings.ini`. The
/// family is kept when the text system has it ([`gtk_font::family`]); an
/// alias such as GTK's default `Sans` (or an uninstalled family) is
/// resolved through fontconfig off the UI thread, falling back to the UI
/// face if neither yields an installed family.
pub fn resolve_gtk_family(cx: &mut App) {
    #[cfg(target_os = "linux")]
    {
        let read = cx.background_executor().spawn(async {
            let portal = async {
                let settings = ashpd::desktop::settings::Settings::new().await.ok()?;
                settings
                    .read::<String>("org.gnome.desktop.interface", "font-name")
                    .await
                    .ok()
            };
            match portal.await {
                Some(name) => Some(name),
                None => {
                    let dir = dirs::config_dir()?;
                    let ini = std::fs::read_to_string(dir.join("gtk-3.0/settings.ini")).ok()?;
                    gtk_font::settings_ini_font(&ini).map(str::to_string)
                }
            }
        });
        cx.spawn(async move |cx| {
            let Some(description) = read.await else {
                return;
            };
            let alias = cx.update(|cx| {
                let names = cx.text_system().all_font_names();
                if let Some(family) =
                    gtk_font::family(&description, |n| names.iter().any(|f| f == n))
                {
                    cx.set_global(GtkFamily(family.into()));
                    return None;
                }
                gtk_font::alias_query(&description).map(str::to_string)
            });
            let Some(query) = alias else {
                return;
            };
            let matched = cx
                .background_executor()
                .spawn(async move { crate::ui::theme::fc_match_family(&query) })
                .await;
            let Some(family) = matched else {
                return;
            };
            cx.update(|cx| {
                let names = cx.text_system().all_font_names();
                if names.iter().any(|f| f == &family) {
                    cx.set_global(GtkFamily(family.into()));
                }
            });
        })
        .detach();
    }
    #[cfg(not(target_os = "linux"))]
    let _ = cx;
}
