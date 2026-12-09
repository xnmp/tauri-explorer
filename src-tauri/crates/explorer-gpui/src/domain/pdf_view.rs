//! The PDF viewer's geometry and input rules (`domain/pdf-preview.ts`,
//! `PdfPreview.svelte`): fit scale, zoom about an anchor, bounded pan,
//! resize, the toolbar's density, which links may open, what a key does,
//! and the pointer's pan gesture with its link intent (#728, #729, #1010,
//! #1583).
//!
//! All lengths are layout pixels of the viewport (design pixels docked,
//! unscaled pixels fullscreen, where the pane cancels the app zoom), with
//! anchors and pans measured from the viewport's centre. Pointer positions
//! are converted once, at the UI boundary (#728: never divide by the app
//! zoom twice).

/// A width and height.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// A point or offset.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// The page's magnification over fit (1 = fit) and its pan from centred.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PdfView {
    pub zoom: f32,
    pub pan: Point,
}

/// The whole page, centred.
pub const FIT: PdfView = PdfView {
    zoom: 1.0,
    pan: Point { x: 0.0, y: 0.0 },
};

impl Default for PdfView {
    fn default() -> Self {
        FIT
    }
}

impl PdfView {
    pub fn is_zoomed(&self) -> bool {
        self.zoom > 1.0
    }
}

/// The most magnification over fit.
pub const MAX_ZOOM: f32 = 8.0;
/// A zoom button's or key's step.
pub const ZOOM_STEP: f32 = 0.1;
/// A Ctrl+wheel notch's factor.
pub const WHEEL_FACTOR: f32 = 1.15;
/// An arrow key's pan while zoomed.
pub const KEY_PAN: f32 = 60.0;
/// The page's margin inside the viewport at fit.
const MARGIN: f32 = 16.0;
/// How far a press moves before it is a drag, not a click.
pub const DRAG_SLOP: f32 = 3.0;

/// The magnification's label: whole percent.
pub fn zoom_label(zoom: f32) -> String {
    format!("{}%", (zoom * 100.0).round() as i32)
}

/// How much of the toolbar fits one row (#1583): `Regular` spacing,
/// `Compact` spacing (every control), or `Minimal` (page navigation and
/// fullscreen; zoom stays on the keyboard, Ctrl+wheel and the wider
/// fullscreen bar). Unmeasured (0) is `Regular`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Density {
    Regular,
    Compact,
    Minimal,
}

pub const COMPACT_BELOW: f32 = 331.0;
pub const MINIMAL_BELOW: f32 = 270.0;

pub fn density(width: f32) -> Density {
    if !width.is_finite() || width <= 0.0 || width >= COMPACT_BELOW {
        Density::Regular
    } else if width >= MINIMAL_BELOW {
        Density::Compact
    } else {
        Density::Minimal
    }
}

fn positive(v: f32) -> bool {
    v.is_finite() && v > 0.0
}

/// The scale that fits `page` in `viewport` with a 16px margin; 0 when
/// either is unmeasured.
pub fn fit_scale(page: Size, viewport: Size) -> f32 {
    if ![page.width, page.height, viewport.width, viewport.height]
        .into_iter()
        .all(positive)
    {
        return 0.0;
    }
    ((viewport.width - MARGIN * 2.0).max(1.0) / page.width)
        .min((viewport.height - MARGIN * 2.0).max(1.0) / page.height)
}

/// The pan kept within reach: the page's far edges, plus the margin.
fn constrain(pan: Point, content: Size, viewport: Size) -> Point {
    let clamp = |value: f32, length: f32, available: f32| {
        let limit = ((length - available) / 2.0 + MARGIN).max(0.0);
        let value = if value.is_finite() { value } else { 0.0 };
        value.clamp(-limit, limit)
    };
    Point::new(
        clamp(pan.x, content.width, viewport.width),
        clamp(pan.y, content.height, viewport.height),
    )
}

/// The page's drawn size at `view`.
pub fn page_size(view: PdfView, page: Size, viewport: Size) -> Size {
    let scale = fit_scale(page, viewport) * view.zoom;
    Size::new(page.width * scale, page.height * scale)
}

