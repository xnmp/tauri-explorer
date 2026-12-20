//! The image an entry drag carries under the pointer (USER-3,
//! `createDragGhost` in `use-pointer-drag.svelte.ts`): the entry's picture
//! over its name, or for a multi-drag a fanned stack of up to three copies
//! of the picture with an accent count badge over "N items". Geometry and
//! text come from `domain::drag_ghost`.
//!
//! GPUI's renderer rotates only monochrome sprites, so a fanned copy is a
//! bitmap of the picture rotated on the CPU (`rotate_bgra`), cached by its
//! source image and angle.

use std::sync::Arc;

use ::image::ImageEncoder as _;
use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use resvg::tiny_skia;

use super::thumbnail::FolderPreview;
use crate::domain::drag_ghost::{self as geometry, Content, Layer, Placement};
use crate::domain::file_icons;
use crate::domain::folder_preview::{self, PreviewPaint};
use crate::domain::thumbnails::{ThumbForm, ThumbKey, TileSize};
use crate::ui::icons::{entry_icon, rasterise, Artwork};
use crate::ui::theme::Tokens;

/// The dragged entry's picture as its view draws it: the icon box and the
/// glyph inside it (design px), and the thumbnail the view shows for it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GhostPicture {
    pub name: String,
    pub is_dir: bool,
    pub is_git: bool,
    pub is_symlink: bool,
    pub box_size: f32,
    pub glyph: f32,
    pub thumb: Option<ThumbKey>,
    /// A Tiles folder's preview (Large and Extra Large): the ghost shows it
    /// in place of the folder glyph, as the WebView clones the tile's
    /// `[data-drag-icon]`.
    pub folder: Option<FolderPreview>,
}

/// Overrides the platform's [`Placement`] (tests draw the other platform's).
#[derive(Clone, Copy)]
pub struct PlacementOverride(pub Placement);
impl Global for PlacementOverride {}

/// Draws drag ghosts as `placement` says rather than as this platform does.
pub fn place_ghosts(placement: Placement, cx: &mut App) {
    cx.set_global(PlacementOverride(placement));
}

/// The drag view. `pointer` is where the press sat inside the drag
/// source (GPUI draws the view at the source's origin moved with the
/// pointer), so the ghost is offset to put the pointer on its hotspot.
pub(crate) struct DragGhost {
    count: usize,
    label: String,
    picture: Option<GhostPicture>,
    pointer: Point<Pixels>,
}

impl DragGhost {
    /// A drag of `count` entries whose front entry is `name`. Without a
    /// picture the ghost is its text alone (the WebView's fallback for a
    /// source with no `[data-drag-icon]`).
    pub(crate) fn new(
        count: usize,
        name: &str,
        picture: Option<GhostPicture>,
        pointer: Point<Pixels>,
    ) -> Self {
        Self {
            count,
            label: geometry::label(count, name),
            picture,
            pointer,
        }
    }
}

impl Render for DragGhost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::in_window(window, cx);
        let placement = cx
            .try_global::<PlacementOverride>()
            .map_or(Placement::NATIVE, |o| o.0);
        let pointer = (f32::from(self.pointer.x), f32::from(self.pointer.y));
        let viewer = cx.entity_id();
        let picture = self
            .picture
            .as_ref()
            .map(|p| match Content::of(self.count) {
                Content::Single => {
                    picture_box(p, 0.0, "drag-ghost-picture", &tk, viewer, window, cx)
                        .into_any_element()
                }
                Content::Stack { layers, badge } => {
                    stack(p, &layers, badge, &tk, viewer, window, cx)
                }
            });
        let label = self.label.clone();
        // A root of its own, outside the workspace's text style: the
        // body's face, line and tracking, as the WebView's ghost (a node
        // under `body`) has them.
        let ghost = div()
            .id("drag-ghost")
            .test_support()
            .opacity(geometry::OPACITY)
            .flex()
            .flex_col()
            .items_center()
            .gap(tk.px(geometry::GAP))
            .p(tk.px(geometry::PADDING))
            .max_w(tk.px(geometry::MAX_WIDTH))
            .font_family(crate::ui::theme::ui_font_family(cx))
            .line_height(relative(1.5))
            .letter_spacing(tk.body_tracking())
            .text_size(tk.text_px(geometry::FONT))
            .text_color(tk.c(|t| t.text_primary))
            .children(picture)
            .child(
                div()
                    .id("drag-ghost-label")
                    .test_support()
                    .max_w(tk.px(geometry::MAX_WIDTH - 2.0 * geometry::PADDING))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(label.clone().test_text(label)),
            );
        match geometry::place(pointer, tk.scale, placement) {
            // Offset in flow, not `absolute`: GPUI lays a drag view out at
            // min-content, and an absolute box there has no room, so the
            // name truncated to the picture's width. In flow the ghost
            // takes its content's width, as the WebView's `position:
            // fixed` one does.
            geometry::Field::Corner(left, top) => {
                div().child(ghost.relative().left(px(left)).top(px(top)))
            }
            // `translate(-50%, -50%)`: a field centred on the pointer
            // centres the ghost whatever its size.
            geometry::Field::Centred { left, top, w, h } => div().child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(w))
                    .h(px(h))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(ghost),
            ),
        }
    }
}

