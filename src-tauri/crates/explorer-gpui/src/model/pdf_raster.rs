//! PDF documents out of process (the WebView's `PdfPreview.svelte` draws
//! them with PDF.js in a worker). A PDF is untrusted input whose parse and
//! rasterisation have no complete in-process bound, so the shell never
//! opens one itself: the helper child (`model::svg_raster`, under its hard
//! limits) reads the bytes with hayro, a pure-Rust renderer, and answers
//! over `model::raster_ipc`. Two requests, each with the document's bytes
//! (the platform's bounded read, at most [`MAX_PDF_BYTES`]):
//!
//! - [`InfoJob`]: the page count and each page's size in PDF units (one
//!   unit is one CSS pixel at 100%, as PDF.js's scale 1 viewport);
//! - [`PageJob`]: one page drawn at a scale, at most a side, with its link
//!   annotations: a page number, a URL (only `http`, `https` and `mailto`
//!   are ever opened, `domain::pdf_view::safe_link`), or an internal
//!   destination that does not resolve to a page.
//!
//! Pages are drawn one at a time, lazily: the viewer asks for the page it
//! shows, never the whole document.

use std::io::Read;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::model::raster_ipc::{self, Answer, Malformed};
use crate::model::svg_raster::Ask;
use crate::model::svg_worker::{Exchange, Lane};

/// The platform's PDF read bound (`files::pdf_preview`).
pub const MAX_PDF_BYTES: u64 = 64 * 1024 * 1024;
/// The most pages whose sizes an answer carries.
pub const MAX_PAGES: u32 = 100_000;
/// The most links a page's answer carries.
pub const MAX_LINKS: usize = 512;
/// The longest URL kept (longer ones are not links).
pub const MAX_URL: usize = 2048;
/// The most device pixels per PDF unit a page is drawn at.
pub const MAX_SCALE: f32 = 16.0;

/// The sides a page is drawn at, largest first: a child that dies at its
/// memory limit draws it again smaller.
pub const PAGE_SIDES: [u32; 3] = [4096, 2048, 1024];

/// A page's size in PDF units, rotation applied.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

/// What a document holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Info {
    pub pages: Vec<PageSize>,
}

/// Where a link goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LinkTarget {
    /// A page of this document (0-based).
    Page(u32),
    /// An external URL, unchecked (the viewer opens only safe ones).
    Url(String),
    /// An internal destination that names no page.
    Unresolved,
}

/// A link annotation: its box in PDF units from the page's top left.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub rect: [f32; 4],
    pub target: LinkTarget,
}

/// A drawn page: BGRA pixels and its links.
#[derive(Clone)]
pub struct Page {
    pub frame: image::Frame,
    pub links: Vec<Link>,
}

/// A page request: which page, at what scale, at most how many pixels a
/// side.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PageRequest {
    pub index: u32,
    pub scale: f32,
    pub max_side: u32,
    pub inks: Option<Inks>,
}

/// The theme's colours for a page, RGB: black is drawn as `text`, white as
/// `paper` and other colours between them in their own hue. Pictures keep
/// theirs (#2566).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inks {
    pub text: [u8; 3],
    pub paper: [u8; 3],
}

impl Inks {
    pub fn apply(&self, rgb: [u8; 3]) -> [u8; 3] {
        let [r, g, b] = rgb.map(f32::from);
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        let light = luma / 255.0;
        std::array::from_fn(|i| {
            let grey = f32::from(self.text[i]) * (1.0 - light) + f32::from(self.paper[i]) * light;
            (grey + f32::from(rgb[i]) - luma).round().clamp(0.0, 255.0) as u8
        })
    }
}

impl PageRequest {
    /// Whether the child draws it.
    pub fn in_bounds(&self) -> bool {
        self.scale > 0.0 && self.scale <= MAX_SCALE && (1..=PAGE_SIDES[0]).contains(&self.max_side)
    }
}

impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Page")
            .field("size", &self.frame.buffer().dimensions())
            .field("links", &self.links)
            .finish()
    }
}

// ── The parent's side ─────────────────────────────────────────────────────

/// Asks for a document's page sizes.
pub struct InfoJob(pub Arc<Vec<u8>>);

impl Exchange for InfoJob {
    fn lane(&self) -> Lane {
        Lane::Document
    }

    type Answer = Result<Info, String>;

    fn sides(&self) -> &[u32] {
        &[1]
    }

    fn ask(&self, _: u32) -> (Ask, &[u8]) {
        (Ask::PdfInfo, &self.0)
    }

    fn read(&self, input: &mut dyn Read, _: u32) -> Result<Option<Self::Answer>, Malformed> {
        read_info(input).map(Some)
    }
}

/// Asks for one page drawn at `scale` device pixels per PDF unit.
pub struct PageJob {
    pub bytes: Arc<Vec<u8>>,
    pub index: u32,
    pub scale: f32,
    pub inks: Option<Inks>,
}

impl Exchange for PageJob {
    fn lane(&self) -> Lane {
        Lane::Document
    }

    type Answer = Result<Page, String>;

    fn sides(&self) -> &[u32] {
        &PAGE_SIDES
    }

    fn ask(&self, max_side: u32) -> (Ask, &[u8]) {
        let request = PageRequest {
            index: self.index,
            scale: self.scale,
            max_side,
            inks: self.inks,
        };
        (Ask::PdfPage(request), &self.bytes)
    }

    fn read(&self, input: &mut dyn Read, side: u32) -> Result<Option<Self::Answer>, Malformed> {
        read_page(input, side).map(Some)
    }
}

/// An info answer: at least one page, each of a size the viewer can lay out
/// (positive and finite).
fn read_info(input: &mut dyn Read) -> Result<Result<Info, String>, Malformed> {
    let side = |v: f32| v > 0.0 && v.is_finite();
    let answer = raster_ipc::read_answer(input, 0, |info: &Info, _| {
        (1..=MAX_PAGES as usize).contains(&info.pages.len())
            && info.pages.iter().all(|p| side(p.width) && side(p.height))
    })?;
    Ok(answer.map(|(info, _)| info))
}

/// A drawn page as it is answered.
pub fn page_answer(page: Result<Page, String>) -> Answer<Vec<Link>> {
    page.map(|page| (page.links, vec![page.frame]))
}

/// A page answer to a request for at most `side` pixels a side.
fn read_page(input: &mut dyn Read, side: u32) -> Result<Result<Page, String>, Malformed> {
    let link = |link: &Link| {
        link.rect.iter().all(|v| v.is_finite())
            && !matches!(&link.target, LinkTarget::Url(url) if url.len() > MAX_URL)
    };
    let answer = raster_ipc::read_answer(input, side, |links: &Vec<Link>, frames| {
        frames.len() == 1 && links.len() <= MAX_LINKS && links.iter().all(link)
    })?;
    match answer {
        Ok((links, mut frames)) => {
            let frame = frames.pop().ok_or(Malformed)?;
            Ok(Ok(Page { frame, links }))
        }
        Err(message) => Ok(Err(message)),
    }
}

/// `links` with every page target past a `pages`-page document made
/// unresolved: the parent never trusts the child's page numbers.
pub fn checked_links(links: Vec<Link>, pages: u32) -> Vec<Link> {
    links
        .into_iter()
        .map(|link| match link.target {
            LinkTarget::Page(index) if index >= pages => Link {
                target: LinkTarget::Unresolved,
                ..link
            },
            _ => link,
        })
        .collect()
}

// ── The child's side ──────────────────────────────────────────────────────

/// What the child says about a document it cannot open.
fn load_error(e: hayro::hayro_syntax::LoadPdfError) -> String {
    match e {
        hayro::hayro_syntax::LoadPdfError::Decryption(_) => "The PDF is encrypted.".into(),
        hayro::hayro_syntax::LoadPdfError::Invalid => "Invalid PDF structure.".into(),
    }
}

