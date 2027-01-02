//! Applies the layout theme (`domain::layout`) to GPUI: the resolved
//! [`LayoutTokens`] for the window's settings and theme, the conversions
//! from CSS boxes to GPUI styles, and the two rasters GPUI cannot draw as
//! quads (the window body's gradients and the island tab seam).
//!
//! Every view reads the same tokens through [`tokens`]; nothing branches on
//! a layout's id. A layout changes what the tokens say, and a new layout is a
//! stylesheet, not code (README § Layouts).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::base::{HandleEdge, ResizeHandleContext, ResizeHandleRenderer, ResizeHandleState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::backdrop;
use crate::domain::file_icons::pixel::Picture;
use crate::domain::island_seam::{self, Seam};
use crate::domain::layout::{
    over_any, BackdropInputs, Background, Bevel, Context as LayoutContext, Frame, LayoutTokens,
    Panel, ResizeHandle, Shadow, ThemeVars,
};
use crate::domain::theme::Rgba;
use crate::ui::app_state::AppState;
use crate::ui::bevel;
use crate::ui::pane_grip::PaneGrip;
use crate::ui::theme::{hsla, ActiveTheme, Tokens};

/// What the tokens were resolved for.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    layout: String,
    theme: String,
    premium: bool,
    dim_unfocused: bool,
    context: LayoutContext,
    backdrop: BackdropInputs,
    layouts: u64,
    themes: u64,
}

/// The tokens last resolved, and the layout the picker previews.
#[derive(Default)]
pub struct ActiveLayout {
    cached: RefCell<Option<(Key, Rc<LayoutTokens>)>>,
    /// Per-window native material fixed at window creation (`translucency`
    /// toggles apply only to new windows, #1757).
    window_materials:
        RefCell<std::collections::HashMap<u64, Option<explorer_platform::translucency::Material>>>,
    /// Switch Layout…'s live preview (Escape restores the setting).
    pub preview: Option<String>,
}

impl Global for ActiveLayout {}

/// Records the native material `window_id` was built with.
pub fn set_window_material(
    window_id: u64,
    material: Option<explorer_platform::translucency::Material>,
    cx: &mut App,
) {
    cx.default_global::<ActiveLayout>()
        .window_materials
        .borrow_mut()
        .insert(window_id, material);
}

/// The native material `window` was built with (captured at creation so
/// toggling `translucency` only takes effect on new windows).
pub fn window_material(
    window: &Window,
    cx: &App,
) -> Option<explorer_platform::translucency::Material> {
    let id = window.window_handle().window_id().as_u64();
    if let Some(active) = cx.try_global::<ActiveLayout>() {
        if let Some(&mat) = active.window_materials.borrow().get(&id) {
            return mat;
        }
    }
    let state = AppState::get(cx);
    state
        .settings
        .translucency
        .then_some(state.platform_material)
        .flatten()
}

/// The layout the window draws now: the picker's preview, else the setting.
pub fn requested(cx: &App) -> String {
    cx.try_global::<ActiveLayout>()
        .and_then(|a| a.preview.clone())
        .unwrap_or_else(|| AppState::get(cx).settings.layout_theme.clone())
}

/// Switch Layout...'s live preview: `Some(id)` draws that layout in
/// every window until `None` restores the setting.
pub fn preview(id: Option<String>, cx: &mut App) {
    cx.default_global::<ActiveLayout>().preview = id;
    cx.refresh_windows();
}

/// The chrome's monospace family: the first installed family of the
/// layout's stack, as WebKit walks a `font-family` list, else the system's
/// (Terminal names none). GPUI's own mono stood in
/// before, so a semibold title drew in Liberation Mono's Bold (PIX-3(l)).
pub fn mono_font(lt: &LayoutTokens, cx: &App) -> SharedString {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let names = NAMES.get_or_init(|| cx.text_system().all_font_names());
    lt.mono_stack
        .iter()
        .find(|f| names.contains(f))
        .map(|f| SharedString::from(f.clone()))
        .unwrap_or_else(|| crate::ui::theme::mono_font(cx))
}

