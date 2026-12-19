//! The HTML preview's page, drawn by the out-of-process helper in tiles
//! (`model::html_raster`, LB:html-preview-r1). The WebView lays a file's
//! HTML out in a sandboxed frame; the shell lays it out with Blitz (HTML and
//! CSS: stylo, taffy) in the helper and shows the page as pictures, so file
//! markup is never parsed or laid out in the shell's process.
//!
//! A page is laid out once per [`Paint`] (its layout width and viewport
//! height in CSS pixels, and the device pixels per CSS pixel it is drawn
//! at) and drawn in [`TILE`]-pixel squares, only those near the viewport,
//! so a long document costs what is on screen, not its height. Everything
//! here is in device pixels unless it says CSS.

/// A tile's side, device pixels.
pub const TILE: u32 = 1024;
/// The widest page drawn, device pixels: a wider one is drawn at a smaller
/// scale and shown magnified.
pub const MAX_DEVICE_WIDTH: u32 = 16_384;
/// The most device pixels per CSS pixel (3x zoom on a 2x display is 6).
pub const MAX_SCALE: f32 = 8.0;
/// The smallest: a 0.1 Fit on a 1x display.
pub const MIN_SCALE: f32 = 1.0 / 64.0;
/// The widest and tallest layout viewport, CSS pixels.
pub const MAX_LAYOUT: u32 = 16_384;
/// The tallest page shown, CSS pixels: past it a document is cut.
pub const MAX_DOCUMENT_HEIGHT: f32 = 1_000_000.0;
/// The most bytes the layer of fixed boxes may take (RGBA): a larger
/// viewport leaves them in the tiles.
pub const MAX_PINNED_BYTES: u64 = 64 * 1024 * 1024;
/// The most tiles one request draws (4 MB each).
pub const MAX_TILES_PER_REQUEST: usize = 16;
/// The most tiles a preview holds; past it, the farthest from view go.
pub const MAX_HELD: usize = 48;

/// One tile of the page: its row and column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Tile {
    pub row: u32,
    pub col: u32,
}

/// How a page is laid out and drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paint {
    /// The layout viewport's width (`html_zoom::Frame::width`), CSS px.
    pub width: u32,
    /// The layout viewport's height (what `vh` and height media queries
    /// see: the pane's height at the paint scale), CSS px.
    pub height: u32,
    /// Device pixels per CSS pixel.
    pub scale: f32,
    /// The text selected (LB:html-preview-r3). It is part of the paint, so
    /// the tiles with its highlight replace the plain ones as a zoom's do.
    pub selection: Option<Selection>,
}

/// How far a selection grows around each of its ends: a click and drag
/// selects characters, a double click words, a triple click blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Char,
    Word,
    /// The whole paragraph (the text run between two block boundaries).
    Block,
}

/// The text selected: the page's CSS pixels where the press began and where
/// the pointer now is, grown by `unit` at both ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub points: [i32; 4],
    pub unit: Unit,
}

impl Selection {
    /// The selection a press, its click count and the pointer make.
    pub fn new(points: [i32; 4], unit: Unit) -> Self {
        Self { points, unit }
    }

    /// Whether the pointer is after the press in reading order.
    pub fn forward(&self) -> bool {
        let [ax, ay, fx, fy] = self.points;
        (fy, fx) >= (ay, ax)
    }
}

