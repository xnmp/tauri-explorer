//! The small preview a camera stores in a photo's EXIF block. A thumbnail
//! made from it costs a read of the file's first bytes, not of all its pixels.
//!
//! The file is untrusted, and so is the preview's truth: an editor can change
//! a photo and leave the old preview behind. One that does not have the
//! photo's shape, or whose EXIF block records another size, is not used; an
//! edit that keeps both and the old preview shows the picture from before it.

use image::RgbImage;

/// How much of the file to look in. An EXIF block is under 64 KiB and comes
/// first; the photo's size follows the blocks after it.
pub const HEAD: u64 = 128 * 1024;

/// The largest preview to decode, either side.
const MAX_SIDE: u32 = 1024;

/// How bright a letterbox bar's channels may be: black, after JPEG.
const BAR_MAX: u8 = 40;

pub struct Preview<'a> {
    pub jpeg: &'a [u8],
    /// The photo's own width and height.
    photo: (u32, u32),
    target: u32,
}

/// The preview in the JPEG that starts with `head`, if it is the photo's and
/// its longer side covers `target` pixels.
pub fn find(head: &[u8], target: u32) -> Option<Preview<'_>> {
    let mut exif = None;
    let mut photo = None;
    for (marker, body) in segments(head) {
        if is_frame(marker) {
            photo = frame_size(body);
            break;
        }
        if marker == 0xE1 && exif.is_none() {
            exif = body.strip_prefix(b"Exif\0\0");
        }
    }
    let (photo, tiff) = (photo?, Tiff::new(exif?)?);
    let first = tiff.directory(tiff.u32(4)?)?;
    if let Some(details) = first.value(0x8769).and_then(|at| tiff.directory(at)) {
        let recorded = (details.value(0xA002), details.value(0xA003));
        if let (Some(w @ 1..), Some(h @ 1..)) = recorded {
            if (w, h) != photo {
                return None;
            }
        }
    }
    let second = tiff.directory(first.next()?)?;
    let start = second.value(0x0201)? as usize;
    let len = second.value(0x0202)? as usize;
    let jpeg = tiff.bytes.get(start..start.checked_add(len)?)?;
    let (width, height) = segments(jpeg)
        .find(|(marker, _)| is_frame(*marker))
        .and_then(|(_, body)| frame_size(body))?;
    let longer = width.max(height);
    (longer >= target && longer <= MAX_SIDE).then_some(Preview {
        jpeg,
        photo,
        target,
    })
}

impl Preview<'_> {
    /// The decoded preview without the black bars that fill it up to 4:3 on
    /// many cameras, or `None` when it is not shaped like the photo.
    pub fn trimmed(&self, preview: RgbImage) -> Option<RgbImage> {
        let (width, height) = preview.dimensions();
        let (photo_w, photo_h) = (f64::from(self.photo.0), f64::from(self.photo.1));
        let scale = (f64::from(width) / photo_w).min(f64::from(height) / photo_h);
        let bars_x = (f64::from(width) - photo_w * scale) / 2.0;
        let bars_y = (f64::from(height) - photo_h * scale) / 2.0;
        // Within the rounding of a preview's own size.
        if bars_x.max(bars_y) <= 0.75 {
            return Some(preview);
        }
        // Bars and photo blend where they meet: that line belongs to neither.
        let (left, top) = (bars_x.ceil() as u32, bars_y.ceil() as u32);
        let (solid_x, solid_y) = (left.saturating_sub(2), top.saturating_sub(2));
        let in_bar = |x: u32, y: u32| {
            x < solid_x || x >= width - solid_x || y < solid_y || y >= height - solid_y
        };
        let black = preview
            .enumerate_pixels()
            .filter(|(x, y, _)| in_bar(*x, *y))
            .all(|(_, _, p)| p.0.iter().all(|&c| c <= BAR_MAX));
        let (inner_w, inner_h) = (width.checked_sub(left * 2)?, height.checked_sub(top * 2)?);
        // A bar too thin to check proves nothing.
        let checked = solid_x.max(solid_y) > 0 && black;
        (checked && inner_w.max(inner_h) >= self.target)
            .then(|| image::imageops::crop_imm(&preview, left, top, inner_w, inner_h).to_image())
    }
}

/// A JPEG's marker segments, up to its compressed data or the bytes' end.
fn segments(jpeg: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut rest = jpeg.strip_prefix(&[0xFF, 0xD8]).unwrap_or_default();
    std::iter::from_fn(move || {
        while let [0xFF, 0xFF, ..] = rest {
            rest = &rest[1..];
        }
        let [0xFF, marker @ 0xC0..=0xFE, hi, lo, ..] = *rest else {
            return None;
        };
        let len = usize::from(u16::from_be_bytes([hi, lo]));
        let body = rest.get(4..2 + len)?;
        rest = &rest[2 + len..];
        (marker != 0xDA).then_some((marker, body))
    })
}

