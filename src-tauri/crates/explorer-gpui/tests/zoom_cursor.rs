//! #2270: the magnifying-glass cursors the vendored Windows platform draws
//! (Windows has none of its own). The picture is platform-free, so it is
//! checked here; making it an `HCURSOR` only runs on Windows.

#[path = "../vendor/gpui-pre-windows/src/zoom_cursor.rs"]
mod zoom_cursor;

#[derive(Debug, PartialEq)]
enum Seen {
    Ink,
    Light,
    Nothing,
}
use Seen::{Ink, Light, Nothing};

/// What shows at a point of the 32-unit grid (edges are antialiased).
fn at(cursor: &zoom_cursor::ZoomCursor, side: u32, x: f32, y: f32) -> Seen {
    let index = |v: f32| (v * side as f32 / 32.) as u32;
    let i = ((index(y) * side + index(x)) * 4) as usize;
    match (cursor.bgra[i], cursor.bgra[i + 3]) {
        (_, 0) => Nothing,
        (0..=64, 255) => Ink,
        (255, 255) => Light,
        other => panic!("({x}, {y}) at {side} is neither: {other:?}"),
    }
}

/// At every display scale: a dark ring and handle, a light lens with a sign
/// that tells in from out, a light rim, nothing outside, and the pointer at
/// the lens' centre.
#[test]
fn the_cursor_is_a_magnifying_glass_at_every_cursor_size() {
    for side in [32, 48, 64, 96] {
        let zoom_in = zoom_cursor::draw(side, true);
        let zoom_out = zoom_cursor::draw(side, false);
        assert_eq!(zoom_in.bgra.len(), (side * side * 4) as usize);
        assert_eq!(zoom_in.hotspot, (side * 10 / 32, side * 10 / 32));
        for cursor in [&zoom_in, &zoom_out] {
            assert_eq!(at(cursor, side, 3.5, 10.), Ink, "ring at {side}");
            assert_eq!(at(cursor, side, 18., 18.), Ink, "handle at {side}");
            assert_eq!(at(cursor, side, 8., 10.), Ink, "stroke at {side}");
            assert_eq!(at(cursor, side, 7.5, 7.5), Light, "lens at {side}");
            assert_eq!(at(cursor, side, 30., 5.), Nothing, "outside at {side}");
        }
        assert_eq!(at(&zoom_in, side, 10., 8.), Ink, "plus at {side}");
        assert_eq!(at(&zoom_out, side, 10., 8.), Light, "minus at {side}");
    }
}