/// The byte range of `text` that a `unit` around `offset` covers: the run of
/// letters and digits, of spaces or of other characters the offset is in
/// (the one before it at the text's end), or all of it.
pub fn grow(text: &str, offset: usize, unit: Unit) -> (usize, usize) {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    match unit {
        Unit::Char => (offset, offset),
        Unit::Block => (0, text.len()),
        Unit::Word => {
            #[derive(PartialEq)]
            enum Class {
                Word,
                Space,
                Other,
            }
            let class = |c: char| {
                if c.is_alphanumeric() || c == '_' {
                    Class::Word
                } else if c.is_whitespace() {
                    Class::Space
                } else {
                    Class::Other
                }
            };
            let at = text[offset..]
                .chars()
                .next()
                .or_else(|| text[..offset].chars().next_back());
            let Some(at) = at else {
                return (offset, offset);
            };
            let want = class(at);
            let start = text[..offset]
                .char_indices()
                .rev()
                .take_while(|&(_, c)| class(c) == want)
                .last()
                .map_or(offset, |(i, _)| i);
            let end = text[offset..]
                .char_indices()
                .find(|&(_, c)| class(c) != want)
                .map_or(text.len(), |(i, _)| offset + i);
            (start.min(offset), end.max(offset))
        }
    }
}

/// Logical pixels a second the page scrolls while a selection is dragged
/// `past` logical pixels beyond the viewport's top or bottom: the further
/// out, the faster, as a browser's does. Zero inside it.
pub fn drag_scroll_speed(past: f32) -> f32 {
    if !past.is_finite() || past <= 0.0 {
        return 0.0;
    }
    (120.0 + past * 12.0).min(1600.0)
}

fn finite_or(v: f32, or: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        or
    }
}

/// The paint for a layout `width` by `height` CSS pixels shown at
/// `zoom` (CSS to design pixels) on a display of `device` device pixels
/// per design pixel. The scale is quantised to 1/64 (so a resize by a
/// fraction of a pixel draws nothing again) and capped so the page stays
/// within [`MAX_DEVICE_WIDTH`].
pub fn paint(width: f32, height: f32, zoom: f32, device: f32) -> Paint {
    let side = |v: f32| (finite_or(v, 1.0).round().max(1.0) as u32).min(MAX_LAYOUT);
    let width = side(width);
    let height = side(height);
    let wanted = finite_or(zoom * device, 1.0).clamp(MIN_SCALE, MAX_SCALE);
    let cap = MAX_DEVICE_WIDTH as f32 / width as f32;
    let scale = ((wanted.min(cap) * 64.0).floor() / 64.0).max(MIN_SCALE);
    Paint {
        width,
        height,
        scale,
        selection: None,
    }
}

impl Paint {
    /// The page's device size for a document `height` CSS pixels tall
    /// (at least the viewport: the page's background fills it, as the
    /// frame's canvas does).
    pub fn device_size(&self, height: f32) -> (u32, u32) {
        let height = finite_or(height, 0.0).clamp(
            self.height as f32,
            MAX_DOCUMENT_HEIGHT.max(self.height as f32),
        );
        let px = |v: f32| ((v * self.scale).ceil().max(1.0)) as u32;
        (px(self.width as f32), px(height))
    }

    /// The layout viewport's device size: the layer of the page's
    /// viewport-anchored boxes (`position: fixed`) is this big. Absent when
    /// it would take more than [`MAX_PINNED_BYTES`].
    pub fn viewport_size(&self) -> (u32, u32) {
        let px = |v: u32| ((v as f32 * self.scale).ceil().max(1.0)) as u32;
        (px(self.width), px(self.height))
    }

    /// The grid of tiles: columns, rows.
    pub fn grid(&self, height: f32) -> (u32, u32) {
        let (w, h) = self.device_size(height);
        (w.div_ceil(TILE), h.div_ceil(TILE))
    }

    /// A tile's size, device pixels (the last row and column are cut to
    /// the page); `None` past the page.
    pub fn tile_size(&self, height: f32, tile: Tile) -> Option<(u32, u32)> {
        let (w, h) = self.device_size(height);
        let (x, y) = (tile.col.checked_mul(TILE)?, tile.row.checked_mul(TILE)?);
        if x >= w || y >= h {
            return None;
        }
        Some(((w - x).min(TILE), (h - y).min(TILE)))
    }

    /// Whether `other` lays the document out the same (only its selection
    /// may differ), so the document is as tall.
    pub fn same_layout(&self, other: &Paint) -> bool {
        self.same(&Paint {
            selection: self.selection,
            ..*other
        })
    }

