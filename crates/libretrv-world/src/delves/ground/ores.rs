//! Ores in the ground (D1b; gap-1-8 §5.5): nodes of kind 27 in a tier's dirt, their values the
//! depth band's set and the biome row's extras, their count a share of the dirt (0.05-0.13 %,
//! OBSERVED), each node 1-20 cells joined by face, edge or corner (OBSERVED); then 4-12 builders'
//! singles a tier (box, chest, vault by depth; OBSERVED). An ore cell carries no bits 27-28
//! (OBSERVED). A node or single starts a few cells into the dirt from the cave, its depth drawn by
//! `seed_depth` (OBSERVED: the capture's ores lie within 10 cells of the cave, a fifth of them
//! showing, none deeper; the caller's `draw`).

use std::collections::HashSet;

use serde::Deserialize;

use super::Dice;

/// dressing.yaml `ores`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct OreRules {
    pub kind: u16,
    pub host: u16,
    pub density: f64,
    pub node: [u32; 2],
    pub bands: Vec<Band>,
    pub singles: [u32; 2],
    pub builders: Vec<Band>,
    pub seed_depth: Vec<f64>,
}

/// A depth band and the ore values it holds.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Band {
    pub depth: [u32; 2],
    pub values: Vec<u32>,
}

/// A biome row's `ores`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct OreRow {
    #[serde(default)]
    pub extra: Vec<u32>,
    #[serde(default)]
    pub density: Option<f64>,
}

impl OreRules {
    /// The values a tier at `depth` draws its nodes from: its band's, then `row`'s extras.
    #[must_use]
    pub fn values(&self, depth: u32, row: &OreRow) -> Vec<u32> {
        let mut values: Vec<u32> = (self.bands.iter())
            .filter(|band| (band.depth[0]..=band.depth[1]).contains(&depth))
            .flat_map(|band| band.values.iter().copied())
            .collect();
        for &extra in &row.extra {
            if !values.contains(&extra) {
                values.push(extra);
            }
        }
        values
    }

    /// The builders' values a tier at `depth` may hold.
    #[must_use]
    pub fn builders(&self, depth: u32) -> Vec<u32> {
        (self.builders.iter())
            .filter(|band| (band.depth[0]..=band.depth[1]).contains(&depth))
            .flat_map(|band| band.values.iter().copied())
            .collect()
    }
}

/// The ore cells, `(cell, value)`, of a tier at `depth` over its `dirt` dirt cells, `draw`
/// giving one at random and `is_dirt` saying whether a cell is dirt.
#[must_use]
pub fn place(
    depth: u32,
    row: &OreRow,
    rules: &OreRules,
    dirt: usize,
    draw: &mut impl FnMut(&mut Dice) -> Option<[i32; 3]>,
    is_dirt: &impl Fn([i32; 3]) -> bool,
    dice: &mut Dice,
) -> Vec<([i32; 3], u32)> {
    let values = rules.values(depth, row);
    let mut taken: HashSet<[i32; 3]> = HashSet::new();
    let mut out = Vec::new();
    let density = row.density.unwrap_or(rules.density);
    // A count of cells: the conversion rounds a share of the dirt.
    let target = (dirt as f64 * density).round() as usize;
    let [low, high] = rules.node;
    let mut tries = 0;
    while !values.is_empty() && out.len() < target && tries < target * 4 + 16 {
        tries += 1;
        let Some(seed) = draw(dice) else {
            break;
        };
        if taken.contains(&seed) {
            continue;
        }
        let value = values[dice.below(values.len() as u64) as usize];
        let size = low + dice.below(u64::from(high.saturating_sub(low)) + 1) as u32;
        let mut node = vec![seed];
        taken.insert(seed);
        let mut k = 0;
        while (node.len() as u32) < size && k < node.len() * 26 {
            let from = node[dice.below(node.len() as u64) as usize];
            let d = dice.below(27) as i32;
            let next = [
                from[0] + d % 3 - 1,
                from[1] + d / 3 % 3 - 1,
                from[2] + d / 9 - 1,
            ];
            k += 1;
            if !taken.contains(&next) && is_dirt(next) {
                taken.insert(next);
                node.push(next);
            }
        }
        out.extend(node.into_iter().map(|p| (p, value)));
    }
    let builders = rules.builders(depth);
    if !builders.is_empty() && dirt > 0 {
        let [low, high] = rules.singles;
        let count = low + dice.below(u64::from(high.saturating_sub(low)) + 1) as u32;
        for _ in 0..count {
            let Some(at) = draw(dice) else {
                break;
            };
            if taken.insert(at) {
                out.push((at, builders[dice.below(builders.len() as u64) as usize]));
            }
        }
    }
    out
}
