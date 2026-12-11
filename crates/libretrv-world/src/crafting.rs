//! Crafting: a player's craft, checked and run by the server on its tick.
//!
//! The client's `BeginCrafting (recipe, count, station)` ([`Registry::begin_craft`]) is checked as
//! the client's own CanCraft checks it (FACT, `FUN_140757520`), the station as its usable check
//! does (`FUN_140759cb0`, `FUN_140758490`), and a refusal names the client's reason
//! ([`CraftRefusal`]). The sources of the rules:
//! - An item takes its recipe's seconds over CraftingSpeed × 0.01, at least 1 ([`CRAFTING_SPEED`],
//!   FACT `FUN_1407578d0`; all 8 golden crafts fit it), and its ingredients when it is made, not at
//!   the start (OBSERVED 8 of 8), from [`ContainerKind::CRAFTING`].
//! - The batch ends at an item it cannot make (INFERRED), at `Interrupt` and at a leave, the
//!   items made kept and nothing refunded; each profession item adds 1 to its skill (OBSERVED once;
//!   [`Crafting::skills`]), and the tiers a skill passes pay mastery
//!   ([`CraftProgress::tiers`]).
//! - A gearcraft's item runs its recipe's completion effects for the player as it stands
//!   ([`crate::gearcraft`]): a piece they give goes into the bag in place of the recipe's results
//!   (ours), and what their other tags roll beside them; with no piece the results
//!   are as any recipe's.
//! - Every other completion effect (field 19 f0, `RecipeCompletionEffects`; 538 of the 103-475
//!   install's recipes) goes on the crafter at each item, cast by it, as an item's use puts its
//!   effects on: a mysticism buff's ends the last and puts on its own, whose tag the potion
//!   recipes' requirement tests, a Luxion boost or access token's, a removal, a rune's, an event's
//!   objective, spawns. A drop among them (0x1D4 with its 0x4E, most of them: donations,
//!   payouts, the title chance) gives what its tags roll in data/loot_tags.yaml, as a gearcraft's
//!   do; the official tables are the server's (UNKNOWN), so a tag the file lacks gives nothing. No random among them mixes drops with other effects (FACT, the install), so the
//!   walk's draw and the engine's never disagree on what was picked.
//! - Field 19 f1 goes on the craft's station, cast by the crafter (INFERRED, module docs of
//!   `libretrv_content::tables::recipes`): when the station is an effect holder of the world (a
//!   creature station), else nothing; a placed or entry station holds no effects (ours).
//! - Each item counts in the player's all-time history ([`Crafting::crafted`], 0x7A field 11):
//!   a recipe first crafted goes at its end (OBSERVED, the goldens' 71 to 78 entries, one more at
//!   each recipe first crafted; the client never reads it, FACT).
//! - What trvd delivers: prefab results; auto-donation items (`auto_*`),
//!   consumed as they are given (OBSERVED: never put in a bag; UNKNOWN what they grant), each
//!   item rolling the pick data/adventures.yaml's `bonus` holds for it from its step's seed (the
//!   Clubit mint's piñatas, FACT its 0x226; [`crate::adventures::Bonus`]), into the bag as a
//!   result is, outside the world types it names; and what
//!   the host gives (a collectable, a recipe, a claim of classes or recipes), which the request
//!   says the player lacks ([`CraftRequest::lacks`]), one it has giving nothing. A recipe with a
//!   result the host does not give is refused.
//! - A recipe's reset kind counts its history ([`History`]), which resets at its timepoint
//!   ([`next_reset`]: 11:00 UTC daily, Monday weekly, the quarter's month for a season; OBSERVED,
//!   the s1 and c1 logins' timepoints) on the server alone (FACT), told as
//!   [`WorldEvent::CraftingReset`].

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{
    ClassGear, ItemCatalog, Recipe, RecipeItem, Requirement, Station, profession, recipe_item_type,
};
use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::WorldContent;
use crate::effects::Via;
use crate::events::{EntityId, EntityIds, Outgoing, SessionId, WorldEvent};
use crate::gearcraft::Subject as Crafter;
use crate::geom::Position;
use crate::inventory::{ContainerKind, Inventory, InventoryRefusal, InventoryUpdate};
use crate::loot::ItemStack;
use crate::moves::owner_and_others;
use crate::registry::Registry;
use crate::requirements::{StationSubject, Subject};
use crate::stats::CRAFTING_SPEED;

/// The professions a player has a skill in: the crafting component's field 13, one per
/// [`profession`] value from 0 (FACT, `FUN_140758020`).
pub const PROFESSIONS: usize = profession::ALL.len() - 1;

/// Why a craft was refused; nothing changed. Each names the client's own reason (FACT, the
/// tooltip's list in `FUN_14026df60`), but for the three of ours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CraftRefusal {
    /// The player is in no world (ours).
    #[error("the player is in no world")]
    NotInWorld,
    /// A craft of the player's runs (ours: the client sends none while one does).
    #[error("a craft runs")]
    Busy,
    /// No recipe of that id.
    #[error("NotFound: no such recipe")]
    NotFound,
    /// A recipe that needs a station, without one that lists it within reach.
    #[error("NotAllowed: no station within reach that lists it")]
    NotAllowed,
    /// A recipe the player does not know, or one whose event the world's schedule does not hold
    /// ([`CraftRequest::scheduled`]).
    #[error("Unavailable: not known, or its event is not on")]
    Unavailable,
    /// A profession recipe whose tier needs more skill than the player has.
    #[error("InsufficientSkill")]
    InsufficientSkill,
    /// A result the player cannot collect: none it lacks, or one trvd does not deliver.
    #[error("CannotCollect")]
    CannotCollect,
    /// No room for one of a prefab result.
    #[error("InsufficientInventorySpace")]
    InsufficientInventorySpace,
    /// A requirement of the recipe or the station the player does not meet.
    #[error("RequirementsNotMet")]
    RequirementsNotMet,
    /// The crafts the recipe allows in its period, all made (ours: the client hides the recipe).
    #[error("the period's limit is reached")]
    LimitReached,
    /// Not the ingredients of one item.
    #[error("InsufficientMaterials")]
    InsufficientMaterials,
}

