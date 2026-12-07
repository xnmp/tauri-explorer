//! The image editor's crop geometry and its opening's state
//! (`domain/image-crop.ts`, `state/image-crop-session.ts`,
//! `ImageCropCanvas.svelte`'s keyboard and fit rules). Crop edges are
//! full-resolution pixel boundaries of the oriented image; nothing here
//! knows about the screen except [`pixel_point`], which maps a pointer
//! through the image's own laid-out bounds, so app zoom, fit and scrolling
//! are applied once.

/// An image's oriented pixel dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelSize {
    pub width: u32,
    pub height: u32,
}

/// A crop: `left < right <= width`, `top < bottom <= height`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CropRect {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Edge {
    Left,
    Top,
    Right,
    Bottom,
}

impl Edge {
    pub const ALL: [Edge; 4] = [Edge::Left, Edge::Top, Edge::Right, Edge::Bottom];

    /// "left", as the WebView's ids and labels spell it.
    pub fn name(self) -> &'static str {
        match self {
            Edge::Left => "left",
            Edge::Top => "top",
            Edge::Right => "right",
            Edge::Bottom => "bottom",
        }
    }

    /// "Left", for the field labels and the slider names.
    pub fn title(self) -> &'static str {
        match self {
            Edge::Left => "Left",
            Edge::Top => "Top",
            Edge::Right => "Right",
            Edge::Bottom => "Bottom",
        }
    }

    pub fn horizontal(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }
}

/// A corner moves its two edges together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub const ALL: [Corner; 4] = [
        Corner::TopLeft,
        Corner::TopRight,
        Corner::BottomLeft,
        Corner::BottomRight,
    ];

    /// Its horizontal and vertical edge.
    pub fn edges(self) -> (Edge, Edge) {
        match self {
            Corner::TopLeft => (Edge::Left, Edge::Top),
            Corner::TopRight => (Edge::Right, Edge::Top),
            Corner::BottomLeft => (Edge::Left, Edge::Bottom),
            Corner::BottomRight => (Edge::Right, Edge::Bottom),
        }
    }

    /// "Top left", as its accessible name begins.
    pub fn title(self) -> &'static str {
        match self {
            Corner::TopLeft => "Top left",
            Corner::TopRight => "Top right",
            Corner::BottomLeft => "Bottom left",
            Corner::BottomRight => "Bottom right",
        }
    }
}

/// What a pointer gesture holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Grip {
    Edge(Edge),
    Corner(Corner),
    Move,
}

pub fn valid_size(size: PixelSize) -> bool {
    size.width > 0 && size.height > 0
}

impl CropRect {
    pub fn full(size: PixelSize) -> Self {
        Self {
            left: 0,
            top: 0,
            right: size.width,
            bottom: size.height,
        }
    }

    pub fn valid(self, size: PixelSize) -> bool {
        valid_size(size)
            && self.left < self.right
            && self.top < self.bottom
            && self.right <= size.width
            && self.bottom <= size.height
    }

    pub fn get(self, edge: Edge) -> u32 {
        match edge {
            Edge::Left => self.left,
            Edge::Top => self.top,
            Edge::Right => self.right,
            Edge::Bottom => self.bottom,
        }
    }

    fn with(mut self, edge: Edge, value: u32) -> Self {
        match edge {
            Edge::Left => self.left = value,
            Edge::Top => self.top = value,
            Edge::Right => self.right = value,
            Edge::Bottom => self.bottom = value,
        }
        self
    }

    /// The output's dimensions.
    pub fn output(self) -> PixelSize {
        PixelSize {
            width: self.right - self.left,
            height: self.bottom - self.top,
        }
    }

    /// The range `edge` can take while the other three stay and at least
    /// one output pixel remains (the sliders' `aria-valuemin`/`max`).
    pub fn bounds(self, edge: Edge, size: PixelSize) -> (u32, u32) {
        match edge {
            Edge::Left => (0, self.right.saturating_sub(1)),
            Edge::Right => (self.left + 1, size.width),
            Edge::Top => (0, self.bottom.saturating_sub(1)),
            Edge::Bottom => (self.top + 1, size.height),
        }
    }

    /// `setCropEdge`: moves one edge to `position` (rounded, clamped to
    /// its bounds); an invalid rect or position changes nothing.
    pub fn set_edge(self, edge: Edge, position: f64, size: PixelSize) -> Self {
        if !self.valid(size) || !position.is_finite() {
            return self;
        }
        let (min, max) = self.bounds(edge, size);
        let next = position.round().clamp(f64::from(min), f64::from(max)) as u32;
        self.with(edge, next)
    }

