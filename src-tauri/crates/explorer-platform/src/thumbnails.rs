//! Thumbnail generation module for Tauri commands.
//! Issue: tauri-explorer-im3m, tauri-explorer-i0yt, tauri-e2mn
//!
//! Provides fast, cached thumbnail generation for image files.
//! Uses async commands with spawn_blocking to avoid freezing the UI.
//! Supports two-tier progressive loading: micro (16x16) + full (128x128).

use crate::error::AppError;
use base64::Engine as _;
use image::ImageReader;
use lru::LruCache;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

mod exif_preview;
pub mod png_rows;
pub mod preview_rendition;

/// Default thumbnail size (width and height in pixels)
const THUMBNAIL_SIZE: u32 = 128;

/// Micro thumbnail size for progressive loading preview
const MICRO_SIZE: u32 = 16;

// ─── Decode-safety limits (security audit S1) ───────────────────────────────
// A crafted image header (e.g. an IHDR claiming 65500×65500) would otherwise
// make the decoder allocate a multi-GB buffer *before* the thumbnail resize.

/// Maximum width/height a decoded image may claim.
pub const MAX_IMAGE_DIM: u32 = 16_384;
/// Maximum total allocation a single decode may perform.
pub const MAX_IMAGE_ALLOC_BYTES: u64 = 256 * 1024 * 1024;
/// Maximum source file size accepted for decoding.
pub const MAX_IMAGE_FILE_BYTES: u64 = 200 * 1024 * 1024;

pub fn decode_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIM);
    limits.max_image_height = Some(MAX_IMAGE_DIM);
    limits.max_alloc = Some(MAX_IMAGE_ALLOC_BYTES);
    limits
}

/// Reject oversized source files before reading them into memory.
pub fn check_image_file_size(path: &Path) -> Result<(), AppError> {
    let len = fs::metadata(path)?.len();
    if len > MAX_IMAGE_FILE_BYTES {
        return Err(AppError::Other(format!(
            "Image file too large to decode safely ({} bytes, limit {} bytes)",
            len, MAX_IMAGE_FILE_BYTES
        )));
    }
    Ok(())
}

/// Supported image extensions for thumbnail generation.
/// AVIF decodes through the bundled `explorer_avif` decoder (the same one the
/// preview pane and crop editor use), so every build supports it; the optional
/// `avif` cargo feature only adds image's dav1d decoder (#1659).
const SUPPORTED_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "icns", "avif"];

/// Supported video extensions for frame-extraction thumbnails (requires ffmpeg).
const SUPPORTED_VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mov", "mkv", "webm", "avi", "wmv", "flv", "m4v", "mpg", "mpeg",
];

/// Audio extensions that can carry embedded cover art. We extract the attached
/// picture (not a frame) via ffmpeg. m4a/mp3/flac/etc. commonly have album art.
const SUPPORTED_AUDIO_EXTENSIONS: &[&str] = &[
    "m4a", "mp3", "flac", "ogg", "opus", "aac", "wma", "m4b", "aiff", "alac",
];

/// Get the cache directory for thumbnails
pub fn get_cache_dir() -> Option<PathBuf> {
    dirs::cache_dir().map(|p| p.join("tauri-explorer").join("thumbnails"))
}

/// Cache version - bump when thumbnail generation logic changes to invalidate stale cache
const CACHE_VERSION: u8 = 4;

/// Generate a cache key (hash) for a file path + modification time (secs + nanos)
/// + file length + thumbnail size + cache version.
fn generate_cache_key(path: &Path, size: u32) -> Option<String> {
    generate_namespaced_cache_key(b"", path, size)
}

/// As `generate_cache_key`, with `namespace` hashed first so another product
/// (the Preview pane's renditions, #1054) can share the cache directory without
/// colliding with a tile thumbnail of the same file and size. The empty
/// namespace reproduces the tile-thumbnail keys exactly.
fn generate_namespaced_cache_key(namespace: &[u8], path: &Path, size: u32) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?;
    let modified_dur = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(cache_key_from_parts(
        namespace,
        &crate::wire_path::encode_path(path),
        modified_dur,
        metadata.len(),
        size,
    ))
}

/// The cache-key hash over already-read file facts.
fn cache_key_from_parts(
    namespace: &[u8],
    path: &str,
    modified: std::time::Duration,
    len: u64,
    size: u32,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(namespace);
    hasher.update(path.as_bytes());
    hasher.update(modified.as_secs().to_le_bytes());
    hasher.update(modified.subsec_nanos().to_le_bytes());
    hasher.update(len.to_le_bytes());
    hasher.update(size.to_le_bytes());
    hasher.update([CACHE_VERSION]);
    hex::encode(hasher.finalize())
}

/// Check if a file is a supported image type
pub fn is_supported_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| SUPPORTED_EXTENSIONS.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
}

/// Check if a file is a supported audio type (thumbnail via embedded cover art)
pub fn is_supported_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| SUPPORTED_AUDIO_EXTENSIONS.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
}

/// Check if a file is a supported video type (thumbnail via ffmpeg frame extraction)
pub fn is_supported_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| SUPPORTED_VIDEO_EXTENSIONS.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
}

/// Get cached thumbnail path if it exists
fn get_cached_thumbnail(cache_key: &str) -> Option<PathBuf> {
    let cache_dir = get_cache_dir()?;
    let cache_path = cache_dir.join(format!("{}.jpg", cache_key));

    if cache_path.exists() {
        Some(cache_path)
    } else {
        None
    }
}

/// Save raw JPEG bytes to cache (atomic write), occasionally pruning the cache.
fn save_to_cache(cache_key: &str, data: &[u8]) {
    if let Some(cache_dir) = get_cache_dir() {
        let _ = fs::create_dir_all(&cache_dir);
        let cache_path = cache_dir.join(format!("{}.jpg", cache_key));
        let _ = crate::config::write_cache_at(&cache_path, data);
        maybe_prune_disk_cache(&cache_dir, data.len() as u64);
    }
}

// ─── Disk cache pruning ─────────────────────────────────────────────────────

/// Maximum total size of the on-disk thumbnail cache (~500 MB).
const MAX_DISK_CACHE_BYTES: u64 = 500 * 1024 * 1024;

/// Prune at most every N cache writes to keep the directory scan cheap.
const PRUNE_EVERY_N_WRITES: u64 = 256;

/// ...or once this many bytes were written since the last prune. Tile
/// thumbnails are a few KB, so the write count alone bounded the overshoot;
/// Preview renditions (#1054) are up to several MB each, and 256 of them
/// would overshoot the cap by gigabytes before the next scan.
const PRUNE_EVERY_N_BYTES: u64 = 32 * 1024 * 1024;

/// The size cap and write counters of one pruned cache directory. Tile
/// thumbnails and Preview renditions (#1054) keep separate directories and
/// budgets, so multi-MB renditions cannot evict thousands of thumbnails.
pub(crate) struct PruneBudget {
    max_bytes: u64,
    writes: AtomicU64,
    bytes_since_prune: AtomicU64,
}

impl PruneBudget {
    pub(crate) const fn new(max_bytes: u64) -> Self {
        Self {
            max_bytes,
            writes: AtomicU64::new(0),
            bytes_since_prune: AtomicU64::new(0),
        }
    }
}

static THUMBNAIL_BUDGET: PruneBudget = PruneBudget::new(MAX_DISK_CACHE_BYTES);

/// Whether the write numbered `write_index` (0-based), bringing the bytes
/// written since the last prune to `bytes_since_prune`, should trigger a prune.
fn prune_due(write_index: u64, bytes_since_prune: u64) -> bool {
    write_index.is_multiple_of(PRUNE_EVERY_N_WRITES) || bytes_since_prune >= PRUNE_EVERY_N_BYTES
}

/// Every `PRUNE_EVERY_N_WRITES` writes (including the first of a session), or
/// every `PRUNE_EVERY_N_BYTES` written, evict oldest-mtime entries until the
/// cache fits under the size cap. Callers are already on a blocking thread
/// (spawn_blocking), so the directory scan never runs on the async runtime.
fn maybe_prune_disk_cache(cache_dir: &Path, written: u64) {
    maybe_prune_with_budget(cache_dir, written, &THUMBNAIL_BUDGET);
}

/// As `maybe_prune_disk_cache`, for the directory `budget` caps.
pub(crate) fn maybe_prune_with_budget(cache_dir: &Path, written: u64, budget: &PruneBudget) {
    let count = budget.writes.fetch_add(1, Ordering::Relaxed);
    let bytes = budget
        .bytes_since_prune
        .fetch_add(written, Ordering::Relaxed)
        .saturating_add(written);
    if !prune_due(count, bytes) {
        return;
    }
    budget.bytes_since_prune.store(0, Ordering::Relaxed);
    prune_disk_cache(cache_dir, budget.max_bytes);
}

fn prune_disk_cache(cache_dir: &Path, max_bytes: u64) {
    let Ok(read_dir) = fs::read_dir(cache_dir) else {
        return;
    };

    let mut entries: Vec<(PathBuf, std::time::SystemTime, u64)> = read_dir
        .flatten()
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            if !metadata.is_file() {
                return None;
            }
            let modified = metadata.modified().ok()?;
            Some((entry.path(), modified, metadata.len()))
        })
        .collect();

    let mut total: u64 = entries.iter().map(|(_, _, len)| len).sum();
    if total <= max_bytes {
        return;
    }

    // Oldest first
    entries.sort_by_key(|(_, modified, _)| *modified);
    for (path, _, len) in entries {
        if total <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
    log::info!("Pruned thumbnail disk cache to {} bytes", total);
}

// ─── In-flight generation dedup ─────────────────────────────────────────────

/// Per-cache-key locks so concurrent requests for the same thumbnail don't
/// decode the same image twice. The second caller blocks until the first
/// finishes, then hits the freshly written cache.
static INFLIGHT: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();

fn inflight_map() -> &'static Mutex<HashMap<String, Arc<Mutex<()>>>> {
    INFLIGHT.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Acquire the lock object for a cache key (creating it if absent).
fn inflight_lock(cache_key: &str) -> Arc<Mutex<()>> {
    let mut map = inflight_map().lock().unwrap_or_else(|p| p.into_inner());
    map.entry(cache_key.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

/// Drop the map entry once no other caller holds the lock.
fn inflight_release(cache_key: &str, lock: Arc<Mutex<()>>) {
    let mut map = inflight_map().lock().unwrap_or_else(|p| p.into_inner());
    // 2 = the map's clone + ours; nobody else is waiting on this key.
    if Arc::strong_count(&lock) <= 2 {
        map.remove(cache_key);
    }
}

/// Run `work` while holding the per-key in-flight lock for `cache_key`.
fn with_inflight_lock<T>(cache_key: &str, work: impl FnOnce() -> T) -> T {
    let lock = inflight_lock(cache_key);
    let result = {
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        work()
    };
    inflight_release(cache_key, lock);
    result
}

/// Encode an RGB8 image to JPEG bytes at the given quality
fn encode_jpeg(img: &image::RgbImage, quality: u8) -> Result<Vec<u8>, AppError> {
    let mut buffer = Cursor::new(Vec::new());
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buffer, quality);
    encoder
        .encode(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| AppError::Other(format!("Failed to encode JPEG: {}", e)))?;
    Ok(buffer.into_inner())
}

/// Format raw bytes as a data URI
fn to_data_uri(data: &[u8]) -> String {
    format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(data)
    )
}

// ─── In-memory LRU cache ────────────────────────────────────────────────────

const LRU_CAPACITY: usize = 512;

static THUMB_LRU: OnceLock<Mutex<LruCache<String, String>>> = OnceLock::new();

fn get_lru_cache() -> &'static Mutex<LruCache<String, String>> {
    THUMB_LRU.get_or_init(|| Mutex::new(LruCache::new(NonZeroUsize::new(LRU_CAPACITY).unwrap())))
}

fn lru_get(key: &str) -> Option<String> {
    get_lru_cache().lock().ok()?.get(key).cloned()
}

fn lru_put(key: String, value: String) {
    if let Ok(mut cache) = get_lru_cache().lock() {
        cache.put(key, value);
    }
}

