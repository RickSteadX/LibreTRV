//! Byte-bounded least-recently-used cache of inflated archives.
//!
//! P4 caches every archive it touches without a bound (doc §1.6); here the budget bounds the bytes the
//! cache itself holds. Callers may keep `Bytes` handles past eviction, which keeps that one buffer
//! alive until they drop it.

use std::collections::{BTreeMap, HashMap};

use bytes::Bytes;
use serde::Serialize;

/// Counters of the inflated-archive cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct CacheStats {
    /// Configured budget in bytes.
    pub budget_bytes: u64,
    /// Bytes currently held.
    pub held_bytes: u64,
    /// Archives currently held.
    pub archives_held: u64,
    /// Lookups served from the cache.
    pub hits: u64,
    /// Lookups that had to inflate.
    pub misses: u64,
    /// Archives dropped to stay within the budget.
    pub evictions: u64,
    /// Archives larger than the whole budget, returned without being cached.
    pub oversize: u64,
}

#[derive(Debug)]
struct Slot {
    data: Bytes,
    stamp: u64,
}

/// LRU keyed by archive id; recency is a monotonic stamp, `order` maps stamps back to keys.
#[derive(Debug)]
pub(crate) struct ByteLru {
    budget: u64,
    held: u64,
    clock: u64,
    slots: HashMap<usize, Slot>,
    order: BTreeMap<u64, usize>,
    stats: CacheStats,
}

impl ByteLru {
    pub(crate) fn new(budget: u64) -> Self {
        Self {
            budget,
            held: 0,
            clock: 0,
            slots: HashMap::new(),
            order: BTreeMap::new(),
            stats: CacheStats {
                budget_bytes: budget,
                ..CacheStats::default()
            },
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    pub(crate) fn get(&mut self, key: usize) -> Option<Bytes> {
        let stamp = self.tick();
        let Some(slot) = self.slots.get_mut(&key) else {
            self.stats.misses += 1;
            return None;
        };
        self.order.remove(&slot.stamp);
        slot.stamp = stamp;
        self.order.insert(stamp, key);
        self.stats.hits += 1;
        Some(slot.data.clone())
    }

    pub(crate) fn insert(&mut self, key: usize, data: Bytes) {
        let len = data.len() as u64;
        if len > self.budget {
            self.stats.oversize += 1;
            return;
        }
        if let Some(old) = self.slots.remove(&key) {
            self.order.remove(&old.stamp);
            self.held -= old.data.len() as u64;
        }
        while self.held + len > self.budget {
            let Some((_, victim)) = self.order.pop_first() else {
                break;
            };
            if let Some(old) = self.slots.remove(&victim) {
                self.held -= old.data.len() as u64;
                self.stats.evictions += 1;
            }
        }
        let stamp = self.tick();
        self.order.insert(stamp, key);
        self.slots.insert(key, Slot { data, stamp });
        self.held += len;
    }

    pub(crate) fn stats(&self) -> CacheStats {
        CacheStats {
            held_bytes: self.held,
            archives_held: self.slots.len() as u64,
            ..self.stats
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buf(len: usize) -> Bytes {
        Bytes::from(vec![0u8; len])
    }

    #[test]
    fn evicts_least_recently_used_within_budget() {
        let mut lru = ByteLru::new(100);
        lru.insert(1, buf(40));
        lru.insert(2, buf(40));
        assert!(lru.get(1).is_some()); // 2 is now the oldest
        lru.insert(3, buf(40));
        assert!(lru.get(2).is_none());
        assert!(lru.get(1).is_some());
        assert!(lru.get(3).is_some());
        let stats = lru.stats();
        assert_eq!(
            (stats.held_bytes, stats.archives_held, stats.evictions),
            (80, 2, 1)
        );
        assert_eq!((stats.hits, stats.misses), (3, 1));
    }

    #[test]
    fn oversize_and_replacement() {
        let mut lru = ByteLru::new(100);
        lru.insert(1, buf(101));
        assert!(lru.get(1).is_none());
        lru.insert(1, buf(60));
        lru.insert(1, buf(70));
        let stats = lru.stats();
        assert_eq!(
            (
                stats.held_bytes,
                stats.archives_held,
                stats.oversize,
                stats.evictions
            ),
            (70, 1, 1, 0)
        );
        let mut none = ByteLru::new(0);
        none.insert(5, buf(1));
        assert!(none.get(5).is_none());
    }
}