fn open(bytes: &[u8]) -> Result<hayro::hayro_syntax::Pdf, String> {
    let pdf = hayro::hayro_syntax::Pdf::new(bytes.to_vec()).map_err(load_error)?;
    if pdf.pages().is_empty() {
        return Err("The PDF has no pages.".into());
    }
    Ok(pdf)
}

/// The document's page sizes (child only).
pub fn info(bytes: &[u8]) -> Result<Info, String> {
    let pdf = open(bytes)?;
    let pages = pdf
        .pages()
        .iter()
        .take(MAX_PAGES as usize)
        .map(|page| {
            let (width, height) = page.render_dimensions();
            PageSize { width, height }
        })
        .collect();
    Ok(Info { pages })
}

/// The pixel size page `size` is drawn at for `scale`, within `max_side`
/// a side: the scale is lowered, never the aspect changed.
pub fn page_pixels(size: PageSize, scale: f32, max_side: u32) -> (u32, u32, f32) {
    let longest = size.width.max(size.height);
    let scale = scale.min(max_side as f32 / longest).max(f32::MIN_POSITIVE);
    let w = ((size.width * scale).round() as u32).clamp(1, max_side);
    let h = ((size.height * scale).round() as u32).clamp(1, max_side);
    (w, h, scale)
}

/// Draws page `request.index` of the document `bytes` (child only).
pub fn page(request: &PageRequest, bytes: &[u8]) -> Result<Page, String> {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::{PixmapSettings, RenderCache, RenderSettings};

    let pdf = open(bytes)?;
    let pages = pdf.pages();
    let page = pages
        .get(request.index as usize)
        .ok_or_else(|| "The PDF has no such page.".to_string())?;
    let (width, height) = page.render_dimensions();
    let (w, h, _) = page_pixels(PageSize { width, height }, request.scale, request.max_side);
    // The exact pixel size asked for, whatever the rounding.
    let settings = PixmapSettings {
        x_scale: w as f32 / width,
        y_scale: h as f32 / height,
        bg_color: hayro::vello_cpu::color::palette::css::WHITE,
    };
    let cache = RenderCache::new();
    let pixmap = hayro::render(
        page,
        &cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &settings,
    );
    let (pw, ph) = (pixmap.width() as u32, pixmap.height() as u32);
    let mut pixels = pixmap.data_as_u8_slice().to_vec();
    if let Some(inks) = request.inks {
        let scale = (
            f64::from(w) / f64::from(width),
            f64::from(h) / f64::from(height),
        );
        recolour(&mut pixels, pw as usize, inks, &pictures(page, scale));
    }
    let frame = raster_ipc::bgra_frame(pw, ph, pixels).ok_or("The page could not be drawn.")?;
    Ok(Page {
        frame,
        links: links(&pdf, page),
    })
}

/// `pixels` (RGBA rows of `width`) in `inks`, but where a picture is. The
/// page is drawn on white, so every pixel is opaque.
fn recolour(pixels: &mut [u8], width: usize, inks: Inks, pictures: &[hayro::kurbo::Rect]) {
    let mut last = ([255; 3], inks.apply([255; 3]));
    for (y, row) in pixels.chunks_exact_mut(width.max(1) * 4).enumerate() {
        let y = y as f64 + 0.5;
        let across: Vec<(f64, f64)> = (pictures.iter())
            .filter(|r| r.y0 <= y && y < r.y1)
            .map(|r| (r.x0, r.x1))
            .collect();
        for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x = x as f64 + 0.5;
            if across.iter().any(|(x0, x1)| *x0 <= x && x < *x1) {
                continue;
            }
            let rgb = [px[0], px[1], px[2]];
            if last.0 != rgb {
                last = (rgb, inks.apply(rgb));
            }
            px[..3].copy_from_slice(&last.1);
        }
    }
}

