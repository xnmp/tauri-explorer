//! Full-resolution crop encoding. No filesystem writes or renderer state.
//! Save ownership, captured source validation and publication live in files.
use crate::error::AppError;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Write};

mod gif_crop;
mod icon_crop;
pub use icon_crop::preview as icon_preview;
mod png_crop;
mod svg_crop;
pub use svg_crop::SvgViewport;
mod webp_crop;

pub(crate) const MAX_BYTES: usize = 200 * 1024 * 1024;
pub(super) const MAX_FRAMES: usize = 1024;

/// Encoders cannot grow an output beyond the same bounded file-size contract.
/// This is a per-buffer bound, not a claim about total process memory use.
#[derive(Default)]
pub(super) struct Encoded(Vec<u8>);
impl Encoded {
    fn into_bytes(self) -> Vec<u8> {
        self.0
    }
    fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.0
    }
}
impl Write for Encoded {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0.len().saturating_add(bytes.len()) > MAX_BYTES {
            return Err(std::io::Error::other(
                "Encoded crop exceeds the output size limit",
            ));
        }
        self.0
            .try_reserve(bytes.len())
            .map_err(std::io::Error::other)?;
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CropRect {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl CropRect {
    pub fn validate(self, width: u32, height: u32) -> Result<Self, AppError> {
        if self.left >= self.right
            || self.top >= self.bottom
            || self.right > width
            || self.bottom > height
        {
            return Err(failure("Choose a nonempty crop inside the image"));
        }
        Ok(self)
    }
    pub fn width(self) -> u32 {
        self.right - self.left
    }
    pub fn height(self) -> u32 {
        self.bottom - self.top
    }
    fn image(self, image: &DynamicImage) -> Result<DynamicImage, AppError> {
        self.validate(image.width(), image.height())?;
        Ok(image.crop_imm(self.left, self.top, self.width(), self.height()))
    }
}

pub(super) fn failure(message: impl std::fmt::Display) -> AppError {
    AppError::Other(format!("Cannot crop image: {message}"))
}

pub fn dimensions(width: u32, height: u32) -> Result<(), AppError> {
    if width == 0
        || height == 0
        || width > 16_384
        || height > 16_384
        || u64::from(width) * u64::from(height) * 8 > 256 * 1024 * 1024
    {
        return Err(failure("Image dimensions exceed the crop decode limit"));
    }
    Ok(())
}

fn decoder(bytes: &[u8], format: ImageFormat) -> Result<impl ImageDecoder + '_, AppError> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(crate::thumbnails::decode_limits());
    reader.into_decoder().map_err(failure)
}

/// Normalize EXIF orientation before interpreting the renderer's pixel edges.
/// Re-encoding does not retain the old orientation tag, which would rotate twice.
fn still(bytes: &[u8], format: ImageFormat, crop: CropRect) -> Result<Vec<u8>, AppError> {
    let mut decoder = decoder(bytes, format)?;
    let orientation = decoder.orientation().map_err(failure)?;
    let profile = decoder.icc_profile().map_err(failure)?;
    let (width, height) = decoder.dimensions();
    dimensions(width, height)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(failure)?;
    image.apply_orientation(orientation);
    let image = crop.image(&image)?;
    let mut output = Encoded::default();
    match format {
        ImageFormat::Jpeg => {
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut output, 95);
            if let Some(profile) = profile {
                encoder.set_icc_profile(profile).map_err(failure)?;
            }
            encoder.encode_image(&image).map_err(failure)?;
        }
        ImageFormat::Png => {
            let mut info = png_crop::metadata(bytes)?;
            let color_metadata = png_crop::ColorMetadata::from(&info);
            info.source_gamma = info.gamma();
            info.source_chromaticities = info.chromaticities();
            info.width = image.width();
            info.height = image.height();
            let (color, depth) = match image.color() {
                image::ColorType::L8 => (png::ColorType::Grayscale, png::BitDepth::Eight),
                image::ColorType::La8 => (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight),
                image::ColorType::Rgb8 => (png::ColorType::Rgb, png::BitDepth::Eight),
                image::ColorType::Rgba8 => (png::ColorType::Rgba, png::BitDepth::Eight),
                image::ColorType::L16 => (png::ColorType::Grayscale, png::BitDepth::Sixteen),
                image::ColorType::La16 => (png::ColorType::GrayscaleAlpha, png::BitDepth::Sixteen),
                image::ColorType::Rgb16 => (png::ColorType::Rgb, png::BitDepth::Sixteen),
                image::ColorType::Rgba16 => (png::ColorType::Rgba, png::BitDepth::Sixteen),
                _ => return Err(failure("Unsupported PNG sample type")),
            };
            info.color_type = color;
            info.bit_depth = depth;
            info.palette = None;
            info.trns = None;
            info.sbit = None;
            info.exif_metadata = None; // Pixel orientation was normalized above.
            info.interlaced = false; // DynamicImage contains ordinary scanlines.
            info.animation_control = None;
            info.frame_control = None;
            let mut writer = png::Encoder::with_info(&mut output, info)
                .map_err(failure)?
                .write_header()
                .map_err(failure)?;
            png_crop::color_chunks(&color_metadata, &mut writer)?;
            let mut stream = writer.stream_writer().map_err(failure)?;
            if depth == png::BitDepth::Sixteen {
                let row_bytes = image.width() as usize * color.samples() * 2;
                for row in image.as_bytes().chunks_exact(row_bytes) {
                    let big_endian: Vec<_> = row
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .flat_map(|sample| u16::from_ne_bytes([sample[0], sample[1]]).to_be_bytes())
                        .collect();
                    stream.write_all(&big_endian)?;
                }
            } else {
                stream.write_all(image.as_bytes())?;
            }
            stream.finish().map_err(failure)?;
            writer.finish().map_err(failure)?;
        }
        ImageFormat::WebP => {
            let image = image.to_rgba8();
            let mut encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut output);
            if let Some(profile) = profile {
                encoder.set_icc_profile(profile).map_err(failure)?;
            }
            encoder
                .write_image(
                    image.as_raw(),
                    image.width(),
                    image.height(),
                    image::ExtendedColorType::Rgba8,
                )
                .map_err(failure)?;
        }
        ImageFormat::Bmp => {
            let mut encoder = image::codecs::bmp::BmpEncoder::new(&mut output);
            encoder
                .encode(
                    image.as_bytes(),
                    image.width(),
                    image.height(),
                    image.color().into(),
                )
                .map_err(failure)?;
        }
        _ => return Err(failure("This image codec has no crop encoder")),
    }
    Ok(output.into_bytes())
}

