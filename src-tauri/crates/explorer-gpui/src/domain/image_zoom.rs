//! Zoom and pan for the fullscreen image preview (#219, #236): a port of
//! `domain/image-viewer-zoom.ts`.
//!
//! A view is a zoom about the image area's centre plus a pan. Zoom is
//! clamped to [`MIN_ZOOM`, `MAX_ZOOM`]; at the base zoom the image is
//! centred, so the pan is zero there. Every function returns a new view.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomView {
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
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
    pan_x: 0.0,
    pan_y: 0.0,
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

/// Zooms keeping the image point under `offset` (from the area's centre)
/// fixed: for an offset c, the point stays put when
/// pan' = c - (c - pan) * zoom' / zoom.
pub fn zoom_around(view: ZoomView, zoom: f32, offset: Option<(f32, f32)>) -> ZoomView {
    let next = with_zoom(view, zoom);
    let Some((cx, cy)) = offset else {
        return next;
    };
    if next.zoom == view.zoom || next.zoom == MIN_ZOOM {
        return next;
    }
    let ratio = next.zoom / view.zoom;
    ZoomView {
        zoom: next.zoom,
        pan_x: cx - (cx - view.pan_x) * ratio,
        pan_y: cy - (cy - view.pan_y) * ratio,
    }
}

pub fn pan_by(view: ZoomView, dx: f32, dy: f32) -> ZoomView {
    ZoomView {
        pan_x: view.pan_x + dx,
        pan_y: view.pan_y + dy,
        ..view
    }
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

/// The fullscreen zoom readout (`.fs-zoom-indicator`): whole percent.
pub fn zoom_label(zoom: f32) -> String {
    format!("{}%", (clamp_zoom(zoom) * 100.0).round())
}

/// Whether one pointer move travelled far enough to count as a drag.
pub fn exceeds_drag_slop(dx: f32, dy: f32) -> bool {
    dx.abs() + dy.abs() > DRAG_SLOP
}

/// What a key does to a fullscreen image (`fullscreenKeyAction`): +/-
/// zoom, 0 resets, and while zoomed the arrows pan instead of stepping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ZoomKey {
    Zoom(f32),
    Reset,
    Pan(f32, f32),
}

pub fn zoom_key(key: &str, view: ZoomView) -> Option<ZoomKey> {
    let zoomed = view.is_zoomed();
    match key {
        "+" | "=" => Some(ZoomKey::Zoom(KEY_ZOOM_STEP)),
        "-" | "_" => Some(ZoomKey::Zoom(1.0 / KEY_ZOOM_STEP)),
        "0" => Some(ZoomKey::Reset),
        "left" if zoomed => Some(ZoomKey::Pan(KEY_PAN_STEP, 0.0)),
        "right" if zoomed => Some(ZoomKey::Pan(-KEY_PAN_STEP, 0.0)),
        "up" if zoomed => Some(ZoomKey::Pan(0.0, KEY_PAN_STEP)),
        "down" if zoomed => Some(ZoomKey::Pan(0.0, -KEY_PAN_STEP)),
        _ => None,
    }
}

/// Applies a key's action.
pub fn apply_key(view: ZoomView, key: ZoomKey) -> ZoomView {
    match key {
        ZoomKey::Zoom(factor) => with_zoom(view, view.zoom * factor),
        ZoomKey::Reset => BASE_VIEW,
        ZoomKey::Pan(dx, dy) => pan_by(view, dx, dy),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(zoom: f32, pan_x: f32, pan_y: f32) -> ZoomView {
        ZoomView { zoom, pan_x, pan_y }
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
        let next = zoom_around(start, 4.0, Some((100.0, -50.0)));
        // An image point at offset c maps to pan + zoom * p; keep it fixed.
        let p = |v: ZoomView| ((100.0 - v.pan_x) / v.zoom, (-50.0 - v.pan_y) / v.zoom);
        assert_eq!(p(start), p(next));
        assert_eq!(next.zoom, 4.0);
        assert_eq!(zoom_around(start, 4.0, None), view(4.0, 0.0, 0.0));
        assert_eq!(zoom_around(start, 0.5, Some((10.0, 10.0))), BASE_VIEW);
        let maxed = view(MAX_ZOOM, 3.0, 4.0);
        assert_eq!(
            zoom_around(maxed, 99.0, Some((1.0, 1.0))),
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
            Some(ZoomKey::Pan(KEY_PAN_STEP, 0.0))
        );
        assert_eq!(
            zoom_key("down", zoomed),
            Some(ZoomKey::Pan(0.0, -KEY_PAN_STEP))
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
}
