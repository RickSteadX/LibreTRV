//! Timed loot: the Egg Incubator 0x366 and the Reliquary Revealer 0x38C (G9b), the player's own
//! components; their calls and wire are trvd's `world/host/timed_loot.rs`.
//!
//! Each station is three slots `{item, influenced, start}` and a count of open slots, 1 at first
//! (FACT, the schema and the shared class; OBSERVED every entry: all empty, 1 open). The checks
//! are the shared code's authority branch (FACT, companions-eggs §7):
//! - `SetSlot (slot, global slot, item)`: the slot is open and empty, else [`Refusal::TimerSlotBusy`];
//!   the stack at the global slot is that item and has the station's timer, an egg's 0x364 or a
//!   reliquary's 0x386 charged full (else ignored, ours); one is taken and the slot starts now.
//! - `ApplyInfluencer (slot)`: the slot holds an item not yet influenced whose timer names an
//!   influence, and one stack of the bags holds its count of the influencer (a Lodestar), else
//!   [`Refusal::NoInfluencer`]; they are taken and the slot is influenced.
//! - `ConsumeTimeReductionItem (slot, item)`: the stack is a hastener (0x37A, the Accelerite)
//!   with a tag of the slot's item, and the slot is not ready, else [`Refusal::NotReducible`];
//!   one is taken and the start goes back by its hours.
//! - `UnlockNextSlot (global slot)`: fewer than all slots are open and the stack is one of the
//!   station's unlockers (the install's `incubator_unlockers_*`), else [`Refusal::NotUnlocker`];
//!   one is taken and one more slot opens.
//! - `GenerateLoot (slot)`: the slot is ready, its start and its item's hours behind now, else
//!   [`Refusal::TimerNotReady`]; its entry is rolled (the influenced one once influenced), the
//!   slot emptied and what it gave goes to the bags.
//!
//! The rolls are data/geode/timed_loot.yaml's (owner question 8: the server's tables are not in
//! the install): an egg's hatch draws a rarity, then a companion of it; a reliquary's draws are
//! each a chance of one of its picks. `hours_scale` shortens every timer, an admin's (owner
//! question 9: 1, the official real hours): a slot starts that much of its hours early, so the
//! client's own clock agrees, and an Accelerite takes off that much of its hours.

use std::collections::BTreeMap;
use std::time::Instant;

use libretrv_content::tables::{ItemCatalog, ItemDef, LootTimer, TimerKind};
use serde::{Deserialize, Serialize};

use super::{GeodeData, Refusal};
use crate::WorldContent;
use crate::events::{Outgoing, SessionId};
use crate::gear::Dice;
use crate::instance::Instance;
use crate::inventory::{ContainerKind, Inventory, ItemData, resolve_global};
use crate::loot::ItemStack;

/// An hour in milliseconds.
const HOUR_MS: f64 = 3_600_000.0;

/// The rarity words of an egg's odds, in their order.
const RARITIES: [&str; 3] = ["common", "uncommon", "rare"];

/// data/geode/timed_loot.yaml (module docs).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimedLootData {
    /// Where its values come from.
    pub src: String,
    /// The slots of each station.
    pub slots: SlotData,
    /// The install's unlocker lists, by station ([`read_unlockers`]).
    pub unlockers: UnlockerData,
    /// What every timer and Accelerite counts of its hours (module docs).
    pub hours_scale: f64,
    /// The `profile_meta.extra` key the stations are kept under ([`TimedLoot`]).
    pub store_key: String,
    /// The eggs' hatches.
    pub eggs: EggData,
    /// The reliquaries' draws, by entry.
    pub reliquaries: BTreeMap<String, Rolls>,
}

/// timed_loot.yaml `slots`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotData {
    /// How many a station holds.
    pub count: usize,
    /// How many are open at first.
    pub unlocked: u32,
    /// Where they come from.
    pub src: String,
}

/// timed_loot.yaml `unlockers`: the prefabs listing each station's unlockers.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnlockerData {
    /// The Egg Incubator's.
    pub egg: String,
    /// The Reliquary Revealer's.
    pub reliquary: String,
    /// Where they come from.
    pub src: String,
}

