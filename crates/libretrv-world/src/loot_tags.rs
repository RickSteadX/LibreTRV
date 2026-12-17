//! What a loot item's tags hold (data/loot_tags.yaml). The tables behind the
//! install's loot tags were the official server's (UNKNOWN), so each tag's rolls are the wiki's or
//! ours, each row saying which. Each roll is drawn on its own: its chance, then its loot pieces
//! ([`RollAt::pieces`] of them, each of a rarity between its two, made at level 0 with a style by
//! [`crate::drops::piece`], and one its owner's class wears when the roll knows its owner, as a
//! chest's pieces), its items, each a count between its two (going up by its `step`), and its
//! gem boxes, a count between its two of data/loot.yaml's `gem_boxes` box for the zone level, a
//! gem world's own colour of it ([`RollAt::world`], OBSERVED the Drowned World's water boxes). A
//! roll may hold at one Shadow Tower difficulty alone, the loot item's, since the vault's three
//! items share their `shadowchest` tag (FACT), at some zone levels alone (`zones`; any when
//! left out, as gardening's rows), and in some biomes alone (`biomes`: a dungeon chest's biome,
//! as a recipe lair's recipe is its biome's, or the ground's where a mob fell, as the Drowned
//! World's world bosses' bundle), and in the worlds whose scenario lists its world table alone
//! (`table`, the Cursed Skylands' `LootTable_World_Curselands`). A Shadow Tower wave's loot rolls
//! the same way ([`LootTags::roll_each`], [`crate::tower::TowerData::drops`]), and a dungeon
//! chest's prefab's tags too. A roll that names its find's effect tells its finder when it hits
//! ([`Found`]). A roll may hold on some game weekdays alone (`days`, a Bonus Week's every day),
//! and at most so many times a game day for each player (`daily`, a Patron's its own most), which
//! only a chest's or a mob's loot counts ([`RollAt::finds`]): the Lustrous Gem Box's Wednesday
//! drop.
//!
//! The weekday Daily Bonus boosts the loot of play ([`RollAt::source`]: a mob's, a chest's, a
//! vault's, a wave's, a broken ore's or a plant's; never a box's, a piñata's, a craft's or a
//! catch's): each table the install names for a day on ([`RollAt::days`], FACT
//! `prefabs/loot/dailybonus` f4 and f7) gives data/loot.yaml's `daily_bonus` rows of that name
//! ([`DailyLoot`]), each a factor on the rolls that name its items, a Patron's
//! `1 + (f - 1) × patron` ([`RollAt::patron`]). A [`BoostOn::Chance`] row multiplies a roll's
//! chance, its part past 100 % then the counts; a [`BoostOn::Count`] row the counts alone. A
//! count that is no whole number is its whole part and one more at the rest's chance.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::content::WorldContent;
use crate::data::DataError;
use crate::gear::Wearer;
use crate::loot::ItemStack;
use crate::worldgen::mix;
use crate::worlds::{Biome, WorldKey, ZoneLevel};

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
    /// The biomes it holds in alone, a dungeon chest's or a mob's ground's ([`RollAt::biome`]);
    /// any when left out.
    #[serde(default)]
    pub biomes: Vec<Biome>,
    /// The world loot table it is a row of (`LootTable_World_Curselands`): it holds alone in a
    /// world whose scenario lists the table (WORLD_DATA scenario f1, an adventure2 file's
    /// `scenario.loot`; [`RollAt::world`]); any world when left out.
    #[serde(default)]
    pub table: Option<String>,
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
    /// The game weekdays it holds on alone, Monday 0 ([`crate::crafting::weekday`]); any when
    /// left out.
    #[serde(default)]
    pub days: Vec<u8>,
    /// The most times a player finds it a game day, and a Patron's, counted by its first item;
    /// no most when left out. It holds only where its finder's day is counted
    /// ([`RollAt::finds`]).
    #[serde(default)]
    pub daily: Option<[u32; 2]>,
}

impl Roll {
    /// Its first fault: zones past the highest zone level, a gear row of other than two
    /// rarities, zones, rarities or counts whose low is above their high, a step of 0 or one
    /// that does not reach an item's high from its low, a day past Sunday (6), a daily most with
    /// no item to count it by, or a table no built-in world lists.
    #[must_use]
    pub fn fault(&self) -> Option<String> {
        if let Some(table) = &self.table
            && !WorldKey::all().any(|key| key.file().scenario.loot.contains(table))
        {
            return Some(format!("no world lists the table {table}"));
        }
        if let Some(day) = self.days.iter().find(|&&day| day > 6) {
            return Some(format!("day {day} is past Sunday (6)"));
        }
        if self.daily.is_some() && self.items.is_empty() {
            return Some("a daily most with no item to count it by".to_owned());
        }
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

/// Where loot fell, which a Daily Bonus row may name ([`Boost::from`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// A dead mob's.
    Kill,
    /// A broken dungeon or lair chest's.
    Chest,
    /// A Shadow Tower vault's.
    Vault,
    /// A Shadow Tower wave's.
    Wave,
    /// A broken ore's: its own item and its rolls.
    Ore,
    /// A broken plant's, or a garden plot's or a wild plant's harvest.
    Plant,
    /// A delve coin's (crate::delves::coins).
    Coin,
}

/// What a [`Boost`] multiplies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoostOn {
    /// A roll's chance, its part past 100 % the roll's counts.
    #[default]
    Chance,
    /// A roll's counts alone.
    Count,
}