/// Whether `marker` starts a frame, whose header has the picture's size.
fn is_frame(marker: u8) -> bool {
    matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC)
}

fn frame_size(body: &[u8]) -> Option<(u32, u32)> {
    let [_, h1, h2, w1, w2, ..] = *body else {
        return None;
    };
    let size = (
        u32::from(u16::from_be_bytes([w1, w2])),
        u32::from(u16::from_be_bytes([h1, h2])),
    );
    (size.0 > 0 && size.1 > 0).then_some(size)
}

/// An EXIF block's TIFF structure: offsets count from its first byte.
#[derive(Clone, Copy)]
struct Tiff<'a> {
    bytes: &'a [u8],
    little_endian: bool,
}

impl<'a> Tiff<'a> {
    fn new(bytes: &'a [u8]) -> Option<Self> {
        let little_endian = match bytes.get(..4)? {
            b"II*\0" => true,
            b"MM\0*" => false,
            _ => return None,
        };
        Some(Self {
            bytes,
            little_endian,
        })
    }

    fn u16(&self, at: usize) -> Option<u16> {
        let b = self.bytes.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(match self.little_endian {
            true => u16::from_le_bytes(b),
            false => u16::from_be_bytes(b),
        })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let b = self.bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(match self.little_endian {
            true => u32::from_le_bytes(b),
            false => u32::from_be_bytes(b),
        })
    }

    fn directory(self, at: u32) -> Option<Directory<'a>> {
        let at = at as usize;
        Some(Directory {
            tiff: self,
            entries: at.checked_add(2)?,
            count: usize::from(self.u16(at)?),
        })
    }
}

struct Directory<'a> {
    tiff: Tiff<'a>,
    entries: usize,
    count: usize,
}

