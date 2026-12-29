//! The one bounded cache: at most `max_entries` entries and `max_weight`
//! total weight, the least recently used evicted first. The newest entry
//! stays even when it alone is over the weight bound. What an operation lets
//! go of is returned, for the caller to release (GPU copies above all).

use std::hash::Hash;

use indexmap::IndexMap;

#[derive(Debug, Clone, PartialEq)]
pub struct WeightedLru<K: Hash + Eq, V> {
    /// Recency order: the last entry is the most recent.
    entries: IndexMap<K, (V, u64)>,
    max_entries: usize,
    max_weight: u64,
}

impl<K: Hash + Eq, V> WeightedLru<K, V> {
    pub fn new(max_entries: usize, max_weight: u64) -> Self {
        Self {
            entries: IndexMap::new(),
            max_entries: max_entries.max(1),
            max_weight,
        }
    }

    /// The entry for `key`, now the most recently used.
    pub fn get(&mut self, key: &K) -> Option<&mut V> {
        let i = self.entries.get_index_of(key)?;
        self.entries.move_index(i, self.entries.len() - 1);
        self.entries.last_mut().map(|(_, (value, _))| value)
    }

    /// The entry for `key`, not counted as a use.
    pub fn peek(&self, key: &K) -> Option<&V> {
        self.entries.get(key).map(|(value, _)| value)
    }

    /// Whether `key` has an entry (not counted as a use).
    pub fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// Stores `value` of `weight` as the most recent; returns the value it
    /// replaced and those it evicted.
    pub fn insert(&mut self, key: K, value: V, weight: u64) -> Vec<V> {
        let replaced = self.entries.shift_remove(&key).map(|(old, _)| old);
        self.entries.insert(key, (value, weight));
        replaced.into_iter().chain(self.past_bounds()).collect()
    }

    /// Weighs every entry again (`None` keeps its weight); returns the
    /// values evicted for it.
    pub fn reweigh(&mut self, weigh: impl Fn(&K, &V) -> Option<u64>) -> Vec<V> {
        for (key, (value, weight)) in &mut self.entries {
            *weight = weigh(key, value).unwrap_or(*weight);
        }
        self.past_bounds()
    }

    /// Removes the entries `drop` names; returns their values.
    pub fn remove_if(&mut self, drop: impl Fn(&K, &V) -> bool) -> Vec<V> {
        self.entries
            .extract_if(.., |key, (value, _)| drop(key, value))
            .map(|(_, (value, _))| value)
            .collect()
    }

    /// Removes everything, least recent first.
    pub fn clear(&mut self) -> Vec<V> {
        self.entries
            .drain(..)
            .map(|(_, (value, _))| value)
            .collect()
    }

    /// Every entry, least recent first.
    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.entries.iter().map(|(key, (value, _))| (key, value))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn weight(&self) -> u64 {
        self.entries
            .values()
            .fold(0, |sum, (_, weight)| sum.saturating_add(*weight))
    }

    fn past_bounds(&mut self) -> Vec<V> {
        self.shrink(self.max_entries, self.max_weight)
    }

    /// Evicts down to `max_entries` and `max_weight` this once, the newest
    /// entry excepted; returns the values evicted.
    pub fn shrink(&mut self, max_entries: usize, max_weight: u64) -> Vec<V> {
        let mut evicted = Vec::new();
        while self.entries.len() > max_entries
            || (self.entries.len() > 1 && self.weight() > max_weight)
        {
            evicted.extend(self.entries.shift_remove_index(0).map(|(_, (v, _))| v));
        }
        evicted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cache_keeps_the_recent_within_its_bounds() {
        let mut cache = WeightedLru::new(3, 100);
        assert!(cache.insert("a", 1, 10).is_empty());
        assert!(cache.insert("b", 2, 10).is_empty());
        assert!(cache.insert("c", 3, 10).is_empty());
        assert_eq!(cache.get(&"a"), Some(&mut 1));
        // Over the entry bound: `b` is the least recently used.
        assert_eq!(cache.insert("d", 4, 10), vec![2]);
        assert!(!cache.contains(&"b"));
        // Over the weight bound: the oldest go until it fits.
        assert_eq!(cache.insert("e", 5, 85), vec![3, 1]);
        assert_eq!(cache.weight(), 95);
        // A lone entry over the bound stays: it is the one on screen.
        assert_eq!(cache.insert("f", 6, 500), vec![4, 5]);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.get(&"f"), Some(&mut 6));
        // Replacing an entry hands the old value back.
        assert_eq!(cache.insert("f", 7, 1), vec![6]);
        assert_eq!(cache.weight(), 1);
    }

    #[test]
    fn a_new_weight_and_a_removal_hand_back_what_goes() {
        let mut cache = WeightedLru::new(9, 100);
        for (key, value) in [("a", 1), ("b", 2), ("c", 3)] {
            cache.insert(key, value, 10);
        }
        assert_eq!(cache.peek(&"a"), Some(&1), "a peek is not a use");
        assert_eq!(cache.reweigh(|k, _| (*k == "c").then_some(90)), vec![1]);
        assert_eq!(cache.remove_if(|_, v| *v == 2), vec![2]);
        assert_eq!(cache.clear(), vec![3]);
        assert_eq!((cache.is_empty(), cache.weight()), (true, 0));
    }
}