/// timed_loot.yaml `eggs`: a hatch draws a rarity by its odds, then one companion of it evenly,
/// `{prefix}{family}_{rarity}` of its families, or its own companion of that rarity.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EggData {
    /// The companions' path before the family.
    pub prefix: String,
    /// The families a hatch of none of its own draws from.
    pub families: Vec<String>,
    /// The rarity odds, percents of common, uncommon and rare, by name.
    pub odds: BTreeMap<String, [f64; 3]>,
    /// The hatches, by the egg's entry.
    pub hatch: BTreeMap<String, Hatch>,
    /// Where they come from.
    pub src: String,
}

/// One egg entry's hatch ([`EggData`]).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hatch {
    /// Its odds' name.
    pub odds: String,
    /// Its one family; every one of [`EggData::families`] when left out.
    #[serde(default)]
    pub family: Option<String>,
    /// Its own companions, common, uncommon and rare, after the prefix.
    #[serde(default)]
    pub companions: Option<[String; 3]>,
    /// Where it comes from, when not the eggs'.
    #[serde(default)]
    pub src: Option<String>,
}

/// A reliquary entry's draws.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rolls {
    /// Where they come from.
    pub src: String,
    /// The draws, each its own roll.
    pub draws: Vec<Draw>,
}

/// One draw: at its chance, one of its picks by weight.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draw {
    /// Its chance in percent.
    #[serde(default = "always")]
    pub chance: f64,
    /// Its picks.
    pub one_of: Vec<Pick>,
}

/// One pick of a draw: a stack of an item.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pick {
    /// Its weight within the draw.
    #[serde(default = "one")]
    pub w: f64,
    /// The item.
    pub item: String,
    /// How many, lowest and highest.
    #[serde(default = "single")]
    pub n: [u32; 2],
    /// The step its count goes up by from the lowest.
    #[serde(default = "step")]
    pub step: u32,
}

fn always() -> f64 {
    100.0
}

fn one() -> f64 {
    1.0
}

fn single() -> [u32; 2] {
    [1, 1]
}

fn step() -> u32 {
    1
}

/// timed_loot.yaml.
#[must_use]
pub fn data() -> &'static TimedLootData {
    &GeodeData::builtin().timed_loot
}

/// The two stations' unlockers, as the install lists them ([`read_unlockers`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unlockers {
    /// The Egg Incubator's.
    pub egg: Vec<String>,
    /// The Reliquary Revealer's.
    pub reliquary: Vec<String>,
}

/// The install's unlocker lists the data names; empty where one is missing.
#[must_use]
pub fn read_unlockers(install: &libretrv_content::Install) -> Unlockers {
    let read = |path: &str| {
        let bytes = install.read(path).ok();
        bytes.map_or_else(Vec::new, |bytes| {
            libretrv_content::tables::unlockers(&bytes)
        })
    };
    let paths = &data().unlockers;
    Unlockers {
        egg: read(&paths.egg),
        reliquary: read(&paths.reliquary),
    }
}

/// A station of the player's (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Station {
    /// The Egg Incubator, 0x366.
    Incubator,
    /// The Reliquary Revealer, 0x38C.
    Revealer,
}

impl Station {
    /// The timer kind its items carry.
    #[must_use]
    pub fn kind(self) -> TimerKind {
        match self {
            Self::Incubator => TimerKind::Egg,
            Self::Revealer => TimerKind::Reliquary,
        }
    }

    fn unlockers(self, content: &WorldContent) -> &[String] {
        match self {
            Self::Incubator => &content.timed_unlockers.egg,
            Self::Revealer => &content.timed_unlockers.reliquary,
        }
    }
}

/// A filled slot: the item, as its stack held it, whether it was influenced and when it started,
/// in Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimerSlot {
    /// The item's prefab.
    pub item: String,
    /// What it holds beyond its prefab (a reliquary's charge).
    #[serde(default)]
    pub data: ItemData,
    /// Whether a Lodestar influenced it.
    #[serde(default)]
    pub influenced: bool,
    /// When its time started.
    pub start: i64,
}

/// One station's slots, and how many are open.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timers {
    /// How many slots are open.
    pub unlocked: u32,
    /// The slots, `None` empty.
    pub slots: Vec<Option<TimerSlot>>,
}

impl Default for Timers {
    fn default() -> Self {
        let slots = &data().slots;
        Self {
            unlocked: slots.unlocked,
            slots: vec![None; slots.count],
        }
    }
}

impl Timers {
    /// These timers as a station holds them: the data's slots, at most all open.
    #[must_use]
    pub fn fitted(mut self) -> Self {
        let count = data().slots.count;
        self.slots.resize(count, None);
        self.unlocked = self.unlocked.min(u32::try_from(count).unwrap_or(u32::MAX));
        self
    }

