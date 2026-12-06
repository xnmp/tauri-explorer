//! The window's toasts and notice banner (`ToastOverlay.svelte`,
//! `CrashNotice.svelte`, spec § 11). Toasts are pills stacked upward from
//! 16px inside the bottom-right corner, each entering over 200ms (up 8px
//! and fading in) and leaving after its type's duration; a new toast
//! replaces one of its type. The banner sits centred 40px above the bottom
//! and offers the last crash report once.

use std::time::Duration;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;
use crate::domain::toast::{self, ToastKind};
use crate::model::crash::Offered;
use crate::ui::app_state::AppState;
use crate::ui::icons::{artwork_image, glyph};
use crate::ui::theme::{hsla, Tokens};

/// Shows a toast in the window that handles it (for code with a `Window`
/// but no workspace, such as a drive mount).
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct ShowToast(pub ToastKind, pub String);

/// `toastIn`: 200ms, `cubic-bezier(0, 0, 0, 1)`.
const ENTRANCE: Duration = Duration::from_millis(200);

impl WorkspaceView {
    /// Shows `message`, replacing a toast of its type, and retires it after
    /// the type's duration.
    pub fn show_toast(&mut self, kind: ToastKind, message: String, cx: &mut Context<Self>) {
        let wait = Duration::from_millis(kind.duration_ms());
        self.show_toast_for(kind, message, wait, cx);
    }