#[cfg(test)]
fn lru_clear() {
    if let Ok(mut cache) = get_lru_cache().lock() {
        cache.clear();
    }
}

// ─── Diagnostics (#593) ─────────────────────────────────────────────────────
// Aggregate counters logged periodically plus per-request lines for slow
// generations, in the same spirit as the `gitstat:`/`navigation` log lines.

pub(crate) mod diag {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use std::time::Duration;

    /// A single request slower than this gets its own log line.
    const SLOW_MS: u64 = 100;
    /// Emit an aggregate summary every N requests.
    const LOG_EVERY: u64 = 100;

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum Source {
        MemoryHit,
        DiskHit,
        Decoded,
    }

    impl Source {
        fn label(self) -> &'static str {
            match self {
                Source::MemoryHit => "lru",
                Source::DiskHit => "disk",
                Source::Decoded => "decode",
            }
        }
    }

    static REQUESTS: AtomicU64 = AtomicU64::new(0);
    static LRU_HITS: AtomicU64 = AtomicU64::new(0);
    static DISK_HITS: AtomicU64 = AtomicU64::new(0);
    static DECODES: AtomicU64 = AtomicU64::new(0);
    static TOTAL_US: AtomicU64 = AtomicU64::new(0);
    static DECODE_US: AtomicU64 = AtomicU64::new(0);
    static GATE_WAIT_US: AtomicU64 = AtomicU64::new(0);
    static MAX_TOTAL_US: AtomicU64 = AtomicU64::new(0);

    /// Record one thumbnail request. `kind` is "full" / "micro" / "video" /
    /// "preview"; `decode` is the image-decode portion (including gate wait)
    /// when one happened; `gate_wait` is the time spent queued for a decode
    /// permit. The per-request slow line triggers on time actually WORKED
    /// (total minus gate wait) — a cold-scroll burst queues most requests
    /// behind the decode gate, and logging every queued request as "slow"
    /// would spam exactly when it's least informative.
    pub fn record(
        kind: &str,
        source: Source,
        total: Duration,
        decode: Option<Duration>,
        gate_wait: Duration,
        path: &std::path::Path,
        size: u32,
    ) {
        let total_us = total.as_micros() as u64;
        match source {
            Source::MemoryHit => LRU_HITS.fetch_add(1, Relaxed),
            Source::DiskHit => DISK_HITS.fetch_add(1, Relaxed),
            Source::Decoded => DECODES.fetch_add(1, Relaxed),
        };
        TOTAL_US.fetch_add(total_us, Relaxed);
        if let Some(d) = decode {
            DECODE_US.fetch_add(d.as_micros() as u64, Relaxed);
        }
        GATE_WAIT_US.fetch_add(gate_wait.as_micros() as u64, Relaxed);
        MAX_TOTAL_US.fetch_max(total_us, Relaxed);

        let worked = total.saturating_sub(gate_wait);
        if worked.as_millis() as u64 >= SLOW_MS {
            log::info!(
                "thumb: slow {} ({}) size={} total={}ms decode={}ms wait={}ms path={:?}",
                kind,
                source.label(),
                size,
                total.as_millis(),
                decode
                    .map(|d| d.saturating_sub(gate_wait).as_millis())
                    .unwrap_or(0),
                gate_wait.as_millis(),
                path
            );
        }

        let n = REQUESTS.fetch_add(1, Relaxed) + 1;
        if n.is_multiple_of(LOG_EVERY) {
            let lru = LRU_HITS.swap(0, Relaxed);
            let disk = DISK_HITS.swap(0, Relaxed);
            let decodes = DECODES.swap(0, Relaxed);
            let total_ms = TOTAL_US.swap(0, Relaxed) / 1000;
            let decode_ms = DECODE_US.swap(0, Relaxed) / 1000;
            let wait_ms = GATE_WAIT_US.swap(0, Relaxed) / 1000;
            let max_ms = MAX_TOTAL_US.swap(0, Relaxed) / 1000;
            let window = lru + disk + decodes;
            log::info!(
                "thumb: last {} requests: {} lru, {} disk, {} decoded; total {}ms (decode {}ms, gate-wait {}ms), max {}ms, avg {:.1}ms",
                window,
                lru,
                disk,
                decodes,
                total_ms,
                decode_ms.saturating_sub(wait_ms),
                wait_ms,
                max_ms,
                total_ms as f64 / window.max(1) as f64
            );
        }
    }
}

// ─── JPEG DCT scaling ───────────────────────────────────────────────────────

const JPEG_EXTENSIONS: &[&str] = &["jpg", "jpeg"];

fn is_jpeg(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| JPEG_EXTENSIONS.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
}

fn decode_jpeg_scaled(path: &Path, target_size: u32) -> Result<image::DynamicImage, AppError> {
    check_image_file_size(path)?;
    let mut file = fs::File::open(path)?;
    let mut jpeg = Vec::new();
    Read::by_ref(&mut file)
        .take(crate::exif::HEAD)
        .read_to_end(&mut jpeg)?;
    let rgb = match decode_exif_preview(&jpeg, target_size) {
        Some(preview) => preview,
        None => {
            file.read_to_end(&mut jpeg)?;
            UntrustedJpeg::new()?.decode_scaled(&jpeg, target_size)?
        }
    };
    Ok(image::DynamicImage::ImageRgb8(rgb))
}

fn decode_exif_preview(head: &[u8], target_size: u32) -> Option<image::RgbImage> {
    let preview = exif_preview::find(head, target_size)?;
    let decoded = UntrustedJpeg::new()
        .and_then(|mut jpeg| jpeg.decode_scaled(preview.jpeg, target_size))
        .ok()?;
    preview.trimmed(decoded)
}

/// Most progressive scans a file may carry: libjpeg-turbo's recommendation
/// for untrusted input (`TJFLAG_LIMITSCANS`, `tjdecomp -maxscans`). Every
/// scan re-walks the coefficients, so thousands of tiny ones cost unbounded CPU.
const JPEG_SCAN_LIMIT: libc::c_int = 500;

/// A TurboJPEG decompressor configured for untrusted files (PLAT-1), through
/// the raw API because `turbojpeg::Decompressor` exposes neither marker saving
/// nor the scan limit:
/// - marker saving off: by default TurboJPEG copies every APP2 segment (to
///   assemble an ICC profile), so a file of APP2 segments cost its own size;
/// - a scan limit;
/// - any warning stops the decode as an error: TurboJPEG reports a fatal error
///   that follows a warning as a warning, which accepting warnings turned into
///   black cached thumbnails (#2140). Damaged files take the whole-image
///   fallback.
///
/// libjpeg's memory limit stays off: it covers only the coefficient buffers
/// that progressive and multi-scan files hold in full at any scale (width ×
/// height × components × 2 bytes, which `MAX_IMAGE_DIM` bounds), so the decode
/// budget refused real photos above about 89 MP (#2140).
struct UntrustedJpeg(turbojpeg::raw::tjhandle);

impl UntrustedJpeg {
    fn new() -> Result<Self, AppError> {
        use turbojpeg::raw;
        // SAFETY: tj3Init has no preconditions; a null handle is refused.
        let handle = unsafe { raw::tj3Init(raw::TJINIT_TJINIT_DECOMPRESS as libc::c_int) };
        if handle.is_null() {
            return Err(AppError::Other("turbojpeg init failed".into()));
        }
        let jpeg = Self(handle);
        for (param, value) in [
            (raw::TJPARAM_TJPARAM_SAVEMARKERS, 0),
            (raw::TJPARAM_TJPARAM_STOPONWARNING, 1),
            (raw::TJPARAM_TJPARAM_SCANLIMIT, JPEG_SCAN_LIMIT),
        ] {
            // SAFETY: the handle is live until `drop`.
            if unsafe { raw::tj3Set(jpeg.0, param as libc::c_int, value) } != 0 {
                return Err(jpeg.error("turbojpeg setup failed"));
            }
        }
        Ok(jpeg)
    }

    /// Decodes `data` to RGB at the largest DCT scale (1/8 to 1) whose longer
    /// edge still covers `target_size`.
    fn decode_scaled(
        &mut self,
        data: &[u8],
        target_size: u32,
    ) -> Result<image::RgbImage, AppError> {
        use turbojpeg::raw;
        let size = raw::size_t::try_from(data.len())
            .map_err(|_| AppError::Other("JPEG too large".into()))?;
        // SAFETY: `data` outlives the call and `size` is its length.
        if unsafe { raw::tj3DecompressHeader(self.0, data.as_ptr(), size) } != 0 {
            return Err(self.error("turbojpeg header read failed"));
        }
        // SAFETY: the handle is live.
        let get = |param| unsafe { raw::tj3Get(self.0, param as libc::c_int) };
        // The buffer below holds 8-bit samples at the DCT scale. libjpeg
        // decodes lossless files only at 1:1, whatever the factor (#2140: a
        // heap overflow), and other precisions need the 12/16-bit API.
        if get(raw::TJPARAM_TJPARAM_LOSSLESS) != 0 || get(raw::TJPARAM_TJPARAM_PRECISION) != 8 {
            return Err(AppError::Other("turbojpeg: lossless or not 8-bit".into()));
        }
        let (width, height) = (
            get(raw::TJPARAM_TJPARAM_JPEGWIDTH),
            get(raw::TJPARAM_TJPARAM_JPEGHEIGHT),
        );
        let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) else {
            return Err(AppError::Other("turbojpeg header has no dimensions".into()));
        };
        let max_dim = width.max(height);
        if width == 0 || height == 0 || max_dim > MAX_IMAGE_DIM {
            return Err(AppError::Other(format!(
                "Image dimensions too large to decode safely ({}x{}, limit {})",
                width, height, MAX_IMAGE_DIM
            )));
        }
        let denom = [8, 4, 2]
            .into_iter()
            .find(|denom| max_dim / denom >= target_size)
            .unwrap_or(1);
        let factor = raw::tjscalingfactor {
            num: 1,
            denom: denom as libc::c_int,
        };
        // SAFETY: the handle is live; 1/2, 1/4 and 1/8 are supported factors.
        if unsafe { raw::tj3SetScalingFactor(self.0, factor) } != 0 {
            return Err(self.error("turbojpeg set scale failed"));
        }
        let (width, height) = (width.div_ceil(denom), height.div_ceil(denom));
        let pitch = width as usize * 3;
        let mut pixels = vec![0u8; pitch * height as usize];
        // SAFETY: `pixels` holds `height` rows of `pitch` bytes. For an 8-bit
        // DCT file (lossless refused above) libjpeg writes `TJSCALED` rows of
        // `TJSCALED` RGB pixels for this factor, and `data` is the same bytes
        // whose header was read.
        let status = unsafe {
            raw::tj3Decompress8(
                self.0,
                data.as_ptr(),
                size,
                pixels.as_mut_ptr(),
                pitch as libc::c_int,
                raw::TJPF_TJPF_RGB,
            )
        };
        if status != 0 {
            return Err(self.error("turbojpeg decompress failed"));
        }
        image::RgbImage::from_raw(width, height, pixels).ok_or_else(|| {
            AppError::Other("Failed to create RgbImage from turbojpeg output".into())
        })
    }

    fn error(&self, context: &str) -> AppError {
        // SAFETY: the handle is live; the string is NUL-terminated and copied.
        let message = unsafe { std::ffi::CStr::from_ptr(turbojpeg::raw::tj3GetErrorStr(self.0)) };
        AppError::Other(format!("{context}: {}", message.to_string_lossy()))
    }

    /// Bytes of ICC profile the decoder kept from the file's APP2 segments.
    #[cfg(test)]
    fn retained_icc_bytes(&mut self) -> usize {
        let (mut buffer, mut size) = (std::ptr::null_mut(), 0);
        // SAFETY: the handle is live; a returned buffer is ours to free.
        if unsafe { tj3GetICCProfile(self.0, &mut buffer, &mut size) } != 0 {
            return 0;
        }
        // SAFETY: `buffer` came from tj3GetICCProfile.
        unsafe { turbojpeg::raw::tj3Free(buffer.cast()) };
        size
    }
}

