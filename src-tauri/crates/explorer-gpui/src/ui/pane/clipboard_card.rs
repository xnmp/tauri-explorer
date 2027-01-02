//! The files on the clipboard (#2470): a paste icon in the bottom-right corner
//! of the focused pane, while its folder is not theirs, and beside it, with
//! the pointer on either, a card that shows them (#2478). The rules are
//! `domain::clipboard::Offer`'s; `ui::clipboard` keeps the offer.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::clipboard::{Offer, Op};
use crate::domain::commands::{shortcut_label, CommandId};
use crate::domain::thumbnails::{self, ThumbForm, ThumbKey, ThumbnailSize};
use crate::domain::{paths, wire};
use crate::ui::actions;
use crate::ui::clipboard::update_offer;
use crate::ui::icons::entry_icon;
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;

use super::PaneView;

/// The card is as wide as its names, up to this.
const MAX_WIDTH: f32 = 260.;
/// With less room than this for it, only the icon shows.
const MIN_WIDTH: f32 = 140.;
const HEIGHT: f32 = 60.;
const ICON: f32 = 28.;
/// Between the card and the icon.
const GAP: f32 = 8.;
/// From the pane's edges, and from what stands above the icon.
const INSET: f32 = 10.;
/// The height the icon takes from the pane's bottom.
pub(crate) const CLIPBOARD_ROOM: f32 = ICON + 2. * INSET;
const RADIUS: f32 = 10.;
const ART: (f32, f32) = (54., 42.);
/// As a toast's (`workspace::notices`).
const ENTRANCE: Duration = Duration::from_millis(200);

impl PaneView {
    /// The first file's thumbnail, or its icon.
    fn card_art(&self, offer: &Offer, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let path = offer.first().to_string();
        let name = wire::display(paths::basename(&path));
        let is_dir = offer.lead.is_dir;
        let thumbnail = thumbnails::wants_thumbnail(&name, is_dir)
            .then(|| ThumbKey {
                path,
                version: offer.lead.version,
                size: ThumbnailSize::Medium.tile(),
                form: ThumbForm::Full,
            })
            .and_then(|key| self.covering_thumbnail(key, &name, ART, tk.radius(5.), tk, cx));
        div()
            .flex_none()
            .w(tk.px(ART.0))
            .h(tk.px(ART.1))
            .flex()
            .items_center()
            .justify_center()
            .rounded(tk.radius(5.))
            .bg(tk.c(|t| t.control_fill.over(t.background)))
            .when(offer.content.op == Op::Cut, |d| d.opacity(0.5))
            .child(thumbnail.unwrap_or_else(|| {
                entry_icon(tk, &name, is_dir, false, false, 28., cx).into_any_element()
            }))
            .into_any_element()
    }

    /// Whether the icon shows: in the active pane alone, and never during a
    /// drag, which drops on what it covers.
    pub(super) fn shows_clipboard_icon(&self, cx: &App) -> bool {
        self.active && self.clipboard_offer(cx).is_some() && !cx.has_active_drag()
    }

