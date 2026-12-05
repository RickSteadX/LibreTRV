//! What a loot item's tags hold (data/loot_tags.yaml). The tables behind the
//! install's loot tags were the official server's (UNKNOWN), so each tag's rolls are the wiki's or
//! ours, each row saying which. Each roll is drawn on its own: its chance, then its loot pieces
//! ([`RollAt::pieces`] of them, each of a rarity between its two, made at level 0 with a style by
//! [`crate::drops::piece`], and one its owner's class wears when the roll knows its owner, as a
//! chest's pieces), its items, each a count between its two (going up by its `step`), and its
//! gem boxes, a count between its two of data/loot.yaml's `gem_boxes` box for the zone level. A
//! roll may hold at one Shadow Tower difficulty alone, the loot item's, since the vault's three
//! items share their `shadowchest` tag (FACT), at some zone levels alone (`zones`; any when
//! left out, as gardening's rows), and in some biomes alone (`biomes`: a dungeon chest's biome,
//! as a recipe lair's recipe is its biome's). A Shadow Tower wave's loot rolls the same way
//! ([`LootTags::roll_each`], [`crate::tower::TowerData::drops`]), and a dungeon chest's prefab's
//! tags too. A roll that names its find's effect tells its finder when it hits ([`Found`]).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::content::WorldContent;
use crate::data::DataError;
use crate::gear::Wearer;
use crate::loot::ItemStack;
use crate::worldgen::mix;
use crate::worlds::{Biome, ZoneLevel};

/// One roll of a tag.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roll {
    /// The difficulty it holds at alone, by its index; any when left out.
    #[serde(default)]
    pub difficulty: Option<usize>,
    /// The lowest and highest zone level it holds at; any when left out.
    #[serde(default)]
    pub zones: Option<[u8; 2]>,
    /// The biomes it holds in alone, a dungeon chest's ([`RollAt::biome`]); any when left out.
    #[serde(default)]
    pub biomes: Vec<Biome>,
    /// Its chance in percent.
    #[serde(default = "always")]
    pub chance: f32,
    /// The rarities its loot piece lies between; no piece when left out.
    #[serde(default, deserialize_with = "crate::data::rarities")]
    pub gear: Vec<i64>,
    /// Its items, each with the counts it lies between.
    #[serde(default)]
    pub items: BTreeMap<String, [u32; 2]>,
    /// The step its items' counts go up by from their low (1 when left out).
    #[serde(default = "one")]
    pub step: u32,
    /// The counts of the zone level's gem box it lies between (loot.yaml `gem_boxes`); none when
    /// left out.
    #[serde(default)]
    pub gem_box: Option<[u32; 2]>,
    /// What its finder is told when it hits; nothing when left out.
    #[serde(default)]
    pub found: Option<Found>,
}

impl Roll {
    /// Its first fault: zones past the highest zone level, a gear row of other than two
    /// rarities, zones, rarities or counts whose low is above their high, or a step of 0 or one
    /// that does not reach an item's high from its low.
    pub(crate) fn fault(&self) -> Option<String> {
        let max = ZoneLevel::MAX.get();
        let step = self.step;
        let off_step = (self.items.iter()).find(|(_, [low, high])| {
            step == 0 || high.checked_sub(*low).is_some_and(|span| span % step != 0)
        });
        if let Some((item, [low, high])) = off_step {
            return Some(format!("{item}: a step of {step} from {low} misses {high}"));
        }
        if let Some([low, high]) = self.zones
            && high > max
        {
            return Some(format!("zones {low} to {high} go past {max}"));
        }
        let gear = match self.gear[..] {
            [] => None,
            [low, high] => Some(("gear", [low, high])),
            _ => return Some(format!("gear names {} rarities, not two", self.gear.len())),
        };
        let zones = self.zones.map(|zones| ("zones", zones.map(i64::from)));
        let items =
            (self.items.iter()).map(|(item, counts)| (item.as_str(), counts.map(i64::from)));
        let gem_box = self
            .gem_box
            .map(|counts| ("gem_box", counts.map(i64::from)));
        let mut spans = zones.into_iter().chain(gear).chain(items).chain(gem_box);
        let backwards = spans.find(|(_, [low, high])| low > high);
        backwards.map(|(what, [low, high])| format!("{what}: {low} is above {high}"))
    }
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
    /// The places in `items` of the gear pieces Magic Find raised ([`crate::drops`]), rising.
    pub raised: Vec<usize>,
}

fn always() -> f32 {
    100.0
}

fn one() -> u32 {
    1
}

/// Where rolls are drawn: the loot item's difficulty, the zone level, the biome of a dungeon
/// chest, how many loot pieces a roll's gear gives, and who wears them.
#[derive(Clone, Copy)]
pub struct RollAt<'a> {
    /// The Shadow Tower difficulty's index, Normal's (0) outside a run.
    pub difficulty: usize,
    /// The zone level.
    pub zone: u8,
    /// The biome of the dungeon whose chest broke; `None` for any other loot, where a roll of
    /// `biomes` holds nowhere.
    pub biome: Option<Biome>,
    /// The pieces a roll's gear gives: one, or a Shadow Tower vault's loot item's 0x4E f7.
    pub pieces: u32,
    /// What the owner's active class wears, its pieces' types ([`crate::drops::wears`]); any
    /// loot piece when `None`.
    pub(crate) wearer: Option<&'a Wearer>,
}

