//! The Rally of Heroes (club part F): the heroes a club's Rally holds at its Hero Rally Points,
//! summoned, staying, banished, and where they stand.
//!
//! - **Points.** The Rally of Heroes (`placeable/fixture/adventure`) gives 3, 4 or 5 Hero Rally
//!   Points by its tier (WIKI 87344; FACT the blueprints' `adventure_npc_slot_N_interactive`
//!   blocks, 0x342 s1 f0 N, permission 21 ControlNPC). data/clubs.yaml `heroes.points` holds each
//!   tier's cells (FACT, the blueprints).
//! - **Summon.** A member whose rank holds ControlNPC who uses an empty point summons a hero into
//!   every empty point (FACT the text `$Clubs_Adventures_Message_NoHeroes`; INFERRED the batch:
//!   four heroes of the mature club came at one ms, OBSERVED 1). Each is drawn by weight from
//!   `club/adventure_npcs` (FACT, [`libretrv_content::tables::Activities::heroes`]): the sum of
//!   the weights of the club's fixtures at their tiers (INFERRED the sum), none twice (INFERRED).
//!   The batch is rolled at the use; each hero comes `heroes.arrival_s` later (OBSERVED 1: 8 to
//!   30 s between the rows' f2 and f3).
//! - **Stay.** A hero stays its prefab's 0x336 s1.2 seconds from its coming (FACT the field;
//!   INFERRED from then), then leaves; with `heroes.refill_after_stay` (ours) a new one is drawn
//!   into its point at once.
//! - **Banish.** A member with ControlNPC banishes a hero for its 0x336 s1.6 Clubits (INFERRED;
//!   the log line "paid {1} Clubits to banish {2}", FACT). Heroes never sleep (FACT: every hero's
//!   0x336 s1.3 and s1.4 are 0), so nothing wakes them (log 34 stays unused).
//! - **Where.** A hero stands on its point's cell, turned with the Rally: a blueprint cell
//!   (x, y, z) is (z, y, −x) from the Rally's anchor at one quarter turn, the hero's yaw π/2
//!   (OBSERVED 1: five of five heroes). A placed Rally of Heroes fixture (part E) stands at its
//!   blueprint's origin and turns, at its tier; a club that placed none has its Rally at
//!   `heroes.rally`, from the spawn (ours), at its tier there. The draw weighs the club's placed
//!   fixtures at their tiers, the Rally's among them.
//!
//! The club keeps its heroes ([`crate::clubs::Club::heroes`], stored as `club_heroes` rows); a
//! loaded club world shows them and its points as server objects (`Registry::raise_rally`).

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use libretrv_store::{AccountId, HeroRow, ObjectId, Store, WorldId};
use serde::Deserialize;
use tracing::{debug, warn};

use crate::clubs::{ClubId, Permission};
use crate::events::{EntityId, Outgoing, SessionId};
use crate::geom::BlockPos;
use crate::objects::ObjectView;
use crate::registry::Registry;

/// The most Hero Rally Points a Rally has, its tier 3's (FACT), the rows of the club's adventure
/// board.
pub const MAX_POINTS: usize = 5;

/// The Rally of Heroes fixture (FACT).
pub const RALLY: &str = "placeable/fixture/adventure";

/// A Hero Rally Point's prefab is this, its number, then [`POINT_SUFFIX`] (FACT).
const POINT_PREFIX: &str = "placeable/block/fixture/adventure_npc_slot_";
const POINT_SUFFIX: &str = "_interactive";

/// data/clubs.yaml `heroes`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeroData {
    /// Each Rally tier's Hero Rally Points, by number: their cells from the Rally's anchor before
    /// any turn.
    pub points: Vec<Vec<[i32; 3]>>,
    /// Where the Rally stands until fixtures are placed.
    pub rally: RallySpot,
    /// The least and the most seconds from a batch's roll to each hero's coming.
    pub arrival_s: [i64; 2],
    /// Whether a hero whose stay ended is followed at once by a new one.
    pub refill_after_stay: bool,
}

/// Where a club world's Rally stands until fixtures are placed (ours).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RallySpot {
    /// Its anchor from the spawn's cell.
    pub at: [i32; 3],
    /// Its quarter turns.
    #[serde(default)]
    pub turns: u8,
    /// Its tier, 1 to 3.
    pub tier: u8,
}

