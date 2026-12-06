//! Answers computed lazily as rows are drawn (`ImageResolutionCell`,
//! `EmptyFolderResolver`): one read per key while in flight, every asker
//! told when it lands, and a bounded number of answers kept (oldest out).

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

enum Slot<V, W> {
    Pending(Vec<W>),
    Ready(V),
}

/// What a row shows now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup<V> {
    Ready(V),
    /// Being read; the asker is told when it lands.
    Pending,
}

/// Answers by key, at most `capacity` of them. Reads in flight are never
/// evicted, so a waiter is always told.
pub struct LazyCache<K, V, W> {
    slots: HashMap<K, Slot<V, W>>,
    ready: VecDeque<K>,
    capacity: usize,
}

impl<K: Hash + Eq + Clone, V: Clone, W: PartialEq> LazyCache<K, V, W> {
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
    pub fn request(&mut self, key: &K, waiter: W) -> (Lookup<V>, bool) {
        match self.slots.get_mut(key) {
            Some(Slot::Ready(value)) => (Lookup::Ready(value.clone()), false),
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
            Some(Slot::Ready(v)) => Some(v.clone()),
            _ => None,
        }
    }

    /// Records a finished read and returns whom to tell.
    pub fn finish(&mut self, key: K, value: V) -> Vec<W> {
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