/// `view` at `next` magnification (clamped to 1..8), keeping the point
/// under `anchor` (from the viewport's centre) in place. Fit recentres.
pub fn zoom(view: PdfView, next: f32, anchor: Point, page: Size, viewport: Size) -> PdfView {
    let zoom = if next.is_finite() { next } else { 1.0 }.clamp(1.0, MAX_ZOOM);
    if zoom == 1.0 {
        return FIT;
    }
    let ratio = zoom / view.zoom;
    PdfView {
        zoom,
        pan: constrain(
            Point::new(
                anchor.x - (anchor.x - view.pan.x) * ratio,
                anchor.y - (anchor.y - view.pan.y) * ratio,
            ),
            page_size(
                PdfView {
                    zoom,
                    pan: view.pan,
                },
                page,
                viewport,
            ),
            viewport,
        ),
    }
}

/// `view` panned by `delta`, within reach.
pub fn pan(view: PdfView, delta: Point, page: Size, viewport: Size) -> PdfView {
    PdfView {
        pan: constrain(
            Point::new(view.pan.x + delta.x, view.pan.y + delta.y),
            page_size(view, page, viewport),
            viewport,
        ),
        ..view
    }
}

/// `view` after the viewport went from `previous` to `next`: the pan
/// follows the fit scale; at fit (or unmeasured) it stays fit.
pub fn resize(view: PdfView, page: Size, previous: Size, next: Size) -> PdfView {
    let (old, new) = (fit_scale(page, previous), fit_scale(page, next));
    if old == 0.0 || new == 0.0 || view.zoom == 1.0 {
        return FIT;
    }
    let content = Size::new(page.width * new * view.zoom, page.height * new * view.zoom);
    PdfView {
        pan: constrain(
            Point::new(view.pan.x * new / old, view.pan.y * new / old),
            content,
            next,
        ),
        ..view
    }
}

/// The page's box in the viewport (from its top left): centred, then
/// panned.
pub fn placement(view: PdfView, page: Size, viewport: Size) -> (Point, Size) {
    let size = page_size(view, page, viewport);
    (
        Point::new(
            (viewport.width - size.width) / 2.0 + view.pan.x,
            (viewport.height - size.height) / 2.0 + view.pan.y,
        ),
        size,
    )
}

/// The topmost link under `at` (viewport units from its top left) on
/// `page` drawn at `view`; `rects` are `[x, y, width, height]` in page
/// units from the page's top left, in drawing order.
pub fn link_at(
    rects: impl IntoIterator<Item = [f32; 4]>,
    view: PdfView,
    page: Size,
    viewport: Size,
    at: Point,
) -> Option<usize> {
    let (origin, size) = placement(view, page, viewport);
    if !positive(page.width) || !positive(size.width) {
        return None;
    }
    let scale = size.width / page.width;
    let (x, y) = ((at.x - origin.x) / scale, (at.y - origin.y) / scale);
    rects
        .into_iter()
        .enumerate()
        .filter(|(_, [rx, ry, rw, rh])| x >= *rx && x < rx + rw && y >= *ry && y < ry + rh)
        .map(|(i, _)| i)
        .last()
}

/// `url` when the preview may open it: an absolute `http`, `https` or
/// `mailto` URL (`safePdfLink`). PDF actions and file or script URLs are
/// never opened.
pub fn safe_link(url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let (scheme, rest) = url.split_once(':')?;
    let scheme = scheme.to_ascii_lowercase();
    let ok = match scheme.as_str() {
        "http" | "https" => rest.starts_with("//") && rest.len() > 2,
        "mailto" => !rest.is_empty(),
        _ => false,
    };
    ok.then(|| url.to_string())
}

/// What a key does to the viewer (`PdfPreview.svelte` `keydown`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PdfKey {
    ZoomIn,
    ZoomOut,
    Fit,
    /// Select the page this many away.
    Page(i32),
    First,
    Last,
    ToggleFullscreen,
    /// Pan while zoomed.
    Pan(Point),
    /// The previous or next file (docked, at fit).
    Sibling(i32),
}