impl HeroData {
    /// The data, checked: three tiers of 1 to [`MAX_POINTS`] points, the spot's tier one of them,
    /// the arrival's bounds in order.
    pub(crate) fn checked(self) -> Result<Self, String> {
        let points_fit = (self.points.iter()).all(|tier| (1..=MAX_POINTS).contains(&tier.len()));
        if self.points.len() != 3 || !points_fit {
            return Err("heroes.points: three tiers of 1 to 5 points".to_owned());
        }
        if !(1..=3).contains(&self.rally.tier) {
            return Err("heroes.rally.tier: 1 to 3".to_owned());
        }
        if self.arrival_s[0] < 0 || self.arrival_s[0] > self.arrival_s[1] {
            return Err("heroes.arrival_s: the least, then the most".to_owned());
        }
        Ok(self)
    }

    /// The points of a Rally of `tier`, 1 to 3.
    #[must_use]
    pub fn points_of(&self, tier: u8) -> &[[i32; 3]] {
        let at = usize::from(tier.clamp(1, 3)) - 1;
        self.points.get(at).map_or(&[], Vec::as_slice)
    }
}

/// A hero at a Hero Rally Point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hero {
    /// Its prefab (`npc/fixtures/adventure_boot_muddy`).
    pub prefab: String,
    /// When its batch was rolled, Unix ms (the board row's f2, `NpcInfo` f4).
    pub rolled_ms: i64,
    /// When it came, Unix ms (the board row's f3, `NpcInfo` f1).
    pub summoned_ms: i64,
    /// How long it stays from then, in seconds.
    pub stay_s: i64,
    /// The member who summoned it; `None` for one that came after a stay.
    pub summoner: Option<AccountId>,
}

impl Hero {
    /// When it leaves, Unix ms.
    #[must_use]
    pub fn leaves_ms(&self) -> i64 {
        (self.summoned_ms).saturating_add(self.stay_s.saturating_mul(1_000))
    }

    /// Its row of `club`'s point `slot`.
    #[must_use]
    pub fn row(&self, club: ClubId, slot: u8) -> HeroRow {
        HeroRow {
            club,
            slot,
            prefab: self.prefab.clone(),
            rolled_at: self.rolled_ms,
            summoned_at: self.summoned_ms,
            stay_s: self.stay_s,
            summoner: self.summoner,
        }
    }
}

/// A club's heroes, by point.
pub type Heroes = BTreeMap<u8, Hero>;

/// The heroes of stored `rows`.
pub(crate) fn heroes_of(rows: Vec<HeroRow>) -> Heroes {
    let hero = |row: HeroRow| Hero {
        prefab: row.prefab,
        rolled_ms: row.rolled_at,
        summoned_ms: row.summoned_at,
        stay_s: row.stay_s,
        summoner: row.summoner,
    };
    rows.into_iter().map(|row| (row.slot, hero(row))).collect()
}

/// Why a hero request was refused, each with the notice the client shows
/// ([`HeroRefusal::notice`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HeroRefusal {
    /// The player stands in no club's world, or its club has no Rally there.
    #[error("no Rally of Heroes stands here")]
    NoRally,
    /// The player's rank lacks ControlNPC.
    #[error("the rank lacks ControlNPC")]
    NoPermission,
    /// No such Hero Rally Point.
    #[error("no such Hero Rally Point")]
    NoPoint,
    /// A hero stands at the point already.
    #[error("a hero stands there already")]
    HasHero,
    /// No hero stands at the point.
    #[error("no hero stands there")]
    NoHero,
    /// No hero is left to draw.
    #[error("no hero is left to summon")]
    NoneLeft,
    /// The club cannot pay.
    #[error("the club cannot pay")]
    CannotPay,
    /// The store failed; nothing changed.
    #[error("the store failed")]
    Store,
}

