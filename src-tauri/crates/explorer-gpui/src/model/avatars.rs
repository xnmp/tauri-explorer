//! Author-avatar lookups for the commit graph (ADR 0027, #514).
//! [`Platform`] is the shared `explorer_platform::git_avatar` (GitHub
//! noreply resolution, opt-in Gravatar, its validated restart-persistent
//! disk cache and fetch limit); the app installs it at startup (`ui::run`).
//! Tests install a fake: nothing here may reach GitHub or Gravatar from a
//! test.

use crate::model::github::Reply;
use crate::model::platform::spawn;
use crate::model::thumbnails::{decode_data_uri, Bitmap};

/// Looks up an author's avatar image as a `data:` URI; `None` keeps the
/// row's initials fallback.
pub trait AvatarSource: Send + Sync {
    fn lookup(&self, email: String, gravatar: bool) -> Reply<Option<String>>;
}

pub struct Platform;

impl AvatarSource for Platform {
    fn lookup(&self, email: String, gravatar: bool) -> Reply<Option<String>> {
        Box::pin(spawn(explorer_platform::git_avatar::git_author_avatar(
            email, gravatar,
        )))
    }
}

/// No avatars: every row keeps its fallback.
pub struct Offline;

impl AvatarSource for Offline {
    fn lookup(&self, _: String, _: bool) -> Reply<Option<String>> {
        Box::pin(async { None })
    }
}

/// The image a lookup returned, fully decoded off the UI thread (#514:
/// headers alone accept truncated pixel data). `None` for anything that is
/// not a decodable image, so the row keeps its fallback.
pub async fn decode(uri: String) -> Option<Bitmap> {
    crate::model::platform::spawn_blocking(move || decode_data_uri(&uri)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    fn uri(bytes: &[u8]) -> String {
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    }

    #[test]
    fn only_complete_images_decode() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let ok = futures::executor::block_on(decode(uri(&png))).expect("decodes");
        assert_eq!((ok.width, ok.height), (4, 4));
        // Complete headers, truncated pixel data (#514).
        let truncated = &png[..png.len() - 20];
        assert!(futures::executor::block_on(decode(uri(truncated))).is_none());
        assert!(futures::executor::block_on(decode("not a uri".into())).is_none());
        assert!(futures::executor::block_on(decode(uri(b"<svg/>"))).is_none());
        assert!(futures::executor::block_on(Offline.lookup("a@b.c".into(), true)).is_none());
    }
}