/// A craft as the client asks for it (`BeginCrafting`), with what the host knows of it.
#[derive(Clone, Copy)]
pub struct CraftRequest<'a> {
    /// The recipe's id (ASCII case ignored).
    pub recipe: &'a str,
    /// How many items.
    pub count: i64,
    /// The station the request names: its entity, where it stands and what it lists; `None` when
    /// the entity is none.
    pub station: Option<(EntityId, Position, &'a Station)>,
    /// The recipes the player unlocked (trvd: its stored rows).
    pub unlocked: &'a BTreeSet<String>,
    /// The player's TRV mastery level, which a requirement may test.
    pub mastery: u32,
    /// Of a result that is no item, whether the player lacks what it gives, for one the host
    /// gives; `None` for one it does not.
    pub lacks: &'a dyn Fn(&RecipeItem) -> Option<bool>,
    /// Whether the player completed the objective of this id (trvd: its adventures' record), which
    /// a `personalobjective` requirement tests (`crate::requirements`).
    pub completed: &'a dyn Fn(&str) -> bool,
    /// Whether the player holds this tag (trvd: its held progression upgrades' tags), which a
    /// `tags` requirement tests (`crate::requirements`).
    pub tagged: &'a dyn Fn(&str) -> bool,
    /// Whether the world's event schedule holds the event of this id: on now when the flag is
    /// set (the recipe's [`Recipe::live_only`]), on now or past otherwise, as the client lists the
    /// recipe (FACT, `FUN_1407586d0`; trvd: its schedule at the craft's wall time).
    pub scheduled: &'a dyn Fn(&str, bool) -> bool,
    /// What the host tests of a requirement node `crate::requirements` leaves to it, as
    /// [`Registry::meets_with`]'s (a `personalobjective` with a mode).
    pub host: HostTest<'a>,
}

/// What the host tells of a player for its requirements ([`Registry::meets`]): what of the
/// collectables it lacks, which objectives it completed and which tags it holds, as
/// [`CraftRequest::lacks`], [`CraftRequest::completed`] and [`CraftRequest::tagged`] do.
pub type RequirementTests<'a> = (
    &'a dyn Fn(&RecipeItem) -> Option<bool>,
    &'a dyn Fn(&str) -> bool,
    &'a dyn Fn(&str) -> bool,
);

/// A node of a type `crate::requirements` does not test, as the host tests it; `None` for one it
/// does not either ([`Registry::meets_with`]).
pub type HostTest<'a> = &'a dyn Fn(&Requirement) -> Option<bool>;

/// Where a craft stands ([`WorldEvent::Crafted`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CraftProgress {
    /// Its recipe's id, as the collection spells it.
    pub recipe: String,
    /// The items this step made.
    pub made: u32,
    /// The items it makes.
    pub count: u32,
    /// The items made so far.
    pub done: u32,
    /// The player's skill in each profession, for a profession recipe.
    pub skills: Option<[u32; PROFESSIONS]>,
    /// The history of a recipe with a reset kind, by its kind, when items were made.
    pub histories: BTreeMap<i64, History>,
    /// The profession of each tier the items made took the skill past ([`profession`]); the host
    /// pays each a profession tier's mastery.
    pub tiers: Vec<i64>,
    /// The recipe's entry in the all-time history once items were made ([`AllTime`]).
    pub all_time: Option<AllTime>,
    /// How it ended, once it has.
    pub end: Option<CraftEnd>,
    /// The entity of the station it runs at; `None` for none.
    pub station: Option<EntityId>,
}

/// A recipe's entry in a player's all-time history after a step made items
/// ([`Crafting::crafted`]): what 0x7A field 11's delta sets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllTime {
    /// Its place in the history.
    pub at: usize,
    /// The history's length.
    pub len: usize,
    /// Its count of items.
    pub count: u32,
    /// The recipe, as the collection spells its id, when this step added it.
    pub added: Option<String>,
}

/// A recipe's count of items in a player's all-time history ([`Crafting::crafted`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Crafted {
    /// The recipe, as the collection spells its id.
    pub recipe: String,
    /// The items made of it.
    pub count: u32,
}

/// How a craft ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CraftEnd {
    /// Its last item was made (trvd tells the player `$Crafting_Complete`).
    Completed,
    /// It stopped before: an interrupt, or an item it could not make.
    Stopped,
}

/// A player's crafting: its skill in each profession, its histories and the craft it runs. Its
/// skills and histories are what the host keeps (serde); a craft ends with its world.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Crafting {
    skills: [u32; PROFESSIONS],
    /// Its histories by reset kind (module docs).
    histories: BTreeMap<i64, History>,
    /// Its all-time history, in the order it first crafted each recipe (module docs).
    crafted: Vec<Crafted>,
    #[serde(skip)]
    batch: Option<Batch>,
}

/// The crafts of a reset kind counted until its next reset (0x7A field 18's entries): the
/// client's history counts and steps, which trvd counts alike, one per item (INFERRED).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    /// When it resets next, Unix milliseconds; 0 for never.
    pub next: i64,
    /// The items counted per recipe, by its id as the collection spells it.
    pub crafts: BTreeMap<String, u32>,
}

impl History {
    /// Whether, as a history of reset kind `kind`, it passed its timepoint at `now`.
    fn passed(&self, kind: i64, now: i64) -> bool {
        self.next <= now && next_reset(kind, now).is_some()
    }
}

