//! The box that filters the active pane's listing (`FilterBar.svelte`): in the
//! address bar, or floating over the pane while its address bar is hidden
//! (#2677).

use super::*;
use crate::ui::key_chips::key_chips;

/// How far the floating box stands from the pane's top and right edges.
const POPOUT_GAP: f32 = 8.;

impl WorkspaceView {
    /// The open box, over the top-right corner of its pane. Under a layout's
    /// notches it starts below them.
    pub(super) fn filter_popout(
        &self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let filter = self.filter_box(tk, window, cx)?;
        let pane = self.active_pane().read(cx);
        let notch = match pane.cutout.apart && pane.has_inline_left(cx) && pane.cutout.notched() {
            true => pane.cutout.top_height,
            false => 0.,
        };
        Some(
            div()
                .absolute()
                .top(tk.px(POPOUT_GAP + notch))
                .right(tk.px(POPOUT_GAP))
                .max_w_full()
                .rounded_full()
                .bg(tk.c(|t| t.card.over(t.background)))
                .shadow_md()
                .occlude()
                .child(filter)
                .into_any_element(),
        )
    }

    /// The box's width: the AI chip's is the wider one (`.filter-bar.ai`).
    pub(super) fn filter_width(&self, cx: &App) -> f32 {
        match ai_filter::Chip::of(self.active_pane().read(cx).state.ai_filter()) {
            Some(_) => 280.,
            None => field::FILTER_WIDTH,
        }
    }

    pub(super) fn filter_box(
        &self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (input, _) = self.filter.as_ref()?;
        let hover = tk.c(|t| t.hover);
        let chip = ai_filter::Chip::of(self.active_pane().read(cx).state.ai_filter());
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let note = self.filter_note(focused, cx);
        let has_text = !input.read(cx).value().is_empty();
        let chrome =
            field::pill_chrome((tk.t.address_bar, tk.t.address_bar_stroke), focused, &tk.t);
        // `.filter-bar.ai-error`, focused or not.
        let chrome = match chip {
            Some(ai_filter::Chip::Error) => field::PillChrome {
                stroke: tk.t.critical,
                ..chrome
            },
            _ => chrome,
        };
        // `flex-shrink: 0` in the CSS, which paints past a pane
        // narrower than the pill; here it gives way instead, once the
        // breadcrumbs are gone.
        let filter_pill = field::pill("filter-bar", field::FILTER_PILL, chrome, tk)
            .flex_shrink(1.)
            .w(tk.px(self.filter_width(cx)))
            .gap(tk.px(field::FILTER_GAP))
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                let m = &e.keystroke.modifiers;
                if crate::domain::ai_filter::is_ai_filter_key(
                    &e.keystroke.key,
                    m.alt,
                    m.control,
                    m.shift,
                    m.platform,
                ) {
                    this.run_ai_filter(cx);
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    this.escape_filter(cx);
                    if this.filter.is_none() {
                        this.focus_active(w, cx);
                    }
                    cx.stop_propagation();
                }
            }))
            // `.filter-bar.ai`: 280px with a 4px leading inset, the AI
            // chip in place of the search icon.
            .map(|d| match chip {
                Some(chip) => {
                    let pane = self.active_pane().read(cx);
                    let query = pane.state.ai_filter().target().map(|t| t.query.as_str());
                    let title = format!("AI filter: {}", query.unwrap_or_default());
                    d.pl(tk.px(4.)).child(chip.render(title, tk))
                }
                None => d.child(
                    Icon::new(IconName::Search)
                        .with_size(tk.px(14.))
                        .text_color(tk.c(|t| t.text_tertiary)),
                ),
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(field::pill_input(input, tk, cx)),
            )
            // `.filter-clear`, shown once there is text: closes the bar.
            .when(has_text, |d| {
                let clear = div()
                    .id("filter-clear")
                    .test_support()
                    .flex_none()
                    .size(tk.px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .relative()
                    .group("filter-clear")
                    .rounded(tk.radius(8.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    // The WebView's own 12px cross in
                    // `--text-tertiary`, `--text-primary` hovered.
                    .children(crate::ui::icons::hover_swap(
                        "filter-clear",
                        crate::ui::icons::glyph("filter-clear", tk.t.text_tertiary),
                        crate::ui::icons::glyph("filter-clear", tk.t.text_primary),
                        f32::from(tk.px(12.)),
                    ));
                // A `<button>`, after the input in the page's order.
                let stop = keyed::Stop {
                    id: "filter-clear".into(),
                    radius: tk.px(8.),
                    keys: keyed::Keys::Button,
                    click: true,
                };
                let close = keyed::press(cx, |this, w, cx| {
                    this.close_filter(cx);
                    this.focus_active(w, cx);
                });
                d.child(keyed::control(clear, stop, close, tk, window, cx))
            })
            // `.filter-ai-status`: floats 6px below the box, right
            // aligned, so showing it never shifts the toolbar or list;
            // an opaque card (#1789), critical text on `.ai-error`.
            .children(note.map(|note| {
                let card = div()
                    .id("filter-ai-status")
                    .test_support()
                    .mt(tk.px(6.))
                    .px(tk.px(10.))
                    .py(tk.px(6.))
                    .border_1()
                    .border_color(tk.c(|t| t.divider))
                    .rounded(tk.radius(8.))
                    .bg(tk.c(|t| t.card.over(t.background)))
                    .shadow_md()
                    .text_size(tk.text_px(12.))
                    .line_height(relative(1.35))
                    .text_color(match chip {
                        Some(ai_filter::Chip::Error) => tk.c(|t| t.critical),
                        _ => tk.c(|t| t.text_secondary),
                    });
                let at = div().absolute().top_full().right_0();
                match note {
                    ai_filter::FilterNote::Status(text) => at.child(
                        deferred(card.max_w(tk.px(320.)).child(text.clone().test_text(text)))
                            .with_priority(1),
                    ),
                    // As wide as the box, the keys under each other.
                    ai_filter::FilterNote::Keys(keys) => {
                        at.left_0()
                            .child(deferred(card.flex().flex_col().gap(tk.px(6.)).children(
                                keys.into_iter().map(|(label, keys)| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(tk.px(4.))
                                        .whitespace_nowrap()
                                        .child(div().flex_1().child(label.test_text(label)))
                                        .children(key_chips(keys, tk))
                                }),
                            )))
                    }
                }
            }))
            .test_support();
        // `filterIn` (AUD-7).
        Some(
            crate::ui::motion::fade_in(
                filter_pill,
                "filter-bar-in",
                crate::ui::motion::FILTER_FADE,
            )
            .into_any_element(),
        )
    }
}