    /// Shows `message` for `duration`.
    pub fn show_toast_for(
        &mut self,
        kind: ToastKind,
        message: String,
        duration: Duration,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.toasts.show(kind, message);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(duration).await;
            this.update(cx, |this, cx| {
                if this.toasts.dismiss(id) {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
        id
    }

    /// A progress toast; returns its id for [`Self::dismiss_toast`].
    pub fn show_progress(&mut self, message: String, cx: &mut Context<Self>) -> u64 {
        let wait = Duration::from_millis(ToastKind::Progress.duration_ms());
        self.show_toast_for(ToastKind::Progress, message, wait, cx)
    }

    pub fn dismiss_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.toasts.dismiss(id) {
            cx.notify();
        }
    }

    /// The toasts on screen, oldest first (tests).
    pub fn toasts(&self) -> Vec<(ToastKind, String)> {
        self.toasts
            .items()
            .iter()
            .map(|t| (t.kind, t.message.clone()))
            .collect()
    }

    /// `attachToReport`: the offered crash becomes the draft's crash section
    /// and an empty draft becomes a bug titled after it; the dialog opens.
    fn report_crash(&mut self, offered: &Offered, window: &mut Window, cx: &mut Context<Self>) {
        let contents = offered.contents.clone();
        cx.global_mut::<AppState>().attached_crash = Some(crate::ui::report::AttachedCrash {
            file_name: offered.file_name.clone(),
            contents: contents.clone(),
            unclean: offered.kind == toast::CrashKind::UncleanExit,
        });
        AppState::update_report(cx, |d| {
            if d.text().title.trim().is_empty() {
                d.update(|t| {
                    t.title = crate::domain::user_report::crash_title(&contents);
                    t.kind = crate::domain::user_report::Kind::Bug;
                });
            }
        });
        self.run(crate::domain::commands::CommandId::ReportIssue, window, cx);
    }

    /// Offers the newest unseen crash report in `AppState::crash_dir`.
    pub(super) fn load_crash_notice(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = AppState::get(cx).crash_dir.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let offered = crate::model::crash::take(dir).await;
            this.update(cx, |this, cx| {
                this.notice = offered;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_toasts(&self, tk: &Tokens, cx: &App) -> Option<AnyElement> {
        let items = self.toasts.items();
        if items.is_empty() {
            return None;
        }
        let animate = !cx.reduce_motion();
        let solid = tk.c(|t| t.background);
        let shadow = BoxShadow {
            color: hsla_shadow(tk.t.dark),
            offset: point(px(0.), tk.px(4.)),
            blur_radius: tk.px(12.),
            spread_radius: px(0.),
            inset: false,
        };
        Some(
            div()
                .id("toasts")
                .test_support()
                .absolute()
                .bottom(tk.px(16.))
                .right(tk.px(16.))
                .flex()
                .flex_col_reverse()
                .items_end()
                .gap(tk.px(8.))
                .children(items.iter().rev().map(|t| {
                    let (text, border) = toast::colors(t.kind, &tk.t);
                    let message = t.text();
                    let pill = div()
                        .id(("toast", t.id as usize))
                        .test_support()
                        .relative()
                        .flex()
                        .items_center()
                        .gap(tk.px(8.))
                        .px(tk.px(16.))
                        .py(tk.px(8.))
                        .rounded_full()
                        .bg(solid)
                        .border_1()
                        .border_color(hsla(border))
                        .shadow(vec![shadow.clone()])
                        .text_size(tk.px(11.))
                        .line_height(relative(1.5))
                        .text_color(hsla(text))
                        .whitespace_nowrap()
                        .child(artwork_image(
                            glyph(t.kind.glyph(), text),
                            f32::from(tk.px(16.)),
                        ))
                        .child(message.clone().test_text(message));
                    if animate {
                        let rise = tk.px(8.);
                        pill.with_animation(
                            ("toast-in", t.id as usize),
                            Animation::new(ENTRANCE).with_easing(ease_out_quint()),
                            move |el, delta| el.opacity(delta).top(rise * (1. - delta)),
                        )
                        .into_any_element()
                    } else {
                        pill.into_any_element()
                    }
                }))
                .into_any_element(),
        )
    }

    /// `.crash-notice`: centred 40px above the window's bottom, at most
    /// 720px wide, 13px text with the file name in mono, and Report… /
    /// Dismiss buttons. Report… hands the report to Report Issue as its
    /// crash section, titling an empty draft after the panic (#1684).
    pub(super) fn render_notice(&self, tk: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let offered = self.notice.clone()?;
        let Offered {
            file_name, kind, ..
        } = offered.clone();
        let lead = toast::crash_lead(kind);
        let button = |id: &'static str, label: &'static str, primary: bool| {
            div()
                .id(id)
                .test_support()
                .flex_none()
                .px(tk.px(10.))
                .py(tk.px(4.))
                .rounded(tk.px(5.))
                .text_size(tk.px(12.))
                .cursor_pointer()
                .map(|d| {
                    if primary {
                        d.bg(tk.c(|t| t.accent))
                            .text_color(tk.c(|t| t.text_on_accent))
                    } else {
                        d.bg(tk.c(|t| t.control_fill.over(t.background)))
                            .border_1()
                            .border_color(tk.c(|t| t.control_stroke))
                            .text_color(tk.c(|t| t.text_primary))
                    }
                })
                .child(label.test_text(label))
        };
        let mono = crate::ui::theme::mono_font(cx);
        Some(
            div()
                .absolute()
                .bottom(tk.px(40.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .px(tk.px(16.))
                .child(
                    div()
                        .id("crash-notice")
                        .test_support()
                        .occlude()
                        .flex()
                        .items_center()
                        .gap(tk.px(16.))
                        .max_w(tk.px(720.))
                        .px(tk.px(16.))
                        .py(tk.px(10.))
                        .rounded(tk.px(8.))
                        .bg(tk.c(|t| t.background))
                        .border_1()
                        .border_color(tk.c(|t| t.surface_stroke))
                        .shadow(vec![BoxShadow {
                            color: gpui_kit::hsla(0., 0., 0., 0.18),
                            offset: point(px(0.), tk.px(4.)),
                            blur_radius: tk.px(16.),
                            spread_radius: px(0.),
                            inset: false,
                        }])
                        .text_size(tk.px(13.))
                        .text_color(tk.c(|t| t.text_primary))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(lead.test_text(lead))
                                .child(
                                    div()
                                        .font_family(mono)
                                        .text_size(tk.px(12.))
                                        .child(file_name.clone().test_text(file_name)),
                                )
                                .child(
                                    " \u{2014} nothing was sent anywhere."
                                        .test_text("\u{2014} nothing was sent anywhere."),
                                ),
                        )
                        .child(button("crash-report", "Report\u{2026}", true).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.notice = None;
                                this.report_crash(&offered, window, cx);
                            }),
                        ))
                        .child(
                            button("crash-dismiss", "Dismiss", false).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.notice = None;
                                    cx.notify();
                                },
                            )),
                        ),
                )
                .into_any_element(),
        )
    }
}

/// `--shadow-tooltip`: `0 4px 12px` black at 10% (light) or 45% (dark).
fn hsla_shadow(dark: bool) -> Hsla {
    gpui_kit::hsla(0., 0., 0., if dark { 0.45 } else { 0.1 })
}