/// The fanned copies (back to front) in the stack's 44×40 box, and the
/// count badge on its bottom-right corner.
fn stack(
    p: &GhostPicture,
    layers: &[Layer],
    badge: String,
    tk: &Tokens,
    viewer: EntityId,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let copies: Vec<_> = layers
        .iter()
        .map(|l| {
            picture_box(
                p,
                l.rotate_deg,
                ("drag-ghost-copy", l.index),
                tk,
                viewer,
                window,
                cx,
            )
            .absolute()
            .left(tk.px(l.left))
            .top(tk.px(l.top))
            .opacity(l.opacity)
        })
        .collect();
    div()
        .id("drag-ghost-stack")
        .test_support()
        .relative()
        .flex_none()
        .w(tk.px(geometry::STACK_WIDTH))
        .h(tk.px(geometry::STACK_HEIGHT))
        .children(copies)
        .child(
            div()
                .id("drag-ghost-badge")
                .test_support()
                .absolute()
                .right(tk.px(geometry::BADGE_RIGHT))
                .bottom(tk.px(geometry::BADGE_BOTTOM))
                .min_w(tk.px(geometry::BADGE))
                .h(tk.px(geometry::BADGE))
                .px(tk.px(geometry::BADGE_PAD))
                .rounded(tk.px(geometry::BADGE / 2.0))
                .bg(tk.c(|t| t.accent))
                .text_color(white())
                .text_size(tk.text_px(geometry::BADGE_FONT))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(tk.px(geometry::BADGE))
                .flex()
                .justify_center()
                .child(badge.clone().test_text(badge)),
        )
        .into_any_element()
}

/// The picture in its icon box, turned `deg` about its centre: the
/// thumbnail once the cache has it, else the entry's icon.
fn picture_box(
    p: &GhostPicture,
    deg: f32,
    id: impl Into<ElementId>,
    tk: &Tokens,
    viewer: EntityId,
    window: &mut Window,
    cx: &mut App,
) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
    let thumb = p
        .thumb
        .as_ref()
        .and_then(|key| crate::ui::thumbnails::request(key, viewer, cx).map(|i| (i, key.size)));
    let frame = div()
        .id(id)
        .test_support()
        .flex_none()
        .size(tk.px(p.box_size))
        .flex()
        .items_center()
        .justify_center();
    if deg == 0.0 {
        return frame.child(match thumb {
            Some((image, size)) => super::thumbnail::thumbnail_box(
                image,
                size,
                "drag-ghost-thumb",
                "drag-ghost-thumb-img",
                tk,
            ),
            None => match &p.folder {
                Some(preview) => preview.element("drag-ghost-", viewer, tk, cx),
                None => entry_icon(tk, &p.name, p.is_dir, p.is_git, p.is_symlink, p.glyph, cx)
                    .into_any_element(),
            },
        });
    }
    let source = match thumb {
        // The cropped square the view shows (`object-fit: cover`), with
        // the view's corner radius.
        Some((image, size)) => Some((image, true, side(size, tk))),
        None => {
            let logical = (p.glyph * tk.scale).round();
            let device = (logical * window.scale_factor()).round().max(1.0) as u32;
            match &p.folder {
                Some(folder) => composite_folder(folder, device, viewer, cx)
                    .map(|image| (image, false, logical)),
                None => {
                    rasterise(&icon_art(p, tk, cx), device, cx).map(|image| (image, false, logical))
                }
            }
        }
    };
    let turned = source.and_then(|(image, crop, logical)| {
        let src = image.size(0);
        let side = i32::from(src.width).min(i32::from(src.height)).max(1) as f32;
        let radius = corner_radius(
            crop,
            f32::from(tk.px(crate::ui::settings::RADIUS_SM)),
            logical,
            side,
        );
        let out = rotated(&image, deg, crop, radius, cx)?;
        let ext = logical * i32::from(out.size(0).width) as f32 / side;
        Some((out, ext))
    });
    let box_logical = f32::from(tk.px(p.box_size));
    frame.relative().when_some(turned, |d, (image, ext)| {
        let at = px((box_logical - ext) / 2.0);
        d.child(
            img(ImageSource::Render(image))
                .id("drag-ghost-turned")
                .test_support()
                .absolute()
                .left(at)
                .top(at)
                .size(px(ext)),
        )
    })
}