impl RollAt<'_> {
    /// At `difficulty` and zone level `zone`, a roll's gear one piece of any loot item.
    #[must_use]
    pub fn new(difficulty: usize, zone: u8) -> Self {
        Self {
            difficulty,
            zone,
            biome: None,
            pieces: 1,
            wearer: None,
        }
    }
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
    /// A [`DataError`] for a text that does not parse, or a roll whose zones go past the highest
    /// zone level, whose gear names other than two rarities, or whose zones, rarities or counts
    /// have their low above their high.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        let tags: Self = serde_norway::from_str(text)
            .map_err(|error| DataError(format!("loot_tags.yaml: {error}")))?;
        let mut faults = (tags.0.iter()).flat_map(|(tag, rolls)| {
            let faults = rolls.iter().filter_map(Roll::fault);
            faults.map(move |fault| DataError(format!("loot_tags.yaml: {tag}: {fault}")))
        });
        faults.next().map_or(Ok(tags), Err)
    }

    /// Every item its rolls name.
    pub fn items(&self) -> impl Iterator<Item = &str> {
        let rolls = self.0.values().flatten();
        rolls.flat_map(|roll| roll.items.keys().map(String::as_str))
    }

    /// The rolls of `tag`; none for a tag the file lacks.
    #[must_use]
    pub fn rolls(&self, tag: &str) -> &[Roll] {
        self.0.get(tag).map_or(&[], Vec::as_slice)
    }

    /// What `tags` give `at`, drawn from `seed`: the tags' rolls in turn, a tag the
    /// file lacks giving nothing.
    #[must_use]
    pub fn roll(
        &self,
        tags: &[String],
        at: RollAt<'_>,
        seed: u64,
        content: &WorldContent,
    ) -> Drawn {
        let rolls = tags.iter().flat_map(|tag| self.rolls(tag));
        Self::roll_each(rolls, at, seed, content)
    }

    /// What `rolls` give `at`, drawn from `seed`, in turn.
    #[must_use]
    pub fn roll_each<'a>(
        rolls: impl IntoIterator<Item = &'a Roll>,
        at: RollAt<'_>,
        seed: u64,
        content: &WorldContent,
    ) -> Drawn {
        let mut state = mix(seed);
        let mut draw = |span: u64| {
            state = mix(state.wrapping_add(0x9E37_79B9_7F4A_7C15));
            state % span.max(1)
        };
        let rolls = rolls.into_iter();
        let holds = |roll: &&Roll| {
            roll.difficulty.is_none_or(|only| only == at.difficulty)
                && roll
                    .zones
                    .is_none_or(|[low, high]| (low..=high).contains(&at.zone))
                && (roll.biomes.is_empty()
                    || at.biome.is_some_and(|biome| roll.biomes.contains(&biome)))
        };
        let rolls = rolls.filter(holds);
        let mut drawn = Drawn::default();
        for roll in rolls {
            if draw(10_000) as f32 >= roll.chance * 100.0 {
                continue;
            }
            drawn.found.extend(roll.found.clone());
            if let [low, high] = roll.gear[..] {
                for _ in 0..at.pieces {
                    let span = u64::try_from(high - low + 1).unwrap_or(1);
                    let rarity = low + i64::try_from(draw(span)).unwrap_or(0);
                    let (pick, seed) = (draw(u64::MAX), draw(u64::MAX));
                    let def = match at.wearer {
                        Some(wearer) => content.pick_piece_of(crate::drops::wears(wearer), pick),
                        None => content.pick_piece(None, pick),
                    };
                    let from = crate::drops::LookFrom::Fell {
                        drawn: rarity,
                        biome: at.biome,
                    };
                    let piece = def
                        .and_then(|def| crate::drops::piece(content, def, (rarity, 0), from, seed));
                    drawn.items.extend(piece);
                }
            }
            for (item, &[low, high]) in &roll.items {
                let steps = between(&mut draw, [0, (high - low) / roll.step]);
                drawn
                    .items
                    .push(ItemStack::new(item, low + steps * roll.step));
            }
            let gem_box = content.data.loot().gem_boxes.get(&at.zone);
            if let (Some(counts), Some(gem_box)) = (roll.gem_box, gem_box) {
                let count = between(&mut draw, counts);
                let gem_box = format!("item/lootbox/gems/{gem_box}");
                drawn
                    .items
                    .extend((count > 0).then(|| ItemStack::new(gem_box, count)));
            }
        }
        drawn
    }
}

/// A count from `low` to `high`, drawn with `draw`.
fn between(draw: &mut impl FnMut(u64) -> u64, [low, high]: [u32; 2]) -> u32 {
    low + u32::try_from(draw(u64::from(high.saturating_sub(low)) + 1)).unwrap_or(0)
}
