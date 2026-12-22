//! The picture handed to Windows (#2129). `SystemParametersInfo` reports
//! success and leaves the desktop black for a file it cannot open or decode,
//! so what it gets has to be right beforehand.

use crate::error::AppError;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

fn failure(error: impl std::fmt::Display) -> AppError {
    AppError::Other(format!("Cannot use this image as a wallpaper: {error}"))
}

/// `path`, or a PNG copy of it at `converted` when it holds a format the
/// call does not document. The contents decide, not the name: pictures
/// saved from the web are often WebP called `.jpg`. Windows itself decodes
/// what this app cannot (TIFF).
pub fn displayable(path: &Path, converted: &Path) -> Result<PathBuf, AppError> {
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    if !matches!(reader.format(), Some(ImageFormat::WebP | ImageFormat::Gif)) {
        return Ok(path.to_path_buf());
    }
    // The reader's default limits bound what a crafted header can allocate.
    let mut decoder = reader.into_decoder().map_err(failure)?;
    let orientation = decoder.orientation().map_err(failure)?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(failure)?;
    picture.apply_orientation(orientation);

    let folder = converted
        .parent()
        .ok_or_else(|| failure("no folder for the converted copy"))?;
    std::fs::create_dir_all(folder)?;
    // Windows reads the copy again later (a new sign-in, another monitor), so
    // it is replaced whole and never left half written.
    let mut staged = tempfile::NamedTempFile::new_in(folder)?;
    picture
        .write_to(&mut BufWriter::new(&mut staged), ImageFormat::Png)
        .map_err(failure)?;
    staged.persist(converted).map_err(failure)?;
    Ok(converted.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn picture() -> DynamicImage {
        RgbaImage::from_fn(6, 4, |x, _| match x {
            0..=2 => Rgba([255, 0, 0, 255]),
            _ => Rgba([0, 0, 255, 255]),
        })
        .into()
    }

    /// WebP and GIF, also under another extension, reach Windows as a PNG of
    /// the same picture, replacing the last one.
    #[test]
    fn webp_and_gif_are_converted_whatever_they_are_called() {
        let dir = tempfile::tempdir().unwrap();
        let converted = dir.path().join("app/wallpaper.png");
        for (name, format) in [
            ("a.webp", ImageFormat::WebP),
            ("b.gif", ImageFormat::Gif),
            ("webp called.jpg", ImageFormat::WebP),
        ] {
            let source = dir.path().join(name);
            picture().save_with_format(&source, format).unwrap();
            assert_eq!(displayable(&source, &converted).unwrap(), converted);
            let shown = ImageReader::open(&converted)
                .unwrap()
                .with_guessed_format()
                .unwrap();
            assert_eq!(shown.format(), Some(ImageFormat::Png), "{name}");
            assert_eq!(
                shown.decode().unwrap().to_rgba8(),
                picture().to_rgba8(),
                "{name}"
            );
        }
        let left = std::fs::read_dir(converted.parent().unwrap()).unwrap();
        assert_eq!(left.count(), 1, "no staged copies stay behind");
    }

    #[test]
    fn what_windows_decodes_is_used_where_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let converted = dir.path().join("wallpaper.png");
        for (name, format) in [
            ("a.jpg", ImageFormat::Jpeg),
            ("b.png", ImageFormat::Png),
            ("c.bmp", ImageFormat::Bmp),
        ] {
            let source = dir.path().join(name);
            picture()
                .to_rgb8()
                .save_with_format(&source, format)
                .unwrap();
            assert_eq!(displayable(&source, &converted).unwrap(), source);
        }
        let tiff = dir.path().join("d.tiff");
        std::fs::write(&tiff, b"II*\0rest").unwrap();
        assert_eq!(displayable(&tiff, &converted).unwrap(), tiff);
        assert!(!converted.exists());
    }

    /// A broken picture is an error the user sees, and keeps the last copy.
    #[test]
    fn a_broken_webp_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let converted = dir.path().join("wallpaper.png");
        std::fs::write(&converted, "last").unwrap();
        let source = dir.path().join("cut.webp");
        picture()
            .save_with_format(&source, ImageFormat::WebP)
            .unwrap();
        let bytes = std::fs::read(&source).unwrap();
        std::fs::write(&source, &bytes[..bytes.len() / 2]).unwrap();
        assert!(displayable(&source, &converted).is_err());
        assert_eq!(std::fs::read(&converted).unwrap(), b"last");
    }
}