    /// The filled slot `slot`.
    #[must_use]
    pub fn slot(&self, slot: i64) -> Option<&TimerSlot> {
        self.slots.get(usize::try_from(slot).ok()?)?.as_ref()
    }

    /// How many slots are ready at `now_ms`.
    #[must_use]
    pub fn ready_count(&self, items: &ItemCatalog, now_ms: i64) -> usize {
        let ready = |slot: &&TimerSlot| ready(items, slot, now_ms);
        self.slots.iter().flatten().filter(ready).count()
    }
}

/// Both stations, as the store keeps them (`profile_meta.extra[store_key]`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimedLoot {
    /// The Egg Incubator's.
    pub incubator: Timers,
    /// The Reliquary Revealer's.
    pub revealer: Timers,
}

impl TimedLoot {
    /// `station`'s timers.
    #[must_use]
    pub fn of(&self, station: Station) -> &Timers {
        match station {
            Station::Incubator => &self.incubator,
            Station::Revealer => &self.revealer,
        }
    }

    /// These stations with `station`'s timers `timers`.
    #[must_use]
    pub fn with(mut self, station: Station, timers: Timers) -> Self {
        match station {
            Station::Incubator => self.incubator = timers,
            Station::Revealer => self.revealer = timers,
        }
        self
    }

    /// As the stations hold them ([`Timers::fitted`]).
    #[must_use]
    pub fn fitted(self) -> Self {
        Self {
            incubator: self.incubator.fitted(),
            revealer: self.revealer.fitted(),
        }
    }
}

/// What a call takes from the bags: `count` from slot `at` of `kind`, and the station's timers
/// after it.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    /// The bag.
    pub kind: ContainerKind,
    /// The slot.
    pub at: usize,
    /// How many.
    pub count: u32,
    /// The timers once it is taken.
    pub after: Timers,
}

/// What a call reads: the content, the player's bags and the wall clock's Unix milliseconds.
#[derive(Clone, Copy)]
pub struct Held<'a> {
    /// The content.
    pub content: &'a WorldContent,
    /// The player's inventory.
    pub inventory: &'a Inventory,
    /// Now.
    pub now_ms: i64,
}

/// The loot timer of `prefab`.
fn timer<'a>(items: &'a ItemCatalog, prefab: &str) -> Option<&'a LootTimer> {
    items.get(prefab)?.timer.as_ref()
}

/// `hours` of real time in milliseconds, times `hours_scale`.
fn scaled_ms(hours: f32) -> i64 {
    (f64::from(hours) * HOUR_MS * data().hours_scale).round() as i64
}

/// Whether `slot` is ready at `now_ms`: its start and its item's hours behind it (FACT
/// `FUN_1407ad080`); never for an item with no timer.
#[must_use]
pub fn ready(items: &ItemCatalog, slot: &TimerSlot, now_ms: i64) -> bool {
    let hours = timer(items, &slot.item).map(|timer| f64::from(timer.hours));
    hours.is_some_and(|hours| slot.start + (hours * HOUR_MS).round() as i64 <= now_ms)
}

/// The entry `slot` rolls: its timer's, or the influenced one once influenced.
fn entry<'a>(items: &'a ItemCatalog, slot: &TimerSlot) -> Option<&'a str> {
    let timer = timer(items, &slot.item)?;
    match (&timer.influence, slot.influenced) {
        (Some(influence), true) => Some(&influence.entry),
        _ => Some(&timer.entry),
    }
}

/// Whether the data rolls `entry` of a timer of `kind`.
fn rolled(kind: TimerKind, entry: &str) -> bool {
    match kind {
        TimerKind::Egg => data().eggs.hatch.contains_key(entry),
        TimerKind::Reliquary => data().reliquaries.contains_key(entry),
    }
}

/// The stack at `global` whose item is `item`, with where it is.
fn stack_at(
    inventory: &Inventory,
    global: i64,
    item: Option<i64>,
) -> Option<(ContainerKind, usize, &crate::inventory::Slot)> {
    let (kind, at) = resolve_global(global)?;
    let held = inventory.at_global(global)?;
    let id = i64::try_from(held.item.id.0).ok();
    (item.is_none() || id == item).then_some((kind, at, held))
}