impl Drop for UntrustedJpeg {
    fn drop(&mut self) {
        // SAFETY: the handle came from tj3Init and is destroyed once.
        unsafe { turbojpeg::raw::tj3Destroy(self.0) }
    }
}

// `turbojpeg-sys` declares C's `size_t` as `c_ulong`, 32 bits on Windows, so a
// call that returns a size through a pointer writes 4 bytes past it there
// (#2326). Call these instead of that crate's versions, and of the `turbojpeg`
// functions that compress.
extern "C" {
    fn tj3Compress8(
        handle: turbojpeg::raw::tjhandle,
        pixels: *const u8,
        width: libc::c_int,
        pitch: libc::c_int,
        height: libc::c_int,
        pixel_format: libc::c_int,
        jpeg: *mut *mut u8,
        jpeg_size: *mut usize,
    ) -> libc::c_int;
    #[cfg(test)]
    fn tj3GetICCProfile(
        handle: turbojpeg::raw::tjhandle,
        icc: *mut *mut u8,
        icc_size: *mut usize,
    ) -> libc::c_int;
}

/// A TurboJPEG compressor, freed with its output buffer on drop.
struct JpegEncoder {
    handle: turbojpeg::raw::tjhandle,
    jpeg: *mut u8,
}

impl Drop for JpegEncoder {
    fn drop(&mut self) {
        // SAFETY: both came from TurboJPEG and are freed once; either may be null.
        unsafe {
            turbojpeg::raw::tj3Free(self.jpeg.cast());
            turbojpeg::raw::tj3Destroy(self.handle);
        }
    }
}

/// Encodes unpadded rows of `width` × `height` `pixels` as a JPEG, with
/// TurboJPEG `params`.
fn turbo_encode(
    pixels: &[u8],
    (width, height): (u32, u32),
    format: turbojpeg::PixelFormat,
    params: &[(turbojpeg::raw::TJPARAM, libc::c_int)],
) -> Result<Vec<u8>, AppError> {
    use turbojpeg::raw;
    let row = width as usize * format.size();
    assert_eq!(pixels.len(), row * height as usize, "unpadded rows");
    let too_large = |_| AppError::Other("image too large to encode as JPEG".into());
    let width = libc::c_int::try_from(width).map_err(too_large)?;
    let height = libc::c_int::try_from(height).map_err(too_large)?;
    let mut encoder = JpegEncoder {
        // SAFETY: tj3Init has no preconditions; a null handle is refused.
        handle: unsafe { raw::tj3Init(raw::TJINIT_TJINIT_COMPRESS as libc::c_int) },
        jpeg: std::ptr::null_mut(),
    };
    if encoder.handle.is_null() {
        return Err(AppError::Other("turbojpeg init failed".into()));
    }
    let error = |context: &str| {
        // SAFETY: the handle is live; the string is NUL-terminated and copied.
        let message = unsafe { std::ffi::CStr::from_ptr(raw::tj3GetErrorStr(encoder.handle)) };
        AppError::Other(format!("{context}: {}", message.to_string_lossy()))
    };
    for &(param, value) in params {
        // SAFETY: the handle is live until `drop`.
        if unsafe { raw::tj3Set(encoder.handle, param as libc::c_int, value) } != 0 {
            return Err(error("turbojpeg setup failed"));
        }
    }
    let mut size = 0usize;
    let mut jpeg = std::ptr::null_mut();
    // SAFETY: `pixels` holds `height` rows of `width` pixels of `format`
    // (asserted above); TurboJPEG allocates the output, which `encoder` frees.
    let status = unsafe {
        tj3Compress8(
            encoder.handle,
            pixels.as_ptr(),
            width,
            0,
            height,
            format as libc::c_int,
            &mut jpeg,
            &mut size,
        )
    };
    let failed = (status != 0 || jpeg.is_null()).then(|| error("turbojpeg compress failed"));
    encoder.jpeg = jpeg;
    match failed {
        Some(error) => Err(error),
        // SAFETY: a successful compress wrote `size` bytes at `jpeg`.
        None => Ok(unsafe { std::slice::from_raw_parts(jpeg, size) }.to_vec()),
    }
}

fn is_icns(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("icns"))
        .unwrap_or(false)
}

fn is_avif(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("avif"))
}

/// First frame of an AVIF through the bundled decoder, oriented and with
/// 10/12-bit samples rescaled to the full 16-bit range. Release builds do not
/// enable image's dav1d-backed decoder, so `ImageReader` cannot open AVIF there.
fn decode_avif(path: &Path) -> Result<image::DynamicImage, AppError> {
    let bytes = fs::read(path)?;
    decode_avif_bytes(&bytes).map(|frame| frame.image)
}

/// An AVIF's first frame as the thumbnail and preview-rendition paths see it.
pub(crate) struct AvifFirstFrame {
    pub image: image::DynamicImage,
    /// Embedded ICC profile; empty when the file signals colour by CICP only.
    pub icc_profile: Vec<u8>,
}

pub(crate) fn decode_avif_bytes(bytes: &[u8]) -> Result<AvifFirstFrame, AppError> {
    let failure = |e: String| AppError::Other(format!("Failed to decode AVIF: {e}"));
    let frame = explorer_avif::decode_frame(bytes, 0).map_err(failure)?;
    let meta = frame.metadata;
    let icc_profile = frame.icc_profile;
    if meta.width == 0
        || meta.height == 0
        || meta.width > MAX_IMAGE_DIM
        || meta.height > MAX_IMAGE_DIM
    {
        return Err(failure(format!(
            "unsupported dimensions {}x{}",
            meta.width, meta.height
        )));
    }
    let invalid = || failure("decoded buffer does not match its dimensions".into());
    let image = match meta.depth {
        8 => image::RgbaImage::from_raw(meta.width, meta.height, frame.pixels)
            .map(image::DynamicImage::ImageRgba8)
            .ok_or_else(invalid),
        10 | 12 | 16 => {
            let maximum = (1u32 << meta.depth) - 1;
            let samples: Vec<u16> = frame
                .pixels
                .as_chunks::<2>()
                .0
                .iter()
                .map(|sample| {
                    let value = u32::from(u16::from_ne_bytes(*sample));
                    ((value * 65_535 + maximum / 2) / maximum) as u16
                })
                .collect();
            image::ImageBuffer::<image::Rgba<u16>, _>::from_raw(meta.width, meta.height, samples)
                .map(image::DynamicImage::ImageRgba16)
                .ok_or_else(invalid)
        }
        depth => Err(failure(format!("unsupported sample depth {depth}"))),
    }?;
    Ok(AvifFirstFrame { image, icc_profile })
}

/// rust-icns classifies combined monochrome+alpha images as masks, excluding
/// valid standalone representations from available_icons(). Pure alpha masks
/// remain excluded; each complete image type is returned only once.
pub(crate) fn complete_icns_icons(family: &icns::IconFamily) -> Vec<icns::IconType> {
    let mut kinds = Vec::new();
    for kind in family
        .elements
        .iter()
        .filter_map(|element| element.icon_type())
    {
        if kind.encoding() == icns::Encoding::MonoA && !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    kinds.extend(family.available_icons());
    if kinds.contains(&icns::IconType::MonoA_32x32) {
        kinds.retain(|kind| *kind != icns::IconType::Mono_32x32);
    }
    let mut unique = Vec::new();
    for kind in kinds {
        if !unique.contains(&kind) {
            unique.push(kind);
        }
    }
    unique
}

fn decode_icns(path: &Path) -> Result<image::DynamicImage, AppError> {
    let file = fs::File::open(path)?;
    let icon_family = icns::IconFamily::read(file)
        .map_err(|e| AppError::Other(format!("Failed to read icns: {}", e)))?;

    let best = complete_icns_icons(&icon_family)
        .iter()
        .max_by_key(|t| t.pixel_width())
        .copied()
        .ok_or_else(|| AppError::Other("No icons in icns file".into()))?;

    let icon_image = icon_family
        .get_icon_with_type(best)
        .map_err(|e| AppError::Other(format!("Failed to decode icns icon: {}", e)))?
        .convert_to(icns::PixelFormat::RGBA);

    let width = icon_image.width();
    let height = icon_image.height();
    let rgba_data = icon_image.data().to_vec();

    image::RgbaImage::from_raw(width, height, rgba_data)
        .map(image::DynamicImage::ImageRgba8)
        .ok_or_else(|| AppError::Other("Failed to create image from icns data".into()))
}

// ─── Decode gate (#593) ─────────────────────────────────────────────────────
// Image decoding is the scroll-jank driver: a burst of visible tiles decoding
// multi-MB sources in parallel on the Tokio blocking pool starves the webview
// processes of CPU and the compositor drops frames. The gate (a) bounds
// concurrent decodes to a fraction of the machine rather than the blocking
// pool's 512, and (b) drops the decoding thread's priority for the duration so
// the UI wins any remaining contention. Priority is save/restored because
// blocking-pool threads are reused for unrelated work (fs scans, git).

/// Pure permit-count computation, given the raw env var value (if any) and
/// the available-parallelism core count. Extracted so the parsing logic can
/// be unit-tested without mutating process-global environment state.
fn permits_from(env: Option<&str>, cores: usize) -> usize {
    // Env override for profiling experiments (#593): permits count, or 0 to
    // effectively disable the gate.
    if let Some(v) = env {
        if let Ok(n) = v.parse::<usize>() {
            return if n == 0 { usize::MAX } else { n };
        }
    }
    (cores / 4).clamp(2, 8)
}

fn decode_gate_permits() -> usize {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(8);
    permits_from(
        std::env::var("TAURI_EXPLORER_DECODE_PERMITS")
            .ok()
            .as_deref(),
        cores,
    )
}

struct DecodeGate {
    count: Mutex<usize>,
    cond: std::sync::Condvar,
}

static DECODE_GATE: OnceLock<DecodeGate> = OnceLock::new();

fn decode_gate() -> &'static DecodeGate {
    DECODE_GATE.get_or_init(|| DecodeGate {
        count: Mutex::new(0),
        cond: std::sync::Condvar::new(),
    })
}

/// RAII permit: released on drop so a panicking decode can't starve the gate.
struct GatePermit {
    gate: &'static DecodeGate,
}

impl Drop for GatePermit {
    fn drop(&mut self) {
        let mut count = self.gate.count.lock().unwrap_or_else(|p| p.into_inner());
        *count = count.saturating_sub(1);
        drop(count);
        self.gate.cond.notify_one();
    }
}

/// RAII priority restore: blocking-pool threads are reused for unrelated work,
/// so the lowered niceness must not survive a panicking decode either.
#[cfg(target_os = "linux")]
struct PriorityGuard {
    tid: libc::id_t,
    old: i32,
    lowered: bool,
}

#[cfg(target_os = "linux")]
impl PriorityGuard {
    fn lower() -> Self {
        // SAFETY: setpriority/getpriority/gettid have no memory-safety
        // preconditions; they act on the calling thread's own tid.
        let tid = unsafe { libc::syscall(libc::SYS_gettid) } as libc::id_t;
        let old = unsafe { libc::getpriority(libc::PRIO_PROCESS, tid) };
        let lowered = unsafe { libc::setpriority(libc::PRIO_PROCESS, tid, 10) } == 0;
        Self { tid, old, lowered }
    }
}

#[cfg(target_os = "linux")]
impl Drop for PriorityGuard {
    fn drop(&mut self) {
        if self.lowered {
            unsafe { libc::setpriority(libc::PRIO_PROCESS, self.tid, self.old) };
        }
    }
}

#[cfg(not(target_os = "linux"))]
struct PriorityGuard;

#[cfg(not(target_os = "linux"))]
impl PriorityGuard {
    fn lower() -> Self {
        Self
    }
}

