//! "About" (`AboutDialog.svelte`, #755, #1683): the app's name, the running
//! build's version and the platform's environment facts (OS, session,
//! install) as label/value pairs. The facts are probed off the UI thread
//! (the first probe reads files such as `/etc/os-release`).

use gpui_kit::base::TestTextExt as _;
use gpui_kit::*;

use crate::ui::app_state::AppState;
use crate::ui::settings::{backdrop, card, DialogEvent};
use crate::ui::theme::Tokens;

/// The running build's version: the app's (`build.rs`), since this shell is
/// the same product as the WebView app and the updater compares it with the
/// published releases.
pub const VERSION: &str = env!("EXPLORER_APP_VERSION");

/// `.modal-card { max-width: 480px }`.
const WIDTH: f32 = 480.;

pub struct AboutView {
    focus: FocusHandle,
    /// `None` while the probe runs.
    environment: Option<Vec<(String, String)>>,
    _probe: Task<()>,
}

impl EventEmitter<DialogEvent> for AboutView {}

impl Focusable for AboutView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl AboutView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let probe = AppState::spawn_blocking(cx, || {
            explorer_platform::environment::summary()
                .iter()
                .map(|f| (f.label.to_string(), f.value.clone()))
                .collect::<Vec<_>>()
        });
        let task = cx.spawn(async move |this, cx| {
            let fields = probe.await;
            this.update(cx, |this, cx| {
                this.environment = Some(fields);
                cx.notify();
            })
            .ok();
        });
        Self {
            focus,
            environment: None,
            _probe: task,
        }
    }

    /// The environment facts once probed (tests).
    pub fn environment(&self) -> Option<&[(String, String)]> {
        self.environment.as_deref()
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if matches!(e.keystroke.key.as_str(), "escape" | "enter") {
            cx.stop_propagation();
            cx.emit(DialogEvent::Close);
        }
    }
}

impl Render for AboutView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let version = format!("Version {VERSION}");
        let facts: Vec<AnyElement> = self
            .environment
            .iter()
            .flatten()
            .map(|(label, value)| {
                div()
                    .flex()
                    .gap(tk.px(12.))
                    .text_size(tk.text_px(12.))
                    .child(
                        div()
                            .flex_none()
                            .w(tk.px(72.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child(label.clone().test_text(label.clone())),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_color(tk.c(|t| t.text_primary))
                            .child(value.clone().test_text(value.clone())),
                    )
                    .into_any_element()
            })
            .collect();
        backdrop("about-backdrop", cx, |_, cx| cx.emit(DialogEvent::Close)).child(
            crate::ui::motion::reveal(
                card("about", WIDTH, crate::ui::modal::Card::Modal, &tk)
                    .test_support()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::key))
                    .p(tk.px(24.))
                    .flex()
                    .flex_col()
                    .gap(tk.px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(tk.px(4.))
                            .child(
                                div()
                                    .text_size(tk.text_px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Tauri Explorer".test_text("Tauri Explorer")),
                            )
                            .child(
                                div()
                                    .text_size(tk.text_px(13.))
                                    .text_color(tk.c(|t| t.text_secondary))
                                    .child("A minimalistic, high-performance file explorer"),
                            ),
                    )
                    .child(div().child(version.clone().test_text(version)))
                    .child(
                        div()
                            .id("about-environment")
                            .test_support()
                            .flex()
                            .flex_col()
                            .gap(tk.px(4.))
                            .children(facts),
                    )
                    .child(
                        div().flex().justify_end().child(
                            div()
                                .id("about-close")
                                .test_support()
                                .px(tk.px(16.))
                                .py(tk.px(6.))
                                .rounded(tk.px(8.))
                                .border_1()
                                .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                                .bg(tk.c(|t| t.control_fill.over(t.background)))
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(tk.c(|t| t.control_fill_secondary.over(t.background)))
                                })
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Close)))
                                .child("Close".test_text("Close")),
                        ),
                    ),
                "about-reveal",
                tk.px(1.),
                crate::ui::motion::MODAL_CARD_IN,
            ),
        )
    }
}

#[cfg(test)]
mod version_tests {
    /// The updater compares this with the published releases: a shell that
    /// named its own crate version (0.1.0) was offered every release as an
    /// update to the WebView app's installer.
    #[test]
    fn the_shell_reports_the_apps_version() {
        let app = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"));
        let line = format!("\nversion = \"{}\"\n", super::VERSION);
        assert!(
            app.contains(&line),
            "{} is not the app's version",
            super::VERSION
        );
    }
}
