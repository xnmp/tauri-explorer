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

use gpui_kit::base::{HandleEdge, ResizeHandleContext, ResizeHandleRenderer, ResizeHandleState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::backdrop;
use crate::domain::island_seam::{self, Seam};
use crate::domain::layout::{
    BackdropInputs, Background, Context as LayoutContext, LayoutTokens, Panel, ResizeHandle,
    Shadow, SplitDivider, ThemeVars,
};
use crate::domain::theme::Rgba;
use crate::ui::app_state::AppState;
use crate::ui::theme::{hsla, ActiveTheme, Tokens};

/// What the tokens were resolved for.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    layout: String,
    theme: String,
    premium: bool,
    compact: bool,
    status_bar: bool,
    material: Option<explorer_platform::translucency::Material>,
    translucency_opacity: u32,
    reduced_transparency: bool,
    layouts: u64,
    themes: u64,
    dppx: u32,
    /// Background Opacity in hundredths of a percent, a wallpaper set, and
    /// motion allowed (`BackdropInputs`).
    bg_opacity: u32,
    wallpaper: bool,
    motion: bool,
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
    if cx.try_global::<ActiveLayout>().is_none() {
        cx.set_global(ActiveLayout::default());
    }
    cx.global::<ActiveLayout>()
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
    if cx.try_global::<ActiveLayout>().is_none() {
        cx.set_global(ActiveLayout::default());
    }
    cx.global_mut::<ActiveLayout>().preview = id;
    cx.refresh_windows();
}

/// The chrome's monospace family: the first installed family of the
/// layout's stack (Hairline Ledger's `--ledger-mono`), as WebKit walks a
/// `font-family` list, else the theme's mono. GPUI's own mono stood in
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

/// The resolved tokens for `window`.
pub fn tokens(window: &Window, cx: &App) -> Rc<LayoutTokens> {
    let state = AppState::get(cx);
    let settings = &state.settings;
    let theme_id = cx
        .try_global::<ActiveTheme>()
        .map(|t| t.id.clone())
        .unwrap_or_else(|| settings.theme.clone());
    let material = window_material(window, cx);
    let key = Key {
        layout: requested(cx),
        theme: theme_id.clone(),
        premium: settings.premium_theme,
        compact: settings.compact,
        status_bar: settings.show_status_bar,
        material,
        translucency_opacity: settings.translucency_opacity,
        reduced_transparency: state.reduced_transparency,
        layouts: state.layouts_revision,
        themes: state.themes_revision,
        dppx: (window.scale_factor() * 100.0).round() as u32,
        bg_opacity: (settings.background_opacity * 100.0).round() as u32,
        wallpaper: !settings.background_image.trim().is_empty(),
        motion: !cx.reduce_motion(),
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
    let resolved = Rc::new(LayoutTokens::resolve(
        &state.layouts,
        &key.layout,
        &vars,
        LayoutContext {
            compact: settings.compact,
            dppx: window.scale_factor(),
            status_bar: settings.show_status_bar,
            material,
            translucency_opacity: settings.translucency_opacity,
            reduced_transparency: state.reduced_transparency,
        },
        BackdropInputs {
            bg_opacity: key.bg_opacity as f32 / 10_000.0,
            wallpaper: key.wallpaper,
            motion: key.motion,
        },
    ));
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
    let radius = len(tk, p.radius);
    // Over an opaque window body, composite `p.fill` over `under`; over a
    // translucent native-material body (`under.3 < 255`), paint `p.fill` with
    // its own alpha so the window material shows through.
    let fill = if under.3 < 255 {
        p.fill
    } else {
        crate::domain::layout::over_any(p.fill, under)
    };
    let mut el = el.bg(hsla(fill)).rounded(radius);
    let (mut inset, outer): (Vec<Shadow>, Vec<Shadow>) =
        p.shadows.iter().cloned().partition(|s| s.inset);
    if let Some(hi) = p.top_highlight {
        inset.push(Shadow {
            inset: true,
            x: 0.0,
            y: 1.0,
            blur: 0.0,
            spread: 0.0,
            color: hi,
        });
    }
    let border = p.border.map(|b| len(tk, b.width)).unwrap_or(px(0.0));
    if let Some(b) = p.border {
        // GPUI blends a border over its quad's own fill. Where a child
        // paints the card inside the border (`Panel::edge_fill`), the
        // WebView's edge lies over the container's fill instead: give the
        // border that composite, opaque, over an opaque body.
        let color = match p.edge_fill {
            Some(edge) if under.3 == 255 => {
                use crate::domain::layout::over_any;
                over_any(b.color, over_any(edge, under))
            }
            _ => b.color,
        };
        el = el.border(border).border_color(hsla(color));
    }
    let own = if border > px(0.0) {
        outer
    } else {
        let mut all = outer;
        all.extend(inset.iter().cloned());
        all
    };
    if !own.is_empty() {
        el = el.shadow(shadows(tk, &own));
    }
    if border > px(0.0) && !inset.is_empty() {
        el = el.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom_0()
                .rounded((radius - border).max(px(0.0)))
                .shadow(shadows(tk, &inset)),
        );
    }
    el
}

