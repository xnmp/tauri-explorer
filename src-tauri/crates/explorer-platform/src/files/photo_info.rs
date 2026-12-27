//! What a photo grid needs before it draws a picture: the size it shows at
//! and when it was taken, from one read of the file's first bytes.

use super::image_resolution::{read_header, resolution};
use crate::exif;
use image::metadata::Orientation;
use std::{fs::File, io::Read, path::Path};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PhotoInfo {
    /// Width and height as shown, turned upright.
    pub size: Option<(u32, u32)>,
    /// By the camera's own clock ([`exif::taken`]).
    pub taken: Option<i64>,
}

/// `path`'s facts; one that is no readable picture has none.
pub async fn get_photo_info(path: String) -> PhotoInfo {
    read_header(path, photo_info).await.unwrap_or_default()
}

fn photo_info(path: &Path) -> Option<PhotoInfo> {
    // A pipe or device would block the read.
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut head = Vec::new();
    File::open(path)
        .ok()?
        .take(exif::HEAD)
        .read_to_end(&mut head)
        .ok()?;
    let stored =
        exif::jpeg_size(&head).or_else(|| resolution(path).map(|size| (size.width, size.height)));
    Some(PhotoInfo {
        size: stored.map(|(width, height)| match exif::orientation(&head) {
            Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH => (height, width),
            _ => (width, height),
        }),
        taken: exif::taken(&head),
    })
}

#[cfg(test)]
#[path = "../../test_support/photo_info.rs"]
mod tests;
