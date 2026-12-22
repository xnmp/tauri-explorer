//! The Details Resolution column's lazy metadata (`domain/image-resolution.ts`,
//! `state/image-resolution.ts`, #994): which entries ask, how the answer
//! reads, and the per-content-version cache that keeps each file to one
//! header read. The read itself is `explorer_platform::files::image_resolution`
//! (header-only, four shared slots, at most 1 MiB), never a thumbnail size.

/// `supportsImageResolution`: the formats the platform reads headers of.
pub fn supported(name: &str) -> bool {
    matches!(
        crate::domain::file_types::extension(name).as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
    )
}

/// `formatImageResolution`: "W × H px", or the empty-cell dash.
pub fn format(value: Option<(u32, u32)>) -> String {
    match value {
        Some((w, h)) if w > 0 && h > 0 => format!("{w} \u{d7} {h} px"),
        _ => "\u{2014}".to_string(),
    }
}

/// What the Resolution sort compares (#2275): the pixel count, unknown for a
/// size [`format`] shows as the dash.
pub fn pixels(value: Option<(u32, u32)>) -> Option<f64> {
    value
        .filter(|(w, h)| *w > 0 && *h > 0)
        .map(|(w, h)| f64::from(w) * f64::from(h))
}

/// One file at one content version: an edit (modified time to the
/// nanosecond, or size) asks again (#2046's sub-second versions).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    pub path: String,
    pub version: (Option<i64>, u32, u64),
}

pub use crate::domain::lazy_cache::Lookup;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_header_readable_formats_ask() {
        for name in ["a.png", "b.JPG", "c.jpeg", "d.gif", "e.webp", "f.bmp"] {
            assert!(supported(name), "{name}");
        }
        for name in ["a.svg", "b.avif", "c.txt", "png", ".png", "noext"] {
            assert!(!supported(name), "{name}");
        }
    }

    #[test]
    fn answers_read_like_the_webview() {
        assert_eq!(format(Some((1500, 1000))), "1500 \u{d7} 1000 px");
        assert_eq!(format(None), "\u{2014}");
        assert_eq!(format(Some((0, 10))), "\u{2014}", "malformed header");
        assert_eq!(pixels(Some((0, 10))), None, "malformed header sorts last");
        assert_eq!(
            pixels(Some((u32::MAX, 2))),
            Some(8_589_934_590.0),
            "past u32"
        );
    }
}