    /// Whether `other` draws the same pictures.
    pub fn same(&self, other: &Paint) -> bool {
        self == other
    }
}

/// The tiles to show for a view of the page `view` (device pixels: left,
/// top, width, height), the nearest first, with a row of margin above and
/// below and a column either side. `height` is the document's CSS height
/// once known; before, only the rows down to the view's bottom (and the
/// margin) are asked for.
pub fn wanted(paint: &Paint, height: Option<f32>, view: [f32; 4]) -> Vec<Tile> {
    let [x, y, w, h] = view.map(|v| finite_or(v, 0.0).max(0.0));
    let (cols, rows) = paint.grid(height.unwrap_or(paint.height as f32));
    let rows = match height {
        Some(_) => rows,
        None => rows.max((((y + h) / TILE as f32).ceil() as u32).saturating_add(1)),
    };
    let first = |v: f32| ((v / TILE as f32).floor() as u32).saturating_sub(1);
    let last = |v: f32, n: u32| {
        ((v / TILE as f32).floor() as u32)
            .saturating_add(1)
            .min(n.saturating_sub(1))
    };
    let (r0, r1) = (first(y), last(y + h, rows));
    let (c0, c1) = (first(x), last(x + w, cols));
    let centre = ((x + w / 2.0) / TILE as f32, (y + h / 2.0) / TILE as f32);
    let mut tiles: Vec<Tile> = (r0..=r1)
        .flat_map(|row| (c0..=c1).map(move |col| Tile { row, col }))
        .filter(|t| t.row < rows && t.col < cols)
        .collect();
    let distance = |t: &Tile| {
        let dx = t.col as f32 + 0.5 - centre.0;
        let dy = t.row as f32 + 0.5 - centre.1;
        dx * dx + dy * dy
    };
    tiles.sort_by(|a, b| distance(a).total_cmp(&distance(b)).then(a.cmp(b)));
    tiles
}

/// The next request: up to [`MAX_TILES_PER_REQUEST`] of `wanted` (in its
/// order) that are neither held nor asked for.
pub fn next_request(wanted: &[Tile], known: impl Fn(&Tile) -> bool) -> Vec<Tile> {
    wanted
        .iter()
        .filter(|t| !known(t))
        .take(MAX_TILES_PER_REQUEST)
        .copied()
        .collect()
}

/// The held tiles to let go of so at most `cap` stay: never a wanted one,
/// the farthest from the wanted ones first.
pub fn evict(held: &[Tile], wanted: &[Tile], cap: usize) -> Vec<Tile> {
    if held.len() <= cap {
        return Vec::new();
    }
    let distance = |t: &Tile| {
        wanted
            .iter()
            .map(|w| t.row.abs_diff(w.row).max(t.col.abs_diff(w.col)))
            .min()
            .unwrap_or(u32::MAX)
    };
    let mut spare: Vec<Tile> = held
        .iter()
        .filter(|t| !wanted.contains(t))
        .copied()
        .collect();
    spare.sort_by_key(|t| std::cmp::Reverse(distance(t)));
    spare.truncate(held.len() - cap);
    spare
}

