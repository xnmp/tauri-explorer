//! The title row's own chrome (`TitleBar.svelte`): a drag region that moves
//! and maximises the window, and, off macOS, the minimise / maximise / close
//! buttons.
//!
//! The WebView creates its window undecorated on Linux and Windows and
//! always draws these buttons. gpui-component's `TitleBar` draws its
//! controls only under client-side decorations, so on a compositor that
//! grants server-side decorations (Hyprland, sway and other tiling
//! compositors, which draw no title bar at all) the window had no controls.
//! This row draws them whatever the decoration mode, at the WebView's
//! geometry: 34x30 buttons, 8px radius, a 10-unit 1px stroke glyph in
//! `--text-secondary`, `--control-fill-secondary` on hover, and the
//! critical colour behind a white glyph on the close button's hover.

use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::bevel;
use crate::ui::icons;
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;

/// `.control-btn`: 34x30, after a 4px gap from the tab room.
pub const CONTROL_WIDTH: f32 = 34.0;
pub const CONTROL_HEIGHT: f32 = 30.0;
pub const CONTROLS_GAP: f32 = 4.0;

/// Whether the buttons render (`effectiveWindowControls`): the Show Window
/// Controls setting, never on macOS.
pub fn draws_controls(cx: &App) -> bool {
    let state = crate::ui::app_state::AppState::get(cx);
    crate::domain::titlebar::effective_window_controls(
        state.settings.show_window_controls,
        state.window_os.is_mac(),
    )
}

struct ButtonSpec {
    id: &'static str,
    label: &'static str,
    glyph: &'static str,
    area: WindowControlArea,
    critical: bool,
    action: fn(&mut Window, &mut App),
}

/// The maximise button's name: Restore while the window is maximised.
pub fn maximize_label(maximized: bool) -> &'static str {
    if maximized {
        "Restore"
    } else {
        "Maximize"
    }
}

/// The three buttons, or `None` on macOS (traffic lights) or with the
/// setting off.
pub fn controls(tk: &Tokens, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if !draws_controls(cx) {
        return None;
    }
    let maximized = window.is_maximized();
    let lt = crate::ui::layout::tokens(window, cx);
    let ctrl_h = lt.tab.control_height.min(CONTROL_HEIGHT);
    let size = f32::from(tk.px(10.));
    let specs = [
        ButtonSpec {
            id: "window-minimize",
            label: "Minimize",
            glyph: "win-minimize",
            area: WindowControlArea::Min,
            critical: false,
            action: |w, _| w.minimize_window(),
        },
        ButtonSpec {
            id: "window-maximize",
            label: maximize_label(maximized),
            glyph: if maximized {
                "win-restore"
            } else {
                "win-maximize"
            },
            area: WindowControlArea::Max,
            critical: false,
            action: |w, _| w.zoom_window(),
        },
        ButtonSpec {
            id: "window-close",
            label: "Close",
            glyph: "win-close",
            area: WindowControlArea::Close,
            critical: true,
            action: |w, cx| {
                crate::ui::app_state::AppState::mark_window_closing(
                    w.window_handle().window_id().as_u64(),
                    cx,
                );
                w.remove_window();
            },
        },
    ];
    Some(
        div()
            .id("window-controls")
            .test_support()
            // `.window-controls`: `align-self: center; height: 100%`, so
            // the 30px buttons sit at the bar's top edge, flush right.
            .flex()
            .flex_none()
            .h_full()
            .map(|d| {
                if lt.cutout.is_some() {
                    d.items_end().pb(tk.px(2.))
                } else {
                    d.items_start()
                }
            })
            .ml(tk.px(CONTROLS_GAP))
            .when(tk.bevel.is_some(), |d| d.mr(tk.px(2.)))
            .children(specs.into_iter().map(|spec| {
                let hover = if spec.critical {
                    crate::domain::theme::Rgba(255, 255, 255, 255)
                } else {
                    tk.t.text_primary
                };
                let hover_bg = if spec.critical {
                    tk.c(|t| t.critical)
                } else {
                    tk.c(|t| t.control_fill_secondary)
                };
                let el = div()
                    .id(spec.id)
                    .test_support()
                    .group(spec.id)
                    .relative()
                    .flex_none()
                    .w(tk.px(CONTROL_WIDTH))
                    .h(tk.px(ctrl_h))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(tk.radius(8.))
                    .hover(move |s| s.bg(hover_bg))
                    .gtk_tooltip(spec.label)
                    // Windows hit-tests these areas natively (HTMIN / HTMAX /
                    // HTCLOSE, snap layouts on maximise). It hands the non-client
                    // press to GPUI first, and a press GPUI handles never reaches
                    // the native action, so only Linux listens for the click
                    // (gpui-component's `TitleBar` does the same).
                    .window_control_area(spec.area)
                    .when(cfg!(target_os = "linux"), |d| {
                        d.on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                    });
                let el = match &tk.bevel {
                    Some(b) => bevel::button(el, true, b, tk)
                        .w(tk.px(22.))
                        .h(tk.px(20.))
                        .mt(tk.px(7.))
                        .mr(tk.px(2.))
                        .child(bevel::glyph(spec.glyph, b, tk)),
                    None => el.children(icons::hover_swap(
                        spec.id,
                        icons::glyph(spec.glyph, tk.t.text_secondary),
                        icons::glyph(spec.glyph, hover),
                        size,
                    )),
                };
                let press: crate::ui::keyed::Press = std::rc::Rc::new(spec.action);
                // `.control-btn`s are `<button>`s, Tab stops on every platform.
                let stop = crate::ui::keyed::Stop {
                    id: spec.id.into(),
                    radius: tk.px(8.),
                    keys: crate::ui::keyed::Keys::Button,
                    click: cfg!(target_os = "linux"),
                };
                crate::ui::keyed::control(el, stop, press, tk, window, cx)
            }))
            .into_any_element(),
    )
}