/// Run `work` inside the decode gate. Returns the work's result plus how long
/// this call sat waiting for a permit — diagnostics report queue wait and
/// actual decode time separately (conflating them made every queued request in
/// a cold-scroll burst look like a slow decode).
fn with_decode_gate<T>(work: impl FnOnce() -> T) -> (T, std::time::Duration) {
    let gate = decode_gate();
    let max = decode_gate_permits();
    if max == usize::MAX {
        return (work(), std::time::Duration::ZERO);
    }
    let wait_started = std::time::Instant::now();
    let permit = {
        let mut count = gate.count.lock().unwrap_or_else(|p| p.into_inner());
        while *count >= max {
            count = gate.cond.wait(count).unwrap_or_else(|p| p.into_inner());
        }
        *count += 1;
        GatePermit { gate }
    };
    let waited = wait_started.elapsed();
    let result = {
        let _priority = PriorityGuard::lower();
        work()
    };
    drop(permit);
    (result, waited)
}

/// Decode under the gate, turned upright; also reports gate-queue wait for
/// diagnostics.
fn decode_image_timed(
    path: &Path,
    target_size: u32,
) -> (Result<image::DynamicImage, AppError>, std::time::Duration) {
    with_decode_gate(|| {
        let mut image = decode_image_ungated(path, target_size)?;
        image.apply_orientation(jpeg_orientation(path));
        Ok(image)
    })
}

/// How a JPEG's EXIF block says to turn it: a camera held upright stores its
/// photos on their side (#2467). Neither JPEG decoder above applies it.
fn jpeg_orientation(path: &Path) -> image::metadata::Orientation {
    let mut head = Vec::new();
    if is_jpeg(path) {
        if let Ok(file) = fs::File::open(path) {
            // A failed read leaves a head that tells nothing.
            let _ = file.take(crate::exif::HEAD).read_to_end(&mut head);
        }
    }
    crate::exif::orientation(&head)
}

fn decode_image_ungated(path: &Path, target_size: u32) -> Result<image::DynamicImage, AppError> {
    check_image_file_size(path)?;
    if is_jpeg(path) {
        match decode_jpeg_scaled(path, target_size) {
            Ok(img) => return Ok(img),
            Err(e) => log::warn!(
                "turbojpeg fast path failed for {:?}, falling back: {}",
                path,
                e
            ),
        }
    }
    if is_icns(path) {
        return decode_icns(path);
    }
    if is_avif(path) {
        return decode_avif(path);
    }
    let mut reader = ImageReader::open(path)?.with_guessed_format()?;
    if reader.format() == Some(image::ImageFormat::Png) {
        check_png_palette(path)?;
    }
    reader.limits(decode_limits());
    reader
        .decode()
        .map_err(|e| AppError::Other(format!("Failed to decode image: {}", e)))
}

/// Reads a PNG's chunks up to its image data (no pixels) and refuses a
/// palette png 0.18 would panic expanding (`png_rows::palette_ok`, #2142).
fn check_png_palette(path: &Path) -> Result<(), AppError> {
    let source = std::io::BufReader::new(fs::File::open(path)?);
    let reader = png::Decoder::new_with_limits(source, png_rows::png_limits(&decode_limits()))
        .read_info()
        .map_err(|e| AppError::Other(format!("Failed to decode image: {}", e)))?;
    match png_rows::palette_ok(reader.info()) {
        true => Ok(()),
        false => Err(AppError::Other(
            "Failed to decode image: palette is not whole RGB entries".into(),
        )),
    }
}

/// Validate path for thumbnail generation (exists + supported format)
fn validate_thumbnail_path(path: &Path, path_str: &str) -> Result<(), AppError> {
    if !path.exists() {
        return Err(AppError::NotFound(path_str.to_string()));
    }
    if !is_supported_image(path) {
        return Err(AppError::InvalidPath(format!(
            "Unsupported image format: {}",
            path_str
        )));
    }
    Ok(())
}

// ─── Sync implementations ───────────────────────────────────────────────────

fn get_thumbnail_data_sync(
    path: String,
    size: Option<u32>,
    quality: Option<u8>,
) -> Result<String, AppError> {
    let source_path = crate::wire_path::decode(&path)?.into_owned();
    let size = size.unwrap_or(THUMBNAIL_SIZE);
    let quality = quality.unwrap_or(80);
    validate_thumbnail_path(&source_path, &path)?;

    let cache_key = generate_cache_key(&source_path, size)
        .ok_or_else(|| AppError::Other(format!("Failed to generate cache key for: {}", path)))?;

    let started = std::time::Instant::now();

    // Check in-memory LRU first (fastest)
    if let Some(uri) = lru_get(&cache_key) {
        diag::record(
            "full",
            diag::Source::MemoryHit,
            started.elapsed(),
            None,
            std::time::Duration::ZERO,
            &source_path,
            size,
        );
        return Ok(uri);
    }

    with_inflight_lock(&cache_key.clone(), || {
        // Re-check caches: another request may have generated while we waited
        if let Some(uri) = lru_get(&cache_key) {
            diag::record(
                "full",
                diag::Source::MemoryHit,
                started.elapsed(),
                None,
                std::time::Duration::ZERO,
                &source_path,
                size,
            );
            return Ok(uri);
        }
        if let Some(cached_path) = get_cached_thumbnail(&cache_key) {
            let data = fs::read(&cached_path)?;
            let uri = to_data_uri(&data);
            lru_put(cache_key.clone(), uri.clone());
            diag::record(
                "full",
                diag::Source::DiskHit,
                started.elapsed(),
                None,
                std::time::Duration::ZERO,
                &source_path,
                size,
            );
            return Ok(uri);
        }

        let decode_started = std::time::Instant::now();
        let (img, gate_wait) = decode_image_timed(&source_path, size);
        let img = img?;
        let decode_elapsed = decode_started.elapsed();
        let thumbnail = img.thumbnail(size, size).to_rgb8();

        let data = encode_jpeg(&thumbnail, quality)?;
        save_to_cache(&cache_key, &data);

        let uri = to_data_uri(&data);
        lru_put(cache_key.clone(), uri.clone());
        diag::record(
            "full",
            diag::Source::Decoded,
            started.elapsed(),
            Some(decode_elapsed),
            gate_wait,
            &source_path,
            size,
        );
        Ok(uri)
    })
}

fn get_micro_thumbnail_sync(
    path: String,
    prewarm_size: Option<u32>,
    prewarm_quality: Option<u8>,
) -> Result<String, AppError> {
    let source_path = crate::wire_path::decode(&path)?.into_owned();
    let full_size = prewarm_size.unwrap_or(THUMBNAIL_SIZE);
    let full_quality = prewarm_quality.unwrap_or(80);
    validate_thumbnail_path(&source_path, &path)?;

    let micro_cache_key = generate_cache_key(&source_path, MICRO_SIZE)
        .map(|k| format!("{}_micro", k))
        .ok_or_else(|| AppError::Other(format!("Failed to generate cache key for: {}", path)))?;

    let started = std::time::Instant::now();

    // Check in-memory LRU first
    if let Some(uri) = lru_get(&micro_cache_key) {
        diag::record(
            "micro",
            diag::Source::MemoryHit,
            started.elapsed(),
            None,
            std::time::Duration::ZERO,
            &source_path,
            MICRO_SIZE,
        );
        return Ok(uri);
    }

    with_inflight_lock(&micro_cache_key.clone(), || {
        // Re-check caches: another request may have generated while we waited
        if let Some(uri) = lru_get(&micro_cache_key) {
            diag::record(
                "micro",
                diag::Source::MemoryHit,
                started.elapsed(),
                None,
                std::time::Duration::ZERO,
                &source_path,
                MICRO_SIZE,
            );
            return Ok(uri);
        }
        if let Some(cached_path) = get_cached_thumbnail(&micro_cache_key) {
            let data = fs::read(&cached_path)?;
            let uri = to_data_uri(&data);
            lru_put(micro_cache_key.clone(), uri.clone());
            diag::record(
                "micro",
                diag::Source::DiskHit,
                started.elapsed(),
                None,
                std::time::Duration::ZERO,
                &source_path,
                MICRO_SIZE,
            );
            return Ok(uri);
        }

        let decode_started = std::time::Instant::now();
        let (img, gate_wait) = decode_image_timed(&source_path, full_size);
        let img = img?;
        let decode_elapsed = decode_started.elapsed();

        // Generate micro thumbnail (Nearest = fastest resize algorithm)
        let micro = img
            .resize(MICRO_SIZE, MICRO_SIZE, image::imageops::FilterType::Nearest)
            .to_rgb8();
        let micro_data = encode_jpeg(&micro, 50)?;
        save_to_cache(&micro_cache_key, &micro_data);

        // Pre-warm full thumbnail cache if not already present.
        // Since the image is already decoded in memory, this is nearly free.
        let full_cache_key = generate_cache_key(&source_path, full_size);
        if let Some(ref key) = full_cache_key {
            if get_cached_thumbnail(key).is_none() {
                let full = img.thumbnail(full_size, full_size).to_rgb8();
                if let Ok(full_data) = encode_jpeg(&full, full_quality) {
                    save_to_cache(key, &full_data);
                    lru_put(key.clone(), to_data_uri(&full_data));
                }
            }
        }

        let uri = to_data_uri(&micro_data);
        lru_put(micro_cache_key.clone(), uri.clone());
        diag::record(
            "micro",
            diag::Source::Decoded,
            started.elapsed(),
            Some(decode_elapsed),
            gate_wait,
            &source_path,
            MICRO_SIZE,
        );
        Ok(uri)
    })
}

// ─── Video frame thumbnails (ffmpeg) ────────────────────────────────────────