#[cfg(any(test, feature = "test-support"))]
pub fn encode(bytes: &[u8], crop: CropRect) -> Result<Vec<u8>, AppError> {
    encode_with_viewport(bytes, crop, None)
}

pub fn encode_with_viewport(
    bytes: &[u8],
    crop: CropRect,
    viewport: Option<SvgViewport>,
) -> Result<Vec<u8>, AppError> {
    if bytes.len() > MAX_BYTES {
        return Err(failure("Image file exceeds the crop size limit"));
    }
    if svg_crop::candidate(bytes) {
        return svg_crop::encode(bytes, crop, viewport);
    }
    if bytes.starts_with(b"icns") {
        return icon_crop::encode(bytes, crop);
    }
    if explorer_avif::is_avif(bytes) {
        return explorer_avif::crop(
            bytes,
            explorer_avif::CropRect {
                left: crop.left,
                top: crop.top,
                right: crop.right,
                bottom: crop.bottom,
            },
        )
        .map_err(failure);
    }
    let format = image::guess_format(bytes).map_err(failure)?;
    match format {
        ImageFormat::Gif => gif_crop::encode(bytes, crop),
        ImageFormat::WebP => {
            let decoder =
                image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).map_err(failure)?;
            if decoder.has_animation() {
                webp_crop::encode(decoder, crop)
            } else {
                still(bytes, format, crop)
            }
        }
        ImageFormat::Png => {
            let decoder = image::codecs::png::PngDecoder::with_limits(
                Cursor::new(bytes),
                crate::thumbnails::decode_limits(),
            )
            .map_err(failure)?;
            if decoder.is_apng().map_err(failure)? {
                return png_crop::encode(bytes, crop);
            }
            still(bytes, format, crop)
        }
        _ => still(bytes, format, crop),
    }
}

