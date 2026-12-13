//! Folder previews in Tiles (#146, `FolderThumbnail.svelte`): at the Large
//! and Extra Large tile sizes a folder holding images shows up to three of
//! them tucked into its folder glyph. The platform picks the images
//! (`explorer_platform::thumbnails::get_folder_preview`); this module holds
//! the glyph's two layers and where the photos sit. Pure.

use crate::domain::file_icons::{emblem_svg, FolderDecoration, RepositoryGlyph, FOLDER_BACK};
use crate::domain::thumbnails::{ThumbForm, ThumbKey};

/// How a preview folder is painted (`FolderThumbnail.svelte`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PreviewPaint {
    /// `.outlined-folder` (Minimal, Catppuccin): both panels stroked in the
    /// folder colour, the front flap on the window background, no lip.
    pub outline: bool,
    /// `--icon-folder`: the Git colour for a repository.
    pub folder: String,
    /// The filled back panel: the folder colour toward black
    /// ([`BACK_SHADE`]).
    pub shade: String,
    /// `--background-solid`: the outlined front flap's fill.
    pub surface: String,
    pub decoration: FolderDecoration,
    /// The emblem's ink (`emblem_svg`): a repository glyph knocked out of a
    /// filled flap or in the Git colour on an outlined one; a link arrow in
    /// `--icon-link-arrow`.
    pub ink: String,
}

const OUTLINE: f32 = 1.5;

fn layer(body: String) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 48 48" fill="none">{body}</svg>"#
    )
}

/// The folder glyph behind the photos: its tab and body, the same
/// silhouette as the large folder icon (`folder_svg`), so a preview folder
/// is exactly as big as a plain one (#148).
pub fn back_layer_svg(p: &PreviewPaint) -> String {
    layer(if p.outline {
        format!(
            r#"<path d="{FOLDER_BACK}" stroke="{}" stroke-width="{OUTLINE}"/>"#,
            p.folder
        )
    } else {
        format!(r#"<path d="{FOLDER_BACK}" fill="{}"/>"#, p.shade)
    })
}

/// The front flap over the photos' lower edge, so they read as inside the
/// folder's pocket: a light lip when filled, then the folder's link arrow
/// or repository glyph (`FolderDecoration`, thumbnail surface).
pub fn front_layer_svg(p: &PreviewPaint) -> String {
    const FLAP: &str = "M2 37.5H46V41.25C46 43.3 44.66 45 43 45H5C3.34 45 2 43.3 2 41.25V37.5Z";
    let mut body = if p.outline {
        format!(
            r#"<path d="{FLAP}" fill="{}" stroke="{}" stroke-width="{OUTLINE}"/>"#,
            p.surface, p.folder
        )
    } else {
        format!(
            r##"<path d="{FLAP}" fill="{}"/><path d="M2 37.5H46V39H2V37.5Z" fill="#fff" fill-opacity="0.35"/>"##,
            p.folder
        )
    };
    body.push_str(&emblem_svg(
        p.decoration,
        true,
        RepositoryGlyph::thumbnail(),
        &p.ink,
    ));
    layer(body)
}

/// The back panel's colour: the folder colour 18% toward black
/// (`color-mix(in srgb, var(--icon-folder) 82%, #000)`).
pub const BACK_SHADE: f32 = 82.0;

/// One photo's square in a `size`-px preview.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhotoBox {
    pub left: f32,
    pub top: f32,
    pub side: f32,
}

/// Where the photos sit, drawn back to front: the second and third images
/// fanned behind (left, then right), the first in front, centred. Fractions
/// are the WebView's (`.front-photo`, `.back-photo`). The back pair's box
/// is upright; their tilt is baked into their bitmaps ([`Tilt`]).
pub fn photo_boxes(size: f32, images: usize) -> Vec<(usize, PhotoBox)> {
    let front = (size * 0.68).round();
    let back = (size * 0.6).round();
    let mut out = Vec::new();
    if images > 1 {
        out.push((
            1,
            PhotoBox {
                left: size * 0.06,
                top: size * 0.25,
                side: back,
            },
        ));
    }
    if images > 2 {
        out.push((
            2,
            PhotoBox {
                left: size - size * 0.06 - back,
                top: size * 0.25,
                side: back,
            },
        ));
    }
    if images > 0 {
        out.push((
            0,
            PhotoBox {
                left: (size - front) / 2.0,
                top: size * 0.21,
                side: front,
            },
        ));
    }
    out
}

