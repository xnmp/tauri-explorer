//! What a photo grid needs before it draws a picture: the size it shows at
//! and when it was taken, from one read of the file's first bytes.

use super::image_resolution::{header_size, read_header, resolution};
use crate::exif;
use image::metadata::Orientation;
use std::{fs::File, io::Read, path::Path};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PhotoInfo {
    /// Width and height as shown, turned upright (an icon's proportions
    /// alone).
    pub size: Option<(u32, u32)>,
    /// By the camera's own clock ([`exif::taken`]).
    pub taken: Option<i64>,
}

/// `path`'s facts; one that is no readable picture has none.
pub async fn get_photo_info(path: String) -> PhotoInfo {
    read_header(path, photo_info).await.unwrap_or_default()
}

fn photo_info(path: &Path) -> Option<PhotoInfo> {
    let metadata = std::fs::metadata(path).ok()?;
    // A pipe or device would block the read.
    if !metadata.is_file() || online_only(&metadata) {
        return None;
    }
    let mut head = Vec::new();
    File::open(path)
        .ok()?
        .take(exif::HEAD)
        .read_to_end(&mut head)
        .ok()?;
    let stored = exif::jpeg_size(&head)
        // An icon's pictures are all square.
        .or_else(|| head.starts_with(b"icns").then_some((1, 1)))
        .or_else(|| {
            let size = header_size(&head).or_else(|| resolution(path))?;
            Some((size.width, size.height))
        });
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

/// Whether the file or folder is only in the cloud: a read has its client
/// download it, and a whole album or tree is asked about at once.
pub(super) fn online_only(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const RECALL_ON_OPEN: u32 = 0x0004_0000;
        const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
        metadata.file_attributes() & (RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        const SF_DATALESS: u32 = 0x4000_0000;
        metadata.st_flags() & SF_DATALESS != 0
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = metadata;
        false
    }
}

#[cfg(test)]
#[path = "../../test_support/photo_info.rs"]
mod tests;