/// The family all the window's text takes where the layout sets it in
/// monospace (Terminal), read from the tokens last resolved: every window
/// draws the same layout.
pub fn text_font(cx: &App) -> Option<SharedString> {
    let cached = cx.try_global::<ActiveLayout>()?.cached.borrow();
    let (_, lt) = cached.as_ref()?;
    lt.text_mono.then(|| mono_font(lt, cx))
}

/// The layout's 3D edges, read from the tokens last resolved as
/// [`text_font`] is.
pub fn bevel(cx: &App) -> Option<Bevel> {
    let cached = cx.try_global::<ActiveLayout>()?.cached.borrow();
    cached.as_ref()?.1.frame?.bevel
}

/// Whether single-tab window controls sit in a pane notch rather than holding
/// the title row open (`LayoutTokens::placement.single_tab_controls`).
pub fn single_tab_controls_in_notch(cx: &App) -> bool {
    let Some(active) = cx.try_global::<ActiveLayout>() else {
        return false;
    };
    let cached = active.cached.borrow();
    cached.as_ref().is_some_and(|(_, lt)| {
        lt.placement.single_tab_controls
            == crate::domain::layout::SingleTabControlsPlace::TopRightNotch
    })
}

/// The resolved tokens for `window`.
pub fn tokens(window: &Window, cx: &App) -> Rc<LayoutTokens> {
    let state = AppState::get(cx);
    let settings = &state.settings;
    let theme_id = cx
        .try_global::<ActiveTheme>()
        .map(|t| t.id.clone())
        .unwrap_or_else(|| settings.theme.clone());
    let key = Key {
        layout: requested(cx),
        theme: theme_id.clone(),
        premium: settings.premium_theme,
        dim_unfocused: settings.dim_unfocused_panes,
        context: LayoutContext {
            compact: settings.compact,
            dppx: window.scale_factor(),
            status_bar: settings.show_status_bar,
            material: window_material(window, cx),
            translucency_opacity: settings.translucency_opacity,
            reduced_transparency: state.reduced_transparency,
        },
        backdrop: BackdropInputs {
            // Settled to hundredths of a percent.
            bg_opacity: (settings.background_opacity * 100.0).round() as f32 / 10_000.0,
            wallpaper: !settings.background_image.trim().is_empty(),
            motion: !cx.reduce_motion(),
        },
        layouts: state.layouts_revision,
        themes: state.themes_revision,
    };
    if let Some(active) = cx.try_global::<ActiveLayout>() {
        if let Some((k, t)) = active.cached.borrow().as_ref() {
            if *k == key {
                return t.clone();
            }
        }
    }
    let def = state
        .themes
        .resolve(&theme_id, crate::ui::theme::system_dark(window));
    let lookup = |n: &str| state.themes.lookup_for(def, n, settings.premium_theme);
    let vars = ThemeVars {
        id: &def.id,
        dark: def.dark,
        premium: settings.premium_theme,
        lookup: &lookup,
    };
    let mut resolved = LayoutTokens::resolve(
        &state.layouts,
        &key.layout,
        &vars,
        key.context,
        key.backdrop,
    );
    if !key.dim_unfocused {
        resolved.split_pane.opacity = 1.;
        resolved.split_hover.opacity = 1.;
    }
    let resolved = Rc::new(resolved);
    if let Some(active) = cx.try_global::<ActiveLayout>() {
        *active.cached.borrow_mut() = Some((key, resolved.clone()));
    }
    resolved
}

/// A CSS length (design pixels) at the zoom, unrounded: the WebView scales
/// borders and shadows with CSS `zoom` and antialiases fractions.
pub fn len(tk: &Tokens, v: f32) -> Pixels {
    px(v * tk.scale)
}

/// GPUI's box shadows from CSS ones. CSS blurs with a Gaussian of sigma
/// `blur / 2`; GPUI's `blur_radius` is that sigma (its shader takes it as
/// sigma and its bounds dilate by three of them).
pub fn shadows(tk: &Tokens, list: &[Shadow]) -> Vec<BoxShadow> {
    list.iter()
        .map(|s| BoxShadow {
            color: hsla(s.color),
            offset: point(len(tk, s.x), len(tk, s.y)),
            blur_radius: len(tk, s.blur / 2.0),
            spread_radius: len(tk, s.spread),
            inset: s.inset,
        })
        .collect()
}