/// The boxes of the page's pictures, in pixels of a page drawn at `scale`.
fn pictures(
    page: &hayro::hayro_syntax::page::Page<'_>,
    scale: (f64, f64),
) -> Vec<hayro::kurbo::Rect> {
    use hayro::hayro_interpret::{
        interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image,
        ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask,
    };
    use hayro::kurbo::{Affine, BezPath, Rect, Shape as _};

    /// Notes where pictures land, within the clips around them.
    struct Finder {
        clips: Vec<Rect>,
        found: Vec<Rect>,
    }
    impl<'a> Device<'a> for Finder {
        fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
        fn push_clip_path(&mut self, clip: &ClipPath) {
            let last = *self.clips.last().expect("the page's own");
            let clip = clip.path.bounding_box();
            self.clips.push(last.intersect(clip));
        }
        fn push_transparency_group(
            &mut self,
            _: f32,
            _: Option<SoftMask<'a>>,
            _: BlendMode,
            _: bool,
            _: bool,
        ) {
        }
        fn draw_glyph_run(
            &mut self,
            _: &hayro::hayro_interpret::font::GlyphRun<'_, 'a>,
            _: DrawProps<'a>,
            _: &DrawMode,
        ) {
        }
        fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
            // A stencil is ink in the page's own colour, not a picture.
            if let Image::Raster(_) = image {
                let own = Rect::new(0.0, 0.0, image.width().into(), image.height().into());
                // The pixels it covers in part are its own too.
                let at = props.transform.transform_rect_bbox(own).inflate(0.5, 0.5);
                let seen = at.intersect(*self.clips.last().expect("the page's own"));
                if seen.area() > 0.0 {
                    self.found.push(seen);
                }
            }
        }
        fn pop_clip(&mut self) {
            if self.clips.len() > 1 {
                self.clips.pop();
            }
        }
        fn pop_transparency_group(&mut self) {}
    }

    let (width, height) = page.render_dimensions();
    let whole = Rect::new(
        0.0,
        0.0,
        f64::from(width) * scale.0,
        f64::from(height) * scale.1,
    );
    let cache = InterpreterCache::new();
    let transform = Affine::scale_non_uniform(scale.0, scale.1)
        * Affine::new(page.initial_transform(true).as_coeffs());
    let settings = InterpreterSettings::default();
    let mut context = Context::new(transform, whole, &cache, page.xref(), settings);
    let mut finder = Finder {
        clips: vec![whole],
        found: Vec::new(),
    };
    interpret_page(page, &mut context, &mut finder);
    finder.found
}

/// The page's link annotations, in PDF units from its top left.
fn links(pdf: &hayro::hayro_syntax::Pdf, page: &hayro::hayro_syntax::page::Page<'_>) -> Vec<Link> {
    use hayro::hayro_syntax::object::{Array, Dict, Name};
    let Some(annots) = page.raw().get::<Array<'_>>(b"Annots") else {
        return Vec::new();
    };
    let [a, b, c, d, e, f] = page.initial_transform(true).as_coeffs();
    let map = |x: f64, y: f64| (a * x + c * y + e, b * x + d * y + f);
    let mut out = Vec::new();
    for annot in annots.iter::<Dict<'_>>().take(MAX_LINKS * 4) {
        if out.len() == MAX_LINKS {
            break;
        }
        if annot.get::<Name<'_>>(b"Subtype").as_deref() != Some(b"Link".as_slice()) {
            continue;
        }
        let Some(rect) = annot.get::<Array<'_>>(b"Rect") else {
            continue;
        };
        let v: Vec<f64> = rect.iter::<f32>().take(4).map(f64::from).collect();
        let [x0, y0, x1, y1] = v[..] else {
            continue;
        };
        let corners = [map(x0, y0), map(x1, y0), map(x0, y1), map(x1, y1)];
        let left = corners.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
        let right = corners
            .iter()
            .map(|p| p.0)
            .fold(f64::NEG_INFINITY, f64::max);
        let top = corners.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let bottom = corners
            .iter()
            .map(|p| p.1)
            .fold(f64::NEG_INFINITY, f64::max);
        let r = [
            left as f32,
            top as f32,
            (right - left) as f32,
            (bottom - top) as f32,
        ];
        if !r.iter().all(|v| v.is_finite()) || r[2] <= 0.0 || r[3] <= 0.0 {
            continue;
        }
        let target = match annot.get::<Dict<'_>>(b"A") {
            Some(action) => match action.get::<Name<'_>>(b"S").as_deref() {
                Some(b"URI") => match action.get::<hayro::hayro_syntax::object::String<'_>>(b"URI")
                {
                    Some(uri) if uri.len() <= MAX_URL => {
                        let url = std::string::String::from_utf8_lossy(&uri);
                        LinkTarget::Url(raster_ipc::cut(&url, MAX_URL).into())
                    }
                    _ => continue,
                },
                Some(b"GoTo") => destination(pdf, &action, b"D", 0),
                _ => continue,
            },
            None if annot.contains_key(b"Dest") => destination(pdf, &annot, b"Dest", 0),
            None => continue,
        };
        out.push(Link { rect: r, target });
    }
    out
}

