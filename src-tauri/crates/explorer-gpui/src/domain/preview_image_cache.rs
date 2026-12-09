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
//!
//! An entry's pixels are what its decode produced ([`DecodedSizes`], once
//! the decode is done and [`PreviewImageCache::measure`] reads it), never
//! a header's claim: a header can lie (an SVG's root scan, #208). Until
//! then the header's size stands in.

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
    /// The pixels its decode produced, once known; until then its header's
    /// [`estimate`].
    pixels: u64,
}

/// The decoded size `image`'s header suggests, until its decode is
/// measured: the original's pixels, or the rendition's, scaled to fit its
/// edge. An unknown size counts as the most it could be: a full edge
/// square, or the whole decode budget for an original.
fn estimate(image: &CachedImage) -> u64 {
    match (image.variant, image.pixels) {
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

/// What each decoded picture the shell holds produced, keyed by its source
/// (GPUI's asset key): recorded when a decode completes, with a handle to
/// what it drew (`T`: the shell keeps a weak one, to drop it from the GPU
/// atlas without fetching the asset), forgotten when the picture is
/// dropped. A decode is recorded only while it is the source's latest: one
/// dropped and started again cannot leave a stale size behind.
#[derive(Debug)]
pub struct DecodedSizes<T = ()> {
    next: u64,
    loads: std::collections::HashMap<String, Load<T>>,
}

impl<T> Default for DecodedSizes<T> {
    fn default() -> Self {
        Self {
            next: 0,
            loads: std::collections::HashMap::new(),
        }
    }
}

#[derive(Debug)]
enum Load<T> {
    Running(u64),
    Done { pixels: u64, drawn: Option<T> },
}

/// A decode [`DecodedSizes::start`] began, to [`DecodedSizes::finish`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decode(u64);

impl<T> DecodedSizes<T> {
    /// A decode of `source` begins; any earlier one is no longer recorded.
    pub fn start(&mut self, source: &str) -> Decode {
        self.next += 1;
        self.loads
            .insert(source.to_string(), Load::Running(self.next));
        Decode(self.next)
    }

    /// `decode` of `source` produced `pixels` (0 when it failed) and
    /// `drawn`: recorded if it is still the source's latest.
    pub fn finish(&mut self, source: &str, decode: Decode, pixels: u64, drawn: Option<T>) {
        if let Some(load) = self.loads.get_mut(source) {
            if matches!(load, Load::Running(id) if *id == decode.0) {
                *load = Load::Done { pixels, drawn };
            }
        }
    }

    /// What `source`'s decode produced, once it is done.
    pub fn pixels(&self, source: &str) -> Option<u64> {
        match self.loads.get(source)? {
            Load::Done { pixels, .. } => Some(*pixels),
            Load::Running(_) => None,
        }
    }

    /// `source`'s picture was dropped: what its decode drew, if it is
    /// done.
    pub fn forget(&mut self, source: &str) -> Option<T> {
        match self.loads.remove(source)? {
            Load::Done { drawn, .. } => drawn,
            Load::Running(_) => None,
        }
    }

    /// How many decodes have begun, ever.
    pub fn started(&self) -> u64 {
        self.next
    }

    pub fn len(&self) -> usize {
        self.loads.len()
    }

    pub fn is_empty(&self) -> bool {
        self.loads.is_empty()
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
        let pixels = estimate(&image);
        self.entries.push(Entry {
            path: path.to_string(),
            version,
            image,
            pixels,
        });
        gone.extend(self.past_bounds());
        stale.dedup();
        Dropped {
            stale,
            evicted: self.unreferenced(gone),
        }
    }

    /// Counts each entry as what its source's decode produced, where
    /// `decoded` knows it, and returns the sources evicted past the bounds
    /// that no remaining entry draws.
    pub fn measure(&mut self, decoded: impl Fn(&str) -> Option<u64>) -> Vec<String> {
        for e in &mut self.entries {
            if let Some(pixels) = decoded(&e.image.source) {
                e.pixels = pixels;
            }
        }
        let gone = self.past_bounds();
        self.unreferenced(gone)
    }

    /// Evicts the least recent entries while past the bounds, never the
    /// newest.
    fn past_bounds(&mut self) -> Vec<Entry> {
        let mut gone = Vec::new();
        while self.entries.len() > 1
            && (self.entries.len() > self.limits.max_entries
                || self.total_pixels() > self.limits.max_pixels)
        {
            gone.push(self.entries.remove(0));
        }
        gone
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
        CachedImage {
            source: path.into(),
            pixels: Some((w, h)),
            variant: Variant::Original,
        }
    }

    fn rendition(source: &str, edge: u32, w: u32, h: u32) -> CachedImage {
        CachedImage {
            source: source.into(),
            pixels: Some((w, h)),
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
    fn estimates_follow_the_variant() {
        assert_eq!(estimate(&original("/a", 400, 300)), 120_000);
        assert_eq!(estimate(&rendition("/r", 1024, 4096, 2048)), 1024 * 512);
        assert_eq!(
            estimate(&rendition("/r", 1024, 100, 50)),
            5_000,
            "never upscaled"
        );
        let unknown = CachedImage {
            source: "/r".into(),
            pixels: None,
            variant: Variant::Edge(1024),
        };
        assert_eq!(estimate(&unknown), 1024 * 1024);
    }

    /// A header's size stands in only until the decode is measured: an SVG
    /// whose root reads 1×1 (#208) is counted as the 4000² it drew.
    #[test]
    fn the_bound_counts_what_each_decode_produced() {
        let mut c = PreviewImageCache::default();
        let mut sizes = DecodedSizes::<()>::default();
        for i in 0..4 {
            let path = format!("/spoof{i}.svg");
            c.store(&path, V1, original(&path, 1, 1));
            let decode = sizes.start(&path);
            sizes.finish(&path, decode, 4000 * 4000, None);
        }
        assert_eq!(c.len(), 4, "the headers fit");
        let evicted = c.measure(|s| sizes.pixels(s));
        assert_eq!(
            evicted,
            vec!["/spoof0.svg".to_string()],
            "48M pixels hold three"
        );
        assert_eq!(
            c.measure(|s| sizes.pixels(s)),
            Vec::<String>::new(),
            "within"
        );
        // An animation is counted by every frame it kept.
        let mut c = PreviewImageCache::default();
        c.store("/a.png", V1, original("/a.png", 1000, 1000));
        c.store("/anim.gif", V1, original("/anim.gif", 1000, 1000));
        assert!(c.measure(|_| None).is_empty(), "not yet decoded");
        let evicted = c.measure(|s| (s == "/anim.gif").then_some(48_000_000));
        assert_eq!(evicted, vec!["/a.png".to_string()]);
    }

    #[test]
    fn a_decode_size_is_recorded_only_while_it_is_the_latest() {
        let mut sizes = DecodedSizes::default();
        let first = sizes.start("/a");
        assert_eq!(sizes.started(), 1);
        assert_eq!(sizes.pixels("/a"), None, "running");
        assert_eq!(sizes.forget("/a"), None, "nothing drawn yet");
        let second = sizes.start("/a");
        sizes.finish("/a", first, 1, Some("first"));
        assert_eq!(sizes.pixels("/a"), None, "a dropped decode records nothing");
        sizes.finish("/a", second, 7, Some("second"));
        assert_eq!(sizes.pixels("/a"), Some(7));
        assert_eq!(sizes.forget("/a"), Some("second"), "what it drew");
        sizes.finish("/a", second, 9, Some("late"));
        assert_eq!(sizes.pixels("/a"), None, "nor after its picture went");
        assert_eq!(sizes.forget("/a"), None);
        assert!(sizes.is_empty());
    }

    /// The bound counts what decodes keep, and an original of unknown size
    /// as the whole decode budget until it is measured.
    #[test]
    fn unknown_originals_count_as_the_whole_budget() {
        let mut c = PreviewImageCache::default();
        c.store("/a.png", V1, original("/a.png", 1000, 1000));
        let unknown = CachedImage {
            source: "/u.png".into(),
            pixels: None,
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