/// A row of a Daily Bonus loot table (loot.yaml `daily_bonus`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Boost {
    /// The items it boosts, each a path or the start of paths; any item when left out.
    #[serde(default)]
    pub items: Vec<String>,
    /// The sources it holds on; any of [`Source`] when left out.
    #[serde(default)]
    pub from: Vec<Source>,
    /// What it multiplies.
    #[serde(default)]
    pub on: BoostOn,
    /// Its factor, 1 or more.
    pub factor: f32,
}

impl Boost {
    /// Whether it boosts `item`.
    fn names(&self, item: &str) -> bool {
        self.items.is_empty()
            || self
                .items
                .iter()
                .any(|start| item.starts_with(start.as_str()))
    }
}

/// loot.yaml's `daily_bonus`: the rows of the weekday Daily Bonus's loot tables (module docs).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailyLoot {
    /// A Patron's factor of a row of factor `f` is `1 + (f - 1) × patron`.
    pub patron: f32,
    /// Each table's rows by its name, as the install's `dailybonus` names the tables.
    pub tables: BTreeMap<String, Vec<Boost>>,
}

impl DailyLoot {
    /// Its first fault: a factor under 1 or a Patron's multiplier under 1.
    pub(crate) fn fault(&self) -> Option<String> {
        if self.patron < 1.0 {
            return Some(format!("daily_bonus.patron {} is under 1", self.patron));
        }
        let rows = self
            .tables
            .iter()
            .flat_map(|(table, rows)| rows.iter().map(move |row| (table, row)));
        let mut low = rows.filter(|(_, row)| row.factor < 1.0);
        let low = low.next();
        low.map(|(table, row)| {
            format!("daily_bonus.{table}: a factor of {} is under 1", row.factor)
        })
    }

    /// The rows on for loot of `source` on the weekdays `days` (a bit each, Monday's the lowest),
    /// the days' tables named by `days_tables`, with the factor of each, a Patron's for `patron`.
    fn on(
        &self,
        days_tables: &libretrv_content::tables::DailyBonuses,
        (days, source, patron): (u8, Source, bool),
    ) -> Vec<(&Boost, f32)> {
        let weekdays = (0..7_i64).filter(|day| (days >> day) & 1 == 1);
        let names = weekdays.flat_map(|day| days_tables.tables_on(day));
        let rows = names.filter_map(|name| self.tables.get(name)).flatten();
        let rows = rows.filter(|row| row.from.is_empty() || row.from.contains(&source));
        let factor = |row: &Boost| {
            if patron {
                1.0 + (row.factor - 1.0) * self.patron
            } else {
                row.factor
            }
        };
        rows.map(|row| (row, factor(row))).collect()
    }
}

/// The most of the factors of `boosts` on `on` that boost `item`, 1 for none.
fn most(boosts: &[(&Boost, f32)], on: BoostOn, item: &str) -> f32 {
    let named = boosts
        .iter()
        .filter(|(row, _)| row.on == on && row.names(item));
    named.map(|(_, factor)| *factor).fold(1.0, f32::max)
}

/// A draw below its span from `seed`'s stream.
fn dice(seed: u64) -> impl FnMut(u64) -> u64 {
    let mut state = mix(seed);
    move |span: u64| {
        state = mix(state.wrapping_add(0x9E37_79B9_7F4A_7C15));
        state % span.max(1)
    }
}

/// `count` times `factor`: its whole part, and one more at the rest's chance, drawn with `draw`
/// only when there is a rest.
fn times(count: u32, factor: f32, draw: &mut impl FnMut(u64) -> u64) -> u32 {
    if factor <= 1.0 {
        return count;
    }
    let made = count as f32 * factor;
    let rest = made.fract();
    let more = rest > 0.0 && (draw(10_000) as f32) < rest * 10_000.0;
    made as u32 + u32::from(more)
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
    /// The items that count the daily rolls that hit ([`Roll::daily`]), one each.
    pub daily: Vec<String>,
}

fn always() -> f32 {
    100.0
}

fn one() -> u32 {
    1
}