/// Return true if `cmd` runs `-version` successfully (i.e. it's a real ffmpeg).
fn ffmpeg_runs(cmd: &Path) -> bool {
    use crate::process_ext::NoConsole;
    use std::process::Command;
    Command::new(cmd)
        .arg("-version")
        .no_console()
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Common absolute install locations to try when `ffmpeg` isn't on PATH — most
/// relevant on Windows, where ffmpeg is usually unzipped into a folder rather
/// than added to PATH (winget/scoop/choco/manual), and macOS Homebrew.
fn ffmpeg_fallback_candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    let env = |k: &str| std::env::var(k).ok();
    #[cfg(target_os = "windows")]
    {
        for base in [env("LOCALAPPDATA"), env("ProgramFiles"), env("USERPROFILE")]
            .into_iter()
            .flatten()
        {
            v.push(PathBuf::from(&base).join(r"Microsoft\WinGet\Links\ffmpeg.exe"));
            v.push(PathBuf::from(&base).join(r"ffmpeg\bin\ffmpeg.exe"));
            v.push(PathBuf::from(&base).join(r"scoop\shims\ffmpeg.exe"));
        }
        v.push(PathBuf::from(r"C:\ffmpeg\bin\ffmpeg.exe"));
        v.push(PathBuf::from(r"C:\ProgramData\chocolatey\bin\ffmpeg.exe"));

        // winget installs into versioned package subdirs (e.g.
        // %LOCALAPPDATA%\Microsoft\WinGet\Packages\Gyan.FFmpeg_…\ffmpeg-7.x-full_build\bin\ffmpeg.exe),
        // so glob: for each package dir whose name contains "ffmpeg", look for
        // <pkg>/<any>/bin/ffmpeg.exe.
        if let Some(local) = env("LOCALAPPDATA") {
            let packages = PathBuf::from(local).join(r"Microsoft\WinGet\Packages");
            if let Ok(pkg_dirs) = std::fs::read_dir(&packages) {
                for pkg in pkg_dirs.flatten() {
                    if !crate::wire_path::encode(&pkg.file_name())
                        .to_lowercase()
                        .contains("ffmpeg")
                    {
                        continue;
                    }
                    if let Ok(inner) = std::fs::read_dir(pkg.path()) {
                        for sub in inner.flatten() {
                            v.push(sub.path().join(r"bin\ffmpeg.exe"));
                        }
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = env; // unused on non-windows
        for p in [
            "/opt/homebrew/bin/ffmpeg",
            "/usr/local/bin/ffmpeg",
            "/usr/bin/ffmpeg",
        ] {
            v.push(PathBuf::from(p));
        }
    }
    v
}

/// User-configured explicit ffmpeg path (from settings). Takes priority over
/// auto-detection. Empty/unset = auto-detect only.
fn ffmpeg_override() -> &'static Mutex<Option<String>> {
    static OVERRIDE: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    OVERRIDE.get_or_init(|| Mutex::new(None))
}

/// Cached resolution: `None` = not yet computed, `Some(opt)` = computed.
/// Invalidated by `set_ffmpeg_path` so a newly-configured path takes effect.
fn ffmpeg_resolved() -> &'static Mutex<Option<Option<PathBuf>>> {
    static RESOLVED: OnceLock<Mutex<Option<Option<PathBuf>>>> = OnceLock::new();
    RESOLVED.get_or_init(|| Mutex::new(None))
}

/// Set (or clear) the explicit ffmpeg path and invalidate the cached lookup so
/// the next thumbnail request re-resolves. Called from the frontend when the
/// "FFmpeg path" setting changes.
fn set_ffmpeg_path_impl(path: Option<String>) {
    *ffmpeg_override().lock().unwrap_or_else(|e| e.into_inner()) =
        path.filter(|p| !p.trim().is_empty());
    *ffmpeg_resolved().lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn resolve_ffmpeg_path() -> Option<PathBuf> {
    // 1. Explicit user-configured path wins.
    if let Some(p) = ffmpeg_override()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        let pb = PathBuf::from(&p);
        if ffmpeg_runs(&pb) {
            log::info!(
                "[thumbnails] using configured ffmpeg path: {}",
                pb.display()
            );
            return Some(pb);
        }
        log::warn!("[thumbnails] configured ffmpeg path does not run: {}", p);
    }
    // 2. PATH.
    if ffmpeg_runs(Path::new("ffmpeg")) {
        log::info!("[thumbnails] ffmpeg found on PATH");
        return Some(PathBuf::from("ffmpeg"));
    }
    // 3. Common install locations.
    let candidates = ffmpeg_fallback_candidates();
    for c in &candidates {
        if c.exists() && ffmpeg_runs(c) {
            log::info!("[thumbnails] ffmpeg found at {}", c.display());
            return Some(c.clone());
        }
    }
    log::warn!(
        "[thumbnails] ffmpeg NOT found on PATH or in {} fallback locations — set an explicit FFmpeg path in Settings, or add ffmpeg to PATH and restart. Video/audio thumbnails are unavailable.",
        candidates.len()
    );
    None
}

/// Locate a working `ffmpeg` binary (configured path → PATH → install locations).
/// Result is cached until `set_ffmpeg_path` invalidates it.
pub fn ffmpeg_path() -> Option<PathBuf> {
    let cell = ffmpeg_resolved();
    let mut guard = cell.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ref resolved) = *guard {
        return resolved.clone();
    }
    let resolved = resolve_ffmpeg_path();
    *guard = Some(resolved.clone());
    resolved
}

/// Extract a thumbnail JPEG of `size`x`size` (aspect-preserved, fit inside the
/// box) from a media file via ffmpeg. For video this grabs a frame ~1s in; for
/// audio (`is_audio`) it extracts the embedded cover art (attached picture) and
/// does not seek. Returns the JPEG bytes; errors if ffmpeg is missing or the
/// file has no usable image (e.g. an audio file with no album art).
fn extract_media_thumbnail(source: &Path, size: u32, is_audio: bool) -> Result<Vec<u8>, AppError> {
    use crate::process_ext::NoConsole;
    use std::process::Command;

    let ffmpeg = ffmpeg_path().ok_or_else(|| {
        AppError::Other("ffmpeg not found on PATH; cannot generate media thumbnail".into())
    })?;

    let vf =
        format!("scale='min({size},iw)':'min({size},ih)':force_original_aspect_ratio=decrease");

    let mut cmd = Command::new(ffmpeg);
    if is_audio {
        // Cover art is an attached-picture video stream; select it explicitly,
        // drop audio, take one frame. No -ss (it's a static image).
        cmd.arg("-i")
            .arg(source)
            .args(["-an", "-map", "0:v:0", "-frames:v", "1"]);
    } else {
        // Seek 1s in to skip black intro frames, then grab one frame.
        cmd.args(["-ss", "1", "-i"])
            .arg(source)
            .args(["-frames:v", "1"]);
    }
    // Capture stderr so failures are diagnosable in the logs (ffmpeg is chatty,
    // but the last line usually says exactly why it failed).
    let output = cmd
        .args(["-vf", &vf, "-f", "image2", "-vcodec", "mjpeg", "-"])
        .no_console()
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| {
            log::warn!(
                "[thumbnails] failed to spawn ffmpeg for {}: {}",
                source.display(),
                e
            );
            AppError::Other(format!("Failed to run ffmpeg: {}", e))
        })?;

    if !output.status.success() || output.stdout.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let reason = stderr.lines().last().unwrap_or("").trim();
        log::warn!(
            "[thumbnails] ffmpeg {} extraction failed for {} (exit {:?}, {} stdout bytes): {}",
            if is_audio { "cover-art" } else { "frame" },
            source.display(),
            output.status.code(),
            output.stdout.len(),
            reason
        );
        return Err(AppError::Other(format!(
            "ffmpeg failed to extract {} thumbnail from {}: {}",
            if is_audio { "cover-art" } else { "frame" },
            source.display(),
            reason
        )));
    }

    log::info!(
        "[thumbnails] ffmpeg extracted {} bytes from {}",
        output.stdout.len(),
        source.display()
    );
    Ok(output.stdout)
}

fn get_video_thumbnail_data_sync(
    path: String,
    size: Option<u32>,
    quality: Option<u8>,
) -> Result<String, AppError> {
    let source_path = crate::wire_path::decode(&path)?.into_owned();
    let size = size.unwrap_or(THUMBNAIL_SIZE);
    let quality = quality.unwrap_or(80);

    log::info!("[thumbnails] media thumbnail requested: {}", path);

    if !source_path.exists() {
        log::warn!("[thumbnails] media path does not exist: {}", path);
        return Err(AppError::NotFound(path.clone()));
    }
    let is_audio = is_supported_audio(&source_path);
    if !is_supported_video(&source_path) && !is_audio {
        log::warn!(
            "[thumbnails] unsupported media format (not video/audio): {}",
            path
        );
        return Err(AppError::InvalidPath(format!(
            "Unsupported media format: {}",
            path
        )));
    }

    // Distinct cache namespace so video keys never collide with image keys.
    let cache_key = generate_cache_key(&source_path, size)
        .map(|k| format!("{}_video", k))
        .ok_or_else(|| AppError::Other(format!("Failed to generate cache key for: {}", path)))?;

    if let Some(uri) = lru_get(&cache_key) {
        return Ok(uri);
    }

    with_inflight_lock(&cache_key.clone(), || {
        if let Some(uri) = lru_get(&cache_key) {
            return Ok(uri);
        }
        if let Some(cached_path) = get_cached_thumbnail(&cache_key) {
            let data = fs::read(&cached_path)?;
            let uri = to_data_uri(&data);
            lru_put(cache_key.clone(), uri.clone());
            return Ok(uri);
        }

        // ffmpeg already scales the frame; re-encode through the image crate so
        // the output is a clean square-fit JPEG at the requested quality.
        let frame = extract_media_thumbnail(&source_path, size, is_audio)?;
        let mut reader = ImageReader::new(Cursor::new(frame)).with_guessed_format()?;
        reader.limits(decode_limits());
        let img = reader.decode().map_err(|e| {
            log::warn!(
                "[thumbnails] failed to decode ffmpeg output for {}: {}",
                source_path.display(),
                e
            );
            AppError::Other(format!("Failed to decode video frame: {}", e))
        })?;
        let thumbnail = img.thumbnail(size, size).to_rgb8();

        let data = encode_jpeg(&thumbnail, quality)?;
        save_to_cache(&cache_key, &data);

        log::info!(
            "[thumbnails] generated media thumbnail for {} ({} bytes)",
            source_path.display(),
            data.len()
        );
        let uri = to_data_uri(&data);
        lru_put(cache_key.clone(), uri.clone());
        Ok(uri)
    })
}

// ─── Folder previews (issue #146) ───────────────────────────────────────────
//
// A folder preview names up to FOLDER_PREVIEW_MAX_IMAGES representative images
// directly inside a folder (non-recursive) so the frontend can composite them
// into the folder tile at large/XL sizes. It deliberately returns *paths*, not
// pixels — the per-image thumbnail pipeline above supplies the bitmaps, so
// previews share its cache and invalidation. Selection rules mirror
// src/lib/domain/folder-preview.ts (the canonical, unit-tested spec).

pub const FOLDER_PREVIEW_MAX_IMAGES: usize = 3;
/// Bound on directory entries examined so huge folders can't stall the scan.
const FOLDER_PREVIEW_SCAN_CAP: usize = 4096;

#[derive(Debug, Clone, serde::Serialize)]
pub struct FolderPreview {
    pub folder_path: String,
    pub image_paths: Vec<String>,
    /// How many images the folder has; `None` when it has more entries than
    /// are examined.
    pub image_count: Option<usize>,
    /// The folder's only subfolder, when that is where its images were looked
    /// for: it has none of its own (#2631).
    pub subfolder: Option<String>,
    /// Changes whenever the mtime of the folder (or of `subfolder`) or the
    /// chosen image set (paths + their mtimes) changes; equal fingerprints
    /// mean an identical rendered preview.
    pub fingerprint: String,
}

fn is_hidden_preview_name(name: &str) -> bool {
    name.starts_with('.') || name.starts_with("~$")
}

fn hash_mtime(hasher: &mut Sha256, path: &Path) {
    if let Ok(d) = fs::metadata(path)
        .and_then(|md| md.modified())
        .map(|m| m.duration_since(std::time::UNIX_EPOCH).unwrap_or_default())
    {
        hasher.update(d.as_secs().to_le_bytes());
        hasher.update(d.subsec_nanos().to_le_bytes());
    }
}

/// What a folder holds for a preview of it.
#[derive(Default)]
struct PreviewScan {
    /// In byte order, which matches the frontend spec's `Array#sort`.
    images: Vec<PathBuf>,
    /// How many `images` there are, unless not every entry was examined.
    count: Option<usize>,
    /// Its visible subfolder, if it has just one.
    only_subfolder: Option<PathBuf>,
}

fn scan_preview_folder(dir: &Path) -> std::io::Result<PreviewScan> {
    let mut entries = fs::read_dir(dir)?.flatten();
    let visible = (entries.by_ref())
        .take(FOLDER_PREVIEW_SCAN_CAP)
        .filter(|e| {
            let name = e.file_name();
            name.to_str().is_none_or(|n| !is_hidden_preview_name(n))
        });
    let (mut images, mut subfolders) = (Vec::new(), Vec::new());
    for entry in visible {
        let path = entry.path();
        // A link's own type names neither.
        let is = |want: fn(&fs::FileType) -> bool, follow: fn(&Path) -> bool| {
            (entry.file_type()).is_ok_and(|t| want(&t) || t.is_symlink() && follow(&path))
        };
        if is(fs::FileType::is_dir, Path::is_dir) {
            subfolders.push(path);
        } else if is_supported_image(&path)
            && path.file_name().is_some_and(|n| n.to_str().is_some())
            && is(fs::FileType::is_file, Path::is_file)
        {
            images.push(path);
        }
    }
    images.sort();
    let all = entries.next().is_none();
    Ok(PreviewScan {
        count: all.then_some(images.len()),
        images,
        only_subfolder: (all && subfolders.len() == 1).then(|| subfolders.remove(0)),
    })
}

fn get_folder_preview_sync(path: String) -> Result<FolderPreview, AppError> {
    let dir = crate::wire_path::decode(&path)?.into_owned();
    if !dir.is_dir() {
        return Err(AppError::InvalidPath(format!("Not a directory: {}", path)));
    }

    let mut scan = scan_preview_folder(&dir).map_err(AppError::Io)?;
    // A folder that only wraps another shows that one's images. It is not
    // looked past, so links that lead back here cannot make this run on.
    let subfolder = scan
        .only_subfolder
        .take()
        .filter(|_| scan.images.is_empty());
    if let Some(inner) = subfolder.as_deref().map(scan_preview_folder) {
        scan = inner.unwrap_or_default();
    }
    let PreviewScan {
        mut images, count, ..
    } = scan;
    images.truncate(FOLDER_PREVIEW_MAX_IMAGES);

    let mut hasher = Sha256::new();
    for read in std::iter::once(&dir).chain(&subfolder) {
        hasher.update(crate::wire_path::encode_path(read).as_bytes());
        hash_mtime(&mut hasher, read);
    }
    for img in &images {
        hasher.update(crate::wire_path::encode_path(img).as_bytes());
        hash_mtime(&mut hasher, img);
    }

    Ok(FolderPreview {
        folder_path: path,
        image_paths: images
            .into_iter()
            .map(|p| crate::wire_path::encode_path(&p).into_owned())
            .collect(),
        image_count: count,
        subfolder: subfolder.map(|p| crate::wire_path::encode_path(&p).into_owned()),
        fingerprint: hex::encode(&hasher.finalize()[..8]),
    })
}