/// The title row: a press that nothing below took (tabs and buttons call
/// `prevent_default`) moves the window once the pointer moves; a double
/// click maximises; a right click under client decorations opens the
/// window menu. `traffic_lights` (a window built with the macOS integrated
/// title bar) starts the row's content past the lights laid over it
/// (`.titlebar.integrated`). Callers add `.test_support()` (it changes the
/// type).
///
/// The Windows caption area (`WindowControlArea::Drag`) goes on empty room
/// only, never on this row or anything else that holds a control: Windows
/// takes a press there for a window move, and it returns the first registered
/// area under the pointer, a parent's before its children's.
pub fn title_row(
    height: Pixels,
    bg: Hsla,
    traffic_lights: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let should_move = window.use_keyed_state("title-row-move", cx, |_, _| false);
    let client = matches!(window.window_decorations(), Decorations::Client { .. });
    let (down, up, out) = (
        should_move.clone(),
        should_move.clone(),
        should_move.clone(),
    );
    div()
        .id("title-bar")
        .relative()
        .flex()
        .flex_row()
        .items_end()
        .flex_none()
        .w_full()
        .h(height)
        .bg(bg)
        .when(traffic_lights, |d| {
            d.pl(px(crate::domain::titlebar::TRAFFIC_LIGHT_INSET))
        })
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            let take = !window.default_prevented();
            down.update(cx, |m, _| *m = take);
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            up.update(cx, |m, _| *m = false);
        })
        .on_mouse_down_out(move |_, _, cx| {
            out.update(cx, |m, _| *m = false);
        })
        .on_mouse_move(move |e: &MouseMoveEvent, window, cx| {
            if e.pressed_button != Some(MouseButton::Left) || !*should_move.read(cx) {
                return;
            }
            should_move.update(cx, |m, _| *m = false);
            window.start_window_move();
        })
        // Windows maximises on a caption double click natively; handling it
        // here too would toggle twice.
        .when(cfg!(target_os = "linux"), |d| {
            d.on_double_click(|_, window, _| window.zoom_window())
        })
        .when(cfg!(target_os = "macos"), |d| {
            d.on_double_click(|_, window, _| window.titlebar_double_click())
        })
        .when(client && cfg!(target_os = "linux"), |d| {
            d.on_mouse_down(MouseButton::Right, |e, window, _| {
                if !window.default_prevented() {
                    window.show_window_menu(e.position);
                }
            })
        })
}