/// What `key` (GPUI's name, `key_char` its character) does with the
/// viewport focused, `fullscreen` or not, `zoomed` or not. Fullscreen
/// Left/Right select pages before anything else (#1010); docked, they pan
/// a zoomed page, else step to the sibling file.
pub fn key(key: &str, key_char: Option<&str>, fullscreen: bool, zoomed: bool) -> Option<PdfKey> {
    let typed = key_char.unwrap_or(key);
    Some(match (key, typed) {
        (_, "+" | "=") => PdfKey::ZoomIn,
        (_, "-" | "_") => PdfKey::ZoomOut,
        (_, "0") => PdfKey::Fit,
        ("pagedown", _) => PdfKey::Page(1),
        ("pageup", _) => PdfKey::Page(-1),
        ("right", _) if fullscreen => PdfKey::Page(1),
        ("left", _) if fullscreen => PdfKey::Page(-1),
        ("home", _) => PdfKey::First,
        ("end", _) => PdfKey::Last,
        ("enter", _) => PdfKey::ToggleFullscreen,
        ("left" | "right" | "up" | "down", _) if zoomed => PdfKey::Pan(match key {
            "left" => Point::new(KEY_PAN, 0.0),
            "right" => Point::new(-KEY_PAN, 0.0),
            "up" => Point::new(0.0, KEY_PAN),
            _ => Point::new(0.0, -KEY_PAN),
        }),
        ("left", _) => PdfKey::Sibling(-1),
        ("right", _) => PdfKey::Sibling(1),
        _ => return None,
    })
}

/// The page `delta` away from `current` (1-based), within `1..=count`.
pub fn step_page(current: u32, delta: i32, count: u32) -> u32 {
    (current as i64 + delta as i64).clamp(1, count.max(1) as i64) as u32
}

/// What a click on the viewport does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    Nothing,
    /// Activate this link (an index into the page's links).
    Link(usize),
    ToggleFullscreen,
}

/// The viewport's pointer: a press on a zoomed page pans it by drag, and
/// a press on a link opens it only if it was a click (#729). The
/// viewing surface owns both, so a drag that starts on a link never
/// activates it, and a link pressed without moving is opened by the
/// release even though the drag owner captured the pointer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pointer {
    gesture: Option<Gesture>,
    /// The link a completed, unmoved gesture started on: the click that
    /// follows the release activates it.
    released_link: Option<usize>,
    /// The click that follows a moved or cancelled gesture does nothing.
    suppress_click: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Gesture {
    start: Point,
    last: Point,
    moved: bool,
    link: Option<usize>,
}

impl Pointer {
    /// A press at `at` over `link` on a page at `zoomed`; whether a pan
    /// started (the viewport shows the grabbing cursor).
    pub fn press(&mut self, at: Point, link: Option<usize>, zoomed: bool) -> bool {
        self.suppress_click = false;
        self.released_link = None;
        if !zoomed {
            return false;
        }
        self.gesture = Some(Gesture {
            start: at,
            last: at,
            moved: false,
            link,
        });
        true
    }

    /// The pointer moved to `at`: the pan delta, while panning.
    pub fn moved(&mut self, at: Point) -> Option<Point> {
        let g = self.gesture.as_mut()?;
        let delta = Point::new(at.x - g.last.x, at.y - g.last.y);
        g.moved |= (at.x - g.start.x).hypot(at.y - g.start.y) > DRAG_SLOP;
        g.last = at;
        Some(delta)
    }

    /// The button came up at `at`: the last movement's delta (consumed,
    /// not lost), while panning.
    pub fn release(&mut self, at: Point) -> Option<Point> {
        let delta = self.moved(at)?;
        let g = self.gesture.take()?;
        self.suppress_click = g.moved;
        self.released_link = g.link;
        Some(delta)
    }

    /// The gesture ended without a release (focus lost, the view resized
    /// or reset): its click does nothing.
    pub fn cancel(&mut self) {
        if self.gesture.take().is_some() {
            self.suppress_click = true;
        }
        self.released_link = None;
    }

    pub fn is_panning(&self) -> bool {
        self.gesture.is_some()
    }