impl HeroRefusal {
    /// The `$ClubUI_FixtureFailure_*` key the client shows for it (FACT the keys and texts; ours
    /// which one each refusal takes).
    #[must_use]
    pub fn notice(self) -> &'static str {
        match self {
            Self::NoRally | Self::NoPoint | Self::NoHero => {
                "$ClubUI_FixtureFailure_NoFixtureInThatSlot"
            }
            Self::NoPermission => "$ClubUI_FixtureFailure_InsufficientPrivilege",
            Self::HasHero => "$ClubUI_FixtureFailure_HasAdventureNpc",
            Self::CannotPay => "$ClubUI_FixtureFailure_InsufficientCurrency",
            Self::NoneLeft | Self::Store => "$ClubUI_FixtureFailure_InternalError",
        }
    }
}

/// The weight of a hero whose fixtures weigh `weights` (`club/adventure_npcs`) in a club whose
/// fixtures stand at `tiers` (prefab, tier 1 to 3): the sum of each one's weight at its tier.
#[must_use]
pub fn weight(weights: &[(String, Vec<f32>)], tiers: &[(&str, u8)]) -> f64 {
    let at = |fixture: &str| {
        let (_, tier) = tiers
            .iter()
            .find(|(of, _)| of.eq_ignore_ascii_case(fixture))?;
        Some(usize::from(tier.clamp(&1, &3) - 1))
    };
    (weights.iter())
        .filter_map(|(fixture, by_tier)| by_tier.get(at(fixture)?))
        .map(|weight| f64::from(weight.max(0.0)))
        .sum()
}

/// `count` heroes drawn from `table` by their [`weight`] at `tiers`, none of `present` and none
/// twice, with the seed `seed`; fewer when the table runs out.
#[must_use]
pub fn draw(
    table: &BTreeMap<String, Vec<(String, Vec<f32>)>>,
    tiers: &[(&str, u8)],
    present: &BTreeSet<String>,
    count: usize,
    seed: u64,
) -> Vec<String> {
    let mut pool: Vec<(&str, f64)> = (table.iter())
        .filter(|(prefab, _)| !present.contains(prefab.as_str()))
        .map(|(prefab, weights)| (prefab.as_str(), weight(weights, tiers)))
        .filter(|(_, weight)| *weight > 0.0)
        .collect();
    let mut drawn = Vec::new();
    let mut state = seed;
    while drawn.len() < count && !pool.is_empty() {
        state = crate::worldgen::mix(state.wrapping_add(0x9E37_79B9_7F4A_7C15));
        let total: f64 = pool.iter().map(|(_, weight)| weight).sum();
        let mut left = (state >> 11) as f64 / (1_u64 << 53) as f64 * total;
        let at = pool
            .iter()
            .position(|(_, weight)| {
                left -= weight;
                left < 0.0
            })
            .unwrap_or(pool.len() - 1);
        drawn.push(pool.swap_remove(at).0.to_owned());
    }
    drawn
}

/// The number of the Hero Rally Point prefab `path`.
#[must_use]
pub fn point_of(path: &str) -> Option<u8> {
    let rest = path
        .strip_prefix(POINT_PREFIX)?
        .strip_suffix(POINT_SUFFIX)?;
    rest.parse()
        .ok()
        .filter(|&n: &u8| usize::from(n) < MAX_POINTS)
}

/// The prefab of Hero Rally Point `slot`.
#[must_use]
pub fn point_path(slot: u8) -> String {
    format!("{POINT_PREFIX}{slot}{POINT_SUFFIX}")
}

/// The blueprint cell `cell` turned `turns` quarter turns about the anchor: (z, y, −x) a turn
/// (OBSERVED 1, module docs).
#[must_use]
pub fn turned(cell: [i32; 3], turns: u8) -> [i32; 3] {
    (0..turns % 4).fold(cell, |[x, y, z], _| [z, y, -x])
}

/// A hero's yaw at a Rally turned `turns` quarter turns: π/2 a turn (OBSERVED 1 at one turn,
/// INFERRED the others).
#[must_use]
pub fn yaw(turns: u8) -> f32 {
    f32::from(turns % 4) * std::f32::consts::FRAC_PI_2
}

