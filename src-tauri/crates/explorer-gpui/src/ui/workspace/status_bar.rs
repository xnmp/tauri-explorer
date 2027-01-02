//! The status bar: the window's own, the compact one in a cutout notch, and
//! the recovery notice that outlives a hidden bar.

use super::*;

impl WorkspaceView {
    /// `FileRecoveryNotice.svelte`: a `<button>` that opens File recovery,
    /// in the status bar or, with the bar hidden, in its own strip.
    pub(super) fn recovery_notice(
        &self,
        notice: String,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let el = div()
            .id("file-recovery-notice")
            .test_support()
            .relative()
            .cursor_pointer()
            // A <button>: letter-spacing: normal (UA stylesheet).
            .letter_spacing(theme::FORM_CONTROL_TRACKING)
            .text_color(tk.c(|t| t.caution))
            .child(notice.clone().test_text(notice));
        let stop = keyed::Stop {
            id: "file-recovery-notice".into(),
            radius: tk.px(4.),
            keys: keyed::Keys::Button,
            click: true,
        };
        let open = keyed::press(cx, |this, window, cx| {
            this.run(CommandId::FileRecovery, window, cx)
        });
        keyed::control(el, stop, open, tk, window, cx)
    }

    /// `.recovery-attention` (`+page.svelte`): with the status bar hidden,
    /// recovery that needs attention keeps its notice in a right-aligned
    /// strip under the content, 3px 12px, on the card fill over a hairline.
    pub(super) fn render_recovery_attention(
        &self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let notice = AppState::get(cx).recovery.notice()?;
        Some(
            div()
                .id("recovery-attention")
                .test_support()
                .flex()
                .flex_none()
                .justify_end()
                .px(tk.px(12.))
                .py(tk.px(3.))
                .bg(tk.c(|t| t.card_secondary.over(t.background)))
                .border_t_1()
                .border_color(tk.c(|t| t.divider.over(t.background)))
                .text_size(tk.text_px(12.))
                .child(self.recovery_notice(notice, tk, window, cx))
                .into_any_element(),
        )
    }

