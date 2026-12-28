use super::*;
use crate::exif::fixture::with_exif;
use image::{DynamicImage, ImageFormat};

fn jpeg(width: u32, height: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::new_rgb8(width, height)
        .write_to(&mut out, ImageFormat::Jpeg)
        .unwrap();
    out.into_inner()
}

fn info(bytes: &[u8]) -> PhotoInfo {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.jpg");
    std::fs::write(&path, bytes).unwrap();
    crate::executor::block_on(get_photo_info(path.to_string_lossy().into_owned()))
}

/// 2026-12-25 09:30:00 on the camera's clock, whatever this machine's zone.
const CHRISTMAS: i64 = 1_798_191_000;

#[test]
fn a_photo_tells_its_upright_size_and_the_date_it_was_taken() {
    let photo = jpeg(40, 30);
    for (orientation, size) in [
        (1, (40, 30)),
        (3, (40, 30)),
        (6, (30, 40)),
        (8, (30, 40)),
        // Not an orientation.
        (0, (40, 30)),
        (300, (40, 30)),
    ] {
        assert_eq!(
            info(&with_exif(&photo, orientation, Some("2026:12:25 09:30:00"))),
            PhotoInfo {
                size: Some(size),
                taken: Some(CHRISTMAS)
            },
            "orientation {orientation}"
        );
    }
}

#[test]
fn a_date_the_camera_never_set_is_unknown() {
    let photo = jpeg(40, 30);
    for date in [
        None,
        Some(""),
        Some("0000:00:00 00:00:00"),
        Some("    :  :     :  :  "),
        Some("2026:13:45 09:30:00"),
        Some("yesterday morning!!"),
    ] {
        let info = info(&with_exif(&photo, 1, date));
        assert_eq!((info.size, info.taken), (Some((40, 30)), None), "{date:?}");
    }
}

#[test]
fn other_files_tell_what_they_can() {
    let mut png = std::io::Cursor::new(Vec::new());
    DynamicImage::new_rgb8(20, 50)
        .write_to(&mut png, ImageFormat::Png)
        .unwrap();
    assert_eq!(info(png.get_ref()).size, Some((20, 50)));
    assert_eq!(info(b"icns\0\0\0\x08").size, Some((1, 1)), "square");
    assert_eq!(info(b"not a picture"), PhotoInfo::default());
    assert_eq!(info(b""), PhotoInfo::default());
    let missing = crate::executor::block_on(get_photo_info("/no/such/photo.jpg".into()));
    assert_eq!(missing, PhotoInfo::default());
}

/// No byte of the EXIF structure can make the read panic or lose the size.
#[test]
fn a_damaged_exif_block_only_tells_less() {
    let photo = with_exif(&jpeg(40, 30), 1, Some("2026:12:25 09:30:00"));
    for at in 12..90 {
        for value in [0x00, 0x7F, 0xFF] {
            let mut damaged = photo.clone();
            damaged[at] = value;
            let size = info(&damaged).size;
            assert!(matches!(size, Some((40, 30) | (30, 40))), "{at}: {size:?}");
        }
    }
}