/// Where rolls are drawn: the loot item's difficulty, the zone level, the biome of a dungeon
/// chest, how many loot pieces a roll's gear gives, who wears them, the game weekdays on, what
/// its finder found today and the gem world it fell in.
#[derive(Clone, Copy)]
pub struct RollAt<'a> {
    /// The Shadow Tower difficulty's index, Normal's (0) outside a run.
    pub difficulty: usize,
    /// The zone level.
    pub zone: u8,
    /// The biome of the dungeon whose chest broke, or of the ground where a mob fell; `None` for
    /// any other loot, where a roll of `biomes` holds nowhere.
    pub biome: Option<Biome>,
    /// The pieces a roll's gear gives: one, or a Shadow Tower vault's loot item's 0x4E f7.
    pub pieces: u32,
    /// What the owner's active class wears, its pieces' types ([`crate::drops::wears`]); any
    /// loot piece when `None`.
    pub(crate) wearer: Option<&'a Wearer>,
    /// The game weekdays on, a bit each, Monday's the lowest: today's, or every day's in a
    /// Bonus Week; none, where a roll of `days` holds nowhere.
    pub days: u8,
    /// The finder's finds of the game day by item, and whether it is a Patron; `None` where its
    /// day is not counted, where a roll of `daily` holds nowhere.
    pub finds: Option<(&'a BTreeMap<String, u32>, bool)>,
    /// Where the loot fell, which the Daily Bonus boosts (module docs); `None` for loot it
    /// leaves alone, a box's or a craft's.
    pub source: Option<Source>,
    /// Whether its finder is a Patron, whose Daily Bonus boosts are the larger.
    pub patron: bool,
    /// The key of the adventure2 world a mob or a chest fell in (its file's, `drowned`), whose
    /// own gem boxes a `gem_box` roll gives (data/loot.yaml `gem_box_colours`) and whose
    /// scenario's tables a roll of [`Roll::table`] names; `None` for any other loot, where such a
    /// roll holds nowhere.
    pub world: Option<&'a str>,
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
            days: 0,
            finds: None,
            source: None,
            patron: false,
            world: None,
        }
    }

    /// `items`, sure drops beside any roll (a broken ore's own item), with the Daily Bonus's
    /// factors on their counts (module docs), a chance row's as a sure roll's; drawn from `seed`.
    pub fn boost(&self, content: &WorldContent, items: &mut [ItemStack], seed: u64) {
        let boosts = self.boosts(content);
        let mut draw = dice(seed);
        for item in items.iter_mut().filter(|_| !boosts.is_empty()) {
            let on = |on| most(&boosts, on, &item.prefab);
            let factor = on(BoostOn::Chance) * on(BoostOn::Count);
            item.count = times(item.count, factor, &mut draw);
        }
    }

    /// The Daily Bonus rows on here (module docs), each with its factor.
    fn boosts<'c>(&self, content: &'c WorldContent) -> Vec<(&'c Boost, f32)> {
        let Some(source) = self.source.filter(|_| self.days != 0) else {
            return Vec::new();
        };
        let daily = &content.data.loot().daily_bonus;
        daily.on(&content.daily_bonus, (self.days, source, self.patron))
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
        let mut draw = dice(seed);
        let rolls = rolls.into_iter();
        let holds = |roll: &&Roll| {
            roll.difficulty.is_none_or(|only| only == at.difficulty)
                && roll
                    .zones
                    .is_none_or(|[low, high]| (low..=high).contains(&at.zone))
                && (roll.biomes.is_empty()
                    || at.biome.is_some_and(|biome| roll.biomes.contains(&biome)))
                && roll.table.as_ref().is_none_or(|table| {
                    let file = at.world.and_then(WorldKey::of).map(WorldKey::file);
                    file.is_some_and(|file| file.scenario.loot.contains(table))
                })
                && (roll.days.is_empty() || roll.days.iter().any(|&day| (at.days >> day) & 1 == 1))
                && roll.daily.is_none_or(|[most, patron_most]| {
                    at.finds.is_some_and(|(found, patron)| {
                        let counted = roll.items.keys().next();
                        let found = counted.and_then(|item| found.get(item)).copied();
                        found.unwrap_or(0) < if patron { patron_most } else { most }
                    })
                })
        };
        let rolls = rolls.filter(holds);
        let boosts = at.boosts(content);
        let gem_box = content.data.loot().gem_box(at.zone, at.world);
        let mut drawn = Drawn::default();
        for roll in rolls {
            // The Daily Bonus's chance factor, the most of the roll's items' (module docs).
            let named =
                (roll.items.keys().map(String::as_str)).chain(roll.gem_box.and(gem_box.as_deref()));
            let chance_factor = named
                .map(|item| most(&boosts, BoostOn::Chance, item))
                .fold(1.0, f32::max);
            let chance = roll.chance * chance_factor;
            if draw(10_000) as f32 >= chance * 100.0 {
                continue;
            }
            drawn.found.extend(roll.found.clone());
            if roll.daily.is_some() {
                drawn.daily.extend(roll.items.keys().next().cloned());
            }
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
            // A boosted chance's part past 100 % multiplies the counts of the items it boosts.
            let factor = |item: &str| {
                let boosted = most(&boosts, BoostOn::Chance, item);
                let past = (boosted > 1.0).then(|| boosted * roll.chance / 100.0);
                past.unwrap_or(1.0).max(1.0) * most(&boosts, BoostOn::Count, item)
            };
            for (item, &[low, high]) in &roll.items {
                let steps = between(&mut draw, [0, (high - low) / roll.step]);
                let count = times(low + steps * roll.step, factor(item), &mut draw);
                drawn.items.push(ItemStack::new(item, count));
            }
            if let (Some(counts), Some(gem_box)) = (roll.gem_box, &gem_box) {
                let count = between(&mut draw, counts);
                let count = times(count, factor(gem_box), &mut draw);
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
