//! Scaled decode of a PNG one row at a time (#2142).
//!
//! The preview rendition decodes a picture whole and then area-averages it
//! down. A whole RGBA or 16-bit PNG past about 8192² exceeds the decode
//! budget, so a non-interlaced PNG is read here row by row instead: each
//! output row is reduced from its band of source rows as soon as the band is
//! complete, and the band is dropped. The bands are the ones
//! `image::imageops::thumbnail` averages, so the result is the one a whole
//! decode reduced by the same function gives. Peak memory is the output plus
//! one band (about source/output rows), never the frame.
//!
//! The file is hostile input: its dimensions are checked before anything is
//! sized from them, every buffer is sized by checked arithmetic against the
//! decode budget before it is allocated, checksums are verified, and the file
//! must be complete through IEND.

use image::error::{DecodingError, LimitError, LimitErrorKind};
use image::{ColorType, DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageResult, Limits};
use std::io::{BufRead, Seek};

/// Reduces whole source rows to the given size (the caller's area average).
pub type Reduce<'a> = &'a dyn Fn(DynamicImage, u32, u32) -> DynamicImage;

/// Decodes `source` to the size `fit` picks for its dimensions, reducing each
/// band of rows with `reduce`. `None` for an interlaced (Adam7) PNG: its
/// passes each span the whole frame, so only a whole decode can assemble it.
pub fn decode_scaled<R: BufRead + Seek>(
    source: R,
    limits: &Limits,
    fit: impl FnOnce(u32, u32) -> (u32, u32),
    reduce: Reduce<'_>,
) -> ImageResult<Option<DynamicImage>> {
    let budget = limits.max_alloc.unwrap_or(u64::MAX);
    let mut decoder = png::Decoder::new_with_limits(
        source,
        png::Limits {
            bytes: usize::try_from(budget).unwrap_or(usize::MAX),
        },
    );
    decoder.ignore_checksums(false);
    let info = decoder.read_header_info().map_err(png_error)?;
    let (width, height) = (info.width, info.height);
    limits.check_dimensions(width, height)?;
    // As `image`'s PngDecoder: palettes, low bit depths and tRNS expand to
    // 8-bit grey/RGB(A), 16-bit samples stay 16-bit.
    decoder.set_transformations(png::Transformations::EXPAND);
    let reader = decoder.read_info().map_err(png_error)?;
    // png 0.18 accepts a PLTE of any length from 3 to 768 bytes, then panics
    // expanding one that is not whole RGB entries; checked before either
    // decode (the interlaced one included) reaches a row.
    if reader
        .info()
        .palette
        .as_ref()
        .is_some_and(|palette| palette.len() % 3 != 0)
    {
        return Err(malformed("palette is not whole RGB entries"));
    }
    if reader.info().interlaced {
        return Ok(None);
    }
    let color = color_type(reader.output_color_type())?;
    let output = fit(width, height);
    if output.0 == 0 || output.1 == 0 || output.0 > width || output.1 > height {
        return Err(malformed("the output must be within the source"));
    }
    // `ImageDecoder` names its colour before any row is read; the reduction's
    // output colour depends on the source colour alone.
    let output_color = reduce(DynamicImage::new(1, 1, color), 1, 1).color();
    let row_bytes = (width as usize)
        .checked_mul(usize::from(color.bytes_per_pixel()))
        .filter(|&bytes| Some(bytes) == reader.output_line_size(width))
        .ok_or_else(|| malformed("row size disagrees with the header"))?;
    let band_rows = (0..output.1)
        .map(|y| band(y, height, output.1))
        .map(|(bottom, top)| top - bottom)
        .max()
        .unwrap_or(0);
    let band_bytes = row_bytes
        .checked_mul(band_rows as usize)
        .ok_or_else(over_budget)?;
    // A band is held three times at most (its rows, their image, the
    // reduction's RGBA copy), beside the output.
    let needed = (band_bytes as u64)
        .checked_mul(3)
        .and_then(|bands| {
            u64::from(output.0)
                .checked_mul(u64::from(output.1))?
                .checked_mul(u64::from(output_color.bytes_per_pixel()))?
                .checked_add(bands)
        })
        .ok_or_else(over_budget)?;
    if needed > budget {
        return Err(over_budget());
    }
    DynamicImage::from_decoder(ScaledRows {
        reader,
        color,
        row_bytes,
        band_bytes,
        output,
        output_color,
        reduce,
    })
    .map(Some)
}

/// The source rows output row `y` averages, as `imageops::thumbnail` bounds
/// them (`[bottom, top)`) when reducing `height` rows to `out_height`.
fn band(y: u32, height: u32, out_height: u32) -> (u32, u32) {
    let ratio = height as f32 / out_height as f32;
    let bottomf = y as f32 * ratio;
    let topf = bottomf + ratio;
    let bottom = (bottomf.ceil() as u32).clamp(0, height - 1);
    let top = (topf.ceil() as u32).clamp(bottom, height);
    (bottom, top)
}

fn color_type((color, depth): (png::ColorType, png::BitDepth)) -> ImageResult<ColorType> {
    use png::BitDepth::{Eight, Sixteen};
    use png::ColorType::{Grayscale, GrayscaleAlpha, Rgb, Rgba};
    Ok(match (color, depth) {
        (Grayscale, Eight) => ColorType::L8,
        (Grayscale, Sixteen) => ColorType::L16,
        (GrayscaleAlpha, Eight) => ColorType::La8,
        (GrayscaleAlpha, Sixteen) => ColorType::La16,
        (Rgb, Eight) => ColorType::Rgb8,
        (Rgb, Sixteen) => ColorType::Rgb16,
        (Rgba, Eight) => ColorType::Rgba8,
        (Rgba, Sixteen) => ColorType::Rgba16,
        _ => return Err(malformed("unexpected colour type after expansion")),
    })
}