/// What an entry drag hands the OS when it leaves the window (AUD-5): the
/// paths, and this ghost as the drag image (USER-3b) where the platform
/// shows one (Wayland; macOS draws its own icons). `viewer` is the source
/// pane, which asked for the thumbnail.
pub(crate) fn os_payload(
    paths: &[std::path::PathBuf],
    name: &str,
    picture: Option<&GhostPicture>,
    viewer: EntityId,
    window: &mut Window,
    cx: &mut App,
) -> ExternalDragPayload {
    let files = FileDragPaths::new(paths.iter().map(|p| (p.clone(), p.is_dir())));
    let image = window
        .can_show_external_drag_image()
        .then(|| os_image(paths.len(), name, picture, viewer, window, cx))
        .flatten();
    ExternalDragPayload::Files(match image {
        Some(image) => files.with_image(image),
        None => files,
    })
}

/// The ghost drawn on the CPU (an SVG through GPUI's own renderer, so the
/// label is measured with the font it is drawn in), at the window's device
/// scale. `None` when it cannot be drawn: the drag goes on without one.
fn os_image(
    count: usize,
    name: &str,
    picture: Option<&GhostPicture>,
    viewer: EntityId,
    window: &mut Window,
    cx: &mut App,
) -> Option<DragImage> {
    let tk = Tokens::in_window(window, cx);
    let scale = tk.scale * window.scale_factor();
    let art = picture.and_then(|p| picture_art(p, scale, viewer, &tk, cx));
    let family = crate::ui::theme::ui_font_family(cx);
    let renderer = cx.svg_renderer();
    let measure = |text: &str, size: f32, weight: &str| {
        let font = SvgTextFont {
            family: &family,
            size,
            weight,
            style: "normal",
        };
        renderer.measure_text_width(text, &font).unwrap_or(0.0)
    };
    let label = geometry::fit_label(&geometry::label(count, name), geometry::LABEL_MAX, |t| {
        measure(t, geometry::FONT, "400")
    });
    let badge = count.to_string();
    let sheet = geometry::sheet(
        count,
        picture.map(|p| p.box_size),
        measure(&label, geometry::FONT, "400"),
        measure(&badge, geometry::BADGE_FONT, "600"),
    );
    let svg = sheet_svg(&sheet, &label, &badge, art.as_ref(), &tk, scale, &family);
    let parsed = renderer.parse_svg(svg.as_bytes()).ok()?;
    let device = |v: f32| DevicePixels((v * scale).round().max(1.0) as i32);
    let image = renderer
        .render_parsed(
            &parsed,
            SvgSize::ExactSize(size(device(sheet.width), device(sheet.height))),
        )
        .ok()?;
    let out = image.size(0);
    Some(DragImage {
        size: out,
        bgra: Arc::from(image.as_bytes(0)?),
        hotspot: point(device(sheet.hotspot.0), device(sheet.hotspot.1)),
    })
}

/// What a tab pulled off its strip shows outside the window, where the
/// platform carries it (Wayland): the in-window ghost's chip
/// (`makeTabGhost`, `tab-strip-dom.ts`) with the tab's icon and title, 12px
/// right of and below the pointer. `None` when it cannot be drawn.
pub(crate) fn tab_os_image(
    title: &str,
    icon: &Artwork,
    window: &mut Window,
    cx: &mut App,
) -> Option<DragImage> {
    let tk = Tokens::in_window(window, cx);
    let scale = tk.scale * window.scale_factor();
    let family = crate::ui::theme::ui_font_family(cx);
    let renderer = cx.svg_renderer();
    let font = SvgTextFont {
        family: &family,
        size: 13.0,
        weight: "400",
        style: "normal",
    };
    let text_w = renderer.measure_text_width(title, &font).unwrap_or(0.0);
    // Padding 10, the 16px icon, a 6px gap, the title, padding 12.
    let (w, h) = ((10.0 + 16.0 + 6.0 + text_w + 12.0).ceil(), 26.0_f32);
    let icon = rasterise(icon, (16.0 * scale).round().max(1.0) as u32, cx)
        .and_then(|image| png_href(&image))
        .map(|href| format!(r#"<image x="10" y="5" width="16" height="16" href="{href}"/>"#))
        .unwrap_or_default();
    let escaped = file_icons::xml_escape(title);
    let family = file_icons::xml_escape(&family);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{sw}" height="{sh}" viewBox="0 0 {w} {h}"><g opacity="0.92"><rect x="0.5" y="0.5" width="{rw}" height="{rh}" rx="6" {fill} stroke-width="1" {stroke}/>{icon}<text x="32" y="{mid}" font-family="{family}" font-size="13" dominant-baseline="central" xml:space="preserve" {ink}>{escaped}</text></g></svg>"#,
        sw = w * scale,
        sh = h * scale,
        rw = w - 1.0,
        rh = h - 1.0,
        mid = h / 2.0,
        fill = paint(tk.c(|t| t.card.over(t.background))),
        stroke = paint(tk.c(|t| t.divider.over(t.background))).replace("fill", "stroke"),
        ink = paint(tk.c(|t| t.text_primary)),
    );
    let parsed = renderer.parse_svg(svg.as_bytes()).ok()?;
    let device = |v: f32| DevicePixels((v * scale).round().max(1.0) as i32);
    let image = renderer
        .render_parsed(&parsed, SvgSize::ExactSize(size(device(w), device(h))))
        .ok()?;
    let offset = DevicePixels(-((12.0 * scale).round() as i32));
    Some(DragImage {
        size: image.size(0),
        bgra: Arc::from(image.as_bytes(0)?),
        hotspot: point(offset, offset),
    })
}

/// A picture for the sheet: a PNG data URI, the side it is drawn at inside
/// its box (design px), and whether it is a cropped, rounded thumbnail.
struct Art {
    href: String,
    side: f32,
    thumb: bool,
}

/// The picture the ghost shows: the thumbnail once the cache has it, else
/// the entry's icon rasterised at `scale` device px per design px.
fn picture_art(
    p: &GhostPicture,
    scale: f32,
    viewer: EntityId,
    tk: &Tokens,
    cx: &mut App,
) -> Option<Art> {
    let thumb = p.thumb.as_ref().and_then(|key| {
        crate::ui::thumbnails::request(key, viewer, cx).map(|i| (i, key.size.display as f32))
    });
    let (image, side, thumb) = match thumb {
        Some((image, side)) => (image, side, true),
        None => {
            let device = (p.glyph * scale).round().max(1.0) as u32;
            match &p.folder {
                Some(folder) => (
                    composite_folder(folder, device, viewer, cx)?,
                    p.glyph,
                    false,
                ),
                None => (rasterise(&icon_art(p, tk, cx), device, cx)?, p.glyph, false),
            }
        }
    };
    Some(Art {
        href: png_href(&image)?,
        side,
        thumb,
    })
}

/// `image`'s first frame as a PNG data URI, for an SVG `<image>`.
fn png_href(image: &RenderImage) -> Option<String> {
    let size = image.size(0);
    let (w, h) = (size.width.0.max(0) as u32, size.height.0.max(0) as u32);
    let mut rgba = image.as_bytes(0)?.to_vec();
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let mut png = Vec::new();
    ::image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&rgba, w, h, ::image::ExtendedColorType::Rgba8)
        .ok()?;
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(png);
    Some(format!("data:image/png;base64,{data}"))
}