/// Styles `el` as `panel`'s box: fill, corners, border and shadows. The
/// fill is composited over `under` (the window body's colour), as the
/// browser paints a translucent panel over it.
///
/// CSS draws inset shadows inside the padding box; GPUI draws an element's
/// inside its border box, where a bordered panel's border then covers them
/// (the islands' bottom contact line). So a bordered panel's inset shadows
/// go on its first child, a layer filling the padding box, which paints
/// before the panel's content as CSS paints them before its children.
pub fn panel<E: Styled + ParentElement>(el: E, p: &Panel, under: Rgba, tk: &Tokens) -> E {
    let Painted {
        fill,
        radius,
        border,
        shadows: mut own,
        insets: mut inset,
    } = painted(p, under, tk);
    let mut el = el.bg(hsla(fill)).rounded(radius);
    if let Some((width, color)) = border {
        el = el.border(width).border_color(hsla(color));
    }
    let border = border.map_or(px(0.0), |(width, _)| width);
    if border <= px(0.0) {
        own.append(&mut inset);
    }
    if !own.is_empty() {
        el = el.shadow(own);
    }
    if !inset.is_empty() {
        el = el.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom_0()
                .rounded((radius - border).max(px(0.0)))
                .shadow(inset),
        );
    }
    el
}

/// What a [`Panel`] paints at the zoom, over the window body.
#[derive(Debug, Clone)]
pub struct Painted {
    pub fill: Rgba,
    pub radius: Pixels,
    pub border: Option<(Pixels, Rgba)>,
    pub shadows: Vec<BoxShadow>,
    pub insets: Vec<BoxShadow>,
}

pub fn painted(p: &Panel, under: Rgba, tk: &Tokens) -> Painted {
    // Over an opaque window body, composite `p.fill` over `under`; over a
    // translucent native-material body (`under.3 < 255`), paint `p.fill` with
    // its own alpha so the window material shows through. A clear panel shows
    // the body itself, which may be a gradient.
    let fill = if under.3 < 255 || p.fill.3 == 0 {
        p.fill
    } else {
        over_any(p.fill, under)
    };
    let (inset, outer): (Vec<Shadow>, Vec<Shadow>) =
        p.shadows.iter().cloned().partition(|s| s.inset);
    let border = p.border.map(|b| (len(tk, b.width), b.color));
    Painted {
        fill,
        radius: len(tk, p.radius),
        border,
        shadows: shadows(tk, &outer),
        insets: shadows(tk, &inset),
    }
}

/// How far a frame's title reaches above its top edge, and a foot below its
/// bottom one (design pixels).
pub const FRAME_REACH: f32 = 8.0;

/// How far the content keeps from a frame's top and bottom edges, clear of
/// the half of the text that hangs inside them (design pixels).
pub const FRAME_INSET: f32 = 5.0;

/// What sits in a frame's edges: the panel's `title` in the top one and a
/// `foot` in the bottom one. A frame without a bottom reach (`flush`) ends at
/// its own bottom edge, as the panel under it brings its own top reach. An
/// empty title is not drawn (#2402).
#[derive(Default)]
pub struct FrameText {
    pub title: SharedString,
    pub foot: Option<SharedString>,
    pub active: bool,
    pub flush: bool,
    /// The picture beside the title, in a bevelled frame's title bar.
    pub icon: Option<Picture>,
    /// What the title moves, dragged.
    pub grip: Option<PaneGrip>,
}

/// What `f` adds to the size of a panel's content, across and down (design
/// pixels, but for the hairlines).
pub fn frame_extra(f: &Frame, tk: &Tokens) -> (Pixels, Pixels) {
    match f.bevel {
        Some(_) => bevel::frame_extra(tk),
        None => (px(2.), px(2.) + tk.px(FRAME_REACH + FRAME_INSET) * 2.),
    }
}

/// How far a frame's line stands inside its box's top and bottom.
pub fn frame_reach(f: &Frame) -> f32 {
    f.bevel.map_or(FRAME_REACH, |_| 0.0)
}

