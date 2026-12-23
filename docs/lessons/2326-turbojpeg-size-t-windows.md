# TurboJPEG's Rust bindings write past a size on Windows (#2326)

`turbojpeg-sys` (1.1.1 and 1.2.0) ships one pregenerated `bindings.rs` with
`size_t = c_ulong`. That is 64 bits on Linux and macOS and 32 on Windows, so a
C function that returns a size through a pointer (`tj3Compress8`,
`tj3GetICCProfile`) wrote 8 bytes into a 4-byte variable. The `turbojpeg`
crate's compress functions make the same call.

Whether that crashes depends on what the compiler put beside the variable. The
tests passed for months, then crashed on every run once CI built the platform
crate without the WebView shell. The large-image preview encoded its JPEGs this
way in released Windows builds.

- `thumbnails.rs` declares the functions it needs with `usize` and encodes
  through `turbo_encode`. Do not call the crate's compress functions.
- A crash that appears after an unrelated build change can still be an old bug:
  the first guess here, the build's debug setting, was wrong. Running each test
  in its own process on the failing system named the test in one run.
- Check integer types in pregenerated FFI bindings: `c_long` and `c_ulong`
  change size on Windows.
