//! The image an entry drag carries under the pointer (USER-3,
//! `createDragGhost` in `use-pointer-drag.svelte.ts`): the entry's picture
//! over its name, or for a multi-drag a fanned stack of up to three copies
//! of the picture with an accent count badge over "N items". Geometry and
//! text come from `domain::drag_ghost`.
//!
//! GPUI's renderer rotates only monochrome sprites, so a fanned copy is a
//! bitmap of the picture rotated on the CPU ([`turned`]), cached by its
//! source image and angle. The OS drag image is drawn on the CPU whole.

use std::sync::Arc;

use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use resvg::tiny_skia;

use super::thumbnail::FolderPreview;
use crate::domain::drag_ghost::{self as geometry, Content, Layer, Placement};
use crate::domain::file_icons;
use crate::domain::folder_preview::{self, PreviewPaint};
use crate::domain::thumbnails::{ThumbForm, ThumbKey};
use crate::domain::weighted_lru::WeightedLru;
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

    /// A drag of the folder `name` from where only its name shows.
    pub(crate) fn folder(name: &str, pointer: Point<Pixels>) -> Self {
        let picture = GhostPicture {
            name: name.into(),
            is_dir: true,
            is_git: false,
            is_symlink: false,
            box_size: 16.,
            glyph: 16.,
            thumb: None,
            folder: None,
        };
        Self::new(1, name, Some(picture), pointer)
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
                .rounded(tk.radius(geometry::BADGE / 2.0))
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
    let frame = div()
        .id(id)
        .test_support()
        .flex_none()
        .size(tk.px(p.box_size))
        .flex()
        .items_center()
        .justify_center();
    if deg == 0.0 {
        let thumb = p
            .thumb
            .as_ref()
            .and_then(|key| Some((crate::ui::thumbnails::request(key, viewer, cx)?, key.size)));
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
    let glyph = (p.glyph * tk.scale).round();
    let device = (glyph * window.scale_factor()).round().max(1.0) as u32;
    let copy = picture_bitmap(p, device, viewer, tk, cx).and_then(|(image, thumb)| {
        let logical = thumb.map_or(glyph, |side| f32::from(tk.px(side)));
        let side = square_side(&image);
        let radius = thumb.map_or(0.0, |_| {
            let radius = f32::from(tk.px(crate::ui::settings::RADIUS_SM));
            corner_radius(radius, logical, side)
        });
        let copy = turned(&image, deg, radius, cx)?;
        let ext = logical * copy.size(0).width.0 as f32 / side;
        Some((copy, ext))
    });
    let box_logical = f32::from(tk.px(p.box_size));
    frame.relative().when_some(copy, |d, (image, ext)| {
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

/// The ghost drawn on the CPU at the window's device scale: the pictures,
/// then the badge and the label (an SVG through GPUI's own renderer, so the
/// label is measured with the font it is drawn in). `None` when it cannot be
/// drawn: the drag goes on without one.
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
    let art = picture.and_then(|p| {
        let device = (p.glyph * scale).round().max(1.0) as u32;
        let (image, thumb) = picture_bitmap(p, device, viewer, &tk, cx)?;
        Some((square(&image, 0.0)?, thumb, thumb.unwrap_or(p.glyph)))
    });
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
    let mut canvas = Canvas::new(sheet.width, sheet.height, scale)?;
    if let Some((picture, thumb, side)) = &art {
        let radius = thumb.map_or(0.0, |_| crate::ui::settings::RADIUS_SM);
        for p in &sheet.pictures {
            let (cx, cy) = (p.x + p.side / 2.0, p.y + p.side / 2.0);
            let at = tiny_skia::Transform::from_rotate_at(p.rotate_deg, cx, cy)
                .pre_translate(cx - side / 2.0, cy - side / 2.0);
            canvas.picture(picture, *side, radius, p.opacity, at)?;
        }
    }
    canvas.svg(&text_svg(&sheet, &label, &badge, &tk, &family), cx)?;
    Some(canvas.finish(geometry::OPACITY, sheet.hotspot))
}

/// An OS drag image being drawn: design px, at `scale` device px each.
struct Canvas {
    pixmap: tiny_skia::Pixmap,
    /// Design px to device px (each side is a whole number of device px).
    to_device: tiny_skia::Transform,
    scale: f32,
}

impl Canvas {
    fn new(width: f32, height: f32, scale: f32) -> Option<Self> {
        let device = |v: f32| (v * scale).round().max(1.0) as u32;
        let pixmap = tiny_skia::Pixmap::new(device(width), device(height))?;
        let to_device = tiny_skia::Transform::from_scale(
            pixmap.width() as f32 / width,
            pixmap.height() as f32 / height,
        );
        Some(Self {
            pixmap,
            to_device,
            scale,
        })
    }

    /// Paints the square `picture` `side` px wide at the origin of `at`, its
    /// corners rounded by `radius`.
    fn picture(
        &mut self,
        picture: &tiny_skia::Pixmap,
        side: f32,
        radius: f32,
        opacity: f32,
        at: tiny_skia::Transform,
    ) -> Option<()> {
        let (width, height) = (self.pixmap.width(), self.pixmap.height());
        let at = self.to_device.pre_concat(at);
        let whole = tiny_skia::Rect::from_xywh(0.0, 0.0, side, side)?;
        let rounded = folder_preview::rounded_rect(side, side, radius)?;
        let mut clip = tiny_skia::Mask::new(width, height)?;
        clip.fill_path(&rounded, tiny_skia::FillRule::Winding, true, at);
        let fit = side / picture.width() as f32;
        let paint = tiny_skia::Paint {
            shader: tiny_skia::Pattern::new(
                picture.as_ref(),
                tiny_skia::SpreadMode::Pad,
                tiny_skia::FilterQuality::Bicubic,
                opacity,
                tiny_skia::Transform::from_scale(fit, fit),
            ),
            ..Default::default()
        };
        self.pixmap.fill_rect(whole, &paint, at, Some(&clip));
        Some(())
    }

    /// Paints `svg`, a document of the canvas's size, over it.
    fn svg(&mut self, svg: &str, cx: &App) -> Option<()> {
        let renderer = cx.svg_renderer();
        let parsed = renderer.parse_svg(svg.as_bytes()).ok()?;
        let whole = size(self.pixmap.width(), self.pixmap.height());
        let whole = SvgSize::ExactSize(whole.map(|v| DevicePixels(v as i32)));
        let layer = renderer.render_parsed(&parsed, whole).ok()?;
        let layer = premultiplied(&layer)?;
        let (plain, at) = Default::default();
        self.pixmap
            .draw_pixmap(0, 0, layer.as_ref(), &plain, at, None);
        Some(())
    }

    /// The image faded to `opacity`, held at `hotspot` (design px).
    fn finish(self, opacity: f32, hotspot: (f32, f32)) -> DragImage {
        let device = |v: f32| DevicePixels((v * self.scale).round() as i32);
        DragImage {
            size: size(self.pixmap.width(), self.pixmap.height()).map(|v| DevicePixels(v as i32)),
            bgra: folder_preview::straight_alpha(&self.pixmap, opacity).into(),
            hotspot: point(device(hotspot.0), device(hotspot.1)),
        }
    }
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
    let icon = rasterise(icon, (16.0 * scale).round().max(1.0) as u32, cx);
    let escaped = file_icons::xml_escape(title);
    let family = file_icons::xml_escape(&family);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><rect x="0.5" y="0.5" width="{rw}" height="{rh}" rx="6" {fill} stroke-width="1" {stroke}/><text x="32" y="{mid}" font-family="{family}" font-size="13" dominant-baseline="central" xml:space="preserve" {ink}>{escaped}</text></svg>"#,
        rw = w - 1.0,
        rh = h - 1.0,
        mid = h / 2.0,
        fill = paint(tk.c(|t| t.card.over(t.background))),
        stroke = paint(tk.c(|t| t.divider.over(t.background))).replace("fill", "stroke"),
        ink = paint(tk.c(|t| t.text_primary)),
    );
    let mut canvas = Canvas::new(w, h, scale)?;
    canvas.svg(&svg, cx)?;
    if let Some(icon) = icon.as_deref().and_then(|i| square(i, 0.0)) {
        let at = tiny_skia::Transform::from_translate(10.0, 5.0);
        canvas.picture(&icon, 16.0, 0.0, 1.0, at)?;
    }
    Some(canvas.finish(0.92, (-12.0, -12.0)))
}

/// The bitmap the ghost's picture is drawn from: the thumbnail once the
/// cache has it, with the side it is shown at (design px), else the entry's
/// icon or folder preview at `device` px.
fn picture_bitmap(
    p: &GhostPicture,
    device: u32,
    viewer: EntityId,
    tk: &Tokens,
    cx: &mut App,
) -> Option<(Arc<RenderImage>, Option<f32>)> {
    if let Some(key) = &p.thumb {
        if let Some(image) = crate::ui::thumbnails::request(key, viewer, cx) {
            return Some((image, Some(key.size.display as f32)));
        }
    }
    let image = match &p.folder {
        Some(folder) => composite_folder(folder, device, viewer, cx),
        None => rasterise(&icon_art(p, tk, cx), device, cx),
    };
    Some((image?, None))
}

/// The badge and the label of the sheet, as SVG in design px.
fn text_svg(
    sheet: &geometry::Sheet,
    label: &str,
    badge: &str,
    tk: &Tokens,
    family: &str,
) -> String {
    let font = file_icons::xml_escape(family);
    let badge = sheet.badge.map_or(String::new(), |(x, y, w)| {
        let r = geometry::BADGE / 2.0;
        format!(
            r##"<rect x="{x}" y="{y}" width="{w}" height="{}" rx="{r}" {}/><text x="{}" y="{}" font-family="{font}" font-size="{}" font-weight="600" text-anchor="middle" dominant-baseline="central" fill="#ffffff">{}</text>"##,
            geometry::BADGE,
            paint(tk.c(|t| t.accent)),
            x + w / 2.0,
            y + r,
            geometry::BADGE_FONT,
            file_icons::xml_escape(badge)
        )
    });
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}">{badge}<text x="{}" y="{}" font-family="{font}" font-size="{}" text-anchor="middle" dominant-baseline="central" xml:space="preserve" {}>{}</text></svg>"#,
        sheet.width,
        sheet.height,
        sheet.label.0,
        sheet.label.1,
        geometry::FONT,
        paint(tk.c(|t| t.text_primary)),
        file_icons::xml_escape(label)
    )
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
    let open = sheet.trim_end().strip_suffix("</svg>")?;
    let font = if label.encode_utf16().count() <= 3 {
        12
    } else {
        9
    };
    let svg = format!(
        r##"{open}<text x="24" y="34" text-anchor="middle" font-family="{}" font-weight="700" font-size="{font}" fill="#ffffff">{}</text></svg>"##,
        crate::ui::theme::UI_FONT,
        file_icons::xml_escape(label)
    );
    Some(Artwork::Markup {
        key: format!("drag-label-sheet:{key}:{label}"),
        svg,
    })
}