/// `el` inside the layout's frame ([`Frame`]). The edges are lines broken
/// round their text, not a border with a patch over it, so whatever is behind
/// the window shows through the titles too. The reach is part of the box, so
/// a parent that clips its children cannot cut a title.
pub fn framed(el: impl IntoElement, f: &Frame, text: FrameText, tk: &Tokens, cx: &App) -> Div {
    if let Some(b) = &f.bevel {
        return bevel::window(bevel::well(el, b, tk), text, b, tk);
    }
    let line = hsla(if text.active { f.active } else { f.line });
    let ink = hsla(if text.active { f.active } else { f.title });
    let reach = tk.px(FRAME_REACH);
    let below = if text.flush { px(0.) } else { reach };
    let rule = || div().h(px(1.)).bg(line);
    let label = |s: SharedString| {
        div()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .px(tk.px(6.))
            .text_size(tk.text_px(12.))
            .line_height(reach * 2.)
            .text_color(ink)
            .when(text.active, |d| d.font_weight(FontWeight::SEMIBOLD))
            .child(s.clone().test_text(s))
    };
    let edge = || div().absolute().left_0().right_0().h(reach * 2.).flex();
    let side = || div().absolute().top(reach).bottom(below).w(px(1.)).bg(line);
    let stub = || rule().flex_none().w(tk.px(8.)).mt(reach);
    let run = || rule().flex_1().mt(reach);
    div()
        .relative()
        .flex()
        .flex_col()
        .min_w_0()
        .min_h_0()
        .pt(reach)
        .pb(below)
        .when_some(text_font(cx), |d, f| d.font_family(f))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .p(px(1.))
                // A bar of one line (`flush`) centres its content clear of
                // the title.
                .when(!text.flush, |d| {
                    let inset = px(1.) + tk.px(FRAME_INSET);
                    d.pt(inset).pb(inset)
                })
                .child(el),
        )
        .child(side().left_0())
        .child(side().right_0())
        .child(
            edge()
                .top_0()
                .when(!text.title.is_empty(), |d| {
                    let title = label(text.title);
                    d.child(stub()).child(match text.grip {
                        Some(grip) => grip.title(title.id("frame-title")).into_any_element(),
                        None => title.into_any_element(),
                    })
                })
                .child(run()),
        )
        // The bottom edge's line is its box's lowest pixel inside the frame.
        .child(match text.foot {
            Some(foot) if !text.flush => edge()
                .bottom(px(1.))
                .child(run())
                .child(label(foot))
                .child(stub()),
            _ => rule().absolute().left_0().right_0().bottom(below),
        })
}

/// A mark on a resize handle's 1px line (the handle's content box):
/// `girth` across the line, centred on it, running its whole length, or a
/// capsule `len` long, centred too (design pixels). `None` where it is
/// transparent.
fn handle_mark(axis: Axis, scale: f32, colour: Rgba, girth: f32, len: Option<f32>) -> Option<Div> {
    let girth = px(girth * scale);
    let offset = (px(1.0) - girth) / 2.0;
    let along: Length = len.map_or(relative(1.).into(), |l| px(l * scale).into());
    let outer = div().absolute().flex().items_center().justify_center();
    let inner = div()
        .flex_none()
        .bg(hsla(colour))
        .when(len.is_some(), |d| d.rounded_full());
    (colour.3 > 0).then(|| match axis {
        // The line runs vertically: the handle resizes along x.
        Axis::Horizontal => outer
            .top_0()
            .bottom_0()
            .left(offset)
            .w(girth)
            .child(inner.w_full().h(along)),
        Axis::Vertical => outer
            .left_0()
            .right_0()
            .top(offset)
            .h(girth)
            .child(inner.h_full().w(along)),
    })
}