    /// `translateImageCrop`: moves the whole crop, keeping its size and
    /// clamping it inside the image.
    pub fn translate(self, dx: f64, dy: f64, size: PixelSize) -> Self {
        if !self.valid(size) || !dx.is_finite() || !dy.is_finite() {
            return self;
        }
        let shift = |delta: f64, low: u32, high: u32, limit: u32| -> i64 {
            (delta.round() as i64).clamp(-i64::from(low), i64::from(limit) - i64::from(high))
        };
        let x = shift(dx, self.left, self.right, size.width);
        let y = shift(dy, self.top, self.bottom, size.height);
        let add = |v: u32, d: i64| (i64::from(v) + d) as u32;
        Self {
            left: add(self.left, x),
            top: add(self.top, y),
            right: add(self.right, x),
            bottom: add(self.bottom, y),
        }
    }

    /// A corner dragged to `(x, y)` (both its edges, each clamped).
    pub fn set_corner(self, corner: Corner, x: f64, y: f64, size: PixelSize) -> Self {
        let (h, v) = corner.edges();
        self.set_edge(h, x, size).set_edge(v, y, size)
    }
}

/// `cropPixelPoint`: a window point over the image's laid-out bounds
/// (`left, top, width, height`), as image pixels clamped to the image.
pub fn pixel_point(
    point: (f32, f32),
    image: (f32, f32, f32, f32),
    size: PixelSize,
) -> Option<(f64, f64)> {
    let (x, y) = point;
    let (left, top, width, height) = image;
    let finite = [x, y, left, top, width, height]
        .iter()
        .all(|v| v.is_finite());
    if !valid_size(size) || !finite || width <= 0. || height <= 0. {
        return None;
    }
    let map = |v: f32, origin: f32, extent: f32, pixels: u32| {
        (f64::from(v - origin) / f64::from(extent) * f64::from(pixels)).clamp(0., f64::from(pixels))
    };
    Some((
        map(x, left, width, size.width),
        map(y, top, height, size.height),
    ))
}

/// A key on a focused edge slider: arrows move it 1 pixel (10 with
/// Shift) in its axis, Home and End go to its bounds. `None` leaves the
/// key to others.
pub fn key_edge(
    rect: CropRect,
    edge: Edge,
    key: &str,
    shift: bool,
    size: PixelSize,
) -> Option<CropRect> {
    let (min, max) = rect.bounds(edge, size);
    let step = if shift { 10. } else { 1. };
    let current = f64::from(rect.get(edge));
    let (back, forward) = if edge.horizontal() {
        ("left", "right")
    } else {
        ("up", "down")
    };
    let position = match key {
        k if k == back => current - step,
        k if k == forward => current + step,
        "home" => f64::from(min),
        "end" => f64::from(max),
        _ => return None,
    };
    Some(rect.set_edge(edge, position, size))
}

/// A key on the focused selection (`None` corner: move it) or a corner
/// handle (resize it): arrows only, 1 pixel or 10 with Shift.
pub fn key_selection(
    rect: CropRect,
    corner: Option<Corner>,
    key: &str,
    shift: bool,
    size: PixelSize,
) -> Option<CropRect> {
    let step = if shift { 10. } else { 1. };
    let (dx, dy) = match key {
        "left" => (-step, 0.),
        "right" => (step, 0.),
        "up" => (0., -step),
        "down" => (0., step),
        _ => return None,
    };
    Some(match corner {
        None => rect.translate(dx, dy, size),
        Some(corner) => {
            let (h, v) = corner.edges();
            rect.set_corner(
                corner,
                f64::from(rect.get(h)) + dx,
                f64::from(rect.get(v)) + dy,
                size,
            )
        }
    })
}

/// A pixel field committed on blur or Enter (`commitPosition`): a number
/// moves the edge (clamped), anything else leaves the crop as it was.
/// Intermediate text is never clamped while typing (#681).
pub fn commit_text(rect: CropRect, edge: Edge, text: &str, size: PixelSize) -> CropRect {
    match text.trim().parse::<f64>() {
        Ok(value) if value.is_finite() => rect.set_edge(edge, value, size),
        _ => rect,
    }
}

