//! What is worked out once for each hex of a layout and read by every thread after.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::Hex;

/// The hexes with a slot of their own: `q` and `r` within this many of the origin. A hex is some
/// 500 blocks wide, so they reach past every world's bounds.
const NEAR: i32 = 32;

/// The slots along each axis.
const EDGE: i32 = 2 * NEAR + 1;

/// The most hexes past the slots that are kept before they start anew.
const FAR: usize = 4_096;

/// A value per hex, made when it is first read. A hex near the origin is read without a lock,
/// since the ground reads its hex for every block column.
pub(crate) struct HexTable<T> {
    near: Box<[OnceLock<Box<T>>]>,
    far: Mutex<HashMap<Hex, Arc<T>>>,
}

impl<T> Default for HexTable<T> {
    fn default() -> Self {
        Self {
            near: (0..EDGE * EDGE).map(|_| OnceLock::new()).collect(),
            far: Mutex::default(),
        }
    }
}

impl<T> std::fmt::Debug for HexTable<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HexTable")
    }
}

impl<T> HexTable<T> {
    /// `read` of `hex`'s value, which `make` makes the first time. `make` must give the same value
    /// each time and must not read this hex's value itself.
    pub(crate) fn read<R>(
        &self,
        hex: Hex,
        make: impl FnOnce() -> T,
        read: impl FnOnce(&T) -> R,
    ) -> R {
        let along = |v: i32| (-NEAR..=NEAR).contains(&v).then(|| v + NEAR);
        if let (Some(q), Some(r)) = (along(hex.q), along(hex.r)) {
            // Both from 0 to the edge: the index lies within the slots.
            let slot = &self.near[(q * EDGE + r) as usize];
            return read(slot.get_or_init(|| Box::new(make())));
        }
        let lock = || self.far.lock().unwrap_or_else(PoisonError::into_inner);
        let found = lock().get(&hex).cloned();
        let value = found.unwrap_or_else(|| {
            let value = Arc::new(make());
            let mut far = lock();
            if far.len() >= FAR {
                far.clear();
            }
            far.insert(hex, Arc::clone(&value));
            value
        });
        read(&value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_made_once_a_hex() {
        let table = HexTable::default();
        let mut made = 0;
        for _ in 0..2 {
            for (q, r) in [(0, 0), (-32, 32), (33, 0), (0, -33), (400, 7)] {
                let make = || {
                    made += 1;
                    (q, r)
                };
                assert_eq!(table.read(Hex::new(q, r), make, |&v| v), (q, r));
            }
        }
        assert_eq!(made, 5);
    }
}
