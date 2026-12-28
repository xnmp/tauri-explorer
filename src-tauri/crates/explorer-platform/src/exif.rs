//! What a JPEG's first bytes tell about the photo: its size and its EXIF
//! block's facts. The bytes are untrusted, so every read is bounded and a
//! damaged block only tells less.

use image::metadata::Orientation;

/// How much of the file to look in. An EXIF block is under 64 KiB and comes
/// first; the photo's size follows the blocks after it.
pub const HEAD: u64 = 128 * 1024;

const ORIENTATION: u16 = 0x0112;
/// The directory of the photo's own details (the Exif IFD).
pub const DETAILS: u16 = 0x8769;
const DATE_TIME_ORIGINAL: u16 = 0x9003;

/// The width and height the JPEG starting with `head` stores its pixels in.
pub fn jpeg_size(head: &[u8]) -> Option<(u32, u32)> {
    segments(head)
        .find(|(marker, _)| is_frame(*marker))
        .and_then(|(_, body)| frame_size(body))
}

/// The TIFF bytes of the EXIF block in the JPEG starting with `head`.
pub fn exif_block(head: &[u8]) -> Option<&[u8]> {
    segments(head)
        .take_while(|(marker, _)| !is_frame(*marker))
        .filter(|(marker, _)| *marker == 0xE1)
        .find_map(|(_, body)| body.strip_prefix(b"Exif\0\0"))
}

fn first_directory(head: &[u8]) -> Option<Directory<'_>> {
    Tiff::new(exif_block(head)?)?.first()
}

/// How the JPEG starting with `head` is turned to show it upright.
pub fn orientation(head: &[u8]) -> Orientation {
    first_directory(head)
        .and_then(|first| first.value(ORIENTATION))
        .and_then(|value| Orientation::from_exif(u8::try_from(value).ok()?))
        .unwrap_or(Orientation::NoTransforms)
}

/// When the photo was taken, by the camera's own clock and in no time zone
/// (EXIF records none): seconds since 1970 as if that clock ran on UTC.
pub fn taken(head: &[u8]) -> Option<i64> {
    let text = first_directory(head)?
        .directory(DETAILS)?
        .text(DATE_TIME_ORIGINAL)?;
    let taken = chrono::NaiveDateTime::parse_from_str(text.trim(), "%Y:%m:%d %H:%M:%S").ok()?;
    Some(taken.and_utc().timestamp())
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
pub struct Tiff<'a> {
    pub bytes: &'a [u8],
    little_endian: bool,
}

impl<'a> Tiff<'a> {
    pub fn new(bytes: &'a [u8]) -> Option<Self> {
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

    /// The block's first directory, which describes the photo.
    pub fn first(self) -> Option<Directory<'a>> {
        self.directory(self.u32(4)?)
    }

    pub fn directory(self, at: u32) -> Option<Directory<'a>> {
        let at = at as usize;
        Some(Directory {
            tiff: self,
            entries: at.checked_add(2)?,
            count: usize::from(self.u16(at)?),
        })
    }
}

pub struct Directory<'a> {
    tiff: Tiff<'a>,
    entries: usize,
    count: usize,
}

impl<'a> Directory<'a> {
    /// Where the entry `tag` starts.
    fn entry(&self, tag: u16) -> Option<usize> {
        (0..self.count)
            .map(|i| self.entries + i * 12)
            .find(|&at| self.tiff.u16(at) == Some(tag))
    }

    /// The number stored in the entry `tag` (a SHORT or a LONG).
    pub fn value(&self, tag: u16) -> Option<u32> {
        let at = self.entry(tag)?;
        match self.tiff.u16(at + 2)? {
            3 => self.tiff.u16(at + 8).map(u32::from),
            4 => self.tiff.u32(at + 8),
            _ => None,
        }
    }

    /// The text stored in the entry `tag` (ASCII too long to sit in the
    /// entry itself), up to its first NUL.
    fn text(&self, tag: u16) -> Option<&'a str> {
        let at = self.entry(tag)?;
        let len = self.tiff.u32(at + 4)? as usize;
        if self.tiff.u16(at + 2)? != 2 || len <= 4 {
            return None;
        }
        let start = self.tiff.u32(at + 8)? as usize;
        let bytes = self.tiff.bytes.get(start..start.checked_add(len)?)?;
        std::str::from_utf8(bytes.split(|&b| b == 0).next()?).ok()
    }

    /// The directory the entry `tag` points to.
    pub fn directory(&self, tag: u16) -> Option<Directory<'a>> {
        self.tiff.directory(self.value(tag)?)
    }

    /// Where the next directory starts.
    pub fn next(&self) -> Option<u32> {
        self.tiff
            .u32(self.entries + self.count * 12)
            .filter(|&at| at != 0)
    }
}

/// Photos as cameras write them, for tests here and in the shells.
#[cfg(any(test, feature = "test-support"))]
pub mod fixture {
    /// `jpeg` with an EXIF block: an orientation tag and, when given, the
    /// date taken as EXIF writes it (`2026:12:25 09:30:00`).
    pub fn with_exif(jpeg: &[u8], orientation: u16, taken: Option<&str>) -> Vec<u8> {
        let entry = |out: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32| {
            out.extend(tag.to_le_bytes());
            out.extend(kind.to_le_bytes());
            out.extend(count.to_le_bytes());
            out.extend(value.to_le_bytes());
        };
        let text = taken.map(|t| format!("{t}\0")).unwrap_or_default();
        // The header, a directory of two entries, then one of `details`.
        let details = u32::from(taken.is_some());
        let mut tiff = b"II*\0\x08\0\0\0\x02\0".to_vec();
        entry(&mut tiff, super::ORIENTATION, 3, 1, orientation.into());
        entry(&mut tiff, super::DETAILS, 4, 1, 38);
        tiff.extend(0u32.to_le_bytes());
        tiff.extend((details as u16).to_le_bytes());
        if taken.is_some() {
            let len = text.len() as u32;
            entry(&mut tiff, super::DATE_TIME_ORIGINAL, 2, len, 56);
        }
        tiff.extend(0u32.to_le_bytes());
        tiff.extend(text.as_bytes());
        let mut out = jpeg[..2].to_vec();
        out.extend([0xFF, 0xE1]);
        out.extend((tiff.len() as u16 + 8).to_be_bytes());
        out.extend(b"Exif\0\0");
        out.extend(tiff);
        out.extend(&jpeg[2..]);
        out
    }
}
