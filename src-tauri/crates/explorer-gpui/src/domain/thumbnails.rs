//! Tile thumbnails: what gets one, its cache key, and the bounded cache and
//! load queue (`state/thumbnail-cache.ts`, `state/thumbnail-loads.ts`).
//!
//! The thumbnail itself is `explorer-platform`'s `thumbnails` (decode,
//! resize, its disk cache and memory LRU, shared with the WebView). This
//! cache holds the decoded bitmaps the views draw. A key carries the file's
//! content version (modified time and size, `thumbnailVersion`), so an edit
//! the listing sees gives the tile a new key and a fresh load (#1937); no
//! separate invalidation path is needed.

use std::collections::{HashMap, VecDeque};

/// A tile size tier (`THUMBNAIL_SIZE_CONFIG`): the drawn size, and the size
/// and JPEG quality the backend generates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileSize {
    pub display: u32,
    pub generate: u32,
    pub quality: u8,
}

/// The `small` tier, the WebView's default and the shell's tile size.
pub const SMALL: TileSize = TileSize {
    display: 48,
    generate: 96,
    quality: 75,
};

/// Decoded thumbnails kept (the platform's own LRU holds 512 data URIs).
pub const CAPACITY: usize = 512;
/// Loads in flight at once; more wait in the queue.
pub const CONCURRENT_LOADS: usize = 4;
/// Queued loads kept. The newest requests (tiles drawn last) win: a fast
/// scroll through a big folder must not queue a load for every tile it
/// passed (`thumbnail-loads.ts` drops work for tiles that left the view).
pub const QUEUE_LIMIT: usize = 64;

/// One thumbnail: the file, its content version and the tier.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ThumbKey {
    /// Wire path.
    pub path: String,
    /// Modified time (seconds) and size: an edit changes the key.
    pub version: (Option<i64>, u64),
    pub size: TileSize,
}

/// Image extensions the backend makes thumbnails for (its
/// `SUPPORTED_EXTENSIONS`; AVIF and ICNS included).
pub fn is_thumbnailable(name: &str) -> bool {
    explorer_platform::thumbnails::is_supported_image(std::path::Path::new(name))
}

/// Where one key stands.
#[derive(Debug, Clone, PartialEq)]
pub enum Slot<T> {
    Queued,
    Loading,
    Ready(T),
    /// Undecodable or gone: the tile keeps its file icon.
    Failed,
}

/// The decoded-thumbnail cache and its load queue: pure bookkeeping, so the
/// eviction and scheduling rules are tested here.
#[derive(Debug)]
pub struct ThumbCache<T> {
    slots: HashMap<ThumbKey, Slot<T>>,
    /// Settled keys, least recently used first.
    order: VecDeque<ThumbKey>,
    /// Waiting loads, newest last.
    queue: VecDeque<ThumbKey>,
    loading: usize,
}

impl<T: Clone> Default for ThumbCache<T> {
    fn default() -> Self {
        Self {
            slots: HashMap::new(),
            order: VecDeque::new(),
            queue: VecDeque::new(),
            loading: 0,
        }
    }
}

impl<T: Clone> ThumbCache<T> {
    /// The bitmap for `key` if it is ready; otherwise queues its load (once).
    /// `None` means "draw the file icon for now".
    pub fn request(&mut self, key: &ThumbKey) -> Option<T> {
        match self.slots.get(key) {
            Some(Slot::Ready(value)) => {
                let value = value.clone();
                self.touch(key);
                Some(value)
            }
            Some(Slot::Queued) => {
                // Drawn again: move it to the front of the line.
                if let Some(i) = self.queue.iter().position(|k| k == key) {
                    let k = self.queue.remove(i).expect("queued");
                    self.queue.push_back(k);
                }
                None
            }
            Some(Slot::Loading | Slot::Failed) => None,
            None => {
                self.slots.insert(key.clone(), Slot::Queued);
                self.queue.push_back(key.clone());
                if self.queue.len() > QUEUE_LIMIT {
                    if let Some(dropped) = self.queue.pop_front() {
                        self.slots.remove(&dropped);
                    }
                }
                None
            }
        }
    }

    /// The next loads to start, newest request first, up to the limit.
    pub fn start_loads(&mut self) -> Vec<ThumbKey> {
        let mut started = Vec::new();
        while self.loading < CONCURRENT_LOADS {
            let Some(key) = self.queue.pop_back() else {
                break;
            };
            self.slots.insert(key.clone(), Slot::Loading);
            self.loading += 1;
            started.push(key);
        }
        started
    }

    /// A load ended: keep its bitmap, or remember the failure. Returns the
    /// bitmaps evicted to stay within [`CAPACITY`] (their GPU copies must
    /// be released too).
    pub fn finish(&mut self, key: ThumbKey, value: Option<T>) -> Vec<T> {
        if !matches!(self.slots.get(&key), Some(Slot::Loading)) {
            return Vec::new();
        }
        self.loading = self.loading.saturating_sub(1);
        self.slots.insert(
            key.clone(),
            match value {
                Some(value) => Slot::Ready(value),
                None => Slot::Failed,
            },
        );
        self.order.push_back(key);
        let mut evicted = Vec::new();
        while self.order.len() > CAPACITY {
            if let Some(Slot::Ready(old)) = self
                .order
                .pop_front()
                .and_then(|old| self.slots.remove(&old))
            {
                evicted.push(old);
            }
        }
        evicted
    }