/// The pixel field's Up/Down step (`<input type="number" min="0"
/// max={size} step="1">`, HTML `stepUp`/`stepDown`): from the typed value,
/// or 0 when it is not a number; a fraction snaps to the next whole pixel in
/// the step's direction; the result is clamped to `0..=max`. `None` when the
/// step would move against its direction (a value already past the range),
/// which the browser ignores too. The caller commits the returned text.
pub fn step_text(text: &str, up: bool, max: u32) -> Option<String> {
    let before = match text.trim().parse::<f64>() {
        Ok(value) if value.is_finite() => value,
        _ => 0.,
    };
    let stepped = match (before.fract() != 0., up) {
        (true, true) => before.ceil(),
        (true, false) => before.floor(),
        (false, true) => before + 1.,
        (false, false) => before - 1.,
    };
    let value = stepped.clamp(0., f64::from(max));
    if (up && value < before) || (!up && value > before) {
        return None;
    }
    Some(format!("{value}"))
}

/// `isCroppableImage`: the formats the platform's crop encoder keeps.
pub fn croppable(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        ".jpg", ".jpeg", ".png", ".gif", ".webp", ".bmp", ".svg", ".avif", ".icns",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext) && lower.len() > ext.len())
}

/// `croppedCopyName`: "photo.png" → "photo - Cropped.png".
pub fn cropped_copy_name(name: &str) -> String {
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{} - Cropped{}", &name[..dot], &name[dot..]),
        _ => format!("{name} - Cropped"),
    }
}

/// The 24px stage padding on each side (`.crop-stage`).
pub const STAGE_PADDING: f32 = 24.;
/// The view zoom's range: Fit is 1, each step doubles.
pub const MAX_VIEW_ZOOM: f32 = 8.;

/// The canvas scale: the image fits the stage's inner box (never
/// enlarged), times the view zoom.
pub fn fit_scale(size: PixelSize, available: (f32, f32), zoom: f32) -> f32 {
    if !valid_size(size) {
        return 1.;
    }
    let pad = STAGE_PADDING * 2.;
    let w = (available.0 - pad).max(1.) / size.width as f32;
    let h = (available.1 - pad).max(1.) / size.height as f32;
    1f32.min(w).min(h) * zoom
}

/// Zoom in doubles up to 8×, zoom out halves down to Fit.
pub fn zoom_in(zoom: f32) -> f32 {
    (zoom * 2.).min(MAX_VIEW_ZOOM)
}

pub fn zoom_out(zoom: f32) -> f32 {
    (zoom / 2.).max(1.)
}

/// One editor opening's phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The immutable capture is being read; nothing can be saved.
    Loading,
    Editing,
    /// A save was accepted: the editor holds input until it settles.
    Saving,
}

/// Where a save goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    Copy(String),
    Replace,
}

/// The crop session (`createImageCropSession`), without its I/O: the view
/// feeds it the capture's result and the save's reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub phase: Phase,
    pub size: Option<PixelSize>,
    pub rect: Option<CropRect>,
    pub error: Option<String>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            phase: Phase::Loading,
            size: None,
            rect: None,
            error: None,
        }
    }
}

impl Session {
    /// The capture arrived with the image's dimensions.
    pub fn loaded(&mut self, size: PixelSize) {
        if self.phase != Phase::Loading {
            return;
        }
        self.phase = Phase::Editing;
        if valid_size(size) {
            self.size = Some(size);
            self.rect = Some(CropRect::full(size));
            self.error = None;
        } else {
            self.error = Some("The image has invalid dimensions".into());
        }
    }

    /// The capture failed: the editor stays open with the reason.
    pub fn failed(&mut self, error: String) {
        if self.phase == Phase::Loading {
            self.phase = Phase::Editing;
            self.error = Some(error);
        }
    }

    /// Accepts a new crop while editing; clears a shown error.
    pub fn select(&mut self, rect: CropRect) {
        let (Phase::Editing, Some(size)) = (self.phase, self.size) else {
            return;
        };
        if rect.valid(size) {
            self.rect = Some(rect);
            self.error = None;
        }
    }

    pub fn edge(&mut self, edge: Edge, position: f64) {
        if let (Some(size), Some(rect)) = (self.size, self.rect) {
            self.select(rect.set_edge(edge, position, size));
        }
    }

    pub fn reset(&mut self) {
        if let (Phase::Editing, Some(size)) = (self.phase, self.size) {
            self.rect = Some(CropRect::full(size));
            self.error = None;
        }
    }

    /// Whether a save can start (Save copy and Replace original… enabled).
    pub fn can_save(&self) -> bool {
        self.phase == Phase::Editing && self.size.is_some() && self.rect.is_some()
    }

