//! What a loot item's tags hold (data/loot_tags.yaml; design section 4.1). The tables behind the
//! install's loot tags were the official server's (UNKNOWN), so each tag's rolls are the wiki's or
//! ours, each row saying which. Each roll is drawn on its own: its chance, then one loot piece of a
//! rarity between its two ([`crate::gear::roll`] at level 0, as a dungeon chest's) and its items,
//! each a count between its two. A roll may hold at one Shadow Tower difficulty alone, the loot
//! item's, since the vault's three items share their `shadowchest` tag (FACT). A Shadow Tower
//! wave's loot rolls the same way ([`LootTags::roll_each`], [`crate::tower::TowerData::drops`]),
//! and a dungeon chest's prefab's tags too. A roll that names its find's effect tells its finder
//! when it hits ([`Found`]).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::content::WorldContent;
use crate::data::DataError;
use crate::inventory::ItemData;
use crate::loot::ItemStack;
use crate::worldgen::mix;

/// One roll of a tag (module docs).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roll {
    /// The difficulty it holds at alone, by its index; any when left out.
    #[serde(default)]
    pub difficulty: Option<usize>,
    /// Its chance in percent.
    #[serde(default = "always")]
    pub chance: f32,
    /// The rarities its loot piece lies between; no piece when left out.
    #[serde(default, deserialize_with = "crate::data::rarities")]
    pub gear: Vec<i64>,
    /// Its items, each with the counts it lies between.
    #[serde(default)]
    pub items: BTreeMap<String, [u32; 2]>,
    /// What its finder is told when it hits; nothing when left out.
    #[serde(default)]
    pub found: Option<Found>,
}

/// What a find tells its finder's own client, which plays the particles and the sound and shows
/// the text ([`crate::WorldEvent::ItemFound`]).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Found {
    /// The particles' file.
    pub particles: String,
    /// The sound's event.
    pub sound: String,
    /// The text's key.
    pub text: String,
}

/// What rolls gave: the stacks, and what the rolls that hit tell their finder, in turn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawn {
    /// The stacks.
    pub items: Vec<ItemStack>,
    /// The finds' effects.
    pub found: Vec<Found>,
}

fn always() -> f32 {
    100.0
}

/// data/loot_tags.yaml, read: each tag's rolls.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LootTags(BTreeMap<String, Vec<Roll>>);

const LOOT_TAGS_YAML: &str = include_str!("../../../data/loot_tags.yaml");

impl LootTags {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the data's test reads it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<LootTags> =
            LazyLock::new(|| LootTags::parse(LOOT_TAGS_YAML).expect("built-in loot tags"));
        &BUILTIN
    }

    /// The tables of the file's text.
    ///
    /// # Errors
    ///
    /// A [`DataError`] for a text that does not parse.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        serde_norway::from_str(text).map_err(|error| DataError(format!("loot_tags.yaml: {error}")))
    }

    /// Every item its rolls name.
    pub fn items(&self) -> impl Iterator<Item = &str> {
        let rolls = self.0.values().flatten();
        rolls.flat_map(|roll| roll.items.keys().map(String::as_str))
    }

    /// What `tags` give a loot item of difficulty `difficulty`, drawn from `seed` (module docs):
    /// the tags' rolls in turn, a tag the file lacks giving nothing.
    #[must_use]
    pub fn roll(
        &self,
        tags: &[String],
        difficulty: usize,
        seed: u64,
        content: &WorldContent,
    ) -> Drawn {
        let rolls = tags.iter().filter_map(|tag| self.0.get(tag)).flatten();
        Self::roll_each(rolls, difficulty, seed, content)
    }

    /// What `rolls` give at difficulty `difficulty`, drawn from `seed` (module docs), in turn.
    #[must_use]
    pub fn roll_each<'a>(
        rolls: impl IntoIterator<Item = &'a Roll>,
        difficulty: usize,
        seed: u64,
        content: &WorldContent,
    ) -> Drawn {
        let mut state = mix(seed);
        let mut draw = |span: u64| {
            state = mix(state.wrapping_add(0x9E37_79B9_7F4A_7C15));
            state % span.max(1)
        };
        let rolls = rolls.into_iter();
        let rolls = rolls.filter(|roll| roll.difficulty.is_none_or(|only| only == difficulty));
        let mut drawn = Drawn::default();
        for roll in rolls {
            #[allow(clippy::cast_precision_loss)] // below 10,000
            if draw(10_000) as f32 >= roll.chance * 100.0 {
                continue;
            }
            drawn.found.extend(roll.found.clone());
            if let [low, high] = roll.gear[..] {
                let span = u64::try_from(high - low + 1).unwrap_or(1);
                let rarity = low + i64::try_from(draw(span)).unwrap_or(0);
                let (piece, seed) = (content.pick_piece(None, draw(u64::MAX)), draw(u64::MAX));
                let tuning = &content.data.tuning().gear;
                let rolled = piece
                    .and_then(|def| Some((def, crate::gear::roll(def, rarity, 0, seed, tuning)?)));
                let gear = rolled.map(|(def, gear)| {
                    ItemStack::new(def.path.clone(), 1).with_data(ItemData::Gear(gear))
                });
                drawn.items.extend(gear);
            }
            for (item, &[low, high]) in &roll.items {
                let count =
                    low + u32::try_from(draw(u64::from(high.saturating_sub(low)) + 1)).unwrap_or(0);
                drawn.items.push(ItemStack::new(item.clone(), count));
            }
        }
        drawn
    }
}