impl Directory<'_> {
    /// The number stored in the entry `tag` (a SHORT or a LONG).
    fn value(&self, tag: u16) -> Option<u32> {
        let at = (0..self.count)
            .map(|i| self.entries + i * 12)
            .find(|&at| self.tiff.u16(at) == Some(tag))?;
        match self.tiff.u16(at + 2)? {
            3 => self.tiff.u16(at + 8).map(u32::from),
            4 => self.tiff.u32(at + 8),
            _ => None,
        }
    }

    /// Where the next directory starts.
    fn next(&self) -> Option<u32> {
        self.tiff
            .u32(self.entries + self.count * 12)
            .filter(|&at| at != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{decode_jpeg_scaled, encode_jpeg};
    use super::*;
    use image::Rgb;

    const RED: Rgb<u8> = Rgb([200, 20, 20]);
    const BLUE: Rgb<u8> = Rgb([20, 20, 200]);
    const BLACK: Rgb<u8> = Rgb([0, 0, 0]);

    fn jpeg(width: u32, height: u32, color: Rgb<u8>) -> Vec<u8> {
        encode_jpeg(&RgbImage::from_pixel(width, height, color), 90).unwrap()
    }

    /// `photo` with an EXIF block holding `preview`, and the pixel size it
    /// records for the photo.
    fn with_exif(photo: &[u8], preview: &[u8], recorded: (u32, u32), big_endian: bool) -> Vec<u8> {
        let two = |v: u16| match big_endian {
            true => v.to_be_bytes(),
            false => v.to_le_bytes(),
        };
        let four = |v: u32| match big_endian {
            true => v.to_be_bytes(),
            false => v.to_le_bytes(),
        };
        let directory = |entries: &[(u16, u32)], next: u32| {
            let mut out = two(entries.len() as u16).to_vec();
            for &(tag, value) in entries {
                out.extend(two(tag));
                out.extend(two(4));
                out.extend(four(1));
                out.extend(four(value));
            }
            out.extend(four(next));
            out
        };
        let mut tiff = if big_endian { b"MM\0*" } else { b"II*\0" }.to_vec();
        tiff.extend(four(8));
        // One directory of 18 bytes, then two of 30, then the preview.
        tiff.extend(directory(&[(0x8769, 26)], 56));
        tiff.extend(directory(&[(0xA002, recorded.0), (0xA003, recorded.1)], 0));
        tiff.extend(directory(
            &[(0x0201, 86), (0x0202, preview.len() as u32)],
            0,
        ));
        tiff.extend(preview);
        let mut out = photo[..2].to_vec();
        out.extend([0xFF, 0xE1]);
        out.extend((tiff.len() as u16 + 8).to_be_bytes());
        out.extend(b"Exif\0\0");
        out.extend(tiff);
        out.extend(&photo[2..]);
        out
    }

    /// The size and middle pixel of the thumbnail source made from `file`.
    fn decoded(file: &[u8], target: u32) -> ((u32, u32), Rgb<u8>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.jpg");
        std::fs::write(&path, file).unwrap();
        let rgb = decode_jpeg_scaled(&path, target).unwrap().to_rgb8();
        let (w, h) = rgb.dimensions();
        ((w, h), *rgb.get_pixel(w / 2, h / 2))
    }

    fn is(color: Rgb<u8>, wanted: Rgb<u8>) -> bool {
        color
            .0
            .iter()
            .zip(wanted.0)
            .all(|(a, b)| a.abs_diff(b) < 30)
    }

    /// The photo is red and its preview blue, so the colour says which one a
    /// thumbnail came from.
    #[test]
    fn a_small_thumbnail_comes_from_the_preview_and_a_large_one_from_the_photo() {
        let photo = jpeg(1200, 800, RED);
        for big_endian in [false, true] {
            let file = with_exif(&photo, &jpeg(160, 107, BLUE), (1200, 800), big_endian);
            let (size, color) = decoded(&file, 96);
            assert_eq!(size, (160, 107));
            assert!(is(color, BLUE), "{color:?}");
            assert!(is(decoded(&file, 160).1, BLUE));
            assert!(is(decoded(&file, 161).1, RED), "the preview is too small");
        }
        assert!(is(decoded(&photo, 96).1, RED), "a photo without EXIF");
    }

    #[test]
    fn a_preview_of_another_picture_is_not_used() {
        let photo = jpeg(1200, 800, RED);
        // Cropped or turned since: another shape, or another recorded size.
        for (preview, recorded) in [
            (jpeg(160, 120, BLUE), (1200, 800)),
            (jpeg(107, 160, BLUE), (1200, 800)),
            (jpeg(160, 107, BLUE), (2400, 1600)),
        ] {
            let file = with_exif(&photo, &preview, recorded, false);
            let (_, color) = decoded(&file, 96);
            assert!(is(color, RED), "{recorded:?} {color:?}");
        }
        // Editors that drop the recorded size leave the shape to go by.
        let file = with_exif(&photo, &jpeg(160, 107, BLUE), (0, 0), false);
        assert!(is(decoded(&file, 96).1, BLUE));
    }

    #[test]
    fn black_bars_around_the_preview_are_cut_off() {
        for (photo, bars_at_top) in [((1200, 800), true), ((800, 1200), false)] {
            let preview = RgbImage::from_fn(160, 120, |x, y| {
                let inside = match bars_at_top {
                    true => (7..113).contains(&y),
                    false => (40..120).contains(&x),
                };
                if inside {
                    BLUE
                } else {
                    BLACK
                }
            });
            let file = with_exif(
                &jpeg(photo.0, photo.1, RED),
                &encode_jpeg(&preview, 90).unwrap(),
                photo,
                false,
            );
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("photo.jpg");
            std::fs::write(&path, &file).unwrap();
            let rgb = decode_jpeg_scaled(&path, 96).unwrap().to_rgb8();
            assert!(rgb.width().max(rgb.height()) >= 96);
            assert!(rgb.pixels().all(|p| p.0[2] > 100), "no bar is left");
            // Cut to 160 wide, or to 120 high.
            let large = decoded(&file, 159).1;
            assert!(is(large, if bars_at_top { BLUE } else { RED }), "{large:?}");
        }
    }

    #[test]
    fn a_damaged_exif_block_falls_back_to_the_photo() {
        let photo = jpeg(1200, 800, RED);
        let file = with_exif(&photo, &jpeg(160, 107, BLUE), (1200, 800), false);
        // Every byte of the structure (TIFF header and directories) at its
        // extremes: whichever picture it gives, it gives one.
        for at in 12..98 {
            for value in [0x00, 0x7F, 0xFF] {
                let mut damaged = file.clone();
                damaged[at] = value;
                let color = decoded(&damaged, 96).1;
                assert!(is(color, RED) || is(color, BLUE), "{at}: {color:?}");
            }
        }
        let mut broken_preview = file.clone();
        broken_preview[150..600].fill(0);
        assert!(is(decoded(&broken_preview, 96).1, RED));
        for len in 0..file.len().min(400) {
            assert!(find(&file[..len], 96).is_none(), "cut at {len}");
        }
    }
}