impl Crafting {
    /// It without its craft, which ends with its world.
    #[must_use]
    pub(crate) fn kept(self) -> Self {
        Self {
            batch: None,
            ..self
        }
    }

    /// Its history of reset kind `kind`, if it has one.
    #[must_use]
    pub fn history(&self, kind: i64) -> Option<&History> {
        self.histories.get(&kind)
    }

    /// The items of `recipe` counted at `now` in its history of `kind`; 0 once that has passed.
    fn counted(&self, kind: i64, recipe: &str, now: i64) -> u32 {
        self.histories
            .get(&kind)
            .filter(|history| !history.passed(kind, now))
            .and_then(|history| history.crafts.get(recipe).copied())
            .unwrap_or(0)
    }

    /// Its history of `kind` at `now`, begun anew when it lacked it or its timepoint passed.
    fn history_at(&mut self, kind: i64, now: i64) -> &mut History {
        let history = self.histories.entry(kind).or_default();
        if let Some(next) = next_reset(kind, now).filter(|_| history.next <= now) {
            *history = History {
                next,
                ..History::default()
            };
        }
        history
    }

    /// Renews at `now` those of its histories of `kinds` that reset and that passed or that it
    /// lacks; returns them.
    pub(crate) fn renew(&mut self, kinds: &[i64], now: i64) -> BTreeMap<i64, History> {
        let none = History::default();
        let due: Vec<i64> = kinds
            .iter()
            .copied()
            .filter(|kind| self.histories.get(kind).unwrap_or(&none).passed(*kind, now))
            .collect();
        due.into_iter()
            .map(|kind| (kind, self.history_at(kind, now).clone()))
            .collect()
    }

    /// Its skill in each profession, by [`profession`] value from 0.
    #[must_use]
    pub fn skills(&self) -> [u32; PROFESSIONS] {
        self.skills
    }

    /// Its all-time history: every recipe it crafted with its count of items, in the order it
    /// first crafted each (0x7A field 11, module docs).
    #[must_use]
    pub fn crafted(&self) -> &[Crafted] {
        &self.crafted
    }

    /// Counts `made` items of `recipe` in its all-time history, a recipe new to it at its end.
    fn count_crafted(&mut self, recipe: &str, made: u32) -> AllTime {
        let at = self.crafted.iter().position(|entry| entry.recipe == recipe);
        let added = at.is_none().then(|| recipe.to_owned());
        let at = at.unwrap_or_else(|| {
            self.crafted.push(Crafted {
                recipe: recipe.to_owned(),
                count: 0,
            });
            self.crafted.len() - 1
        });
        let len = self.crafted.len();
        let entry = &mut self.crafted[at];
        entry.count = entry.count.saturating_add(made);
        AllTime {
            at,
            len,
            count: entry.count,
            added,
        }
    }

    /// Whether a craft of its runs.
    #[must_use]
    pub fn is_crafting(&self) -> bool {
        self.batch.is_some()
    }

    /// Sets its skill in `profession` to `skill`; false for a value past them.
    pub fn set_skill(&mut self, profession: i64, skill: u32) -> bool {
        let at = usize::try_from(profession).ok();
        let slot = at.and_then(|at| self.skills.get_mut(at));
        slot.map(|slot| *slot = skill).is_some()
    }

    /// Its skill in `profession`; 0 for a value past them.
    pub(crate) fn skill(&self, profession: i64) -> u32 {
        usize::try_from(profession)
            .ok()
            .and_then(|at| self.skills.get(at))
            .copied()
            .unwrap_or(0)
    }
}

/// A running craft.
#[derive(Clone, Debug, PartialEq)]
struct Batch {
    /// The recipe's id, as the collection spells it.
    recipe: String,
    count: u32,
    done: u32,
    started: Instant,
    /// The seconds an item takes, after the crafting speed.
    seconds: f64,
    /// The profession of a profession recipe.
    profession: Option<usize>,
    /// Whether its start went out.
    announced: bool,
    /// The results the host grants each item.
    grants: Vec<RecipeItem>,
    /// The entity of the station it runs at, which its station effects go on.
    station: Option<EntityId>,
}

impl Batch {
    /// The items due at `now`: all of them when an item takes no time.
    fn due(&self, now: Instant) -> u32 {
        if self.seconds <= 0.0 {
            return self.count;
        }
        let elapsed = now.saturating_duration_since(self.started).as_secs_f64();
        let due = (elapsed / self.seconds).floor();
        if due >= f64::from(self.count) {
            self.count
        } else {
            due as u32
        }
    }
}

/// What a gearcraft's items are rolled with ([`crate::gearcraft`]): who for, what its active class
/// wears, and the seed of the items made at one step of its batch.
struct Gearcraft {
    crafter: Crafter,
    gear: Option<ClassGear>,
    seed: u64,
}

/// What trvd does with a result (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Delivery {
    /// A prefab, into the container its category names.
    Bag,
    /// An auto-donation item, consumed as it is given.
    Consumed,
    /// What the host gives and the player has: nothing to give.
    Owned,
    /// What the host gives and the player lacks ([`CraftRequest::lacks`]).
    Grant,
}

/// How trvd delivers `result`, an item; `None` for an item it does not and for a result that
/// is no item, which is the host's ([`CraftRequest::lacks`]).
fn delivery(result: &RecipeItem, items: &ItemCatalog) -> Option<Delivery> {
    match result.kind {
        recipe_item_type::PREFAB if is_auto(&result.prefab) => Some(Delivery::Consumed),
        recipe_item_type::PREFAB => items
            .get(&result.prefab)
            .filter(|def| ContainerKind::for_category(&def.category) != ContainerKind::Bar)
            .map(|_| Delivery::Bag),
        _ => None,
    }
}

