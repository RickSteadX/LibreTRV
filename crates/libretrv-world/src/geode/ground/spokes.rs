//! The spokes (G3, gap-2-7 §3): three tier-1 arms out of the entrance by −x, −z and +x that never
//! step against their heading, `length` rooms long (ours: the capture saw at least 10, every one
//! clipped), each with one unsigned fork at `fork` (ours: one seen) and signed branches at the
//! pooled rate.

use serde::Deserialize;

use super::CaveData;
use super::branches;
use super::walk::{self, Layout, Role};
use crate::delves::ground::Dice;

/// cave_x.yaml `spokes`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct SpokeData {
    pub headings: Vec<String>,
    pub length: [u32; 2],
    pub fork: f64,
    pub branches: f64,
    pub src: String,
}

/// Lays the spokes out of the entrance (room 0), then their forks and branches.
pub fn lay(layout: &mut Layout, data: &CaveData, dice: &mut Dice) {
    let rule = &data.spokes;
    let mut spokes = Vec::new();
    for heading in rule.headings.iter().filter_map(|key| walk::step_of(key)) {
        let [low, high] = rule.length;
        let length = low + dice.below(u64::from(high.saturating_sub(low)) + 1) as u32;
        if let Some(rooms) = walk::arm(
            layout,
            data,
            0,
            heading,
            length,
            Role::Spoke,
            1,
            false,
            dice,
        ) {
            spokes.push(rooms);
        }
    }
    for rooms in spokes {
        // The rooms an arm may leave from: every room but the end.
        let inner = &rooms[..rooms.len().saturating_sub(1)];
        if inner.is_empty() {
            continue;
        }
        if dice.unit() < rule.fork {
            let from = inner[dice.below(inner.len() as u64) as usize];
            branches::grow(layout, data, from, Role::Spoke, false, dice);
        }
        if dice.unit() < rule.branches {
            let from = inner[dice.below(inner.len() as u64) as usize];
            branches::grow(layout, data, from, Role::Branch, true, dice);
        }
    }
}
