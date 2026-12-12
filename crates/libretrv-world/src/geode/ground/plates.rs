//! The plates (G3, gap-2-7 §10, gap-1-5 §7): a kit's 65th layer spills into the next slot. Each
//! room write replaces its whole slot, so a plate survives when its room was written after the
//! room of the slot it spills into (INFERRED; about 47 % OBSERVED). The rooms are written in a
//! seeded shuffled order, the entrance after its −x and −z neighbours and before its +x and +z
//! ones (OBSERVED).

use super::walk::Layout;
use crate::delves::ground::Dice;
use crate::delves::ground::templates::Face;

/// Each room's place in the write order (a later room's plates cover an earlier one's slot).
#[must_use]
pub fn ranks(layout: &Layout, dice: &mut Dice) -> Vec<u32> {
    let keys: Vec<f64> = (0..layout.rooms.len()).map(|_| dice.unit()).collect();
    let entrance = layout.rooms.first().map(|room| room.slot);
    let mut order: Vec<(f64, usize)> = (layout.rooms.iter().enumerate())
        .map(|(k, room)| {
            let key = match entrance {
                _ if k == 0 => 0.5,
                Some(at) if is_next(at, room.slot, &[Face::W, Face::N]) => keys[k] * 0.5,
                Some(at) if is_next(at, room.slot, &[Face::E, Face::S]) => 0.5 + keys[k] * 0.5,
                _ => keys[k],
            };
            (key, k)
        })
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut ranks = vec![0; layout.rooms.len()];
    for (rank, (_, k)) in order.into_iter().enumerate() {
        ranks[k] = u32::try_from(rank).unwrap_or(u32::MAX);
    }
    ranks
}

/// Whether `slot` is one of `faces`' step from `at`.
fn is_next(at: [i32; 3], slot: [i32; 3], faces: &[Face]) -> bool {
    faces.iter().any(|face| {
        let d = face.step();
        [at[0] + d[0], at[1] + d[1], at[2] + d[2]] == slot
    })
}
