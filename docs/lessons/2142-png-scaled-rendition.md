# #2142: oversized PNG previews decode row by row

The preview rendition decoded every non-JPEG whole under `decode_limits()`
(256 MiB) and then area-averaged it down, so an RGBA PNG past about 8192²
or a 16-bit one past the budget was refused. The WebView hid this by showing
the original; the GPUI shell has no such fallback.

- **Stream into the existing reduction, not a new one.** `png_rows` reads
  rows with the `png` crate and hands each complete band of source rows to the
  rendition's own `reduce` (the old `downscale` body) at one output row. The
  band bounds are `imageops::thumbnail`'s (`ceil(y·ratio)` to
  `ceil(y·ratio + ratio)`, in f32, the same expressions), and its block sum is
  integer, so the result is byte-identical to the whole decode's. A proptest
  over every colour type and bit depth checks exactly that; if `image` ever
  changes `thumbnail`, that test fails rather than the renditions drifting.
- **`DynamicImage::from_decoder` is the typed-buffer seam.** Implementing
  `ImageDecoder` for the scaled output lets `image` allocate it once in the
  colour type a whole decode would give (u16 for 16-bit) and the loop write
  each reduced row into it; building a `DynamicImage` from raw bytes otherwise
  needs a match over every layout or a second copy of the output.
- **Adam7 cannot stream.** Each pass spans the whole frame, so interlaced
  PNGs keep the whole decode (and are refused past the budget, as before).
- **png 0.18 panics on a PLTE that is not whole RGB entries.** It accepts any
  PLTE of 3–768 bytes and then indexes past a 10-byte one while expanding an
  indexed image. The fuzz harness found it in its first 25 000 cases.
  `png_rows::palette_ok` refuses such a palette for indexed images only (a
  truecolour image's suggested PLTE is never expanded, and the whole decode
  accepts it); the row decode checks it before either decode reaches a row,
  and the tile thumbnails' whole decode (`decode_image_ungated`) runs a
  `read_info` pre-pass (chunks up to IDAT, no pixels) for PNGs.
- **Count allocations, not just crashes.** `tests/png_rows_fuzz.rs` installs a
  tracking global allocator (an integration test is its own binary, so it does
  not affect the lib tests) and asserts each case's peak against the output
  plus a few bands. Its first failure was the harness itself: it parsed the
  header through a chunk splitter that gave up on trailing junk the decoder
  never reads. Parse what the decoder parses (the leading IHDR).
- **Judge damage as the whole decode does.** A first version verified
  Adler-32 and read through IEND. Both refuse files the whole decode renders
  (a bad Adler-32, a chunk cut off after the image data), and the GPUI shell
  has no original to fall back on, so that was a regression, not hardening.
  Every row is still decoded, so leniency never yields a partial rendition.