/// Whether `prefab` is an auto-donation item, a file named `auto_*` (OBSERVED, the 47 recipe
/// results under `item/consumable/donation` and `item/quest`); a row of data/adventures.yaml
/// `bonus` is one too (the community donations).
fn is_auto(prefab: &str) -> bool {
    let name = prefab.rsplit('/').next().unwrap_or(prefab);
    let named = name.get(..5);
    named.is_some_and(|start| start.eq_ignore_ascii_case("auto_"))
        || (crate::adventures::AdventuresData::builtin().picks(prefab)).is_some()
}

/// Whether `recipe` makes the item at `prefab`: one of its results names it (ASCII case ignored).
#[must_use]
pub fn makes(recipe: &Recipe, prefab: &str) -> bool {
    let mut made = recipe.results.iter();
    made.any(|made| made.prefab.eq_ignore_ascii_case(prefab))
}

/// The count of a row, 0 for none.
fn row_count(item: &RecipeItem) -> u32 {
    u32::try_from(item.count).unwrap_or(0)
}

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
/// The resets' time of day, 11:00 UTC (OBSERVED, module docs).
const RESET_TIME: i64 = 11 * HOUR;

/// When a history of reset kind `kind` counting at `now` (Unix milliseconds) resets next; `None`
/// for one that never does (FACT the kinds, `FUN_140758d60`: 1 daily, 2 weekly, 3 monthly, 4 a
/// season, 5 never, 6 hourly, 7 every three hours, 8 every six; the times OBSERVED, module docs:
/// hourly on the hour, three and six hours from 11:00).
#[must_use]
pub fn next_reset(kind: i64, now: i64) -> Option<i64> {
    let every = |period: i64, from: i64| now - (now - from).rem_euclid(period) + period;
    match kind {
        1 => Some(every(DAY, RESET_TIME)),
        // 1970-01-05 was a Monday.
        2 => Some(every(7 * DAY, 4 * DAY + RESET_TIME)),
        3 => Some(first_of(now, 1)),
        4 => Some(first_of(now, 3)),
        6 => Some(every(HOUR, 0)),
        7 => Some(every(3 * HOUR, RESET_TIME)),
        8 => Some(every(6 * HOUR, RESET_TIME)),
        _ => None,
    }
}

/// The game day counting at `now` (Unix milliseconds): the days since 1970-01-01 11:00 UTC, each
/// from 11:00 UTC, the daily reset.
#[must_use]
pub fn game_day(now: i64) -> i64 {
    (now - RESET_TIME).div_euclid(DAY)
}

/// The weekday of the game day counting at `now` (Unix milliseconds), Monday 0: the days since
/// Monday 1970-01-05 11:00 UTC, mod 7 (FACT that 0x228 f0 counts Monday as 0).
#[must_use]
pub fn weekday(now: i64) -> i64 {
    (now - 4 * DAY - RESET_TIME).div_euclid(DAY).rem_euclid(7)
}

/// The first 11:00 UTC after `now` on the 1st of a month whose number `step` divides.
fn first_of(now: i64, step: i64) -> i64 {
    // A year early at most, a year being 365 days or more.
    let year = 1969 + now.div_euclid(365 * DAY);
    (year..year + 3)
        .flat_map(|year| (1..=12).map(move |month| (year, month)))
        .filter(|(_, month)| month % step == 0)
        .map(|(year, month)| days_from_civil(year, month) * DAY + RESET_TIME)
        .find(|&at| at > now)
        .unwrap_or_default()
}

