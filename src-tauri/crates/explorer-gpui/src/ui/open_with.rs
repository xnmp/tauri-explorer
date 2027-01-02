//! The Open with… chooser (`OpenWithDialog.svelte`, #822): the installed
//! applications for one file, from the platform's catalogue
//! (`AppState::open_with`), loaded off the UI thread. Choosing one launches
//! the file with it; the default association never changes. The session
//! logic is `domain::open_with::Chooser`; this view is its only owner, so a
//! catalogue or launch that settles after the dialog closed reaches a
//! dropped entity and reopens nothing (L:822).

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::open_with::{Chooser, Focus, Phase};
use crate::ui::app_state::AppState;
use crate::ui::button;
use crate::ui::icons::{artwork_image, entry_icon, glyph, Artwork};
use crate::ui::modal::{Card, DialogFrame, RADIUS_SM};
use crate::ui::settings::DialogEvent;
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;

/// `.open-with-dialog { width: min(440px, …) }`.
const WIDTH: f32 = 440.;
/// The file's icon and the applications', one under another.
const ICON: f32 = 28.;

/// Tab / Shift+Tab inside the chooser: the next / previous application or
/// Cancel. Bound in the dialog's own context, so they win over the
/// window's focus traversal.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = open_with, no_json)]
pub struct FocusNext;

#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = open_with, no_json)]
pub struct FocusPrev;

const CONTEXT: &str = "OpenWith";

/// Registers the chooser's Tab bindings (`ui::init`).
pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, Some(CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrev, Some(CONTEXT)),
    ]);
}

/// The chooser launched `0` (a wire path) successfully.
pub struct Launched(pub String);

pub struct OpenWithView {
    chooser: Chooser,
    focus: FocusHandle,
}

impl EventEmitter<DialogEvent> for OpenWithView {}
impl EventEmitter<Launched> for OpenWithView {}

impl Focusable for OpenWithView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl OpenWithView {
    /// Opens the chooser for `path` and asks the platform for its catalogue.
    pub fn new(path: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let list = (AppState::get(cx).open_with.list)(path.clone());
        let list = crate::ui::mutations::tracked(list, cx);
        cx.spawn(async move |this, cx| {
            let result = list.await;
            this.update(cx, |this, cx| {
                this.chooser.loaded(result);
                cx.notify();
            })
            .ok();
        })
        .detach();
        Self {
            chooser: Chooser::new(path),
            focus,
        }
    }

    pub fn chooser(&self) -> &Chooser {
        &self.chooser
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.chooser.can_close() {
            cx.emit(DialogEvent::Close);
        }
    }