// ─── Async service API (the app's Tauri commands wrap these) ───────────────────────────────────────────────────

/// Get thumbnail as base64-encoded data URI.
/// More efficient for small thumbnails as it avoids file I/O.
pub async fn get_thumbnail_data(
    path: String,
    size: Option<u32>,
    quality: Option<u8>,
) -> Result<String, AppError> {
    tokio::task::spawn_blocking(move || get_thumbnail_data_sync(path, size, quality)).await?
}

/// Get a tiny 16x16 micro thumbnail for progressive loading.
/// Also pre-warms the full thumbnail cache as a side effect.
pub async fn get_micro_thumbnail(
    path: String,
    prewarm_size: Option<u32>,
    prewarm_quality: Option<u8>,
) -> Result<String, AppError> {
    tokio::task::spawn_blocking(move || {
        get_micro_thumbnail_sync(path, prewarm_size, prewarm_quality)
    })
    .await?
}

/// Get a video thumbnail (extracted frame) as a base64 data URI.
/// Requires ffmpeg on PATH; returns an error otherwise so the UI can fall back
/// to the file-type icon.
pub async fn get_video_thumbnail_data(
    path: String,
    size: Option<u32>,
    quality: Option<u8>,
) -> Result<String, AppError> {
    tokio::task::spawn_blocking(move || get_video_thumbnail_data_sync(path, size, quality)).await?
}

/// Configure an explicit ffmpeg binary path (from Settings). Pass an empty
/// string to clear it and fall back to auto-detection.
pub async fn set_ffmpeg_path(path: String) {
    set_ffmpeg_path_impl(if path.trim().is_empty() {
        None
    } else {
        Some(path)
    });
}

