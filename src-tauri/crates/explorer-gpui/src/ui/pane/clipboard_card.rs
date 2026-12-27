//! The clipboard card (#2470): the files on the clipboard, in the bottom-right
//! corner of each pane whose folder is not theirs. The rules are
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

use super::{PaneEvent, PaneView};

/// The card is as wide as its names, up to this.
const MAX_WIDTH: f32 = 260.;
/// A pane with less room than this goes without one.
const MIN_WIDTH: f32 = 140.;
const HEIGHT: f32 = 60.;
/// From the pane's edges, and from what stands above the card.
const INSET: f32 = 16.;
/// The height the card takes from the pane's bottom, with the inset and the
/// sheets behind it.
pub(crate) const CARD_ROOM: f32 = HEIGHT + 2. * INSET;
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

    /// The card, while this pane's folder has one ([`Self::clipboard_offer`]).
    /// A drag drops on what the card covers, so none shows meanwhile.
    pub(super) fn clipboard_card(&self, tk: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let offer = self.clipboard_offer(cx)?.clone();
        if cx.has_active_drag() {
            return None;
        }
        let pane = self.id;
        let id = |part: &str| SharedString::from(format!("clipboard-{part}-{pane}"));
        let cut = offer.content.op == Op::Cut;
        let (name, source) = (offer.content.label(), offer.source_name());
        let first = offer.first().to_string();
        let hint = actions::shortcut(cx, CommandId::Paste)
            .map(|keys| format!("{} to paste", shortcut_label(&keys)));
        let ink = tk.c(|t| if cut { t.caution } else { t.text_secondary });
        let edge = tk.c(|t| if cut { t.caution } else { t.surface_stroke });
        // An unfocused pane is dimmed by painting each of its elements faint,
        // which would let the entries under the card through: enough coats
        // of the fill cover them.
        let radius = tk.radius(RADIUS) - px(1.);
        let fill =
            |color: Hsla| [(); 5].map(|()| div().absolute().inset_0().rounded(radius).bg(color));
        // The sheets behind a card of several files, the farthest first.
        let sheets = [(16., 10.), (8., 5.)].map(|(side, rise)| {
            div()
                .absolute()
                .left(tk.px(side))
                .right(tk.px(side))
                .top(-tk.px(rise))
                .h(tk.px(2. * RADIUS))
                .rounded(tk.radius(RADIUS))
                .children(fill(tk.c(|t| t.card.over(t.background))))
                .border_1()
                .border_color(tk.c(|t| t.surface_stroke))
        });
        let card = div()
            .id(id("card"))
            .test_support()
            .block_mouse_except_scroll()
            // As a press on the list does.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    cx.emit(PaneEvent::Activated);
                }),
            )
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
            .shadow(vec![BoxShadow {
                color: gpui_kit::hsla(0., 0., 0., if tk.t.dark { 0.45 } else { 0.18 }),
                offset: point(px(0.), tk.px(4.)),
                blur_radius: tk.px(16.),
                spread_radius: px(0.),
                inset: false,
            }])
            .children(fill(tk.c(|t| t.background)))
            .child(self.card_art(&offer, tk, cx))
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
            .max_w(tk.px(MAX_WIDTH))
            .when(offer.content.paths.len() > 1, |d| d.children(sheets))
            .child(card);
        let stack = if cx.reduce_motion() {
            stack.into_any_element()
        } else {
            let (rise, key) = (tk.px(8.), offer.first().to_string());
            let id = id(&format!("card-in-{key}"));
            crate::ui::motion::enter(stack, id, ENTRANCE, move |el, t| {
                el.opacity(t).top(rise * (1. - t))
            })
            .into_any_element()
        };
        let least = tk.px(MIN_WIDTH);
        Some(
            div()
                .absolute()
                .bottom(tk.px(INSET))
                .left(tk.px(INSET))
                .right(tk.px(INSET))
                .h(tk.px(HEIGHT))
                .child(container_query(move |size, _, _| {
                    div()
                        .size_full()
                        .flex()
                        .justify_end()
                        .when(size.width >= least, |d| d.child(stack))
                }))
                .into_any_element(),
        )
    }
}