/// A Rally of Heroes standing in a loaded club world (`Registry::raise_rally`).
#[derive(Clone, Debug)]
pub(crate) struct Rally {
    club: ClubId,
    anchor: BlockPos,
    turns: u8,
    tier: u8,
    /// Its points' objects, by number.
    points: BTreeMap<u8, ObjectId>,
    /// The heroes' objects, by point.
    heroes: BTreeMap<u8, ObjectId>,
}

impl Rally {
    /// The cell of point `slot`.
    fn cell(&self, slot: u8, data: &HeroData) -> Option<BlockPos> {
        let at = *data.points_of(self.tier).get(usize::from(slot))?;
        let [x, y, z] = turned(at, self.turns);
        let anchor = self.anchor;
        Some(BlockPos::new(anchor.x + x, anchor.y + y, anchor.z + z))
    }

    /// The quarter turns its objects are placed with, so that they face as the Rally does: a
    /// placed object's turn is −π/2 (crate::objects).
    fn object_turns(&self) -> u8 {
        (4 - self.turns % 4) % 4
    }
}

/// A hero's row on its club's adventure board (0x344 f0, `class_1405f3ca0`).
#[derive(Clone, Debug, PartialEq)]
pub struct BoardRow {
    /// The hero's entity.
    pub entity: EntityId,
    /// Its prefab.
    pub prefab: String,
    /// When its batch was rolled, Unix ms.
    pub rolled_ms: i64,
    /// When it came, Unix ms.
    pub summoned_ms: i64,
    /// Its stay in seconds.
    pub stay_s: i64,
    /// Where it stands: its cell's floor centre.
    pub position: [f32; 3],
    /// Its yaw ([`yaw`]).
    pub yaw: f32,
    /// Who summoned it.
    pub summoner: Option<AccountId>,
}

/// A club log entry of a hero change, for trvd's club log (types 33 to 35, FACT
/// `$ClubLogLine_NpcAdded`, `_NpcChanged`, `_NpcRemoved`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeroLog {
    /// The log type: 33 summoned, 35 banished.
    pub kind: u32,
    /// The member; `None` for a hero that came by itself.
    pub actor: Option<AccountId>,
    /// The hero's prefab, whose name key is `$prefabs_<path with _>_name` (research3: f7).
    pub prefab: String,
    /// The Clubits paid.
    pub cost: i64,
}

/// What a change of a Rally's heroes did, for trvd to show: its board's changed rows, the spawns
/// and despawns, the log entries.
#[derive(Debug)]
pub struct RallyChange {
    /// The club.
    pub club: ClubId,
    /// Its world.
    pub world: WorldId,
    /// The points whose heroes changed.
    pub slots: Vec<u8>,
    /// The spawns and despawns.
    pub events: Vec<Outgoing>,
    /// The log entries.
    pub log: Vec<HeroLog>,
    /// Clubits the club pays, a banish's.
    pub cost: i64,
}

impl RallyChange {
    fn new(club: ClubId, world: WorldId) -> Self {
        Self {
            club,
            world,
            slots: Vec::new(),
            events: Vec::new(),
            log: Vec::new(),
            cost: 0,
        }
    }
}

/// The fixtures a club's hero rolls weigh, with their tiers from 1: the club's placed ones (part
/// E's `placed`, tiers from 0 there), the Repose of Heroes among them, and its Rally at `tier`.
fn fixture_tiers(placed: &[(String, u8)], tier: u8) -> Vec<(String, u8)> {
    let mut tiers: Vec<(String, u8)> = (placed.iter())
        .filter(|(prefab, _)| !prefab.eq_ignore_ascii_case(RALLY))
        .map(|(prefab, tier)| (prefab.clone(), tier.saturating_add(1)))
        .collect();
    tiers.push((RALLY.to_owned(), tier));
    tiers
}

impl Registry {
    /// Raises the Rally of Heroes of the club world `world`, just loaded: its points, and the heroes
    /// its club holds there; those whose stay ended meanwhile leave at the next
    /// [`Registry::heroes_leave`], told as any departure. Nothing in a vault club's world or one
    /// with no live club.
    pub(crate) fn raise_rally(&mut self, world: WorldId) {
        let _ = self.raise(world);
    }