/// Bitmaps kept from frame to frame: a drag needs three (the folder and
/// its ±6° copies), and icons recur from drag to drag.
const BITMAPS_CAP: usize = 12;

#[derive(PartialEq, Eq, Hash)]
enum BitmapKey {
    /// A folder preview: its paint, side and photos.
    Folder(PreviewPaint, u32, Vec<Option<ImageId>>),
    /// An image turned: its angle and corner radius (bits).
    Turned(ImageId, u32, u32),
}

struct Bitmaps(WeightedLru<BitmapKey, Arc<RenderImage>>);
impl Global for Bitmaps {}
impl Default for Bitmaps {
    fn default() -> Self {
        Self(WeightedLru::new(BITMAPS_CAP, 0))
    }
}

/// The bitmap for `key`, drawn by `draw` when it is not cached.
fn cached(
    key: BitmapKey,
    cx: &mut App,
    draw: impl FnOnce(&mut App) -> Option<tiny_skia::Pixmap>,
) -> Option<Arc<RenderImage>> {
    if let Some(hit) = cx.default_global::<Bitmaps>().0.get(&key) {
        return Some(hit.clone());
    }
    let canvas = draw(cx)?;
    let buffer = ::image::ImageBuffer::from_raw(
        canvas.width(),
        canvas.height(),
        folder_preview::straight_alpha(&canvas, 1.0),
    )?;
    let image = Arc::new(RenderImage::new([::image::Frame::new(buffer)]));
    let bitmaps = &mut cx.default_global::<Bitmaps>().0;
    let evicted = bitmaps.insert(key, image.clone(), 0);
    // Out of every window's sprite atlas, once the frame drawing now is
    // done with its window.
    cx.defer(move |cx| {
        for image in evicted {
            cx.drop_image(image, None);
        }
    });
    Some(image)
}