/// The sheet as SVG in design px, drawn at `scale` device px per design px.
fn sheet_svg(
    sheet: &geometry::Sheet,
    label: &str,
    badge: &str,
    art: Option<&Art>,
    tk: &Tokens,
    scale: f32,
    family: &str,
) -> String {
    use std::fmt::Write as _;
    let (w, h) = (sheet.width, sheet.height);
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="0 0 {w} {h}"><g opacity="{}">"#,
        w * scale,
        h * scale,
        geometry::OPACITY
    );
    let radius = crate::ui::settings::RADIUS_SM;
    for (i, p) in sheet.pictures.iter().enumerate() {
        let Some(art) = art else { break };
        let (cx, cy) = (p.x + p.side / 2.0, p.y + p.side / 2.0);
        let (x, y, s) = (cx - art.side / 2.0, cy - art.side / 2.0, art.side);
        let _ = write!(
            svg,
            r#"<g transform="rotate({} {cx} {cy})" opacity="{}">"#,
            p.rotate_deg, p.opacity
        );
        let clip = if art.thumb {
            let _ = write!(
                svg,
                r#"<clipPath id="c{i}"><rect x="{x}" y="{y}" width="{s}" height="{s}" rx="{radius}"/></clipPath>"#
            );
            format!(r#" clip-path="url(#c{i})""#)
        } else {
            String::new()
        };
        let _ = write!(
            svg,
            r#"<image x="{x}" y="{y}" width="{s}" height="{s}" preserveAspectRatio="xMidYMid slice" href="{}"{clip}/></g>"#,
            art.href
        );
    }
    let font = file_icons::xml_escape(family);
    if let Some((x, y, bw)) = sheet.badge {
        let r = geometry::BADGE / 2.0;
        let _ = write!(
            svg,
            r##"<rect x="{x}" y="{y}" width="{bw}" height="{}" rx="{r}" {}/><text x="{}" y="{}" font-family="{font}" font-size="{}" font-weight="600" text-anchor="middle" dominant-baseline="central" fill="#ffffff">{}</text>"##,
            geometry::BADGE,
            paint(tk.c(|t| t.accent)),
            x + bw / 2.0,
            y + r,
            geometry::BADGE_FONT,
            file_icons::xml_escape(badge)
        );
    }
    let _ = write!(
        svg,
        r#"<text x="{}" y="{}" font-family="{font}" font-size="{}" text-anchor="middle" dominant-baseline="central" xml:space="preserve" {}>{}</text></g></svg>"#,
        sheet.label.0,
        sheet.label.1,
        geometry::FONT,
        paint(tk.c(|t| t.text_primary)),
        file_icons::xml_escape(label)
    );
    svg
}

/// `fill` and `fill-opacity` attributes for `color`.
fn paint(color: Hsla) -> String {
    let c = Rgba::from(color);
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        r##"fill="#{:02x}{:02x}{:02x}" fill-opacity="{}""##,
        byte(c.r),
        byte(c.g),
        byte(c.b),
        c.a.clamp(0.0, 1.0)
    )
}

