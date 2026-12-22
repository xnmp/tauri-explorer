//! explorer-gpui patch (#2270): the zoom-in and zoom-out cursors, which
//! Windows has no system cursor for. Browsers ship bitmaps; this draws the
//! same magnifying glass at whatever size the system's cursors are, so it
//! needs no asset per display scale. No Windows types here: the app's tests
//! include this file to check the picture on any platform.

/// The picture's design grid; Windows cursors are 32 units at 100%.
const GRID: f32 = 32.;
/// The lens' centre, which is where the cursor points.
const LENS: (f32, f32) = (10., 10.);
const LENS_RADIUS: f32 = 6.5;
const HANDLE: ((f32, f32), (f32, f32)) = ((15., 15.), (21., 21.));
/// Half the length of the plus' and the minus' strokes.
const ARM: f32 = 3.;
/// The white rim that keeps the cursor visible on dark pictures.
const RIM: f32 = 1.;

/// A drawn cursor: `side * side` BGRA pixels, top-down, straight alpha.
pub struct ZoomCursor {
    pub bgra: Vec<u8>,
    pub hotspot: (u32, u32),
}

/// Distance from `p` to the segment from `a` to `b`.
fn segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let along = ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy);
    let t = along.clamp(0., 1.);
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// The magnifying glass with a plus (`zoom_in`) or a minus in its lens.
pub fn draw(side: u32, zoom_in: bool) -> ZoomCursor {
    let scale = side as f32 / GRID;
    let coverage = |distance: f32| (0.5 - distance * scale).clamp(0., 1.);
    let (cx, cy) = LENS;
    let pixel = |x: u32, y: u32| {
        let p = ((x as f32 + 0.5) / scale, (y as f32 + 0.5) / scale);
        let from_lens = (p.0 - cx).hypot(p.1 - cy) - LENS_RADIUS;
        let handle = segment(p, HANDLE.0, HANDLE.1) - 1.5;
        let minus = segment(p, (cx - ARM, cy), (cx + ARM, cy)) - 0.75;
        let plus = segment(p, (cx, cy - ARM), (cx, cy + ARM)) - 0.75;
        let sign = if zoom_in { minus.min(plus) } else { minus };
        let ink = coverage((from_lens.abs() - 0.75).min(handle).min(sign));
        let shape = coverage((from_lens - 0.75).min(handle) - RIM);
        let grey = (255. * (1. - ink)).round() as u8;
        [grey, grey, grey, (255. * shape).round() as u8]
    };
    ZoomCursor {
        bgra: (0..side)
            .flat_map(|y| (0..side).flat_map(move |x| pixel(x, y)))
            .collect(),
        hotspot: ((cx * scale) as u32, (cy * scale) as u32),
    }
}