/// The rotated ghost copies currently cached (tests: inspect pixels of
/// turned copies).
pub fn rotated_copies(cx: &App) -> Vec<Arc<RenderImage>> {
    let bitmaps = cx.try_global::<Bitmaps>().into_iter();
    bitmaps
        .flat_map(|b| b.0.iter())
        .filter(|(key, _)| matches!(key, BitmapKey::Turned(..)))
        .map(|(_, image)| image.clone())
        .collect()
}

/// How a bitmap goes onto another in the window's copies.
const SMOOTH: tiny_skia::PixmapPaint = tiny_skia::PixmapPaint {
    opacity: 1.0,
    blend_mode: tiny_skia::BlendMode::SourceOver,
    quality: tiny_skia::FilterQuality::Bilinear,
};

/// A Tiles folder preview (back flap, cached photos, front flap) as one
/// `device`-px bitmap, so turned multi-drag copies (`USER-3b`) and the
/// Wayland OS drag image (`AUD-5b`) show the folder's photos instead of the
/// plain folder icon.
fn composite_folder(
    folder: &FolderPreview,
    device: u32,
    viewer: EntityId,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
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
    let ids = photos.iter().map(|(.., i)| i.as_ref().map(|i| i.id));
    let key = BitmapKey::Folder(folder.paint.clone(), device, ids.collect());
    cached(key, cx, |cx| {
        let mut flap = |name: &str, svg: String| {
            let key = format!("folder-preview-{name}:{:?}", folder.paint);
            let image = rasterise(&Artwork::Markup { key, svg }, device, cx)?;
            square(&image, 0.0)
        };
        let mut canvas = flap("back", folder_preview::back_layer_svg(&folder.paint))?;
        let front = flap("front", folder_preview::front_layer_svg(&folder.paint))?;
        let scale = device as f32 / folder.side;
        for (b, form, image) in &photos {
            let Some(image) = image else {
                continue;
            };
            // A tilted bitmap overhangs its box, its corners already cut.
            let (side, radius) = match form {
                ThumbForm::Tilted(tilt) => (tilt.extent(), 0.0),
                _ => (b.side, 2.0 * square_side(image) / b.side),
            };
            let Some(photo) = square(image, radius) else {
                continue;
            };
            let inset = (b.side - side) / 2.0;
            let fit = side * scale / photo.width() as f32;
            let at = tiny_skia::Transform::from_translate(
                (b.left + inset) * scale,
                (b.top + inset) * scale,
            );
            let at = at.pre_scale(fit, fit);
            canvas.draw_pixmap(0, 0, photo.as_ref(), &SMOOTH, at, None);
        }
        canvas.draw_pixmap(0, 0, front.as_ref(), &SMOOTH, Default::default(), None);
        Some(canvas)
    })
}