fn side(size: TileSize, tk: &Tokens) -> f32 {
    f32::from(tk.px(size.display as f32))
}

/// The icon's artwork as `entry_icon` draws it. A Material Tiles file with
/// no artwork of its own carries its extension on the label sheet, which
/// `entry_icon` sets as text over the sheet; a turned copy has it in the
/// SVG so it turns with the sheet. The other packs' labels are in their
/// SVG already.
fn icon_art(p: &GhostPicture, tk: &Tokens, cx: &App) -> Artwork {
    let art = Artwork::for_entry(tk, &p.name, p.is_dir, p.is_git, p.is_symlink, p.glyph, cx);
    // A plugin's artwork is its own: no sheet label.
    let pack_art = matches!(art, Artwork::Entry(_));
    if pack_art && p.glyph > 24.0 && tk.icon_pack == file_icons::IconPack::Material {
        if let Some(label) = file_icons::large_label(&p.name, p.is_dir) {
            if let Some(sheet) = label_sheet(&art, &label) {
                return sheet;
            }
        }
    }
    art
}

/// `MaterialFileIcon.svelte`'s label sheet (`sheet`, its tinted artwork):
/// the extension in white bold, 12/48 of the icon for three letters or
/// fewer (9/48 beyond), baseline at 34/48. The sheet's viewBox is 48 units.
fn label_sheet(sheet: &Artwork, label: &str) -> Option<Artwork> {
    let key = sheet.key();
    let sheet = sheet.svg()?;
    let close = sheet.rfind("</svg>")?;
    let font = if label.encode_utf16().count() <= 3 {
        12
    } else {
        9
    };
    let text = format!(
        r##"<text x="24" y="34" text-anchor="middle" font-family="{}" font-weight="700" font-size="{font}" fill="#ffffff">{}</text>"##,
        crate::ui::theme::UI_FONT,
        file_icons::xml_escape(label)
    );
    let mut svg = sheet[..close].to_string();
    svg.push_str(&text);
    svg.push_str(&sheet[close..]);
    Some(Artwork::Markup {
        key: format!("drag-label-sheet:{key}:{label}"),
        svg,
    })
}

/// Rotated copies kept for reuse: a drag needs two (the ±6° copies), and
/// icons recur from drag to drag.
const ROTATED_CAP: usize = 12;

type RotatedKey = (ImageId, i32, bool, i32);

/// The corner radius, in source pixels, of a copy drawn `logical` px wide
/// from a `side`-px bitmap: a thumbnail (`crop`) is rounded by `radius`
/// logical px (`.thumbnail-container`'s `--radius-sm`), an icon is not.
fn corner_radius(crop: bool, radius: f32, logical: f32, side: f32) -> f32 {
    if !crop || logical <= 0.0 {
        return 0.0;
    }
    radius * side / logical
}

#[derive(Default)]
struct Rotated(Vec<(RotatedKey, Arc<RenderImage>)>);
impl Global for Rotated {}

/// The rotated ghost copies currently cached (tests: inspect pixels of
/// turned copies).
pub fn rotated_copies(cx: &App) -> Vec<Arc<RenderImage>> {
    cx.try_global::<Rotated>()
        .map(|c| c.0.iter().map(|(_, i)| i.clone()).collect())
        .unwrap_or_default()
}

type FolderCompositeKey = (PreviewPaint, u32, Vec<Option<ImageId>>);

#[derive(Default)]
struct FolderComposites(Vec<(FolderCompositeKey, Arc<RenderImage>)>);
impl Global for FolderComposites {}

