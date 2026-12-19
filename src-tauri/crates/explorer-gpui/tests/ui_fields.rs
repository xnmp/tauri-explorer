//! The shell's text fields (`ui::field`, backlog `KIT-1`, `KIT-3`): every
//! WebView input class drawn in a column at the widths and zooms it can
//! meet, held to the layout invariants (`common/layout.rs`), each spanning
//! its container at the height its CSS gives; and each state's paint
//! (rest, hover, focus, disabled, invalid) read back from the frame GPUI
//! painted, against the active theme's own tokens in a light and a dark
//! theme.

mod common;

use common::layout::{self, Axis, Rect, Role};
use common::paint::{painted_quads, same, top_paint, Paint};
use explorer_gpui::domain::theme::{Rgba, ThemeTokens, DARK, LIGHT};
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::field::{Field, TextField};
use explorer_gpui::ui::theme::{self, hsla, Tokens};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::test::TestWindowExt;
use gpui_kit::Focusable as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::{
    div, point, px, size, AnyWindowHandle, AppContext as _, Bounds, Context, Entity, Hsla,
    InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, TestAppContext, VisualTestContext, Window, WindowBounds,
    WindowOptions,
};

/// Every class, with the rows it is drawn with (1: an `<input>`).
const FIELDS: &[(Field, usize)] = &[
    (Field::Modal, 1),
    (Field::PrDescription, 4),
    (Field::GraphPrompt, 1),
    (Field::PluginPrompt, 1),
    (Field::Settings, 1),
    (Field::PluginSetting, 1),
    (Field::BranchFilter, 1),
    (Field::Report, 1),
    (Field::Report, 8),
    (Field::NewFolder, 1),
    (Field::NewFolderTile, 1),
    (Field::TabRename, 1),
    (Field::SettingsSearch, 1),
    (Field::KeybindingsSearch, 1),
    (Field::PluginsSearch, 1),
    (Field::WorkspaceName, 1),
    (Field::WorkspaceRename, 1),
];

/// The border-box height each class gets in the WebView (design px):
/// padding + lines at CSS `normal` (Inter 1.2109 x the type size, or the
/// class's own `line-height`) + borders, or its fixed `height`.
fn css_height(field: Field, rows: usize) -> f32 {
    let normal = |size: f32| size * 1.2109375;
    match (field, rows) {
        // 10+10 padding, 14px, 1px top + 2px bottom edge.
        (Field::Modal, _) => 20. + normal(14.) + 3.,
        // 8px padding, four 14px lines, 1px edges.
        (Field::PrDescription, n) => 16. + normal(14.) * n as f32 + 2.,
        (Field::GraphPrompt, _) => 12. + normal(14.) + 2.,
        (Field::PluginPrompt, _) => 20. + normal(14.) + 2.,
        (Field::Settings, _) => 32.,
        // `font: inherit` keeps the page's 1.5 line (WPE: 33.5px, FRAC-R3).
        (Field::PluginSetting, _) => 12. + 13. * 1.5 + 2.,
        (Field::BranchFilter, _) => 8. + normal(14.) + 2.,
        // Inherits the page's `line-height: 1.5` (`font: inherit`).
        (Field::Report, n) => 18. + 13. * 1.5 * n as f32 + 2.,
        (Field::NewFolder, _) => 24.,
        (Field::NewFolderTile, _) => normal(13.) + 2.,
        (Field::TabRename, _) => 4. + normal(12.) + 2.,
        // `.settings-search`: 5px 10px padding (`SettingsDialog.svelte:612`).
        (Field::SettingsSearch, _) => 10. + normal(13.) + 2.,
        // `.search-input`: 8px 12px (`KeybindingsSettings.svelte:354`).
        (Field::KeybindingsSearch, _) => 16. + normal(13.) + 2.,
        // `.plugins-search`: 6px 8px and `font: inherit`, so the page's
        // `line-height: 1.5` (`PluginsDialog.svelte:49`): 6 + 19.5 + 6 and
        // 1px edges, 33.5px (the WebView's 46px at 140%, `PX2-N16`).
        (Field::PluginsSearch, _) => 33.5,
        // `.save-input`: 8px 12px, 14px (`WorkspaceDialog.svelte:228`);
        // `.rename-input`: 4px 8px, 13px.
        (Field::WorkspaceName, _) => 16. + normal(14.) + 2.,
        (Field::WorkspaceRename, _) => 8. + normal(13.) + 2.,
    }
}

