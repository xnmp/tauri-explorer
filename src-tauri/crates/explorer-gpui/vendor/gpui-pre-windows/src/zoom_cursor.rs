//! explorer-gpui patch (#2270, #2672): the zoom-in, zoom-out, grab and
//! grabbing cursors, which Windows has no system cursors for. Browsers ship
//! bitmaps; this draws the same magnifying glass and hand at whatever size
//! the system's cursors are, so it needs no asset per display scale. No Windows types here: the app's tests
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
pub struct DrawnCursor {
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
pub fn draw(side: u32, zoom_in: bool) -> DrawnCursor {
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
    DrawnCursor {
        bgra: (0..side)
            .flat_map(|y| (0..side).flat_map(move |x| pixel(x, y)))
            .collect(),
        hotspot: ((cx * scale) as u32, (cy * scale) as u32),
    }
}

type Line = ((f32, f32), (f32, f32));
/// Each finger from its tip to the palm, the thumb last: open, then closed.
const FINGERS: [[Line; 5]; 2] = [
    [
        ((10.2, 7.6), (11.8, 15.)),
        ((14.1, 5.8), (14.5, 15.)),
        ((18., 6.6), (17.6, 15.)),
        ((21.6, 9.4), (20.4, 16.)),
        ((6.6, 14.6), (11.6, 20.)),
    ],
    [
        ((11.2, 11.6), (11.8, 15.)),
        ((14.4, 10.9), (14.5, 15.)),
        ((17.6, 11.2), (17.6, 15.)),
        ((20.6, 12.4), (20.4, 16.)),
        ((8.6, 15.6), (11.6, 19.)),
    ],
];
const FINGER: f32 = 1.9;
/// The palm: a line as thick as `PALM` to each side.
const PALM_LINE: Line = ((14.4, 18.6), (17.8, 18.6));
const PALM: f32 = 5.;

/// A hand, open to grab (`grab`) or `closed` round what it holds.
pub fn draw_hand(side: u32, closed: bool) -> DrawnCursor {
    let scale = side as f32 / GRID;
    let coverage = |distance: f32| (0.5 - distance * scale).clamp(0., 1.);
    let fingers = FINGERS[closed as usize];
    let pixel = |x: u32, y: u32| {
        let p = ((x as f32 + 0.5) / scale, (y as f32 + 0.5) / scale);
        let palm = segment(p, PALM_LINE.0, PALM_LINE.1) - PALM;
        let hand = (fingers.iter())
            .map(|&(tip, root)| segment(p, tip, root) - FINGER)
            .fold(palm, f32::min);
        // The creases between the fingers.
        let crease = (fingers[..4].windows(2))
            .map(|pair| {
                let between = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2., (a.1 + b.1) / 2.);
                let (from, to) = (between(pair[0].0, pair[1].0), between(pair[0].1, pair[1].1));
                segment(p, from, to) - 0.4
            })
            .fold(f32::INFINITY, f32::min);
        let ink = coverage((hand.abs() - 0.5).min(crease.max(hand)));
        let grey = (255. * (1. - ink)).round() as u8;
        [
            grey,
            grey,
            grey,
            (255. * coverage(hand - 0.5)).round() as u8,
        ]
    };
    DrawnCursor {
        bgra: (0..side)
            .flat_map(|y| (0..side).flat_map(move |x| pixel(x, y)))
            .collect(),
        hotspot: ((15. * scale) as u32, (15. * scale) as u32),
    }
}
