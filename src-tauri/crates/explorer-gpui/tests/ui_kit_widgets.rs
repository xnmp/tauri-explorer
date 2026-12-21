//! The shell's own small widgets (backlog `KIT-6`, `KIT-7`, `KIT-8`): the
//! `.go-up-button` pill and the modal buttons (`ui::button`), the two
//! `.spinner` sizes (`ui::spinner`) and the range input (`ui::slider`),
//! drawn in a column at the zooms they meet, held to the layout
//! invariants (`common/layout.rs`) at their CSS sizes, and each one's paint
//! read back from the frame GPUI painted against the active theme's
//! tokens, in a light and a dark theme.

mod common;

use common::layout::{self, Axis, Rect, Role};
use common::paint::{painted_quads, same, top_paint, Paint};
use explorer_gpui::domain::theme::{Rgba, ThemeTokens, DARK, LIGHT};
use explorer_gpui::domain::video_player::{range_look, RANGE_THUMB};
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::button::{self, Family, Kind};
use explorer_gpui::ui::slider::{self, Range, SliderState};
use explorer_gpui::ui::spinner::{self, Size};
use explorer_gpui::ui::theme::{self, hsla, Tokens};
use gpui_kit::test::TestWindowExt;
use gpui_kit::TestSupportExt as _;
use gpui_kit::{
    div, point, px, size, AnyWindowHandle, AppContext as _, Bounds, Context, Entity, Hsla,
    InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, TestAppContext, VisualTestContext, Window, WindowBounds,
    WindowOptions,
};

struct Widgets {
    slider: Entity<SliderState>,
}

impl Render for Widgets {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let base = tk.t.background;
        let modal = |id: &'static str, kind: Kind, label: &'static str| {
            button::frame(id, Family::Modal, kind, base, &tk)
                .test_support()
                .child(label)
        };
        div().size_full().bg(tk.c(|t| t.background)).child(
            div()
                .id("widgets")
                .test_support()
                .w(tk.px(480.))
                .p(tk.px(16.))
                .flex()
                .flex_col()
                .items_start()
                .gap(tk.px(12.))
                .child(button::go_up("go-up", &tk).test_support())
                .child(
                    div()
                        .id("buttons")
                        .test_support()
                        .flex()
                        .gap(tk.px(8.))
                        .child(modal("secondary", Kind::Secondary, "Cancel"))
                        .child(modal("primary", Kind::Primary, "Save"))
                        .child(modal("danger", Kind::Danger, "Delete")),
                )
                .child(spinner::spinner("spinner-search", Size::Search, &tk))
                .child(spinner::spinner("spinner-preview", Size::Preview, &tk))
                .child(
                    div()
                        .id("slider-box")
                        .test_support()
                        .w(tk.px(140.))
                        .child(self.slider.clone()),
                ),
        )
    }
}

struct Fixture {
    handle: AnyWindowHandle,
    view: Entity<Widgets>,
}