/// What a split divider paints (`LayoutTokens::split_divider`), in place of
/// the kit's hairline: the layout's line, if it keeps one (a 1px rule that
/// turns into a wider accent bar while hovered or dragged), and its grip.
/// The handle's content box is a 1px line centred in the gutter between
/// the panes; the marks are centred on it.
///
/// `bulges`: the sides (first, second) a cutout frame may bulge into round the
/// grip (`ui::cutout::grip_bulge`).
pub fn split_handle(lt: &LayoutTokens, bulges: [bool; 2], tk: &Tokens) -> ResizeHandleRenderer {
    let d = lt.split_divider.clone();
    let (cutout, gutter) = (lt.cutout, lt.pane_divider);
    let scale = tk.scale;
    Rc::new(move |handle: &ResizeHandleContext, _, _| {
        let hot = handle.state() != ResizeHandleState::Idle;
        let held = handle.state().is_active();
        let mark = |colour, girth, len| handle_mark(handle.axis(), scale, colour, girth, len);
        let line = d.line.and_then(|rest| {
            let (colour, width) = if hot {
                (d.hot, d.active_width)
            } else {
                (rest, d.rest_width)
            };
            mark(colour, width, None)
        });
        let grip = d.grip.as_ref().and_then(|g| {
            let (colour, len) = match (held, hot) {
                (true, _) => (g.dragging, g.drag_len),
                (_, true) => (g.hot, g.len),
                _ => (g.rest, g.len),
            };
            if g.dots {
                if colour.3 == 0 {
                    return None;
                }
                let dot = px(4.0 * scale);
                let gap = px(5.0 * scale);
                let row = handle.axis() == Axis::Vertical;
                return Some(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .when(row, |d| d.flex_row())
                        .when(!row, |d| d.flex_col())
                        .items_center()
                        .justify_center()
                        .gap(gap)
                        .children((0..4).map(|_| div().size(dot).rounded_full().bg(hsla(colour))))
                        .into_any_element(),
                );
            }
            mark(colour, g.girth, Some(len)).map(|d| d.into_any_element())
        });
        let el = div().flex_none().relative().size_full();
        let bulge = cutout.and_then(|c| {
            let across = handle.axis() == Axis::Vertical;
            crate::ui::cutout::grip_bulge(c, gutter, bulges, across, scale)
        });
        let line = line.map(|d| d.into_any_element());
        let marks = [line, bulge, grip].into_iter().flatten();
        Some(el.children(marks).into_any_element())
    })
}

/// `--resize-hover-delay`: a resize handle's bar waits this long under the
/// pointer (or the keyboard's focus) before it grows (`ResizeHandle.svelte`).
const RESIZE_HOVER_DELAY: std::time::Duration = std::time::Duration::from_millis(250);

/// A light that comes on after [`RESIZE_HOVER_DELAY`] and goes out at once:
/// the one implementation behind every resize handle's hover (and the
/// sidebar's keyboard focus). It lives in a field of its owning view, which
/// names it to [`Self::set`] so the timer can find it again.
#[derive(Default)]
pub struct DelayedHover {
    lit: bool,
    pending: Option<Task<()>>,
}

impl DelayedHover {
    pub fn lit(&self) -> bool {
        self.lit
    }

    /// Starts the delay (`on`), or puts the light out at once, dropping a
    /// pending delay.
    pub fn set<V: 'static>(
        &mut self,
        on: bool,
        slot: fn(&mut V) -> &mut Self,
        cx: &mut Context<V>,
    ) {
        let executor = cx.background_executor().clone();
        self.lit = false;
        self.pending = on.then(|| {
            cx.spawn(async move |this, cx| {
                executor.timer(RESIZE_HOVER_DELAY).await;
                let _ = this.update(cx, |this, cx| {
                    slot(this).lit = true;
                    cx.notify();
                });
            })
        });
        cx.notify();
    }
}

/// `--resize-hit`: a resize handle's strip, across.
pub const RESIZE_HIT: f32 = 10.0;

