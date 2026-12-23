//! The Details Length column (`domain/media-duration.ts`, #995): which rows
//! ask for a playback length and how it reads. The probe is the platform's
//! `media_duration` (native MP4/MKV headers, else ffmpeg), keyed per content
//! version like the Resolution column (`domain::image_resolution::Key`).

/// `isVideoMediaFile`: the platform's own video table, so the column, the
/// thumbnails and the probe never disagree about what is a video (#1597).
pub fn eligible(name: &str) -> bool {
    explorer_platform::thumbnails::is_supported_video(std::path::Path::new(name))
}

/// `formatMediaDuration`: m:ss or h:mm:ss, empty when unknown or unreadable
/// (never "0:00", which would claim a real length).
pub fn format(seconds: Option<f64>) -> String {
    let Some(seconds) = seconds.filter(|s| s.is_finite() && *s >= 0.0) else {
        return String::new();
    };
    let value = seconds.floor() as u64;
    let (hours, minutes, rest) = (value / 3600, value / 60 % 60, value % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{rest:02}")
    } else {
        format!("{minutes}:{rest:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `e2e/details-length-column.spec.ts`: "video rows show m:ss /
    /// h:mm:ss; non-video rows stay blank", and no "0:00" or "NaN" cells.
    #[test]
    fn lengths_read_like_the_webview() {
        assert_eq!(format(Some(754.0)), "12:34");
        assert_eq!(format(Some(3725.9)), "1:02:05");
        assert_eq!(format(Some(0.4)), "0:00");
        for unknown in [None, Some(f64::NAN), Some(-1.0), Some(f64::INFINITY)] {
            assert_eq!(format(unknown), "", "{unknown:?}");
        }
    }

    #[test]
    fn only_videos_ask() {
        for name in ["a.mp4", "b.MKV", "c.webm", "d.mov", "e.avi"] {
            assert!(eligible(name), "{name}");
        }
        for name in ["a.mp3", "b.txt", "mp4", "c.png"] {
            assert!(!eligible(name), "{name}");
        }
    }
}
