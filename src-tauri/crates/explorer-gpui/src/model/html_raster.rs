//! HTML previews out of process (LB:html-preview-r1; the WebView shows a
//! file's HTML in a sandboxed `srcdoc` frame, `HtmlPreview.svelte`). A
//! file's markup and CSS are untrusted input, so the helper child
//! (`model::svg_raster`, under its hard limits) lays the document out with
//! Blitz (stylo for CSS, taffy for block, flex and grid layout, parley for
//! text) and draws the tiles a preview asks for (`domain::html_tiles`) with
//! vello's CPU renderer; the shell only places the pictures.
//!
//! As the WebView's frame (`sandbox=""` and its CSP: `default-src 'none';
//! style-src 'unsafe-inline'; img-src data:; font-src data:`): no script
//! runs (Blitz has no script engine), nothing is fetched (the child's net
//! provider, [`DataOnly`], answers `data:` pictures and fonts only and
//! refuses every stylesheet, frame document and other URL at once), and the
//! document sees the system's fonts.

use std::io::Read;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::domain::html_tiles::{self, Paint, Selection, Tile, TILE};
use crate::model::raster_ipc::{self, frame_bytes, Answer, Malformed};
use crate::model::svg_raster::Ask;
use crate::model::svg_worker::{Exchange, Lane};
use explorer_platform::thumbnails::MAX_IMAGE_ALLOC_BYTES;

/// The most HTML one request carries: the preview's read limit
/// (`model::preview::read_text`).
pub const MAX_SOURCE_BYTES: u64 = 512 * 1024;
/// The most links an answer carries, the most boxes one link has (a link
/// wrapped over lines has one a line), the longest URL kept (longer ones
/// are not links) and the most selected text returned.
pub const MAX_LINKS: usize = 512;
pub const MAX_LINK_BOXES: usize = 32;
pub const MAX_URL: usize = 2048;
pub const MAX_SELECTED: usize = 1024 * 1024;
/// How far (CSS pixels) and in what steps a selection's point looks for
/// text when it lands between lines.
const SNAP_REACH: i32 = 32;
const SNAP_STEP: i32 = 4;

/// The furthest a selection's point is from the page's origin, CSS pixels.
const MAX_POINT: u32 = 2_000_000;

/// A request: the document, how it is laid out and drawn, and the tiles
/// wanted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// Crosses the wire as the request's document.
    #[serde(skip)]
    pub source: Arc<str>,
    pub paint: Paint,
    pub tiles: Vec<Tile>,
}

impl Request {
    /// Whether the child draws it: within the layout, scale, width and tile
    /// bounds the shell sends within (`domain::html_tiles`).
    pub fn in_bounds(&self) -> bool {
        let Paint {
            width,
            height,
            scale,
            selection,
        } = self.paint;
        let layout = 1..=html_tiles::MAX_LAYOUT;
        layout.contains(&width)
            && layout.contains(&height)
            && (html_tiles::MIN_SCALE..=html_tiles::MAX_SCALE).contains(&scale)
            && width as f32 * scale <= html_tiles::MAX_DEVICE_WIDTH as f32 + 1.0
            && selection.is_none_or(|s| s.points.iter().all(|v| v.unsigned_abs() <= MAX_POINT))
            && self.tiles.len() <= html_tiles::MAX_TILES_PER_REQUEST
    }

    /// The request with the document that came with it.
    pub fn with_source(self, document: &[u8]) -> Self {
        Self {
            source: String::from_utf8_lossy(document).into(),
            ..self
        }
    }
}

/// A link of the document: where it draws, as `[x, y, width, height]` in
/// the page's CSS pixels (one box a line it wraps over), and its `href`
/// as written (`<a href>`; the shell opens only what
/// `domain::pdf_view::safe_link` allows).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub boxes: Vec<[f32; 4]>,
    pub url: String,
    /// Its boxes are in the viewport's CSS pixels, not the page's: the link
    /// sits in a `position: fixed` box (see [`Page::pinned`]).
    pub pinned: bool,
    /// For a `#fragment` link: the top of its target in the page's CSS
    /// pixels, where the page scrolls to (`None`: no such target, or not a
    /// fragment link).
    pub target: Option<f32>,
}

/// The answer: the document's height (CSS pixels), its links, the text the
/// request's selection covers (LB:html-preview-r3), the viewport-sized layer
/// of its `position: fixed` boxes (`None` when it has none, or one too large
/// to hold: those stay in the tiles at the page's top) and the tiles drawn,
/// in BGRA. The tiles leave the fixed boxes out: the shell draws the layer
/// over the sheet at a fixed place while the sheet scrolls.
#[derive(Clone)]
pub struct Page {
    pub height: f32,
    pub links: Vec<Link>,
    pub text: Option<String>,
    pub pinned: Option<image::Frame>,
    pub tiles: Vec<(Tile, image::Frame)>,
}

impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Page")
            .field("height", &self.height)
            .field("links", &self.links)
            .field("text", &self.text)
            .field(
                "pinned",
                &self.pinned.as_ref().map(|f| f.buffer().dimensions()),
            )
            .field(
                "tiles",
                &self
                    .tiles
                    .iter()
                    .map(|(t, f)| (*t, f.buffer().dimensions()))
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

// ── The parent's side ─────────────────────────────────────────────────────

/// Lays a document out and draws its tiles in the helper.
pub struct HtmlJob(pub Arc<Request>);

impl Exchange for HtmlJob {
    type Answer = Result<Page, String>;

    fn lane(&self) -> Lane {
        Lane::Document
    }

    fn sides(&self) -> &[u32] {
        &[TILE]
    }

    fn ask(&self, _: u32) -> (Ask, &[u8]) {
        let source = raster_ipc::cut(&self.0.source, MAX_SOURCE_BYTES as usize);
        (Ask::Html((*self.0).clone()), source.as_bytes())
    }

    fn read(&self, input: &mut dyn Read, _: u32) -> Result<Option<Self::Answer>, Malformed> {
        read_response(input, &self.0).map(Some)
    }
}

/// A [`Page`] on the wire. Its frames follow: the fixed boxes' layer if
/// `pinned`, then each tile's.
#[derive(Serialize, Deserialize)]
pub struct PageHead {
    height: f32,
    links: Vec<Link>,
    text: Option<String>,
    pinned: bool,
    tiles: Vec<Tile>,
}

impl PageHead {
    /// Whether it, with frames of `sizes`, answers `request`: only tiles it
    /// asked for, each once and its size on the page (`Paint::tile_size`),
    /// and everything within its bound.
    fn answers(&self, request: &Request, sizes: &[(u32, u32)]) -> bool {
        let link = |link: &Link| {
            link.url.len() <= MAX_URL
                && link.boxes.len() <= MAX_LINK_BOXES
                && link.boxes.iter().flatten().all(|v| v.is_finite())
                && link.target.is_none_or(f32::is_finite)
        };
        let (pinned, drawn) = sizes.split_at(sizes.len().min(self.pinned as usize));
        (0.0..=html_tiles::MAX_DOCUMENT_HEIGHT).contains(&self.height)
            && self.links.len() <= MAX_LINKS
            && self.links.iter().all(link)
            && self.text.as_ref().is_none_or(|t| t.len() <= MAX_SELECTED)
            && pinned.len() == self.pinned as usize
            && pinned.iter().all(|s| *s == request.paint.viewport_size())
            && self.tiles.len() <= request.tiles.len()
            && self.tiles.len() == drawn.len()
            && self.tiles.iter().zip(drawn).enumerate().all(|(i, (t, s))| {
                request.tiles.contains(t)
                    && !self.tiles[..i].contains(t)
                    && request.paint.tile_size(self.height, *t) == Some(*s)
            })
    }
}

/// A drawn page as it is answered.
pub fn answer(page: Result<Page, String>) -> Answer<PageHead> {
    page.map(|page| {
        let (tiles, drawn): (_, Vec<_>) = page.tiles.into_iter().unzip();
        let head = PageHead {
            height: page.height,
            links: page.links,
            text: page.text,
            pinned: page.pinned.is_some(),
            tiles,
        };
        (head, page.pinned.into_iter().chain(drawn).collect())
    })
}

/// The answer to `request` ([`PageHead::answers`]).
fn read_response(
    input: &mut dyn Read,
    request: &Request,
) -> Result<Result<Page, String>, Malformed> {
    let answer = raster_ipc::read_answer(
        input,
        html_tiles::MAX_DEVICE_WIDTH,
        |head: &PageHead, sizes| head.answers(request, sizes),
    )?;
    Ok(answer.map(|(head, frames)| {
        let mut frames = frames.into_iter();
        Page {
            height: head.height,
            links: head.links,
            text: head.text,
            pinned: head.pinned.then(|| frames.next()).flatten(),
            tiles: head.tiles.into_iter().zip(frames).collect(),
        }
    }))
}

// ── The child's side ──────────────────────────────────────────────────────

/// The sandbox's fetches: `data:` pictures and fonts are answered from
/// their URL, everything else (any other scheme, a stylesheet, a frame's
/// document) is refused at once, so nothing waits and nothing leaves the
/// process.
struct DataOnly;

impl blitz_traits::net::NetProvider for DataOnly {
    fn fetch(
        &self,
        _: usize,
        request: blitz_traits::net::Request,
        handler: Box<dyn blitz_traits::net::NetHandler>,
    ) {
        let url = request.url.as_str().to_string();
        let stylesheet = request
            .headers
            .get("accept")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("text/css"));
        match data_url(&url).filter(|(mime, _)| !stylesheet && allowed(mime)) {
            Some((_, bytes)) => handler.bytes(url, bytes.into()),
            None => handler.error(url, "blocked by the preview's sandbox".into()),
        }
    }
}

/// Whether a `data:` resource of `mime` may load: pictures and fonts, as
/// the frame's `img-src data:; font-src data:` (no stylesheet, document or
/// script).
fn allowed(mime: &str) -> bool {
    let mime = mime.trim().to_ascii_lowercase();
    !matches!(
        mime.as_str(),
        "text/css" | "text/html" | "application/xhtml+xml" | "image/svg+xml+html"
    ) && !mime.contains("javascript")
        && !mime.starts_with("text/")
}

/// A `data:` URL's media type and bytes (`data:[<mime>][;base64],<data>`);
/// `None` for anything else or a malformed one.
pub fn data_url(url: &str) -> Option<(String, Vec<u8>)> {
    let rest = url
        .get(..5)
        .filter(|s| s.eq_ignore_ascii_case("data:"))
        .map(|_| &url[5..])?;
    let (meta, data) = rest.split_once(',')?;
    let mut parts = meta.split(';');
    let mime = parts.next().unwrap_or_default().to_string();
    let base64 = parts.any(|p| p.trim().eq_ignore_ascii_case("base64"));
    let decoded = percent_decode(data)?;
    let bytes = if base64 {
        use base64::Engine as _;
        let clean: Vec<u8> = decoded
            .into_iter()
            .filter(|b| !b.is_ascii_whitespace())
            .collect();
        base64::engine::general_purpose::STANDARD
            .decode(&clean)
            .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&clean))
            .ok()?
    } else {
        decoded
    };
    Some((mime, bytes))
}

