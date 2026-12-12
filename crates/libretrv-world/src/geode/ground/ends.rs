//! The ends (G3, gap-2-7 §5-6): an arm's last room takes a one-exit kit whose exit faces back along
//! the step into it (`south_` after a side step, `up_` after −y, `down_` after +y), its class
//! drawn by `kits` among the classes with a kit that fits, the kit then uniform; each end holds
//! one hoard by `hoards`, and from tier `egg.from_tier` a bronze egg at `egg.chance` (INFERRED).

use std::collections::BTreeMap;

use serde::Deserialize;

use super::CaveData;
use crate::delves::ground::Dice;
use crate::delves::ground::templates::Face;

/// cave_x.yaml `ends`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct EndsData {
    pub kits: BTreeMap<String, f64>,
    pub lairs: Vec<String>,
    pub hoards: BTreeMap<String, f64>,
    pub egg: Egg,
    pub src: String,
}

/// An end's egg.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Egg {
    pub prefab: String,
    pub from_tier: u8,
    pub chance: f64,
}

/// cave_x.yaml `hoard`: what each hoard lays. A plant hoard lays, by tier, `plant_counts` (each
/// plant's count over the room's quota) where the cave gives them, else `plants` split by the
/// tier row's mix.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct HoardData {
    pub crystals: Crystals,
    pub ore: [u32; 2],
    #[serde(default)]
    pub plants: Vec<u32>,
    #[serde(default)]
    pub plant_counts: Vec<BTreeMap<String, u32>>,
    pub src: String,
}

/// A crystal hoard: its coins and their prefabs' shares.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Crystals {
    pub count: [u32; 2],
    pub prefabs: BTreeMap<String, f64>,
}

/// An end's hoard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hoard {
    /// Ore nodes.
    Ore,
    /// Crystal coins.
    Crystals,
    /// Plants.
    Plants,
}

/// What an end holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndDraw {
    /// Its hoard.
    pub hoard: Option<Hoard>,
    /// Whether it holds an egg.
    pub egg: bool,
}

/// The kit of an end entered by `step`, among `names` (the cave's kits without their
/// `cave_<x>_` prefix, each with its faces); `listed` narrows the choice to those names (the
/// main path's last room).
pub fn kit<'a>(
    data: &CaveData,
    names: &[(&'a str, &[Face])],
    step: Face,
    listed: &[String],
    dice: &mut Dice,
) -> Option<&'a str> {
    // One exit, turned onto the face back: any side face onto a side, up and down as they are.
    let back = step.opposite();
    let fits = |faces: &[Face]| match faces {
        [face] => *face == back || face.is_side() && back.is_side(),
        _ => false,
    };
    let fitting: Vec<&'a str> = (names.iter())
        .filter(|(_, faces)| fits(faces))
        .map(|&(name, _)| name)
        .collect();
    if !listed.is_empty() {
        let listed: Vec<&'a str> = (fitting.iter().copied())
            .filter(|name| listed.iter().any(|l| l == name))
            .collect();
        return pick(&listed, dice);
    }
    let class = |name: &str| {
        if data.ends.lairs.iter().any(|lair| lair == name) {
            Some("lair")
        } else if name.contains("deadend") {
            Some("deadend")
        } else {
            data.ends
                .kits
                .keys()
                .find(|k| *k == name)
                .map(String::as_str)
        }
    };
    let classes: Vec<(&str, f64)> = (data.ends.kits.iter())
        .filter(|(class_name, _)| fitting.iter().any(|name| class(name) == Some(class_name)))
        .map(|(class_name, &weight)| (class_name.as_str(), weight))
        .collect();
    let chosen = classes[dice.weighted(&classes)?].0;
    let kits: Vec<&'a str> = (fitting.iter().copied())
        .filter(|name| class(name) == Some(chosen))
        .collect();
    pick(&kits, dice)
}

/// One of `items`, uniform.
fn pick<'a>(items: &[&'a str], dice: &mut Dice) -> Option<&'a str> {
    (!items.is_empty()).then(|| items[dice.below(items.len() as u64) as usize])
}

/// What an end of tier `tier` holds.
pub fn draw(data: &CaveData, tier: u8, dice: &mut Dice) -> EndDraw {
    let hoards: Vec<(Hoard, f64)> = (data.ends.hoards.iter())
        .filter_map(|(name, &weight)| {
            let hoard = match name.as_str() {
                "ore" => Hoard::Ore,
                "crystals" => Hoard::Crystals,
                "plants" => Hoard::Plants,
                _ => return None,
            };
            Some((hoard, weight))
        })
        .collect();
    let hoard = dice.weighted(&hoards).map(|k| hoards[k].0);
    let egg = tier >= data.ends.egg.from_tier && dice.unit() < data.ends.egg.chance;
    EndDraw { hoard, egg }
}