    /// Starts a save; returns the crop and viewport it sends.
    pub fn begin_save(&mut self) -> Option<(CropRect, PixelSize)> {
        if !self.can_save() {
            return None;
        }
        let (rect, size) = (self.rect?, self.size?);
        if !rect.valid(size) {
            return None;
        }
        self.phase = Phase::Saving;
        self.error = None;
        Some((rect, size))
    }

    /// A refused save returns to editing with its reason.
    pub fn save_failed(&mut self, error: String) {
        if self.phase == Phase::Saving {
            self.phase = Phase::Editing;
            self.error = Some(error);
        }
    }

    /// Cancel, Escape and the close button work unless a save is pending.
    pub fn can_close(&self) -> bool {
        self.phase != Phase::Saving
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: PixelSize = PixelSize {
        width: 512,
        height: 384,
    };

    fn rect(l: u32, t: u32, r: u32, b: u32) -> CropRect {
        CropRect {
            left: l,
            top: t,
            right: r,
            bottom: b,
        }
    }

    #[test]
    fn an_edge_rounds_and_keeps_one_output_pixel() {
        let full = CropRect::full(SIZE);
        assert_eq!(full.set_edge(Edge::Left, 31.6, SIZE), rect(32, 0, 512, 384));
        assert_eq!(full.set_edge(Edge::Left, 9000., SIZE).left, 511);
        assert_eq!(full.set_edge(Edge::Right, -5., SIZE).right, 1);
        assert_eq!(full.set_edge(Edge::Bottom, 1e9, SIZE).bottom, 384);
        assert_eq!(
            full.set_edge(Edge::Top, f64::NAN, SIZE),
            full,
            "NaN ignored"
        );
        let invalid = rect(10, 0, 5, 384);
        assert_eq!(invalid.set_edge(Edge::Left, 0., SIZE), invalid);
    }

    #[test]
    fn translation_keeps_the_size_against_the_image_boundary() {
        let r = rect(32, 24, 480, 360);
        let moved = r.translate(1000., 1000., SIZE);
        assert_eq!(moved, rect(64, 48, 512, 384));
        assert_eq!(moved.output(), r.output());
        assert_eq!(r.translate(-1000., -3., SIZE), rect(0, 21, 448, 357));
        assert_eq!(r.translate(f64::INFINITY, 0., SIZE), r);
    }

    #[test]
    fn a_pointer_maps_through_the_measured_image_and_clamps() {
        // 256x192 on screen at (100, 50): half size.
        let image = (100., 50., 256., 192.);
        assert_eq!(pixel_point((116., 62.), image, SIZE), Some((32., 24.)));
        assert_eq!(pixel_point((0., 1000.), image, SIZE), Some((0., 384.)));
        assert_eq!(pixel_point((116., 62.), (0., 0., 0., 10.), SIZE), None);
        assert_eq!(pixel_point((f32::NAN, 0.), image, SIZE), None);
    }

    #[test]
    fn keys_nudge_edges_corners_and_the_selection() {
        let r = rect(32, 24, 480, 360);
        assert_eq!(
            key_edge(r, Edge::Left, "right", true, SIZE).unwrap().left,
            42
        );
        assert_eq!(
            key_edge(r, Edge::Left, "left", false, SIZE).unwrap().left,
            31
        );
        assert_eq!(key_edge(r, Edge::Top, "down", false, SIZE).unwrap().top, 25);
        assert_eq!(
            key_edge(r, Edge::Top, "left", false, SIZE),
            None,
            "off-axis"
        );
        assert_eq!(
            key_edge(r, Edge::Right, "home", false, SIZE).unwrap().right,
            33
        );
        assert_eq!(
            key_edge(r, Edge::Bottom, "end", false, SIZE)
                .unwrap()
                .bottom,
            384
        );
        let corner = key_selection(r, Some(Corner::BottomRight), "left", true, SIZE).unwrap();
        assert_eq!(corner, rect(32, 24, 470, 360));
        let moved = key_selection(r, None, "down", true, SIZE).unwrap();
        assert_eq!(moved, rect(32, 34, 480, 370));
        assert_eq!(key_selection(r, None, "home", false, SIZE), None);
    }

    #[test]
    fn a_field_commits_numbers_and_restores_anything_else() {
        let r = CropRect::full(SIZE);
        assert_eq!(commit_text(r, Edge::Right, "480", SIZE).right, 480);
        assert_eq!(commit_text(r, Edge::Left, " 32 ", SIZE).left, 32);
        assert_eq!(commit_text(r, Edge::Left, "", SIZE), r);
        assert_eq!(commit_text(r, Edge::Left, "abc", SIZE), r);
        assert_eq!(commit_text(r, Edge::Left, "inf", SIZE), r);
        assert_eq!(commit_text(r, Edge::Left, "-40", SIZE).left, 0, "clamped");
    }

    #[test]
    fn a_step_moves_one_pixel_within_the_image() {
        assert_eq!(step_text("10", true, 512).as_deref(), Some("11"));
        assert_eq!(step_text(" 10 ", false, 512).as_deref(), Some("9"));
        assert_eq!(step_text("0", false, 512).as_deref(), Some("0"), "min");
        assert_eq!(step_text("512", true, 512).as_deref(), Some("512"), "max");
        assert_eq!(step_text("10.4", true, 512).as_deref(), Some("11"));
        assert_eq!(step_text("10.4", false, 512).as_deref(), Some("10"));
        assert_eq!(step_text("", true, 512).as_deref(), Some("1"));
        assert_eq!(step_text("abc", false, 512).as_deref(), Some("0"));
        assert_eq!(step_text("1e309", true, 512).as_deref(), Some("1"));
        assert_eq!(step_text("900", true, 512), None, "past max, stepping up");
        assert_eq!(step_text("900", false, 512).as_deref(), Some("512"));
        assert_eq!(step_text("-5", false, 512), None, "past min, stepping down");
        assert_eq!(step_text("-5", true, 512).as_deref(), Some("0"));
    }

    #[test]
    fn names_and_formats() {
        assert_eq!(
            cropped_copy_name("screenshot.png"),
            "screenshot - Cropped.png"
        );
        assert_eq!(cropped_copy_name("a.b.jpg"), "a.b - Cropped.jpg");
        assert_eq!(cropped_copy_name(".hidden"), ".hidden - Cropped");
        assert_eq!(cropped_copy_name("README"), "README - Cropped");
        for name in ["a.PNG", "b.jpeg", "c.avif", "d.icns", "e.svg", "f.bmp"] {
            assert!(croppable(name), "{name}");
        }
        for name in ["a.tiff", "b.pdf", ".png", "png", "c.heic"] {
            assert!(!croppable(name), "{name}");
        }
    }

    #[test]
    fn fit_never_enlarges_and_zoom_steps_double() {
        assert_eq!(fit_scale(SIZE, (2000., 2000.), 1.), 1.);
        let s = fit_scale(SIZE, (304., 1000.), 1.);
        assert!((s - 0.5).abs() < 1e-6, "{s}");
        assert!((fit_scale(SIZE, (304., 1000.), 4.) - 2.).abs() < 1e-6);
        assert_eq!(zoom_in(4.), 8.);
        assert_eq!(zoom_in(8.), 8.);
        assert_eq!(zoom_out(1.), 1.);
        assert_eq!(zoom_out(4.), 2.);
    }

    #[test]
    fn a_session_saves_once_and_returns_to_editing_when_refused() {
        let mut s = Session::default();
        assert!(!s.can_save(), "loading");
        assert_eq!(s.begin_save(), None);
        s.loaded(SIZE);
        assert_eq!(s.rect, Some(CropRect::full(SIZE)));
        s.edge(Edge::Left, 32.);
        let started = s.begin_save();
        assert_eq!(started, Some((rect(32, 0, 512, 384), SIZE)));
        assert!(!s.can_close(), "a pending save holds the editor");
        assert_eq!(s.begin_save(), None, "settles once");
        s.edge(Edge::Left, 0.);
        assert_eq!(s.rect.unwrap().left, 32, "frozen while saving");
        s.save_failed("refused".into());
        assert_eq!(s.phase, Phase::Editing);
        assert_eq!(s.error.as_deref(), Some("refused"));
        s.reset();
        assert_eq!(s.rect, Some(CropRect::full(SIZE)));
        assert_eq!(s.error, None);
    }

    #[test]
    fn a_failed_or_invalid_capture_keeps_the_editor_without_a_crop() {
        let mut s = Session::default();
        s.failed("The image contents do not match".into());
        assert_eq!(s.phase, Phase::Editing);
        assert!(!s.can_save());
        let mut s = Session::default();
        s.loaded(PixelSize {
            width: 0,
            height: 10,
        });
        assert!(!s.can_save());
        assert!(s.error.is_some());
        // A late capture after the editor moved on changes nothing.
        let mut s = Session::default();
        s.loaded(SIZE);
        s.loaded(PixelSize {
            width: 1,
            height: 1,
        });
        assert_eq!(s.size, Some(SIZE));
    }
}
