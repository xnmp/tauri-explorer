//! Answers computed lazily as rows are drawn (`ImageResolutionCell`,
//! `EmptyFolderResolver`): one read per key while in flight, every asker
//! told when it lands, and answers nobody asks for any more let go of.

use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

enum Slot<V, W> {
    Pending(Vec<W>),
    /// The answer, and when it was last asked for.
    Ready(V, Instant),
}

/// What a row shows now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup<V> {
    Ready(V),
    /// Being read; the asker is told when it lands.
    Pending,
}

/// An answer asked for this recently is in use. A view that needs more
/// answers than the capacity at once (a folder sorted by Length asks for
/// every row's as it draws) keeps them all: letting one go would read it
/// again, redraw, and so let the next one go, without end.
const IN_USE: Duration = Duration::from_secs(60);

/// Answers by key: those in use, and up to `capacity` others. Reads in
/// flight are never let go of, so a waiter is always told.
pub struct LazyCache<K, V, W> {
    slots: HashMap<K, Slot<V, W>>,
    capacity: usize,
    /// The size past which answers no longer in use go.
    sweep_at: usize,
}

impl<K: Hash + Eq + Clone, V: Clone, W: PartialEq> LazyCache<K, V, W> {
    pub fn new(capacity: usize) -> Self {
        Self {
            slots: HashMap::new(),
            capacity,
            sweep_at: capacity,
        }
    }

    /// The answer for `key`, or `Pending` with `waiter` recorded. The flag
    /// is true when this call started the read: the caller must run it and
    /// then call [`Self::finish`].
    pub fn request(&mut self, key: &K, waiter: W, now: Instant) -> (Lookup<V>, bool) {
        match self.slots.get_mut(key) {
            Some(Slot::Ready(value, asked)) => {
                *asked = now;
                (Lookup::Ready(value.clone()), false)
            }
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

    /// The answer for `key` if known, without asking.
    pub fn peek(&self, key: &K) -> Option<V> {
        match self.slots.get(key) {
            Some(Slot::Ready(v, _)) => Some(v.clone()),
            _ => None,
        }
    }

    /// Records a finished read and returns whom to tell.
    pub fn finish(&mut self, key: K, value: V, now: Instant) -> Vec<W> {
        let waiters = match self.slots.insert(key, Slot::Ready(value, now)) {
            Some(Slot::Pending(w)) => w,
            _ => Vec::new(),
        };
        if self.slots.len() > self.sweep_at {
            self.slots.retain(|_, slot| match slot {
                Slot::Pending(_) => true,
                Slot::Ready(_, asked) => now.duration_since(*asked) < IN_USE,
            });
            self.sweep_at = self.capacity.max(self.slots.len() * 2);
        }
        waiters
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Asks for every key as `viewer` at `now`; the ones that started a read.
    fn ask(cache: &mut LazyCache<u32, u32, u8>, keys: &[u32], now: Instant) -> Vec<u32> {
        let started = |k: &&u32| cache.request(k, 1, now).1;
        keys.iter().filter(started).copied().collect()
    }

    #[test]
    fn one_read_per_key_and_every_waiter_is_told() {
        let now = Instant::now();
        let mut cache: LazyCache<u32, u32, u8> = LazyCache::new(8);
        assert_eq!(cache.request(&7, 1, now), (Lookup::Pending, true));
        assert_eq!(cache.request(&7, 2, now), (Lookup::Pending, false));
        assert_eq!(cache.request(&7, 2, now), (Lookup::Pending, false));
        assert_eq!(cache.peek(&7), None);
        assert_eq!(cache.finish(7, 70, now), vec![1, 2]);
        assert_eq!(cache.request(&7, 3, now), (Lookup::Ready(70), false));
        assert_eq!(cache.peek(&7), Some(70));
    }

    #[test]
    fn a_view_that_needs_more_than_the_capacity_reads_each_answer_once() {
        let start = Instant::now();
        let mut cache = LazyCache::new(3);
        let keys: Vec<u32> = (0..50).collect();
        let reads = ask(&mut cache, &keys, start);
        assert_eq!(reads, keys);
        // Slow reads, each landing followed by a redraw that asks for all.
        for (i, key) in reads.into_iter().enumerate() {
            let now = start + Duration::from_secs(10 * i as u64);
            cache.finish(key, key, now);
            assert!(ask(&mut cache, &keys, now).is_empty(), "read {i}");
        }
    }

    #[test]
    fn answers_no_longer_asked_for_go_but_reads_in_flight_stay() {
        let start = Instant::now();
        let mut cache = LazyCache::new(3);
        assert_eq!(ask(&mut cache, &[100], start), [100], "in flight");
        for key in ask(&mut cache, &[0, 1], start) {
            cache.finish(key, key, start);
        }
        let later = start + IN_USE;
        assert!(ask(&mut cache, &[1], later).is_empty(), "still kept");
        ask(&mut cache, &[2], later);
        cache.finish(2, 2, later);
        assert_eq!(ask(&mut cache, &[0, 1, 2, 100], later), [0], "only 0 went");
        assert_eq!(cache.finish(100, 1, later), vec![1]);
    }
}
