//! Images the preview pane has already shown (#1014,
//! `state/preview-image-cache.ts`).
//!
//! Without it every visit re-ran the whole load: the header read, the
//! rendition request and a fresh decode, so going back to an image showed
//! the loading state again. A hit is synchronous: the pane shows the
//! remembered picture with no load at all.
//!
//! Entries are keyed by what the image is, the file's original or its
//! rendition for one edge bucket, for one file version (size and
//! modification time), so a changed file never hits. A rendition request
//! accepts a remembered original (it is the better image); an original
//! request never accepts a rendition.
//!
//! The cache decides which decoded copies the shell keeps (GPUI's image
//! cache, keyed by path): an entry evicted past the bounds hands its source
//! back to be dropped, unless another entry still draws the same file. An
//! older version of a file is dropped when a newer one is stored, and its
//! source is handed back as stale: GPUI would otherwise keep the old pixels
//! under the same path. The cache is bounded by entries and by decoded
//! pixels; the most recent entry (the one on screen) is never evicted.

/// A file version: its size and modification time, in whole seconds and
/// the nanoseconds past them (lesson 2046: a same-second, same-size
/// rewrite is a new version).
pub type Version = (u64, Option<i64>, u32);

/// Which picture of a file an entry holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// The file itself.
    Original,
    /// The platform's rendition for this longest-edge bucket.
    Edge(u32),
}

/// A remembered picture: what the pane draws and the source's header size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedImage {
    /// The file the pane draws (wire path): the original or the rendition.
    pub source: String,
    /// The original's pixel size (the info row's Pixels).
    pub pixels: Option<(u32, u32)>,
    /// Pixels a decode of the original keeps: every animated frame, or an
    /// SVG's raster (0 when unknown).
    pub decoded: u64,
    pub variant: Variant,
}

/// The cache's bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_entries: usize,
    /// Total decoded pixels (width × height) across entries.
    pub max_pixels: u64,
}

/// About 16 2048px renditions, or 7 at 3072px (~190 MB as RGBA).
pub const LIMITS: Limits = Limits {
    max_entries: 16,
    max_pixels: 48_000_000,
};

/// What a [`PreviewImageCache::store`] let go of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dropped {
    /// Sources of older versions of the stored file: their decoded pixels
    /// are wrong now, even where the new version draws the same path.
    pub stale: Vec<String>,
    /// Sources evicted past the bounds that no remaining entry draws.
    pub evicted: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct Entry {
    path: String,
    version: Version,
    image: CachedImage,
    pixels: u64,
}