    fn choose(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some((path, id)) = self.chooser.choose(id) else {
            return;
        };
        cx.notify();
        let launch = (AppState::get(cx).open_with.launch)(path.clone(), id);
        let launch = crate::ui::mutations::tracked(launch, cx);
        cx.spawn(async move |this, cx| {
            let result = launch.await;
            this.update(cx, |this, cx| {
                if this.chooser.launched(result) {
                    cx.emit(Launched(path));
                    cx.emit(DialogEvent::Close);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Escape cancels (not while launching); the arrows move between the
    /// applications and Cancel (as Tab / Shift+Tab do, through [`bind`]);
    /// Enter activates. Every key stays in the dialog, so no window
    /// shortcut runs under it.
    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        match k.key.as_str() {
            "escape" => self.close(cx),
            "down" => self.chooser.step(1),
            "up" => self.chooser.step(-1),
            "enter" | "space" => match self.chooser.focus() {
                Focus::Cancel => self.close(cx),
                Focus::Application(_) => {
                    if let Some(id) = self.chooser.focused_application().map(|a| a.id.clone()) {
                        self.choose(&id, cx);
                    }
                }
            },
            _ => {}
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for OpenWithView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let chooser = &self.chooser;
        let phase = chooser.phase();
        let launching = phase == Phase::Launching;
        let name = crate::domain::paths::basename(chooser.path()).to_string();
        let ring = tk.c(|t| t.accent);
        let text = |s: String, size: f32, color: Hsla| {
            div()
                .text_size(tk.text_px(size))
                .text_color(color)
                .child(s.clone().test_text(s))
        };
        // A name with a smaller line under it, cut short where there is no room.
        let label = |name: String, line: Option<String>| {
            div()
                .flex_1()
                .min_w_0()
                .child(text(name, 13., tk.c(|t| t.text_primary)).truncate())
                .children(line.map(|line| text(line, 11., tk.c(|t| t.text_secondary)).truncate()))
        };
        let logical = (ICON * tk.scale).round();
        let status = match phase {
            Phase::Loading => Some("Finding installed applications\u{2026}"),
            _ if chooser.applications().is_empty() && chooser.error().is_none() => {
                Some("No installed application is registered for this file type.")
            }
            _ => None,
        };
        let rows: Vec<AnyElement> = if phase == Phase::Loading {
            Vec::new()
        } else {
            chooser
                .applications()
                .iter()
                .enumerate()
                .map(|(ix, app)| {
                    let id = app.id.clone();
                    let focused = chooser.focus() == Focus::Application(ix);
                    let hover = tk.c(|t| t.hover);
                    let icon = match &app.icon {
                        Some(svg) => Artwork::Plugin(svg.clone()),
                        None => glyph("menu-open-with", tk.t.text_secondary),
                    };
                    div()
                        .id(("open-with-app", ix))
                        .test_support()
                        .w_full()
                        .min_h(tk.px(44.))
                        .px(tk.px(10.))
                        .py(tk.px(5.))
                        .flex()
                        .items_center()
                        .gap(tk.px(12.))
                        .rounded(tk.radius(RADIUS_SM))
                        .border_1()
                        .border_color(if focused { ring } else { transparent_black() })
                        // A <button>: letter-spacing: normal (UA stylesheet).
                        .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                        .when(launching, |d| d.opacity(0.6))
                        .when(!launching, |d| {
                            d.cursor_pointer()
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _, cx| this.choose(&id, cx)))
                        })
                        .child(artwork_image(icon, logical))
                        .child(label(app.name.clone(), app.description.clone()))
                        .into_any_element()
                })
                .collect()
        };
        let cancel_focused = chooser.focus() == Focus::Cancel;
        DialogFrame::new("open-with", WIDTH)
            .card(Card::ModalSolid)
            .title("Open with")
            .subtitle("Choose an application for this file. Your default stays the same.")
            .close_button(false)
            .focus(self.focus.clone())
            .body(
                div()
                    .id("open-with-file")
                    .gtk_tooltip(crate::domain::wire::display(chooser.path()))
                    .test_support()
                    .px(tk.px(11.))
                    .py(tk.px(9.))
                    .flex()
                    .items_center()
                    .gap(tk.px(12.))
                    .rounded(tk.radius(RADIUS_SM))
                    .bg(tk.c(|t| t.control_fill))
                    .child(entry_icon(&tk, &name, false, false, false, ICON, cx))
                    .child(label(name.clone(), None)),
            )
            .body_children(chooser.error().map(|e| {
                div()
                    .id("open-with-error")
                    .test_support()
                    .p(tk.px(10.))
                    .bg(tk.c(|t| t.control_fill.over(t.background)))
                    .child(text(e.to_string(), 13., tk.c(|t| t.text_primary)))
            }))
            .body_children(status.map(|s| {
                div().id("open-with-status").test_support().child(text(
                    s.into(),
                    13.,
                    tk.c(|t| t.text_secondary),
                ))
            }))
            .body(
                div()
                    .id("open-with-apps")
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap(tk.px(2.))
                    .children(rows),
            )
            .body_children(launching.then(|| {
                div().id("open-with-launching").test_support().child(text(
                    "Opening file\u{2026}".into(),
                    13.,
                    tk.c(|t| t.text_secondary),
                ))
            }))
            .footer(
                button::sized_frame_enabled(
                    "open-with-cancel",
                    button::Family::Modal,
                    button::Kind::Secondary,
                    button::Size::Regular,
                    !launching,
                    tk.t.background,
                    &tk,
                )
                .test_support()
                .when(cancel_focused, |d| d.border_color(ring))
                .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                .child("Cancel".test_text("Cancel")),
            )
            .build_with(
                window,
                cx,
                |this, cx| this.close(cx),
                |c, cx| {
                    // Capture: before the window's bindings (Tab focus moves,
                    // shortcuts), so the dialog keeps the keyboard.
                    c.key_context(CONTEXT)
                        .capture_key_down(cx.listener(Self::key))
                        // A modal: window commands (the palette, tabs) wait until
                        // it closes, as the WebView's modal ownership does.
                        .on_action(|_: &crate::ui::actions::Run, _, _| {})
                        .on_action(cx.listener(|this, _: &FocusNext, _, cx| {
                            this.chooser.step(1);
                            cx.notify();
                        }))
                        .on_action(cx.listener(|this, _: &FocusPrev, _, cx| {
                            this.chooser.step(-1);
                            cx.notify();
                        }))
                },
            )
    }
}
