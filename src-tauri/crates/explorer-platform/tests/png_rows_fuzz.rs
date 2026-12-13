//! Fuzz harness for the row-by-row PNG decode (`thumbnails::png_rows`, #2142).
//!
//! PNG files are hostile input. Each case takes a valid PNG (every layout,
//! Adam7 included) or a stored-zlib stream of random rows under a random
//! header, applies random byte and chunk mutations (re-checksummed most of the
//! time so they reach the decoder), and decodes it at a random size. A case
//! fails on a panic, on an allocation peak beyond the output plus a few bands,
//! or when both decodes succeed and differ (the whole decode reduced the same
//! way). This binary counts every allocation, so its tests run one at a
//! time.
//!
//! `PNG_FUZZ_CASES` (default 10 000) and `PNG_FUZZ_SEED` scale a local run
//! (`PNG_FUZZ_DUMP_DIR` receives a failing input, default the temp dir):
//! `PNG_FUZZ_CASES=1000000 PNG_FUZZ_SEED=7 cargo test -p explorer-platform
//! --test png_rows_fuzz`.
#![cfg(feature = "native-codecs")]

#[path = "../test_support/png_fixtures.rs"]
mod png_fixtures;

use explorer_platform::thumbnails::png_rows::decode_scaled;
use image::{DynamicImage, Limits};
use png_fixtures::{adam7_png, assemble, chunk, noise, random_png, split_chunks, zlib_stored};
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

/// The system allocator, tracking live bytes and their peak.
struct Tracking;

unsafe impl GlobalAlloc for Tracking {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            grew(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            grew(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new = unsafe { System.realloc(ptr, layout, new_size) };
        if !new.is_null() {
            LIVE.fetch_sub(layout.size(), Relaxed);
            grew(new_size);
        }
        new
    }
}

fn grew(size: usize) {
    let live = LIVE.fetch_add(size, Relaxed) + size;
    PEAK.fetch_max(live, Relaxed);
}

#[global_allocator]
static ALLOCATOR: Tracking = Tracking;

/// The allocation counters are process-wide.
static SERIAL: Mutex<()> = Mutex::new(());

/// Runs `work`, returning its result and the most it held live at once.
fn peak_during<T>(work: impl FnOnce() -> T) -> (T, usize) {
    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    let result = work();
    (result, PEAK.load(Relaxed).saturating_sub(before))
}

const MIB: usize = 1024 * 1024;

fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(256 * MIB as u64);
    limits
}

/// The rendition's `fitted_size`.
fn fitted(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    let scale = (max_edge as f64 / width.max(height).max(1) as f64).min(1.0);
    let fit = |edge: u32| ((edge as f64 * scale).round() as u32).max(1);
    (fit(width), fit(height))
}

/// The rendition's reduction, colour flow included (alpha → RGBA8).
fn reduce(image: DynamicImage, width: u32, height: u32) -> DynamicImage {
    match image.color().has_alpha() {
        true => DynamicImage::ImageRgba8(image::imageops::thumbnail(
            &image.into_rgba8(),
            width,
            height,
        )),
        false => image.thumbnail_exact(width, height),
    }
}

fn decode(png: &[u8], max_edge: u32) -> image::ImageResult<Option<DynamicImage>> {
    decode_scaled(
        Cursor::new(png),
        &limits(),
        |width, height| fitted(width, height, max_edge),
        &reduce,
    )
}

/// What a decode of `png` may hold at once: the output, a band three times
/// over, the decoder's rows and inflate window, and its chunk buffers.
fn allowance(png: &[u8], max_edge: u32) -> usize {
    // The decoder reads only a leading IHDR, whatever follows it.
    let header = (png.get(12..16) == Some(b"IHDR")).then(|| {
        let field = |at: usize| {
            png.get(at..at + 4)
                .map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap()))
        };
        (field(16).min(16_384), field(20).min(16_384))
    });
    let frame = header.map_or(0, |(width, height)| {
        let (out_width, out_height) = fitted(width, height, max_edge);
        let row = width as usize * 8;
        let band_rows = (height as usize).div_ceil(out_height as usize) + 2;
        out_width as usize * out_height as usize * 8 + 3 * band_rows * row + 4 * row
    });
    frame + 4 * png.len() + MIB
}

/// xorshift64*: the harness's only randomness, so a seed reproduces a run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound.max(1) as u64) as usize
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn size(&mut self) -> u32 {
        match self.below(10) {
            0 => [0, 1, 2, 7, 8, 9, 255, 256, 4097, 16_383, 16_384, 16_385][self.below(12)],
            1 => [65_535, 1 << 24, i32::MAX as u32, u32::MAX][self.below(4)],
            _ => 1 + self.below(96) as u32,
        }
    }
}

const LAYOUTS: &[(png::ColorType, png::BitDepth)] = png_fixtures::PNG_LAYOUTS;