/// Crop and renderer coordinates must describe the same normalized pixels.
/// Webviews ignore PNG/WebP EXIF or disagree on AVIF aperture/rotation.
/// Normalize through the save codec. AVIF uses a browser-compatible first-frame
/// PNG for display; the original sequence remains the save source. Other
/// normalized previews retain animation and color metadata;
/// source bytes and their revision remain separate in the capture owner.
pub fn canonical_preview(bytes: &[u8]) -> Result<Option<Vec<u8>>, AppError> {
    if explorer_avif::is_avif(bytes) {
        return avif_preview(bytes).map(Some);
    }
    let (width, height) =
        if let Ok(format @ (ImageFormat::Png | ImageFormat::WebP)) = image::guess_format(bytes) {
            let mut decoder = decoder(bytes, format)?;
            use image::metadata::Orientation;
            let orientation = decoder.orientation().map_err(failure)?;
            if orientation == Orientation::NoTransforms {
                return Ok(None);
            }
            let (width, height) = decoder.dimensions();
            match orientation {
                Orientation::Rotate90
                | Orientation::Rotate270
                | Orientation::Rotate90FlipH
                | Orientation::Rotate270FlipH => (height, width),
                _ => (width, height),
            }
        } else {
            return Ok(None);
        };
    dimensions(width, height)?;
    encode_with_viewport(
        bytes,
        CropRect {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        },
        None,
    )
    .map(Some)
}

/// Browser-compatible normalized first frame. Display conversion is separate
/// from save encoding: crops retain every AVIF frame, depth and source metadata.
pub fn avif_preview(bytes: &[u8]) -> Result<Vec<u8>, AppError> {
    let frame = explorer_avif::decode_frame(bytes, 0).map_err(failure)?;
    let metadata = frame.metadata;
    dimensions(metadata.width, metadata.height)?;
    let depth = match metadata.depth {
        8 => png::BitDepth::Eight,
        10 | 12 | 16 => png::BitDepth::Sixteen,
        _ => return Err(failure("Unsupported AVIF preview sample depth")),
    };
    let format = AvifPng {
        width: metadata.width,
        height: metadata.height,
        color_type: png::ColorType::Rgba,
        bit_depth: depth,
        compression: None,
    };
    encode_avif_png(&format, &metadata, &frame.icc_profile, |stream| {
        if depth == png::BitDepth::Eight {
            stream.write_all(&frame.pixels)?;
            return Ok(());
        }
        // PNG samples use network byte order and the full 16-bit range.
        // Scale 10/12-bit native samples before serializing each bounded row.
        let maximum = (1u32 << metadata.depth) - 1;
        for row in frame.pixels.chunks_exact(metadata.width as usize * 8) {
            let scaled: Vec<u8> = row
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|sample| {
                    let value = u32::from(u16::from_ne_bytes(*sample));
                    (((value * 65_535 + maximum / 2) / maximum) as u16).to_be_bytes()
                })
                .collect();
            stream.write_all(&scaled)?;
        }
        Ok(())
    })
}

/// Whether an AVIF's CICP colour signalling is sRGB or unspecified, so pixels
/// written without any colour tag display as the source does. Without an ICC
/// profile, anything else (Display P3, BT.2020, PQ/HLG HDR, BT.709 transfer)
/// must travel as a PNG cICP chunk ([`encode_avif_png`]) or be lost (#2107).
pub(crate) fn avif_cicp_is_srgb(metadata: &explorer_avif::Metadata) -> bool {
    // 0 is reserved and 2 unspecified: libavif reports either when neither the
    // container nor the AV1 sequence header says more; both mean sRGB to webviews.
    matches!(metadata.color_primaries, 0..=2) && matches!(metadata.transfer_function, 0 | 2 | 13)
}