/// The days from 1970-01-01 to the 1st of `month` of `year`, Gregorian (H. Hinnant's
/// `days_from_civil`).
fn days_from_civil(year: i64, month: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

impl Registry {
    /// `session`'s player asks to craft (`BeginCrafting`, module docs) at `now`, checked as the
    /// client checks it; returns the count it makes, within the recipe's field 17 (FACT,
    /// `FUN_140757290`). A refusal answers nothing (FACT); trvd logs it.
    ///
    /// # Errors
    ///
    /// The [`CraftRefusal`] of the first check that fails.
    pub fn begin_craft(
        &mut self,
        session: SessionId,
        request: &CraftRequest<'_>,
        now: Instant,
    ) -> Result<u32, CraftRefusal> {
        let wall = self.wall_ms(now);
        let checked = self.with_subject(
            session,
            (request.lacks, request.completed, request.tagged),
            (request.mastery, request.host),
            request.station,
            |subject| check(subject, request, now, wall),
        );
        let batch = checked.ok_or(CraftRefusal::NotInWorld)??;
        let count = batch.count;
        if let Some(player) = self.player_mut(session) {
            player.crafting.batch = Some(batch);
        }
        Ok(count)
    }

    /// `session`'s player's `Interrupt` at `now`: the items due are made, then its craft ends,
    /// the item it was making not made. Nothing when no craft of its runs.
    pub fn interrupt_craft(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        self.craft_step(session, now, true)
    }

    /// The crafting of `session`'s player; `None` when it is in no world.
    #[must_use]
    pub fn crafting(&self, session: SessionId) -> Option<&Crafting> {
        self.player(session).map(|player| &player.crafting)
    }

    /// The crafting of `session`'s player, to change (`crafting.skill`); `None` in no world.
    pub fn crafting_mut(&mut self, session: SessionId) -> Option<&mut Crafting> {
        self.player_mut(session).map(|player| &mut player.crafting)
    }

    /// Whether `session`'s player meets every one of `requirements` (`crate::requirements`;
    /// trvd: a tome's), at TRV mastery level `mastery`, with `lacks` saying what of the
    /// collectables it lacks and `completed` which objectives it completed, as
    /// [`CraftRequest::lacks`] and [`CraftRequest::completed`] do; false when it is in no world.
    #[must_use]
    pub fn meets(
        &self,
        session: SessionId,
        requirements: &[Requirement],
        tests: RequirementTests<'_>,
        mastery: u32,
    ) -> bool {
        self.meets_with(session, requirements, tests, (mastery, &|_| None))
    }

    /// [`Registry::meets`], with `host` testing the nodes `crate::requirements` leaves to it
    /// (`None` for one it does not either, which fails): a title's counter, Patron, entitlement,
    /// privilege or number of titles, a `personalobjective` with a mode.
    #[must_use]
    pub fn meets_with(
        &self,
        session: SessionId,
        requirements: &[Requirement],
        tests: RequirementTests<'_>,
        (mastery, host): (u32, HostTest<'_>),
    ) -> bool {
        self.with_subject(session, tests, (mastery, host), None, |subject| {
            subject.meets_all(requirements)
        })
        .unwrap_or(false)
    }

    /// `test` of `session`'s player as its requirements see it, with the zone it stands in and
    /// the station of its craft; `None` when it is in no world.
    fn with_subject<T>(
        &self,
        session: SessionId,
        (lacks, completed, tagged): RequirementTests<'_>,
        (mastery, host): (u32, HostTest<'_>),
        station: Option<(EntityId, Position, &Station)>,
        test: impl FnOnce(&Subject<'_>) -> T,
    ) -> Option<T> {
        let (_, instance) = self.located(session).ok()?;
        let player = instance.player_state(session)?;
        let wall = self.wall_ms(Instant::now());
        let fixture_active = |prefab: &str| instance.club_fixture_active(prefab, wall);
        // The host's tags, one its effects carry (a season's `current_season_<season>`), or one
        // an effect its equipment lists carries, worn or not (the Catastrophe banner's
        // `visibility_catastrophe`, whose kill trigger's grave the engine does not run yet).
        let gear_tagged = |tag: &str| self.gear_tagged(session, tag);
        let tagged = |tag: &str| {
            tagged(tag) || instance.sim.holds_tag(player.entity, tag) || gear_tagged(tag)
        };
        // A station's own tags, or one its effects carry.
        let station_tagged = |tag: &str| {
            station.is_some_and(|(entity, _, station)| {
                crate::effects::has_tag(&station.tags, tag) || instance.sim.holds_tag(entity, tag)
            })
        };
        let station = station.map(|(_, at, _)| StationSubject {
            tagged: &station_tagged,
            zone: instance.sim.zone_at(at.to_array()),
        });
        Some(test(&Subject {
            player,
            content: self.content(),
            class: i64::try_from(self.class_block(player.class)).unwrap_or(-1),
            zone: instance.sim.zone_at(player.position.to_array()),
            world: instance.sim.world_type,
            lacks,
            completed,
            tagged: &tagged,
            mastery,
            club: instance.club_standing(player.account),
            fixture_active: &fixture_active,
            titles: self.titles_of(player.account),
            host,
            station,
        }))
    }

    /// Whether an effect the equipment of `session`'s player lists ([`Registry::gear_worn`])
    /// carries `tag` (ASCII case ignored).
    fn gear_tagged(&self, session: SessionId, tag: &str) -> bool {
        let content = self.content();
        let carries = |effect: &String| {
            let tags = content.prefabs.get(effect).map(|prefab| &prefab.tags);
            tags.is_some_and(|tags| tags.iter().any(|held| held.eq_ignore_ascii_case(tag)))
        };
        self.gear_worn(session).into_iter().any(|(_, item)| {
            let list = (content.abilities.get(&item))
                .and_then(libretrv_content::tables::AbilityUse::worn_effects);
            list.is_some_and(|list| list.effects.iter().any(carries))
        })
    }

    /// What `session`'s player sees of each of `gates`, as [`Registry::meets_with`] tests them:
    /// `None` for one whose answer rests on a node neither `crate::requirements` nor `host` tests;
    /// every one `None` when it is in no world.
    #[must_use]
    pub fn decides(
        &self,
        session: SessionId,
        gates: &[&[Requirement]],
        tests: RequirementTests<'_>,
        (mastery, host): (u32, HostTest<'_>),
    ) -> Vec<Option<bool>> {
        let decided = self.with_subject(session, tests, (mastery, host), None, |subject| {
            gates.iter().map(|gate| subject.decides(gate)).collect()
        });
        decided.unwrap_or_else(|| vec![None; gates.len()])
    }

    /// Every player's crafting histories whose timepoint passed at `now`, renewed (the tick,
    /// module docs).
    pub(crate) fn craft_resets(&mut self, now: Instant) -> Vec<Outgoing> {
        let (wall, content) = (self.wall_ms(now), Arc::clone(self.content()));
        let sessions: Vec<SessionId> = self.instances().flat_map(|i| i.sessions()).collect();
        let mut events = Vec::new();
        for session in sessions {
            let Some(player) = self.player_mut(session) else {
                continue;
            };
            let histories = player.crafting.renew(content.recipes.resets(), wall);
            if !histories.is_empty() {
                let player = player.entity;
                events.push(Outgoing::new(
                    session,
                    WorldEvent::CraftingReset { player, histories },
                ));
            }
        }
        events
    }

    /// Every running craft's items due at `now`, player by player (the tick).
    pub(crate) fn craft_due(&mut self, now: Instant) -> Vec<Outgoing> {
        let mut crafting: Vec<SessionId> = self
            .instances()
            .flat_map(|instance| {
                instance.sessions().filter(|&session| {
                    instance
                        .player_state(session)
                        .is_some_and(|player| player.crafting.is_crafting())
                })
            })
            .collect();
        crafting.sort_unstable();
        crafting
            .into_iter()
            .flat_map(|session| self.craft_step(session, now, false))
            .collect()
    }

    /// The roll of `session`'s player's running craft when it is a gearcraft with an item due at
    /// `now`: the player as it stands, through the data's vault route, and a seed from its
    /// world's dice. A tick with nothing due draws no die.
    fn gearcraft(
        &mut self,
        session: SessionId,
        content: &WorldContent,
        now: Instant,
    ) -> Option<Gearcraft> {
        let batch = self.player(session)?.crafting.batch.as_ref()?;
        if batch.due(now) <= batch.done {
            return None;
        }
        let recipe = content.recipes.get(&batch.recipe)?;
        if recipe.completion.is_empty() {
            return None;
        }
        let crafter = Crafter::of(self, session, content.data.vault_route())?;
        let gear = self.wearer(session).ok()?.gear;
        let seed = self.located_mut(session).ok()?.sim.dice.roll();
        Some(Gearcraft {
            crafter,
            gear,
            seed,
        })
    }

    /// The seed of the picks of `session`'s player's running craft's auto-use items with an item
    /// due at `now`, from its world's dice, and its world's type: `None` for a recipe of no
    /// auto-use item with a pick, which draws no die.
    fn craft_picks(
        &mut self,
        session: SessionId,
        content: &WorldContent,
        now: Instant,
    ) -> Option<(u64, i64)> {
        let batch = self.player(session)?.crafting.batch.as_ref()?;
        if batch.due(now) <= batch.done {
            return None;
        }
        let recipe = content.recipes.get(&batch.recipe)?;
        let data = crate::adventures::AdventuresData::builtin();
        let rolled = |result: &RecipeItem| {
            delivery(result, &content.items) == Some(Delivery::Consumed)
                && data
                    .picks(&result.prefab)
                    .is_some_and(|pick| pick.one_in.is_some())
        };
        if !recipe.results.iter().any(rolled) {
            return None;
        }
        let instance = self.located_mut(session).ok()?;
        Some((instance.sim.dice.roll(), instance.sim.world_type))
    }

    /// Makes `session`'s player's items due at `now`, and ends its craft after its last, at one
    /// it cannot make, or with `stop`.
    fn craft_step(&mut self, session: SessionId, now: Instant, stop: bool) -> Vec<Outgoing> {
        let (content, wall) = (Arc::clone(self.content()), self.wall_ms(now));
        let ids = self.entity_ids().clone();
        let gearcraft = self.gearcraft(session, &content, now);
        let picks = self.craft_picks(session, &content, now);
        let Ok((_, instance)) = self.located(session) else {
            return Vec::new();
        };
        let others: Vec<SessionId> = instance.sessions().filter(|&to| to != session).collect();
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let (account, entity) = (player.account, player.entity);
        let crafting = &mut player.crafting;
        let recipe = crafting
            .batch
            .as_ref()
            .and_then(|batch| content.recipes.get(&batch.recipe));
        let steps = recipe.map_or(0, |recipe| crafting.counted(recipe.reset, &recipe.id, wall));
        let Some(batch) = crafting.batch.as_mut() else {
            return Vec::new();
        };
        let mut events = Vec::new();
        if !batch.announced {
            batch.announced = true;
            events.push(Outgoing::new(
                session,
                WorldEvent::CraftStarted {
                    player: entity,
                    recipe: batch.recipe.clone(),
                    count: batch.count,
                },
            ));
        }
        // An interrupt's clock may be behind the last tick's: nothing more is due then.
        let wanted = batch.due(now).saturating_sub(batch.done);
        let (steps, given) = (steps..steps + wanted, (&ids, wall));
        let (made, update) = match recipe {
            Some(recipe) => {
                let maker = Maker {
                    content: &content,
                    gearcraft: gearcraft.as_ref(),
                    picks,
                    given,
                };
                make(&mut player.inventory, recipe, steps, &maker)
            }
            None => (0, InventoryUpdate::default()),
        };
        batch.done += made;
        let end = if batch.done == batch.count {
            Some(CraftEnd::Completed)
        } else if made < wanted || stop {
            Some(CraftEnd::Stopped)
        } else {
            None
        };
        if made == 0 && end.is_none() {
            return events;
        }
        let (count, done, profession) = (batch.count, batch.done, batch.profession);
        let station = batch.station;
        let recipe_id = batch.recipe.clone();
        let grants = if made > 0 {
            batch.grants.clone()
        } else {
            Vec::new()
        };
        let mut tiers = Vec::new();
        if let Some(at) = profession
            && let (Some(skill), Ok(of)) = (crafting.skills.get_mut(at), i64::try_from(at))
        {
            let before = content.professions.level(of, *skill);
            *skill = skill.saturating_add(made);
            let passed = content.professions.level(of, *skill) - before;
            tiers = vec![of; passed];
        }
        let mut histories = BTreeMap::new();
        if let Some(recipe) = recipe.filter(|recipe| recipe.reset != 0 && made > 0) {
            let history = crafting.history_at(recipe.reset, wall);
            *history.crafts.entry(recipe.id.clone()).or_default() += made;
            histories.insert(recipe.reset, history.clone());
        }
        let all_time = (made > 0).then(|| crafting.count_crafted(&recipe_id, made));
        // What each item made runs on the crafter and on its station (module docs).
        let (own, its): (Vec<String>, Vec<String>) =
            recipe.map_or_else(Default::default, |recipe| {
                let own = recipe.completion.iter().filter(|path| !gearcrafts(path));
                (own.cloned().collect(), recipe.station_completion.clone())
            });
        let progress = CraftProgress {
            recipe: recipe_id,
            made,
            count,
            done,
            skills: profession.map(|_| crafting.skills),
            histories,
            tiers,
            all_time,
            end,
            station,
        };
        if end.is_some() {
            crafting.batch = None;
        }
        self.note_inventory(account, &update, None);
        let shown = update.for_others();
        let crafted = WorldEvent::Crafted {
            player: entity,
            update,
            progress,
            grants,
        };
        events.extend(owner_and_others(session, crafted, entity, shown, others));
        for _ in 0..made {
            events.extend(self.complete(session, (entity, entity), &own, now));
            if let Some(station) = station.filter(|_| !its.is_empty()) {
                events.extend(self.complete(session, (station, entity), &its, now));
            }
        }
        events
    }

    /// A craft's completion effects `paths` (module docs) on `holder`, cast by `crafter`, in
    /// `session`'s player's world at `now`: what each tells, the spawns it asks for run. Nothing
    /// for a holder that is not one of the world's effect holders (a placed or entry station).
    fn complete(
        &mut self,
        session: SessionId,
        (holder, crafter): (EntityId, EntityId),
        paths: &[String],
        now: Instant,
    ) -> Vec<Outgoing> {
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        if paths.is_empty() || !instance.sim.live(holder) {
            return Vec::new();
        }
        let mut events = Vec::new();
        for path in paths {
            let who = (holder, crafter, None);
            events.extend(instance.apply_effect(who, path, Via::Applier, now));
        }
        debug!(%session, %holder, "a craft's completion effects went on");
        events
    }
}

/// The start of a gearcraft's own completion effects (FACT, the 72 gear recipes' choosers,
/// enhancer and progression trees), which [`crate::gearcraft`] runs alone.
const GEARCRAFT_EFFECTS: &str = "effects/gearcrafting/";

/// Whether the completion effect at `path` is a gearcraft's ([`GEARCRAFT_EFFECTS`]).
fn gearcrafts(path: &str) -> bool {
    path.starts_with(GEARCRAFT_EFFECTS)
}

/// The craft `request` of `subject`'s player would run from `now`, `wall` on the host's clock,
/// checked (section 3.2).
fn check(
    subject: &Subject<'_>,
    request: &CraftRequest<'_>,
    now: Instant,
    wall: i64,
) -> Result<Batch, CraftRefusal> {
    let (player, content) = (subject.player, subject.content);
    if player.crafting.is_crafting() {
        return Err(CraftRefusal::Busy);
    }
    let recipe = content
        .recipes
        .get(request.recipe)
        .ok_or(CraftRefusal::NotFound)?;
    let known = !recipe.needs_unlock
        || request
            .unlocked
            .iter()
            .any(|id| id.eq_ignore_ascii_case(&recipe.id));
    if !known {
        return Err(CraftRefusal::Unavailable);
    }
    let profession = content.professions.of(&recipe.id);
    if recipe.needs_station || profession.is_some() {
        station_allows(subject, recipe, profession.map(|(of, _)| of), request)?;
    }
    if let Some((of, tier)) = profession
        && i64::from(player.crafting.skill(of)) < tier.skill
    {
        return Err(CraftRefusal::InsufficientSkill);
    }
    if !recipe.event.is_empty() && !(request.scheduled)(&recipe.event, recipe.live_only) {
        return Err(CraftRefusal::Unavailable);
    }
    if let Some(requirement) = &recipe.requirement
        && !subject.meets(requirement)
    {
        return Err(CraftRefusal::RequirementsNotMet);
    }
    let counted = player.crafting.counted(recipe.reset, &recipe.id, wall);
    let remaining = if recipe.reset != 0 && recipe.limit > 0 {
        recipe.limit - i64::from(counted)
    } else {
        i64::MAX
    };
    if remaining <= 0 {
        return Err(CraftRefusal::LimitReached);
    }
    let prefab_result = recipe
        .results
        .iter()
        .any(|result| result.kind == recipe_item_type::PREFAB);
    let most = if prefab_result && !recipe.scales() {
        recipe.batch_max.max(1)
    } else {
        1
    };
    let count = u32::try_from(request.count.clamp(1, most.min(remaining))).unwrap_or(1);
    // The ingredients of one item, as the client checks (FACT, `FUN_1407582a0`).
    let mut needed: BTreeMap<String, u64> = BTreeMap::new();
    for input in &recipe.inputs {
        *needed.entry(input.prefab.to_ascii_lowercase()).or_default() +=
            u64::try_from(input.needed(counted)).unwrap_or(0);
    }
    if needed
        .iter()
        .any(|(prefab, &n)| player.inventory.crafting_count(prefab) < n)
    {
        return Err(CraftRefusal::InsufficientMaterials);
    }
    // Every result one trvd delivers, one the player lacks among them, and room for one of
    // each prefab (FACT, `FUN_140757390`, `FUN_140758150`).
    let lacks = |result: &RecipeItem| {
        (request.lacks)(result).map(|lacks| {
            if lacks {
                Delivery::Grant
            } else {
                Delivery::Owned
            }
        })
    };
    let deliveries = recipe
        .results
        .iter()
        .map(|result| {
            let how = delivery(result, &content.items).or_else(|| lacks(result));
            how.map(|how| (result, how))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or(CraftRefusal::CannotCollect)?;
    if deliveries.iter().all(|(_, how)| *how == Delivery::Owned) {
        return Err(CraftRefusal::CannotCollect);
    }
    for (result, _) in deliveries.iter().filter(|(_, how)| *how == Delivery::Bag) {
        player
            .inventory
            .fits(&ItemStack::new(result.prefab.clone(), 1), &content.items)
            .map_err(|_| CraftRefusal::InsufficientInventorySpace)?;
    }
    let speed = (f64::from(player.stats.value(CRAFTING_SPEED)) / 100.0).max(1.0);
    Ok(Batch {
        recipe: recipe.id.clone(),
        count,
        done: 0,
        started: now,
        seconds: f64::from(recipe.seconds) / speed,
        profession: profession.and_then(|(of, _)| usize::try_from(of).ok()),
        announced: false,
        grants: deliveries
            .into_iter()
            .filter(|(_, how)| *how == Delivery::Grant)
            .map(|(result, _)| result.clone())
            .collect(),
        station: request.station.map(|(station, ..)| station),
    })
}

/// Whether the request's station lets `player` craft `recipe` (FACT, `FUN_140759cb0`,
/// `FUN_140758490`): within reach, twice tuning.yaml's `crafting.station_reach` and logged
/// beyond it (the client's own range is U9), its interaction requirement met, and listing it: a
/// station of a profession's tiers lists its profession's recipes, any other its own categories'.
fn station_allows(
    subject: &Subject<'_>,
    recipe: &Recipe,
    profession: Option<i64>,
    request: &CraftRequest<'_>,
) -> Result<(), CraftRefusal> {
    let (player, content) = (subject.player, subject.content);
    let (_, at, station) = request.station.ok_or(CraftRefusal::NotAllowed)?;
    if !reaches(player.position, at, content) {
        return Err(CraftRefusal::NotAllowed);
    }
    if !subject.meets_all(&Requirement::list(&station.requirement)) {
        return Err(CraftRefusal::NotAllowed);
    }
    let lists = if station.lists_tiers() {
        profession == Some(station.profession)
    } else {
        station.lists(&recipe.id)
    };
    if lists {
        Ok(())
    } else {
        Err(CraftRefusal::NotAllowed)
    }
}

/// Whether a player at `at` reaches the station standing at `stands`: within twice tuning.yaml's
/// `crafting.station_reach`, logged beyond it (the client's own range is U9); a craft's, an
/// upgrade's and the Loot Collector's.
pub(crate) fn reaches(at: Position, stands: Position, content: &WorldContent) -> bool {
    let reach = f64::from(content.data.tuning().crafting.station_reach);
    let distance = at.distance_squared(stands).sqrt();
    if distance > reach && distance <= 2.0 * reach {
        debug!(distance, "beyond the station reach, allowed");
    }
    distance <= 2.0 * reach
}

/// What the items of a step are made with: the content, a gearcraft's roll, the seed of its
/// auto-use items' picks and the world's type ([`Registry::craft_picks`]), and the ids and the
/// time, Unix milliseconds, of what they give.
struct Maker<'a> {
    content: &'a WorldContent,
    gearcraft: Option<&'a Gearcraft>,
    picks: Option<(u64, i64)>,
    given: (&'a EntityIds, i64),
}

/// Makes the items of `recipe` that would be counted at `steps` in `inventory`, each its
/// ingredients taken and its results given, all of it or nothing, and stops at the first it
/// cannot make. Returns the items made and the slots they changed.
fn make(
    inventory: &mut Inventory,
    recipe: &Recipe,
    steps: Range<u32>,
    maker: &Maker<'_>,
) -> (u32, InventoryUpdate) {
    if steps.is_empty() {
        return (0, InventoryUpdate::default());
    }
    let mut tried = inventory.clone();
    let mut update = InventoryUpdate::default();
    for step in steps.clone() {
        match make_one(&mut tried, recipe, step, maker) {
            Ok(change) => update.merge(change),
            // The item that failed may have changed part of the copy: the ones before it are
            // made again on a fresh one, where they cannot fail, each from its own seed.
            Err(_) if step > steps.start => {
                return make(inventory, recipe, steps.start..step, maker);
            }
            Err(_) => return (0, InventoryUpdate::default()),
        }
    }
    *inventory = tried;
    (steps.end - steps.start, update)
}

/// One item of `recipe` in `inventory`, `steps` counted before it: its ingredients taken, then
/// a gearcraft's pieces, drawn from the step's seed and `steps`, else its prefab results, and
/// what the gearcraft's tags roll where the bag has room (module docs).
fn make_one(
    inventory: &mut Inventory,
    recipe: &Recipe,
    steps: u32,
    maker: &Maker<'_>,
) -> Result<InventoryUpdate, InventoryRefusal> {
    let (items, (ids, now)) = (&maker.content.items, maker.given);
    let mut update = InventoryUpdate::default();
    for input in &recipe.inputs {
        let count = u64::try_from(input.needed(steps)).unwrap_or(0);
        if count > 0 {
            update.merge(inventory.take_prefab(&input.prefab, count, items)?);
        }
    }
    let (pieces, extras) = maker.gearcraft.map_or_else(Default::default, |gearcraft| {
        let seed = crate::worldgen::mix(gearcraft.seed ^ u64::from(steps));
        let who = (&gearcraft.crafter, gearcraft.gear.as_ref());
        crate::gearcraft::made(maker.content, &recipe.completion, who, seed)
    });
    let plain = pieces.is_empty();
    let results = recipe.results.iter().filter(|_| plain);
    let results = results.filter(|result| delivery(result, items) == Some(Delivery::Bag));
    let results = results.filter(|result| row_count(result) > 0);
    let results = results.map(|result| ItemStack::new(result.prefab.clone(), row_count(result)));
    // An auto-use item's pick, from the step's own seed.
    let picks = maker.picks.into_iter().flat_map(|(seed, world)| {
        let roll = crate::worldgen::mix(seed ^ u64::from(steps));
        let consumed = recipe.results.iter();
        let consumed =
            consumed.filter(|result| delivery(result, items) == Some(Delivery::Consumed));
        let data = crate::adventures::AdventuresData::builtin();
        let picked = consumed.filter_map(move |result| data.bonus_of(&result.prefab, roll)?);
        let picked = picked.filter(move |pick| pick.gives_in(world));
        picked.filter_map(|pick| Some(ItemStack::new(pick.gives.clone()?, pick.count())))
    });
    for stack in pieces.into_iter().chain(results).chain(picks) {
        update.merge(inventory.add(&stack, items, ids, now)?);
    }
    // A full bag loses what the tags rolled, as it loses a block's item (ours).
    for stack in extras {
        if let Ok(change) = inventory.add(&stack, items, ids, now) {
            update.merge(change);
        }
    }
    Ok(update)
}