/// A mark on a resize handle's 1px line (the handle's content box):
/// `girth` across the line, centred on it, running its whole length or
/// `len` of it, centred too. `across`: the line runs vertically (the
/// handle resizes along x).
fn handle_mark(across: bool, girth: Pixels, len: Option<Pixels>, colour: Rgba, round: bool) -> Div {
    let line_box = px(1.0);
    let outer = div().absolute().flex().items_center().justify_center();
    let outer = if across {
        outer
            .top_0()
            .bottom_0()
            .left((line_box - girth) / 2.0)
            .w(girth)
            .flex_col()
    } else {
        outer
            .left_0()
            .right_0()
            .top((line_box - girth) / 2.0)
            .h(girth)
    };
    let inner = div()
        .flex_none()
        .bg(hsla(colour))
        .when(round, |d| d.rounded_full());
    let inner = match (across, len) {
        (true, Some(l)) => inner.w_full().h(l),
        (true, None) => inner.w_full().h_full(),
        (false, Some(l)) => inner.h_full().w(l),
        (false, None) => inner.h_full().w_full(),
    };
    outer.child(inner)
}

/// What a split divider paints (`LayoutTokens::split_divider`), in place of
/// the kit's hairline: the layout's line, if it keeps one (a 1px rule that
/// turns into a wider accent bar while hovered or dragged), and its grip.
/// The handle's content box is a 1px line centred in the gutter between
/// the panes; the marks are centred on it.
pub fn split_handle(d: &SplitDivider, tk: &Tokens) -> ResizeHandleRenderer {
    let d = d.clone();
    let scale = tk.scale;
    Rc::new(move |handle: &ResizeHandleContext, _, _| {
        let state = handle.state();
        let hot = state != ResizeHandleState::Idle;
        let held = state.is_active();
        let across = handle.axis() == Axis::Horizontal;
        let mut el = div().flex_none().relative().size_full();
        if let Some(rest) = d.line {
            let (colour, width) = if hot {
                (d.hot, d.active_width)
            } else {
                (rest, d.rest_width)
            };
            el = el.child(handle_mark(across, px(width * scale), None, colour, false));
        }
        if let Some(g) = &d.grip {
            let colour = if held {
                g.dragging
            } else if hot {
                g.hot
            } else {
                g.rest
            };
            if colour.3 > 0 {
                let len = if held { g.drag_len } else { g.len };
                el = el.child(handle_mark(
                    across,
                    px(g.girth * scale),
                    Some(px(len * scale)),
                    colour,
                    true,
                ));
            }
        }
        Some(el.into_any_element())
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
        let state = handle.state();
        let held = state.is_active();
        // The bar grows once the pointer has rested on the handle for the
        // delay ([`DelayedHover`]), at once for a press or the keyboard.
        let hot = ringed || held || hover_lit;
        let across = handle.axis() == Axis::Horizontal;
        let colour = if held {
            r.dragging
        } else if hot {
            r.hot
        } else {
            r.rest
        };
        let mut el = div().flex_none().relative().size_full();
        if colour.3 > 0 {
            el = el.child(match &r.grip {
                Some(g) => handle_mark(
                    across,
                    px(g.girth * scale),
                    Some(px(if held { g.drag_len } else { g.len } * scale)),
                    colour,
                    true,
                ),
                None => handle_mark(
                    across,
                    px(if hot { r.active_width } else { r.rest_width } * scale),
                    None,
                    colour,
                    false,
                ),
            });
        }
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
    Seam(SeamKey),
    SeamLeft(island_seam::LeftKey),
}

#[derive(Debug, Clone, PartialEq)]
struct SeamKey {
    seam: Seam,
    scale: u32,
}

fn render_image(width: u32, height: u32, rgba: Vec<u8>) -> Option<Arc<RenderImage>> {
    let mut bgra = rgba;
    for p in bgra.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    let buffer = image::ImageBuffer::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

/// The window's raster for `slot`, rebuilt (and the old one dropped from
/// the atlas) only when `key` changes.
fn raster(
    window: &mut Window,
    slot: &'static str,
    key: RasterKey,
    build: impl FnOnce() -> Option<(u32, u32, Vec<u8>)>,
) -> Option<Arc<RenderImage>> {
    raster_kept(window, slot, key, 1, build)
}

/// [`raster`] keeping the `keep` most recently used keys for `slot`, for a
/// raster whose key comes back (the seam's left piece across layouts and
/// zooms).
fn raster_kept(
    window: &mut Window,
    slot: &'static str,
    key: RasterKey,
    keep: usize,
    build: impl FnOnce() -> Option<(u32, u32, Vec<u8>)>,
) -> Option<Arc<RenderImage>> {
    let id = window.window_handle().window_id().as_u64();
    let cached = RASTERS.with(|r| {
        let mut r = r.borrow_mut();
        let i = r
            .iter()
            .position(|(w, s, k, _)| *w == id && *s == slot && *k == key)?;
        // Most recently used last.
        let hit = r.remove(i);
        let image = hit.3.clone();
        r.push(hit);
        Some(image)
    });
    if cached.is_some() {
        return cached;
    }
    let (w, h, rgba) = build()?;
    let image = render_image(w, h, rgba)?;
    let evicted = RASTERS.with(|r| {
        let mut r = r.borrow_mut();
        r.push((id, slot, key, image.clone()));
        let mut evicted = Vec::new();
        while r.iter().filter(|(w, s, ..)| *w == id && *s == slot).count() > keep.max(1) {
            let oldest = r
                .iter()
                .position(|(w, s, ..)| *w == id && *s == slot)
                .expect("counted above");
            evicted.push(r.remove(oldest).3);
        }
        evicted
    });
    for old in evicted {
        let _ = window.drop_image(old);
    }
    Some(image)
}

/// Forgets a closed window's rasters and material.
pub fn forget_window(id: u64, cx: &mut App) {
    RASTERS.with(|r| r.borrow_mut().retain(|(w, ..)| *w != id));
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
                    raster(window, "body", key, || {
                        Some(backdrop::rasterize_scale_free(&bg))
                    })
                } else {
                    let key = RasterKey::Body(bg.clone(), w.round() as u32, h.round() as u32);
                    raster(window, "body", key, || {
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
            let full_key = RasterKey::Seam(SeamKey {
                seam: seam.clone(),
                scale: (scale * 1000.0).round() as u32,
            });
            // A strip with a plain middle draws in three: the left piece
            // (corner, tab, shadows) keyed without the strip's width, so a
            // resize keeps it; the middle as quads of its one column; the
            // small right corner. Rasterising the whole strip again at
            // every window size cost a debug build seconds a resize (#2022).
            let Some(pieces) = seam.pieces(scale) else {
                let image = raster(window, "seam", full_key, || {
                    pixels(seam.rasterize(scale, stroke))
                });
                paint(window, image, 0);
                return;
            };
            let left_key = RasterKey::SeamLeft(seam.left_key(scale, stroke, pieces.left));
            let left = raster_kept(window, "seam-left", left_key, 4, || {
                pixels(seam.raster_columns(scale, stroke, 0, pieces.left))
            });
            paint(window, left, 0);
            let right = raster(window, "seam-right", full_key, || {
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
    /// (Soft Cards: 6px, Hairline Ledger: 0px), or the stylesheet's 12px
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
/// the window (Default, Floating Islands, Hairline Ledger, and user layouts
/// extending them) draws its strip shade, hole, feet and outline as one
/// continuous path (`default.css` / `floating-islands.css`, `tab-seam-marks.ts`).
/// Standalone card tabs (Soft Cards) draw none.
pub fn raster_seam(t: &LayoutTokens) -> bool {
    t.tab.owns_window
}
