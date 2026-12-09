//! PDF documents out of process (the WebView's `PdfPreview.svelte` draws
//! them with PDF.js in a worker). A PDF is untrusted input whose parse and
//! rasterisation have no complete in-process bound, so the shell never
//! opens one itself: the helper child (`model::svg_raster`, under its hard
//! limits) reads the bytes with hayro, a pure-Rust renderer, and answers in
//! this module's protocol. Two requests, each with the document's bytes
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

use std::io::{self, Read, Write};
use std::sync::Arc;

use crate::model::svg_raster::{wire, Malformed};
use crate::model::svg_worker::{Exchange, Lane};

pub const INFO_REQUEST: &[u8; 8] = b"TEPDFI1\0";
pub const PAGE_REQUEST: &[u8; 8] = b"TEPDFP1\0";
const INFO_RESPONSE: &[u8; 8] = b"TEPDFIR1";
const PAGE_RESPONSE: &[u8; 8] = b"TEPDFPR1";

/// The platform's PDF read bound (`files::pdf_preview`).
pub const MAX_PDF_BYTES: u64 = 64 * 1024 * 1024;
/// The most pages whose sizes an answer carries.
pub const MAX_PAGES: u32 = 100_000;
/// The most links a page's answer carries.
pub const MAX_LINKS: usize = 512;
/// The longest URL kept (longer ones are not links).
pub const MAX_URL: usize = 2048;
/// The longest error message.
const MAX_MESSAGE: usize = 256;
/// The most device pixels per PDF unit a page is drawn at.
pub const MAX_SCALE: f32 = 16.0;

/// The sides a page is drawn at, largest first: a child that dies at its
/// memory limit draws it again smaller.
pub const PAGE_SIDES: [u32; 3] = [4096, 2048, 1024];

/// A page's size in PDF units, rotation applied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

/// What a document holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub pages: Vec<PageSize>,
}

/// Where a link goes.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkTarget {
    /// A page of this document (0-based).
    Page(u32),
    /// An external URL, unchecked (the viewer opens only safe ones).
    Url(String),
    /// An internal destination that names no page.
    Unresolved,
}

/// A link annotation: its box in PDF units from the page's top left.
#[derive(Debug, Clone, PartialEq)]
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
#[derive(Debug, Clone, PartialEq)]
pub struct PageRequest {
    pub index: u32,
    pub scale: f32,
    pub max_side: u32,
    pub bytes: Vec<u8>,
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

    fn write(&self, out: &mut dyn Write, _: u32) -> io::Result<()> {
        let mut out = out;
        out.write_all(INFO_REQUEST)?;
        wire::put_bytes(&mut out, &self.0)?;
        out.flush()
    }

    fn read(&self, input: &mut dyn Read, _: u32) -> Result<Option<Self::Answer>, Malformed> {
        let mut input = input;
        read_info(&mut input).map(Some)
    }
}

/// Asks for one page drawn at `scale` device pixels per PDF unit.
pub struct PageJob {
    pub bytes: Arc<Vec<u8>>,
    pub index: u32,
    pub scale: f32,
}

impl Exchange for PageJob {
    fn lane(&self) -> Lane {
        Lane::Document
    }

    type Answer = Result<Page, String>;

    fn sides(&self) -> &[u32] {
        &PAGE_SIDES
    }

    fn write(&self, out: &mut dyn Write, side: u32) -> io::Result<()> {
        let mut out = out;
        out.write_all(PAGE_REQUEST)?;
        out.write_all(&self.index.to_le_bytes())?;
        out.write_all(&self.scale.to_bits().to_le_bytes())?;
        out.write_all(&side.to_le_bytes())?;
        wire::put_bytes(&mut out, &self.bytes)?;
        out.flush()
    }

    fn read(&self, input: &mut dyn Read, side: u32) -> Result<Option<Self::Answer>, Malformed> {
        let mut input = input;
        read_page(&mut input, side).map(Some)
    }
}

// ── The protocol ──────────────────────────────────────────────────────────

/// An info request after its tag: the bytes.
pub fn read_info_request(input: &mut impl Read) -> Result<Vec<u8>, Malformed> {
    wire::bytes(input, MAX_PDF_BYTES)
}

/// A page request after its tag.
pub fn read_page_request(input: &mut impl Read) -> Result<PageRequest, Malformed> {
    let index = wire::u32(input)?;
    let scale = wire::f32(input)?;
    let max_side = wire::u32(input)?;
    if !(scale > 0.0 && scale <= MAX_SCALE) || max_side == 0 || max_side > PAGE_SIDES[0] {
        return Err(Malformed);
    }
    let bytes = wire::bytes(input, MAX_PDF_BYTES)?;
    Ok(PageRequest {
        index,
        scale,
        max_side,
        bytes,
    })
}