fn percent_decode(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = (bytes[i] == b'%')
            .then(|| bytes.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escaped {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    Some(out)
}

/// The request's document parsed and laid out (child only). Untrusted
/// markup runs inside the isolated helper child under its 10 s deadline and
/// memory/CPU limits (SUB-5).
fn laid_out(request: &Request) -> blitz_html::HtmlDocument {
    use blitz_traits::shell::{ColorScheme, Viewport};

    let paint = request.paint;
    // The layout viewport in device pixels at the paint's scale: Blitz
    // lays out in CSS pixels (device / scale).
    let viewport = Viewport::new(
        (paint.width as f32 * paint.scale).round().max(1.0) as u32,
        (paint.height as f32 * paint.scale).round().max(1.0) as u32,
        paint.scale,
        ColorScheme::Light,
    );
    let mut document = blitz_html::HtmlDocument::from_html(
        &request.source,
        blitz_dom::DocumentConfig {
            viewport: Some(viewport),
            net_provider: Some(Arc::new(DataOnly)),
            ..Default::default()
        },
    );
    // The sandbox answers every fetch as it is asked (a stylesheet's, a
    // picture's, a font face's, a CSS background's during layout), and
    // `resolve` takes in what arrived before it lays out.
    document.resolve_at_time_origin();
    document
}

/// The document laid out and its tiles drawn (child only).
pub fn render(request: &Request) -> Result<Page, String> {
    use anyrender::ImageRenderer as _;

    let paint = request.paint;
    let mut document = laid_out(request);
    let doc = &mut document;
    let height = doc
        .try_root_element()
        .map(|root| root.scroll_height())
        .unwrap_or(0.0);
    // At least the viewport: the page's background fills the frame.
    let height = if height.is_finite() { height } else { 0.0 }.clamp(
        paint.height as f32,
        html_tiles::MAX_DOCUMENT_HEIGHT.max(paint.height as f32),
    );
    let links = links(doc);
    // The viewport-anchored boxes leave the tiles for a layer of their own
    // (display: none takes them out of the page's paint and hit testing;
    // they are out of flow, so nothing else moves).
    let (vw, vh) = paint.viewport_size();
    let anchored = anchored_boxes(doc);
    let pinned = if !anchored.is_empty() && frame_bytes((vw, vh)) <= html_tiles::MAX_PINNED_BYTES {
        for id in anchored {
            doc.set_style_property(id, "display", "none");
        }
        doc.resolve_at_time_origin();
        Some(pinned_layer(request, height)?)
    } else {
        None
    };
    let text = select(doc, paint.selection);
    let (w, h) = paint.device_size(height);
    // Painted once over the whole page (Blitz culls by the size it is
    // given), then replayed into each tile moved to its place.
    let mut scene = anyrender::Scene::new();
    blitz_paint::paint_scene(&mut scene, doc, f64::from(paint.scale), w, h, 0, 0);
    let mut budget = MAX_IMAGE_ALLOC_BYTES - pinned.as_ref().map_or(0, |_| frame_bytes((vw, vh)));
    let mut tiles = Vec::new();
    for tile in request.tiles.iter().take(html_tiles::MAX_TILES_PER_REQUEST) {
        let Some((tw, th)) = paint.tile_size(height, *tile) else {
            continue;
        };
        if tiles.iter().any(|(t, _)| t == tile) {
            continue;
        }
        budget = budget
            .checked_sub(frame_bytes((tw, th)))
            .ok_or("past the page's budget")?;
        let mut renderer = anyrender_vello_cpu::VelloCpuImageRenderer::new(tw, th);
        let mut pixels = Vec::new();
        let at =
            kurbo::Affine::translate((-f64::from(tile.col * TILE), -f64::from(tile.row * TILE)));
        renderer.render_to_vec(|painter| scene.replay(painter, at), &mut pixels);
        let frame = raster_ipc::bgra_frame(tw, th, pixels).ok_or("tile could not be drawn")?;
        tiles.push((*tile, frame));
    }
    Ok(Page {
        height,
        links,
        text,
        pinned,
        tiles,
    })
}

/// The elements the viewport positions rather than the page (a `position:
/// fixed` box and what is in it), the outermost of each.
fn anchored_boxes(doc: &blitz_dom::BaseDocument) -> Vec<blitz_dom::NodeId> {
    let Ok(all) = doc.query_selector_all("*") else {
        return Vec::new();
    };
    let anchored = |id| doc.get_node(id).is_some_and(|n| n.is_viewport_anchored());
    all.into_iter()
        .filter(|&id| {
            anchored(id)
                && !doc
                    .get_node(id)
                    .and_then(|n| n.parent)
                    .is_some_and(anchored)
        })
        .collect()
}

/// The layer of the document's fixed boxes alone, on a transparent
/// viewport. Blitz draws a fixed box against the viewport whatever the page
/// scroll, so the page is scrolled past its end (everything else leaves the
/// surface), the root is made tall enough that it is not culled with its
/// children, and the canvas background is made clear.
fn pinned_layer(request: &Request, height: f32) -> Result<image::Frame, String> {
    use anyrender::ImageRenderer as _;

    let paint = request.paint;
    let mut document = laid_out(request);
    let doc = &mut document;
    let away = f64::from(height.ceil()) + 1.0;
    if let Some(root) = doc.try_root_element().map(|n| n.id) {
        doc.set_style_property(root, "background-color", "transparent");
        doc.set_style_property(
            root,
            "height",
            &format!("{}px", away + f64::from(paint.height)),
        );
    }
    if let Ok(Some(body)) = doc.query_selector("body") {
        doc.set_style_property(body, "background-color", "transparent");
    }
    doc.resolve_at_time_origin();
    doc.set_viewport_scroll(blitz_dom::Point { x: 0.0, y: away });
    let (w, h) = paint.viewport_size();
    let mut scene = anyrender::Scene::new();
    blitz_paint::paint_scene(&mut scene, doc, f64::from(paint.scale), w, h, 0, 0);
    let mut renderer = anyrender_vello_cpu::VelloCpuImageRenderer::new(w, h);
    let mut pixels = Vec::new();
    renderer.render_to_vec(
        |painter| scene.replay(painter, kurbo::Affine::IDENTITY),
        &mut pixels,
    );
    raster_ipc::bgra_frame(w, h, pixels).ok_or_else(|| "layer could not be drawn".into())
}

/// The document's `<a href>` links with where they draw (the page's CSS
/// pixels; a wrapped link has a box a line). Empty boxes and `href`s past
/// [`MAX_URL`] are left out.
fn links(doc: &blitz_dom::BaseDocument) -> Vec<Link> {
    let Ok(anchors) = doc.query_selector_all("a[href]") else {
        return Vec::new();
    };
    let rect =
        |r: blitz_dom::BoundingRect| [r.x as f32, r.y as f32, r.width as f32, r.height as f32];
    anchors
        .into_iter()
        .filter_map(|id| {
            let url = doc
                .get_node(id)?
                .element_data()?
                .attr(blitz_dom::local_name!("href"))?
                .trim();
            if url.is_empty() || url.len() > MAX_URL {
                return None;
            }
            let boxes: Vec<[f32; 4]> = match doc.inline_fragment_rects(id) {
                Some(rects) => rects.map(rect).collect(),
                None => doc
                    .get_client_bounding_rect(id)
                    .map(rect)
                    .into_iter()
                    .collect(),
            };
            let boxes: Vec<[f32; 4]> = boxes
                .into_iter()
                .filter(|b| b.iter().all(|v| v.is_finite()) && b[2] > 0.0 && b[3] > 0.0)
                .take(MAX_LINK_BOXES)
                .collect();
            (!boxes.is_empty()).then(|| Link {
                boxes,
                url: url.to_string(),
                pinned: doc.get_node(id).is_some_and(|n| n.is_viewport_anchored()),
                target: fragment_target(doc, url, &rect),
            })
        })
        .take(MAX_LINKS)
        .collect()
}

/// The top of a `#fragment` link's target in the page's CSS pixels: the
/// element with that `id` (or `<a name>`), the page's top for `#` and
/// `#top` as a browser does. `None` for another link, or no target.
fn fragment_target(
    doc: &blitz_dom::BaseDocument,
    url: &str,
    rect: &impl Fn(blitz_dom::BoundingRect) -> [f32; 4],
) -> Option<f32> {
    let name = String::from_utf8(percent_decode(url.strip_prefix('#')?)?).ok()?;
    let Some(target) = doc.get_fragment_target(&name) else {
        return (name.is_empty() || name.eq_ignore_ascii_case("top")).then_some(0.0);
    };
    let [_, y, w, h] = rect(doc.get_client_bounding_rect(target)?);
    (y.is_finite() && (w > 0.0 || h > 0.0)).then_some(y.max(0.0))
}

/// Selects the text between two points of the page (a press and where the
/// pointer is now), each end grown to its word or block, so the tiles draw
/// its highlight, and returns it as copied. Nothing is selected when a
/// point is over no text or the points coincide.
fn select(doc: &mut blitz_dom::BaseDocument, selection: Option<Selection>) -> Option<String> {
    let selection = selection?;
    let [ax, ay, fx, fy] = selection.points;
    let (anchor, a) = text_position_near(doc, ax, ay)?;
    let (focus, f) = text_position_near(doc, fx, fy)?;
    let grown = |doc: &blitz_dom::BaseDocument, node, at| {
        let layout = doc
            .get_node(node)?
            .element_data()?
            .inline_layout_data
            .as_ref()?;
        Some(html_tiles::grow(&layout.text, at, selection.unit))
    };
    let ((a_start, a_end), (f_start, f_end)) = (grown(doc, anchor, a)?, grown(doc, focus, f)?);
    let (a, f) = if selection.forward() {
        (a_start, f_end)
    } else {
        (a_end, f_start)
    };
    doc.set_text_selection(anchor, a, focus, f);
    doc.get_selected_text()
        .map(|text| raster_ipc::cut(&text, MAX_SELECTED).into())
}

/// The text position at a point, or at the nearest line of text a few
/// pixels above or below it: a drag across the gap between two paragraphs
/// still selects, as a browser's does.
fn text_position_near(
    doc: &blitz_dom::BaseDocument,
    x: i32,
    y: i32,
) -> Option<(blitz_dom::NodeId, usize)> {
    (0..=SNAP_REACH / SNAP_STEP)
        .flat_map(|k| [k * SNAP_STEP, -k * SNAP_STEP])
        .find_map(|dy| doc.find_text_position(x as f32, (y + dy) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::html_tiles::Unit;
    use std::io::Cursor;

    fn answer_bytes(page: Result<Page, String>) -> Vec<u8> {
        let mut out = Vec::new();
        raster_ipc::write_answer(&mut out, answer(page)).unwrap();
        out
    }

    /// `request` as the child reads it.
    fn sent(request: &Request) -> Request {
        let job = HtmlJob(Arc::new(request.clone()));
        let (ask, document) = job.ask(0);
        let mut out = Vec::new();
        raster_ipc::write_request(&mut out, &ask, document).unwrap();
        let (ask, document) = crate::model::svg_raster::read_ask(&mut Cursor::new(out)).unwrap();
        let Ask::Html(read) = ask else {
            panic!("another kind");
        };
        read.with_source(&document)
    }

    fn request(source: &str, width: u32, height: u32, scale: f32, tiles: &[Tile]) -> Request {
        Request {
            source: source.into(),
            paint: Paint {
                width,
                height,
                scale,
                selection: None,
            },
            tiles: tiles.to_vec(),
        }
    }

    const ORIGIN: Tile = Tile { row: 0, col: 0 };

    /// The BGRA pixel at `(x, y)` of `frame` as RGB.
    fn rgb(frame: &image::Frame, x: u32, y: u32) -> [u8; 3] {
        let p = frame.buffer().get_pixel(x, y).0;
        [p[2], p[1], p[0]]
    }

    #[test]
    fn data_urls_decode_and_everything_else_is_refused() {
        assert_eq!(
            data_url("data:image/png;base64,AAEC").unwrap(),
            ("image/png".into(), vec![0, 1, 2])
        );
        assert_eq!(
            data_url("DATA:text/plain,a%20b").unwrap(),
            ("text/plain".into(), b"a b".to_vec())
        );
        assert!(data_url("https://example.invalid/x.png").is_none());
        assert!(data_url("data:image/png;base64").is_none(), "no comma");
        assert!(data_url("data:image/png;base64,***").is_none());
        assert_eq!(data_url("data:,%").unwrap().1, b"%");
        assert!(allowed("image/png") && allowed("font/woff2") && allowed(""));
        for refused in [
            "text/css",
            "TEXT/HTML",
            "application/xhtml+xml",
            "text/javascript",
        ] {
            assert!(!allowed(refused), "{refused}");
        }
    }

    #[test]
    fn requests_and_answers_round_trip_within_their_bounds() {
        let r = request(
            "<p>x</p>",
            1280,
            800,
            1.5,
            &[ORIGIN, Tile { row: 1, col: 0 }],
        );
        assert_eq!(sent(&r), r);
        let out = answer_bytes(render(&r));
        let read = read_response(&mut Cursor::new(&out), &r).unwrap().unwrap();
        assert_eq!(read.tiles.len(), 2);
        // An answer with a tile not asked for, or trailing bytes, is refused.
        let other = request("<p>x</p>", 1280, 800, 1.5, &[ORIGIN]);
        assert!(read_response(&mut Cursor::new(&out), &other).is_err());
        let mut long = out.clone();
        long.push(0);
        assert!(read_response(&mut Cursor::new(&long), &r).is_err());
        // A paint past the device width or the scale bounds is refused.
        assert!(r.in_bounds());
        for (w, s) in [(16_384, 2.0), (0, 1.0), (100, 0.0), (100, 9.0)] {
            assert!(!request("x", w, 800, s, &[]).in_bounds(), "{w} {s}");
        }
        let mut far = r.clone();
        far.paint.selection = Some(Selection::new([0, i32::MIN, 0, 0], Unit::Char));
        assert!(!far.in_bounds());
        let many = [ORIGIN; html_tiles::MAX_TILES_PER_REQUEST + 1];
        assert!(!request("x", 100, 100, 1.0, &many).in_bounds());
    }

    #[test]
    fn an_answer_past_a_bound_or_with_the_wrong_frames_is_refused() {
        let below = Tile { row: 1, col: 0 };
        let r = request("", 600, 800, 1.0, &[ORIGIN, below]);
        let frame = |w, h| image::Frame::new(image::RgbaImage::new(w, h));
        let link = Link {
            boxes: vec![[0.0, 0.0, 1.0, 1.0]; MAX_LINK_BOXES],
            url: "x".repeat(MAX_URL),
            pinned: false,
            target: None,
        };
        let fine = Page {
            height: 3000.0,
            links: vec![link; MAX_LINKS],
            text: Some("x".into()),
            pinned: Some(frame(600, 800)),
            tiles: vec![(ORIGIN, frame(600, 1024)), (below, frame(600, 1024))],
        };
        let read = |page: Page| read_response(&mut Cursor::new(answer_bytes(Ok(page))), &r);
        assert_eq!(read(fine.clone()).unwrap().unwrap().links, fine.links);
        #[allow(clippy::type_complexity)]
        let refused: [(&str, fn(&mut Page)); 11] = [
            ("a height", |p| p.height = f32::INFINITY),
            ("a negative height", |p| p.height = -1.0),
            ("links", |p| p.links.push(p.links[0].clone())),
            ("a link's boxes", |p| p.links[0].boxes.push([0.0; 4])),
            ("a box", |p| p.links[0].boxes[0][2] = f32::NAN),
            ("a URL", |p| p.links[0].url.push('x')),
            ("text", |p| p.text = Some("x".repeat(MAX_SELECTED + 1))),
            ("a tile twice", |p| p.tiles[1].0 = ORIGIN),
            ("a tile past the page", |p| p.height = 900.0),
            ("a tile's size", |p| {
                p.tiles[0].1 = image::Frame::new(image::RgbaImage::new(1024, 600));
            }),
            ("the layer's size", |p| {
                p.pinned = p.tiles.first().map(|t| t.1.clone())
            }),
        ];
        for (what, spoil) in refused {
            let mut page = fine.clone();
            spoil(&mut page);
            assert!(read(page).is_err(), "{what}");
        }
    }

    /// The spec's document (`e2e/html-preview.spec.ts`): its stylesheet
    /// applies (the `h1`'s `#156e63`, the body's `#f1f5f9`, the white card),
    /// its script does not run, its remote image is not fetched, and the
    /// page fills the viewport.
    #[test]
    fn the_spec_document_is_laid_out_with_its_stylesheet() {
        let source = "<!doctype html><html><head><style>body { margin: 24px; background: #f1f5f9; color: #16324f; font: 16px sans-serif; } h1 { color: #156e63; } .card { background: white; border-radius: 12px; padding: 20px; }</style></head><body><div class=\"card\"><h1>Project overview</h1><p>A rendered HTML document.</p></div><script>while(true){}</script><img src=\"https://example.invalid/preview-tracker\"></body></html>";
        let page = render(&request(source, 1280, 800, 1.0, &[ORIGIN])).unwrap();
        assert_eq!(page.height, 800.0, "a short page fills the viewport");
        let frame = &page.tiles[0].1;
        assert_eq!(frame.buffer().dimensions(), (1024, 800));
        assert_eq!(
            rgb(frame, 4, 4),
            [0xf1, 0xf5, 0xf9],
            "the body's background"
        );
        assert_eq!(rgb(frame, 600, 40), [255, 255, 255], "the card");
        let heading = (40..90)
            .flat_map(|y| (44..300).map(move |x| (x, y)))
            .filter(|&(x, y)| rgb(frame, x, y) == [0x15, 0x6e, 0x63])
            .count();
        assert!(heading > 50, "the h1 in rgb(21, 110, 99): {heading} pixels");
    }

    /// #1361's responsive grid: three cards a row at the 1280px layout, and
    /// the `.wide-only` breakpoint (1500px) applies only past it.
    #[test]
    fn grid_and_media_queries_follow_the_layout_width() {
        let cards: String = (1..=6)
            .map(|n| {
                format!("<section style=\"height:200px;background:#e8eefc\">Card {n}</section>")
            })
            .collect();
        let source = format!("<!doctype html><html><body style=\"margin:0;font:16px sans-serif\"><style>.wide-only{{display:none}}@media (min-width:1500px){{.wide-only{{display:block;height:100px;background:#ff0000}}}}</style><main style=\"max-width:1100px;margin:0 auto;padding:24px\"><div class=\"wide-only\"></div><div style=\"display:grid;grid-template-columns:repeat(auto-fill,minmax(320px,1fr));gap:16px\">{cards}</div></main></body></html>");
        let row = |width: u32| {
            let r = request(&source, width, 800, 0.5, &[ORIGIN]);
            let page = render(&r).unwrap();
            page.tiles[0].1.clone()
        };
        let runs = |frame: &image::Frame, y: u32| {
            let mut runs = 0;
            let mut inside = false;
            for x in 0..frame.buffer().width() {
                let card = rgb(frame, x, y) == [0xe8, 0xee, 0xfc];
                if card && !inside {
                    runs += 1;
                }
                inside = card;
            }
            runs
        };
        let red = |frame: &image::Frame| {
            (0..frame.buffer().height())
                .any(|y| (0..frame.buffer().width()).any(|x| rgb(frame, x, y) == [255, 0, 0]))
        };
        let desktop = row(1280);
        // 24px padding, then the 200px cards: y 60 (CSS 120) is inside row one.
        assert_eq!(runs(&desktop, 60), 3, "three cards a row");
        assert!(!red(&desktop), "no wide layout at 1280px");
        assert!(red(&row(1600)), "the 1500px breakpoint applies at 1600px");
    }

    /// Tiles are the page's pixels where they sit: a tile drawn alone
    /// matches the same place drawn with the rest.
    #[test]
    fn a_tile_is_the_page_where_it_sits() {
        let source = "<!doctype html><body style=\"margin:0\"><div style=\"height:3000px;background:linear-gradient(#000,#fff)\"></div>";
        let below = Tile { row: 1, col: 0 };
        let both = render(&request(source, 600, 800, 1.0, &[ORIGIN, below])).unwrap();
        let alone = render(&request(source, 600, 800, 1.0, &[below])).unwrap();
        assert_eq!(both.height, 3000.0);
        assert_eq!(alone.tiles.len(), 1);
        assert_eq!(alone.tiles[0].1.buffer(), both.tiles[1].1.buffer());
        assert_ne!(rgb(&both.tiles[0].1, 10, 10), rgb(&both.tiles[1].1, 10, 10));
        // A tile past the page is not drawn.
        let past = render(&request(source, 600, 800, 1.0, &[Tile { row: 9, col: 0 }]));
        assert!(past.unwrap().tiles.is_empty());
    }

    /// `data:` pictures load (`img-src data:`); remote ones, linked and
    /// `data:` stylesheets do not (`style-src 'unsafe-inline'` only).
    #[test]
    fn only_data_pictures_and_inline_styles_load() {
        // A 1x1 red PNG.
        let red = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
        let source = format!("<!doctype html><html><head><link rel=stylesheet href=\"data:text/css,body{{background:%23ff0000}}\"><link rel=stylesheet href=\"data:,body{{background:%23ff0000}}\"><style>@import url(\"data:text/css,body{{background:%23ff0000}}\");</style></head><body style=\"margin:0\"><img src=\"data:image/png;base64,{red}\" width=40 height=40><img src=\"https://example.invalid/x.png\" width=40 height=40><div style=\"width:40px;height:40px;background-image:url(data:image/png;base64,{red});background-size:cover\"></div><iframe style=\"display:block;border:0;width:200px;height:100px\" src=\"data:text/html,<body style='background:%23ff0000'>\"></iframe></body></html>");
        let page = render(&request(&source, 400, 300, 1.0, &[ORIGIN])).unwrap();
        let frame = &page.tiles[0].1;
        assert_eq!(rgb(frame, 20, 20), [255, 0, 0], "the data: picture drew");
        // A page without a background is transparent (drawn on the
        // viewport's white); a loaded data: stylesheet would paint it red.
        assert_ne!(
            rgb(frame, 300, 200),
            [255, 0, 0],
            "no data: stylesheet applied"
        );
        assert_eq!(frame.buffer().get_pixel(300, 200).0[3], 0);
        // A CSS background picture (asked for during layout) drew too.
        assert_eq!(rgb(frame, 20, 60), [255, 0, 0], "the data: background drew");
        // Nor a frame's document (`default-src 'none'`): the frame sits
        // below, CSS y 85 to 185.
        assert_ne!(rgb(frame, 100, 140), [255, 0, 0], "no data: frame document");
    }

    /// R:comp-32 / #1332: the sandbox's only fetcher answers `data:`
    /// pictures and fonts from their URL and refuses everything else at
    /// once, without a request leaving the process (there is no network
    /// code in the child).
    #[test]
    fn the_sandbox_answers_only_data_pictures_and_fonts() {
        use blitz_traits::net::{NetHandler, NetProvider, Request as Fetch};
        use std::sync::Mutex;

        #[derive(Clone, Default)]
        struct Seen(Arc<Mutex<Vec<(bool, String)>>>);
        impl NetHandler for Seen {
            fn bytes(self: Box<Self>, url: String, _: blitz_traits::net::Bytes) {
                self.0.lock().unwrap().push((true, url));
            }
            fn error(self: Box<Self>, url: String, _: String) {
                self.0.lock().unwrap().push((false, url));
            }
        }
        let fetch = |url: &str, css: bool| {
            let seen = Seen::default();
            let mut request = Fetch::get(url.parse().unwrap());
            if css {
                request
                    .headers
                    .insert("accept", "text/css,*/*;q=0.1".parse().unwrap());
            }
            DataOnly.fetch(0, request, Box::new(seen.clone()));
            let seen = seen.0.lock().unwrap().clone();
            assert_eq!(seen.len(), 1, "{url}: answered at once");
            seen[0].0
        };
        assert!(fetch("data:image/png;base64,AAAA", false));
        assert!(fetch("data:font/woff2;base64,AAAA", false));
        for refused in [
            "https://example.invalid/preview-tracker",
            "http://127.0.0.1:1/x.png",
            "file:///etc/passwd",
            "data:text/html,<p>x</p>",
            "data:text/css,p{}",
        ] {
            assert!(!fetch(refused, false), "{refused}");
        }
        assert!(
            !fetch("data:,body{}", true),
            "a stylesheet, whatever its type"
        );
    }

    /// LB:html-preview-r3: an `<a href>` answers with where it draws (a box
    /// a line when it wraps) and its `href`; a block-level link has its
    /// own box.
    #[test]
    fn links_answer_with_their_boxes_and_href() {
        let source = "<!doctype html><html><body style=\"margin:0;font:16px sans-serif\"><p style=\"margin:0;width:100px\">go <a href=\"https://example.com/a\">to the example site now</a></p><a href=\"mailto:x@y.z\" style=\"display:block;margin-top:50px;width:120px;height:30px\">block</a><a name=\"anchor\">no href</a></body></html>";
        let page = render(&request(source, 800, 400, 1.0, &[])).unwrap();
        let urls: Vec<&str> = page.links.iter().map(|l| l.url.as_str()).collect();
        assert_eq!(urls, ["https://example.com/a", "mailto:x@y.z"]);
        let wrapped = &page.links[0].boxes;
        assert!(
            wrapped.len() >= 2,
            "a link wrapped over lines has a box a line: {wrapped:?}"
        );
        assert!(wrapped
            .iter()
            .all(|b| b[0] >= 0.0 && b[0] + b[2] <= 101.0 && b[3] > 8.0));
        assert!(wrapped[1][1] > wrapped[0][1], "the second line is lower");
        let block = &page.links[1].boxes;
        assert_eq!(block.len(), 1);
        assert_eq!((block[0][2], block[0][3]), (120.0, 30.0));
        assert!(block[0][1] > 40.0, "{block:?}");
    }

    /// LB:html-preview-r3: a selection between two points of the page
    /// answers with the text between them, in reading order, and draws its
    /// highlight in the tiles.
    #[test]
    fn a_selection_answers_with_its_text_and_draws_its_highlight() {
        let source = "<!doctype html><html><body style=\"margin:0;font:20px sans-serif\"><p style=\"margin:0\">First line of text</p><p style=\"margin:0\">Second line of text</p></body></html>";
        let plain = render(&request(source, 800, 200, 1.0, &[ORIGIN])).unwrap();
        assert_eq!(plain.text, None);
        let mut selected = request(source, 800, 200, 1.0, &[ORIGIN]);
        // From inside the first line to inside the second.
        selected.paint.selection = Some(Selection::new([60, 10, 60, 34], Unit::Char));
        let page = render(&selected).unwrap();
        let text = page.text.expect("the selected text");
        assert!(
            text.ends_with("Secon") && text.contains("of text"),
            "{text:?}"
        );
        assert!(!text.contains("First"), "{text:?}");
        let (a, b) = (&plain.tiles[0].1, &page.tiles[0].1);
        assert_ne!(
            a.buffer().as_raw(),
            b.buffer().as_raw(),
            "the highlight is drawn"
        );
        // The request carries the selection across the wire.
        assert_eq!(sent(&selected), selected);
        // Over no text there is none.
        selected.paint.selection = Some(Selection::new([500, 150, 600, 180], Unit::Char));
        assert_eq!(render(&selected).unwrap().text, None);
    }

    /// LB:html-preview-r3: a double click selects the word under it, a
    /// triple click its paragraph, and a drag from either grows by words or
    /// paragraphs in the direction it goes, backward as well as forward.
    #[test]
    fn a_selection_grows_by_word_or_paragraph() {
        let source = "<!doctype html><html><body style=\"margin:0;font:20px sans-serif\"><p style=\"margin:0\">Alpha beta gamma delta</p><p style=\"margin:0\">Second line of text</p></body></html>";
        let text = |points, unit| {
            let mut asked = request(source, 800, 200, 1.0, &[ORIGIN]);
            asked.paint.selection = Some(Selection::new(points, unit));
            render(&asked).unwrap().text
        };
        // 70px in is inside "beta" (after about 57px of "Alpha ").
        assert_eq!(text([70, 10, 70, 10], Unit::Word).as_deref(), Some("beta"));
        assert_eq!(
            text([70, 10, 70, 10], Unit::Block).as_deref(),
            Some("Alpha beta gamma delta")
        );
        // Dragging on into "gamma" and on to the next paragraph, by words.
        let forward = text([70, 10, 150, 10], Unit::Word).unwrap();
        assert_eq!(forward, "beta gamma");
        let across = text([70, 10, 30, 34], Unit::Word).unwrap();
        assert!(
            across.starts_with("beta") && across.ends_with("Second"),
            "{across:?}"
        );
        // The same drag made backward selects the same text.
        assert_eq!(text([150, 10, 70, 10], Unit::Word).unwrap(), forward);
        assert_eq!(text([30, 34, 70, 10], Unit::Word).unwrap(), across);
    }

    const FIXED_PAGE: &str = "<!doctype html><html><body style=\"margin:0;font:16px sans-serif\"><div><header style=\"position:fixed;top:0;left:0;right:0;height:50px;background:#ff0000\"><a href=\"https://example.com/\" style=\"display:block;width:80px;height:20px\">menu</a></header></div><div style=\"height:3000px;background:#00ff00\"></div></body></html>";

    /// LB:html-preview-r3: a `position: fixed` box is in the viewport-sized
    /// layer, over transparent, and not in the page's tiles; its links are
    /// in the viewport's pixels.
    #[test]
    fn a_fixed_box_is_in_the_viewport_layer_and_not_in_the_tiles() {
        let page = render(&request(FIXED_PAGE, 600, 800, 1.0, &[ORIGIN])).unwrap();
        assert_eq!(page.height, 3000.0);
        assert_eq!(
            rgb(&page.tiles[0].1, 10, 10),
            [0, 255, 0],
            "no header in the tiles"
        );
        let layer = page.pinned.expect("the fixed layer");
        assert_eq!(layer.buffer().dimensions(), (600, 800));
        assert_eq!(
            rgb(&layer, 10, 40),
            [255, 0, 0],
            "the header, at the viewport's top"
        );
        assert_eq!(layer.buffer().get_pixel(10, 100).0[3], 0, "clear below it");
        assert_eq!(layer.buffer().get_pixel(590, 700).0[3], 0, "no page in it");
        assert!(page.links[0].pinned);
        // A page with none has no layer and keeps its tiles whole.
        let plain = render(&request(
            "<body style=\"margin:0;background:#0f0\">x",
            600,
            800,
            1.0,
            &[ORIGIN],
        ))
        .unwrap();
        assert!(plain.pinned.is_none());
        // The layer crosses the wire.
        let r = request(FIXED_PAGE, 600, 800, 1.0, &[ORIGIN]);
        let out = answer_bytes(render(&r));
        let read = read_response(&mut Cursor::new(&out), &r).unwrap().unwrap();
        assert_eq!(read.pinned.unwrap().buffer().dimensions(), (600, 800));
        assert!(read.links[0].pinned);
    }

    /// LB:html-preview-r3: a `#fragment` link answers with its target's top
    /// (an `id` or `<a name>`; `#top` and `#` mean the page's top), and none
    /// when nothing is there.
    #[test]
    fn fragment_links_answer_with_their_targets_top() {
        let source = "<!doctype html><body style=\"margin:0;font:16px sans-serif\"><p><a href=\"#later\">a</a> <a href=\"#named\">b</a> <a href=\"#top\">c</a> <a href=\"#nowhere\">d</a> <a href=\"https://example.com/\">e</a></p><div style=\"height:500px\"></div><h2 id=\"later\" style=\"margin:0\">Later</h2><div style=\"height:300px\"></div><a name=\"named\" style=\"display:block;height:20px\">x</a></body>";
        let page = render(&request(source, 600, 400, 1.0, &[])).unwrap();
        let targets: Vec<Option<f32>> = page.links.iter().map(|l| l.target).collect();
        assert_eq!(targets.len(), 5);
        assert!(
            matches!(targets[0], Some(y) if (y - 534.0).abs() < 40.0),
            "{targets:?}"
        );
        assert!(
            matches!(targets[1], Some(y) if y > targets[0].unwrap() + 250.0),
            "{targets:?}"
        );
        assert_eq!(targets[2], Some(0.0));
        assert_eq!(targets[3], None);
        assert_eq!(targets[4], None);
    }

    #[test]
    fn malformed_markup_never_panics() {
        for source in [
            "",
            "<",
            "<html><body><div><div><table><td>",
            "\u{0}\u{feff}<p>",
        ] {
            let page = render(&request(source, 100, 100, 1.0, &[ORIGIN])).unwrap();
            assert_eq!(page.tiles.len(), 1, "{source:?}");
        }
    }
}
