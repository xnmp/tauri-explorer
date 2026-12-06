//! The Details Resolution column's lazy metadata (`domain/image-resolution.ts`,
//! `state/image-resolution.ts`, #994): which entries ask, how the answer
//! reads, and the per-content-version cache that keeps each file to one
//! header read. The read itself is `explorer_platform::files::image_resolution`
//! (header-only, four shared slots, at most 1 MiB), never a thumbnail size.

use std::collections::{HashMap, VecDeque};

/// `supportsImageResolution`: the formats the platform reads headers of.
pub fn supported(name: &str) -> bool {
    matches!(
        crate::domain::file_types::extension(name).as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
    )
}

/// `formatImageResolution`: "W × H px", or the empty-cell dash.
pub fn format(value: Option<(u32, u32)>) -> String {
    match value {
        Some((w, h)) if w > 0 && h > 0 => format!("{w} \u{d7} {h} px"),
        _ => "\u{2014}".to_string(),
    }
}

/// One file at one content version: an edit (modified time to the
/// nanosecond, or size) asks again (#2046's sub-second versions).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    pub path: String,
    pub version: (Option<i64>, u32, u64),
}

enum Slot<W> {
    Pending(Vec<W>),
    Ready(Option<(u32, u32)>),
}

/// What a row shows now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup {
    /// Read, with its answer (`None`: not a readable image).
    Ready(Option<(u32, u32)>),
    /// Being read; the asker is told when it lands.
    Pending,
}

/// Answers by key, at most `capacity` of them (oldest first out). Reads in
/// flight are never evicted, so a waiter is always told.
pub struct Cache<W> {
    slots: HashMap<Key, Slot<W>>,
    ready: VecDeque<Key>,
    capacity: usize,
}

impl<W: PartialEq> Cache<W> {
    pub fn new(capacity: usize) -> Self {
        Self {
            slots: HashMap::new(),
            ready: VecDeque::new(),
            capacity: capacity.max(1),
        }
    }

    /// The answer for `key`, or `Pending` with `waiter` recorded. The flag
    /// is true when this call started the read: the caller must run it and
    /// then call [`Self::finish`].
    pub fn request(&mut self, key: &Key, waiter: W) -> (Lookup, bool) {
        match self.slots.get_mut(key) {
            Some(Slot::Ready(value)) => (Lookup::Ready(*value), false),
            Some(Slot::Pending(waiters)) => {
                if !waiters.contains(&waiter) {
                    waiters.push(waiter);
                }
                (Lookup::Pending, false)
            }
            None => {
                self.slots.insert(key.clone(), Slot::Pending(vec![waiter]));
                (Lookup::Pending, true)
            }
        }
    }

    /// Records a finished read and returns whom to tell.
    pub fn finish(&mut self, key: Key, value: Option<(u32, u32)>) -> Vec<W> {
        let waiters = match self.slots.insert(key.clone(), Slot::Ready(value)) {
            Some(Slot::Pending(w)) => w,
            _ => Vec::new(),
        };
        self.ready.retain(|k| *k != key);
        self.ready.push_back(key);
        while self.ready.len() > self.capacity {
            if let Some(old) = self.ready.pop_front() {
                self.slots.remove(&old);
            }
        }
        waiters
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(path: &str, mtime: i64) -> Key {
        Key {
            path: path.into(),
            version: (Some(mtime), 0, 10),
        }
    }

    #[test]
    fn only_header_readable_formats_ask() {
        for name in ["a.png", "b.JPG", "c.jpeg", "d.gif", "e.webp", "f.bmp"] {
            assert!(supported(name), "{name}");
        }
        for name in ["a.svg", "b.avif", "c.txt", "png", ".png", "noext"] {
            assert!(!supported(name), "{name}");
        }
    }

    #[test]
    fn answers_read_like_the_webview() {
        assert_eq!(format(Some((1500, 1000))), "1500 \u{d7} 1000 px");
        assert_eq!(format(None), "\u{2014}");
        assert_eq!(format(Some((0, 10))), "\u{2014}", "malformed header");
    }

    #[test]
    fn one_read_per_version_and_every_waiter_is_told() {
        let mut cache: Cache<u32> = Cache::new(8);
        let k = key("/a.png", 1);
        assert_eq!(cache.request(&k, 1), (Lookup::Pending, true));
        assert_eq!(cache.request(&k, 2), (Lookup::Pending, false), "no second read");
        assert_eq!(cache.request(&k, 2), (Lookup::Pending, false));
        assert_eq!(cache.finish(k.clone(), Some((4, 5))), vec![1, 2]);
        assert_eq!(cache.request(&k, 3), (Lookup::Ready(Some((4, 5))), false));
        let edited = key("/a.png", 2);
        assert_eq!(cache.request(&edited, 3), (Lookup::Pending, true), "an edit reads again");
    }

    #[test]
    fn the_oldest_answers_leave_first_but_reads_in_flight_stay() {
        let mut cache: Cache<u32> = Cache::new(2);
        let pending = key("/p.png", 0);
        cache.request(&pending, 9);
        for i in 0..5 {
            let k = key(&format!("/{i}.png"), 0);
            cache.request(&k, 1);
            cache.finish(k, None);
        }
        assert_eq!(cache.len(), 3, "two answers and the read in flight");
        assert!(cache.request(&key("/0.png", 0), 1).1, "evicted: reads again");
        assert_eq!(cache.finish(pending, None), vec![9]);
    }
}