fn put_error(out: &mut impl Write, message: &str) -> io::Result<()> {
    out.write_all(&[1])?;
    wire::put_text(out, message, MAX_MESSAGE)
}

pub fn write_info(out: &mut impl Write, info: &Result<Info, String>) -> io::Result<()> {
    out.write_all(INFO_RESPONSE)?;
    match info {
        Ok(info) => {
            out.write_all(&[0])?;
            let count = info.pages.len().min(MAX_PAGES as usize);
            out.write_all(&(count as u32).to_le_bytes())?;
            for page in &info.pages[..count] {
                out.write_all(&page.width.to_bits().to_le_bytes())?;
                out.write_all(&page.height.to_bits().to_le_bytes())?;
            }
        }
        Err(message) => put_error(out, message)?,
    }
    out.flush()
}

/// An error message, or the answer `ok` reads.
fn status<T>(
    input: &mut impl Read,
    ok: impl FnOnce(&mut dyn Read) -> Result<T, Malformed>,
) -> Result<Result<T, String>, Malformed> {
    let answer = match wire::u8(input)? {
        0 => Ok(ok(input)?),
        1 => Err(wire::text(input, MAX_MESSAGE as u64)?),
        _ => return Err(Malformed),
    };
    wire::end(input)?;
    Ok(answer)
}

/// A page size the viewer can lay out: positive and finite.
fn size(input: &mut dyn Read) -> Result<PageSize, Malformed> {
    let mut input = input;
    let (width, height) = (wire::f32(&mut input)?, wire::f32(&mut input)?);
    if width > 0.0 && height > 0.0 {
        Ok(PageSize { width, height })
    } else {
        Err(Malformed)
    }
}

pub fn read_info(input: &mut impl Read) -> Result<Result<Info, String>, Malformed> {
    if &wire::tag(input)? != INFO_RESPONSE {
        return Err(Malformed);
    }
    status(input, |mut input| {
        let count = wire::u32(&mut input)?;
        if count == 0 || count > MAX_PAGES {
            return Err(Malformed);
        }
        let pages = (0..count)
            .map(|_| size(&mut input))
            .collect::<Result<_, _>>()?;
        Ok(Info { pages })
    })
}

pub fn write_page(out: &mut impl Write, page: &Result<Page, String>) -> io::Result<()> {
    out.write_all(PAGE_RESPONSE)?;
    match page {
        Ok(page) => {
            out.write_all(&[0])?;
            let links = &page.links[..page.links.len().min(MAX_LINKS)];
            out.write_all(&(links.len() as u32).to_le_bytes())?;
            for link in links {
                for v in link.rect {
                    out.write_all(&v.to_bits().to_le_bytes())?;
                }
                match &link.target {
                    LinkTarget::Page(index) => {
                        out.write_all(&[0])?;
                        out.write_all(&index.to_le_bytes())?;
                    }
                    LinkTarget::Url(url) => {
                        out.write_all(&[1])?;
                        wire::put_text(out, url, MAX_URL)?;
                    }
                    LinkTarget::Unresolved => out.write_all(&[2])?,
                }
            }
            wire::put_frame(out, &page.frame)?;
        }
        Err(message) => put_error(out, message)?,
    }
    out.flush()
}

