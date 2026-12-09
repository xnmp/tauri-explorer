//! Peak memory of a preview picture's decode, measured by a counting
//! allocator (#208, scar A:185). A still decodes straight from its file
//! into one buffer that is converted and oriented in place, so its peak is
//! that buffer, not the file's bytes plus a chain of copies; an animation
//! too large to keep whole holds its first frame.
//!
//! One test, so nothing else allocates on this binary's threads while it
//! measures.

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

use explorer_gpui::model::picture::{self, Loaded};

struct Counting;

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grew(bytes: usize) {
    let now = NOW.fetch_add(bytes, SeqCst) + bytes;
    PEAK.fetch_max(now, SeqCst);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            grew(layout.size());
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            grew(layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        NOW.fetch_sub(layout.size(), SeqCst);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // A growing block is counted beside the old one until it is
        // copied, what a moving reallocation costs at its peak; a
        // shrinking one is released in place.
        if new_size > layout.size() {
            PEAK.fetch_max(NOW.load(SeqCst) + new_size, SeqCst);
        }
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            NOW.fetch_add(new_size, SeqCst);
            NOW.fetch_sub(layout.size(), SeqCst);
        }
        p
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const MIB: usize = 1024 * 1024;

/// What `f` returns, and the most it held at once beyond what was held
/// before.
fn peak_of<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let base = NOW.load(SeqCst);
    PEAK.store(base, SeqCst);
    let out = f();
    (out, PEAK.load(SeqCst) - base)
}

fn frames(path: &Path) -> Vec<image::Frame> {
    match picture::load_file(path) {
        Ok(Loaded::Frames(frames)) => frames,
        _ => panic!("{} decodes to frames", path.display()),
    }
}

/// A JPEG of `w`×`h` with an EXIF orientation of 6 (a quarter turn).
fn turned_jpeg(w: u32, h: u32) -> Vec<u8> {
    let mut jpeg = Vec::new();
    image::RgbImage::from_fn(w, h, |x, y| image::Rgb([x as u8, y as u8, 90]))
        .write_to(&mut Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
        .unwrap();
    let mut tiff = b"MM\x00\x2a\x00\x00\x00\x08\x00\x01".to_vec();
    tiff.extend(b"\x01\x12\x00\x03\x00\x00\x00\x01\x00\x06\x00\x00\x00\x00\x00\x00");
    let mut app1 = b"Exif\x00\x00".to_vec();
    app1.extend(tiff);
    let mut out = jpeg[..2].to_vec();
    out.extend([0xFF, 0xE1]);
    out.extend(((app1.len() + 2) as u16).to_be_bytes());
    out.extend(app1);
    out.extend(&jpeg[2..]);
    out
}

fn gif(w: u16, h: u16, frames: u32) -> Vec<u8> {
    let mut b = b"GIF89a".to_vec();
    b.extend(w.to_le_bytes());
    b.extend(h.to_le_bytes());
    b.extend([0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
    for _ in 0..frames {
        b.extend([0x21, 0xF9, 4, 0, 10, 0, 0, 0]);
        b.extend([0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 1, 0x44, 0]);
    }
    b.push(0x3B);
    b
}

#[test]
fn a_decode_holds_no_more_than_its_kept_pixels_at_its_peak() {
    let dir = tempfile::tempdir().unwrap();

    // A turned 3000×2000 photo: RGB in the decoder, RGBA kept, a quarter
    // turn. Copies (file, RGB, RGBA, turned RGBA) would peak near 66 MiB.
    let (w, h) = (3000usize, 2000usize);
    let photo = dir.path().join("photo.jpg");
    std::fs::write(&photo, turned_jpeg(w as u32, h as u32)).unwrap();
    let (decoded, peak) = peak_of(|| frames(&photo));
    assert_eq!(
        decoded[0].buffer().dimensions(),
        (h as u32, w as u32),
        "turned"
    );
    let kept = w * h * 4;
    assert!(
        peak <= kept + kept / 8 + 2 * MIB,
        "a turned JPEG peaked at {} MiB for {} MiB kept",
        peak / MIB,
        kept / MIB
    );
    drop(decoded);

    // 16-bit RGB: the decoder's buffer (6 bytes a pixel) is the peak, and
    // the RGBA picture is made inside it.
    let (w, h) = (2000usize, 1500usize);
    let deep = dir.path().join("deep.png");
    image::DynamicImage::ImageRgb16(image::ImageBuffer::from_fn(w as u32, h as u32, |x, y| {
        image::Rgb([x as u16 * 30, y as u16 * 40, 9000])
    }))
    .save(&deep)
    .unwrap();
    let (decoded, peak) = peak_of(|| frames(&deep));
    assert_eq!(decoded[0].buffer().dimensions(), (w as u32, h as u32));
    let native = w * h * 6;
    assert!(
        peak <= native + 2 * MIB,
        "a 16-bit PNG peaked at {} MiB for its {} MiB buffer",
        peak / MIB,
        native / MIB
    );
    drop(decoded);

    // A progressive 3000×2000 JPEG at 4:4:4 (cjpeg -progressive -sample
    // 1x1): its decoder keeps every coefficient (2 bytes each, 64 per 8×8
    // block, three components) beside the picture until the last scan,
    // and a copy of the file. The plan counts both (`JpegFrame`).
    let progressive =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/progressive-444.jpg");
    let file = std::fs::metadata(&progressive).unwrap().len() as usize;
    let (decoded, peak) = peak_of(|| frames(&progressive));
    assert_eq!(decoded[0].buffer().dimensions(), (3000, 2000));
    let kept = 3000 * 2000 * 4;
    let coefficients = 375 * 250 * 3 * 128;
    assert!(
        peak > kept + kept / 8,
        "the coefficients are held: {} MiB",
        peak / MIB
    );
    assert!(
        peak <= kept + coefficients + file + 2 * MIB,
        "a progressive JPEG peaked at {} MiB for {} MiB kept and {} MiB of coefficients",
        peak / MIB,
        kept / MIB,
        coefficients / MIB
    );
    drop(decoded);

    // The same header claiming 7000²: its picture (196 MiB) fits, but not
    // beside its coefficients (294 MiB), so it is refused before anything
    // is allocated for it.
    let mut claimed = std::fs::read(&progressive).unwrap();
    let sof = claimed.windows(2).position(|w| w == [0xFF, 0xC2]).unwrap();
    claimed[sof + 5..sof + 9].copy_from_slice(&[0x1B, 0x58, 0x1B, 0x58]);
    let claimed_path = dir.path().join("claimed.jpg");
    std::fs::write(&claimed_path, &claimed).unwrap();
    let (result, peak) = peak_of(|| picture::load_file(&claimed_path).is_err());
    assert!(result, "refused");
    assert!(
        peak <= 4 * MIB,
        "refused before decoding: {} MiB",
        peak / MIB
    );

    // 100 frames of 1024² would keep 400 MiB: the first alone is kept.
    let bomb = dir.path().join("bomb.gif");
    std::fs::write(&bomb, gif(1024, 1024, 100)).unwrap();
    let (decoded, peak) = peak_of(|| frames(&bomb));
    assert_eq!(decoded.len(), 1);
    assert!(
        peak <= 4 * 4 * MIB,
        "an animation bomb peaked at {} MiB",
        peak / MIB
    );
}