/// Whether the tiles of a superseded paint `landed` (a job that finished
/// after a zoom moved on) are a better underlay for the `current` paint
/// than the `stale` one drawn under it now. Only a paint of the same layout
/// width lines up. Zoom keeps the view's centre, so a paint at the current
/// scale or below holds the whole view: one that does beats one that does
/// not; of two that do, the sharper wins, of two that do not, the one
/// nearer the current scale.
pub fn better_underlay(landed: &Paint, current: &Paint, stale: Option<&Paint>) -> bool {
    if landed.width != current.width {
        return false;
    }
    let Some(stale) = stale.filter(|s| s.width == current.width) else {
        return true;
    };
    let covers = |p: &Paint| p.scale <= current.scale;
    match (covers(landed), covers(stale)) {
        (true, false) => true,
        (false, true) => false,
        (true, true) => landed.scale > stale.scale,
        (false, false) => landed.scale < stale.scale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_grows_to_its_run_and_a_block_to_the_whole_text() {
        let text = "Alpha, beta  gamma";
        assert_eq!(grow(text, 8, Unit::Word), (7, 11), "inside beta");
        assert_eq!(grow(text, 7, Unit::Word), (7, 11), "at its start");
        assert_eq!(grow(text, 11, Unit::Word), (11, 13), "the spaces after it");
        assert_eq!(grow(text, 5, Unit::Word), (5, 6), "the comma alone");
        assert_eq!(
            grow(text, text.len(), Unit::Word),
            (13, 18),
            "the text's end"
        );
        assert_eq!(grow(text, 8, Unit::Block), (0, text.len()));
        assert_eq!(grow(text, 8, Unit::Char), (8, 8));
    }

    #[test]
    fn growing_is_safe_on_empty_text_and_inside_a_character() {
        assert_eq!(grow("", 0, Unit::Word), (0, 0));
        assert_eq!(grow("", 9, Unit::Block), (0, 0));
        // Offset 1 is inside the two-byte 'é'.
        assert_eq!(grow("éa b", 1, Unit::Word), (0, 3));
        assert_eq!(grow("x", usize::MAX, Unit::Word), (0, 1));
    }

    #[test]
    fn dragging_scrolls_faster_the_further_past_the_edge() {
        assert_eq!(drag_scroll_speed(0.0), 0.0);
        assert_eq!(drag_scroll_speed(-30.0), 0.0);
        assert_eq!(drag_scroll_speed(f32::NAN), 0.0);
        assert!(drag_scroll_speed(10.0) < drag_scroll_speed(100.0));
        assert_eq!(drag_scroll_speed(1.0e9), 1600.0);
    }

    #[test]
    fn a_selection_is_forward_when_the_pointer_is_after_the_press() {
        let at = |points| Selection::new(points, Unit::Char).forward();
        assert!(at([10, 10, 50, 10]));
        assert!(at([50, 10, 5, 30]), "a later line, further left");
        assert!(!at([50, 10, 5, 10]));
        assert!(!at([50, 30, 90, 10]));
    }

    #[test]
    fn the_underlay_is_the_sharpest_paint_that_holds_the_view() {
        let at = |scale: f32| Paint {
            width: 1280,
            height: 800,
            scale,
            selection: None,
        };
        let current = at(2.0);
        // Below the current scale it holds the view; the sharper wins.
        assert!(better_underlay(&at(1.5), &current, Some(&at(1.0))));
        assert!(!better_underlay(&at(1.0), &current, Some(&at(1.5))));
        // Holding the view beats not holding it.
        assert!(better_underlay(&at(1.5), &current, Some(&at(3.0))));
        assert!(!better_underlay(&at(3.0), &current, Some(&at(1.5))));
        // Neither holds it: the nearer.
        assert!(better_underlay(&at(2.5), &current, Some(&at(3.0))));
        // Nothing under it yet, or a stale paint of another layout width.
        assert!(better_underlay(&at(3.0), &current, None));
        let narrow = Paint {
            width: 900,
            ..at(1.0)
        };
        assert!(better_underlay(&at(1.0), &current, Some(&narrow)));
        // A paint of another layout width never lines up.
        assert!(!better_underlay(&narrow, &current, None));
    }

    #[test]
    fn the_scale_is_quantised_and_capped_by_the_page_width() {
        let p = paint(1280.0, 800.0, 0.5, 2.0);
        assert_eq!((p.width, p.height, p.scale), (1280, 800, 1.0));
        assert_eq!(paint(1280.0, 800.0, 0.3127, 1.0).scale, 20.0 / 64.0);
        // 3x zoom on a 2x display of a 4000px layout: capped at the width.
        let wide = paint(4000.0, 800.0, 3.0, 2.0);
        assert!(wide.width as f32 * wide.scale <= MAX_DEVICE_WIDTH as f32);
        assert!(wide.scale < 6.0);
        assert_eq!(paint(1280.0, 800.0, 100.0, 2.0).scale, MAX_SCALE);
    }

    #[test]
    fn malformed_sizes_never_panic_or_go_out_of_bounds() {
        for v in [f32::NAN, f32::INFINITY, -1.0, 0.0, 1e30] {
            let p = paint(v, v, v, v);
            assert!(p.width >= 1 && p.width <= MAX_LAYOUT);
            assert!(p.height >= 1 && p.height <= MAX_LAYOUT);
            assert!(p.scale >= MIN_SCALE && p.scale <= MAX_SCALE);
            assert!(p.width as f32 * p.scale <= MAX_DEVICE_WIDTH as f32 + 1.0);
            let (w, h) = p.device_size(v);
            assert!(w >= 1 && h >= 1);
            let _ = wanted(&p, Some(v), [v; 4]);
        }
    }

    #[test]
    fn the_page_is_at_least_the_viewport_and_at_most_the_cap() {
        let p = paint(1000.0, 600.0, 1.0, 1.0);
        assert_eq!(p.device_size(100.0), (1000, 600), "short: the viewport");
        assert_eq!(p.device_size(2500.0), (1000, 2500));
        assert_eq!(p.device_size(1e12).1, MAX_DOCUMENT_HEIGHT as u32);
        assert_eq!(p.grid(2500.0), (1, 3));
        assert_eq!(
            p.tile_size(2500.0, Tile { row: 2, col: 0 }),
            Some((1000, 452))
        );
        assert_eq!(p.tile_size(2500.0, Tile { row: 3, col: 0 }), None);
    }

    #[test]
    fn the_view_wants_its_tiles_and_a_margin_nearest_first() {
        let p = paint(3000.0, 800.0, 1.0, 1.0);
        // A view over rows 4-5 and columns 1-2 of a long page.
        let tiles = wanted(&p, Some(20_000.0), [1100.0, 4200.0, 900.0, 900.0]);
        let rows: Vec<u32> = tiles.iter().map(|t| t.row).collect();
        assert!(rows.iter().all(|r| (3..=6).contains(r)), "{rows:?}");
        let cols: Vec<u32> = tiles.iter().map(|t| t.col).collect();
        assert!(cols.iter().all(|c| *c <= 2), "{cols:?}: three columns");
        assert_eq!(tiles[0], Tile { row: 4, col: 1 }, "the centre first");
        // Before the height is known: down to the view and a row more.
        let first = wanted(&p, None, [0.0, 0.0, 1000.0, 800.0]);
        assert!(first.iter().all(|t| t.row <= 1));
        assert!(first.contains(&Tile { row: 0, col: 0 }));
    }

    #[test]
    fn a_request_takes_what_is_missing_up_to_its_cap() {
        let tiles: Vec<Tile> = (0..40).map(|row| Tile { row, col: 0 }).collect();
        let held = |t: &Tile| t.row < 3;
        let next = next_request(&tiles, held);
        assert_eq!(next.len(), MAX_TILES_PER_REQUEST);
        assert_eq!(next[0], Tile { row: 3, col: 0 });
        assert!(next_request(&tiles, |_| true).is_empty());
    }

    #[test]
    fn eviction_keeps_the_wanted_and_drops_the_farthest() {
        let held: Vec<Tile> = (0..10).map(|row| Tile { row, col: 0 }).collect();
        let wanted = [Tile { row: 0, col: 0 }, Tile { row: 1, col: 0 }];
        let gone = evict(&held, &wanted, 4);
        assert_eq!(gone.len(), 6);
        assert!(gone.contains(&Tile { row: 9, col: 0 }));
        assert!(!gone.iter().any(|t| wanted.contains(t)));
        assert!(evict(&held, &wanted, 10).is_empty());
        // Everything wanted: nothing to drop, whatever the cap.
        assert!(evict(&wanted, &wanted, 0).is_empty());
    }
}