    /// Compact status bar for the focused pane's bottom-right cutout notch
    /// (`Placement::status_bar == FocusedPaneBottomRightNotch`).
    pub(super) fn render_status_notch(
        &self,
        show_path: bool,
        tk: &Tokens,
        lt: &LayoutTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pane = self.active_pane();
        let view = pane.read(cx);
        let s = &view.state;
        let (listed, chosen) = (s.listing_counts(), s.selection_counts());
        let listing = listing_summary(&listed);
        let selected = selection_summary(&chosen);
        let home = self.at_home(cx);
        let path = if home { "" } else { s.path() }.to_string();
        let recovery = AppState::get(cx).recovery.notice();
        let names_hidden = s.hides_tile_names();
        let detail = tk.c(|t| t.text_tertiary);
        let status_mono = lt
            .status_bar
            .mono
            .then(|| crate::ui::layout::mono_font(lt, cx));
        div()
            .id("status-bar")
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .gap(tk.px(12.))
            .h(tk.px(lt.status_bar.height))
            .text_size(tk.text_px(lt.status_bar.font_size))
            .when_some(status_mono, |d, f| d.font_family(f))
            .text_color(tk.c(|t| t.text_secondary))
            .whitespace_nowrap()
            .max_w_full()
            .overflow_hidden()
            .children(names_hidden.then(|| self.names_hidden_hint(tk, window, cx)))
            // In a narrow pane the counts' details give way first.
            .when(!home, |d| {
                d.child(
                    div()
                        .flex()
                        .min_w_0()
                        .overflow_hidden()
                        .child(listing.head.clone().test_text(listing.head))
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_color(detail)
                                .child(listing.detail.clone().test_text(listing.detail)),
                        ),
                )
            })
            .children(selected.map(|sel| {
                let accent = tk.c(|t| t.accent);
                status_item(sel, accent)
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(accent)
            }))
            .children(recovery.map(|notice| self.recovery_notice(notice, tk, window, cx)))
            .when(show_path && !path.is_empty(), |d| {
                d.child(status_path(&path, tk))
            })
            .into_any_element()
    }

    pub(super) fn render_status(
        &self,
        tk: &Tokens,
        lt: &LayoutTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pane = self.active_pane();
        let view = pane.read(cx);
        let s = &view.state;
        let (listed, chosen) = (s.listing_counts(), s.selection_counts());
        let listing = listing_summary(&listed);
        let selected = selection_summary(&chosen);
        let home = self.at_home(cx);
        let path = if home { "" } else { s.path() }.to_string();
        let recovery = AppState::get(cx).recovery.notice();
        let names_hidden = s.hides_tile_names();
        let status_mono = lt
            .status_bar
            .mono
            .then(|| crate::ui::layout::mono_font(lt, cx));
        let sunk = tk.bevel;
        // On the raised face, tertiary text would be too faint.
        let detail = sunk.map_or_else(|| tk.c(|t| t.text_tertiary), |_| tk.c(|t| t.text_secondary));
        let cell = |d: Div| match &sunk {
            Some(b) => bevel::cell(b, tk).child(d),
            None => d,
        };
        let counts = div()
            .flex()
            .items_center()
            .gap(tk.px(if sunk.is_some() { 3. } else { 8. }))
            .flex_none()
            .whitespace_nowrap()
            .when(!home, |d| d.child(cell(status_item(listing, detail))))
            .children(selected.map(|sel| {
                if sunk.is_some() {
                    return cell(status_item(sel, detail));
                }
                div()
                    .flex()
                    .gap(tk.px(8.))
                    .child(
                        div()
                            .text_color(tk.c(|t| t.text_tertiary))
                            .opacity(0.5)
                            .child("|"),
                    )
                    .child(
                        // `.selected-info`: accent; its details stay
                        // `.status-detail` tertiary.
                        status_item(sel, tk.c(|t| t.text_tertiary)).text_color(tk.c(|t| t.accent)),
                    )
            }));
        // The path gives way to the hints only where the path bar shows it.
        let hints = lt.status_bar.hints && self.effective_settings(cx).show_address_bar;
        let (counts, trailing) = if hints {
            (self.key_hints(tk, cx), counts.into_any_element())
        } else {
            (counts.into_any_element(), status_path(&path, tk))
        };
        div()
            .id("status-bar")
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            // `.status-bar`: 28px (Floating Islands 18px, Terminal 24px, Compact 20px/16px).
            .h(tk.px(lt.status_bar.height))
            .px(tk.px(lt.status_bar.pad_x))
            .gap(tk.px(if sunk.is_some() { 3. } else { 16. }))
            .text_size(tk.text_px(lt.status_bar.font_size))
            .when_some(status_mono, |d, f| d.font_family(f))
            .text_color(tk.c(|t| t.text_secondary))
            .relative()
            // Over the window body as the browser paints it: Floating
            // Islands' transparent bar lets the islands' shadows show.
            .bg(theme::hsla(lt.status_bar.fill))
            // `box-shadow: 0 -1px 0 var(--divider)`: a hairline above the
            // bar, over whatever ends there (the file list or the
            // terminal), outside the bar's own height. A layout may drop it.
            .children(lt.status_bar.rule.map(|rule| {
                div()
                    .id("status-bar-rule")
                    .test_support()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(-tk.px(1.))
                    .h(tk.px(1.))
                    .bg(theme::hsla(rule))
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(tk.px(8.))
                    .children(names_hidden.then(|| self.names_hidden_hint(tk, window, cx)))
                    .child(counts)
                    .when(!hints, |d| d.flex_none())
                    .when(hints, |d| d.min_w_0().overflow_hidden())
                    .when_some(sunk, |d, b| {
                        d.when(hints, |d| d.flex_1())
                            .h(tk.px(20.))
                            .when(hints, |d| {
                                d.px(tk.px(8.))
                                    .shadow(bevel::edge(bevel::Edge::ThinSunken, &b, tk))
                            })
                    })
                    .whitespace_nowrap()
                    // `FileRecoveryNotice.svelte`: a `<button>` that opens
                    // File recovery.
                    .children(recovery.map(|notice| self.recovery_notice(notice, tk, window, cx))),
            )
            .child(trailing)
            .into_any_element()
    }

    /// The status bar's key hints (Terminal): a few everyday commands and the
    /// keys they have now; an unbound one is left out.
    fn key_hints(&self, tk: &Tokens, cx: &App) -> AnyElement {
        const HINTS: [(CommandId, &str); 4] = [
            (CommandId::QuickOpen, "open"),
            (CommandId::CommandPalette, "commands"),
            (CommandId::Rename, "rename"),
            (CommandId::TogglePreviewPane, "preview"),
        ];
        let hints = HINTS.iter().filter_map(|(id, what)| {
            let keys = crate::domain::commands::shortcut_label(&actions::shortcut(cx, *id)?);
            Some(
                div()
                    .flex()
                    .flex_none()
                    .gap(tk.px(6.))
                    .pr(tk.px(16.))
                    .child(
                        div()
                            .text_color(tk.c(|t| t.accent))
                            .child(keys.clone().test_text(keys)),
                    )
                    .child((*what).test_text(*what)),
            )
        });
        div()
            .id("status-hints")
            .test_support()
            .flex()
            // One line high: a hint without room wraps out of sight whole,
            // the first one too, after an empty item.
            .flex_wrap()
            .h(tk.text_px(18.))
            .line_height(tk.text_px(18.))
            .min_w_0()
            .overflow_hidden()
            .child(div().h_full())
            .children(hints)
            .into_any_element()
    }

    /// `.names-hidden` (`StatusBar.svelte`, #2262): a `?` circle at the far
    /// left of the status bar whose hover/click card explains that names are
    /// hidden and offers "Show names".
    fn names_hidden_hint(
        &self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hover = tk.c(|t| t.pressed);
        let primary = tk.c(|t| t.text_primary);
        let open = self.names_hint_open;
        let btn = div()
            .id("status-names-hidden")
            .test_support()
            .relative()
            .flex_none()
            .size(tk.px(16.))
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(tk.c(|t| t.control_stroke))
            .rounded_full()
            .when(open, |d| d.bg(hover).text_color(primary))
            .when(!open, |d| d.text_color(tk.c(|t| t.text_secondary)))
            .text_size(tk.text_px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .line_height(relative(1.0))
            .cursor_pointer()
            .hover(move |d| d.bg(hover).text_color(primary))
            .child("?".test_text("?"));
        let stop = keyed::Stop {
            id: "status-names-hidden".into(),
            radius: tk.px(8.),
            keys: keyed::Keys::Button,
            click: true,
        };
        let open_card = keyed::press(cx, |this, _, cx| {
            this.names_hint_open = true;
            cx.notify();
        });
        let trigger = keyed::control(btn, stop, open_card, tk, window, cx);
        let card = open.then(|| {
            let show_hover = tk.c(|t| t.pressed);
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .id("status-names-hidden-card")
                            .test_support()
                            .occlude()
                            .mb(tk.px(24.))
                            .on_mouse_down_out(crate::ui::modal::outside_press(cx.listener(
                                |this, _, _, cx| {
                                    this.names_hint_open = false;
                                    cx.notify();
                                },
                            )))
                            .flex()
                            .items_center()
                            .gap(tk.px(12.))
                            .py(tk.px(8.))
                            .pl(tk.px(12.))
                            .pr(tk.px(8.))
                            .border_1()
                            .border_color(tk.c(|t| t.surface_stroke))
                            .rounded(tk.radius(12.))
                            .bg(tk.c(|t| t.background))
                            .shadow(vec![BoxShadow {
                                color: theme::hsla(crate::domain::theme::Rgba::with_alpha(
                                    0x000000, 0.2,
                                )),
                                offset: point(px(0.), tk.px(4.)),
                                blur_radius: tk.px(8.),
                                spread_radius: px(0.),
                                inset: false,
                            }])
                            .whitespace_nowrap()
                            .text_color(primary)
                            .child("File names are hidden".test_text("File names are hidden"))
                            .child(
                                div()
                                    .id("status-names-show")
                                    .test_support()
                                    .flex_none()
                                    .h(tk.px(24.))
                                    .px(tk.px(10.))
                                    .flex()
                                    .items_center()
                                    .border_1()
                                    .border_color(tk.c(|t| t.control_stroke))
                                    .rounded(tk.radius(8.))
                                    .bg(tk.c(|t| t.hover))
                                    .text_color(primary)
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(show_hover))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.names_hint_open = false;
                                        AppState::update_settings(cx, |s| s.tile_names = true);
                                        cx.notify();
                                    }))
                                    .child("Show names".test_text("Show names")),
                            ),
                    ),
            )
            .with_priority(1)
        });
        div()
            .id("status-names-hidden-wrap")
            .relative()
            .flex()
            .flex_none()
            .on_hover(cx.listener(|this, &over, _, cx| {
                if over && !this.names_hint_open {
                    this.names_hint_open = true;
                    cx.notify();
                }
            }))
            .child(trigger)
            .children(card)
    }
}

/// The folder's path at the status bar's right. It keeps its tail: it
/// truncates at the start (`direction: rtl` in the WebView).
fn status_path(path: &str, tk: &Tokens) -> AnyElement {
    let path = wire::display(path);
    let shown = crate::domain::status::rtl_path(&path);
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .child(
            div()
                .id("status-path")
                .gtk_tooltip(path)
                .test_support()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_end()
                .text_color(tk.c(|t| t.text_tertiary))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis_start()
                        .child(shown.clone().test_text(shown)),
                ),
        )
        .into_any_element()
}

/// A status-bar item: its head in the inherited colour, its details in
/// `.status-detail`'s `detail` colour, on one line as the inline spans run.
fn status_item(item: StatusItem, detail: Hsla) -> Div {
    let StatusItem { head, detail: rest } = item;
    div()
        .flex()
        .child(div().child(head.clone().test_text(head)))
        .when(!rest.is_empty(), |d| {
            d.child(div().text_color(detail).child(rest.clone().test_text(rest)))
        })
}