    /// The icon, and the card while it is open.
    pub(super) fn clipboard_icon(&self, tk: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.shows_clipboard_icon(cx) {
            return None;
        }
        let offer = self.clipboard_offer(cx)?.clone();
        let pane = self.id;
        let cut = offer.content.op == Op::Cut;
        let ink = tk.c(|t| if cut { t.caution } else { t.text_secondary });
        let icon = div()
            .id(SharedString::from(format!("clipboard-icon-{pane}")))
            .test_support()
            .role(Role::Button)
            .aria_label(format!("Paste {}", offer.content.label()))
            .flex_none()
            .size(tk.px(ICON))
            .flex()
            .items_center()
            .justify_center()
            .rounded(tk.radius(8.))
            .border_1()
            .border_color(tk.c(|t| if cut { t.caution } else { t.surface_stroke }))
            .bg(tk.c(|t| t.background))
            .shadow(vec![shadow(1., 4., tk)])
            .cursor_pointer()
            .text_color(ink)
            .hover(|d| d.text_color(tk.c(|t| t.accent)))
            .child(Icon::new(IconName::ClipboardPaste).with_size(tk.px(15.)))
            .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                // The second click of a double one was meant for the entry
                // the icon came over as the first focused the pane.
                if e.click_count() == 1 {
                    this.paste(window, cx);
                }
            }));
        let card = (self.clipboard_open).then(|| self.clipboard_card(&offer, tk, cx));
        let least = tk.px(MIN_WIDTH + GAP + ICON);
        let gap = tk.px(GAP);
        // Its own box takes the pointer for the two and the gap between, so
        // crossing over to the card keeps it open.
        let both = div()
            .id(SharedString::from(format!("clipboard-{pane}")))
            .block_mouse_except_scroll()
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.clipboard_open = *over;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| this.focus.focus(window, cx)),
            )
            .max_w_full()
            .flex()
            .items_end()
            .gap(gap);
        Some(
            div()
                .absolute()
                .bottom(tk.px(INSET + self.notch_room()))
                .left(tk.px(INSET))
                .right(tk.px(INSET))
                .h(tk.px(HEIGHT))
                .child(container_query(move |size, _, _| {
                    let card = card.filter(|_| size.width >= least);
                    (div().size_full().flex().justify_end().items_end())
                        .child(both.children(card).child(icon))
                }))
                .into_any_element(),
        )
    }

    /// What is on the clipboard: its name, its folder, a way there and one to
    /// dismiss it.
    fn clipboard_card(&self, offer: &Offer, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let pane = self.id;
        let id = |part: &str| SharedString::from(format!("clipboard-{part}-{pane}"));
        let cut = offer.content.op == Op::Cut;
        let (name, source) = (offer.content.label(), offer.source_name());
        let first = offer.first().to_string();
        let hint = actions::shortcut(cx, CommandId::Paste)
            .map(|keys| format!("{} to paste", shortcut_label(&keys)));
        let ink = tk.c(|t| if cut { t.caution } else { t.text_secondary });
        let edge = tk.c(|t| if cut { t.caution } else { t.surface_stroke });
        // The sheets behind a card of several files, the farthest first.
        let sheets = [(16., 10.), (8., 5.)].map(|(side, rise)| {
            div()
                .absolute()
                .left(tk.px(side))
                .right(tk.px(side))
                .top(-tk.px(rise))
                .h(tk.px(2. * RADIUS))
                .rounded(tk.radius(RADIUS))
                .bg(tk.c(|t| t.card.over(t.background)))
                .border_1()
                .border_color(tk.c(|t| t.surface_stroke))
        });
        let card = div()
            .id(id("card"))
            .test_support()
            .relative()
            .max_w_full()
            .h(tk.px(HEIGHT))
            .p(tk.px(6.))
            .flex()
            .items_center()
            .gap(tk.px(9.))
            .rounded(tk.radius(RADIUS))
            .border_1()
            .when(cut, |d| d.border_dashed())
            .border_color(edge)
            .shadow(vec![shadow(4., 16., tk)])
            .bg(tk.c(|t| t.background))
            .child(self.card_art(offer, tk, cx))
            .child(
                div()
                    .flex_initial()
                    .min_w_0()
                    .line_height(relative(1.3))
                    .child(
                        div()
                            .truncate()
                            .text_size(tk.text_px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tk.c(|t| t.text_primary))
                            .child(name.clone().test_text(name)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(tk.px(3.))
                            .text_size(tk.text_px(11.))
                            .text_color(ink)
                            .child(div().flex_none().child(if cut {
                                "Cut from"
                            } else {
                                "Copied from"
                            }))
                            .child(
                                div()
                                    .id(id("source"))
                                    .test_support()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .hover(|d| d.underline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.reveal_entry(first.clone(), cx)
                                    }))
                                    .child(source.clone().test_text(source)),
                            ),
                    )
                    .children(hint.map(|hint| {
                        div()
                            .truncate()
                            .text_size(tk.text_px(9.5))
                            .text_color(tk.c(|t| t.text_tertiary))
                            .opacity(0.7)
                            .child(hint.clone().test_text(hint))
                    })),
            )
            .child(
                div()
                    .id(id("dismiss"))
                    .test_support()
                    .role(Role::Button)
                    .aria_label("Dismiss")
                    .flex_none()
                    .size(tk.px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(tk.radius(4.))
                    .cursor_pointer()
                    .text_color(tk.c(|t| t.text_secondary))
                    .hover(|d| d.bg(tk.c(|t| t.control_fill_secondary)))
                    .gtk_tooltip("Dismiss")
                    .on_click(|_, _, cx| update_offer(cx, Offer::dismiss))
                    .child(Icon::new(IconName::Close).with_size(tk.px(11.))),
            );
        let stack = div()
            .relative()
            .min_w_0()
            .max_w(tk.px(MAX_WIDTH))
            .when(offer.content.paths.len() > 1, |d| d.children(sheets))
            .child(card);
        if cx.reduce_motion() {
            return stack.into_any_element();
        }
        let rise = tk.px(8.);
        crate::ui::motion::enter(stack, id("card-in"), ENTRANCE, move |el, t| {
            el.opacity(t).top(rise * (1. - t))
        })
        .into_any_element()
    }
}

fn shadow(drop: f32, blur: f32, tk: &Tokens) -> BoxShadow {
    BoxShadow {
        color: gpui_kit::hsla(0., 0., 0., if tk.t.dark { 0.45 } else { 0.18 }),
        offset: point(px(0.), tk.px(drop)),
        blur_radius: tk.px(blur),
        spread_radius: px(0.),
        inset: false,
    }
}