/// Pixel layout of a PNG written by [`encode_avif_png`].
pub(crate) struct AvifPng {
    pub width: u32,
    pub height: u32,
    pub color_type: png::ColorType,
    pub bit_depth: png::BitDepth,
    /// None keeps the encoder's defaults.
    pub compression: Option<png::Compression>,
}

/// Writes decoded AVIF RGB(A) pixels as a PNG that keeps the source's colour
/// signalling: its ICC profile when it has one, otherwise its CICP as a cICP
/// chunk (plus sRGB/gAMA/cHRM for exact sRGB), and its CLLI. `write_pixels`
/// streams the image data in PNG order (16-bit samples big-endian). Shared by
/// the crop surface's first-frame preview and the Preview pane's rendition.
pub(crate) fn encode_avif_png(
    format: &AvifPng,
    metadata: &explorer_avif::Metadata,
    icc_profile: &[u8],
    write_pixels: impl FnOnce(&mut dyn Write) -> Result<(), AppError>,
) -> Result<Vec<u8>, AppError> {
    let mut output = Encoded::default();
    let mut info = png::Info::with_size(format.width, format.height);
    info.color_type = format.color_type;
    info.bit_depth = format.bit_depth;
    if icc_profile.is_empty() {
        // PNG 3 gives cICP precedence over iCCP. As in libavif's own PNG
        // converter, an authoritative ICC profile must be emitted alone.
        info.coding_independent_code_points = Some(png::CodingIndependentCodePoints {
            color_primaries: u8::try_from(metadata.color_primaries).map_err(failure)?,
            transfer_function: u8::try_from(metadata.transfer_function).map_err(failure)?,
            matrix_coefficients: 0,
            is_video_full_range_image: true,
        });
    } else {
        info.icc_profile = Some(std::borrow::Cow::Borrowed(icc_profile));
    }
    if metadata.max_cll != 0 || metadata.max_pall != 0 {
        info.content_light_level = Some(png::ContentLightLevelInfo {
            max_content_light_level: metadata.max_cll * 10_000,
            max_frame_average_light_level: metadata.max_pall * 10_000,
        });
    }
    let color_metadata = png_crop::ColorMetadata::from(&info);
    let mut encoder = png::Encoder::with_info(&mut output, info).map_err(failure)?;
    if let Some(compression) = format.compression {
        encoder.set_compression(compression);
    }
    if icc_profile.is_empty() && metadata.color_primaries == 1 && metadata.transfer_function == 13 {
        // Older PNG decoders also understand the exact sRGB case.
        encoder.set_source_srgb(png::SrgbRenderingIntent::RelativeColorimetric);
        encoder.set_source_gamma(png::ScaledFloat::from_scaled(45_455));
        encoder.set_source_chromaticities(png::SourceChromaticities::new(
            (0.3127, 0.3290),
            (0.64, 0.33),
            (0.30, 0.60),
            (0.15, 0.06),
        ));
    }
    let mut writer = encoder.write_header().map_err(failure)?;
    png_crop::color_chunks(&color_metadata, &mut writer)?;
    let mut stream = writer.stream_writer().map_err(failure)?;
    write_pixels(&mut stream)?;
    stream.finish().map_err(failure)?;
    writer.finish().map_err(failure)?;
    Ok(output.into_bytes())
}

pub fn format_name(bytes: &[u8]) -> Result<&'static str, AppError> {
    if svg_crop::candidate(bytes) {
        return Ok("SVG");
    }
    if bytes.starts_with(b"icns") {
        return Ok("ICNS");
    }
    if explorer_avif::is_avif(bytes) {
        return Ok("AVIF");
    }
    match image::guess_format(bytes).map_err(failure)? {
        ImageFormat::Jpeg => Ok("JPEG"),
        ImageFormat::Png => Ok("PNG"),
        ImageFormat::Gif => Ok("GIF"),
        ImageFormat::WebP => Ok("WebP"),
        ImageFormat::Bmp => Ok("BMP"),
        _ => Err(failure("This image format cannot be cropped")),
    }
}

#[cfg(test)]
#[path = "../test_support/image_crop.rs"]
mod tests;