/// A starting point: a valid PNG, an Adam7 one, or random rows under a
/// random (possibly inconsistent) header in a valid zlib stream.
fn seed_input(rng: &mut Rng) -> Vec<u8> {
    let (width, height) = (1 + rng.below(70) as u32, 1 + rng.below(70) as u32);
    match rng.below(8) {
        0 => {
            let image = image::RgbImage::from_raw(
                width,
                height,
                noise(rng.next(), (width * height * 3) as usize),
            )
            .unwrap();
            adam7_png(&image)
        }
        1 | 2 => {
            let mut ihdr = rng.size().to_be_bytes().to_vec();
            ihdr.extend_from_slice(&rng.size().to_be_bytes());
            let depth = [1, 2, 4, 8, 16, 3, 0][rng.below(7)];
            let color = [0, 2, 3, 4, 6, 1, 7][rng.below(7)];
            ihdr.extend_from_slice(&[depth, color, 0, 0, u8::from(rng.chance(10))]);
            let mut raw = noise(rng.next(), rng.below(20_000));
            // Mostly valid filter types at plausible row starts.
            let stride = 1 + rng.below(400);
            for at in (0..raw.len()).step_by(stride) {
                raw[at] %= if rng.chance(95) { 5 } else { 255 };
            }
            let mut chunks = vec![(*b"IHDR", ihdr)];
            if color == 3 || rng.chance(10) {
                chunks.push((*b"PLTE", noise(rng.next(), 3 * (1 + rng.below(256)))));
            }
            if rng.chance(20) {
                chunks.push((*b"tRNS", noise(rng.next(), rng.below(300))));
            }
            chunks.push((*b"IDAT", zlib_stored(&raw)));
            chunks.push((*b"IEND", Vec::new()));
            assemble(&chunks)
        }
        _ => random_png(
            (width, height),
            LAYOUTS[rng.below(LAYOUTS.len())],
            rng.chance(30),
            rng.next(),
        ),
    }
}

const CHUNK_KINDS: [&[u8; 4]; 14] = [
    b"IHDR", b"PLTE", b"IDAT", b"IEND", b"tRNS", b"iCCP", b"acTL", b"fcTL", b"fdAT", b"tEXt",
    b"zTXt", b"iTXt", b"eXIf", b"gAMA",
];

/// One random mutation; chunk-level ones keep every checksum valid.
fn mutate(input: &mut Vec<u8>, rng: &mut Rng) {
    let chunks = split_chunks(input);
    match (rng.below(9), chunks) {
        (0, _) if !input.is_empty() => {
            let at = rng.below(input.len());
            input[at] ^= 1 << rng.below(8);
        }
        (1, _) if !input.is_empty() => {
            let at = rng.below(input.len());
            input[at] = [0, 1, 0x7F, 0x80, 0xFF, rng.next() as u8][rng.below(6)];
        }
        (2, _) => input.truncate(rng.below(input.len() + 1)),
        (3, Some(mut chunks)) => {
            // Header surgery: sizes, depth, colour, interlace.
            if let Some((_, ihdr)) = chunks.iter_mut().find(|(kind, _)| kind == b"IHDR") {
                if ihdr.len() >= 13 {
                    match rng.below(4) {
                        0 => ihdr[..4].copy_from_slice(&rng.size().to_be_bytes()),
                        1 => ihdr[4..8].copy_from_slice(&rng.size().to_be_bytes()),
                        2 => ihdr[8 + rng.below(5)] = rng.next() as u8,
                        _ => ihdr[12] ^= 1,
                    }
                }
            }
            *input = assemble(&chunks);
        }
        (4, Some(mut chunks)) if !chunks.is_empty() => {
            let at = rng.below(chunks.len());
            match rng.below(4) {
                0 => {
                    chunks.remove(at);
                }
                1 => chunks.insert(at, chunks[at].clone()),
                2 => {
                    let other = rng.below(chunks.len());
                    chunks.swap(at, other);
                }
                _ => {
                    // Split a chunk's data in two chunks of its kind.
                    let (kind, data) = chunks[at].clone();
                    let cut = rng.below(data.len() + 1);
                    chunks[at] = (kind, data[..cut].to_vec());
                    chunks.insert(at + 1, (kind, data[cut..].to_vec()));
                }
            }
            *input = assemble(&chunks);
        }
        (5, Some(mut chunks)) => {
            let kind = *CHUNK_KINDS[rng.below(CHUNK_KINDS.len())];
            let data = noise(rng.next(), rng.below(64));
            let at = rng.below(chunks.len() + 1);
            chunks.insert(at, (kind, data));
            *input = assemble(&chunks);
        }
        (6, Some(mut chunks)) if !chunks.is_empty() => {
            // A byte of chunk data, re-checksummed so the change is decoded.
            let at = rng.below(chunks.len());
            let data = &mut chunks[at].1;
            if !data.is_empty() {
                let byte = rng.below(data.len());
                data[byte] ^= 1 << rng.below(8);
            }
            *input = assemble(&chunks);
        }
        (7, Some(mut chunks)) if !chunks.is_empty() => {
            // A chunk length that disagrees with its data.
            let at = rng.below(chunks.len());
            let mut bytes = png_fixtures::SIGNATURE.to_vec();
            for (index, (kind, data)) in chunks.drain(..).enumerate() {
                let mut encoded = chunk(&kind, &data);
                if index == at {
                    encoded[..4].copy_from_slice(&(rng.next() as u32).to_be_bytes());
                }
                bytes.extend_from_slice(&encoded);
            }
            *input = bytes;
        }
        _ => {
            let at = rng.below(input.len() + 1);
            let insert = noise(rng.next(), 1 + rng.below(16));
            input.splice(at..at, insert);
        }
    }
}

