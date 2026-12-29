//! Zoom and pan of a picture in its area: the fullscreen image preview
//! (#219, #236; a port of `domain/image-viewer-zoom.ts`), and the PDF page,
//! whose pan `domain::pdf_view` also bounds.
//!
//! A view is a zoom about the area's centre plus a pan. Zoom is clamped to
//! [`MIN_ZOOM`, `MAX_ZOOM`]; at the base zoom the picture is centred, so the
//! pan is zero there. Every function returns a new view.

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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomView {
    pub zoom: f32,
    pub pan: Point,
}

pub const MIN_ZOOM: f32 = 1.0;
pub const MAX_ZOOM: f32 = 8.0;
/// Multiplier per +/- key press.
pub const KEY_ZOOM_STEP: f32 = 1.25;
/// Multiplier per Ctrl+wheel notch.
pub const WHEEL_ZOOM_STEP: f32 = 1.15;
/// Pixels panned per arrow key press while zoomed.
pub const KEY_PAN_STEP: f32 = 60.0;
/// Pointer travel (|dx| + |dy|) beyond which a press is a drag, not a click.
pub const DRAG_SLOP: f32 = 2.0;

pub const BASE_VIEW: ZoomView = ZoomView {
    zoom: MIN_ZOOM,
    pan: Point::new(0.0, 0.0),
};

impl Default for ZoomView {
    fn default() -> Self {
        BASE_VIEW
    }
}

impl ZoomView {
    pub fn is_zoomed(&self) -> bool {
        self.zoom > MIN_ZOOM
    }
}

/// A requested zoom, clamped; a non-finite request is the base zoom.
pub fn clamp_zoom(zoom: f32) -> f32 {
    if !zoom.is_finite() {
        return MIN_ZOOM;
    }
    zoom.clamp(MIN_ZOOM, MAX_ZOOM)
}

/// Sets the zoom, keeping the pan, except at the base zoom where the pan
/// resets.
pub fn with_zoom(view: ZoomView, zoom: f32) -> ZoomView {
    let next = clamp_zoom(zoom);
    if next == MIN_ZOOM {
        BASE_VIEW
    } else {
        ZoomView { zoom: next, ..view }
    }
}

/// Zooms keeping the point under `anchor` (from the area's centre) fixed:
/// for an offset c, the point stays put when
/// pan' = c - (c - pan) * zoom' / zoom.
pub fn zoom_around(view: ZoomView, zoom: f32, anchor: Point) -> ZoomView {
    let next = with_zoom(view, zoom);
    if next.zoom == view.zoom || next.zoom == MIN_ZOOM {
        return next;
    }
    let ratio = next.zoom / view.zoom;
    let along = |c: f32, pan: f32| c - (c - pan) * ratio;
    ZoomView {
        pan: Point::new(along(anchor.x, view.pan.x), along(anchor.y, view.pan.y)),
        ..next
    }
}

pub fn pan_by(view: ZoomView, delta: Point) -> ZoomView {
    ZoomView {
        pan: Point::new(view.pan.x + delta.x, view.pan.y + delta.y),
        ..view
    }
}

/// How an arrow key pans a zoomed picture.
pub fn arrow_pan(key: &str) -> Option<Point> {
    Some(match key {
        "left" => Point::new(KEY_PAN_STEP, 0.0),
        "right" => Point::new(-KEY_PAN_STEP, 0.0),
        "up" => Point::new(0.0, KEY_PAN_STEP),
        "down" => Point::new(0.0, -KEY_PAN_STEP),
        _ => return None,
    })
}

/// The zoom one wheel notch asks for: scrolling up zooms in.
pub fn wheel_zoom(zoom: f32, delta_y: f32) -> f32 {
    if delta_y > 0.0 {
        // GPUI's positive delta is scrolling up (content moves down).
        zoom * WHEEL_ZOOM_STEP
    } else {
        zoom / WHEEL_ZOOM_STEP
    }
}

/// The zoom readout (`.fs-zoom-indicator`, the PDF toolbar's): whole
/// percent.
pub fn zoom_label(zoom: f32) -> String {
    format!("{}%", (clamp_zoom(zoom) * 100.0).round())
}

/// Whether the pointer travelled far enough from its press to be a drag.
pub fn exceeds_drag_slop(dx: f32, dy: f32) -> bool {
    dx.abs() + dy.abs() > DRAG_SLOP
}

/// What a key does to a fullscreen image (`fullscreenKeyAction`): +/-
/// zoom, 0 resets, and while zoomed the arrows pan instead of stepping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ZoomKey {
    Zoom(f32),
    Reset,
    Pan(Point),
}