/// The page an explicit destination's first entry names: a page object,
/// or a page number.
fn page_of(
    pdf: &hayro::hayro_syntax::Pdf,
    first: Option<hayro::hayro_syntax::object::MaybeRef<hayro::hayro_syntax::object::Object<'_>>>,
) -> LinkTarget {
    use hayro::hayro_syntax::object::{MaybeRef, Object};
    let pages = pdf.pages();
    let index = match first {
        Some(MaybeRef::Ref(target)) => pages.iter().position(|page| {
            page.raw().obj_id().is_some_and(|id| {
                (id.obj_number, id.gen_number) == (target.obj_number, target.gen_number)
            })
        }),
        Some(MaybeRef::NotRef(Object::Number(n))) => {
            let n = n.as_f64();
            (n >= 0.0 && (n as usize) < pages.len()).then_some(n as usize)
        }
        _ => None,
    };
    index.map_or(LinkTarget::Unresolved, |i| LinkTarget::Page(i as u32))
}

/// The page that `dict[key]` names: an explicit destination
/// (`[page /Fit …]`), or a name looked up in the catalog's `Dests` or its
/// `Names` tree, whose value is the array or a dictionary holding it as
/// `D`. Bounded in depth.
fn destination(
    pdf: &hayro::hayro_syntax::Pdf,
    dict: &hayro::hayro_syntax::object::Dict<'_>,
    key: &[u8],
    depth: u8,
) -> LinkTarget {
    use hayro::hayro_syntax::object::{Array, Dict, Name, Object, String as PdfString};
    if depth > 4 {
        return LinkTarget::Unresolved;
    }
    if let Some(array) = dict.get::<Array<'_>>(key) {
        return page_of(pdf, array.raw_iter().next());
    }
    let catalog = || pdf.xref().get::<Dict<'_>>(pdf.xref().root_id());
    let named = if let Some(name) = dict.get::<Name<'_>>(key) {
        catalog()
            .and_then(|c| c.get::<Dict<'_>>(b"Dests"))
            .and_then(|dests| lookup(&dests, &name))
    } else if let Some(name) = dict.get::<PdfString<'_>>(key) {
        catalog()
            .and_then(|c| c.get::<Dict<'_>>(b"Names"))
            .and_then(|names| names.get::<Dict<'_>>(b"Dests"))
            .and_then(|tree| name_tree(&tree, &name, 0))
    } else {
        None
    };
    match named {
        Some(Object::Array(array)) => page_of(pdf, array.raw_iter().next()),
        Some(Object::Dict(wrapped)) => destination(pdf, &wrapped, b"D", depth + 1),
        _ => LinkTarget::Unresolved,
    }
}

fn lookup<'a>(
    dests: &hayro::hayro_syntax::object::Dict<'a>,
    name: &[u8],
) -> Option<hayro::hayro_syntax::object::Object<'a>> {
    dests.get::<hayro::hayro_syntax::object::Object<'a>>(name)
}