/// Composites a Tiles folder preview (back flap, cached photos, front flap)
/// onto one BGRA `device`×`device` bitmap so rotated multi-drag copies
/// (`USER-3b`) and the Wayland OS drag image (`AUD-5b`) show the folder's
/// photos instead of falling back to the plain folder icon.
fn composite_folder(
    folder: &FolderPreview,
    device: u32,
    viewer: EntityId,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    if device == 0 || folder.side <= 0.0 {
        return None;
    }
    let photos: Vec<_> = folder
        .photos
        .iter()
        .map(|(_, b, key)| {
            (
                *b,
                key.form,
                crate::ui::thumbnails::request(key, viewer, cx),
            )
        })
        .collect();
    let key: FolderCompositeKey = (
        folder.paint.clone(),
        device,
        photos
            .iter()
            .map(|(_, _, img)| img.as_ref().map(|i| i.id))
            .collect(),
    );
    if let Some((_, hit)) = cx
        .try_global::<FolderComposites>()
        .and_then(|c| c.0.iter().find(|(k, _)| *k == key))
    {
        return Some(hit.clone());
    }
    let back = rasterise(
        &Artwork::Markup {
            key: format!("folder-preview-back:{:?}", folder.paint),
            svg: folder_preview::back_layer_svg(&folder.paint),
        },
        device,
        cx,
    )?;
    let front = rasterise(
        &Artwork::Markup {
            key: format!("folder-preview-front:{:?}", folder.paint),
            svg: folder_preview::front_layer_svg(&folder.paint),
        },
        device,
        cx,
    )?;
    let mut canvas = tiny_skia::Pixmap::new(device, device)?;
    let paint = tiny_skia::PixmapPaint {
        quality: tiny_skia::FilterQuality::Bilinear,
        ..Default::default()
    };
    let draw_full = |canvas: &mut tiny_skia::Pixmap, image: &RenderImage| {
        let s = image.size(0);
        let (w, h) = (i32::from(s.width) as u32, i32::from(s.height) as u32);
        let Some(bytes) = image.as_bytes(0) else {
            return;
        };
        let Some(pm) = bgra_to_pixmap(bytes, w, h, false, 0.0) else {
            return;
        };
        let t = tiny_skia::Transform::from_scale(
            device as f32 / w.max(1) as f32,
            device as f32 / h.max(1) as f32,
        );
        canvas.draw_pixmap(0, 0, pm.as_ref(), &paint, t, None);
    };
    draw_full(&mut canvas, &back);
    let scale = device as f32 / folder.side;
    for (b, form, image) in &photos {
        let Some(image) = image else {
            continue;
        };
        let s = image.size(0);
        let (pw, ph) = (i32::from(s.width) as u32, i32::from(s.height) as u32);
        let Some(bytes) = image.as_bytes(0) else {
            continue;
        };
        let (pm, x, y, dest) = match form {
            ThumbForm::Tilted(tilt) => {
                let Some(pm) = bgra_to_pixmap(bytes, pw, ph, false, 0.0) else {
                    continue;
                };
                let extent = tilt.extent();
                let x = (b.left + (tilt.side as f32 - extent) / 2.0) * scale;
                let y = (b.top + (tilt.side as f32 - extent) / 2.0) * scale;
                (pm, x, y, extent * scale)
            }
            _ => {
                let sq = pw.min(ph).max(1) as f32;
                let radius = if b.side > 0.0 { 2.0 * sq / b.side } else { 0.0 };
                let Some(pm) = bgra_to_pixmap(bytes, pw, ph, true, radius) else {
                    continue;
                };
                (pm, b.left * scale, b.top * scale, b.side * scale)
            }
        };
        let t = tiny_skia::Transform::from_translate(x, y).pre_scale(
            dest / pm.width().max(1) as f32,
            dest / pm.height().max(1) as f32,
        );
        canvas.draw_pixmap(0, 0, pm.as_ref(), &paint, t, None);
    }
    draw_full(&mut canvas, &front);
    let data = pixmap_to_bgra(canvas);
    let buffer = ::image::ImageBuffer::from_raw(device, device, data)?;
    let out = Arc::new(RenderImage::new([::image::Frame::new(buffer)]));
    let cache = &mut cx.default_global::<FolderComposites>().0;
    cache.push((key, out.clone()));
    if cache.len() > ROTATED_CAP {
        let evicted: Vec<_> = cache
            .drain(..cache.len() - ROTATED_CAP)
            .map(|(_, i)| i)
            .collect();
        cx.defer(move |cx| {
            for window in cx.windows() {
                for image in &evicted {
                    let image = image.clone();
                    window
                        .update(cx, |_, w, _| {
                            w.drop_image(image).ok();
                        })
                        .ok();
                }
            }
        });
    }
    Some(out)
}

/// `image` turned `deg` (clockwise) about its centre on a canvas that holds
/// every corner; `crop` first takes its centred square.
fn rotated(
    image: &Arc<RenderImage>,
    deg: f32,
    crop: bool,
    radius: f32,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    let key = (
        image.id,
        (deg * 10.0).round() as i32,
        crop,
        (radius * 10.0).round() as i32,
    );
    if let Some((_, hit)) = cx
        .try_global::<Rotated>()
        .and_then(|c| c.0.iter().find(|(k, _)| *k == key))
    {
        return Some(hit.clone());
    }
    let size = image.size(0);
    let (w, h) = (i32::from(size.width) as u32, i32::from(size.height) as u32);
    let (bgra, ow, oh) = rotate_bgra(image.as_bytes(0)?, w, h, deg, crop, radius)?;
    let buffer = ::image::ImageBuffer::from_raw(ow, oh, bgra)?;
    let out = Arc::new(RenderImage::new([::image::Frame::new(buffer)]));
    let cache = &mut cx.default_global::<Rotated>().0;
    cache.push((key, out.clone()));
    let evicted: Vec<_> = if cache.len() > ROTATED_CAP {
        cache
            .drain(..cache.len() - ROTATED_CAP)
            .map(|(_, i)| i)
            .collect()
    } else {
        Vec::new()
    };
    if !evicted.is_empty() {
        // Out of every window's sprite atlas, once the frame drawing now
        // is done with its window.
        cx.defer(move |cx| {
            for window in cx.windows() {
                for image in &evicted {
                    let image = image.clone();
                    window
                        .update(cx, |_, w, _| {
                            w.drop_image(image).ok();
                        })
                        .ok();
                }
            }
        });
    }
    Some(out)
}

