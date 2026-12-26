//! A map that keeps the values read most recently within a count of them: a terrain's kept cell
//! classes (tuning.yaml's `caches.kept_class_columns`).

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};

/// Values by key, each with when it was last read. Reads take `&self`, so that they share a read
/// lock; a keep past the cap drops the least recently read first.
pub(crate) struct Kept<K, V> {
    entries: HashMap<K, (V, AtomicU64)>,
    clock: AtomicU64,
}

impl<K, V> Default for Kept<K, V> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            clock: AtomicU64::new(0),
        }
    }
}

impl<K: Eq + Hash, V> Kept<K, V> {
    /// The value kept under `key`, now the most recently read.
    pub(crate) fn get(&self, key: &K) -> Option<&V> {
        let (value, used) = self.entries.get(key)?;
        used.store(
            self.clock.fetch_add(1, Ordering::Relaxed),
            Ordering::Relaxed,
        );
        Some(value)
    }

    /// Whether a value is kept under `key`.
    pub(crate) fn contains_key(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// The value kept under `key`, `value` when none is. With a `cap`, a new key past it first
    /// drops the least recently read down to seven eighths of it, so that the work is spread.
    pub(crate) fn keep(&mut self, key: K, value: V, cap: Option<usize>) -> &V {
        if let Some(cap) = cap
            && self.entries.len() >= cap
            && !self.entries.contains_key(&key)
        {
            self.shrink_to(cap - cap.div_ceil(8));
        }
        let now = self.clock.fetch_add(1, Ordering::Relaxed);
        let entry = self.entries.entry(key);
        &entry.or_insert_with(|| (value, AtomicU64::new(now))).0
    }

    /// Takes the value kept under `key` away.
    pub(crate) fn take(&mut self, key: &K) -> Option<V> {
        Some(self.entries.remove(key)?.0)
    }

    /// Drops the least recently read until `keep` are left.
    fn shrink_to(&mut self, keep: usize) {
        let Some(drop) = self.entries.len().checked_sub(keep).filter(|&n| n > 0) else {
            return;
        };
        let mut stamps: Vec<u64> = (self.entries.values_mut())
            .map(|(_, used)| *used.get_mut())
            .collect();
        let (_, &mut cut, _) = stamps.select_nth_unstable(drop - 1);
        self.entries.retain(|_, (_, used)| *used.get_mut() > cut);
    }

    /// How many values are kept.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cap_evicts_least_recent() {
        let mut kept = Kept::default();
        for key in 0..8 {
            kept.keep(key, key * 10, Some(8));
        }
        // 0 is read last of the first eight; the ninth key drops the oldest down to 7 of 8.
        assert_eq!(kept.get(&0), Some(&0));
        assert_eq!(*kept.keep(8, 80, Some(8)), 80);
        assert_eq!(kept.len(), 8);
        assert!(!kept.contains_key(&1));
        assert!(kept.contains_key(&0) && kept.contains_key(&2));
        // A key already kept keeps its value, and no cap keeps everything.
        assert_eq!(*kept.keep(8, 0, Some(8)), 80);
        let mut all = Kept::default();
        (0..100).for_each(|key| _ = all.keep(key, (), None));
        assert_eq!(all.len(), 100);
    }
}