fn id(i: usize) -> SharedString {
    format!("field-{i}").into()
}

enum Editor {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}

struct Fields {
    editors: Vec<Editor>,
    width: f32,
    disabled: Option<usize>,
    invalid: Option<usize>,
}

impl Render for Fields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        div().size_full().bg(tk.c(|t| t.background)).child(
            div()
                .id("fields")
                .w(tk.px(self.width))
                .p(tk.px(16.))
                .flex()
                .flex_col()
                .gap(tk.px(12.))
                .children(self.editors.iter().enumerate().map(|(i, e)| {
                    let (field, rows) = FIELDS[i];
                    match e {
                        Editor::Line(s) => TextField::new(id(i), field, s),
                        Editor::Area(s) => TextField::area(id(i), field, s, rows),
                    }
                    .disabled(self.disabled == Some(i))
                    .invalid(self.invalid == Some(i))
                    .w_full()
                }))
                .test_support(),
        )
    }
}

struct Fixture {
    handle: AnyWindowHandle,
    view: Entity<Fields>,
}

fn open(cx: &mut TestAppContext) -> Fixture {
    let (handle, view) = cx.update(|cx| {
        ui::init(AppState::new(None), cx);
        theme::apply(LIGHT, "light", 100., cx);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Default::default(),
                size: size(px(1400.), px(1100.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, |w, cx| {
            cx.new(|cx| Fields {
                editors: FIELDS
                    .iter()
                    .map(|(_, rows)| {
                        let text = "a value long enough to run past the narrowest field's width";
                        if *rows > 1 {
                            Editor::Area(cx.new(|cx| TextareaState::new(w, cx).default_value(text)))
                        } else {
                            Editor::Line(cx.new(|cx| InputState::new(w, cx).default_value(text)))
                        }
                    })
                    .collect(),
                width: 480.,
                disabled: None,
                invalid: None,
            })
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

fn set(cx: &mut TestAppContext, fx: &Fixture, f: impl FnOnce(&mut Fields)) {
    fx.view.update(cx, |v, cx| {
        f(v);
        cx.notify();
    });
    draw(cx, fx);
}

fn bounds(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<SharedString>) -> Bounds<Pixels> {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, _| w.find(id).bounds())
        .unwrap()
}

fn use_theme(cx: &mut TestAppContext, fx: &Fixture, t: ThemeTokens, zoom: f32) {
    cx.update(|cx| theme::apply(t, if t.dark { "dark" } else { "light" }, zoom, cx));
    fx.view.update(cx, |_, cx| cx.notify());
    draw(cx, fx);
}

/// Every class spans its column at the height its CSS gives, and the
/// column holds its invariants, at each width and zoom a dialog or form
/// can meet.
#[gpui_kit::test]
fn every_field_spans_its_container_at_its_css_height(cx: &mut TestAppContext) {
    let fx = open(cx);
    for zoom in [100f32, 150.] {
        use_theme(cx, &fx, LIGHT, zoom);
        let scale = zoom / 100.;
        for width in [160f32, 360., 720.] {
            set(cx, &fx, |v| v.width = width);
            let context = format!("{width}px at {zoom}%");
            let column = Rect::of(bounds(cx, &fx, "fields"));
            let pad = (16. * scale).round();
            let content = Rect::new(
                column.x0 + pad,
                column.y0 + pad,
                column.x1 - pad,
                column.y1 - pad,
            );
            let surface = cx
                .update_window(fx.handle, |_, w, _| {
                    layout::collect(w, "fields", &["fields"], content, Axis::Y, |id| {
                        id.starts_with("field-").then_some(Role::Item)
                    })
                })
                .unwrap();
            layout::assert_clean(&surface, &context);
            for (i, (field, rows)) in FIELDS.iter().enumerate() {
                let b = Rect::of(bounds(cx, &fx, id(i)));
                assert!(
                    (b.x0 - content.x0).abs() <= 0.5 && (b.x1 - content.x1).abs() <= 0.5,
                    "{context}: {field:?} spans the column: {b:?} in {content:?}"
                );
                let want = css_height(*field, *rows) * scale;
                // Each padding, line and edge rounds to whole pixels
                // (`Tokens::px`), up to half a pixel each when zoomed.
                let slack = if zoom == 100. { 1.0 } else { 3.0 };
                assert!(
                    (b.height() - want).abs() <= slack,
                    "{context}: {field:?} x{rows} is {} tall, CSS {want}",
                    b.height()
                );
            }
        }
    }
}

/// The top paint at `p` (window px).
fn paint(cx: &mut TestAppContext, fx: &Fixture, p: (f32, f32)) -> Option<Hsla> {
    let (quads, scale) = painted_quads(cx, fx.handle);
    match top_paint(&quads, scale, point(p.0, p.1)) {
        Some(Paint::Solid(c)) => Some(c),
        _ => None,
    }
}

struct Samples {
    /// Inside the box, right of any text or caret.
    fill: (f32, f32),
    top: (f32, f32),
    bottom: (f32, f32),
    /// 1px outside the border box, left.
    outside: (f32, f32),
}

fn samples(cx: &mut TestAppContext, fx: &Fixture, i: usize) -> Samples {
    let b = bounds(cx, fx, id(i));
    let (x0, y0, x1, y1) = (
        f32::from(b.left()),
        f32::from(b.top()),
        f32::from(b.right()),
        f32::from(b.bottom()),
    );
    let mid_y = (y0 + y1) / 2.;
    Samples {
        fill: (x1 - 3.5, mid_y),
        top: ((x0 + x1) / 2., y0 + 0.5),
        bottom: ((x0 + x1) / 2., y1 - 0.5),
        outside: (x0 - 1.5, mid_y),
    }
}

fn is(c: Option<Hsla>, want: Rgba) -> bool {
    c.is_some_and(|c| same(c, hsla(want)))
}

fn index(field: Field) -> usize {
    FIELDS.iter().position(|(f, _)| *f == field).unwrap()
}

fn focus(cx: &mut TestAppContext, fx: &Fixture, i: usize) {
    let view = fx.view.clone();
    cx.update_window(fx.handle, |_, w, cx| {
        let handle = match &view.read(cx).editors[i] {
            Editor::Line(e) => e.read(cx).focus_handle(cx),
            Editor::Area(e) => e.read(cx).focus_handle(cx),
        };
        handle.focus(w, cx);
    })
    .unwrap();
    draw(cx, fx);
}

fn hover(cx: &mut TestAppContext, fx: &Fixture, at: (f32, f32)) {
    VisualTestContext::from_window(fx.handle, cx).simulate_mouse_move(
        point(px(at.0), px(at.1)),
        None,
        Modifiers::none(),
    );
    draw(cx, fx);
}

/// Each state's chrome is the theme's: `modal.css`'s field at rest fills
/// `--control-fill` inside `--control-stroke` over a 2px
/// `--control-stroke-secondary` bottom edge, hovered fills
/// `--control-fill-secondary`, focused takes `--accent` all round (the
/// bottom too), `.error` `--system-critical`, `:disabled` halves the
/// opacity; the PR description's focus is a 2px `--focus-stroke-outer`
/// outline 1px out, and the settings field hovers to the secondary fill.
/// In a light and a dark theme, so no colour is fixed.
#[gpui_kit::test]
fn each_fields_states_paint_the_themes_tokens(cx: &mut TestAppContext) {
    let fx = open(cx);
    let modal = index(Field::Modal);
    let pr = index(Field::PrDescription);
    let settings = index(Field::Settings);
    for t in [LIGHT, DARK] {
        let name = if t.dark { "dark" } else { "light" };
        use_theme(cx, &fx, t, 100.);
        hover(cx, &fx, (1390., 1090.));
        let s = samples(cx, &fx, modal);
        assert!(
            is(paint(cx, &fx, s.fill), t.control_fill),
            "{name}: rest fill"
        );
        assert!(
            is(paint(cx, &fx, s.top), t.control_stroke),
            "{name}: rest edge"
        );
        assert!(
            is(paint(cx, &fx, s.bottom), t.control_stroke_secondary),
            "{name}: the 2px bottom edge"
        );

        hover(cx, &fx, s.fill);
        assert!(
            is(paint(cx, &fx, s.fill), t.control_fill_secondary),
            "{name}: hover fill"
        );
        let st = samples(cx, &fx, settings);
        hover(cx, &fx, st.fill);
        assert!(
            is(paint(cx, &fx, st.fill), t.control_fill_secondary),
            "{name}: the settings field hovers too"
        );
        hover(cx, &fx, (1390., 1090.));

        focus(cx, &fx, modal);
        assert!(is(paint(cx, &fx, s.top), t.accent), "{name}: focus edge");
        assert!(
            is(paint(cx, &fx, s.bottom), t.accent),
            "{name}: focus bottom"
        );
        assert!(
            !is(paint(cx, &fx, s.outside), t.focus_stroke),
            "{name}: no ring outside"
        );

        let p = samples(cx, &fx, pr);
        assert!(
            !is(paint(cx, &fx, p.outside), t.focus_stroke),
            "{name}: no ring at rest"
        );
        focus(cx, &fx, pr);
        assert!(
            is(paint(cx, &fx, p.outside), t.focus_stroke),
            "{name}: the outline"
        );
        assert!(
            is(paint(cx, &fx, p.top), t.control_stroke),
            "{name}: its edge stays"
        );
        assert!(
            is(paint(cx, &fx, s.top), t.control_stroke),
            "{name}: the modal field blurred"
        );

        set(cx, &fx, |v| v.invalid = Some(modal));
        assert!(
            is(paint(cx, &fx, s.top), t.critical),
            "{name}: invalid edge"
        );
        assert!(
            is(paint(cx, &fx, s.bottom), t.critical),
            "{name}: invalid bottom"
        );

        set(cx, &fx, |v| {
            v.invalid = None;
            v.disabled = Some(modal);
        });
        hover(cx, &fx, s.fill);
        let fill = paint(cx, &fx, s.fill).expect("a fill");
        let rest = hsla(t.control_fill);
        assert!(
            (fill.a - rest.a * 0.5).abs() < 0.01
                && same(Hsla { a: 1., ..fill }, Hsla { a: 1., ..rest }),
            "{name}: disabled is the rest fill at half opacity, never the hover: {fill:?}"
        );
        set(cx, &fx, |v| v.disabled = None);
        hover(cx, &fx, (1390., 1090.));

        // `PX2-N18`: the dialogs' filters fill `--control-fill` itself,
        // translucent over the card they sit on, inside `--control-stroke`;
        // Settings' and the shortcut search's focus is the accent edge,
        // the plugin filter's a 2px `--focus-stroke-outer` outline 2px out.
        for field in [
            Field::SettingsSearch,
            Field::KeybindingsSearch,
            Field::PluginsSearch,
        ] {
            let i = index(field);
            let s = samples(cx, &fx, i);
            assert!(
                is(paint(cx, &fx, s.fill), t.control_fill),
                "{name}: {field:?} fills --control-fill"
            );
            assert!(
                is(paint(cx, &fx, s.top), t.control_stroke),
                "{name}: {field:?} rests in --control-stroke"
            );
            focus(cx, &fx, i);
            if field == Field::PluginsSearch {
                let ring = (s.outside.0 - 1., s.outside.1);
                assert!(
                    is(paint(cx, &fx, ring), t.focus_stroke),
                    "{name}: {field:?} focus outline"
                );
            } else {
                assert!(
                    is(paint(cx, &fx, s.top), t.accent),
                    "{name}: {field:?} focus edge"
                );
            }
        }
        // Leave the focus where the loop found it (the PR field's outline
        // keeps the modal field's edge at rest).
        focus(cx, &fx, pr);
    }
}

/// The colour the field's editor paints its placeholder in, as of the
/// last frame.
fn placeholder_paint(cx: &mut TestAppContext, fx: &Fixture, i: usize) -> Hsla {
    let view = fx.view.clone();
    cx.update(|cx| match &view.read(cx).editors[i] {
        Editor::Line(e) => e.read(cx).placeholder_paint_color(),
        Editor::Area(e) => e.read(cx).placeholder_paint_color(),
    })
}

/// KIT-A-R2: each class's placeholder is the colour its CSS gives:
/// `--text-tertiary` where the class has a `::placeholder` rule
/// (`modal.css:87-89`, `plugin-dialog.css:167-169`, `settings-form.css:40-42`),
/// else WebKit's own `darkGray` (`html.css`), never the kit's muted
/// colour (the theme's secondary text). In a light and a dark theme.
#[gpui_kit::test]
fn each_fields_placeholder_takes_its_css_colour(cx: &mut TestAppContext) {
    let fx = open(cx);
    for t in [LIGHT, DARK] {
        let name = if t.dark { "dark" } else { "light" };
        use_theme(cx, &fx, t, 100.);
        for (i, (field, rows)) in FIELDS.iter().enumerate() {
            let want = match field {
                Field::Modal
                | Field::PluginPrompt
                | Field::Settings
                | Field::SettingsSearch
                | Field::KeybindingsSearch => t.text_tertiary,
                _ => explorer_gpui::ui::field::UA_PLACEHOLDER,
            };
            let got = placeholder_paint(cx, &fx, i);
            assert!(
                same(got, hsla(want)),
                "{name}: {field:?} x{rows}: {got:?}, CSS {want:?}"
            );
            assert!(
                !same(got, hsla(t.text_secondary)),
                "{name}: {field:?}: not the kit's muted colour"
            );
        }
    }
}

/// The one-line fields whose height is their padding, line and edges, as
/// (padding top + bottom, type size or `None` for the page's 13px at its
/// 1.5 line): WebKit lays the `normal` line's ascent and descent each in
/// whole device pixels and
/// floors each 1px edge to the device grid (at least one pixel).
const LINE_BOXES: &[(Field, f32, Option<f32>)] = &[
    (Field::GraphPrompt, 12., Some(14.)),
    (Field::PluginPrompt, 20., Some(14.)),
    (Field::PluginSetting, 12., None),
    (Field::BranchFilter, 8., Some(14.)),
    (Field::Report, 18., None),
    (Field::TabRename, 4., Some(12.)),
    (Field::SettingsSearch, 10., Some(13.)),
    (Field::KeybindingsSearch, 16., Some(13.)),
    (Field::PluginsSearch, 12., None),
];

/// Batch FRAC review: each one-line field is WebKit's height to within
/// half a pixel at every zoom the shell offers, not only 100% and 150%.
#[gpui_kit::test]
fn one_line_fields_are_webkits_height_at_fractional_zooms(cx: &mut TestAppContext) {
    let fx = open(cx);
    set(cx, &fx, |v| v.width = 360.);
    for zoom in [90f32, 100., 110., 125., 133., 140., 175.] {
        use_theme(cx, &fx, LIGHT, zoom);
        let z = zoom / 100.;
        let edge = z.floor().max(1.);
        for &(field, pad, normal) in LINE_BOXES {
            // Inter's ascent (0.96875 em) and descent (0.2421875) round
            // apart (headless WebKit, PIX-3(k): 12px at 125% is 15 + 4).
            let line = match normal {
                Some(size) => (size * z * 0.96875).round() + (size * z * 0.2421875).round(),
                None => 13. * 1.5 * z,
            };
            let want = pad * z + line + 2. * edge;
            let i = FIELDS
                .iter()
                .position(|(f, rows)| *f == field && *rows == 1)
                .unwrap();
            let h = Rect::of(bounds(cx, &fx, id(i))).height();
            assert!(
                (h - want).abs() <= 0.5,
                "{zoom}%: {field:?} is {h} tall, WebKit {want}"
            );
        }
    }
}