/// What a docked panel's edge handle paints (the preview's and the
/// terminal's, `LayoutTokens::resize`), in place of the kit's hairline: the
/// layout's line in its rest, hot and dragging colours, or, where the
/// layout draws a grip instead (Floating Islands), the grip on the line
/// while hot, so nothing crosses an island's rounded corners at rest. The
/// sidebar's handle reaches into the gutter (`ui::sidebar::resize`); these
/// stay inside their panel, which clips them.
///
/// `hover_lit`: the pointer has been on the handle for
/// [`RESIZE_HOVER_DELAY`].
///
/// `ringed`: the keyboard focused the handle (`:focus-visible`), which makes
/// it hot and draws `.resize-handle:focus-visible`'s ring (a 2px
/// `--focus-stroke-outer` outline at offset -2px) on the part of its
/// `--resize-hit` strip inside the panel, the rest reaching `outward` past
/// the panel's clip (NV2-PR1-1).
pub fn edge_handle(
    r: &ResizeHandle,
    tk: &Tokens,
    ringed: bool,
    hover_lit: bool,
) -> ResizeHandleRenderer {
    let r = r.clone();
    let scale = tk.scale;
    let ring_colour = tk.c(|t| t.focus_stroke);
    Rc::new(move |handle: &ResizeHandleContext, _, _| {
        let held = handle.state().is_active();
        // The bar grows once the pointer has rested on the handle for the
        // delay ([`DelayedHover`]), at once for a press or the keyboard.
        let hot = ringed || held || hover_lit;
        let across = handle.axis() == Axis::Horizontal;
        let colour = match (held, hot) {
            (true, _) => r.dragging,
            (_, true) => r.hot,
            _ => r.rest,
        };
        let (girth, len) = match &r.grip {
            Some(g) => (g.girth, Some(if held { g.drag_len } else { g.len })),
            None => (if hot { r.active_width } else { r.rest_width }, None),
        };
        let mark = handle_mark(handle.axis(), scale, colour, girth, len);
        let mut el = div().flex_none().relative().size_full().children(mark);
        if ringed {
            // The renderer's box is the edge's outermost pixel; the strip
            // runs from there into the panel.
            let depth = px((RESIZE_HIT - r.outward) * scale);
            let ring = div()
                .id("resize-focus-ring")
                .test_support()
                .absolute()
                .border(px(2. * scale))
                .border_color(ring_colour);
            let trailing = handle.edge() == Some(HandleEdge::Trailing);
            el = el.child(match (across, trailing) {
                (true, false) => ring.top_0().bottom_0().left_0().w(depth),
                (true, true) => ring.top_0().bottom_0().right_0().w(depth),
                (false, false) => ring.left_0().right_0().top_0().h(depth),
                (false, true) => ring.left_0().right_0().bottom_0().h(depth),
            });
        }
        Some(el.into_any_element())
    })
}

/// The window body's colour at `(x, y)` of a `w` x `h` window (CSS
/// pixels): its gradients over its base colour, as the raster paints it.
/// For marks that must match the body under them (the tab titles' fades).
pub fn body_at(t: &LayoutTokens, x: f32, y: f32, w: f32, h: f32) -> Rgba {
    crate::domain::backdrop::color_at(&t.app, x, y, w, h)
}