/// `.back-photo.left`'s and `.right`'s `rotate(-6deg)` and `rotate(6deg)`.
pub const BACK_TILT: [i8; 2] = [-6, 6];

/// A back photo turned about its centre as the WebView's `.back-photo`
/// is: GPUI paints a raster image only axis-aligned, so the turn, the
/// photo's 2px rounding, its `0 1px 3px rgba(0, 0, 0, 0.35)` shadow and
/// its 0.95 opacity are drawn into the bitmap ([`Tilt::render`]), which
/// the tile paints upright over [`Tilt::extent`]. `side` is the photo's
/// square in CSS px; `room` the bitmap pixels around the turned photo
/// left for its shadow ([`Tilt::back`]); `density` the bitmap pixels per
/// CSS px ([`tilt_density`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tilt {
    /// Clockwise, as CSS `rotate()` turns.
    pub degrees: i8,
    pub side: u16,
    pub room: u16,
    pub density: u8,
}

/// The bitmap pixels per CSS px a turned photo is drawn at for a window
/// painting `device_px` device pixels per CSS px (display scale times
/// zoom): sharp on that display, up to 3x, past which the source
/// thumbnail (made at twice the tile's size) holds no more detail.
pub fn tilt_density(device_px: f32) -> u8 {
    if device_px.is_finite() {
        device_px.ceil().clamp(1.0, 3.0) as u8
    } else {
        1
    }
}
const PHOTO_RADIUS: f32 = 2.0;
const SHADOW_DY: f32 = 1.0;
/// The shadow's 3px blur radius as a Gaussian's sigma (half of it).
const SHADOW_SIGMA: f32 = 1.5;
const SHADOW_ALPHA: f32 = 0.35;
const BACK_OPACITY: f32 = 0.95;

impl Tilt {
    /// The back photo `i` (1 or 2) of a `size`-px preview turned, its
    /// shadow's room cut to what lies inside the preview: the WebView's
    /// shadow tail may paint a px past the tile, a bitmap may not.
    pub fn back(i: usize, b: PhotoBox, size: f32, density: u8) -> Tilt {
        let degrees = BACK_TILT[(i.max(1) - 1).min(1)];
        let a = (degrees as f32).to_radians();
        let scale = density.max(1) as f32;
        let photo = b.side * scale;
        let overhang = photo * (a.cos().abs() + a.sin().abs() - 1.0) / 2.0;
        let margin = [b.left, b.top, size - b.left - b.side, size - b.top - b.side]
            .into_iter()
            .fold(f32::MAX, f32::min);
        // Half a px a side for `canvas_px`'s rounding up.
        let fits = margin * scale - overhang - 0.5;
        let shadow = (SHADOW_DY + 3.0 * SHADOW_SIGMA) * scale;
        Tilt {
            degrees,
            side: b.side as u16,
            room: fits.clamp(0.0, shadow) as u16,
            density: density.max(1),
        }
    }

    fn scale(self) -> f32 {
        self.density.max(1) as f32
    }

    fn radians(self) -> f32 {
        (self.degrees as f32).to_radians()
    }

    /// The photo's side in bitmap pixels.
    fn photo_px(self) -> f32 {
        self.side as f32 * self.scale()
    }

    /// The square bitmap's side: the turned photo's bounds and `room` for
    /// its shadow on every side, centred on the photo's centre.
    pub fn canvas_px(self) -> u32 {
        let a = self.radians();
        let turned = self.photo_px() * (a.cos().abs() + a.sin().abs());
        (turned + 2.0 * self.room as f32).ceil() as u32
    }

    /// The bitmap's side in CSS px: the tile paints it this large, centred
    /// on the photo's box.
    pub fn extent(self) -> f32 {
        self.canvas_px() as f32 / self.scale()
    }