pub fn zoom_key(key: &str, view: ZoomView) -> Option<ZoomKey> {
    match key {
        "+" | "=" => Some(ZoomKey::Zoom(KEY_ZOOM_STEP)),
        "-" | "_" => Some(ZoomKey::Zoom(1.0 / KEY_ZOOM_STEP)),
        "0" => Some(ZoomKey::Reset),
        _ if view.is_zoomed() => arrow_pan(key).map(ZoomKey::Pan),
        _ => None,
    }
}

/// Applies a key's action.
pub fn apply_key(view: ZoomView, key: ZoomKey) -> ZoomView {
    match key {
        ZoomKey::Zoom(factor) => with_zoom(view, view.zoom * factor),
        ZoomKey::Reset => BASE_VIEW,
        ZoomKey::Pan(delta) => pan_by(view, delta),
    }
}

/// Where the picture sits in its area, from the area's top-left corner,
/// in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// The picture's box in a `area` (width, height) box: fitted inside it
/// without upscaling (`max-width`/`max-height: 100%`, `object-fit:
/// contain`), centred, then zoomed about the centre and panned by the
/// view (`transform: translate(pan) scale(zoom)`). `natural` is the
/// picture's size at 100% in logical pixels; unknown, it fills the area.
/// `pan_scale` turns the view's unscaled pan into logical pixels.
pub fn placement(
    natural: Option<(f32, f32)>,
    area: (f32, f32),
    view: ZoomView,
    pan_scale: f32,
) -> Placement {
    let area = (
        finite_or_zero(area.0).max(0.0),
        finite_or_zero(area.1).max(0.0),
    );
    let (w, h) = match natural {
        Some(natural) => crate::domain::preview::fit_image(natural, area),
        None => area,
    };
    let zoom = clamp_zoom(view.zoom);
    let (width, height) = (w * zoom, h * zoom);
    let pan = |p: f32| finite_or_zero(p * pan_scale);
    Placement {
        x: (area.0 - width) / 2.0 + pan(view.pan.x),
        y: (area.1 - height) / 2.0 + pan(view.pan.y),
        width,
        height,
    }
}

