//! Append-only index for one validated volume. The entry budget in walk()
//! is below u32::MAX. Only the small array of positions is resized. File
//! records never move, and a matching hash alone never establishes identity.
use std::hash::{BuildHasher, RandomState};

type Id = [u8; 16];
const PAGE: usize = 1024;

pub(super) struct Table<T> {
    records: Vec<Vec<(Id, T)>>,
    slots: Vec<u32>, // one-based, zero is empty
    hash: RandomState,
    len: usize,
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Self {
            records: Vec::new(),
            slots: Vec::new(),
            hash: RandomState::new(),
            len: 0,
        }
    }
}

impl<T> Table<T> {
    fn entry(&self, i: usize) -> &(Id, T) {
        &self.records[i / PAGE][i % PAGE]
    }
    // At most 3/4 full, with no removals. Stop at an empty slot or an
    // exact 128-bit match, including after a wrap around the array.
    fn slot(&self, key: &Id) -> usize {
        let mask = self.slots.len() - 1;
        let mut s = self.hash.hash_one(key) as usize & mask;
        while let Some(i) = self.slots[s].checked_sub(1) {
            if self.entry(i as usize).0 == *key {
                break;
            }
            s = (s + 1) & mask;
        }
        s
    }
    pub fn get(&self, key: &Id) -> Option<&T> {
        if self.len == 0 {
            return None;
        }
        let i = self.slots[self.slot(key)].checked_sub(1)?;
        Some(&self.entry(i as usize).1)
    }
    fn grow(&mut self) {
        let count = (self.slots.len() * 2).max(128);
        self.slots = vec![0; count];
        for (index, (id, _)) in self.records.iter().flatten().enumerate() {
            let s = self.slot(id);
            self.slots[s] = index as u32 + 1;
        }
    }
    /// Create one record if absent, otherwise return the original for
    /// hard-link and concurrent-change reconciliation.
    pub fn insert_or_existing(&mut self, key: Id, make: impl FnOnce() -> T) -> Option<&mut T> {
        if self.len >= self.slots.len() / 4 * 3 {
            self.grow();
        }
        let s = self.slot(&key);
        if let Some(i) = self.slots[s].checked_sub(1) {
            let index = i as usize;
            return Some(&mut self.records[index / PAGE][index % PAGE].1);
        }
        if self.len.is_multiple_of(PAGE) {
            self.records.push(Vec::with_capacity(PAGE));
        }
        self.records[self.len / PAGE].push((key, make()));
        self.len += 1;
        self.slots[s] = u32::try_from(self.len).expect("bounded by scan budget");
        None
    }
    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.records.iter().flatten().map(|(_, v)| v)
    }
    pub fn into_records(self) -> impl Iterator<Item = (Id, T)> {
        self.records.into_iter().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collisions_wrap_and_compare_the_entire_id() {
        let mut index = Table::default();
        index.grow();
        let keys: Vec<_> = (0..)
            .map(|n: u64| ((n as u128) << 64).to_le_bytes())
            .filter(|id| index.slot(id) == index.slots.len() - 1)
            .take(32)
            .collect();
        for (n, &key) in keys.iter().enumerate() {
            assert_eq!(index.insert_or_existing(key, || n), None);
        }
        for (n, &key) in keys.iter().enumerate().rev() {
            assert_eq!(index.get(&key), Some(&n));
            *index.insert_or_existing(key, || unreachable!()).unwrap() += 1;
        }
        assert_eq!(
            index.values().copied().sum::<usize>(),
            (1..=32).sum::<usize>()
        );
    }

    #[test]
    fn repeated_growth_preserves_hits_misses_and_duplicate_updates() {
        let mut index = Table::<u32>::default();
        assert!(index.get(&[0; 16]).is_none());
        let mut reference = std::collections::HashMap::<Id, u32>::new();
        for i in 0..500_000_u64 {
            let key = (((i * 65_537) % 301_003) as u128).to_be_bytes();
            if let Some(record) = index.insert_or_existing(key, || 1) {
                *record += 1;
            }
            *reference.entry(key).or_default() += 1;
            assert_eq!(index.get(&key), reference.get(&key));
        }
        assert!(index.get(&[255; 16]).is_none());
        assert_eq!(index.values().count(), reference.len());
        for (key, n) in index.into_records() {
            assert_eq!(reference.remove(&key), Some(n));
        }
        assert!(reference.is_empty());
    }
}
