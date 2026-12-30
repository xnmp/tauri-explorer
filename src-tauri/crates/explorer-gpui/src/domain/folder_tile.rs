//! A folder in the Images view (#2509): up to three of its pictures cut to
//! a folder's outline, the lowest strip of them blurred and darkened into
//! the front its name stands on. GPUI clips to rectangles alone, so the
//! outline is cut into the bitmap here. Pure; lengths are design pixels but
//! where they say otherwise.

use image::imageops::{self, FilterType};
use image::RgbaImage;
use resvg::tiny_skia;

use super::folder_preview::straight_alpha;
use super::theme::Rgba;
use super::tile_outline::Seg;

/// Between two of its pictures.
const GAP: f32 = 3.0;
/// The share of the width the first picture takes beside others.
const FIRST: f32 = 0.64;
/// The corners of the Images view's tiles, folders and photos.
pub const RADIUS: f32 = 5.0;
/// What of a pixel of the pictures the front keeps, at most.
const FRONT_LIGHT: f32 = 0.72;
/// The front is no lighter than this (relative luminance), so that white
/// text on it has a contrast of 4.5 whatever the pictures.
const FRONT_LUMINANCE: f64 = 0.18;
/// How much black the front of a folder without pictures has over the theme's
/// colour: white text can be read on it whatever that is (#2559).
pub const PLAIN_SHADE: f32 = 0.55;
/// The front's shadow on the pictures above it.
const SHADOW: f32 = 6.0;
const SHADOW_ALPHA: f32 = 0.2;
/// The light on the front's upper edge.
const LIP_ALPHA: f32 = 0.3;

/// How far the tab stands above the rest.
fn tab_rise(height: f32) -> f32 {
    (height * 0.08).clamp(9.0, 18.0)
}

/// The front's height, on a tile `height` high.
pub fn front_height(height: f32) -> f32 {
    (height * 0.27).clamp(30.0, 52.0).min(height)
}

/// The outline of a `width` by `height` tile, `inset` within its edge.
pub fn outline(width: f32, height: f32, inset: f32) -> Vec<Seg> {
    let (l, t, r, b) = (inset, inset, width - inset, height - inset);
    let shoulder = t + tab_rise(height);
    let round = (RADIUS - inset).max(0.0);
    let slope = (shoulder - t) * 1.2;
    let tab = l + (width * 0.36).max(slope);
    // A corner from where the path stands, round `ctrl`, to `to`.
    let quad = |ctrl, to| Seg::Quad { ctrl, to };
    vec![
        Seg::Move(l, t + round),
        quad((l, t), (l + round, t)),
        Seg::Line(tab - slope * 0.4, t),
        // The slope from the tab down to the shoulder.
        Seg::Cubic {
            c1: (tab + slope * 0.25, t),
            c2: (tab + slope * 0.25, shoulder),
            to: (tab + slope, shoulder),
        },
        Seg::Line(r - round, shoulder),
        quad((r, shoulder), (r, shoulder + round)),
        Seg::Line(r, b - round),
        quad((r, b), (r - round, b)),
        Seg::Line(l + round, b),
        quad((l, b), (l, b - round)),
        Seg::Close,
    ]
}

/// A tile's bitmap: its size, in design pixels, and how many bitmap pixels
/// each is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Art {
    pub width: u16,
    pub height: u16,
    pub density: u8,
}