/// One window's current raster in one slot: (window id, slot, key, image).
type Raster = (u64, &'static str, RasterKey, Arc<RenderImage>);

thread_local! {
    /// Each window's current rasters, so a replaced image leaves the atlas.
    static RASTERS: RefCell<Vec<Raster>> = const { RefCell::new(Vec::new()) };
}

#[derive(Debug, Clone, PartialEq)]
enum RasterKey {
    Body(Background, u32, u32),
    /// The seam and its scale in thousandths.
    Seam(Seam, u32),
    SeamLeft(island_seam::LeftKey),
}

fn render_image(width: u32, height: u32, rgba: Vec<u8>) -> Option<Arc<RenderImage>> {
    let mut bgra = rgba;
    for p in bgra.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    let buffer = image::ImageBuffer::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

/// The window's raster for `slot`, built only when `key` is not among the
/// `keep` it used last (one, but for a raster whose key comes back: the
/// seam's left piece across layouts and zooms). An older one leaves the
/// atlas.
fn raster(
    window: &mut Window,
    slot: &'static str,
    key: RasterKey,
    keep: usize,
    build: impl FnOnce() -> Option<(u32, u32, Vec<u8>)>,
) -> Option<Arc<RenderImage>> {
    let id = window.window_handle().window_id().as_u64();
    let cached = RASTERS.with_borrow_mut(|r| {
        let hit = r
            .iter()
            .position(|(w, s, k, _)| (*w, *s) == (id, slot) && *k == key)?;
        // Most recently used last.
        r[hit..].rotate_left(1);
        r.last().map(|(.., image)| image.clone())
    });
    if cached.is_some() {
        return cached;
    }
    let (w, h, rgba) = build()?;
    let image = render_image(w, h, rgba)?;
    let evicted = RASTERS.with_borrow_mut(|r| {
        r.push((id, slot, key, image.clone()));
        let mut kept = (0..r.len()).filter(|&i| (r[i].0, r[i].1) == (id, slot));
        let oldest = kept.next()?;
        (kept.count() >= keep).then(|| r.remove(oldest).3)
    });
    if let Some(old) = evicted {
        let _ = window.drop_image(old);
    }
    Some(image)
}

/// Forgets a closed window's rasters and material.
pub fn forget_window(id: u64, cx: &mut App) {
    RASTERS.with(|r| r.borrow_mut().retain(|(w, ..)| *w != id));
    crate::ui::cutout::forget_window(id);
    if let Some(active) = cx.try_global::<ActiveLayout>() {
        active.window_materials.borrow_mut().remove(&id);
    }
}

/// The window body (`[data-region="app"]`): a flat colour is the root's
/// background; gradient layers paint from a raster (they are smooth, and
/// the sampler filters linearly): one square stretched over the window
/// when the layers scale with it (`backdrop::scale_free`), else one at half
/// the device resolution per window size, coarser past
/// `backdrop::BODY_TEXELS`.
///
/// Over a backdrop (a wallpaper or animation, painted on the window's base
/// colour) the body is its own translucent layer, flat ones included.
///
/// GPUI clips to rectangles, so the layer rounds itself to `radii`, the
/// client-side frame's corners (zero when tiled or server-decorated).
pub fn body(t: &LayoutTokens, radii: Corners<Pixels>) -> Option<AnyElement> {
    if t.app.is_flat() {
        return t.backdrop.shown().then(|| {
            div()
                .absolute()
                .inset_0()
                .rounded_tl(radii.top_left)
                .rounded_tr(radii.top_right)
                .rounded_bl(radii.bottom_left)
                .rounded_br(radii.bottom_right)
                .bg(hsla(t.app.color))
                .into_any_element()
        });
    }
    let bg = t.app.clone();
    Some(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let scale = window.scale_factor();
                let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                // A body that is one picture at every size rasters once
                // and stretches; another rasters again at each size, within
                // a texel budget.
                let image = if backdrop::scale_free(&bg) {
                    let key = RasterKey::Body(bg.clone(), 0, 0);
                    raster(window, "body", key, 1, || {
                        Some(backdrop::rasterize_scale_free(&bg))
                    })
                } else {
                    let key = RasterKey::Body(bg.clone(), w.round() as u32, h.round() as u32);
                    raster(window, "body", key, 1, || {
                        Some(backdrop::rasterize(
                            &bg,
                            w,
                            h,
                            scale,
                            backdrop::body_step(w, h, scale),
                        ))
                    })
                };
                if let Some(image) = image {
                    let _ = window.paint_image(bounds, bounds, radii, image, 0, false);
                }
            },
        )
        .absolute()
        .inset_0()
        .into_any_element(),
    )
}