fn png_error(error: png::DecodingError) -> ImageError {
    ImageError::Decoding(DecodingError::new(ImageFormat::Png.into(), error))
}

fn malformed(message: &'static str) -> ImageError {
    ImageError::Decoding(DecodingError::new(ImageFormat::Png.into(), message))
}

fn over_budget() -> ImageError {
    ImageError::Limits(LimitError::from_kind(LimitErrorKind::InsufficientMemory))
}

/// The scaled image as an `ImageDecoder`, so `DynamicImage::from_decoder`
/// allocates the output once, in the colour type a whole decode would give,
/// and each reduced row is written straight into it.
struct ScaledRows<'a, R: BufRead + Seek> {
    reader: png::Reader<R>,
    color: ColorType,
    row_bytes: usize,
    band_bytes: usize,
    output: (u32, u32),
    output_color: ColorType,
    reduce: Reduce<'a>,
}

impl<R: BufRead + Seek> ImageDecoder for ScaledRows<'_, R> {
    fn dimensions(&self) -> (u32, u32) {
        self.output
    }

    fn color_type(&self) -> ColorType {
        self.output_color
    }

    fn read_image(mut self, buf: &mut [u8]) -> ImageResult<()> {
        let (width, height) = self.reader.info().size();
        let (out_width, out_height) = self.output;
        let sixteen_bit = self.color.bytes_per_pixel() > self.color.channel_count();
        let out_row_bytes = buf.len() / out_height as usize;
        let mut out_rows = buf.chunks_exact_mut(out_row_bytes);
        let mut rows: Vec<u8> = Vec::with_capacity(self.band_bytes);
        // `rows` holds source rows `first..=y`.
        let mut first = 0u32;
        let mut out_y = 0u32;
        let row_bytes = self.row_bytes;
        // Drops the rows before `until`, which no later band reads.
        let forget = |rows: &mut Vec<u8>, first: &mut u32, until: u32| -> ImageResult<()> {
            let count = until
                .checked_sub(*first)
                .ok_or_else(|| malformed("bands out of order"))?;
            rows.drain(..count as usize * row_bytes);
            *first = until;
            Ok(())
        };
        for y in 0..height {
            let row = self
                .reader
                .next_row()
                .map_err(png_error)?
                .ok_or_else(|| malformed("image data ends before the last row"))?;
            if row.data().len() != row_bytes || rows.len() + row_bytes > self.band_bytes {
                return Err(malformed("row outside its band"));
            }
            let start = rows.len();
            rows.extend_from_slice(row.data());
            if sixteen_bit {
                // PNG samples are big-endian; images hold native-endian u16.
                for sample in rows[start..].as_chunks_mut::<2>().0 {
                    *sample = u16::from_be_bytes(*sample).to_ne_bytes();
                }
            }
            while out_y < out_height {
                let (bottom, top) = band(out_y, height, out_height);
                if top > y + 1 {
                    break;
                }
                forget(&mut rows, &mut first, bottom)?;
                let pixels = rows
                    .get(..(top - bottom) as usize * row_bytes)
                    .ok_or_else(|| malformed("band outside the rows read"))?;
                let source = DynamicImage::from_decoder(Pixels {
                    size: (width, top - bottom),
                    color: self.color,
                    bytes: pixels,
                })?;
                let reduced = (self.reduce)(source, out_width, 1);
                let target = out_rows
                    .next()
                    .filter(|target| {
                        reduced.color() == self.output_color
                            && reduced.as_bytes().len() == target.len()
                    })
                    .ok_or_else(|| malformed("reduced row disagrees with the output"))?;
                target.copy_from_slice(reduced.as_bytes());
                out_y += 1;
            }
            let next_bottom = match out_y < out_height {
                true => band(out_y, height, out_height).0,
                false => height,
            };
            forget(&mut rows, &mut first, next_bottom.min(y + 1))?;
        }
        if out_y != out_height {
            return Err(malformed("rows missing from the output"));
        }
        // Reads through IEND: a truncated or corrupt tail is an error too.
        self.reader.finish().map_err(png_error)
    }

    fn read_image_boxed(self: Box<Self>, buf: &mut [u8]) -> ImageResult<()> {
        (*self).read_image(buf)
    }
}

/// Native-endian pixels as an `ImageDecoder`, for `DynamicImage::from_decoder`.
struct Pixels<'a> {
    size: (u32, u32),
    color: ColorType,
    bytes: &'a [u8],
}

impl ImageDecoder for Pixels<'_> {
    fn dimensions(&self) -> (u32, u32) {
        self.size
    }

    fn color_type(&self) -> ColorType {
        self.color
    }

    fn read_image(self, buf: &mut [u8]) -> ImageResult<()> {
        if buf.len() != self.bytes.len() {
            return Err(malformed("band size disagrees with its pixels"));
        }
        buf.copy_from_slice(self.bytes);
        Ok(())
    }

    fn read_image_boxed(self: Box<Self>, buf: &mut [u8]) -> ImageResult<()> {
        (*self).read_image(buf)
    }
}