/// Sizes and offsets that would place the picture nowhere become 0.
fn finite_or_zero(v: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(zoom: f32, pan_x: f32, pan_y: f32) -> ZoomView {
        ZoomView {
            zoom,
            pan: Point::new(pan_x, pan_y),
        }
    }

    #[test]
    fn zoom_is_clamped_and_the_base_zoom_recentres() {
        assert_eq!(clamp_zoom(0.2), MIN_ZOOM);
        assert_eq!(clamp_zoom(100.0), MAX_ZOOM);
        assert_eq!(clamp_zoom(f32::NAN), MIN_ZOOM);
        assert_eq!(clamp_zoom(f32::INFINITY), MIN_ZOOM);
        assert_eq!(with_zoom(view(2.0, 10.0, 5.0), 3.0), view(3.0, 10.0, 5.0));
        assert_eq!(
            with_zoom(view(2.0, 10.0, 5.0), 0.5),
            BASE_VIEW,
            "pan resets"
        );
    }

    #[test]
    fn zooming_around_a_point_keeps_it_under_the_cursor() {
        let start = view(2.0, 0.0, 0.0);
        let next = zoom_around(start, 4.0, Point::new(100.0, -50.0));
        // An image point at offset c maps to pan + zoom * p; keep it fixed.
        let p = |v: ZoomView| ((100.0 - v.pan.x) / v.zoom, (-50.0 - v.pan.y) / v.zoom);
        assert_eq!(p(start), p(next));
        assert_eq!(next.zoom, 4.0);
        assert_eq!(
            zoom_around(start, 4.0, Point::default()),
            view(4.0, 0.0, 0.0)
        );
        assert_eq!(zoom_around(start, 0.5, Point::new(10.0, 10.0)), BASE_VIEW);
        let maxed = view(MAX_ZOOM, 3.0, 4.0);
        assert_eq!(
            zoom_around(maxed, 99.0, Point::new(1.0, 1.0)),
            maxed,
            "at the cap"
        );
    }

    #[test]
    fn keys_zoom_reset_and_pan_only_while_zoomed() {
        assert_eq!(zoom_key("left", BASE_VIEW), None, "steps files instead");
        assert_eq!(zoom_key("up", BASE_VIEW), None);
        let zoomed = view(2.0, 0.0, 0.0);
        assert_eq!(
            zoom_key("left", zoomed),
            Some(ZoomKey::Pan(Point::new(KEY_PAN_STEP, 0.0)))
        );
        assert_eq!(
            zoom_key("down", zoomed),
            Some(ZoomKey::Pan(Point::new(0.0, -KEY_PAN_STEP)))
        );
        assert_eq!(
            apply_key(BASE_VIEW, zoom_key("+", BASE_VIEW).unwrap()).zoom,
            KEY_ZOOM_STEP
        );
        assert_eq!(apply_key(zoomed, zoom_key("0", zoomed).unwrap()), BASE_VIEW);
        assert_eq!(
            apply_key(BASE_VIEW, zoom_key("-", BASE_VIEW).unwrap()),
            BASE_VIEW
        );
        assert_eq!(zoom_key("x", zoomed), None);
    }

    #[test]
    fn the_readout_is_whole_percent_of_the_clamped_zoom() {
        assert_eq!(zoom_label(1.0), "100%");
        assert_eq!(zoom_label(KEY_ZOOM_STEP * KEY_ZOOM_STEP), "156%");
        assert_eq!(zoom_label(f32::NAN), "100%");
        assert_eq!(zoom_label(99.0), "800%");
    }

    #[test]
    fn wheel_up_zooms_in_and_small_moves_are_clicks() {
        assert!(wheel_zoom(2.0, 1.0) > 2.0);
        assert!(wheel_zoom(2.0, -1.0) < 2.0);
        assert!(!exceeds_drag_slop(1.0, 1.0));
        assert!(exceeds_drag_slop(2.0, 1.0));
    }

    #[test]
    fn the_picture_is_fitted_and_centred_in_its_area() {
        // A 4000x3000 photo in a 1200x800 window: the height limits it.
        let fit = placement(Some((4000.0, 3000.0)), (1200.0, 800.0), BASE_VIEW, 1.0);
        let want_w = 800.0 * 4.0 / 3.0;
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        assert!(
            near(fit.width, want_w) && near(fit.height, 800.0),
            "{fit:?}"
        );
        assert!(
            near(fit.x, (1200.0 - want_w) / 2.0) && near(fit.y, 0.0),
            "{fit:?}"
        );
        // A tall area: the width limits it.
        let tall = placement(Some((4000.0, 3000.0)), (200.0, 500.0), BASE_VIEW, 1.0);
        assert_eq!((tall.width, tall.height), (200.0, 150.0));
        assert_eq!((tall.x, tall.y), (0.0, 175.0));
        // Small pictures keep their size, centred.
        let small = placement(Some((40.0, 20.0)), (200.0, 100.0), BASE_VIEW, 1.0);
        assert_eq!(
            small,
            Placement {
                x: 80.0,
                y: 40.0,
                width: 40.0,
                height: 20.0
            }
        );
        // Unknown size: the area.
        let unknown = placement(None, (300.0, 200.0), BASE_VIEW, 1.0);
        assert_eq!(
            unknown,
            Placement {
                x: 0.0,
                y: 0.0,
                width: 300.0,
                height: 200.0
            }
        );
    }

    #[test]
    fn zoom_grows_about_the_centre_and_pan_is_scaled() {
        let area = (1000.0, 800.0);
        let fit = placement(Some((500.0, 400.0)), area, BASE_VIEW, 1.0);
        let zoomed = placement(Some((500.0, 400.0)), area, view(2.0, 0.0, 0.0), 1.0);
        assert_eq!((zoomed.width, zoomed.height), (1000.0, 800.0));
        let centre = |p: Placement| (p.x + p.width / 2.0, p.y + p.height / 2.0);
        assert_eq!(centre(zoomed), centre(fit));
        let panned = placement(Some((500.0, 400.0)), area, view(2.0, 10.0, -5.0), 1.5);
        assert_eq!((panned.x - zoomed.x, panned.y - zoomed.y), (15.0, -7.5));
    }

    #[test]
    fn degenerate_inputs_place_nothing_off_screen() {
        for area in [(0.0, 0.0), (-5.0, 10.0), (f32::NAN, f32::INFINITY)] {
            let p = placement(Some((400.0, 300.0)), area, BASE_VIEW, 1.0);
            assert!(
                [p.x, p.y, p.width, p.height].iter().all(|v| v.is_finite()),
                "{area:?}: {p:?}"
            );
            assert!(p.width <= area.0.max(0.0) || !area.0.is_finite());
        }
        let p = placement(Some((0.0, 300.0)), (100.0, 100.0), BASE_VIEW, 1.0);
        assert_eq!((p.width, p.height), (0.0, 0.0), "an empty picture");
        let p = placement(
            Some((400.0, 300.0)),
            (100.0, 100.0),
            view(f32::NAN, f32::NAN, 1e30),
            f32::INFINITY,
        );
        assert!(
            [p.x, p.y, p.width, p.height].iter().all(|v| v.is_finite()),
            "{p:?}"
        );
        // An enormous picture still fits.
        let p = placement(Some((1e9, 1e9)), (100.0, 100.0), BASE_VIEW, 1.0);
        assert_eq!((p.width, p.height), (100.0, 100.0));
    }
}