    /// The turned photo from a `width` x `height` BGRA (straight alpha)
    /// thumbnail, cropped to its centre square as `object-fit: cover` does:
    /// a [`Tilt::canvas_px`]-square BGRA bitmap, transparent around the
    /// photo and its shadow, its edges antialiased.
    pub fn render(self, bgra: &[u8], width: u32, height: u32) -> Vec<u8> {
        let canvas = self.canvas_px();
        let mut out = vec![0u8; (canvas * canvas * 4) as usize];
        if width == 0 || height == 0 || bgra.len() < (width * height * 4) as usize {
            return out;
        }
        let (side, a) = (self.photo_px(), self.radians());
        let (sin, cos) = a.sin_cos();
        let half = side / 2.0;
        let radius = PHOTO_RADIUS * self.scale();
        let (dy, sigma) = (SHADOW_DY * self.scale(), SHADOW_SIGMA * self.scale());
        let crop = width.min(height) as f32;
        let (x0, y0) = ((width as f32 - crop) / 2.0, (height as f32 - crop) / 2.0);
        let centre = canvas as f32 / 2.0;
        for j in 0..canvas {
            for i in 0..canvas {
                let (px, py) = (i as f32 + 0.5 - centre, j as f32 + 0.5 - centre);
                // Back into the photo's own frame (CSS turns it clockwise).
                let (lx, ly) = (px * cos + py * sin, -px * sin + py * cos);
                let cover = (0.5 - rounded_box(lx, ly, half, radius)).clamp(0.0, 1.0);
                let shade = SHADOW_ALPHA
                    * 0.5
                    * erfc(
                        rounded_box(lx, ly - dy, half, radius) / (sigma * std::f32::consts::SQRT_2),
                    );
                let alpha = cover + shade * (1.0 - cover);
                if alpha <= 0.0 {
                    continue;
                }
                let colour = if cover > 0.0 {
                    let u = x0 + (lx + half) / side * crop;
                    let v = y0 + (ly + half) / side * crop;
                    bilinear(bgra, width, height, u, v)
                } else {
                    [0.0; 3]
                };
                let k = cover / alpha;
                let o = ((j * canvas + i) * 4) as usize;
                for c in 0..3 {
                    out[o + c] = (colour[c] * k).round().clamp(0.0, 255.0) as u8;
                }
                out[o + 3] = (alpha * BACK_OPACITY * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
        out
    }
}

/// Signed distance from (x, y) to a `half`-wide square rounded by `r`,
/// centred on the origin: negative inside.
fn rounded_box(x: f32, y: f32, half: f32, r: f32) -> f32 {
    let (qx, qy) = (x.abs() - (half - r), y.abs() - (half - r));
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

/// The complementary error function (Abramowitz and Stegun 7.1.26, to
/// 1.5e-7): a Gaussian-blurred edge's profile.
fn erfc(x: f32) -> f32 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let poly = t
        * (0.254_829_6
            + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152_1 + t * 1.061_405_4))));
    let tail = poly * (-z * z).exp();
    if x >= 0.0 {
        tail
    } else {
        2.0 - tail
    }
}

/// The BGR at (u, v) in pixel units, blended from its four neighbours,
/// edges clamped.
fn bilinear(bgra: &[u8], width: u32, height: u32, u: f32, v: f32) -> [f32; 3] {
    let (fx, fy) = (u - 0.5, v - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let at = |x: f32, y: f32, c: usize| {
        let x = (x.max(0.0) as u32).min(width - 1);
        let y = (y.max(0.0) as u32).min(height - 1);
        bgra[((y * width + x) * 4) as usize + c] as f32
    };
    std::array::from_fn(|c| {
        let top = at(x0, y0, c) * (1.0 - tx) + at(x0 + 1.0, y0, c) * tx;
        let bottom = at(x0, y0 + 1.0, c) * (1.0 - tx) + at(x0 + 1.0, y0 + 1.0, c) * tx;
        top * (1.0 - ty) + bottom * ty
    })
}

/// A folder's preview: its images with their content versions, so a
/// rewritten image gets a fresh thumbnail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewImage {
    /// Wire path.
    pub path: String,
    /// As [`ThumbKey::version`].
    pub version: (Option<i64>, u32, u64),
}