/// The island tab seam: strip shade, pockets, the tab's shadows and the
/// outline. `build` makes the [`Seam`] at paint time from the layer's
/// bounds (the title row's width, from its top) and the window, in CSS
/// pixels: the tabs' bounds it needs are recorded in this frame's prepaint,
/// which runs before any paint. `height` is the layer's box (the bar plus
/// the pockets below it).
pub fn seam(
    zoom: f32,
    height: Pixels,
    build: impl Fn(Bounds<Pixels>, &Window) -> Option<Seam> + 'static,
) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let Some(seam) = build(bounds, window) else {
                return;
            };
            let device = window.scale_factor();
            let scale = zoom * device;
            // A 1px border on the device grid, as the WebView's marks
            // paint it.
            let stroke = island_seam::painted_stroke(scale);
            let full = (seam.width * scale).ceil().max(0.0) as usize;
            let device_px = |x: usize| px(x as f32 / device);
            let paint = |window: &mut Window, image: Option<Arc<RenderImage>>, x: usize| {
                let Some(image) = image else { return };
                let size = image.size(0);
                let image_bounds = Bounds::new(
                    point(bounds.origin.x + device_px(x), bounds.origin.y),
                    gpui_kit::size(
                        px(size.width.0 as f32 / device),
                        px(size.height.0 as f32 / device),
                    ),
                );
                let _ = window.paint_image(
                    image_bounds,
                    image_bounds,
                    Corners::default(),
                    image,
                    0,
                    false,
                );
            };
            let pixels = |p: island_seam::Pixels| {
                (p.width > 0 && p.height > 0).then_some((p.width, p.height, p.rgba))
            };
            let full_key = RasterKey::Seam(seam.clone(), (scale * 1000.0).round() as u32);
            // A strip with a plain middle draws in three: the left piece
            // (corner, tab, shadows) keyed without the strip's width, so a
            // resize keeps it; the middle as quads of its one column; the
            // small right corner. Rasterising the whole strip again at
            // every window size cost a debug build seconds a resize (#2022).
            let Some(pieces) = seam.pieces(scale) else {
                let image = raster(window, "seam", full_key, 1, || {
                    pixels(seam.rasterize(scale, stroke))
                });
                paint(window, image, 0);
                return;
            };
            let left_key = RasterKey::SeamLeft(seam.left_key(scale, stroke, pieces.left));
            let left = raster(window, "seam-left", left_key, 4, || {
                pixels(seam.raster_columns(scale, stroke, 0, pieces.left))
            });
            paint(window, left, 0);
            let right = raster(window, "seam-right", full_key, 1, || {
                pixels(seam.raster_columns(scale, stroke, pieces.right, full))
            });
            paint(window, right, pieces.right);
            let column = seam.raster_columns(scale, stroke, pieces.left, pieces.left + 1);
            let (x0, x1) = (device_px(pieces.left), device_px(pieces.right));
            let rows: &[[u8; 4]] = column.rgba.as_chunks::<4>().0;
            let mut y = 0;
            while y < rows.len() {
                let run = rows[y..].iter().take_while(|p| **p == rows[y]).count();
                let p = rows[y];
                if p[3] > 0 {
                    let top = bounds.origin.y + device_px(y);
                    let quad = Bounds::from_corners(
                        point(bounds.origin.x + x0, top),
                        point(bounds.origin.x + x1, top + device_px(run)),
                    );
                    window.paint_quad(fill(quad, hsla(Rgba(p[0], p[1], p[2], p[3]))));
                }
                y += run;
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .right_0()
    .h(height)
    .into_any_element()
}

/// The tab strip's lead before the first tab, `area_left` CSS pixels into
/// the title bar (the traffic-light inset, or 0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StripLead {
    /// The layout's explicit `[data-region="tab-strip"]` `padding-left`
    /// (Terminal: 0px), or the stylesheet's 12px
    /// where the tab does not own the window.
    Fixed(f32),
    /// `tabStripPadding`: past the surface's top-left corner, so the first
    /// tab keeps its whole foot. Crowded tabs take it back down to the
    /// 12px floor (`domain::tab_strip::strip_start`).
    Aligned(f32),
}

impl Default for StripLead {
    fn default() -> Self {
        StripLead::Fixed(island_seam::TAB_STRIP_PADDING)
    }
}

pub fn strip_lead(t: &LayoutTokens, area_left: f32) -> StripLead {
    // A layout's own `padding-left` is injected after `.tab-area.aligned`
    // at equal specificity, so it wins over the aligned start.
    match t.tab.strip_padding_left {
        Some(p) => StripLead::Fixed(p),
        None if t.tab.owns_window => StripLead::Aligned(island_seam::strip_padding(
            t.tab.surface_radius,
            area_left,
            island_seam::TAB_FILLET,
        )),
        None => StripLead::Fixed(island_seam::TAB_STRIP_PADDING),
    }
}

/// Whether the seam uses the raster: every layout where the active tab owns
/// the window (Default, Floating Islands, and user layouts extending them) draws its strip shade, hole, feet and outline as one
/// continuous path (`default.css` / `floating-islands.css`, `tab-seam-marks.ts`).
/// Standalone tabs (Terminal) draw none.
pub fn raster_seam(t: &LayoutTokens) -> bool {
    t.tab.owns_window
}
