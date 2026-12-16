//! What a slot holds: an item entity and its count.

use libretrv_content::tables::{Appearance, GemStatRange, GemTiers, Modifier, StatRoll};
use serde::{Deserialize, Serialize};

use super::DecayStatus;
use crate::events::EntityId;
use crate::gear::LEVEL_MAX;

/// An item a player holds: an entity of its own, made from its prefab with its own values
/// (docs/research/gear-inventory.md section 2.2). It keeps its id while it stays in its container;
/// a move to another container, a split and a pick-up make a new one (section 3.1).
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Its entity id, from the registry's counter ([`crate::EntityIds`]).
    pub id: EntityId,
    /// Its prefab path, relative to `prefabs/` and without the extension, as the item catalog
    /// names it ([`libretrv_content::tables::ItemCatalog`]).
    pub prefab: String,
    /// What it holds beyond its prefab's values.
    pub data: ItemData,
    /// Its player's Loot Collector lock, 0x62 field 22, when it is not the item's default
    /// (`crate::deconstruct::lock_default`); `None` for that default.
    pub locked: Option<bool>,
    /// The status of each of its prefab's decay rules, in their order (0x3B0 field 6,
    /// [`super::Inventory::decay`]); empty for an item that does not decay.
    pub decay: Vec<DecayStatus>,
}

impl Item {
    /// Whether `other` is the same item, so that their stacks may merge: the same prefab, not
    /// empty, as the client compares them (FACT, `FUN_140768410`), and the same values; never a
    /// caught fish ([`FishData`]).
    #[must_use]
    pub fn same_as(&self, prefab: &str, data: &ItemData) -> bool {
        let fish = matches!(data, ItemData::Fish(_));
        !fish && !self.prefab.is_empty() && self.prefab == prefab && self.data == *data
    }

    /// The same item under the id `id`: the clone a move between containers or a split makes
    /// (FACT, `FUN_1408c5e00`).
    #[must_use]
    pub fn clone_as(&self, id: EntityId) -> Self {
        Self { id, ..self.clone() }
    }
}

/// What an item holds beyond its prefab's values. The store keeps it as JSON, `{"gear": ...}`,
/// `{"gem": ...}`, `{"fish": ...}` or `{"upgraded": ...}` (`super::Inventory::fill`), a plain
/// item as nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)] // a player's few hundred slots: the size costs little
pub enum ItemData {
    /// Nothing: blocks, materials, consumables, collectables and every prefab's own gear.
    #[default]
    Plain,
    /// A piece of gear made with rolls of its own.
    Gear(GearData),
    /// A gem with rolls of its own.
    Gem(GemData),
    /// A caught fish's weight, size class and version ([`FishData`]).
    Fish(FishData),
    /// A reliquary's charge ([`ReliquaryData`]).
    Reliquary(ReliquaryData),
    /// A module's or geode companion's unlocked upgrades ([`Upgrades`]).
    Upgraded(Upgrades),
}

/// A reliquary's charge, 0x386 section 1 field 1, which a cave's tagged loot fills up to its
/// prefab's field 0 (`crate::geode::gather`; FACT the field, OBSERVED its rise, gap-1-10).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReliquaryData {
    /// The charge it holds.
    pub charge: u32,
}

/// The upgrades a module or a geode companion unlocked at the Module Forge or the Companion
/// Trainer: 0x370 field 1, in the order unlocked, its tree being its prefab's field 0 (FACT the
/// item prefabs; OBSERVED the hub's upgrade put the node in the item's field 1;
/// `crate::geode::stations`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Upgrades {
    /// The nodes unlocked, by id.
    pub nodes: Vec<String>,
}

/// A caught fish's catch data, 0x26E (FACT, the 103-457 exe: visitor `0x1408f0d70`, tooltip
/// `FUN_140389520`; `crate::fishing`). A fish holding it never stacks with another
/// ([`Item::same_as`]): each catch took a slot of its own (OBSERVED).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FishData {
    /// Field 0: the weight in hundredths of a pound (`$FishWeightFormat`, × 0.01).
    pub weight: i32,
    /// Field 1: the size class, 0 average, 1 trophy, 2 silver, 3 gold (`FUN_1407da9b0`).
    pub size: i32,
    /// Field 2: the version; 1 is current, any other shows "Fermented fish." (`FUN_1405d8360`).
    pub version: u32,
}