impl PreviewImage {
    /// Its thumbnail's key, turned by `tilt` for a back photo.
    pub fn key(&self, size: crate::domain::thumbnails::TileSize, tilt: Option<Tilt>) -> ThumbKey {
        ThumbKey {
            path: self.path.clone(),
            version: self.version,
            size,
            form: tilt.map_or(ThumbForm::Full, ThumbForm::Tilted),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photos_fan_behind_a_centred_front_photo_inside_the_square() {
        let boxes = photo_boxes(96.0, 3);
        let order: Vec<usize> = boxes.iter().map(|(i, _)| *i).collect();
        assert_eq!(order, [1, 2, 0], "drawn back to front");
        let front = boxes[2].1;
        assert_eq!(front.side, 65.0);
        assert!(
            (front.left + front.side / 2.0 - 48.0).abs() < 0.01,
            "centred"
        );
        for (_, b) in &boxes {
            assert!(b.left >= 0.0 && b.top >= 0.0);
            assert!(b.left + b.side <= 96.0 && b.top + b.side <= 96.0 + 1.0);
        }
        assert!(boxes[0].1.left < boxes[1].1.left, "left one, then right");
        assert_eq!(photo_boxes(128.0, 1).len(), 1);
        assert_eq!(photo_boxes(128.0, 2).len(), 2);
        assert!(photo_boxes(128.0, 0).is_empty());
        assert_eq!(photo_boxes(128.0, 9).len(), 3, "at most three");
    }

    /// A solid `w` x `h` BGRA bitmap, its left half `left` and right half
    /// `right` (RGB).
    fn halves(w: u32, h: u32, left: [u8; 3], right: [u8; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                let [r, g, b] = if x < w / 2 { left } else { right };
                out.extend([b, g, r, 255]);
            }
        }
        out
    }

    fn alpha(bitmap: &[u8], side: u32, x: u32, y: u32) -> u8 {
        bitmap[((y * side + x) * 4 + 3) as usize]
    }

    /// The topmost row holding an opaque photo pixel, and that pixel's x.
    fn top_of_photo(bitmap: &[u8], side: u32) -> (u32, u32) {
        for y in 0..side {
            for x in 0..side {
                if alpha(bitmap, side, x, y) > 200 {
                    return (x, y);
                }
            }
        }
        panic!("no photo painted");
    }

    #[test]
    fn a_back_photo_turns_about_its_centre_with_clear_antialiased_corners() {
        let source = halves(80, 60, [230, 20, 20], [20, 120, 230]);
        for degrees in BACK_TILT {
            let tilt = Tilt {
                degrees,
                side: 58,
                room: 16,
                density: 3,
            };
            let side = tilt.canvas_px();
            let bitmap = tilt.render(&source, 80, 60);
            assert_eq!(bitmap.len(), (side * side * 4) as usize);
            // Larger than the upright photo: the turned corners and shadow.
            assert!(
                tilt.extent() > 58.0 * 1.09 && tilt.extent() < 58.0 * 1.3,
                "{}",
                tilt.extent()
            );
            for (x, y) in [(0, 0), (side - 1, 0), (0, side - 1), (side - 1, side - 1)] {
                assert_eq!(
                    alpha(&bitmap, side, x, y),
                    0,
                    "{degrees}: corner ({x}, {y}) clear"
                );
            }
            // The centre is the photo at its 0.95 opacity; the source's
            // halves stay left and right (cropped to its centre square).
            let c = side / 2;
            assert_eq!(alpha(&bitmap, side, c, c), 242);
            let px = |x: u32| {
                let o = ((c * side + x) * 4) as usize;
                [bitmap[o + 2], bitmap[o + 1], bitmap[o]]
            };
            assert_eq!(px(c - side / 6), [230, 20, 20], "{degrees}: left half red");
            assert_eq!(
                px(c + side / 6),
                [20, 120, 230],
                "{degrees}: right half blue"
            );
            // Turned: CSS turns clockwise, so +6deg lifts the top-left
            // corner (the photo's topmost pixel lies left of centre) and
            // -6deg the top-right.
            let (x, _) = top_of_photo(&bitmap, side);
            if degrees > 0 {
                assert!(x < c, "{degrees}: top at {x}");
            } else {
                assert!(x > c, "{degrees}: top at {x}");
            }
            // Antialiased edges: partial alpha where the turned edge crosses
            // a pixel, not a staircase of 0 and 255.
            let partial = (0..side)
                .filter(|&y| (1..242).contains(&alpha(&bitmap, side, c, y)))
                .count();
            assert!(partial > 0, "{degrees}: soft edge");
            // The shadow falls below: the column through the centre has
            // more shade under the photo than above it.
            let (above, below) = {
                let col: Vec<u8> = (0..side).map(|y| alpha(&bitmap, side, c, y)).collect();
                let first = col.iter().position(|&a| a > 200).unwrap();
                let last = col.iter().rposition(|&a| a > 200).unwrap();
                (
                    col[first.saturating_sub(4)],
                    col[(last + 4).min(side as usize - 1)],
                )
            };
            assert!(
                below > above,
                "{degrees}: shadow below ({above} vs {below})"
            );
        }
    }

    /// The turned bitmap, centred on its box, stays inside the preview at
    /// every tile size, so it never paints over a neighbour; its shadow
    /// keeps the room the preview has.
    #[test]
    fn a_back_photo_bitmap_stays_inside_its_preview_at_every_size() {
        for (size, density) in (32..=512).flat_map(|s| (1..=3).map(move |d| (s as f32 / 2.0, d))) {
            for (i, b) in photo_boxes(size, 3).into_iter().filter(|(i, _)| *i > 0) {
                let tilt = Tilt::back(i, b, size, density);
                assert_eq!(tilt.degrees, BACK_TILT[i - 1]);
                let (extent, c) = (tilt.extent(), b.side / 2.0);
                let (x, y) = (b.left + c - extent / 2.0, b.top + c - extent / 2.0);
                assert!(
                    x >= 0.0 && x + extent <= size,
                    "{size} #{i}: x {x}+{extent}"
                );
                assert!(
                    y >= 0.0 && y + extent <= size,
                    "{size} #{i}: y {y}+{extent}"
                );
                assert!(extent >= b.side, "{size} #{i}: the turned photo whole");
            }
        }
        let large = photo_boxes(96.0, 3)[0].1;
        assert!(Tilt::back(1, large, 96.0, 3).room >= 6, "a shadow at Large");
    }

    /// The bitmap is drawn at the display's density, so a 1x display
    /// does not hold nine bitmap pixels for each one it paints; past 3x
    /// the source has no more detail. The painted extent stays the same.
    #[test]
    fn a_turned_photo_is_drawn_at_the_display_density() {
        assert_eq!(tilt_density(1.0), 1);
        assert_eq!(tilt_density(1.25), 2);
        assert_eq!(tilt_density(2.0), 2);
        assert_eq!(tilt_density(4.0), 3);
        for odd in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(tilt_density(odd), 1, "{odd}");
        }
        let b = photo_boxes(96.0, 3)[0].1;
        let (one, three) = (Tilt::back(1, b, 96.0, 1), Tilt::back(1, b, 96.0, 3));
        assert!(
            one.canvas_px() * 3 <= three.canvas_px() + 3,
            "{one:?} {three:?}"
        );
        assert!((one.extent() - three.extent()).abs() < 1.5);
    }