/// A page answer to a request for at most `side` pixels a side.
pub fn read_page(input: &mut impl Read, side: u32) -> Result<Result<Page, String>, Malformed> {
    if &wire::tag(input)? != PAGE_RESPONSE {
        return Err(Malformed);
    }
    status(input, |mut input| {
        let count = wire::u32(&mut input)? as usize;
        if count > MAX_LINKS {
            return Err(Malformed);
        }
        let mut links = Vec::with_capacity(count);
        for _ in 0..count {
            let mut rect = [0.0; 4];
            for v in &mut rect {
                *v = wire::f32(&mut input)?;
            }
            let target = match wire::u8(&mut input)? {
                0 => LinkTarget::Page(wire::u32(&mut input)?),
                1 => LinkTarget::Url(wire::text(&mut input, MAX_URL as u64)?),
                2 => LinkTarget::Unresolved,
                _ => return Err(Malformed),
            };
            links.push(Link { rect, target });
        }
        let frame = wire::frame(&mut input, side)?;
        Ok(Page { frame, links })
    })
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

/// Draws page `request.index` (child only).
pub fn page(request: &PageRequest) -> Result<Page, String> {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::{PixmapSettings, RenderCache, RenderSettings};

    let pdf = open(&request.bytes)?;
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
    let mut data = pixmap.data_as_u8_slice().to_vec();
    // Opaque (on white) RGBA to BGRA, as GPUI draws.
    for px in data.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(pw, ph, data).ok_or("The page could not be drawn.")?;
    Ok(Page {
        frame: image::Frame::new(buffer),
        links: links(&pdf, page),
    })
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
                        LinkTarget::Url(std::string::String::from_utf8_lossy(&uri).into_owned())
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
        page(&PageRequest {
            index,
            scale,
            max_side: 4096,
            bytes: bytes.to_vec(),
        })
        .unwrap()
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

    #[test]
    fn a_broken_document_and_a_missing_page_are_errors() {
        assert_eq!(
            info(b"broken document"),
            Err("Invalid PDF structure.".into())
        );
        let missing = page(&PageRequest {
            index: 3,
            scale: 1.0,
            max_side: 1024,
            bytes: LANDMARKS.to_vec(),
        });
        assert!(missing.is_err());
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
        let page = page(&PageRequest {
            index: 0,
            scale: 16.0,
            max_side: 1024,
            bytes: LANDMARKS.to_vec(),
        })
        .unwrap();
        assert_eq!(page.frame.buffer().dimensions(), (768, 1024));
    }

    #[test]
    fn answers_round_trip_and_anything_else_is_refused() {
        let info_ok: Result<Info, String> = Ok(Info {
            pages: vec![PageSize {
                width: 1.,
                height: 2.,
            }],
        });
        let mut out = Vec::new();
        write_info(&mut out, &info_ok).unwrap();
        assert_eq!(read_info(&mut Cursor::new(&out)).unwrap(), info_ok);
        let mut long = out.clone();
        long.push(0);
        assert!(
            read_info(&mut Cursor::new(&long)).is_err(),
            "bytes after it"
        );
        let mut out = Vec::new();
        write_info(&mut out, &Err("x".repeat(1000))).unwrap();
        assert_eq!(
            read_info(&mut Cursor::new(&out)).unwrap(),
            Err("x".repeat(MAX_MESSAGE))
        );
        let page_ok = draw(LANDMARKS, 0, 0.1);
        let mut out = Vec::new();
        write_page(&mut out, &Ok(page_ok.clone())).unwrap();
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
        let mut zero = INFO_RESPONSE.to_vec();
        zero.extend([0, 0, 0, 0, 0]);
        assert!(read_info(&mut Cursor::new(&zero)).is_err(), "no pages");
    }

    /// A page answer with `count` links, each to page 0, and a 1x1 frame.
    fn page_answer(count: u32) -> Vec<u8> {
        let mut out = PAGE_RESPONSE.to_vec();
        out.push(0);
        out.extend(count.to_le_bytes());
        for _ in 0..count {
            for v in [1f32, 2., 3., 4.] {
                out.extend(v.to_bits().to_le_bytes());
            }
            out.push(0);
            out.extend(0u32.to_le_bytes());
        }
        let frame = image::Frame::new(image::RgbaImage::new(1, 1));
        wire::put_frame(&mut out, &frame).unwrap();
        out
    }

    #[test]
    fn a_page_answer_carries_at_most_its_links_limit() {
        let at = read_page(&mut Cursor::new(page_answer(MAX_LINKS as u32)), 16).unwrap();
        assert_eq!(at.unwrap().links.len(), MAX_LINKS);
        assert!(
            read_page(&mut Cursor::new(page_answer(MAX_LINKS as u32 + 1)), 16).is_err(),
            "one link past the limit"
        );
    }

    #[test]
    fn page_sizes_must_be_positive_and_finite() {
        let info = |width: f32, height: f32| {
            let mut out = INFO_RESPONSE.to_vec();
            out.push(0);
            out.extend(1u32.to_le_bytes());
            out.extend(width.to_bits().to_le_bytes());
            out.extend(height.to_bits().to_le_bytes());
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
        let request = |scale: f32, side: u32| {
            let mut r = Vec::new();
            r.extend(0u32.to_le_bytes());
            r.extend(scale.to_bits().to_le_bytes());
            r.extend(side.to_le_bytes());
            r.extend(3u64.to_le_bytes());
            r.extend(b"pdf");
            read_page_request(&mut Cursor::new(r))
        };
        assert!(request(1.0, 1024).is_ok());
        for (scale, side) in [
            (0.0, 1024),
            (f32::NAN, 1024),
            (100.0, 1024),
            (1.0, 0),
            (1.0, 9000),
        ] {
            assert!(request(scale, side).is_err(), "{scale} {side}");
        }
        let mut huge = Vec::new();
        huge.extend((MAX_PDF_BYTES + 1).to_le_bytes());
        assert!(read_info_request(&mut Cursor::new(huge)).is_err());
    }
}