/// The corner radius, in source px, that shows as `radius` when a `side`-px
/// bitmap is drawn `shown` px wide.
fn corner_radius(radius: f32, shown: f32, side: f32) -> f32 {
    radius * side / shown
}

/// The side of `image`'s centre square.
fn square_side(image: &RenderImage) -> f32 {
    let size = image.size(0);
    size.width.min(size.height).0.max(1) as f32
}

/// `image`'s centre square turned `deg` (clockwise) about its centre, its
/// corners first rounded by `radius` source px, on the smallest canvas that
/// holds it.
fn turned(
    image: &Arc<RenderImage>,
    deg: f32,
    radius: f32,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    let key = BitmapKey::Turned(image.id, deg.to_bits(), radius.to_bits());
    cached(key, cx, |_| turn(&square(image, radius)?, deg))
}

fn turn(picture: &tiny_skia::Pixmap, deg: f32) -> Option<tiny_skia::Pixmap> {
    let side = picture.width() as f32;
    let extent = geometry::rotated_extent(side, side, deg).0.ceil();
    let mut canvas = tiny_skia::Pixmap::new(extent as u32, extent as u32)?;
    let at = tiny_skia::Transform::from_rotate_at(deg, extent / 2.0, extent / 2.0)
        .pre_translate((extent - side) / 2.0, (extent - side) / 2.0);
    canvas.draw_pixmap(0, 0, picture.as_ref(), &SMOOTH, at, None);
    Some(canvas)
}