    /// The click after a release, over `link` (if any): a suppressed click
    /// does nothing; a link opens; at fit, a ready page toggles fullscreen.
    pub fn click(&mut self, link: Option<usize>, ready: bool, at_fit: bool) -> Click {
        let link = link.or(self.released_link.take());
        self.released_link = None;
        if std::mem::take(&mut self.suppress_click) {
            return Click::Nothing;
        }
        match link {
            Some(link) => Click::Link(link),
            None if ready && at_fit => Click::ToggleFullscreen,
            None => Click::Nothing,
        }
    }
}

/// What the wheel does: Ctrl zooms about the pointer by a notch, a
/// zoomed page pans, otherwise a vertical turn steps a page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Wheel {
    Zoom { factor: f32 },
    Pan(Point),
    Page(i32),
    Nothing,
}

pub fn wheel(delta: Point, ctrl: bool, zoomed: bool) -> Wheel {
    if ctrl {
        if delta.y == 0.0 {
            return Wheel::Nothing;
        }
        // GPUI's delta is the content's motion: up (positive) zooms in, as
        // the browser's negative deltaY does.
        return Wheel::Zoom {
            factor: if delta.y > 0.0 {
                WHEEL_FACTOR
            } else {
                1.0 / WHEEL_FACTOR
            },
        };
    }
    if zoomed {
        return Wheel::Pan(delta);
    }
    if delta.y != 0.0 {
        // Content moving up (negative) is the next page.
        Wheel::Page(if delta.y < 0.0 { 1 } else { -1 })
    } else {
        Wheel::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: Size = Size::new(600.0, 800.0);
    const VIEW: Size = Size::new(400.0, 500.0);

    #[test]
    fn fit_keeps_a_margin_and_needs_both_sizes() {
        assert!((fit_scale(PAGE, VIEW) - (468.0 / 800.0)).abs() < 1e-6);
        assert_eq!(fit_scale(PAGE, Size::new(0.0, 500.0)), 0.0);
        assert_eq!(fit_scale(Size::new(f32::NAN, 1.0), VIEW), 0.0);
        // A tiny viewport still gives a positive scale.
        assert!(fit_scale(PAGE, Size::new(10.0, 10.0)) > 0.0);
    }

    #[test]
    fn zoom_keeps_the_anchor_in_place_and_fit_recentres() {
        let anchor = Point::new(50.0, -40.0);
        let z = zoom(FIT, 2.0, anchor, PAGE, VIEW);
        assert_eq!(z.zoom, 2.0);
        // The page point under the anchor stays under it.
        let before = placement(FIT, PAGE, VIEW);
        let after = placement(z, PAGE, VIEW);
        let a = Point::new(VIEW.width / 2.0 + anchor.x, VIEW.height / 2.0 + anchor.y);
        let u0 = (
            (a.x - before.0.x) / before.1.width,
            (a.y - before.0.y) / before.1.height,
        );
        let u1 = (
            (a.x - after.0.x) / after.1.width,
            (a.y - after.0.y) / after.1.height,
        );
        assert!((u0.0 - u1.0).abs() < 1e-4 && (u0.1 - u1.1).abs() < 1e-4);
        assert_eq!(zoom(z, 1.0, anchor, PAGE, VIEW), FIT);
        assert_eq!(zoom(z, 0.5, anchor, PAGE, VIEW), FIT, "never below fit");
        assert_eq!(zoom(z, 100.0, anchor, PAGE, VIEW).zoom, MAX_ZOOM);
        assert_eq!(zoom(z, f32::NAN, anchor, PAGE, VIEW), FIT);
        // A centred zoom stays centred (#728).
        let centred = zoom(FIT, 1.3, Point::default(), PAGE, VIEW);
        assert_eq!(centred.pan, Point::default());
    }

    #[test]
    fn pan_reaches_the_far_edges_and_no_further() {
        let z = zoom(FIT, 4.0, Point::default(), PAGE, VIEW);
        let size = page_size(z, PAGE, VIEW);
        let far = pan(z, Point::new(1e6, -1e6), PAGE, VIEW);
        let limit = (size.width - VIEW.width) / 2.0 + 16.0;
        assert!((far.pan.x - limit).abs() < 1e-3);
        assert!((far.pan.y + (size.height - VIEW.height) / 2.0 + 16.0).abs() < 1e-3);
        // The page's corner is reachable, with the margin.
        let (origin, _) = placement(far, PAGE, VIEW);
        assert!((origin.x - 16.0).abs() < 1e-3);
        // At fit nothing pans.
        assert_eq!(
            pan(FIT, Point::new(30.0, 30.0), PAGE, VIEW).pan,
            Point::default()
        );
        let nan = pan(z, Point::new(f32::NAN, 0.0), PAGE, VIEW);
        assert_eq!(nan.pan.x, 0.0);
    }

    #[test]
    fn resize_scales_the_pan_and_keeps_fit_fit() {
        let z = pan(
            zoom(FIT, 3.0, Point::default(), PAGE, VIEW),
            Point::new(40.0, 0.0),
            PAGE,
            VIEW,
        );
        let bigger = Size::new(800.0, 1000.0);
        let r = resize(z, PAGE, VIEW, bigger);
        let ratio = fit_scale(PAGE, bigger) / fit_scale(PAGE, VIEW);
        assert!((r.pan.x - 40.0 * ratio).abs() < 1e-3);
        assert_eq!(r.zoom, 3.0);
        assert_eq!(resize(FIT, PAGE, VIEW, bigger), FIT);
        assert_eq!(resize(z, PAGE, Size::default(), bigger), FIT);
    }

    #[test]
    fn the_toolbar_tightens_then_drops_zoom_as_it_narrows() {
        assert_eq!(density(0.0), Density::Regular);
        assert_eq!(density(420.0), Density::Regular);
        assert_eq!(density(331.0), Density::Regular);
        assert_eq!(density(330.0), Density::Compact);
        assert_eq!(density(280.0), Density::Compact);
        assert_eq!(density(270.0), Density::Compact);
        assert_eq!(density(269.0), Density::Minimal);
        assert_eq!(density(160.0), Density::Minimal);
        assert_eq!(density(f32::NAN), Density::Regular);
    }

    #[test]
    fn a_link_is_hit_where_it_is_drawn_at_any_zoom_or_pan() {
        let rects = [[50.0, 600.0, 190.0, 25.0], [60.0, 605.0, 10.0, 10.0]];
        for view in [
            FIT,
            pan(
                zoom(FIT, 2.5, Point::new(30.0, 10.0), PAGE, VIEW),
                Point::new(-20.0, 40.0),
                PAGE,
                VIEW,
            ),
        ] {
            let (origin, size) = placement(view, PAGE, VIEW);
            let s = size.width / PAGE.width;
            let at = |x: f32, y: f32| Point::new(origin.x + x * s, origin.y + y * s);
            assert_eq!(link_at(rects, view, PAGE, VIEW, at(100.0, 610.0)), Some(0));
            assert_eq!(
                link_at(rects, view, PAGE, VIEW, at(65.0, 610.0)),
                Some(1),
                "topmost"
            );
            assert_eq!(link_at(rects, view, PAGE, VIEW, at(100.0, 590.0)), None);
            assert_eq!(
                link_at(rects, view, PAGE, VIEW, at(240.0, 610.0)),
                None,
                "right edge is out"
            );
        }
        assert_eq!(
            link_at(rects, FIT, PAGE, Size::default(), Point::default()),
            None
        );
    }

    #[test]
    fn only_web_and_mail_links_open() {
        assert_eq!(
            safe_link("https://example.com/pdf-proof").as_deref(),
            Some("https://example.com/pdf-proof")
        );
        assert!(safe_link("HTTP://example.com").is_some());
        assert!(safe_link("mailto:someone@example.com").is_some());
        for bad in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,x",
            "https:",
            "http:/x",
            "relative/path",
            "https://a b",
            "",
        ] {
            assert_eq!(safe_link(bad), None, "{bad}");
        }
    }

    #[test]
    fn fullscreen_arrows_select_pages_before_pan_or_siblings() {
        assert_eq!(key("right", None, true, false), Some(PdfKey::Page(1)));
        assert_eq!(
            key("left", None, true, true),
            Some(PdfKey::Page(-1)),
            "even zoomed (#1010)"
        );
        assert_eq!(key("right", None, false, false), Some(PdfKey::Sibling(1)));
        assert_eq!(
            key("left", None, false, true),
            Some(PdfKey::Pan(Point::new(KEY_PAN, 0.0)))
        );
        assert_eq!(
            key("down", None, true, true),
            Some(PdfKey::Pan(Point::new(0.0, -KEY_PAN)))
        );
        assert_eq!(key("down", None, true, false), None);
        assert_eq!(key("pagedown", None, false, false), Some(PdfKey::Page(1)));
        assert_eq!(key("=", Some("+"), false, false), Some(PdfKey::ZoomIn));
        assert_eq!(key("-", Some("-"), false, false), Some(PdfKey::ZoomOut));
        assert_eq!(key("0", Some("0"), true, false), Some(PdfKey::Fit));
        assert_eq!(key("home", None, true, false), Some(PdfKey::First));
        assert_eq!(key("end", None, true, false), Some(PdfKey::Last));
        assert_eq!(
            key("enter", None, false, false),
            Some(PdfKey::ToggleFullscreen)
        );
        assert_eq!(key("a", Some("a"), false, false), None);
        assert_eq!(step_page(1, -1, 3), 1);
        assert_eq!(step_page(3, 1, 3), 3);
        assert_eq!(step_page(2, 1, 3), 3);
        assert_eq!(step_page(1, 1, 0), 1);
    }

    #[test]
    fn a_drag_over_a_link_never_opens_it_and_a_click_does() {
        let mut p = Pointer::default();
        // Zoomed: a press on link 0 that moves pans, and its click is
        // swallowed.
        assert!(p.press(Point::new(10.0, 10.0), Some(0), true));
        assert_eq!(
            p.moved(Point::new(40.0, -20.0)),
            Some(Point::new(30.0, -30.0))
        );
        assert_eq!(
            p.release(Point::new(45.0, -20.0)),
            Some(Point::new(5.0, 0.0)),
            "last motion kept"
        );
        assert_eq!(p.click(None, true, false), Click::Nothing);
        // A still press on the link opens it on release, even though the
        // release is over the viewport, not the link.
        assert!(p.press(Point::new(10.0, 10.0), Some(1), true));
        p.release(Point::new(11.0, 11.0));
        assert_eq!(p.click(None, true, false), Click::Link(1));
        assert_eq!(p.click(None, true, false), Click::Nothing, "once");
        // At fit: a link opens, empty page toggles fullscreen, not before
        // the page is ready.
        assert!(!p.press(Point::default(), Some(0), false));
        assert_eq!(p.click(Some(0), true, true), Click::Link(0));
        p.press(Point::default(), None, false);
        assert_eq!(p.click(None, true, true), Click::ToggleFullscreen);
        p.press(Point::default(), None, false);
        assert_eq!(p.click(None, false, true), Click::Nothing);
        // A cancelled gesture swallows its click and later motion.
        p.press(Point::default(), Some(0), true);
        p.cancel();
        assert!(!p.is_panning());
        assert_eq!(p.moved(Point::new(70.0, 70.0)), None);
        assert_eq!(p.click(None, true, false), Click::Nothing);
    }

    #[test]
    fn the_wheel_zooms_pans_or_turns_pages() {
        assert_eq!(
            wheel(Point::new(0.0, 5.0), true, false),
            Wheel::Zoom {
                factor: WHEEL_FACTOR
            }
        );
        assert_eq!(
            wheel(Point::new(0.0, -5.0), true, true),
            Wheel::Zoom {
                factor: 1.0 / WHEEL_FACTOR
            }
        );
        assert_eq!(
            wheel(Point::new(3.0, 4.0), false, true),
            Wheel::Pan(Point::new(3.0, 4.0))
        );
        assert_eq!(wheel(Point::new(0.0, -4.0), false, false), Wheel::Page(1));
        assert_eq!(wheel(Point::new(0.0, 4.0), false, false), Wheel::Page(-1));
        assert_eq!(wheel(Point::new(4.0, 0.0), false, false), Wheel::Nothing);
        assert_eq!(zoom_label(4.6), "460%");
        assert_eq!(zoom_label(1.0999999), "110%");
    }
}
