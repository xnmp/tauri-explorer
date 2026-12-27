//! Finds a listing's entry by name: a hash table of entry indices whose
//! names stay in the arena, so 100k entries cost one allocation instead of a
//! `String` each.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;

const EMPTY: u32 = u32::MAX;

#[derive(Debug, Clone)]
pub(crate) struct NameIndex {
    /// Open addressing, at most half full, so every probe ends.
    slots: Box<[u32]>,
    hasher: RandomState,
}

impl NameIndex {
    /// Indexes entries `0..len`, each under the bytes `name` gives for it.
    pub fn build<'a>(len: usize, name: impl Fn(u32) -> &'a [u8]) -> Self {
        let mut index = Self {
            slots: vec![EMPTY; (len * 2).next_power_of_two().max(2)].into_boxed_slice(),
            hasher: RandomState::new(),
        };
        for entry in 0..len as u32 {
            let free = index
                .probe(name(entry))
                .find(|&slot| index.slots[slot] == EMPTY)
                .expect("the table is at most half full");
            index.slots[free] = entry;
        }
        index
    }

    /// The first entry called `wanted`; `name` as [`Self::build`] had it.
    pub fn find<'a>(&self, wanted: &[u8], name: impl Fn(u32) -> &'a [u8]) -> Option<u32> {
        self.probe(wanted)
            .map(|slot| self.slots[slot])
            .take_while(|&entry| entry != EMPTY)
            .find(|&entry| name(entry) == wanted)
    }

    pub fn memory_bytes(&self) -> usize {
        std::mem::size_of_val(&*self.slots)
    }

    /// Every slot, from the one `name` hashes to on.
    fn probe(&self, name: &[u8]) -> impl Iterator<Item = usize> {
        let mask = self.slots.len() - 1;
        let start = self.hasher.hash_one(name) as usize;
        (0..=mask).map(move |step| start.wrapping_add(step) & mask)
    }
}
