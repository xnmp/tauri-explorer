//! The folder title on a pane whose address bar is hidden (#2402): the
//! folder's icon and name. It is the pane's first line ([`row`], #2425), or,
//! where the layout raises its titles (`--layout-title-raise`), it stands on
//! the pane's top edge, whose corner rises to hold it ([`PaneTitle`]).
//!
//! A raised pane's box is painted here, not by `ui::layout::panel`: in
//! pieces beside each other, never one over another, so a translucent pane
//! keeps one even fill. A layout with a frame titles its panes itself.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::{ElementExt as _, TestTextExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::layout::{mix_premultiplied, over_any, LayoutTokens, Panel};
use crate::domain::pane_title::{self, Place, CLEAR, HEIGHT};
use crate::domain::theme::Rgba;
use crate::ui::icons;
use crate::ui::keyed::Press;
use crate::ui::layout::{self, Painted};
use crate::ui::pane_grip::PaneGrip;
use crate::ui::theme::{hsla, Tokens};
use crate::ui::tooltip::TooltipExt as _;

/// The folder a title names, whether its pane has the focus, and what moves
/// the pane, if it can move.
pub struct Name {
    pub pane: u64,
    pub name: SharedString,
    pub path: SharedString,
    pub active: bool,
    pub grip: Option<PaneGrip>,
    /// The minimal address bar, in place of the name (#2678).
    pub crumbs: Option<Crumbs>,
}

/// A pane's crumbs, how much room they turn out to have (design px), and what
/// a press beside them does.
pub struct Crumbs {
    pub el: AnyElement,
    pub room: Rc<Cell<f32>>,
    pub press: Option<Press>,
}

impl Name {
    /// The icon and the name, cut short where the room ends.
    fn draw(self, text: f32, icon: f32, tk: &Tokens) -> impl IntoElement {
        let (ink, tint) = if self.active {
            (tk.t.text_primary, tk.t.accent)
        } else {
            (tk.t.text_secondary, tk.t.text_tertiary)
        };
        div()
            .id(SharedString::from(format!("pane-title-{}", self.pane)))
            .test_support()
            .aria_selected(self.active)
            .min_w_0()
            .h(tk.px(HEIGHT))
            .flex()
            .items_center()
            .gap(tk.px(6.))
            .text_size(tk.text_px(text))
            .line_height(tk.px(HEIGHT))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(ink))
            .gtk_tooltip(self.path)
            .child(div().flex_none().child(icons::artwork_image(
                icons::glyph("tab-folder", tint),
                f32::from(tk.px(icon)),
            )))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(self.name.clone().test_text(self.name)),
            )
    }
}

/// The title as its pane's first line, on the pane's own fill.
pub fn row(mut name: Name, tk: &Tokens) -> Stateful<Div> {
    let grip = name.grip.take();
    div()
        .id(SharedString::from(format!("pane-title-row-{}", name.pane)))
        .flex_none()
        .flex()
        .px(tk.px(14.))
        .py(tk.px(9.))
        .child(name.draw(13., 14., tk))
        .when_some(grip, |d, grip| grip.title(d))
}

/// The title in a notch cut into its pane's corner.
pub fn notch(mut name: Name, tk: &Tokens) -> Stateful<Div> {
    let grip = name.grip.take();
    div()
        .id(SharedString::from(format!("pane-title-row-{}", name.pane)))
        .min_w_0()
        .h_full()
        .flex()
        .items_center()
        .pl(tk.px(12.))
        .pr(tk.px(8.))
        .child(name.draw(12., 13., tk))
        .when_some(grip, |d, grip| grip.title(d))
}