/// `SetSlot (slot, global, item)` into `station`'s `timers` (module docs): the take and the
/// timers after it; `Ok(None)`, ignored, for a stack that is not that item or not the station's.
///
/// # Errors
///
/// [`Refusal::TimerSlotBusy`].
pub fn set_slot(
    held: Held<'_>,
    station: Station,
    timers: &Timers,
    (slot, global, item): (i64, i64, i64),
) -> Result<Option<Change>, Refusal> {
    let open = usize::try_from(timers.unlocked)
        .unwrap_or(0)
        .min(timers.slots.len());
    let at = usize::try_from(slot).ok().filter(|&at| at < open);
    let at = at.filter(|&at| timers.slots[at].is_none());
    let at = at.ok_or(Refusal::TimerSlotBusy)?;
    let Some((kind, from, stack)) = stack_at(held.inventory, global, Some(item)) else {
        return Ok(None);
    };
    let items = &held.content.items;
    let def = items.get(&stack.item.prefab);
    let timer = def.and_then(|def| def.timer.as_ref());
    let timer =
        timer.filter(|timer| timer.kind == station.kind() && rolled(timer.kind, &timer.entry));
    let charged = |def: &ItemDef| match (station, &stack.item.data) {
        (Station::Incubator, _) => true,
        (Station::Revealer, ItemData::Reliquary(held)) => {
            def.reliquary.is_some_and(|full| held.charge >= full)
        }
        (Station::Revealer, _) => false,
    };
    let (Some(timer), Some(def)) = (timer, def) else {
        return Ok(None);
    };
    if !charged(def) {
        return Ok(None);
    }
    // The slot starts the part of its hours `hours_scale` leaves out early (module docs).
    let early = (f64::from(timer.hours) * HOUR_MS).round() as i64 - scaled_ms(timer.hours);
    let mut after = timers.clone();
    after.slots[at] = Some(TimerSlot {
        item: stack.item.prefab.clone(),
        data: stack.item.data.clone(),
        influenced: false,
        start: held.now_ms - early,
    });
    Ok(Some(Change {
        kind,
        at: from,
        count: 1,
        after,
    }))
}

/// `ApplyInfluencer (slot)` on `timers` (module docs).
///
/// # Errors
///
/// [`Refusal::NoInfluencer`].
pub fn influence(held: Held<'_>, timers: &Timers, slot: i64) -> Result<Change, Refusal> {
    let filled = timers.slot(slot).filter(|filled| !filled.influenced);
    let filled = filled.ok_or(Refusal::NoInfluencer)?;
    let items = &held.content.items;
    let influence = timer(items, &filled.item).and_then(|timer| timer.influence.as_ref());
    let influence = influence.filter(|influence| influence.count > 0);
    let influence = influence.ok_or(Refusal::NoInfluencer)?;
    // One stack holding them all (ours: the client's take counts across stacks).
    let crafting = |kind: &ContainerKind| ContainerKind::CRAFTING.contains(kind);
    let open = |kind: ContainerKind| held.inventory.container(kind).is_some_and(|c| c.is_open());
    let stacks = held
        .inventory
        .items()
        .filter(|(kind, ..)| crafting(kind) && open(*kind));
    let mut stacks = stacks.filter(|(.., stack)| {
        stack.item.prefab.eq_ignore_ascii_case(&influence.prefab) && stack.count >= influence.count
    });
    let (kind, at, _) = stacks.next().ok_or(Refusal::NoInfluencer)?;
    let mut after = timers.clone();
    let at_slot = usize::try_from(slot).map_err(|_| Refusal::NoInfluencer)?;
    if let Some(filled) = after.slots[at_slot].as_mut() {
        filled.influenced = true;
    }
    Ok(Change {
        kind,
        at,
        count: influence.count,
        after,
    })
}

/// `ConsumeTimeReductionItem (slot, item)` on `timers` (module docs).
///
/// # Errors
///
/// [`Refusal::NotReducible`].
pub fn hasten(
    held: Held<'_>,
    timers: &Timers,
    (slot, item): (i64, i64),
) -> Result<Change, Refusal> {
    let items = &held.content.items;
    let filled = timers
        .slot(slot)
        .filter(|filled| !ready(items, filled, held.now_ms));
    let filled = filled.ok_or(Refusal::NotReducible)?;
    let id = u64::try_from(item).ok().map(crate::events::EntityId);
    let found = id.and_then(|id| held.inventory.usable(id));
    let (kind, at, stack) = found.ok_or(Refusal::NotReducible)?;
    let hastener = items
        .get(&stack.item.prefab)
        .and_then(|def| def.hastener.as_ref());
    let tags = items.get(&filled.item).map_or(&[][..], |def| &def.tags[..]);
    let hastener = hastener.filter(|hastener| hastener.tags.iter().any(|tag| tags.contains(tag)));
    let hastener = hastener.ok_or(Refusal::NotReducible)?;
    let mut after = timers.clone();
    let at_slot = usize::try_from(slot).map_err(|_| Refusal::NotReducible)?;
    if let Some(filled) = after.slots[at_slot].as_mut() {
        filled.start -= scaled_ms(hastener.hours);
    }
    Ok(Change {
        kind,
        at,
        count: 1,
        after,
    })
}