/// Straight-alpha BGRA to a premultiplied `tiny_skia::Pixmap` (preserving
/// BGRA byte order, since compositing and rotation are channel-symmetric).
fn bgra_to_pixmap(
    bgra: &[u8],
    w: u32,
    h: u32,
    crop: bool,
    radius: f32,
) -> Option<tiny_skia::Pixmap> {
    if bgra.len() < (w as usize) * (h as usize) * 4 {
        return None;
    }
    let (sx, sy, sw, sh) = if crop {
        let s = w.min(h);
        ((w - s) / 2, (h - s) / 2, s, s)
    } else {
        (0, 0, w, h)
    };
    let mut src = tiny_skia::Pixmap::new(sw, sh)?;
    for (o, px) in src.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (o as u32 % sw, o as u32 / sw);
        let i = (((sy + y) * w + sx + x) * 4) as usize;
        let a = u32::from(bgra[i + 3]);
        for c in 0..3 {
            px[c] = ((u32::from(bgra[i + c]) * a + 127) / 255) as u8;
        }
        px[3] = a as u8;
    }
    if radius > 0.0 {
        round_corners(&mut src, radius);
    }
    Some(src)
}

/// Un-premultiplies a `tiny_skia::Pixmap` back to straight-alpha bytes.
fn pixmap_to_bgra(pixmap: tiny_skia::Pixmap) -> Vec<u8> {
    let mut data = pixmap.take();
    for px in data.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a > 0 && a < 255 {
            for c in px.iter_mut().take(3) {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    data
}

/// A straight-alpha BGRA `w`×`h` bitmap turned `deg` clockwise about its
/// centre, bilinear, onto the smallest canvas that holds it (transparent
/// around it). `crop` first takes the centred square; `radius` rounds the
/// source's corners (source px) before it turns. `None` for an empty or
/// short buffer.
pub(crate) fn rotate_bgra(
    bgra: &[u8],
    w: u32,
    h: u32,
    deg: f32,
    crop: bool,
    radius: f32,
) -> Option<(Vec<u8>, u32, u32)> {
    let src = bgra_to_pixmap(bgra, w, h, crop, radius)?;
    let (sw, sh) = (src.width(), src.height());
    let (ew, eh) = geometry::rotated_extent(sw as f32, sh as f32, deg);
    let (ow, oh) = (ew.ceil() as u32, eh.ceil() as u32);
    let mut out = tiny_skia::Pixmap::new(ow, oh)?;
    let transform = tiny_skia::Transform::from_rotate_at(deg, ow as f32 / 2.0, oh as f32 / 2.0)
        .pre_translate((ow - sw) as f32 / 2.0, (oh - sh) as f32 / 2.0);
    out.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &tiny_skia::PixmapPaint {
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        },
        transform,
        None,
    );
    Some((pixmap_to_bgra(out), ow, oh))
}

/// Clears the pixmap outside its rounded rectangle (anti-aliased).
fn round_corners(pixmap: &mut tiny_skia::Pixmap, radius: f32) {
    let (w, h) = (pixmap.width() as f32, pixmap.height() as f32);
    let r = radius.min(w / 2.0).min(h / 2.0);
    // Quarter circles as cubics (the control offset 0.5523 r).
    let k = r * (1.0 - 0.552_284_7);
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(r, 0.0);
    pb.line_to(w - r, 0.0);
    pb.cubic_to(w - k, 0.0, w, k, w, r);
    pb.line_to(w, h - r);
    pb.cubic_to(w, h - k, w - k, h, w - r, h);
    pb.line_to(r, h);
    pb.cubic_to(k, h, 0.0, h - k, 0.0, h - r);
    pb.line_to(0.0, r);
    pb.cubic_to(0.0, k, k, 0.0, r, 0.0);
    pb.close();
    let (Some(path), Some(mut mask)) = (
        pb.finish(),
        tiny_skia::Mask::new(pixmap.width(), pixmap.height()),
    ) else {
        return;
    };
    mask.fill_path(
        &path,
        tiny_skia::FillRule::Winding,
        true,
        tiny_skia::Transform::identity(),
    );
    pixmap.apply_mask(&mask);
}

#[cfg(test)]
mod tests {
    use super::{corner_radius, label_sheet, rotate_bgra};
    use crate::ui::icons::Artwork;

    #[test]
    fn a_label_sheet_carries_its_escaped_extension_and_parses() {
        let sheet = Artwork::Entry(crate::domain::file_icons::EntryArt::Material {
            id: "file-label",
            tint: None,
        });
        let Some(Artwork::Markup { key, svg }) = label_sheet(&sheet, "A&<B") else {
            panic!("markup");
        };
        assert!(key.ends_with(":A&<B"), "{key}");
        assert!(svg.contains(">A&amp;&lt;B</text></svg>"), "{svg}");
        assert!(svg.contains(r#"font-size="9""#), "four letters take 9/48");
        assert!(
            resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()).is_ok(),
            "{svg}"
        );
        let Some(Artwork::Markup { svg, .. }) = label_sheet(&sheet, "XYZ") else {
            panic!("markup");
        };
        assert!(svg.contains(r#"font-size="12""#));
    }

    /// A `w`×`h` opaque bitmap: blue on the left half, red on the right.
    fn halves(w: u32, h: u32) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                if i % w < w / 2 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 255]
                }
            })
            .collect()
    }

    fn at(data: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    }

    #[test]
    fn no_turn_keeps_the_bitmap() {
        let src = halves(8, 8);
        let (out, w, h) = rotate_bgra(&src, 8, 8, 0.0, false, 0.0).unwrap();
        assert_eq!((w, h), (8, 8));
        assert_eq!(out, src);
    }

    #[test]
    fn a_turn_grows_the_canvas_and_clears_its_corners() {
        let (out, w, h) = rotate_bgra(&halves(40, 40), 40, 40, 6.0, false, 0.0).unwrap();
        // 40(cos 6° + sin 6°) = 43.96.
        assert_eq!((w, h), (44, 44));
        assert_eq!(at(&out, w, 0, 0)[3], 0, "corner is transparent");
        // The centre still shows the picture, each half on its own side.
        assert_eq!(at(&out, w, 12, 22), [255, 0, 0, 255]);
        assert_eq!(at(&out, w, 32, 22), [0, 0, 255, 255]);
    }

    #[test]
    fn a_clockwise_turn_lowers_the_right_edge() {
        // A thin horizontal bar across the middle of a tall canvas.
        let (w, h) = (40u32, 40u32);
        let src: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                if (i / w) == 20 {
                    [0, 0, 0, 255]
                } else {
                    [0, 0, 0, 0]
                }
            })
            .collect();
        let (out, ow, oh) = rotate_bgra(&src, w, h, 10.0, false, 0.0).unwrap();
        let row_of = |x: u32| (0..oh).max_by_key(|&y| at(&out, ow, x, y)[3]).unwrap();
        assert!(row_of(ow - 6) > row_of(5), "right end lower (y-down)");
    }

    #[test]
    fn a_crop_takes_the_centred_square() {
        // 20×10: only the middle 10 columns survive the crop.
        let src = halves(20, 10);
        let (out, w, h) = rotate_bgra(&src, 20, 10, 0.0, true, 0.0).unwrap();
        assert_eq!((w, h), (10, 10));
        assert_eq!(at(&out, w, 2, 5), [255, 0, 0, 255]);
        assert_eq!(at(&out, w, 7, 5), [0, 0, 255, 255]);
    }

    #[test]
    fn a_short_or_empty_buffer_is_refused() {
        assert!(rotate_bgra(&[0; 12], 2, 2, 6.0, false, 0.0).is_none());
        assert!(rotate_bgra(&[], 0, 0, 6.0, false, 0.0).is_none());
    }

    #[test]
    fn a_rounded_copy_clears_its_corners_and_keeps_its_edges_and_middle() {
        // 48px square, 4px radius, no turn: the corner pixel is gone, the
        // pixel 4px in along an edge and the middle are solid.
        let (out, w, _) = rotate_bgra(&halves(48, 48), 48, 48, 0.0, false, 4.0).unwrap();
        assert_eq!(at(&out, w, 0, 0)[3], 0, "the corner is cut");
        assert_eq!(at(&out, w, 47, 47)[3], 0, "every corner is cut");
        assert_eq!(
            at(&out, w, 4, 0)[3],
            255,
            "the edge is whole past the radius"
        );
        assert_eq!(at(&out, w, 24, 24)[3], 255);
        let (plain, ..) = rotate_bgra(&halves(48, 48), 48, 48, 0.0, false, 0.0).unwrap();
        assert_eq!(at(&plain, w, 0, 0)[3], 255, "no radius, no cut");
    }

    #[test]
    fn a_turned_thumbnail_copy_keeps_the_rounded_corners() {
        // Four 8px corners each lose (1 - pi/4) of an 8px square: ~55px of
        // coverage in all, that the turn does not give back.
        let coverage = |radius| {
            let (out, ..) = rotate_bgra(&halves(64, 64), 64, 64, -6.0, true, radius).unwrap();
            out.chunks(4).map(|p| u32::from(p[3])).sum::<u32>() as f32 / 255.0
        };
        let lost = coverage(0.0) - coverage(8.0);
        assert!((lost - 55.0).abs() < 8.0, "lost {lost} px of coverage");
    }

    #[test]
    fn the_radius_follows_the_bitmap_scale() {
        // 4 logical px on a 96px square drawn from a 192px bitmap: 8 source px.
        assert_eq!(corner_radius(true, 4.0, 96.0, 192.0), 8.0);
        assert_eq!(corner_radius(true, 4.0, 0.0, 192.0), 0.0);
        assert_eq!(
            corner_radius(false, 4.0, 96.0, 192.0),
            0.0,
            "icons keep theirs"
        );
    }
}
