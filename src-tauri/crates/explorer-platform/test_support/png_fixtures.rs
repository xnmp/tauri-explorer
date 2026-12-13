//! PNG fixtures built byte by byte (#2142): random samples in every layout,
//! Adam7 files (no encoder here writes one) and chunk surgery with valid
//! checksums. Shared by the rendition tests and the row-decode fuzz harness
//! (`tests/png_rows_fuzz.rs`); each uses a subset.
#![allow(dead_code)]

/// Every colour type and bit depth a PNG can carry, palettes included.
pub const PNG_LAYOUTS: &[(png::ColorType, png::BitDepth)] = {
    use png::BitDepth::*;
    use png::ColorType::*;
    &[
        (Grayscale, One),
        (Grayscale, Two),
        (Grayscale, Four),
        (Grayscale, Eight),
        (Grayscale, Sixteen),
        (GrayscaleAlpha, Eight),
        (GrayscaleAlpha, Sixteen),
        (Rgb, Eight),
        (Rgb, Sixteen),
        (Rgba, Eight),
        (Rgba, Sixteen),
        (Indexed, One),
        (Indexed, Two),
        (Indexed, Four),
        (Indexed, Eight),
    ]
};

/// Deterministic noise (xorshift64*), so a failing case reproduces.
pub fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut state = seed | 1;
    (0..len)
        .map(|_| {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            (state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 56) as u8
        })
        .collect()
}

/// A PNG of random samples. `trns` adds a tRNS chunk (per-entry alpha for a
/// palette, a transparent colour otherwise), which expands to an alpha channel.
pub fn random_png(
    (width, height): (u32, u32),
    (color, depth): (png::ColorType, png::BitDepth),
    trns: bool,
    seed: u64,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(color);
    encoder.set_depth(depth);
    let entries = 1usize << (depth as u8).min(8);
    if color == png::ColorType::Indexed {
        encoder.set_palette(noise(seed ^ 1, entries * 3));
    }
    if trns {
        match color {
            png::ColorType::Indexed => encoder.set_trns(noise(seed ^ 2, entries)),
            png::ColorType::Grayscale => encoder.set_trns(vec![0, 0]),
            png::ColorType::Rgb => encoder.set_trns(vec![0; 6]),
            _ => {}
        }
    }
    let mut writer = encoder.write_header().unwrap();
    let samples = width as usize * color.samples() * depth as usize;
    let row_bytes = samples.div_ceil(8);
    // Low-entropy noise, so the tRNS colour (0) occurs.
    let data: Vec<u8> = noise(seed, row_bytes * height as usize)
        .into_iter()
        .map(|b| if b < 32 { 0 } else { b })
        .collect();
    writer.write_image_data(&data).unwrap();
    writer.finish().unwrap();
    bytes
}

/// Standard CRC-32 (PNG chunk checksums), for fixtures that edit a chunk.
pub fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

/// A PNG chunk: length, type, data, CRC.
pub fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    let body = [kind.as_slice(), data].concat();
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
    out
}

pub const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// A PNG's chunks (type, data), or None when it does not parse as chunks.
pub fn split_chunks(png: &[u8]) -> Option<Vec<([u8; 4], Vec<u8>)>> {
    let mut rest = png.strip_prefix(SIGNATURE)?;
    let mut chunks = Vec::new();
    while !rest.is_empty() {
        let len = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        let kind = rest.get(4..8)?.try_into().ok()?;
        chunks.push((kind, rest.get(8..8usize.checked_add(len)?)?.to_vec()));
        rest = rest.get(12usize.checked_add(len)?..)?;
    }
    Some(chunks)
}

/// A PNG of these chunks, every checksum valid.
pub fn assemble(chunks: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = SIGNATURE.to_vec();
    for (kind, data) in chunks {
        out.extend_from_slice(&chunk(kind, data));
    }
    out
}

/// A zlib stream of stored (uncompressed) deflate blocks.
pub fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = data.chunks(65_535).collect();
    for (index, block) in blocks.iter().enumerate() {
        out.push(u8::from(index + 1 == blocks.len()));
        let len = block.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(block);
    }
    let (a, b) = data.iter().fold((1u32, 0u32), |(a, b), &byte| {
        let a = (a + u32::from(byte)) % 65_521;
        (a, (b + a) % 65_521)
    });
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

/// `image` as an Adam7-interlaced RGB PNG (no encoder here writes one).
pub fn adam7_png(image: &image::RgbImage) -> Vec<u8> {
    const PASSES: [(u32, u32, u32, u32); 7] = [
        (0, 0, 8, 8),
        (4, 0, 8, 8),
        (0, 4, 4, 8),
        (2, 0, 4, 4),
        (0, 2, 2, 4),
        (1, 0, 2, 2),
        (0, 1, 1, 2),
    ];
    let (width, height) = image.dimensions();
    let mut raw = Vec::new();
    for (x0, y0, dx, dy) in PASSES {
        if x0 >= width || y0 >= height {
            continue;
        }
        for y in (y0..height).step_by(dy as usize) {
            raw.push(0); // filter: none
            for x in (x0..width).step_by(dx as usize) {
                raw.extend_from_slice(&image.get_pixel(x, y).0);
            }
        }
    }
    let mut ihdr = width.to_be_bytes().to_vec();
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 1]); // 8-bit RGB, Adam7
    [
        SIGNATURE.to_vec(),
        chunk(b"IHDR", &ihdr),
        chunk(b"IDAT", &zlib_stored(&raw)),
        chunk(b"IEND", &[]),
    ]
    .concat()
}