    fn touch(&mut self, key: &ThumbKey) {
        if let Some(i) = self.order.iter().position(|k| k == key) {
            let k = self.order.remove(i).expect("present");
            self.order.push_back(k);
        }
    }

    pub fn slot(&self, key: &ThumbKey) -> Option<&Slot<T>> {
        self.slots.get(key)
    }

    /// The ready bitmap for `path` at any version (tests, diagnostics).
    pub fn ready_for_path(&self, path: &str) -> Vec<(&ThumbKey, &T)> {
        self.slots
            .iter()
            .filter_map(|(k, s)| match s {
                Slot::Ready(v) if k.path == path => Some((k, v)),
                _ => None,
            })
            .collect()
    }

    pub fn loading(&self) -> usize {
        self.loading
    }

    pub fn queued(&self) -> usize {
        self.queue.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str, mtime: i64) -> ThumbKey {
        ThumbKey {
            path: format!("/p/{name}"),
            version: (Some(mtime), 10),
            size: SMALL,
        }
    }

    #[test]
    fn images_get_thumbnails_and_other_files_do_not() {
        for name in [
            "a.png", "B.JPG", "c.jpeg", "d.webp", "e.gif", "f.bmp", "g.avif", "h.icns",
        ] {
            assert!(is_thumbnailable(name), "{name}");
        }
        for name in ["a.txt", "b.svg", "c", ".png.txt", "movie.mp4"] {
            assert!(!is_thumbnailable(name), "{name}");
        }
    }

    #[test]
    fn a_request_queues_once_and_loads_start_newest_first_within_the_limit() {
        let mut cache = ThumbCache::<u8>::default();
        for i in 0..6 {
            assert_eq!(cache.request(&key(&format!("{i}.png"), 1)), None);
        }
        assert_eq!(
            cache.request(&key("0.png", 1)),
            None,
            "drawn again: front of the line"
        );
        let started = cache.start_loads();
        assert_eq!(started.len(), CONCURRENT_LOADS);
        assert_eq!(started[0], key("0.png", 1));
        assert_eq!(started[1], key("5.png", 1));
        assert!(cache.start_loads().is_empty(), "at the limit");
        cache.finish(started[0].clone(), Some(7));
        assert_eq!(cache.request(&key("0.png", 1)), Some(7));
        assert_eq!(cache.start_loads().len(), 1, "a freed slot starts the next");
    }

    #[test]
    fn an_edit_gives_a_new_key_so_the_old_bitmap_is_never_shown_for_it() {
        let mut cache = ThumbCache::<u8>::default();
        cache.request(&key("a.png", 1));
        let k = cache.start_loads().remove(0);
        cache.finish(k, Some(1));
        assert_eq!(cache.request(&key("a.png", 1)), Some(1));
        assert_eq!(
            cache.request(&key("a.png", 2)),
            None,
            "the edited file loads again"
        );
    }

    #[test]
    fn failures_stick_and_are_not_retried() {
        let mut cache = ThumbCache::<u8>::default();
        cache.request(&key("bad.png", 1));
        let k = cache.start_loads().remove(0);
        cache.finish(k.clone(), None);
        assert_eq!(cache.request(&k), None);
        assert!(cache.start_loads().is_empty());
        assert_eq!(cache.slot(&k), Some(&Slot::Failed));
    }

    #[test]
    fn the_queue_drops_the_oldest_requests_past_its_limit() {
        let mut cache = ThumbCache::<u8>::default();
        for i in 0..QUEUE_LIMIT + 10 {
            cache.request(&key(&format!("{i}.png"), 1));
        }
        assert_eq!(cache.queued(), QUEUE_LIMIT);
        assert_eq!(
            cache.slot(&key("0.png", 1)),
            None,
            "dropped, so it can queue again"
        );
    }

    #[test]
    fn settled_entries_are_bounded_least_recent_first() {
        let mut cache = ThumbCache::<usize>::default();
        let mut evicted = Vec::new();
        for i in 0..CAPACITY + 5 {
            let k = key(&format!("{i}.png"), 1);
            cache.request(&k);
            for started in cache.start_loads() {
                evicted.extend(cache.finish(started, Some(i)));
            }
        }
        assert_eq!(evicted, [0, 1, 2, 3, 4], "evicted bitmaps are handed back");
        assert_eq!(cache.slot(&key("0.png", 1)), None);
        assert!(matches!(
            cache.slot(&key(&format!("{}.png", CAPACITY + 4), 1)),
            Some(Slot::Ready(_))
        ));
    }

    #[test]
    fn a_stale_finish_is_ignored() {
        let mut cache = ThumbCache::<u8>::default();
        cache.finish(key("never.png", 1), Some(1));
        assert_eq!(cache.slot(&key("never.png", 1)), None);
        assert_eq!(cache.loading(), 0);
    }
}