/// A rolled piece of gear (docs/research/gear-items.md section 2.1).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GearData {
    /// Its rarity, 0x62 field 9 (`libretrv_content::tables::item_rarity`).
    pub rarity: i64,
    /// Its level, 0x100 field 7.
    pub level: i64,
    /// How many secondary stats it has, 0x100 field 3 (`crate::gear::make`), which
    /// [`ItemData::settle`] counts for rows stored before it was kept.
    #[serde(default)]
    pub secondaries: i64,
    /// Its rolled stats, 0x100 field 8, each with its 0-star and 5-star values
    /// ([`GearData::restat`]).
    pub rolls: Vec<StatRoll>,
    /// The modifiers it gives while equipped, 0x82 field 1.
    pub stats: Vec<Modifier>,
    /// The look it was made with, 0x1BA field 0, when it is not its prefab's.
    pub look: Option<Appearance>,
    /// 1 for the official form of `rolls`; 0 in rows stored before it, whose values were the
    /// amounts at the piece's level ([`ItemData::settle`]).
    #[serde(default)]
    pub form: u8,
    /// Its own 0x100 field 1, added to its rarity's level requirement; `None` for its prefab's.
    #[serde(default)]
    pub level_requirement: Option<i64>,
    /// Its own 0x100 field 9, the particles of its aura; `None` for its prefab's.
    #[serde(default)]
    pub effects: Option<String>,
    /// Its own 0x100 field 10, its aura's collectable; `None` for its prefab's.
    #[serde(default)]
    pub aura: Option<String>,
    /// The rarity it was drawn at before Magic Find raised it, 0x62 field 17 (OBSERVED DW: 3 of
    /// 24 pieces, f17 below f9, water/gap-2-9 §7); `None` for a piece Magic Find did not raise,
    /// and one stored before it was kept, which send `rarity` there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_rarity: Option<i64>,
}

/// The value a level added to a roll of gear stored before the official form: a tenth of its
/// 0-star value (trvd's rule then, a value at level L its 0-star value × (10 + L)/10).
const LEGACY_LEVEL_GAIN: f64 = 0.1;

impl ItemData {
    /// Its own rarity, 0x62 field 9: a rolled piece's, or a gem's once it went up a tier; `None`
    /// for its prefab's.
    #[must_use]
    pub fn rarity(&self) -> Option<i64> {
        match self {
            Self::Gear(gear) => Some(gear.rarity),
            Self::Gem(gem) => gem.rarity,
            Self::Plain | Self::Fish(_) | Self::Reliquary(_) | Self::Upgraded(_) => None,
        }
    }

    /// Its rarity before Magic Find, 0x62 field 17: a raised piece's drawn rarity
    /// ([`GearData::base_rarity`]); `None` for one its own rarity is.
    #[must_use]
    pub fn base_rarity(&self) -> Option<i64> {
        match self {
            Self::Gear(gear) => gear.base_rarity,
            _ => None,
        }
    }

    /// The upgrades unlocked on it: an upgraded item's nodes, none for any other.
    #[must_use]
    pub fn upgrades(&self) -> &[String] {
        match self {
            Self::Upgraded(upgrades) => &upgrades.nodes,
            _ => &[],
        }
    }

    /// Its own look, a rolled piece's style, which is what it is to the player: the name its
    /// pick-up notice gives, the model the client draws and the style the Loot Collector
    /// collects; `None` for its prefab's.
    #[must_use]
    pub fn look(&self) -> Option<&libretrv_content::tables::Appearance> {
        match self {
            Self::Gear(gear) => gear.look.as_ref(),
            Self::Gem(_) | Self::Plain | Self::Fish(_) | Self::Reliquary(_) | Self::Upgraded(_) => {
                None
            }
        }
    }

    /// Puts values stored in an older form into the current one, keeping every amount: the
    /// store's loads run it on each item they read.
    pub fn settle(&mut self, tiers: &GemTiers) {
        let gear = match self {
            Self::Gear(gear) => gear,
            Self::Gem(gem) => {
                gem.settle(tiers);
                return;
            }
            Self::Plain | Self::Fish(_) | Self::Reliquary(_) | Self::Upgraded(_) => return,
        };
        gear.secondaries = i64::try_from(gear.rolls.len() - gear.leading()).unwrap_or_default();
        if gear.form == 0 {
            let at_level = 1.0 + gear.level.clamp(0, LEVEL_MAX) as f64 * LEGACY_LEVEL_GAIN;
            let at_top = 1.0 + LEVEL_MAX as f64 * LEGACY_LEVEL_GAIN;
            for roll in &mut gear.rolls {
                let value = f64::from(roll.value);
                roll.value = (value / at_level) as f32;
                roll.top = (value * at_top / at_level) as f32;
            }
            gear.form = 1;
        }
    }
}

/// A rolled gem (docs/research/gear-items.md section 5.2).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GemData {
    /// Its tier, 0x2D2 field 0.
    pub tier: i64,
    /// Its level, from 1 to its tier's highest, 0x2D2 field 4
    /// (`libretrv_content::tables::GemTiers`).
    pub level: i64,
    /// The modifiers it gives while socketed, 0x82 field 1.
    pub stats: Vec<Modifier>,
    /// The roll of each of `stats` with a range at its tier, 0x2D2 field 5's entries.
    #[serde(default)]
    pub rolls: Vec<GemRoll>,
    /// How many level steps each of `stats` took, in rows stored before `rolls` (none in older
    /// ones), which [`ItemData::settle`] turns into rolls.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<i64>,
    /// Its level-up karma, the int of its 0x2A4 entry "success" (FACT, `FUN_1406ec090`), once a
    /// try at its next level failed (`crate::forge`); `None` before, when it has no 0x2A4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub karma: Option<i64>,
    /// Its own rarity, 0x62 field 9, once it went up a tier (`crate::forge`); `None` for its
    /// prefab's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rarity: Option<i64>,
    /// Its Gem Gain, 0x2D2 field 10, by which its power rank is multiplied plus 1: what its
    /// owner's stats give it while it sits in the active class's slots, 0 elsewhere
    /// ([`crate::sockets::gem_gain`]). Derived at each rebuild of the gems' stats, never
    /// stored.
    #[serde(skip)]
    pub gain: f32,
}