    /// Moves `world`'s Rally to where its club's fixtures put it now, after its Rally of Heroes
    /// fixture was placed, taken up or upgraded (part E): its points and heroes taken away and
    /// raised again there, every point's row in the change. `None` for a world with no Rally.
    pub fn move_rally(&mut self, world: WorldId) -> Option<RallyChange> {
        let old = self.rallies.remove(&world)?;
        let mut change = RallyChange::new(old.club, world);
        if let Some(instance) = self.instance_mut(world) {
            for id in old.heroes.values().chain(old.points.values()) {
                if let Some((_, events)) = instance.take_object(*id) {
                    change.events.extend(events);
                }
            }
        }
        change.events.extend(self.raise(world));
        change.slots = (0..MAX_POINTS)
            .filter_map(|slot| u8::try_from(slot).ok())
            .collect();
        Some(change)
    }

    /// Raises `world`'s Rally (`Registry::raise_rally`): the spawns of its points and heroes.
    fn raise(&mut self, world: WorldId) -> Vec<Outgoing> {
        let Some(instance) = self.instance(world) else {
            return Vec::new();
        };
        let (Some(club), Some(crate::clubs::ClubType::World)) =
            (instance.club(), instance.club_kind())
        else {
            return Vec::new();
        };
        let spawn = instance.spawn();
        let data = self.content().data.clubs().heroes.clone();
        let (anchor, turns, tier) = match self.placed_rally(club) {
            Some((place, tier)) => (
                BlockPos::new(place.at[0], place.at[1], place.at[2]),
                place.turns,
                tier.saturating_add(1),
            ),
            None => {
                let spot = &data.rally;
                let [sx, sy, sz] = [spawn.x, spawn.y, spawn.z].map(|v| v.floor() as i32);
                let at = BlockPos::new(sx + spot.at[0], sy + spot.at[1], sz + spot.at[2]);
                (at, spot.turns, spot.tier)
            }
        };
        let mut rally = Rally {
            club,
            anchor,
            turns,
            tier,
            points: BTreeMap::new(),
            heroes: BTreeMap::new(),
        };
        let mut events = Vec::new();
        let points = data.points_of(rally.tier).len();
        for slot in (0..points).filter_map(|slot| u8::try_from(slot).ok()) {
            let Some(cell) = rally.cell(slot, &data) else {
                continue;
            };
            let (id, shown) = self.show_server_object(world, &point_path(slot), cell, &rally);
            events.extend(shown);
            rally.points.insert(slot, id);
        }
        self.rallies.insert(world, rally);
        let heroes = self.club_heroes(club).unwrap_or_default();
        for (slot, hero) in heroes {
            events.extend(self.show_hero(world, slot, &hero.prefab));
        }
        debug!(world = %world, points, "a club world's Rally of Heroes raised");
        events
    }

    /// Where `club`'s placed Rally of Heroes stands and its tier from 0 (part E's fixtures); `None`
    /// when it placed none.
    fn placed_rally(&self, club: ClubId) -> Option<(libretrv_store::FixturePlace, u8)> {
        let book = self.clubs.as_ref()?;
        let book = book
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let found = book.club(club)?;
        (found.fixtures.owned.values())
            .filter(|owned| owned.prefab.eq_ignore_ascii_case(RALLY))
            .find_map(|owned| Some((owned.place?, owned.tier)))
    }

    /// The fixtures `club` placed and their tiers from 0 (part E's).
    fn placed_fixtures(&self, club: ClubId) -> Vec<(String, u8)> {
        let Some(book) = self.clubs.as_ref() else {
            return Vec::new();
        };
        let book = book
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(found) = book.club(club) else {
            return Vec::new();
        };
        (found.fixtures.owned.values())
            .filter(|owned| owned.place.is_some())
            .map(|owned| (owned.prefab.clone(), owned.tier))
            .collect()
    }

    /// The use of `subject` by `session`'s player at `now`: when it is a Hero Rally Point of its
    /// club's world, a hero summoned into each empty point of the Rally (module docs). `None` when
    /// `subject` is no Hero Rally Point.
    pub fn use_rally_point(
        &mut self,
        store: &mut Store,
        session: SessionId,
        subject: EntityId,
        now: Instant,
    ) -> Option<Result<RallyChange, HeroRefusal>> {
        let world = self.world_of(session)?;
        let rally = self.rallies.get(&world)?;
        let instance = self.instance(world)?;
        let slot = (rally.points.iter()).find_map(|(&slot, id)| {
            let point = instance.object(*id)?;
            (point.entity == Some(subject)).then_some(slot)
        })?;
        Some(self.summon(store, session, slot, now))
    }