/// `name` in a name tree (`Names` pairs, `Kids` subtrees), bounded.
fn name_tree<'a>(
    node: &hayro::hayro_syntax::object::Dict<'a>,
    name: &[u8],
    depth: u8,
) -> Option<hayro::hayro_syntax::object::Object<'a>> {
    use hayro::hayro_syntax::object::{Array, Dict, Object};
    if depth > 16 {
        return None;
    }
    if let Some(pairs) = node.get::<Array<'a>>(b"Names") {
        let mut items = pairs.iter::<Object<'a>>().take(2 * 4096);
        while let (Some(key), Some(value)) = (items.next(), items.next()) {
            if let Object::String(key) = key {
                if key.as_ref() == name {
                    return Some(value);
                }
            }
        }
    }
    let kids = node.get::<Array<'a>>(b"Kids")?;
    kids.iter::<Dict<'a>>()
        .take(4096)
        .find_map(|kid| name_tree(&kid, name, depth + 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const LANDMARKS: &[u8] =
        include_bytes!("../../../../../src/lib/api/fixtures/preview-landmarks.pdf");

    fn centre(page: &Page) -> [u8; 4] {
        let (w, h) = page.frame.buffer().dimensions();
        let p = page.frame.buffer().get_pixel(w / 2, h / 2).0;
        // BGRA back to RGBA.
        [p[2], p[1], p[0], p[3]]
    }

    fn draw(bytes: &[u8], index: u32, scale: f32) -> Page {
        let request = PageRequest {
            index,
            scale,
            max_side: 4096,
            inks: None,
        };
        page(&request, bytes).unwrap()
    }

    #[test]
    fn the_fixture_pages_have_their_sizes_and_centre_colours() {
        let info = info(LANDMARKS).unwrap();
        assert_eq!(
            info.pages,
            [(600., 800.), (800., 600.), (500., 700.)]
                .map(|(width, height)| PageSize { width, height })
        );
        assert_eq!(centre(&draw(LANDMARKS, 0, 0.5)), [255, 0, 0, 255]);
        assert_eq!(centre(&draw(LANDMARKS, 1, 0.5)), [153, 0, 204, 255]);
        assert_eq!(centre(&draw(LANDMARKS, 2, 0.5)), [255, 128, 0, 255]);
        let page = draw(LANDMARKS, 0, 0.5);
        assert_eq!(page.frame.buffer().dimensions(), (300, 400));
    }

    #[test]
    fn links_carry_their_box_from_the_top_left_and_their_target() {
        let page = draw(LANDMARKS, 0, 1.0);
        assert_eq!(
            page.links,
            [
                Link {
                    rect: [50., 600., 190., 25.],
                    target: LinkTarget::Page(1)
                },
                Link {
                    rect: [50., 640., 200., 25.],
                    target: LinkTarget::Url("https://example.com/pdf-proof".into())
                },
            ]
        );
        // A destination naming no page (the font object).
        let broken = String::from_utf8_lossy(LANDMARKS).replace("/Dest [5 0 R", "/Dest [9 0 R");
        let page = draw(broken.as_bytes(), 0, 1.0);
        assert_eq!(page.links[0].target, LinkTarget::Unresolved);
        assert!(draw(LANDMARKS, 1, 1.0).links.is_empty());
    }

    /// #2566: a page is drawn in the theme's inks, but its pictures keep
    /// their own colours.
    #[test]
    fn inks_colour_the_page_and_leave_its_pictures() {
        let content = "0 g 0 0 100 50 re f q 40 0 0 40 50 55 cm /P Do Q";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R \
             /Resources << /XObject << /P 5 0 R >> >> >>"
                .into(),
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ),
            "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 \
             /ColorSpace /DeviceRGB /Filter /ASCIIHexDecode /Length 7 >>\nstream\n\
             FFFFFF>\nendstream"
                .into(),
        ];
        let mut pdf = "%PDF-1.7\n".to_string();
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
        }
        let xref = pdf.len();
        pdf += "xref\n0 6\n0000000000 65535 f \n";
        for offset in offsets {
            pdf += &format!("{offset:010} 00000 n \n");
        }
        pdf += &format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n");
        let inks = Inks {
            text: [230, 220, 210],
            paper: [20, 25, 30],
        };
        let request = |inks| PageRequest {
            index: 0,
            scale: 2.0,
            max_side: 1024,
            inks,
        };
        let at = |page: &Page, x: u32, y: u32| {
            let p = page.frame.buffer().get_pixel(x * 2, y * 2).0;
            [p[2], p[1], p[0]]
        };
        let own = page(&request(None), pdf.as_bytes()).unwrap();
        assert_eq!([at(&own, 10, 10), at(&own, 10, 90)], [[255; 3], [0; 3]]);
        let themed = page(&request(Some(inks)), pdf.as_bytes()).unwrap();
        assert_eq!(at(&themed, 10, 10), inks.paper);
        assert_eq!(at(&themed, 10, 90), inks.text);
        assert_eq!(at(&themed, 70, 25), [255; 3], "the picture");
        assert_eq!(at(&themed, 95, 25), inks.paper, "beside it");
        // A colour keeps its hue, and its contrast with the paper.
        let [r, g, b] = inks.apply([0, 0, 238]);
        assert!(b > r && b > g && r > 100, "a link: {r},{g},{b}");
    }

    #[test]
    fn a_broken_document_and_a_missing_page_are_errors() {
        assert_eq!(
            info(b"broken document"),
            Err("Invalid PDF structure.".into())
        );
        let missing = PageRequest {
            index: 3,
            scale: 1.0,
            max_side: 1024,
            inks: None,
        };
        assert!(page(&missing, LANDMARKS).is_err());
    }

    #[test]
    fn a_page_is_drawn_within_its_side_at_its_aspect() {
        let size = PageSize {
            width: 600.,
            height: 800.,
        };
        assert_eq!(page_pixels(size, 1.0, 4096), (600, 800, 1.0));
        let (w, h, scale) = page_pixels(size, 16.0, 1024);
        assert_eq!((w, h), (768, 1024));
        assert!((scale - 1.28).abs() < 1e-4);
        let request = PageRequest {
            index: 0,
            scale: 16.0,
            max_side: 1024,
            inks: None,
        };
        let page = page(&request, LANDMARKS).unwrap();
        assert_eq!(page.frame.buffer().dimensions(), (768, 1024));
    }

    fn info_bytes(answer: Answer<Info>) -> Vec<u8> {
        let mut out = Vec::new();
        raster_ipc::write_answer(&mut out, answer).unwrap();
        out
    }

    fn page_bytes(page: Page) -> Vec<u8> {
        let mut out = Vec::new();
        raster_ipc::write_answer(&mut out, page_answer(Ok(page))).unwrap();
        out
    }

    #[test]
    fn answers_round_trip_and_anything_else_is_refused() {
        let info = Info {
            pages: vec![PageSize {
                width: 1.,
                height: 2.,
            }],
        };
        let out = info_bytes(Ok((info.clone(), Vec::new())));
        assert_eq!(read_info(&mut Cursor::new(&out)).unwrap(), Ok(info));
        let mut long = out.clone();
        long.push(0);
        assert!(
            read_info(&mut Cursor::new(&long)).is_err(),
            "bytes after it"
        );
        let out = info_bytes(Err("x".repeat(1000)));
        assert_eq!(
            read_info(&mut Cursor::new(&out)).unwrap(),
            Err("x".repeat(raster_ipc::MAX_MESSAGE))
        );
        let page_ok = draw(LANDMARKS, 0, 0.1);
        let out = page_bytes(page_ok.clone());
        let read = read_page(&mut Cursor::new(&out), 4096).unwrap().unwrap();
        assert_eq!(read.links, page_ok.links);
        assert_eq!(
            read.frame.buffer().as_raw(),
            page_ok.frame.buffer().as_raw()
        );
        assert!(
            read_page(&mut Cursor::new(&out), 10).is_err(),
            "wider than asked for"
        );
        assert!(read_page(&mut Cursor::new([0xAB; 64]), 4096).is_err());
        let none = info_bytes(Ok((Info { pages: Vec::new() }, Vec::new())));
        assert!(read_info(&mut Cursor::new(&none)).is_err(), "no pages");
    }

    #[test]
    fn a_page_answers_links_are_bounded() {
        let link = |rect, target| Link { rect, target };
        let read = |links: Vec<Link>| {
            let frame = image::Frame::new(image::RgbaImage::new(1, 1));
            read_page(&mut Cursor::new(page_bytes(Page { frame, links })), 16)
        };
        let fine = link([1., 2., 3., 4.], LinkTarget::Page(0));
        let at = read(vec![fine.clone(); MAX_LINKS]).unwrap();
        assert_eq!(at.unwrap().links.len(), MAX_LINKS);
        assert!(
            read(vec![fine; MAX_LINKS + 1]).is_err(),
            "one link past the limit"
        );
        let url = |len| link([0.; 4], LinkTarget::Url("x".repeat(len)));
        assert!(read(vec![url(MAX_URL)]).is_ok());
        assert!(read(vec![url(MAX_URL + 1)]).is_err());
        let endless = link([0., 0., f32::INFINITY, 1.], LinkTarget::Unresolved);
        assert!(read(vec![endless]).is_err());
    }

    #[test]
    fn page_sizes_must_be_positive_and_finite() {
        let info = |width: f32, height: f32| {
            let pages = vec![PageSize { width, height }];
            let out = info_bytes(Ok((Info { pages }, Vec::new())));
            read_info(&mut Cursor::new(out))
        };
        assert!(info(40., 50.).is_ok());
        for (w, h) in [
            (0., 50.),
            (40., 0.),
            (-40., 50.),
            (40., -50.),
            (f32::NAN, 50.),
            (40., f32::INFINITY),
        ] {
            assert!(info(w, h).is_err(), "{w}x{h}");
        }
        // A number past `f32`'s range reads as infinite.
        let mut past = Vec::new();
        let head = br#"{"body":{"Ok":{"pages":[{"width":1e300,"height":1}]}},"frames":[]}"#;
        past.extend((head.len() as u64).to_le_bytes());
        past.extend(head);
        assert!(read_info(&mut Cursor::new(past)).is_err());
    }

    #[test]
    fn links_to_pages_past_the_end_are_unresolved() {
        let link = |target| Link {
            rect: [0., 0., 1., 1.],
            target,
        };
        let checked = checked_links(
            vec![
                link(LinkTarget::Page(0)),
                link(LinkTarget::Page(2)),
                link(LinkTarget::Page(3)),
                link(LinkTarget::Page(u32::MAX)),
                link(LinkTarget::Url("https://x".into())),
            ],
            3,
        );
        let targets: Vec<_> = checked.into_iter().map(|l| l.target).collect();
        assert_eq!(
            targets,
            [
                LinkTarget::Page(0),
                LinkTarget::Page(2),
                LinkTarget::Unresolved,
                LinkTarget::Unresolved,
                LinkTarget::Url("https://x".into()),
            ]
        );
    }

    #[test]
    fn a_page_request_is_refused_outside_its_bounds() {
        let within = |scale: f32, max_side: u32| {
            let request = PageRequest {
                index: 0,
                scale,
                max_side,
                inks: None,
            };
            request.in_bounds()
        };
        assert!(within(1.0, 1024));
        for (scale, side) in [
            (0.0, 1024),
            (f32::NAN, 1024),
            (100.0, 1024),
            (1.0, 0),
            (1.0, 9000),
        ] {
            assert!(!within(scale, side), "{scale} {side}");
        }
    }
}