/// A decoded picture, BGRA and opaque.
pub struct Picture<'a> {
    pub width: u32,
    pub height: u32,
    pub bgra: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Art {
    /// The one for a tile of about `width` by `height`: resizing a window
    /// makes one every 8 pixels, not every pixel.
    pub fn near(width: f32, height: f32, density: u8) -> Self {
        let step = |v: f32| ((v / 8.0).round().clamp(4.0, 512.0) as u16) * 8;
        Self {
            width: step(width),
            height: step(height),
            density: density.max(1),
        }
    }

    pub fn canvas_px(self) -> (u32, u32) {
        let px = |v: u16| u32::from(v) * u32::from(self.density.max(1));
        (px(self.width), px(self.height))
    }

    /// Where each of `count` pictures stands: one alone, or a large one and
    /// one or two in a column beside it, equally high above the front.
    fn areas(self, count: usize) -> Vec<Area> {
        let (width, height) = (f32::from(self.width), f32::from(self.height));
        let whole = Area {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        if count < 2 {
            return vec![whole; count];
        }
        let first = ((width - GAP) * FIRST).round();
        let top = tab_rise(height).floor();
        let beside = Area {
            x: first + GAP,
            y: top,
            width: width - first - GAP,
            height: height - top,
        };
        let mut areas = vec![
            Area {
                width: first,
                ..whole
            },
            beside,
        ];
        if count > 2 {
            let seen = height - front_height(height) - top;
            let upper = ((seen - GAP) / 2.0).round();
            areas[1].height = upper;
            areas.push(Area {
                y: top + upper + GAP,
                height: beside.height - upper - GAP,
                ..beside
            });
        }
        areas
    }

    /// The tile's bitmap of `pictures` (three at most): [`Self::canvas_px`]
    /// in size, BGRA with straight alpha. `None` without a picture.
    pub fn compose(self, pictures: &[Picture]) -> Option<Vec<u8>> {
        let pictures = &pictures[..pictures.len().min(3)];
        let areas = self.areas(pictures.len());
        let scale = f32::from(self.density.max(1));
        let (width, height) = self.canvas_px();
        let mut canvas = tiny_skia::Pixmap::new(width, height)?;
        for (picture, area) in pictures.iter().zip(&areas) {
            draw_covering(&mut canvas, picture, *area, scale)?;
        }
        if pictures.is_empty() {
            return None;
        }
        let from = height - (front_height(f32::from(self.height)) * scale).round() as u32;
        // The gaps are filled for the front, which has none.
        let mut behind = tiny_skia::Pixmap::new(width, height)?;
        for (picture, area) in pictures.iter().zip(&areas) {
            let wider = Area {
                width: area.width + GAP,
                height: area.height + GAP,
                ..*area
            };
            draw_covering(&mut behind, picture, wider, scale)?;
        }
        let row = width as usize * 4;
        let below = behind.data()[from as usize * row..].to_vec();
        let front = frosted(RgbaImage::from_raw(width, height - from, below)?);
        canvas.data_mut()[from as usize * row..].copy_from_slice(&front);
        self.shade(&mut canvas, from, scale);

        let mut mask = tiny_skia::Mask::new(width, height)?;
        mask.fill_path(
            &path(self, scale)?,
            tiny_skia::FillRule::Winding,
            true,
            tiny_skia::Transform::identity(),
        );
        canvas.apply_mask(&mask);
        Some(straight_alpha(&canvas, 1.0))
    }

    /// The front's shadow above row `from`, and the light on its edge.
    fn shade(self, canvas: &mut tiny_skia::Pixmap, from: u32, scale: f32) {
        let width = canvas.width() as usize;
        let mut tint = |y: u32, toward: f32, alpha: f32| {
            let pixels = &mut canvas.pixels_mut()[y as usize * width..][..width];
            for px in pixels.iter_mut().filter(|px| px.alpha() == 255) {
                let mix = |c: u8| (f32::from(c) * (1.0 - alpha) + toward * alpha).round() as u8;
                *px = tiny_skia::ColorU8::from_rgba(
                    mix(px.red()),
                    mix(px.green()),
                    mix(px.blue()),
                    255,
                )
                .premultiply();
            }
        };
        let reach = (SHADOW * scale) as u32;
        for up in 1..=reach.min(from) {
            let near = 1.0 - up as f32 / (reach + 1) as f32;
            tint(from - up, 0.0, SHADOW_ALPHA * near * near);
        }
        for y in from..(from + (scale as u32).max(1)).min(canvas_height(self)) {
            tint(y, 255.0, LIP_ALPHA);
        }
    }
}

fn canvas_height(art: Art) -> u32 {
    art.canvas_px().1
}

/// `picture` over `area`, cropped to it as `object-fit: cover` does.
fn draw_covering(
    canvas: &mut tiny_skia::Pixmap,
    picture: &Picture,
    area: Area,
    scale: f32,
) -> Option<()> {
    let bytes = (picture.bgra).get(..picture.width as usize * picture.height as usize * 4)?;
    let source = tiny_skia::PixmapRef::from_bytes(bytes, picture.width, picture.height)?;
    let (width, height) = (area.width * scale, area.height * scale);
    let (x, y) = (area.x * scale, area.y * scale);
    let cover = (width / picture.width as f32).max(height / picture.height as f32);
    let paint = tiny_skia::Paint {
        shader: tiny_skia::Pattern::new(
            source,
            tiny_skia::SpreadMode::Pad,
            tiny_skia::FilterQuality::Bilinear,
            1.0,
            tiny_skia::Transform::from_scale(cover, cover).post_translate(
                x + (width - picture.width as f32 * cover) / 2.0,
                y + (height - picture.height as f32 * cover) / 2.0,
            ),
        ),
        anti_alias: false,
        ..Default::default()
    };
    let rect = tiny_skia::Rect::from_xywh(x, y, width, height)?;
    canvas.fill_rect(rect, &paint, tiny_skia::Transform::identity(), None);
    Some(())
}

/// `strip` blurred, and darkened until white text can be read on it.
fn frosted(strip: RgbaImage) -> Vec<u8> {
    let (width, height) = strip.dimensions();
    // Blurred small, which is quick and no less smooth.
    let k = (height / 6).max(1);
    let small = (width.div_ceil(k), height.div_ceil(k));
    let small = imageops::resize(&strip, small.0, small.1, FilterType::Triangle);
    let mut small = imageops::blur(&small, 2.0);
    let lit = |light: f32| {
        move |c: [u8; 4]| {
            let ch = |v: u8| (f32::from(v) * light).round() as u8;
            [ch(c[0]), ch(c[1]), ch(c[2]), 255]
        }
    };
    let brightest = |light: f32| {
        (small.pixels())
            .map(|px| lit(light)(px.0))
            .map(|[b, g, r, _]| Rgba(r, g, b, 255).luminance())
            .fold(0.0, f64::max)
    };
    let steps = (0..).map(|i| FRONT_LIGHT - i as f32 * 0.03);
    let light = (steps.take_while(|light| *light > 0.0))
        .find(|light| brightest(*light) <= FRONT_LUMINANCE)
        .unwrap_or(0.0);
    small.pixels_mut().for_each(|px| px.0 = lit(light)(px.0));
    imageops::resize(&small, width, height, FilterType::CatmullRom).into_raw()
}

/// The tile's outline on its bitmap.
fn path(art: Art, scale: f32) -> Option<tiny_skia::Path> {
    let mut path = tiny_skia::PathBuilder::new();
    let at = |(x, y): (f32, f32)| (x * scale, y * scale);
    for seg in outline(f32::from(art.width), f32::from(art.height), 0.0) {
        match seg {
            Seg::Move(x, y) => path.move_to(x * scale, y * scale),
            Seg::Line(x, y) => path.line_to(x * scale, y * scale),
            Seg::Quad { ctrl, to } => {
                let ((cx, cy), (x, y)) = (at(ctrl), at(to));
                path.quad_to(cx, cy, x, y);
            }
            Seg::Cubic { c1, c2, to } => {
                let ((ax, ay), (bx, by), (x, y)) = (at(c1), at(c2), at(to));
                path.cubic_to(ax, ay, bx, by, x, y);
            }
            Seg::Arc { .. } => unreachable!("the outline has no arcs"),
            Seg::Close => path.close(),
        }
    }
    path.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ART: Art = Art {
        width: 240,
        height: 184,
        density: 1,
    };

    fn flat(rgb: [u8; 3], (width, height): (u32, u32)) -> Vec<u8> {
        [rgb[2], rgb[1], rgb[0], 255].repeat((width * height) as usize)
    }

    /// The bitmap of `colours`, and a reader of its RGBA pixels.
    fn drawn(art: Art, colours: &[[u8; 3]], size: (u32, u32)) -> impl Fn(f32, f32) -> [u8; 4] {
        let pixels: Vec<Vec<u8>> = colours.iter().map(|c| flat(*c, size)).collect();
        let pictures: Vec<Picture> = (pixels.iter())
            .map(|bgra| Picture {
                width: size.0,
                height: size.1,
                bgra,
            })
            .collect();
        let bitmap = art.compose(&pictures).expect("a bitmap");
        let (width, height) = art.canvas_px();
        assert_eq!(bitmap.len(), (width * height * 4) as usize);
        let scale = f32::from(art.density);
        move |x, y| {
            let i = ((y * scale) as u32 * width + (x * scale) as u32) as usize * 4;
            [bitmap[i + 2], bitmap[i + 1], bitmap[i], bitmap[i + 3]]
        }
    }

    const WHITE: Rgba = Rgba(255, 255, 255, 255);
    const RED: [u8; 3] = [220, 40, 40];
    const GREEN: [u8; 3] = [40, 200, 60];
    const BLUE: [u8; 3] = [50, 80, 220];

    /// Which of the three a pixel is of.
    fn hue([r, g, b, _]: [u8; 4]) -> char {
        match () {
            _ if r > g && r > b => 'r',
            _ if g > b => 'g',
            _ => 'b',
        }
    }

    #[test]
    fn pictures_are_cut_to_a_folder_with_a_tab() {
        for density in [1, 2, 3] {
            let at = drawn(Art { density, ..ART }, &[RED, GREEN, BLUE], (300, 200));
            assert_eq!(at(40.0, 2.0), [220, 40, 40, 255], "the tab");
            assert_eq!(at(200.0, 2.0)[3], 0, "nothing beside it");
            assert_eq!(at(0.0, 0.0)[3], 0, "a round corner");
            assert_eq!(at(239.0, 183.0)[3], 0, "and another");
            assert_eq!(at(200.0, 40.0), [40, 200, 60, 255], "the second");
            assert_eq!(at(200.0, 110.0), [50, 80, 220, 255], "the third");
            assert_eq!(at(153.0, 60.0)[3], 0, "a gap");
        }
    }

    #[test]
    fn fewer_pictures_fill_the_folder_too() {
        let one = drawn(ART, &[RED], (100, 400));
        assert_eq!(one(230.0, 60.0), [220, 40, 40, 255]);
        let two = drawn(ART, &[RED, GREEN], (400, 100));
        assert_eq!((hue(two(60.0, 60.0)), hue(two(200.0, 40.0))), ('r', 'g'));
        assert_eq!(hue(two(200.0, 120.0)), 'g');
        assert!(ART.compose(&[]).is_none());
        let short = Picture {
            width: 9,
            height: 9,
            bgra: &[0; 8],
        };
        assert!(ART.compose(&[short]).is_none(), "a broken one");
    }

    /// The front runs on over the gaps in its pictures' colours, and white
    /// can be read all over it, on a white picture too.
    #[test]
    fn the_front_is_opaque_and_dark_enough_for_its_text() {
        let front = 184.0 - front_height(184.0);
        for colours in [[RED, GREEN, BLUE], [[255; 3]; 3], [[2; 3]; 3]] {
            let at = drawn(ART, &colours, (300, 200));
            for y in [front + 2.0, 160.0, 182.0] {
                for x in (6..234).step_by(4) {
                    let [r, g, b, a] = at(x as f32, y);
                    let ground = Rgba(r, g, b, a);
                    assert_eq!(a, 255, "{x},{y}");
                    let contrast = Rgba(255, 255, 255, 255).contrast(ground);
                    assert!(contrast >= 4.4, "{contrast} at {x},{y}");
                }
            }
        }
        let at = drawn(ART, &[RED, GREEN, BLUE], (300, 200));
        assert_eq!((hue(at(20.0, 165.0)), hue(at(225.0, 165.0))), ('r', 'b'));
    }

    #[test]
    fn white_reads_on_a_plain_front_in_the_lightest_theme() {
        let front = WHITE.mix(Rgba(0, 0, 0, 255), 100.0 * (1.0 - PLAIN_SHADE));
        assert!(WHITE.contrast(front) >= 4.5);
    }

    /// Every part of the outline stays inside its box, at any size.
    #[test]
    fn the_outline_stays_inside_the_tile() {
        for (width, height) in [(240.0, 184.0), (90.0, 106.0), (370.0, 280.0), (60.0, 70.0)] {
            for inset in [0.0, 1.5, 4.0] {
                let points = outline(width, height, inset)
                    .into_iter()
                    .filter_map(|s| match s {
                        Seg::Move(x, y) | Seg::Line(x, y) => Some((x, y)),
                        Seg::Quad { to, .. } | Seg::Cubic { to, .. } => Some(to),
                        _ => None,
                    });
                for (x, y) in points {
                    assert!((inset..=width - inset).contains(&x), "{x} of {width}");
                    assert!((inset..=height - inset).contains(&y), "{y} of {height}");
                }
            }
        }
    }

    #[test]
    fn a_window_being_resized_needs_few_bitmaps() {
        let widths = (0..80).map(|i| Art::near(200.0 + i as f32, 184.0, 2));
        let few: std::collections::HashSet<Art> = widths.collect();
        assert!(few.len() <= 11, "{}", few.len());
        assert_eq!(Art::near(0.0, f32::MAX, 0).canvas_px(), (32, 4096));
    }
}