    /// `session`'s player summons heroes into the empty points of its club's Rally, the point
    /// `slot` among them (module docs).
    fn summon(
        &mut self,
        store: &mut Store,
        session: SessionId,
        slot: u8,
        now: Instant,
    ) -> Result<RallyChange, HeroRefusal> {
        let (world, club, account) = self.rally_member(session)?;
        let held = self.club_heroes(club).unwrap_or_default();
        if held.contains_key(&slot) {
            return Err(HeroRefusal::HasHero);
        }
        let wall = self.wall_ms(now);
        let mut change = RallyChange::new(club, world);
        self.fill(store, world, wall, Some(account), &mut change)?;
        if change.slots.is_empty() {
            return Err(HeroRefusal::NoneLeft);
        }
        Ok(change)
    }

    /// Draws a hero into each empty point of `world`'s Rally at `wall` (Unix ms), summoned by
    /// `by`: stored, kept by the club, shown and logged in `change`.
    fn fill(
        &mut self,
        store: &mut Store,
        world: WorldId,
        wall: i64,
        by: Option<AccountId>,
        change: &mut RallyChange,
    ) -> Result<(), HeroRefusal> {
        let Some(rally) = self.rallies.get(&world) else {
            return Err(HeroRefusal::NoRally);
        };
        let (club, tier) = (rally.club, rally.tier);
        let content = std::sync::Arc::clone(self.content());
        let data = &content.data.clubs().heroes;
        let held = self.club_heroes(club).unwrap_or_default();
        let empty: Vec<u8> = (0..data.points_of(tier).len())
            .filter_map(|slot| u8::try_from(slot).ok())
            .filter(|slot| !held.contains_key(slot))
            .collect();
        let present: BTreeSet<String> = held.values().map(|hero| hero.prefab.clone()).collect();
        let seed = club.0.cast_unsigned().rotate_left(32) ^ wall.cast_unsigned();
        let tiers = fixture_tiers(&self.placed_fixtures(club), tier);
        let tiers: Vec<(&str, u8)> = (tiers.iter())
            .map(|(prefab, tier)| (prefab.as_str(), *tier))
            .collect();
        let drawn = draw(
            &content.activities.heroes,
            &tiers,
            &present,
            empty.len(),
            seed,
        );
        let [least, most] = data.arrival_s;
        for (n, (slot, prefab)) in empty.into_iter().zip(drawn).enumerate() {
            let Some(source) = content.activities.source(&prefab) else {
                warn!(prefab, "a club hero has no 0x336; it is not summoned");
                continue;
            };
            let spread = u64::try_from(most - least + 1).unwrap_or(1);
            let mixed = crate::worldgen::mix(seed ^ u64::try_from(n).unwrap_or_default());
            let late = least + i64::try_from(mixed % spread).unwrap_or_default();
            let hero = Hero {
                prefab: prefab.clone(),
                rolled_ms: wall,
                summoned_ms: wall + late * 1_000,
                stay_s: source.rotation.round() as i64,
                summoner: by,
            };
            if let Err(error) = store.clubs().put_hero(&hero.row(club, slot)) {
                warn!(%error, "a club hero could not be stored; it is not summoned");
                return Err(HeroRefusal::Store);
            }
            self.change_heroes(club, |heroes| {
                heroes.insert(slot, hero);
            });
            change.events.extend(self.show_hero(world, slot, &prefab));
            change.slots.push(slot);
            change.log.push(HeroLog {
                kind: 33,
                actor: by,
                prefab,
                cost: 0,
            });
        }
        Ok(())
    }