/// One case: no panic, allocation within the allowance, and a successful
/// decode, when the whole decode succeeds too, equal to it reduced the same way.
fn check(input: &[u8], max_edge: u32) -> Result<bool, String> {
    let (result, peak) = peak_during(|| decode(input, max_edge));
    let allowance = allowance(input, max_edge);
    if peak > allowance {
        return Err(format!("peak {peak} B over the allowance {allowance} B"));
    }
    let Ok(Some(scaled)) = result else {
        return Ok(false);
    };
    let mut reader = image::ImageReader::with_format(Cursor::new(input), image::ImageFormat::Png);
    reader.limits(limits());
    // The row decode never reads past the last row, so a damaged tail that
    // the whole decode refuses (no IEND, say) still scales.
    let Ok(whole) = reader.decode() else {
        return Ok(true);
    };
    let (width, height) = fitted(whole.width(), whole.height(), max_edge);
    let expected = reduce(whole, width, height);
    if expected.color() != scaled.color()
        || (expected.width(), expected.height()) != (scaled.width(), scaled.height())
        || expected.as_bytes() != scaled.as_bytes()
    {
        return Err("the scaled decode differs from the whole decode".into());
    }
    Ok(true)
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

#[test]
fn mutated_pngs_never_crash_overallocate_or_differ_from_the_whole_decode() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let cases = env_u64("PNG_FUZZ_CASES", 10_000);
    let seed = env_u64("PNG_FUZZ_SEED", 0x5EED_2142);
    // Odd and non-zero (xorshift), and distinct for every seed below 2^63.
    let mut rng = Rng(seed.wrapping_shl(1) | 1);
    let mut decoded = 0u64;
    for case in 0..cases {
        let mut input = seed_input(&mut rng);
        for _ in 0..rng.below(5) {
            mutate(&mut input, &mut rng);
        }
        let max_edge = match rng.below(4) {
            0 => 1 + rng.below(4096) as u32,
            _ => 1 + rng.below(80) as u32,
        };
        let outcome = std::panic::catch_unwind(|| check(&input, max_edge))
            .unwrap_or_else(|_| Err("panicked".into()));
        match outcome {
            Ok(true) => decoded += 1,
            Ok(false) => {}
            Err(failure) => {
                let dump = std::env::var_os("PNG_FUZZ_DUMP_DIR")
                    .map_or_else(std::env::temp_dir, Into::into)
                    .join(format!("png-rows-fuzz-{seed}-{case}.png"));
                let _ = std::fs::write(&dump, &input);
                panic!(
                    "case {case} (seed {seed}, max edge {max_edge}): {failure}; input at {dump:?}"
                );
            }
        }
    }
    eprintln!("png_rows fuzz: {cases} cases, {decoded} decoded, seed {seed}");
    assert!(
        cases < 1000 || decoded * 20 > cases,
        "too few cases decode ({decoded}/{cases}): the mutations no longer reach the rows"
    );
}

/// The point of decoding row by row: a frame past the decode budget
/// (5800² RGBA16 = 257 MiB) holds about the output and a band, never the frame.
#[test]
fn a_frame_past_the_budget_decodes_in_a_few_mebibytes() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let side = 5800u32;
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, side, side);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Sixteen);
        encoder.set_compression(png::Compression::Fastest);
        let mut writer = encoder.write_header().unwrap();
        let mut stream = writer.stream_writer().unwrap();
        let row = noise(42, side as usize * 8);
        for _ in 0..side {
            std::io::Write::write_all(&mut stream, &row).unwrap();
        }
        stream.finish().unwrap();
        writer.finish().unwrap();
    }

    let (scaled, peak) = peak_during(|| decode(&bytes, 1024));
    let scaled = scaled.unwrap().unwrap();
    assert_eq!((scaled.width(), scaled.height()), (1024, 1024));
    // Output 4 MiB; a band of 6 rows of 46 KiB.
    assert!(peak < 8 * MIB, "peak {peak} B");
}