/// `UnlockNextSlot (global)` on `station`'s `timers` (module docs).
///
/// # Errors
///
/// [`Refusal::NotUnlocker`].
pub fn unlock(
    held: Held<'_>,
    station: Station,
    timers: &Timers,
    global: i64,
) -> Result<Change, Refusal> {
    let all = u32::try_from(timers.slots.len()).unwrap_or(u32::MAX);
    if timers.unlocked >= all {
        return Err(Refusal::NotUnlocker);
    }
    let found = stack_at(held.inventory, global, None);
    let listed = |prefab: &str| {
        let list = station.unlockers(held.content);
        list.iter().any(|path| path.eq_ignore_ascii_case(prefab))
    };
    let found = found.filter(|(.., stack)| listed(&stack.item.prefab));
    let (kind, at, _) = found.ok_or(Refusal::NotUnlocker)?;
    let mut after = timers.clone();
    after.unlocked += 1;
    Ok(Change {
        kind,
        at,
        count: 1,
        after,
    })
}

/// `GenerateLoot (slot)` on `timers` (module docs), rolled with `seed`: what it gives and the
/// timers after it, the slot empty.
///
/// # Errors
///
/// [`Refusal::TimerNotReady`].
pub fn open(
    held: Held<'_>,
    timers: &Timers,
    slot: i64,
    seed: u64,
) -> Result<(Vec<ItemStack>, Timers), Refusal> {
    let items = &held.content.items;
    let filled = timers
        .slot(slot)
        .filter(|filled| ready(items, filled, held.now_ms));
    let filled = filled.ok_or(Refusal::TimerNotReady)?;
    let kind = timer(items, &filled.item).map(|timer| timer.kind);
    let given = entry(items, filled)
        .zip(kind)
        .map(|(entry, kind)| roll(items, kind, entry, seed));
    let given = given.ok_or(Refusal::TimerNotReady)?;
    let mut after = timers.clone();
    let at = usize::try_from(slot).map_err(|_| Refusal::TimerNotReady)?;
    after.slots[at] = None;
    Ok((given, after))
}

/// What `entry` of a timer of `kind` gives, drawn from `seed`: the data's (module docs), its items
/// that `items` lacks left out.
#[must_use]
pub fn roll(items: &ItemCatalog, kind: TimerKind, entry: &str, seed: u64) -> Vec<ItemStack> {
    let mut dice = Dice(seed);
    let given: Vec<ItemStack> = match kind {
        TimerKind::Egg => hatch(&mut dice, entry)
            .map(|item| ItemStack::new(item, 1))
            .into_iter()
            .collect(),
        TimerKind::Reliquary => {
            let draws = data()
                .reliquaries
                .get(entry)
                .map_or(&[][..], |rolls| &rolls.draws[..]);
            draws
                .iter()
                .filter_map(|draw| drawn(&mut dice, draw))
                .collect()
        }
    };
    let known = |stack: &ItemStack| {
        let known = items.get(&stack.prefab).is_some();
        if !known {
            tracing::warn!(item = %stack.prefab, entry, "a timed loot item the content lacks, left out");
        }
        known
    };
    given.into_iter().filter(known).collect()
}

/// The companion an egg's `entry` hatches ([`EggData`]).
fn hatch(dice: &mut Dice, entry: &str) -> Option<String> {
    let eggs = &data().eggs;
    let hatch = eggs.hatch.get(entry)?;
    let odds = eggs.odds.get(&hatch.odds)?;
    let weight = |percent: f64| (percent * 100.0).round() as i64;
    let mut left = dice.below(odds.iter().copied().map(weight).sum());
    let rarity = odds.iter().position(|&percent| {
        left -= weight(percent);
        left < 0
    })?;
    if let Some(companions) = &hatch.companions {
        return Some(format!("{}{}", eggs.prefix, companions[rarity]));
    }
    let families = hatch.family.as_slice();
    let families = if families.is_empty() {
        &eggs.families[..]
    } else {
        families
    };
    let family = dice.pick(families)?;
    Some(format!("{}{family}_{}", eggs.prefix, RARITIES[rarity]))
}

