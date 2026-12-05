//! Magic-byte checks for the media a user report accepts: images from the
//! clipboard (the Linux clipboard readers reject a provider that returns
//! something else) and attached videos (the app's `user_report`).

/// Whether `bytes` start like a `media_type` file.
pub fn valid_media_magic(media_type: &str, bytes: &[u8]) -> bool {
    match media_type {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
        "image/gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        "video/webm" => bytes.starts_with(b"\x1a\x45\xdf\xa3"),
        "video/mp4" | "video/quicktime" => {
            if bytes.len() < 16 || &bytes[4..8] != b"ftyp" {
                return false;
            }
            let size = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
            if size < 16 || size > bytes.len() {
                return false;
            }
            let brand = &bytes[8..12];
            if media_type == "video/quicktime" {
                brand == b"qt  "
            } else {
                [
                    b"isom", b"iso2", b"iso3", b"iso4", b"iso5", b"iso6", b"iso8", b"iso9",
                    b"avc1", b"mp41", b"mp42", b"M4V ", b"MSNV", b"dash",
                ]
                .iter()
                .any(|candidate| brand == *candidate)
            }
        }
        _ => false,
    }
}

/// The report image type `bytes` hold, if any.
pub fn report_image_media_type(bytes: &[u8]) -> Option<&'static str> {
    ["image/png", "image/jpeg", "image/gif"]
        .into_iter()
        .find(|media_type| valid_media_magic(media_type, bytes))
}