    /// `session`'s player banishes the hero at its club's point `slot`, which its club pays the
    /// hero's 0x336 s1.6 Clubits for with `pay` (module docs), refused when it does not.
    ///
    /// # Errors
    ///
    /// The [`HeroRefusal`]; nothing changed then.
    pub fn banish_hero(
        &mut self,
        store: &mut Store,
        session: SessionId,
        slot: u8,
        pay: impl FnOnce(&mut Store, ClubId, i64) -> bool,
    ) -> Result<RallyChange, HeroRefusal> {
        let (world, club, account) = self.rally_member(session)?;
        let held = self.club_heroes(club).unwrap_or_default();
        let hero = held.get(&slot).ok_or(HeroRefusal::NoHero)?;
        let cost = (self.content().activities.source(&hero.prefab)).map_or(0, |source| source.cost);
        if !pay(store, club, cost) {
            return Err(HeroRefusal::CannotPay);
        }
        let mut change = RallyChange::new(club, world);
        change.cost = cost;
        change.log.push(HeroLog {
            kind: 35,
            actor: Some(account),
            prefab: hero.prefab.clone(),
            cost,
        });
        self.send_away(store, world, club, slot, &mut change)?;
        Ok(change)
    }

    /// The heroes of every loaded club world whose stay ended by `now`, gone, and with
    /// `refill_after_stay` new ones in their points (module docs).
    pub fn heroes_leave(&mut self, store: &mut Store, now: Instant) -> Vec<RallyChange> {
        let wall = self.wall_ms(now);
        let worlds: Vec<WorldId> = self.rallies.keys().copied().collect();
        let refill = self.content().data.clubs().heroes.refill_after_stay;
        worlds
            .into_iter()
            .filter_map(|world| self.leave_ended(store, world, wall, refill))
            .collect()
    }

    /// The heroes of `world`'s Rally whose stay ended by `wall` (Unix ms), gone, and with
    /// `refill` new ones drawn; `None` when none left.
    fn leave_ended(
        &mut self,
        store: &mut Store,
        world: WorldId,
        wall: i64,
        refill: bool,
    ) -> Option<RallyChange> {
        let club = self.rallies.get(&world)?.club;
        let held = self.club_heroes(club)?;
        let ended: Vec<u8> = (held.iter())
            .filter(|(_, hero)| hero.leaves_ms() <= wall)
            .map(|(&slot, _)| slot)
            .collect();
        if ended.is_empty() {
            return None;
        }
        let mut change = RallyChange::new(club, world);
        for slot in ended {
            if self
                .send_away(store, world, club, slot, &mut change)
                .is_err()
            {
                return Some(change);
            }
        }
        if refill && let Err(refusal) = self.fill(store, world, wall, None, &mut change) {
            debug!(%refusal, "no hero came after a stay");
        }
        Some(change)
    }

    /// Takes the hero at `club`'s point `slot` away: its row, the club's, its object in `world`.
    fn send_away(
        &mut self,
        store: &mut Store,
        world: WorldId,
        club: ClubId,
        slot: u8,
        change: &mut RallyChange,
    ) -> Result<(), HeroRefusal> {
        if let Err(error) = store.clubs().remove_hero(club, slot) {
            warn!(%error, "a club hero could not be taken from the store; it stays");
            return Err(HeroRefusal::Store);
        }
        self.change_heroes(club, |heroes| {
            heroes.remove(&slot);
        });
        let hero = (self.rallies.get_mut(&world)).and_then(|rally| rally.heroes.remove(&slot));
        let point = (self.rallies.get(&world)).and_then(|rally| rally.points.get(&slot).copied());
        if let Some(instance) = self.instance_mut(world) {
            if let Some((_, events)) = hero.and_then(|hero| instance.take_object(hero)) {
                change.events.extend(events);
            }
            // The hero stood on its point's cell (module docs).
            if let Some(point) = point {
                instance.reclaim_cell(point);
            }
        }
        change.slots.push(slot);
        Ok(())
    }

    /// The club whose Rally stands in the world of `session`'s player, if its rank there holds
    /// ControlNPC: the world, the club and the player's account.
    fn rally_member(
        &self,
        session: SessionId,
    ) -> Result<(WorldId, ClubId, AccountId), HeroRefusal> {
        let (world, instance) = self.located(session).map_err(|_| HeroRefusal::NoRally)?;
        let rally = self.rallies.get(&world).ok_or(HeroRefusal::NoRally)?;
        let account = (instance.player_state(session))
            .map(|player| player.account)
            .ok_or(HeroRefusal::NoRally)?;
        let standing = instance.club_standing(account);
        if !standing.is_some_and(|standing| standing.has(Permission::ControlNpc)) {
            return Err(HeroRefusal::NoPermission);
        }
        Ok((world, rally.club, account))
    }