/// What `draw` gives, if its chance holds.
fn drawn(dice: &mut Dice, draw: &Draw) -> Option<ItemStack> {
    let weight = |percent: f64| (percent * 100.0).round() as i64;
    if dice.below(10_000) >= weight(draw.chance) {
        return None;
    }
    let mut left = dice.below(draw.one_of.iter().map(|pick| weight(pick.w)).sum());
    let pick = draw.one_of.iter().find(|pick| {
        left -= weight(pick.w);
        left < 0
    })?;
    let [lowest, highest] = pick.n;
    let step = pick.step.max(1);
    let steps = dice.below(i64::from(highest.saturating_sub(lowest) / step) + 1);
    let count = lowest + u32::try_from(steps).ok()? * step;
    Some(ItemStack::new(pick.item.clone(), count))
}

/// The timers' clock at `now` in a cave: nothing (the stations are the hub's, followed by trvd).
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let _ = (instance, now);
    Vec::new()
}

/// `points` of reliquary charge to `session`'s player at `now` (G5): its reliquary's and its
/// tome's at the cave's next tick, in one own update (`super::gather::charge`).
pub fn reliquary_xp(
    instance: &mut Instance,
    session: SessionId,
    points: u32,
    now: Instant,
) -> Vec<Outgoing> {
    super::gather::queue_charge(instance, session, points, now);
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The data's hatches name odds it has, of three rarities, and its draws weigh something;
    /// every egg and reliquary of the install has its entries, and every item the data names is
    /// the install's.
    #[test]
    fn the_data_rolls_every_timer_of_the_install() {
        let data = data();
        assert_eq!((data.slots.count, data.slots.unlocked), (3, 1));
        assert!((data.hours_scale - 1.0).abs() < f64::EPSILON);
        let eggs = &data.eggs;
        assert!(
            eggs.hatch
                .values()
                .all(|hatch| eggs.odds.contains_key(&hatch.odds))
        );
        let draws = data.reliquaries.values().flat_map(|rolls| &rolls.draws);
        assert!(
            draws
                .clone()
                .all(|draw| draw.one_of.iter().all(|pick| pick.w > 0.0))
        );
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = libretrv_content::Install::open(root).unwrap();
        let items = ItemCatalog::load(&install).unwrap();
        let unlockers = read_unlockers(&install);
        assert!(!unlockers.egg.is_empty() && !unlockers.reliquary.is_empty());
        let timers = items
            .items
            .iter()
            .filter_map(|def| Some((def, def.timer.as_ref()?)));
        // The test prefabs' entries (`item/egg/sample`, `item/reliquary/sample`) are left out.
        let timers = timers.filter(|(def, _)| !def.path.ends_with("/sample"));
        for (def, timer) in timers {
            let entries =
                std::iter::once(&timer.entry).chain(timer.influence.iter().map(|i| &i.entry));
            for entry in entries {
                assert!(rolled(timer.kind, entry), "{}: {entry}", def.path);
            }
        }
        let mut named: Vec<String> = data
            .reliquaries
            .values()
            .flat_map(|rolls| &rolls.draws)
            .flat_map(|draw| draw.one_of.iter().map(|pick| pick.item.clone()))
            .collect();
        for hatch in eggs.hatch.values() {
            match &hatch.companions {
                Some(companions) => {
                    named.extend(companions.iter().map(|c| format!("{}{c}", eggs.prefix)))
                }
                None => {
                    let odds = &eggs.odds[&hatch.odds];
                    let families = hatch.family.as_slice();
                    let families = if families.is_empty() {
                        &eggs.families[..]
                    } else {
                        families
                    };
                    for (rarity, _) in RARITIES
                        .iter()
                        .zip(odds)
                        .filter(|(_, percent)| **percent > 0.0)
                    {
                        named.extend(
                            families
                                .iter()
                                .map(|f| format!("{}{f}_{rarity}", eggs.prefix)),
                        );
                    }
                }
            }
        }
        for item in named {
            assert!(items.get(&item).is_some(), "{item}");
        }
    }
}