/// `image`'s first frame premultiplied, its bytes still in BGRA order (every
/// step here treats the colours alike). `None` for an empty image.
fn premultiplied(image: &RenderImage) -> Option<tiny_skia::Pixmap> {
    let size = image.size(0);
    let mut out = tiny_skia::Pixmap::new(size.width.0 as u32, size.height.0 as u32)?;
    let bytes = image.as_bytes(0)?.as_chunks::<4>().0;
    for (px, &[b, g, r, a]) in out.pixels_mut().iter_mut().zip(bytes) {
        *px = tiny_skia::ColorU8::from_rgba(b, g, r, a).premultiply();
    }
    Some(out)
}

/// `image`'s centre square ([`premultiplied`]), its corners rounded by
/// `radius`.
fn square(image: &RenderImage, radius: f32) -> Option<tiny_skia::Pixmap> {
    let whole = premultiplied(image)?;
    let side = whole.width().min(whole.height());
    let (left, top) = ((whole.width() - side) / 2, (whole.height() - side) / 2);
    let mut out = tiny_skia::Pixmap::new(side, side)?;
    let at = tiny_skia::Transform::from_translate(-(left as f32), -(top as f32));
    out.draw_pixmap(0, 0, whole.as_ref(), &Default::default(), at, None);
    if radius > 0.0 {
        let corners = folder_preview::rounded_rect(side as f32, side as f32, radius)?;
        let mut mask = tiny_skia::Mask::new(side, side)?;
        mask.fill_path(
            &corners,
            tiny_skia::FillRule::Winding,
            true,
            Default::default(),
        );
        out.apply_mask(&mask);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{corner_radius, label_sheet, square, turn};
    use crate::domain::folder_preview::straight_alpha;
    use crate::ui::icons::Artwork;

    /// A straight-alpha BGRA bitmap's centre square, turned.
    fn turned(bgra: &[u8], w: u32, h: u32, deg: f32, radius: f32) -> Option<(Vec<u8>, u32, u32)> {
        let buffer = image::ImageBuffer::from_raw(w, h, bgra.to_vec())?;
        let source = gpui_kit::RenderImage::new([image::Frame::new(buffer)]);
        let out = turn(&square(&source, radius)?, deg)?;
        Some((straight_alpha(&out, 1.0), out.width(), out.height()))
    }

    #[test]
    fn a_label_sheet_carries_its_escaped_extension_and_parses() {
        let sheet = Artwork::Entry(crate::domain::file_icons::EntryArt::Material {
            id: "file-label",
            paint: crate::domain::file_icons::Paint::One(crate::domain::theme::Rgba::hex(0x8a9bb5)),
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
        let (out, w, h) = turned(&src, 8, 8, 0.0, 0.0).unwrap();
        assert_eq!((w, h), (8, 8));
        assert_eq!(out, src);
    }

    #[test]
    fn a_turn_grows_the_canvas_and_clears_its_corners() {
        let (out, w, h) = turned(&halves(40, 40), 40, 40, 6.0, 0.0).unwrap();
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
        let (out, ow, oh) = turned(&src, w, h, 10.0, 0.0).unwrap();
        let row_of = |x: u32| (0..oh).max_by_key(|&y| at(&out, ow, x, y)[3]).unwrap();
        assert!(row_of(ow - 6) > row_of(5), "right end lower (y-down)");
    }

    #[test]
    fn a_crop_takes_the_centred_square() {
        // 20×10: only the middle 10 columns survive the crop.
        let src = halves(20, 10);
        let (out, w, h) = turned(&src, 20, 10, 0.0, 0.0).unwrap();
        assert_eq!((w, h), (10, 10));
        assert_eq!(at(&out, w, 2, 5), [255, 0, 0, 255]);
        assert_eq!(at(&out, w, 7, 5), [0, 0, 255, 255]);
    }

    #[test]
    fn a_short_or_empty_buffer_is_refused() {
        assert!(turned(&[0; 12], 2, 2, 6.0, 0.0).is_none());
        assert!(turned(&[], 0, 0, 6.0, 0.0).is_none());
    }

    #[test]
    fn a_rounded_copy_clears_its_corners_and_keeps_its_edges_and_middle() {
        // 48px square, 4px radius, no turn: the corner pixel is gone, the
        // pixel 4px in along an edge and the middle are solid.
        let (out, w, _) = turned(&halves(48, 48), 48, 48, 0.0, 4.0).unwrap();
        assert_eq!(at(&out, w, 0, 0)[3], 0, "the corner is cut");
        assert_eq!(at(&out, w, 47, 47)[3], 0, "every corner is cut");
        assert_eq!(
            at(&out, w, 4, 0)[3],
            255,
            "the edge is whole past the radius"
        );
        assert_eq!(at(&out, w, 24, 24)[3], 255);
        let (plain, ..) = turned(&halves(48, 48), 48, 48, 0.0, 0.0).unwrap();
        assert_eq!(at(&plain, w, 0, 0)[3], 255, "no radius, no cut");
    }

    #[test]
    fn a_turned_thumbnail_copy_keeps_the_rounded_corners() {
        // Four 8px corners each lose (1 - pi/4) of an 8px square: ~55px of
        // coverage in all, that the turn does not give back.
        let coverage = |radius| {
            let (out, ..) = turned(&halves(64, 64), 64, 64, -6.0, radius).unwrap();
            out.chunks(4).map(|p| u32::from(p[3])).sum::<u32>() as f32 / 255.0
        };
        let lost = coverage(0.0) - coverage(8.0);
        assert!((lost - 55.0).abs() < 8.0, "lost {lost} px of coverage");
    }

    #[test]
    fn the_radius_follows_the_bitmap_scale() {
        // 4 logical px on a 96px square drawn from a 192px bitmap: 8 source px.
        assert_eq!(corner_radius(4.0, 96.0, 192.0), 8.0);
    }
}