/// The decoded size of `image`: what the original's decode keeps (every
/// frame of an animation, an SVG's raster), or the rendition's pixels,
/// scaled to fit its edge (a rendition is one still frame). An unknown
/// size counts as the most it could be: a full edge square, or the whole
/// decode budget for an original.
fn decoded_pixels(image: &CachedImage) -> u64 {
    match (image.variant, image.pixels) {
        (Variant::Original, _) if image.decoded > 0 => image.decoded,
        (Variant::Original, Some((w, h))) => w as u64 * h as u64,
        (Variant::Edge(edge), Some((w, h))) => {
            let long = w.max(h).max(1) as f64;
            let scale = (edge as f64 / long).min(1.0);
            ((w as f64 * scale).round() * (h as f64 * scale).round()) as u64
        }
        (Variant::Edge(edge), None) => edge as u64 * edge as u64,
        (Variant::Original, None) => crate::domain::image_budget::MAX_DECODED_PIXELS,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PreviewImageCache {
    /// Recency order: the last entry is the most recent.
    entries: Vec<Entry>,
    limits: Limits,
}

impl Default for PreviewImageCache {
    fn default() -> Self {
        Self::new(LIMITS)
    }
}

impl PreviewImageCache {
    pub fn new(limits: Limits) -> Self {
        Self {
            entries: Vec::new(),
            limits,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The first of `wanted` remembered for this version of `path`, now the
    /// most recent; `None` on a miss.
    pub fn lookup(
        &mut self,
        path: &str,
        version: Version,
        wanted: &[Variant],
    ) -> Option<CachedImage> {
        for variant in wanted {
            if let Some(i) = self
                .entries
                .iter()
                .position(|e| e.path == path && e.version == version && e.image.variant == *variant)
            {
                let entry = self.entries.remove(i);
                let image = entry.image.clone();
                self.entries.push(entry);
                return Some(image);
            }
        }
        None
    }

    /// Remembers a shown picture as the most recent entry, and returns what
    /// it let go of.
    pub fn store(&mut self, path: &str, version: Version, image: CachedImage) -> Dropped {
        let mut stale = Vec::new();
        // Older versions can never be shown again, and share their path
        // with the new one in the decoded cache.
        self.entries.retain(|e| {
            let old = e.path == path && e.version != version;
            if old {
                stale.push(e.image.source.clone());
            }
            !old
        });
        let mut gone = Vec::new();
        if let Some(i) = self.entries.iter().position(|e| {
            e.path == path && e.version == version && e.image.variant == image.variant
        }) {
            gone.push(self.entries.remove(i));
        }
        let pixels = decoded_pixels(&image);
        self.entries.push(Entry {
            path: path.to_string(),
            version,
            image,
            pixels,
        });
        while self.entries.len() > 1
            && (self.entries.len() > self.limits.max_entries
                || self.total_pixels() > self.limits.max_pixels)
        {
            gone.push(self.entries.remove(0));
        }
        stale.dedup();
        Dropped {
            stale,
            evicted: self.unreferenced(gone),
        }
    }

    /// Whether an entry draws `source`.
    pub fn holds(&self, source: &str) -> bool {
        self.entries.iter().any(|e| e.image.source == source)
    }

    /// Forgets every entry (the preview is hidden). Returns their sources.
    pub fn clear(&mut self) -> Vec<String> {
        let mut sources: Vec<String> = Vec::new();
        for e in std::mem::take(&mut self.entries) {
            if !sources.contains(&e.image.source) {
                sources.push(e.image.source);
            }
        }
        sources
    }

    fn total_pixels(&self) -> u64 {
        self.entries.iter().map(|e| e.pixels).sum()
    }

    /// The sources of `gone` that no remaining entry draws.
    fn unreferenced(&self, gone: Vec<Entry>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in gone {
            let source = e.image.source;
            if !self.entries.iter().any(|k| k.image.source == source) && !out.contains(&source) {
                out.push(source);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn original(path: &str, w: u32, h: u32) -> CachedImage {
        animation(path, w, h, 1)
    }

    fn animation(path: &str, w: u32, h: u32, frames: u64) -> CachedImage {
        CachedImage {
            source: path.into(),
            pixels: Some((w, h)),
            decoded: w as u64 * h as u64 * frames,
            variant: Variant::Original,
        }
    }

    fn rendition(source: &str, edge: u32, w: u32, h: u32) -> CachedImage {
        CachedImage {
            source: source.into(),
            pixels: Some((w, h)),
            decoded: w as u64 * h as u64,
            variant: Variant::Edge(edge),
        }
    }

    const V1: Version = (100, Some(1), 0);
    const V2: Version = (120, Some(2), 0);

    #[test]
    fn a_remembered_picture_hits_for_its_version_only() {
        let mut c = PreviewImageCache::default();
        assert_eq!(
            c.store("/a.png", V1, original("/a.png", 10, 10)),
            Dropped::default()
        );
        assert!(c.holds("/a.png"));
        assert_eq!(
            c.lookup("/a.png", V1, &[Variant::Original]),
            Some(original("/a.png", 10, 10))
        );
        assert_eq!(
            c.lookup("/a.png", V2, &[Variant::Original]),
            None,
            "changed file"
        );
        assert_eq!(
            c.lookup("/a.png", (100, Some(1), 900), &[Variant::Original]),
            None,
            "a same-second, same-size rewrite (lesson 2046)"
        );
        assert_eq!(c.lookup("/b.png", V1, &[Variant::Original]), None);
    }

    #[test]
    fn a_rendition_request_accepts_the_original_but_not_the_reverse() {
        let mut c = PreviewImageCache::default();
        c.store(
            "/big.jpg",
            V1,
            rendition("/cache/big.1024.jpg", 1024, 4000, 3000),
        );
        assert_eq!(
            c.lookup("/big.jpg", V1, &[Variant::Original]),
            None,
            "fullscreen never takes a rendition"
        );
        assert_eq!(
            c.lookup("/big.jpg", V1, &[Variant::Edge(2048), Variant::Original]),
            None,
            "another bucket's rendition does not hit"
        );
        c.store("/big.jpg", V1, original("/big.jpg", 4000, 3000));
        assert_eq!(
            c.lookup("/big.jpg", V1, &[Variant::Edge(2048), Variant::Original])
                .map(|i| i.variant),
            Some(Variant::Original),
            "a rendition request takes the remembered original"
        );
        assert_eq!(
            c.lookup("/big.jpg", V1, &[Variant::Edge(1024), Variant::Original])
                .map(|i| i.source),
            Some("/cache/big.1024.jpg".to_string()),
            "its own bucket first"
        );
    }

    #[test]
    fn a_new_version_drops_the_old_and_always_hands_its_source_back() {
        let mut c = PreviewImageCache::default();
        c.store("/a.png", V1, original("/a.png", 10, 10));
        c.store("/b.png", V1, original("/b.png", 10, 10));
        let dropped = c.store("/a.png", V2, original("/a.png", 12, 12));
        assert_eq!(
            dropped.stale,
            vec!["/a.png".to_string()],
            "the decoded copy has old pixels"
        );
        assert!(dropped.evicted.is_empty());
        assert_eq!(c.lookup("/a.png", V1, &[Variant::Original]), None);
        assert_eq!(c.len(), 2);
    }

    #[test]
    fn the_bounds_evict_the_least_recent_but_never_the_newest() {
        let mut c = PreviewImageCache::new(Limits {
            max_entries: 3,
            max_pixels: 1_000,
        });
        for name in ["/1", "/2", "/3"] {
            assert_eq!(
                c.store(name, V1, original(name, 10, 10)),
                Dropped::default()
            );
        }
        // A hit makes /1 recent, so /2 goes first.
        c.lookup("/1", V1, &[Variant::Original]);
        assert_eq!(
            c.store("/4", V1, original("/4", 10, 10)).evicted,
            vec!["/2".to_string()]
        );
        assert!(!c.holds("/2"));
        // Too many pixels: older entries give way; the newest stays even
        // when it alone exceeds the bound.
        let dropped = c.store("/huge", V1, original("/huge", 100, 100));
        assert_eq!(dropped.evicted.len(), 3);
        assert_eq!(c.len(), 1);
        assert!(c.lookup("/huge", V1, &[Variant::Original]).is_some());
    }

    #[test]
    fn an_evicted_source_another_entry_draws_is_kept() {
        let mut c = PreviewImageCache::new(Limits {
            max_entries: 2,
            max_pixels: u64::MAX,
        });
        // A small image is its own rendition: both variants draw the file.
        c.store("/s.png", V1, original("/s.png", 4, 4));
        c.store("/s.png", V1, rendition("/s.png", 1024, 4, 4));
        let dropped = c.store("/t.png", V1, original("/t.png", 4, 4));
        assert!(
            dropped.evicted.is_empty(),
            "/s.png is still drawn by its other entry"
        );
        assert_eq!(c.clear(), vec!["/s.png".to_string(), "/t.png".to_string()]);
        assert!(c.is_empty());
    }

    #[test]
    fn storing_the_same_entry_again_replaces_it() {
        let mut c = PreviewImageCache::default();
        c.store("/a.png", V1, original("/a.png", 10, 10));
        assert_eq!(
            c.store("/a.png", V1, original("/a.png", 10, 10)),
            Dropped::default()
        );
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn decoded_sizes_follow_the_variant() {
        assert_eq!(decoded_pixels(&original("/a", 400, 300)), 120_000);
        assert_eq!(
            decoded_pixels(&rendition("/r", 1024, 4096, 2048)),
            1024 * 512
        );
        assert_eq!(
            decoded_pixels(&rendition("/r", 1024, 100, 50)),
            5_000,
            "never upscaled"
        );
        let unknown = CachedImage {
            source: "/r".into(),
            pixels: None,
            decoded: 0,
            variant: Variant::Edge(1024),
        };
        assert_eq!(decoded_pixels(&unknown), 1024 * 1024);
    }

    /// The bound counts what decodes keep: every frame of an animation,
    /// and an original of unknown size as the whole decode budget.
    #[test]
    fn animations_and_unknown_originals_count_what_their_decode_keeps() {
        let mut c = PreviewImageCache::default();
        // 16 animated GIFs of 1000×1000 × 30 frames: 480M pixels (~1.9 GB)
        // if each counted one frame.
        let mut kept = 0;
        for i in 0..16 {
            let path = format!("/anim{i}.gif");
            c.store(&path, V1, animation(&path, 1000, 1000, 30));
            kept = c.len();
        }
        assert_eq!(kept, 1, "each 30M-pixel animation evicts the last");

        let mut c = PreviewImageCache::default();
        c.store("/a.png", V1, original("/a.png", 1000, 1000));
        let unknown = CachedImage {
            source: "/u.png".into(),
            pixels: None,
            decoded: 0,
            variant: Variant::Original,
        };
        let dropped = c.store("/u.png", V1, unknown);
        assert_eq!(
            dropped.evicted,
            vec!["/a.png".to_string()],
            "not counted as 0"
        );
    }
}
