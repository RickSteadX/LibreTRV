//! The signed branches (G3, gap-2-7 §4): `per_tier` of them a tier, at junction rooms `junction`
//! of the tier's main path, `double` of the junctions taking two; each leaves by a side face by
//! the pooled face weights, runs `length` rooms by the pooled histogram (its end included) in its
//! junction's tier, and has the branch airlock on its junction face.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::CaveData;
use super::walk::{self, Airlock, Layout, Role};
use crate::delves::ground::Dice;
use crate::delves::ground::templates::Face;

/// cave_x.yaml `branches`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct BranchData {
    pub per_tier: [u32; 2],
    pub junction: [u32; 2],
    pub double: f64,
    pub faces: BTreeMap<String, f64>,
    pub length: BTreeMap<u32, f64>,
    pub src: String,
}

/// Lays each tier's branches off the main path.
pub fn lay(layout: &mut Layout, data: &CaveData, dice: &mut Dice) {
    let rule = &data.branches;
    let tiers = layout.planes.len() + 1;
    for tier in 1..=u8::try_from(tiers).unwrap_or(u8::MAX) {
        let path: Vec<usize> = (layout.main.iter().copied())
            .filter(|&k| layout.rooms[k].tier == tier && layout.rooms[k].role != Role::End)
            .collect();
        let [low, high] = rule.per_tier;
        let count = low + dice.below(u64::from(high.saturating_sub(low)) + 1) as u32;
        let [first, last] = rule.junction;
        let mut junctions: Vec<usize> = (first..=last)
            .filter_map(|n| path.get(usize::try_from(n).ok()?.checked_sub(1)?).copied())
            .collect();
        let mut laid = 0;
        while laid < count && !junctions.is_empty() {
            let from = junctions.swap_remove(dice.below(junctions.len() as u64) as usize);
            let two = laid + 2 <= count && dice.unit() < rule.double;
            for _ in 0..if two { 2 } else { 1 } {
                if grow(layout, data, from, Role::Branch, true, dice).is_some() {
                    laid += 1;
                }
            }
        }
    }
}

/// Grows an arm off room `from`: its first step a free side face by the face weights, its length
/// by the histogram, its rooms `role` in `from`'s tier; behind a sign and an airlock when
/// `signed`. `None` when no face is free.
pub fn grow(
    layout: &mut Layout,
    data: &CaveData,
    from: usize,
    role: Role,
    signed: bool,
    dice: &mut Dice,
) -> Option<Vec<usize>> {
    let rule = &data.branches;
    let tier = layout.rooms[from].tier;
    let [low, high] = layout.band(tier);
    let at = layout.rooms[from].slot;
    let faces: Vec<(Face, f64)> = (rule.faces.iter())
        .filter_map(|(key, &weight)| Some((walk::step_of(key)?, weight)))
        .filter(|&(face, _)| {
            let slot = walk::next(at, face);
            layout.open(slot) && (low..=high).contains(&slot[2])
        })
        .collect();
    let first = faces[dice.weighted(&faces)?].0;
    let lengths: Vec<(u32, f64)> = rule.length.iter().map(|(&n, &w)| (n, w)).collect();
    let length = dice.weighted(&lengths).map_or(1, |k| lengths[k].0);
    let rooms = walk::arm(layout, data, from, first, length, role, tier, signed, dice)?;
    if signed {
        layout.airlocks.push(Airlock {
            near: at,
            step: first,
            tier: None,
        });
    }
    Some(rooms)
}