    #[test]
    fn a_malformed_or_empty_source_turns_into_a_clear_bitmap() {
        let tilt = Tilt {
            degrees: 6,
            side: 40,
            room: 16,
            density: 3,
        };
        let side = tilt.canvas_px();
        for (bytes, w, h) in [(vec![], 0, 0), (vec![0u8; 10], 4, 4), (vec![], 8, 0)] {
            let bitmap = tilt.render(&bytes, w, h);
            assert_eq!(bitmap.len(), (side * side * 4) as usize);
            assert!(bitmap.iter().all(|&b| b == 0));
        }
        // A one-pixel source still paints.
        let bitmap = tilt.render(&[10, 20, 30, 255], 1, 1);
        assert_eq!(alpha(&bitmap, side, side / 2, side / 2), 242);
    }

    #[test]
    fn the_layers_share_the_large_folder_icons_frame() {
        for outline in [false, true] {
            let paint = PreviewPaint {
                outline,
                folder: "#e8a800".into(),
                shade: "#be8a00".into(),
                surface: "#ffffff".into(),
                decoration: FolderDecoration::None,
                ink: "#ffffff".into(),
            };
            for svg in [back_layer_svg(&paint), front_layer_svg(&paint)] {
                assert!(svg.contains(r#"viewBox="0 0 48 48""#));
            }
            assert!(back_layer_svg(&paint).contains(FOLDER_BACK));
        }
    }

    /// The thumbnail's glyph lies on the flap (`repositoryEmblemBounds`):
    /// turned, inside the flap's band and clear of the photos above it.
    #[test]
    fn the_thumbnail_glyph_lies_on_the_front_flap() {
        let g = RepositoryGlyph::thumbnail();
        let nodes = g.nodes();
        for (x, y, r) in nodes {
            assert!(y - r >= 37.5 && y + r <= 45.0, "{nodes:?}");
            assert!(x - r >= 2.0 && x + r <= 46.0, "{nodes:?}");
        }
        // Turned: the trunk lies along x, not y.
        assert!((nodes[0].1 - nodes[1].1).abs() < 0.01, "{nodes:?}");
    }
}