/// Pick up to FOLDER_PREVIEW_MAX_IMAGES representative images for a folder
/// tile, plus a change fingerprint. Empty `image_paths` (not an error) means
/// the folder has no eligible images and the UI shows the plain folder icon.
pub async fn get_folder_preview(path: String) -> Result<FolderPreview, AppError> {
    tokio::task::spawn_blocking(move || get_folder_preview_sync(path)).await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use tempfile::tempdir;

    fn touch(dir: &Path, name: &str) {
        File::create(dir.join(name)).unwrap();
    }

    #[test]
    fn cropped_legacy_icns_remains_previewable_with_original_mask_and_palette_colors() {
        for palette in [false, true] {
            let mut family = icns::IconFamily::new();
            let bare =
                icns::Image::from_data(icns::PixelFormat::Gray, 32, 32, vec![255; 1024]).unwrap();
            family
                .add_icon_with_type(&bare, icns::IconType::Mono_32x32)
                .unwrap();
            let mut image = icns::Image::new(icns::PixelFormat::RGBA, 32, 32);
            for (index, pixel) in image
                .data_mut()
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                pixel.copy_from_slice(&[0, 0, 0, if index == 8 * 32 + 8 { 0 } else { 255 }]);
            }
            family
                .add_icon_with_type(&image, icns::IconType::MonoA_32x32)
                .unwrap();
            if palette {
                let mut colored = image.clone();
                for pixel in colored.data_mut().as_chunks_mut::<4>().0 {
                    pixel[..3].fill(255);
                }
                // Keep the independently black original MonoA pixels instead
                // of replacing them with a regenerated white palette mask.
                for kind in [
                    icns::IconType::Palette4_32x32,
                    icns::IconType::Palette8_32x32,
                ] {
                    family
                        .elements
                        .push(icns::IconElement::encode_image_with_type(&colored, kind).unwrap());
                }
            }
            let dir = tempdir().unwrap();
            let source = dir.path().join("source.icns");
            let mut bytes = Vec::new();
            family.write(&mut bytes).unwrap();
            fs::write(&source, &bytes).unwrap();
            let before = decode_icns(&source).unwrap().to_rgba8();
            assert_eq!(before.get_pixel(8, 8).0[3], 0);
            if palette {
                assert_eq!(before.get_pixel(9, 8).0, [255, 255, 255, 255]);
            }
            let result = crate::image_crop::encode(
                &bytes,
                crate::image_crop::CropRect {
                    left: 8,
                    top: 8,
                    right: 24,
                    bottom: 24,
                },
            )
            .unwrap();
            let output = dir.path().join("crop.icns");
            fs::write(&output, &result).unwrap();
            let after = decode_icns(&output).unwrap().to_rgba8();
            assert_eq!(after.dimensions(), (32, 32));
            assert_eq!(after.get_pixel(0, 0).0[3], 0);
            for y in 8..24 {
                for x in 8..24 {
                    assert_eq!(after.get_pixel(x, y), before.get_pixel(x, y));
                }
            }
            let result = icns::IconFamily::read(result.as_slice()).unwrap();
            for kind in complete_icns_icons(&result) {
                let decoded = result
                    .get_icon_with_type(kind)
                    .unwrap()
                    .convert_to(icns::PixelFormat::RGBA);
                let index = ((8 * 32 + 8) * 4) as usize;
                assert_eq!(decoded.data()[index + 3], 0);
                let expected = if kind.encoding() == icns::Encoding::MonoA {
                    [0, 0, 0, 255]
                } else {
                    [255, 255, 255, 255]
                };
                assert_eq!(&decoded.data()[index + 4..index + 8], &expected);
            }
        }
    }

    #[test]
    fn permits_from_env_override_disables_gate_on_zero() {
        assert_eq!(permits_from(Some("0"), 16), usize::MAX);
    }

    #[test]
    fn permits_from_env_override_uses_given_value() {
        assert_eq!(permits_from(Some("5"), 16), 5);
    }

    #[test]
    fn permits_from_ignores_unparseable_env_and_falls_back_to_cores() {
        assert_eq!(permits_from(Some("not-a-number"), 16), 4);
    }

    #[test]
    fn permits_from_clamps_low_core_counts_to_minimum() {
        assert_eq!(permits_from(None, 1), 2);
        assert_eq!(permits_from(None, 4), 2);
    }

    #[test]
    fn permits_from_clamps_high_core_counts_to_maximum() {
        assert_eq!(permits_from(None, 64), 8);
    }

    #[test]
    fn permits_from_divides_cores_by_four_in_normal_range() {
        assert_eq!(permits_from(None, 16), 4);
        assert_eq!(permits_from(None, 24), 6);
    }

    #[test]
    fn with_decode_gate_never_exceeds_configured_permits() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        // Exercise the gate directly at a small, fixed permit count rather
        // than relying on decode_gate_permits()/env state, so the test is
        // deterministic across machines and doesn't race other tests that
        // touch TAURI_EXPLORER_DECODE_PERMITS. The gate itself is process-
        // global (OnceLock), so we drive its locking logic through
        // with_decode_gate but assert against a fixed max by spawning
        // 4x the real decode_gate_permits() and trusting the invariant
        // holds for whatever the machine resolves to.
        let permits = decode_gate_permits();
        assert!(permits >= 1, "sanity: permits should be positive");

        let current = Arc::new(AtomicUsize::new(0));
        let max_seen = Arc::new(AtomicUsize::new(0));

        let handles: Vec<_> = (0..permits * 4)
            .map(|_| {
                let current = Arc::clone(&current);
                let max_seen = Arc::clone(&max_seen);
                std::thread::spawn(move || {
                    with_decode_gate(|| {
                        let now = current.fetch_add(1, Ordering::SeqCst) + 1;
                        max_seen.fetch_max(now, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(20));
                        current.fetch_sub(1, Ordering::SeqCst);
                    });
                })
            })
            .collect();

        for h in handles {
            h.join().unwrap();
        }

        if permits == usize::MAX {
            // Gate disabled (e.g. TAURI_EXPLORER_DECODE_PERMITS=0 set in the
            // test environment) — no concurrency bound to assert.
            return;
        }
        let observed = max_seen.load(Ordering::SeqCst);
        assert!(
            observed <= permits,
            "observed concurrency {observed} exceeded configured permits {permits}"
        );
    }

    #[test]
    fn oversized_image_file_rejected_before_decode() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("huge.png");
        // Sparse file: reports a huge length without touching the disk.
        let file = File::create(&path).unwrap();
        file.set_len(MAX_IMAGE_FILE_BYTES + 1).unwrap();
        drop(file);

        assert!(check_image_file_size(&path).is_err());
        assert!(decode_image_timed(&path, 128).0.is_err());
    }

    #[test]
    fn normal_image_file_passes_size_gate() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("small.png");
        std::fs::write(&path, b"not really a png").unwrap();
        assert!(check_image_file_size(&path).is_ok());
    }

    #[test]
    fn decode_limits_reject_huge_claimed_dimensions() {
        // A PNG whose IHDR claims 65500x65500 must fail fast instead of
        // allocating a multi-GB buffer. Build the header by hand (signature +
        // IHDR chunk with a valid CRC) — no pixel data is needed because the
        // dimension check happens before decoding scanlines.
        fn crc32(data: &[u8]) -> u32 {
            let mut table = [0u32; 256];
            for (i, entry) in table.iter_mut().enumerate() {
                let mut c = i as u32;
                for _ in 0..8 {
                    c = if c & 1 != 0 {
                        0xEDB88320 ^ (c >> 1)
                    } else {
                        c >> 1
                    };
                }
                *entry = c;
            }
            !data.iter().fold(0xFFFF_FFFFu32, |c, &b| {
                table[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8)
            })
        }

        let dim: u32 = 65_500;
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(b"IHDR");
        ihdr.extend_from_slice(&dim.to_be_bytes());
        ihdr.extend_from_slice(&dim.to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
        let mut png = Vec::new();
        png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(&ihdr);
        png.extend_from_slice(&crc32(&ihdr).to_be_bytes());

        let dir = tempdir().unwrap();
        let path = dir.path().join("bomb.png");
        std::fs::write(&path, &png).unwrap();

        let err = decode_image_timed(&path, 128).0;
        assert!(err.is_err(), "decode of 65500x65500 header must fail");
    }

    #[test]
    fn folder_preview_selects_sorted_capped_images() {
        let dir = tempdir().unwrap();
        for name in [
            "zebra.png",
            "beta.jpg",
            "alpha.webp",
            "delta.gif",
            "notes.txt",
        ] {
            touch(dir.path(), name);
        }

        let preview = get_folder_preview_sync(dir.path().to_string_lossy().to_string()).unwrap();
        let names: Vec<_> = preview
            .image_paths
            .iter()
            .map(|p| {
                Path::new(p)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .to_string()
            })
            .collect();
        // Byte-sorted, capped at FOLDER_PREVIEW_MAX_IMAGES, non-images excluded.
        assert_eq!(names, vec!["alpha.webp", "beta.jpg", "delta.gif"]);
        assert_eq!(preview.image_count, Some(4), "those not named too");
    }

    #[test]
    fn a_folder_past_the_scan_cap_has_no_image_count() {
        let dir = tempdir().unwrap();
        let count = || {
            let path = dir.path().to_string_lossy().to_string();
            get_folder_preview_sync(path).unwrap().image_count
        };
        for i in 0..FOLDER_PREVIEW_SCAN_CAP {
            touch(dir.path(), &format!("{i}.png"));
        }
        assert_eq!(count(), Some(FOLDER_PREVIEW_SCAN_CAP));
        touch(dir.path(), "one more.txt");
        assert_eq!(count(), None);
    }

    #[test]
    fn folder_preview_skips_hidden_and_temp_files() {
        let dir = tempdir().unwrap();
        for name in [".hidden.png", "~$office.jpg", "visible.png"] {
            touch(dir.path(), name);
        }

        let preview = get_folder_preview_sync(dir.path().to_string_lossy().to_string()).unwrap();
        assert_eq!(preview.image_paths.len(), 1);
        assert!(preview.image_paths[0].ends_with("visible.png"));
    }

    #[test]
    fn folder_preview_empty_for_imageless_folder_but_errors_for_files() {
        let dir = tempdir().unwrap();
        touch(dir.path(), "notes.txt");

        let preview = get_folder_preview_sync(dir.path().to_string_lossy().to_string()).unwrap();
        assert!(preview.image_paths.is_empty());
        assert!(!preview.fingerprint.is_empty());

        // A file path (not a directory) is a caller error, not an empty preview.
        let file_path = dir.path().join("notes.txt");
        assert!(get_folder_preview_sync(file_path.to_string_lossy().to_string()).is_err());
    }

    #[test]
    fn folder_preview_fingerprint_changes_when_image_set_changes() {
        let dir = tempdir().unwrap();
        touch(dir.path(), "a.png");
        let before = get_folder_preview_sync(dir.path().to_string_lossy().to_string()).unwrap();

        touch(dir.path(), "b.png");
        let after = get_folder_preview_sync(dir.path().to_string_lossy().to_string()).unwrap();

        assert_ne!(before.fingerprint, after.fingerprint);
        assert_eq!(after.image_paths.len(), 2);

        // Unchanged folder ⇒ stable fingerprint (the short-circuit contract).
        let again = get_folder_preview_sync(dir.path().to_string_lossy().to_string()).unwrap();
        assert_eq!(after.fingerprint, again.fingerprint);
    }

    /// #2631: a folder that only wraps another shows that one's images, and
    /// its preview changes with them.
    #[test]
    fn a_folder_without_images_previews_its_only_subfolder() {
        let dir = tempdir().unwrap();
        let read = || get_folder_preview_sync(dir.path().to_string_lossy().to_string()).unwrap();
        let inner = dir.path().join("dawn");
        fs::create_dir(&inner).unwrap();
        fs::create_dir(dir.path().join(".cache")).unwrap();
        touch(dir.path(), "notes.txt");
        let empty = read();
        assert!(empty.image_paths.is_empty());
        assert_eq!(empty.subfolder.as_deref(), inner.to_str(), "looked in");

        for name in ["b.png", "a.png"] {
            touch(&inner, name);
        }
        let found = read();
        let expected = ["a.png", "b.png"].map(|n| inner.join(n).to_string_lossy().to_string());
        assert_eq!(found.image_paths, expected);
        assert_eq!(found.image_count, Some(2));
        assert_ne!(found.fingerprint, empty.fingerprint);

        // Only one level down.
        fs::create_dir(inner.join("deeper")).unwrap();
        touch(&inner.join("deeper"), "c.png");
        for name in ["a.png", "b.png"] {
            fs::remove_file(inner.join(name)).unwrap();
        }
        assert!(read().image_paths.is_empty());

        // Two subfolders: neither stands for the folder.
        touch(&inner, "a.png");
        fs::create_dir(dir.path().join("moon")).unwrap();
        let two = read();
        assert_eq!((two.image_paths.len(), two.subfolder), (0, None));

        // Its own images come first.
        fs::remove_dir(dir.path().join("moon")).unwrap();
        touch(dir.path(), "own.png");
        let own = read();
        assert!(own.image_paths.len() == 1 && own.image_paths[0].ends_with("own.png"));
        assert_eq!(own.subfolder, None);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_back_to_the_folder_ends_the_search() {
        let dir = tempdir().unwrap();
        std::os::unix::fs::symlink(dir.path(), dir.path().join("loop")).unwrap();
        let path = dir.path().to_string_lossy().to_string();
        assert!(get_folder_preview_sync(path)
            .unwrap()
            .image_paths
            .is_empty());
    }

    #[test]
    fn test_is_supported_image() {
        assert!(is_supported_image(Path::new("test.jpg")));
        assert!(is_supported_image(Path::new("test.JPEG")));
        assert!(is_supported_image(Path::new("test.png")));
        assert!(is_supported_image(Path::new("test.gif")));
        assert!(is_supported_image(Path::new("test.webp")));
        assert!(is_supported_image(Path::new("test.bmp")));
        assert!(!is_supported_image(Path::new("test.txt")));
        assert!(!is_supported_image(Path::new("test.pdf")));
    }

    #[test]
    fn avif_is_supported_and_decodes() {
        assert!(is_supported_image(Path::new("photo.avif")));
        assert!(is_supported_image(Path::new("PHOTO.AVIF")));

        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/red32.avif");
        let img = decode_image_timed(&fixture, 64)
            .0
            .expect("AVIF fixture must decode");
        assert_eq!((img.width(), img.height()), (32, 32));
        let pixel = img.to_rgb8().get_pixel(16, 16).0;
        assert!(
            pixel[0] > 200 && pixel[1] < 60 && pixel[2] < 60,
            "expected red center pixel, got {pixel:?}"
        );
    }

    /// #2467: a camera held upright stores its photos on their side.
    #[test]
    fn a_thumbnail_shows_a_turned_photo_upright() {
        // Stored lying on its left side: the picture's top (red) is on the
        // left, which orientation 6 turns back up.
        let stored = image::RgbImage::from_fn(160, 80, |x, _| {
            image::Rgb(if x < 80 { [200, 20, 20] } else { [20, 20, 200] })
        });
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.jpg");
        let jpeg = encode_jpeg(&stored, 90).unwrap();
        fs::write(&path, crate::exif::fixture::with_exif(&jpeg, 6, None)).unwrap();
        let shown = decode_image_timed(&path, 64).0.unwrap().to_rgb8();
        assert!(shown.height() > shown.width(), "{:?}", shown.dimensions());
        let (x, bottom) = (shown.width() / 2, shown.height() - 4);
        assert!(shown.get_pixel(x, 4).0[0] > 150, "red on top");
        assert!(shown.get_pixel(x, bottom).0[2] > 150, "blue below");
    }

    /// #1659: release builds lack image's dav1d decoder, so AVIF thumbnails
    /// must come from the bundled decoder and match the preview pane's frame.
    #[test]
    fn avif_thumbnail_uses_bundled_decoder_with_orientation_and_high_depth() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test_support/fixtures");
        let oriented = fixtures.join("image-crop-oriented.avif");
        let img = decode_image_timed(&oriented, 64)
            .0
            .expect("oriented AVIF must decode");
        let expected = explorer_avif::decode_frame(&fs::read(&oriented).unwrap(), 0).unwrap();
        assert_eq!((img.width(), img.height()), (8, 12));
        assert_eq!(img.to_rgba8().as_raw(), &expected.pixels);

        let deep = fixtures.join("image-crop-sixteen-bit.avif");
        let img = decode_image_timed(&deep, 64)
            .0
            .expect("high bit-depth AVIF must decode");
        assert!(matches!(img, image::DynamicImage::ImageRgba16(_)));
        assert!(img.width() > 0 && img.height() > 0);

        let dir = tempfile::tempdir().unwrap();
        let bogus = dir.path().join("broken.avif");
        fs::write(&bogus, b"not an avif").unwrap();
        assert!(decode_image_timed(&bogus, 64).0.is_err());
    }

    #[test]
    fn test_is_supported_video() {
        assert!(is_supported_video(Path::new("clip.mp4")));
        assert!(is_supported_video(Path::new("CLIP.MOV")));
        assert!(is_supported_video(Path::new("movie.mkv")));
        assert!(is_supported_video(Path::new("stream.webm")));
        assert!(!is_supported_video(Path::new("photo.jpg")));
        assert!(!is_supported_video(Path::new("notes.txt")));
        // Audio files are NOT videos (they go through the cover-art path).
        assert!(!is_supported_video(Path::new("song.m4a")));
    }

    #[test]
    fn test_is_supported_audio() {
        assert!(is_supported_audio(Path::new("song.m4a")));
        assert!(is_supported_audio(Path::new("TRACK.MP3")));
        assert!(is_supported_audio(Path::new("lossless.flac")));
        assert!(is_supported_audio(Path::new("audiobook.m4b")));
        assert!(!is_supported_audio(Path::new("clip.mp4")));
        assert!(!is_supported_audio(Path::new("photo.jpg")));
    }

    #[test]
    fn test_generate_cache_key() {
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("test.jpg");
        File::create(&file_path).unwrap();

        let key = generate_cache_key(&file_path, THUMBNAIL_SIZE);
        assert!(key.is_some());
        assert_eq!(key.unwrap().len(), 64); // SHA256 hex is 64 chars
    }

    #[test]
    fn test_base64_encode() {
        use base64::Engine as _;
        let encode = |data: &[u8]| base64::engine::general_purpose::STANDARD.encode(data);
        assert_eq!(encode(b"Hello"), "SGVsbG8=");
        assert_eq!(encode(b"Hi"), "SGk=");
        assert_eq!(encode(b""), "");
    }

    #[test]
    fn test_png_thumbnail_generation() {
        // Create a real RGBA PNG image using the image crate
        let dir = tempdir().unwrap();
        let png_path = dir.path().join("test_rgba.png");

        let img = image::RgbaImage::from_fn(100, 100, |x, y| {
            if (x + y) % 2 == 0 {
                image::Rgba([255, 0, 0, 255]) // red opaque
            } else {
                image::Rgba([0, 0, 255, 128]) // blue semi-transparent
            }
        });
        img.save(&png_path).unwrap();

        // Test get_thumbnail_data_sync succeeds for PNG
        let result =
            get_thumbnail_data_sync(png_path.to_string_lossy().to_string(), Some(64), None);
        assert!(
            result.is_ok(),
            "PNG thumbnail generation failed: {:?}",
            result.err()
        );
        let data_uri = result.unwrap();
        assert!(
            data_uri.starts_with("data:image/jpeg;base64,"),
            "Expected JPEG data URI, got: {}",
            &data_uri[..50]
        );
    }

    #[test]
    fn test_png_thumbnail_from_actual_file() {
        // Test with an actual PNG file from the project icons
        let icon_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../icons/icon.png");
        if !icon_path.exists() {
            return; // Skip if not available
        }

        let result =
            get_thumbnail_data_sync(icon_path.to_string_lossy().to_string(), Some(64), None);
        assert!(
            result.is_ok(),
            "Real PNG thumbnail failed: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_jpg_thumbnail_generation() {
        // Create a real RGB JPEG image
        let dir = tempdir().unwrap();
        let jpg_path = dir.path().join("test.jpg");

        let img =
            image::RgbImage::from_fn(100, 100, |x, _y| image::Rgb([(x % 256) as u8, 128, 64]));
        img.save(&jpg_path).unwrap();

        let result =
            get_thumbnail_data_sync(jpg_path.to_string_lossy().to_string(), Some(64), None);
        assert!(
            result.is_ok(),
            "JPEG thumbnail generation failed: {:?}",
            result.err()
        );
        let data_uri = result.unwrap();
        assert!(data_uri.starts_with("data:image/jpeg;base64,"));
    }

    #[test]
    fn test_micro_thumbnail_generation() {
        let dir = tempdir().unwrap();
        let img_path = dir.path().join("test_micro.png");

        let img = image::RgbImage::from_fn(200, 200, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        img.save(&img_path).unwrap();

        let result = get_micro_thumbnail_sync(img_path.to_string_lossy().to_string(), None, None);
        assert!(result.is_ok(), "Micro thumbnail failed: {:?}", result.err());

        let data_uri = result.unwrap();
        assert!(data_uri.starts_with("data:image/jpeg;base64,"));

        // Verify that full thumbnail cache was pre-warmed
        let cache_key = generate_cache_key(&img_path, THUMBNAIL_SIZE).unwrap();
        assert!(
            get_cached_thumbnail(&cache_key).is_some(),
            "Full thumbnail cache should be pre-warmed by micro thumbnail"
        );
    }

    #[test]
    fn test_cache_key_changes_with_file_length_same_second() {
        // Two writes within the same second must produce different cache keys
        // (key includes mtime nanos + file length, not just whole seconds).
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("test.jpg");

        fs::write(&file_path, b"aaaa").unwrap();
        let key1 = generate_cache_key(&file_path, THUMBNAIL_SIZE).unwrap();

        fs::write(&file_path, b"aaaaaaaa").unwrap();
        let key2 = generate_cache_key(&file_path, THUMBNAIL_SIZE).unwrap();

        assert_ne!(key1, key2, "modifying a file must invalidate the cache key");
    }

    const GOLDEN_THUMBNAIL_KEY: &str =
        "d0468ce3b933fd697ba5f738ea331564c5f795d2a1413a164194ea9f5d7fa2d2";

    #[test]
    fn tile_thumbnail_cache_keys_are_unchanged_by_the_rendition_namespace() {
        // Golden value from the pre-#1054 algorithm, computed independently:
        // sha256(path || secs u64le || nanos u32le || len u64le || size u32le ||
        // [CACHE_VERSION]). A change here invalidates every user's thumbnail cache.
        let key = cache_key_from_parts(
            b"",
            "/home/u/Pictures/a.jpg",
            std::time::Duration::new(1_700_000_000, 123_456_789),
            4_096,
            128,
        );
        assert_eq!(key, GOLDEN_THUMBNAIL_KEY);
    }

    #[test]
    fn prune_is_due_by_write_count_or_by_bytes_written() {
        assert!(prune_due(0, 0), "the first write of a session prunes");
        assert!(
            !prune_due(1, 4096),
            "small tile thumbnails wait for the write count"
        );
        assert!(prune_due(PRUNE_EVERY_N_WRITES, 4096));
        // A few multi-megabyte Preview renditions (#1054) must not wait for
        // 256 writes, or the cache overshoots its cap by gigabytes.
        assert!(prune_due(7, PRUNE_EVERY_N_BYTES));
        assert!(!prune_due(7, PRUNE_EVERY_N_BYTES - 1));
    }

    #[test]
    fn test_prune_disk_cache_evicts_oldest_first() {
        let dir = tempdir().unwrap();
        let old = dir.path().join("old.jpg");
        let newer = dir.path().join("new.jpg");

        fs::write(&old, vec![0u8; 100]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&newer, vec![0u8; 100]).unwrap();

        // Cap of 150 bytes: must evict the oldest entry only.
        prune_disk_cache(dir.path(), 150);

        assert!(!old.exists(), "oldest entry should be evicted");
        assert!(newer.exists(), "newest entry should survive");
    }

    #[test]
    fn test_quality_affects_jpeg_output_size() {
        // Higher JPEG quality should produce larger files
        let img = image::RgbImage::from_fn(200, 200, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });

        let low = encode_jpeg(&img, 50).unwrap();
        let mid = encode_jpeg(&img, 80).unwrap();
        let high = encode_jpeg(&img, 90).unwrap();

        assert!(
            low.len() < mid.len(),
            "quality 50 ({} bytes) should be smaller than quality 80 ({} bytes)",
            low.len(),
            mid.len()
        );
        assert!(
            mid.len() < high.len(),
            "quality 80 ({} bytes) should be smaller than quality 90 ({} bytes)",
            mid.len(),
            high.len()
        );
    }

    fn noise_jpeg(edge: u32) -> Vec<u8> {
        let mut seed = 0x9E37_79B9u32;
        let img = image::RgbImage::from_fn(edge, edge, |_, _| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let [r, g, b, _] = seed.to_le_bytes();
            image::Rgb([r, g, b])
        });
        encode_jpeg(&img, 90).unwrap()
    }

    /// PLAT-1: TurboJPEG kept every APP2 segment by default, outside its
    /// memory limit, so a file of APP2 segments cost its own size again.
    #[test]
    fn a_jpeg_padded_with_app2_segments_decodes_without_keeping_them() {
        const CHUNKS: u8 = 200;
        const CHUNK_BYTES: usize = 65_535 - 2 - 14;
        let plain = noise_jpeg(256);
        let mut hostile = plain[..2].to_vec();
        for seq in 1..=CHUNKS {
            hostile.extend_from_slice(&[0xFF, 0xE2]);
            hostile.extend_from_slice(&((CHUNK_BYTES + 2 + 14) as u16).to_be_bytes());
            hostile.extend_from_slice(b"ICC_PROFILE\0");
            hostile.extend_from_slice(&[seq, CHUNKS]);
            hostile.resize(hostile.len() + CHUNK_BYTES, seq);
        }
        hostile.extend_from_slice(&plain[2..]);

        let mut jpeg = UntrustedJpeg::new().unwrap();
        let rgb = jpeg.decode_scaled(&hostile, 32).unwrap();
        assert_eq!(rgb.dimensions(), (32, 32));
        assert_eq!(
            jpeg.retained_icc_bytes(),
            0,
            "the decoder copied the file's {} MiB of APP2 segments",
            (usize::from(CHUNKS) * CHUNK_BYTES) >> 20
        );
    }

    /// TurboJPEG's own encoder at `edge`², with the given parameters.
    fn turbo_jpeg(edge: u32, params: &[(turbojpeg::raw::TJPARAM, libc::c_int)]) -> Vec<u8> {
        let rgb: Vec<u8> = (0..edge * edge * 3).map(|i| (i % 251) as u8).collect();
        turbo_encode(&rgb, (edge, edge), turbojpeg::PixelFormat::RGB, params).unwrap()
    }

    /// #2140: libjpeg decodes lossless (SOF3) JPEGs only at 1:1, whatever
    /// the scaling factor, so a 1/8 factor wrote full-size rows past a
    /// 1/8-size buffer (a heap overflow; the test binary died on SIGSEGV).
    #[test]
    fn a_lossless_jpeg_is_never_scaled_into_a_short_buffer() {
        let lossless = turbo_jpeg(1024, &[(turbojpeg::raw::TJPARAM_TJPARAM_LOSSLESS, 1)]);
        let result = UntrustedJpeg::new().unwrap().decode_scaled(&lossless, 64);
        assert!(
            result.is_err(),
            "lossless JPEG decoded into a 1/8 buffer: {:?}",
            result.map(|rgb| rgb.dimensions())
        );
    }

    /// #2140: TurboJPEG reports a fatal error that follows a warning as a
    /// warning, so accepting warnings cached an all-black thumbnail. Junk
    /// bytes (a warning) then an unknown marker (fatal) before the second scan.
    #[test]
    fn a_fatal_error_after_a_warning_is_not_accepted() {
        use turbojpeg::raw;
        let progressive = turbo_jpeg(
            512,
            &[
                (raw::TJPARAM_TJPARAM_QUALITY, 90),
                (raw::TJPARAM_TJPARAM_SUBSAMP, raw::TJSAMP_TJSAMP_420),
                (raw::TJPARAM_TJPARAM_PROGRESSIVE, 1),
            ],
        );
        let second_scan = progressive
            .windows(2)
            .enumerate()
            .filter(|(_, pair)| pair == &[0xFF, 0xDA])
            .nth(1)
            .unwrap()
            .0;
        let mut damaged = progressive[..second_scan].to_vec();
        damaged.extend_from_slice(&[0x00, 0x00, 0xFF, 0x02]);
        damaged.extend_from_slice(&progressive[second_scan..]);

        let result = UntrustedJpeg::new().unwrap().decode_scaled(&damaged, 64);
        assert!(
            result.is_err(),
            "accepted an image whose (size, brightest byte) is {:?}",
            result.map(|rgb| (rgb.dimensions(), rgb.as_raw().iter().copied().max()))
        );
    }

    /// A damaged (here truncated) download takes the whole-image fallback:
    /// the fast path cannot tell a warning from a fatal error after one.
    #[test]
    fn a_truncated_jpeg_still_gets_a_thumbnail() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("partial.jpg");
        let whole = noise_jpeg(256);
        fs::write(&path, &whole[..whole.len() * 2 / 3]).unwrap();

        let decoded = decode_image_timed(&path, 64).0.unwrap().to_rgb8();
        assert!(
            decoded.as_raw().iter().any(|&byte| byte > 0),
            "a black image"
        );
    }

    /// A progressive JPEG of `edge`² (a multiple of 8) at 4:4:4 whose only
    /// scan is an all-zero DC scan: one bit per block keeps the file small,
    /// yet libjpeg holds full-size coefficient buffers (edge² × 3 × 2 bytes).
    fn flat_progressive_jpeg(edge: u16) -> Vec<u8> {
        let mut jpeg = vec![0xFF, 0xD8];
        // DQT: table 0, all ones.
        jpeg.extend_from_slice(&[0xFF, 0xDB, 0x00, 0x43, 0x00]);
        jpeg.extend_from_slice(&[1; 64]);
        // SOF2: 8-bit, three components at 1×1 sampling on table 0.
        jpeg.extend_from_slice(&[0xFF, 0xC2, 0x00, 0x11, 8]);
        jpeg.extend_from_slice(&edge.to_be_bytes());
        jpeg.extend_from_slice(&edge.to_be_bytes());
        jpeg.push(3);
        for id in 1..=3 {
            jpeg.extend_from_slice(&[id, 0x11, 0]);
        }
        // DHT: DC table 0 with one code, `0`, for a zero difference.
        jpeg.extend_from_slice(&[0xFF, 0xC4, 0x00, 0x14, 0x00, 1]);
        jpeg.extend_from_slice(&[0; 15]);
        jpeg.push(0);
        // SOS: interleaved DC first scan (Ss = Se = Ah = Al = 0).
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x0C, 3, 1, 0, 2, 0, 3, 0, 0, 0, 0]);
        let blocks = (usize::from(edge) / 8).pow(2) * 3;
        jpeg.resize(jpeg.len() + blocks.div_ceil(8), 0);
        jpeg.extend_from_slice(&[0xFF, 0xD9]);
        jpeg
    }

    /// #2140: a 256 MiB libjpeg memory limit refused real photos (progressive
    /// above about 89 MP at 4:2:0), whose coefficient buffers it covers; no
    /// fallback decodes them within the budget either. 7168² at 4:4:4 needs
    /// 294 MiB of coefficients.
    #[test]
    fn a_progressive_jpeg_whose_coefficients_exceed_the_budget_decodes() {
        let jpeg = flat_progressive_jpeg(7168);
        let rgb = UntrustedJpeg::new()
            .unwrap()
            .decode_scaled(&jpeg, 64)
            .unwrap();
        assert_eq!(rgb.dimensions(), (896, 896));
        assert!(
            rgb.as_raw().iter().all(|&byte| byte == 128),
            "a flat grey image"
        );
    }

    #[test]
    fn a_jpeg_without_an_image_is_still_refused() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("header-only.jpg");
        let whole = noise_jpeg(64);
        fs::write(&path, &whole[..20]).unwrap();

        assert!(decode_jpeg_scaled(&path, 16).is_err());
    }

    #[test]
    fn test_quality_param_reaches_encoder() {
        // Generate same image at different qualities via get_thumbnail_data_sync
        // and verify the data URIs differ (different quality = different bytes)
        let dir = tempdir().unwrap();
        let img_path = dir.path().join("quality_test.jpg");

        let img = image::RgbImage::from_fn(200, 200, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        img.save(&img_path).unwrap();

        let path_str = img_path.to_string_lossy().to_string();

        // Request at quality 50 with size 64
        let result_q50 = get_thumbnail_data_sync(path_str.clone(), Some(64), Some(50)).unwrap();
        // Clear both caches so next request generates fresh
        if let Some(cache_dir) = get_cache_dir() {
            let _ = std::fs::remove_dir_all(&cache_dir);
        }
        lru_clear();
        let result_q90 = get_thumbnail_data_sync(path_str, Some(64), Some(90)).unwrap();

        // Different quality should produce different data URIs
        assert_ne!(
            result_q50, result_q90,
            "quality 50 and quality 90 should produce different thumbnails"
        );
        // Higher quality = longer base64 string (larger file)
        assert!(
            result_q50.len() < result_q90.len(),
            "quality 90 ({} chars) should be larger than quality 50 ({} chars)",
            result_q90.len(),
            result_q50.len()
        );
    }
}