    /// Shows the hero `prefab` on point `slot` of `world`'s Rally.
    fn show_hero(&mut self, world: WorldId, slot: u8, prefab: &str) -> Vec<Outgoing> {
        let Some(rally) = self.rallies.get(&world).cloned() else {
            return Vec::new();
        };
        let data = self.content().data.clubs().heroes.clone();
        let Some(cell) = rally.cell(slot, &data) else {
            return Vec::new();
        };
        let (id, events) = self.show_server_object(world, prefab, cell, &rally);
        if let Some(rally) = self.rallies.get_mut(&world) {
            rally.heroes.insert(slot, id);
        }
        // The hero stands on its point's cell (module docs).
        let point = rally.points.get(&slot).copied();
        if let (Some(point), Some(instance)) = (point, self.instance_mut(world)) {
            instance.reclaim_cell(point);
        }
        events
    }

    /// Shows `path` on `cell` of `world`, turned with `rally`: a server object the store does not
    /// hold, its id the negative of its entity's.
    fn show_server_object(
        &mut self,
        world: WorldId,
        path: &str,
        cell: BlockPos,
        rally: &Rally,
    ) -> (ObjectId, Vec<Outgoing>) {
        let entity = self.next_entity_id();
        let id = ObjectId(-i64::try_from(entity.0).unwrap_or(i64::MAX));
        let object = ObjectView {
            id,
            path: path.to_owned(),
            cell,
            rotation: rally.object_turns(),
            owner: None,
            entity: Some(entity),
        };
        let events = (self.instance_mut(world))
            .map(|instance| instance.add_object(object).1)
            .unwrap_or_default();
        (id, events)
    }

    /// The heroes `club` holds, as the book keeps them.
    fn club_heroes(&self, club: ClubId) -> Option<Heroes> {
        let book = self.clubs.as_ref()?;
        let book = book
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Some(book.club(club)?.heroes.clone())
    }

    /// Changes the heroes `club` holds in the book with `change`.
    fn change_heroes(&self, club: ClubId, change: impl FnOnce(&mut Heroes)) {
        let Some(book) = self.clubs.as_ref() else {
            return;
        };
        let mut book = book
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(heroes) = book.heroes_mut(club) {
            change(heroes);
        }
    }

    /// The adventure board of `world`'s Rally, its points' rows in order, `None` for a point with
    /// no hero; `None` for a world with no Rally.
    #[must_use]
    pub fn rally_board(&self, world: WorldId) -> Option<[Option<BoardRow>; MAX_POINTS]> {
        let rally = self.rallies.get(&world)?;
        let instance = self.instance(world)?;
        let held = self.club_heroes(rally.club)?;
        let mut rows: [Option<BoardRow>; MAX_POINTS] = Default::default();
        for (slot, hero) in held {
            let Some(object) = (rally.heroes.get(&slot)).and_then(|id| instance.object(*id)) else {
                continue;
            };
            let (Some(entity), Some(row)) = (object.entity, rows.get_mut(usize::from(slot))) else {
                continue;
            };
            let [x, y, z] = object.cell.to_array().map(|v| v as f32);
            *row = Some(BoardRow {
                entity,
                prefab: hero.prefab,
                rolled_ms: hero.rolled_ms,
                summoned_ms: hero.summoned_ms,
                stay_s: hero.stay_s,
                position: [x + 0.5, y, z + 0.5],
                yaw: yaw(rally.turns),
                summoner: hero.summoner,
            });
        }
        Some(rows)
    }

    /// Whether `world`'s Rally holds a hero: it cannot be upgraded or removed then (FACT, the
    /// exe's code 6 HasAdventureNpc; part E's).
    #[must_use]
    pub fn rally_has_heroes(&self, world: WorldId) -> bool {
        self.rallies
            .get(&world)
            .is_some_and(|rally| !rally.heroes.is_empty())
    }
}