/// A title raised on its pane's edge.
pub struct PaneTitle {
    place: Place,
    /// What the pane's content starts with, if not the pane's own fill: the
    /// column header, whose fill runs on up round the title.
    head: Option<Rgba>,
    /// The title as this frame placed it.
    label: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl PaneTitle {
    pub fn new(lt: &LayoutTokens, head: Option<Rgba>) -> Self {
        PaneTitle {
            place: Place::new(lt.title_raise, lt.inset[0].min(lt.pane_divider)),
            head,
            label: Rc::default(),
        }
    }

    /// What the title keeps above the pane's edge.
    pub fn room(&self, tk: &Tokens) -> Pixels {
        tk.px(self.place.room)
    }

    /// Where the pane's box starts at its left, under what the title keeps
    /// above it.
    pub fn corner(&self, tk: &Tokens) -> Pixels {
        tk.px(self.place.room - self.place.raise)
    }

    /// `el`, the pane's content, inside the edge that [`Self::boxed`] paints.
    pub fn content<E: Styled>(&self, el: E, panel: &Panel, tk: &Tokens) -> E {
        let border = panel.border.map_or(px(0.), |b| layout::len(tk, b.width));
        el.border(border)
            .border_color(transparent_black())
            .pt(tk.px(self.place.inset))
    }

    /// `el` as the pane's box, `panel`, with room for its title. `facing`
    /// squares the corners on one side (`WorkspaceView::reveal_facing`), and
    /// `hover` is the edge while the pointer is over the pane.
    pub fn boxed<E: Styled + ParentElement>(
        &self,
        el: E,
        panel: &Panel,
        under: Rgba,
        facing: Option<(bool, bool)>,
        hover: Option<Rgba>,
        tk: &Tokens,
    ) -> E {
        let (place, label, tk) = (self.place, self.label.clone(), *tk);
        let head = self.head;
        let painted = layout::painted(panel, under, &tk);
        el.pt(self.room(&tk)).child(
            canvas(
                |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                move |bounds, hitbox, window, _| {
                    let mut painted = painted.clone();
                    if let (Some(color), Some((_, edge)), true) =
                        (hover, &mut painted.border, hitbox.is_hovered(window))
                    {
                        *edge = color;
                    }
                    paint(
                        bounds,
                        &place,
                        label.get(),
                        &painted,
                        head,
                        facing,
                        &tk,
                        window,
                    );
                },
            )
            .absolute()
            .inset_0(),
        )
    }

    /// The title itself, over the pane's box. All of the raised corner is
    /// part of it.
    pub fn label(&self, mut name: Name, tk: &Tokens) -> AnyElement {
        let place = self.place;
        let seen = self.label.clone();
        let grip = name.grip.take();
        let (named, room, press) = match name.crumbs.take() {
            Some(crumbs) => (crumbs.el, Some(crumbs.room), crumbs.press),
            None => (name.draw(12., 13., tk).into_any_element(), None, None),
        };
        let scale = tk.scale;
        // The corner's top is this far over the name's line.
        let over = (place.raise + place.top).max(0.);
        div()
            .absolute()
            .left_0()
            .right(tk.px(place.left + place.curve()))
            .top(tk.px(place.room + place.top - over))
            .h(tk.px(over + HEIGHT))
            .flex()
            .when_some(room.clone(), |d, room| {
                d.on_prepaint(move |b, window, _| crate::ui::record_width(&room, b, scale, window))
            })
            .child(
                div()
                    .id("pane-title-grip")
                    .min_w_0()
                    .flex()
                    .pt(tk.px(over))
                    .pl(tk.px(place.left))
                    .pr(tk.px(CLEAR))
                    .child(
                        div()
                            .on_prepaint(move |b, _, _| seen.set(Some(b)))
                            .min_w_0()
                            .flex()
                            .child(named),
                    )
                    // A press on crumbs is theirs: it may be on its way to
                    // typing a path, which only the active pane does.
                    .when_some(grip, |d, grip| match room {
                        Some(_) => grip.with_menu(d),
                        None => grip.title(d),
                    })
                    .when_some(press, |d, press| {
                        d.cursor_text().on_click(move |_, w, cx| press(w, cx))
                    }),
            )
            .into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn paint(
    slot: Bounds<Pixels>,
    place: &Place,
    label: Option<Bounds<Pixels>>,
    p: &Painted,
    head: Option<Rgba>,
    facing: Option<(bool, bool)>,
    tk: &Tokens,
    window: &mut Window,
) {
    // Whole device pixels throughout, so the pieces meet exactly.
    let device = window.scale_factor();
    let whole = |v: Pixels| (f32::from(v) * device).round();
    let at = |v: f32| px(v / device);
    let (left, right) = (whole(slot.left()), whole(slot.right()));
    let (top, bottom) = (whole(slot.top() + tk.px(place.room)), whole(slot.bottom()));
    let Some(label) = label.filter(|_| right > left && bottom > top) else {
        return;
    };
    let raise = whole(tk.px(place.raise));
    let width = whole(tk.px(place.curve()));
    // As thick as GPUI strokes a border: half a device pixel rounds down.
    let stroke = p
        .border
        .map_or(0., |(w, _)| (f32::from(w) * device - 0.5).ceil().max(1.));
    // The fill down to the content, and where that starts.
    let crown = head.map_or(p.fill, |c| over_any(c, p.fill));
    let start = top + stroke + whole(tk.px(place.inset));
    let edge = p.border.map_or(crown, |(_, c)| over_any(c, crown));
    let clear = tk.px(CLEAR);
    // The pane's corner stands raised up to `from`; its own edge starts at
    // `to`.
    let from = whole(label.right() + clear);
    let to = from + width;
    let from = from.clamp(left, right);
    let to = to.clamp(from, right);

    let rect = |l: f32, t: f32, r: f32, b: f32| {
        Bounds::from_corners(point(at(l), at(t)), point(at(r), at(b)))
    };
    // A mask grows to whole device pixels: from just inside its edges, so
    // that no rounding error takes in a pixel more.
    let mask = |l: f32, t: f32, r: f32, b: f32| ContentMask {
        bounds: rect(l + 0.25, t + 0.25, r - 0.25, b - 0.25),
    };
    let mut radii = Corners::all(p.radius);
    match facing {
        Some((true, true)) => (radii.top_right, radii.bottom_right) = (px(0.), px(0.)),
        Some((true, false)) => (radii.top_left, radii.bottom_left) = (px(0.), px(0.)),
        Some((false, true)) => (radii.bottom_left, radii.bottom_right) = (px(0.), px(0.)),
        Some((false, false)) => (radii.top_left, radii.top_right) = (px(0.), px(0.)),
        None => {}
    }
    let line = p.border.map_or(transparent_black(), |(_, c)| hsla(c));
    let part =
        |top: f32, seen: ContentMask<Pixels>, color: Rgba, line: Hsla, window: &mut Window| {
            window.with_content_mask(Some(seen), |window| {
                let whole = rect(left, top, right, bottom);
                let inner = rect(left + stroke, top + stroke, right - stroke, bottom - stroke);
                window.paint_drop_shadows(whole, radii, &p.shadows);
                window.paint_quad(quad(
                    whole,
                    radii,
                    hsla(color),
                    at(stroke),
                    line,
                    BorderStyle::Solid,
                ));
                let inside = radii.map(|r| (*r - at(stroke)).max(px(0.)));
                window.paint_inset_shadows(inner, inside, &p.insets);
            });
        };
    let body = |top: f32, [l, t, r, b]: [f32; 4], window: &mut Window| {
        part(top, mask(l, t, r, start), crown, line, window);
        part(top, mask(l, start, r, b), p.fill, line, window);
    };
    // Shadows fall past the box: the outer pieces reach as far as they do.
    const FAR: f32 = 4096.;
    let (inside, beyond) = (top + stroke, bottom + FAR);
    body(top - raise, [left - FAR, top - FAR, from, beyond], window);
    body(top, [to, top - FAR, right + FAR, beyond], window);
    body(top - raise, [from, inside, to, beyond], window);
    let (high, wide) = (raise as usize, (to - from) as usize);
    for x in 0..wide {
        // The shadow follows the curve down.
        let seen = mask(from + x as f32, top - FAR, from + x as f32 + 1., inside);
        let level = top - raise + pane_title::level(x, high, wide);
        window.with_content_mask(Some(seen), |window| {
            window.paint_drop_shadows(rect(left, level, right, bottom), radii, &p.shadows);
        });
    }
    for dot in pane_title::curve(high, wide, stroke as usize) {
        let (x, y) = (from + dot.x as f32, top - raise + dot.y as f32);
        let covered = dot.edge + dot.fill;
        let color = mix_premultiplied(edge, crown, dot.fill / covered);
        let color = color.mix_transparent(covered * 100.);
        window.paint_quad(fill(rect(x, y, x + 1., y + dot.rows as f32), hsla(color)));
    }
}