fn open(cx: &mut TestAppContext) -> Fixture {
    let (handle, view) = cx.update(|cx| {
        ui::init(AppState::new(None), cx);
        theme::apply(LIGHT, "light", 100., cx);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Default::default(),
                size: size(px(1000.), px(800.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, |_, cx| {
            let slider = cx.new(|cx| SliderState::new(Range::new(8., 24., 1.), 16., cx));
            cx.new(|_| Widgets { slider })
        })
        .expect("window")
    });
    let fx = Fixture { handle, view };
    draw(cx, &fx);
    fx
}

fn draw(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn bounds(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Bounds<Pixels> {
    let id = SharedString::from(id.to_string());
    cx.update_window(fx.handle, |_, w, _| w.find(id).bounds())
        .unwrap()
}

fn use_theme(cx: &mut TestAppContext, fx: &Fixture, t: ThemeTokens, zoom: f32) {
    cx.update(|cx| theme::apply(t, if t.dark { "dark" } else { "light" }, zoom, cx));
    fx.view.update(cx, |_, cx| cx.notify());
    draw(cx, fx);
}

fn paint(cx: &mut TestAppContext, fx: &Fixture, p: (f32, f32)) -> Option<Hsla> {
    let (quads, scale) = painted_quads(cx, fx.handle);
    match top_paint(&quads, scale, point(p.0, p.1)) {
        Some(Paint::Solid(c)) => Some(c),
        _ => None,
    }
}

fn is(c: Option<Hsla>, want: Hsla) -> bool {
    c.is_some_and(|c| same(c, want))
}

fn hover(cx: &mut TestAppContext, fx: &Fixture, at: (f32, f32)) {
    VisualTestContext::from_window(fx.handle, cx).simulate_mouse_move(
        point(px(at.0), px(at.1)),
        None,
        Modifiers::none(),
    );
    draw(cx, fx);
}

/// KIT-B-R6: under the platform's reduced-motion setting the WebView keeps
/// Quick Open's, Search in Files' and the preview's `.spinner` turning
/// (only `.spinner-small` stops), so both still ask for the next frame;
/// GPUI's `with_animation` held them still.
#[gpui_kit::test]
fn the_search_and_preview_spinners_keep_turning_under_reduced_motion(cx: &mut TestAppContext) {
    let fx = open(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    draw(cx, &fx);
    let asked = cx
        .update_window(fx.handle, |_, w, cx| {
            w.refresh();
            w.render_frame(cx);
            w.simulate_next_frame(cx)
        })
        .unwrap();
    assert!(asked > 0, "a spinner asks for the next frame");
}

/// Each widget keeps its CSS size at 100% and 150%, and the column of them
/// holds the layout invariants: `.spinner` 16px and 20px squares, the
/// range 20px tall (WebKitGTK's thumb) in its 140px `.range-input` box,
/// the pill and the buttons their padding plus a CSS `normal` line.
#[gpui_kit::test]
fn the_widgets_keep_their_css_sizes_and_the_layout_invariants(cx: &mut TestAppContext) {
    let fx = open(cx);
    for zoom in [100f32, 150.] {
        use_theme(cx, &fx, LIGHT, zoom);
        let scale = zoom / 100.;
        let context = format!("at {zoom}%");
        let column = Rect::of(bounds(cx, &fx, "widgets"));
        let pad = (16. * scale).round();
        let content = Rect::new(
            column.x0 + pad,
            column.y0 + pad,
            column.x1 - pad,
            column.y1 - pad,
        );
        let surface = cx
            .update_window(fx.handle, |_, w, _| {
                layout::collect(
                    w,
                    "widgets",
                    &["widgets"],
                    content,
                    Axis::Y,
                    |id| match id {
                        "go-up" | "buttons" | "spinner-search" | "spinner-preview"
                        | "slider-box" => Some(Role::Item),
                        "secondary" | "primary" | "danger" | "slider" | "slider-thumb" => {
                            Some(Role::Part)
                        }
                        _ => None,
                    },
                )
            })
            .unwrap();
        layout::assert_clean(&surface, &context);
        let near = |got: f32, css: f32, what: &str| {
            let slack = if zoom == 100. { 0.5 } else { 1.5 };
            assert!(
                (got - css * scale).abs() <= slack,
                "{context}: {what} is {got}, CSS {css}"
            );
        };
        for (id, side) in [("spinner-search", 16.), ("spinner-preview", 20.)] {
            let b = Rect::of(bounds(cx, &fx, id));
            near(b.width(), side, id);
            near(b.height(), side, id);
        }
        let slider = Rect::of(bounds(cx, &fx, "slider"));
        near(slider.width(), 140., "the range's width");
        near(slider.height(), RANGE_THUMB, "the range's height");
        let thumb = Rect::of(bounds(cx, &fx, "slider-thumb"));
        near(thumb.width(), RANGE_THUMB, "the thumb");
        assert!(
            thumb.x0 >= slider.x0 - 0.5 && thumb.x1 <= slider.x1 + 0.5,
            "{context}: the thumb stays inside the range: {thumb:?} in {slider:?}"
        );
        let line = 13. * button::LINE;
        near(
            Rect::of(bounds(cx, &fx, "go-up")).height(),
            6. + line + 6. + 2.,
            "the go-up pill's height",
        );
        let modal = button::metrics(Family::Modal);
        near(
            Rect::of(bounds(cx, &fx, "primary")).height(),
            modal.py * 2. + modal.size * button::LINE + 2.,
            "a modal button's height",
        );
    }
}

/// The pill fills `--control-fill` inside `--control-stroke` and hovers to
/// `--subtle-fill-secondary`; the buttons take their kind's paint; the
/// range's rail left of the thumb is `--accent`, right of it WebKitGTK's
/// track tone, the thumb its white disc. In a light and a dark theme, so
/// no colour is fixed.
#[gpui_kit::test]
fn the_widgets_paint_the_themes_tokens(cx: &mut TestAppContext) {
    let fx = open(cx);
    for t in [LIGHT, DARK] {
        use_theme(cx, &fx, t, 100.);
        let name = if t.dark { "dark" } else { "light" };
        let base = t.background;
        let over = |c: Rgba| hsla(c.over(base));

        let pill = Rect::of(bounds(cx, &fx, "go-up"));
        let pill_paint = button::paint(Family::GoUp, Kind::Secondary, base, &t);
        let inside = (pill.x1 - 4., (pill.y0 + pill.y1) / 2.);
        let edge = ((pill.x0 + pill.x1) / 2., pill.y0 + 0.5);
        hover(cx, &fx, (900., 700.));
        assert!(
            is(paint(cx, &fx, inside), pill_paint.fill),
            "{name}: the pill rests on --control-fill"
        );
        assert!(
            is(paint(cx, &fx, edge), pill_paint.stroke),
            "{name}: the pill's edge is --control-stroke"
        );
        hover(
            cx,
            &fx,
            ((pill.x0 + pill.x1) / 2., (pill.y0 + pill.y1) / 2.),
        );
        assert!(
            is(paint(cx, &fx, inside), pill_paint.hover.unwrap()),
            "{name}: the hovered pill fills --control-fill-secondary"
        );
        hover(cx, &fx, (900., 700.));

        for (id, kind) in [
            ("secondary", Kind::Secondary),
            ("primary", Kind::Primary),
            ("danger", Kind::Danger),
        ] {
            let b = Rect::of(bounds(cx, &fx, id));
            let want = button::paint(Family::Modal, kind, base, &t).fill;
            assert!(
                is(paint(cx, &fx, (b.x1 - 4., (b.y0 + b.y1) / 2.)), want),
                "{name}: {id} fills its kind's token"
            );
        }
        let b = Rect::of(bounds(cx, &fx, "primary"));
        assert!(
            is(
                paint(cx, &fx, (b.x1 - 4., (b.y0 + b.y1) / 2.)),
                over(t.accent)
            ),
            "{name}: the primary button is --accent"
        );

        let p = slider::paint(&t);
        let look = range_look(t.dark);
        let r = Rect::of(bounds(cx, &fx, "slider"));
        let thumb = Rect::of(bounds(cx, &fx, "slider-thumb"));
        let mid = (r.y0 + r.y1) / 2.;
        assert!(
            is(paint(cx, &fx, (r.x0 + 14., mid)), hsla(p.fill)),
            "{name}: the rail left of the thumb is --accent"
        );
        assert!(
            is(paint(cx, &fx, (r.x1 - 14., mid)), hsla(p.track)),
            "{name}: the rail right of the thumb is the track"
        );
        let [tr, tg, tb, ta] = look.thumb_fill;
        assert!(
            is(
                paint(
                    cx,
                    &fx,
                    ((thumb.x0 + thumb.x1) / 2., (thumb.y0 + thumb.y1) / 2.)
                ),
                hsla(Rgba(tr, tg, tb, ta))
            ),
            "{name}: the thumb is WebKitGTK's disc"
        );
        assert!(
            !is(paint(cx, &fx, (r.x0 + 14., mid)), hsla(p.track)),
            "{name}: the fill is not the track"
        );
    }
}

/// PX2-N11: the range as WebKit's Adwaita theme paints it, read from
/// headless WebKit (WPE) at 100% and 140% on `#0d1117` and white pages,
/// the value a quarter along (`<input type=range>`, `accent-color`): in a
/// dark `color-scheme` the thumb is #d2d2d2, not white; its 1px ring is
/// black at 50/255 laid over the page around the disc (#0a0d12 on the dark
/// page), not over the disc; the unfilled rail is white at 30/255
/// (#292d32); in light, white, the same ring, black at 40/255. The rail
/// is 6px thick at both zooms (page zoom does not scale it; the thumb
/// does). Run 2026-12-14-041742 (settings-slider): the shell's thumb
/// #ffffff ringed #cbcbcb inside, its rail #33363b.
#[gpui_kit::test]
fn the_range_paints_webkits_adwaita_thumb_and_rail(cx: &mut TestAppContext) {
    use common::paint::composite_at;
    let fx = open(cx);
    for (t, thumb_fill, rail) in [
        (DARK, Rgba(210, 210, 210, 255), Rgba(255, 255, 255, 30)),
        (LIGHT, Rgba(255, 255, 255, 255), Rgba(0, 0, 0, 40)),
    ] {
        for zoom in [100f32, 140.] {
            use_theme(cx, &fx, t, zoom);
            let name = format!("{} {zoom}%", if t.dark { "dark" } else { "light" });
            let (quads, scale) = painted_quads(cx, fx.handle);
            let rgb = |x: f32, y: f32| {
                let c = composite_at(&quads, scale, point(x, y));
                let b = |v: f32| (v * 255.).round() as i32;
                [b(c.r), b(c.g), b(c.b)]
            };
            let near = |got: [i32; 3], want: Rgba| {
                (got[0] - want.0 as i32).abs() <= 2
                    && (got[1] - want.1 as i32).abs() <= 2
                    && (got[2] - want.2 as i32).abs() <= 2
            };
            let page = t.background;
            let r = Rect::of(bounds(cx, &fx, "slider"));
            let thumb = Rect::of(bounds(cx, &fx, "slider-thumb"));
            let (cx_, cy) = ((thumb.x0 + thumb.x1) / 2., (thumb.y0 + thumb.y1) / 2.);
            let got = rgb(cx_, cy);
            assert!(near(got, thumb_fill), "{name}: thumb {got:?}");
            let ring = rgb(cx_, thumb.y0 + 0.25);
            let want = Rgba(0, 0, 0, 50).over(page);
            assert!(near(ring, want), "{name}: ring {ring:?}, want {want:?}");
            // The rail right of the thumb, and its thickness down a column.
            let x = r.x1 - 10.;
            let want = rail.over(page);
            let got = rgb(x, (r.y0 + r.y1) / 2.);
            assert!(near(got, want), "{name}: rail {got:?}, want {want:?}");
            let step = 0.5;
            let rows = (0..((r.y1 - r.y0) / step) as usize)
                .filter(|i| near(rgb(x, r.y0 + step * (*i as f32 + 0.5)), want))
                .count();
            let thick = rows as f32 * step;
            assert!((thick - 6.).abs() <= 0.5, "{name}: rail {thick}px thick");
        }
    }
}

/// Two neighbours: an earlier card with a fill, then a later one whose
/// blurred drop shadow reaches over the first card but whose box does not.
struct ShadowNeighbours;

impl Render for ShadowNeighbours {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .gap(px(8.))
            .p(px(40.))
            .child(
                div()
                    .size(px(100.))
                    .bg(gpui_kit::rgb(0x336699))
                    // Its own shadow puts its fill above the window's
                    // background in the draw order, as a card's is.
                    .shadow(vec![gpui_kit::BoxShadow {
                        color: gpui_kit::hsla(0., 0., 0., 0.5),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(2.),
                        spread_radius: px(0.),
                        inset: false,
                    }]),
            )
            .child(
                div()
                    .size(px(100.))
                    .bg(gpui_kit::rgb(0xeeeeee))
                    .shadow(vec![gpui_kit::BoxShadow {
                        color: gpui_kit::hsla(0., 0., 0., 0.5),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(12.),
                        spread_radius: px(0.),
                        inset: false,
                    }]),
            )
    }
}

/// CSS paints a later sibling's `box-shadow` over an earlier sibling where
/// its blur reaches it. The shadow draws only outside its own element
/// (LB:floating-islands), but it must still order by its blurred extent,
/// not by the element box it knocks out.
#[gpui_kit::test]
fn a_later_cards_shadow_tail_draws_over_an_earlier_neighbour(cx: &mut TestAppContext) {
    let (handle, _view) = cx.update(|cx| {
        ui::init(AppState::new(None), cx);
        theme::apply(LIGHT, "light", 100., cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
            cx.new(|_| ShadowNeighbours)
        })
        .expect("window")
    });
    common::settle(cx, handle, 3);
    let (quads, shadows) = cx
        .update_window(handle, |_, w, _| (w.painted_quads(), w.painted_shadows()))
        .unwrap();
    let shadow = shadows
        .iter()
        .max_by(|a, b| a.shape_bounds.left().0.total_cmp(&b.shape_bounds.left().0))
        .expect("the later card's shadow");
    let card = quads
        .iter()
        .filter(|q| q.bounds.right() <= shadow.shape_bounds.left())
        .map(|q| q.order)
        .max()
        .expect("the earlier card's layers");
    assert!(
        shadow.order > card,
        "shadow {} over the earlier card {card}",
        shadow.order
    );
}