impl GemData {
    /// The roll of `stat` with the operation `op`.
    #[must_use]
    pub fn roll(&self, stat: i64, op: i64) -> Option<&GemRoll> {
        self.rolls
            .iter()
            .find(|roll| roll.stat == stat && roll.op == op)
    }

    /// Rolls for a gem stored without them (ours): each stat with a range at its
    /// tier a fraction and its stored steps, more steps when its amount lies above that, no more
    /// than the tier's levels give ([`libretrv_content::tables::GemTier::most_steps`]), and the
    /// fraction that gives its amount, at least 0 and at most 1; an amount below its range rises
    /// to it, every other stays as stored. A stat whose amount lies past what those steps reach,
    /// or is not a number, stays an override with no roll, as one without a range.
    fn settle(&mut self, tiers: &GemTiers) {
        let Some(tier) = tiers.get(self.tier).filter(|_| self.rolls.is_empty()) else {
            return;
        };
        let most = tier.most_steps();
        for (at, stat) in self.stats.iter_mut().enumerate() {
            let Some(range) = tier.range(stat.stat, stat.op) else {
                continue;
            };
            let steps = self.steps.get(at).copied().unwrap_or_default();
            let steps = usize::try_from(steps).unwrap_or_default().min(most);
            let ups = std::iter::once(0.0).chain(std::iter::repeat_n(-1.0, steps));
            let Some(roll) = GemRoll::of(range, ups.collect()).fit(range, stat.amount, most) else {
                continue;
            };
            if stat.amount < roll.low {
                stat.amount = roll.value();
            }
            self.rolls.push(roll);
        }
        self.steps.clear();
    }
}

/// One stat of a gem in the official form (OBSERVED, every gem of the five goldens):
/// a fraction from 0 to 1 for each random roll of the stat, a range of the tier
/// each, and −1 for each level step, the tier's step each. Its value lies from `low` to `high`
/// as the fractions' mean.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GemRoll {
    /// The stat.
    pub stat: i64,
    /// The operation of its modifier.
    pub op: i64,
    /// Its fractions and steps, the entry's field 1.
    pub ups: Vec<f32>,
    /// Its value at fractions of 0, `StatRollInfo` field 8.
    pub low: f32,
    /// At fractions of 1, field 9.
    pub high: f32,
}

impl GemRoll {
    /// The roll of `range`'s stat with `ups`.
    #[must_use]
    pub fn of(range: &GemStatRange, ups: Vec<f32>) -> Self {
        let fractions = ups.iter().filter(|up| **up >= 0.0).count() as f32;
        let steps = ups.len() as f32 - fractions;
        Self {
            stat: range.stat,
            op: range.op,
            low: fractions * range.low + steps * range.step,
            high: fractions * range.high + steps * range.step,
            ups,
        }
    }

    /// How many fractions it has, the entry's field 5 (OBSERVED, 269 of 269 rolls).
    #[must_use]
    pub fn fractions(&self) -> usize {
        self.ups.iter().filter(|up| **up >= 0.0).count()
    }

    /// Its value.
    #[must_use]
    pub fn value(&self) -> f32 {
        let sum: f32 = self.ups.iter().filter(|up| **up >= 0.0).sum();
        let mean = sum / self.fractions().max(1) as f32;
        self.low + mean * (self.high - self.low)
    }

    /// This roll of `range` with the value `amount`: steps added while it lies above the range, no
    /// more than `most` in all, then each fraction set to give it, at least 0 and at most 1; `None`
    /// for an amount not finite or past what `most` steps reach.
    #[must_use]
    pub fn fit(mut self, range: &GemStatRange, amount: f32, most: usize) -> Option<Self> {
        if !amount.is_finite() {
            return None;
        }
        // A thousandth of a step for the f32s' noise.
        let noise = 1e-3 * range.step.max(0.0);
        if range.step > 0.0 && amount > self.high {
            let excess = ((amount - self.high) / range.step - 1e-3).ceil() as usize;
            let room = most.saturating_sub(self.ups.len() - self.fractions());
            self.ups.extend(std::iter::repeat_n(-1.0, excess.min(room)));
            self = Self::of(range, self.ups);
        }
        if amount > self.high + noise {
            return None;
        }
        let share = if self.high > self.low {
            ((amount - self.low) / (self.high - self.low)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        for up in self.ups.iter_mut().filter(|up| **up >= 0.0) {
            *up = share;
        }
        Some(self)
    }
}

/// A filled slot: an item and how many of it, at least 1 (FACT, `{f0: the item, f1: count}`,
/// docs/research/gear-inventory.md section 2.2).
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    /// The item.
    pub item: Item,
    /// How many.
    pub count: u32,
}
