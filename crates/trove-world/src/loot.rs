//! Loot: what falls for a player, and how it reaches the player (the gear plan's seam with the
//! worlds work, docs/gear-plan.md steps 8b-2 and 13; docs/research/gear-inventory.md section 5).
//!
//! Worlds' drop tables (`trove_world::drops`) decide what a mob, a boss, a chest, an ore or a
//! plant gives and to whom, as a [`LootDrop`] of [`ItemStack`]s, and hand it to
//! [`Registry::drop_loot`]. Every stack falls as a loot cube (kind 46) at [`LootDrop::at`], owned
//! by the drop's owner, the one player who may collect it (FACT, `FUN_14076af20`):
//!
//! - A stack that collects itself (everything but gear and gems) goes into the owner's inventory
//!   at once ([`crate::Inventory::add`]) and its cube flies to the owner, the official form of a
//!   mined ore (OBSERVED, section 5.5): every player present sees the cube appear and fly
//!   ([`WorldEvent::LootCollected`]).
//! - Gear and gems, and a stack the inventory has no room for, wait: the cube appears tossed up
//!   ([`WorldEvent::LootSpawned`]) and stays until its owner loots it ([`Registry::loot`]: the
//!   client's `Loot (id)` names one cube, `Loot (0)` every cube, within [`LOOT_REACH`], the
//!   gear among them only from the owner's loot-all rarity up; FACT, `FUN_1408ce690`), then flies
//!   to it ([`WorldEvent::LootPickedUp`]). Which official cubes waited is OBSERVED only in count
//!   (57 of S1's 667, 11 of them the own player's, looted 1.75 to 11.75 s after their spawn);
//!   that gear and gems wait is INFERRED, and so ours. A waiting cube goes after
//!   `lifetime` (tuning.yaml's `loot`, ours) or when its owner leaves the world.
//!
//! A cube goes when its flight is over ([`WorldEvent::LootGone`]), and the owner gets a "+n"
//! notice of what it gained ([`WorldEvent::LootNoticed`]).
//!
//! A broken block's item comes with no cube ([`Registry::credit_loot`]): it goes into the
//! breaker's inventory with its notice, the client having drawn its own cube, and a stack without
//! room is lost (FACT, docs/research/drops.md).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::{info, warn};
use trove_content::tables::{ItemCatalog, ItemDef};
use trove_store::WorldId;

use crate::data::Loot;
use crate::error::WorldError;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::Position;
use crate::inventory::{ContainerKind, DecayStatus, InventoryRefusal, InventoryUpdate, ItemData};
use crate::registry::{Act, Registry};

/// Items of one kind that are not yet anyone's: what a drop, a grant or a chest gives. It becomes
/// an entity, under a new id from the registry's counter, when it goes into an inventory.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemStack {
    /// The item's prefab path, relative to `prefabs/` and without the extension, as the item
    /// catalog names it (`trove_content::tables::ItemCatalog`; ASCII case ignored).
    pub prefab: String,
    /// How many, at least 1.
    pub count: u32,
    /// What the item holds beyond its prefab: [`ItemData::Plain`] for everything but rolled gear
    /// and gems.
    pub data: ItemData,
    /// The decay statuses it keeps ([`crate::inventory::Inventory::decay`]); empty for an item
    /// whose clocks begin as it comes.
    pub decay: Vec<DecayStatus>,
}

impl ItemStack {
    /// `count` of the prefab `prefab`, with nothing beyond the prefab.
    pub fn new(prefab: impl Into<String>, count: u32) -> Self {
        Self {
            prefab: prefab.into(),
            count,
            data: ItemData::Plain,
            decay: Vec::new(),
        }
    }

    /// This stack holding `data` (a rolled piece of gear, a gem).
    #[must_use]
    pub fn with_data(mut self, data: ItemData) -> Self {
        self.data = data;
        self
    }

    /// This stack keeping the decay statuses `decay` (an item bought back as it went).
    #[must_use]
    pub fn with_decay(mut self, decay: Vec<DecayStatus>) -> Self {
        self.decay = decay;
        self
    }
}

/// Loot for one player, falling at one place.
#[derive(Clone, Debug, PartialEq)]
pub struct LootDrop {
    /// The player it is for, who must be in the world it falls in. From gear step 13 it is the
    /// cubes' owner, the one player who may collect them (the cube's field 2, FACT,
    /// `FUN_14076af20`).
    pub owner: SessionId,
    /// Where it falls: from step 13, where its cubes appear. Unused until then.
    pub at: Position,
    /// The items, in the order they fall.
    pub items: Vec<ItemStack>,
}

/// How fast a cube flies to its collector, in blocks a second: its flight time is the distance
/// over it (FACT: the cube's constructor `0x14076a570` sets 20.0 at +0x4C8, which the collection
/// `FUN_14076b410` divides the distance by).
pub const CUBE_FLIGHT_SPEED: f32 = 20.0;

/// How fast a cube is tossed up, in blocks a second (FACT `FUN_14076aff0`; OBSERVED on every cube).
pub(crate) const CUBE_TOSS_SPEED: f32 = 11.0;

/// How near a cube must be to the player for `Loot` to collect it, in blocks (FACT: the radius
/// `0x40E00000` of `FUN_1408ce690`).
pub const LOOT_REACH: f32 = 7.0;

/// The most cubes one world keeps waiting; the oldest goes first beyond it (ours, a bound on what
/// a drop table or an admin can leave lying).
pub const MAX_WAITING: usize = 512;

/// A loot cube (entity kind 46, docs/research/gear-inventory.md section 5): it appears at
/// [`LootCube::at`] holding its item, and flies to its owner at once when it collects itself, or
/// when the owner loots it.
#[derive(Clone, Debug, PartialEq)]
pub struct LootCube {
    /// The cube's entity.
    pub cube: EntityId,
    /// The entity of the item it holds, a copy of what went into the inventory under an id of its
    /// own (OBSERVED: the bag's item had another id than the cube's).
    pub item: EntityId,
    /// The player entity that owns it and collects it.
    pub owner: EntityId,
    /// The item's prefab path, as [`ItemStack::prefab`].
    pub prefab: String,
    /// How many.
    pub count: u32,
    /// What the item holds beyond its prefab (a rolled piece's rarity and rolls, a gem's tier),
    /// which the client reads off the cube for its rarity's effects and its fit (FACT, section
    /// 5.1).
    pub data: ItemData,
    /// Whether it collects itself (its own section's field 7); `false` for one that waits for its
    /// owner's `Loot`.
    pub collects_itself: bool,
    /// Where it appears.
    pub at: Position,
    /// The velocity it is thrown up at: the client's own form for a cube it makes, 11 blocks a
    /// second along `(dx, 1, dz)` for a horizontal unit `(dx, dz)` (FACT, `FUN_14076aff0`); the
    /// direction is the cube's own (ours).
    pub toss: [f32; 3],
    /// Its flight to the owner, in seconds: the distance over [`CUBE_FLIGHT_SPEED`]; 0 for a cube
    /// that waits, until it is looted.
    pub flight: f32,
    /// The sound it carries, its own section's field 10: empty but on a drop's ([`crate::effects`]).
    pub sound: String,
}

/// A cube waiting for its owner's `Loot` (module docs).
#[derive(Clone, Debug)]
struct Waiting {
    cube: LootCube,
    owner: SessionId,
    stack: ItemStack,
    until: Instant,
    /// Whether its looting counts as play ([`Act::Gained`]): not for an admin's grant.
    counted: bool,
}

/// An item in a notice: its name key, how many and whether it went to the build bag.
type Noticed = (String, u32, bool);

/// The cubes in flight and the notices due of one world (crate::instance's tick sends them).
#[derive(Clone, Debug, Default)]
pub(crate) struct LootClock {
    /// Each cube in flight: when it goes, and where it is.
    flying: Vec<(Instant, EntityId, Position)>,
    /// Per player: when its first unnoticed item came, and the items, in the order they came.
    unnoticed: BTreeMap<SessionId, (Instant, Vec<Noticed>)>,
    /// The cubes waiting for their owners, oldest first.
    waiting: Vec<Waiting>,
}

impl LootClock {
    /// `cube` at `at` flies until `until`.
    pub(crate) fn fly(&mut self, cube: EntityId, at: Position, until: Instant) {
        self.flying.push((until, cube, at));
    }

    /// `count` of the item whose notice entry is `entry` ([`notice_entry`]) reached `session`'s
    /// player at `now`, for its notice.
    pub(crate) fn notice(
        &mut self,
        session: SessionId,
        (name_key, block): (String, bool),
        count: u32,
        now: Instant,
    ) {
        let (_, items) = self.unnoticed.entry(session).or_insert((now, Vec::new()));
        match items.iter_mut().find(|(key, ..)| *key == name_key) {
            Some((_, held, _)) => *held = held.saturating_add(count),
            None => items.push((name_key, count, block)),
        }
    }

    /// `waiting` waits for its owner; the oldest waiting cube goes beyond [`MAX_WAITING`],
    /// returned so that the players present are told.
    fn wait(&mut self, waiting: Waiting) -> Option<(EntityId, Position)> {
        self.waiting.push(waiting);
        (self.waiting.len() > MAX_WAITING).then(|| {
            let oldest = self.waiting.remove(0);
            (oldest.cube.cube, oldest.cube.at)
        })
    }

    /// The waiting cubes of `owner` that `pick` takes, out of the clock, in the order they fell.
    fn take_waiting(&mut self, owner: SessionId, pick: impl Fn(&LootCube) -> bool) -> Vec<Waiting> {
        let (taken, kept): (Vec<_>, Vec<_>) = self
            .waiting
            .drain(..)
            .partition(|waiting| waiting.owner == owner && pick(&waiting.cube));
        self.waiting = kept;
        taken
    }

    /// Puts back a cube [`LootClock::take_waiting`] took that its owner could not hold, in its
    /// place by age.
    fn rewait(&mut self, waiting: Waiting) {
        let at = self
            .waiting
            .iter()
            .position(|held| held.until > waiting.until)
            .unwrap_or(self.waiting.len());
        self.waiting.insert(at, waiting);
    }

    /// When the waiting cube `cube` would have gone.
    fn waiting_until(&self, cube: EntityId) -> Option<Instant> {
        self.waiting
            .iter()
            .find(|waiting| waiting.cube.cube == cube)
            .map(|waiting| waiting.until)
    }

    /// The cubes waiting in this world, oldest first (for a newcomer's view and tests).
    pub(crate) fn waiting(&self) -> impl Iterator<Item = &LootCube> {
        self.waiting.iter().map(|waiting| &waiting.cube)
    }

    /// What is due by `now` for the players `present`: each cube whose flight is over goes, to
    /// every player present ([`WorldEvent::LootGone`]), and so does each waiting cube whose
    /// lifetime ran out or whose owner is not present; each player's notice once `notice_after`
    /// has passed since its first item, `notice_items` items a notice
    /// ([`WorldEvent::LootNoticed`], each of `loot`). A player no longer present loses its
    /// notice.
    pub(crate) fn due(
        &mut self,
        now: Instant,
        present: &[SessionId],
        loot: &Loot,
    ) -> Vec<Outgoing> {
        let mut events = Vec::new();
        let (mut gone, flying): (Vec<_>, Vec<_>) = self
            .flying
            .drain(..)
            .partition(|(until, _, _)| *until <= now);
        self.flying = flying;
        let (expired, waiting): (Vec<_>, Vec<_>) = self
            .waiting
            .drain(..)
            .partition(|waiting| waiting.until <= now || !present.contains(&waiting.owner));
        self.waiting = waiting;
        gone.extend(
            expired
                .into_iter()
                .map(|waiting| (now, waiting.cube.cube, waiting.cube.at)),
        );
        for (_, cube, at) in gone {
            let event = WorldEvent::LootGone { cube, at };
            events.extend(present.iter().map(|&to| Outgoing::new(to, event.clone())));
        }
        self.unnoticed
            .retain(|session, _| present.contains(session));
        let ready: Vec<SessionId> = self
            .unnoticed
            .iter()
            .filter(|(_, (since, _))| now.saturating_duration_since(*since) >= loot.notice_after)
            .map(|(session, _)| *session)
            .collect();
        for session in ready {
            if let Some((_, items)) = self.unnoticed.remove(&session) {
                for chunk in items.chunks(loot.notice_items) {
                    let event = WorldEvent::LootNoticed {
                        items: chunk.to_vec(),
                    };
                    events.push(Outgoing::new(session, event));
                }
            }
        }
        events
    }
}

/// The toss of [`LootCube::toss`] for the cube `cube`: a horizontal direction of the cube's id,
/// `(dx, 1, dz)` scaled to 11 blocks a second.
pub(crate) fn toss(cube: EntityId) -> [f32; 3] {
    // A golden-ratio turn per id spreads the directions of cubes that fall together.
    #[allow(clippy::cast_precision_loss)]
    let turn = (cube.0 % 1024) as f32 * 2.399_963;
    let (dz, dx) = turn.sin_cos();
    let scale = CUBE_TOSS_SPEED / 2.0f32.sqrt();
    [dx * scale, scale, dz * scale]
}

/// What a drop or a pick-up did.
#[derive(Clone, Debug, PartialEq)]
pub struct LootOutcome {
    /// For the players present: to every one, [`WorldEvent::LootCollected`] for each stack that
    /// went in at once, [`WorldEvent::LootSpawned`] for each cube that waits and
    /// [`WorldEvent::LootPickedUp`] for each waiting cube looted; to the owner,
    /// [`crate::WorldEvent::InventoryChanged`] (or [`crate::WorldEvent::EquipmentChanged`]) with
    /// every slot the items filled; to each other player, the same event with the slots of the
    /// containers they are shown ([`InventoryUpdate::for_others`]), when there are any.
    pub events: Vec<Outgoing>,
    /// The stacks that went into the owner's inventory, in order.
    pub given: Vec<ItemStack>,
    /// The stacks that did not go in at once, each with the reason: those of
    /// [`InventoryRefusal::NoRoom`] wait as cubes ([`LootOutcome::waiting`]), those of a prefab
    /// the item catalog lacks are lost (and logged).
    pub left: Vec<(ItemStack, InventoryRefusal)>,
    /// The cubes that flew to the owner, in order: of a drop, the stacks that went in at once; of
    /// a pick-up, the cubes looted.
    pub cubes: Vec<LootCube>,
    /// The cubes of a drop that wait for the owner's `Loot`, in order: gear, gems, and what found
    /// no room.
    pub waiting: Vec<LootCube>,
}

impl LootOutcome {
    fn empty() -> Self {
        Self {
            events: Vec::new(),
            given: Vec::new(),
            left: Vec::new(),
            cubes: Vec::new(),
            waiting: Vec::new(),
        }
    }
}

/// Whether the item `def` waits for its owner's `Loot` rather than collect itself (module docs:
/// gear and gems; INFERRED).
fn waits(def: &ItemDef) -> bool {
    def.gear.is_some() || def.gem.is_some()
}

/// The rarity the loot-all filter reads of `cube` of `def`: its own, else its prefab's.
fn rarity_of(cube: &LootCube, def: &ItemDef) -> i64 {
    cube.data.rarity().unwrap_or(def.rarity)
}

/// The flight time of a cube at `at` to a player standing at `standing`: the distance over
/// [`CUBE_FLIGHT_SPEED`].
#[allow(clippy::cast_possible_truncation)]
pub(crate) fn flight(standing: Position, at: Position) -> f32 {
    (standing.distance_squared(at).sqrt() as f32) / CUBE_FLIGHT_SPEED
}

/// The entry of the item `prefab` in its notice: its name key (its prefab's 0x62 field 1, else the
/// path) and whether it goes to the build bag, which the entry's field 0 flags (OBSERVED: 1 for a
/// block credit, 0 for an item from a cube, in four goldens; INFERRED for any other build-bag
/// item, a placed object coming back among them).
fn notice_entry(items: &ItemCatalog, prefab: &str) -> (String, bool) {
    items.get(prefab).map_or_else(
        || (prefab.to_owned(), false),
        |item| {
            let bag = ContainerKind::for_category(&item.category);
            (item.name_key.clone(), bag == ContainerKind::Build)
        },
    )
}

/// Which waiting cubes a `Loot` names ([`Registry::loot`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LootPick {
    /// `Loot (id)`: the one cube of that entity.
    One(EntityId),
    /// `Loot (0)`: every cube in reach, gear only from the loot-all rarity up (the player's own
    /// section field 28, which `SetMinLootAllRarity` sets; FACT, section 5.3).
    All {
        /// The lowest rarity of gear it takes.
        min_rarity: i64,
    },
}

impl Registry {
    /// Gives `drop` to its owner in `world`, at `now` (module docs): each stack that collects
    /// itself goes into the owner's inventory in turn, all of it or nothing
    /// ([`crate::Inventory::add`]: into the container its category names, onto a stack of the same
    /// item first), its cube flying to the owner; gear, gems and a stack without room wait as
    /// cubes for the owner's [`Registry::loot`]. The outcome says which went, which wait and what
    /// the players present are told. The registry writes the change to the store at its next flush
    /// ([`Registry::flush_due`]).
    ///
    /// Each cube that flies goes when its flight is over and the owner's notice follows, which
    /// the world's tick sends ([`Registry::tick`]), `now` timing both; a waiting cube goes after
    /// its lifetime (tuning.yaml's `loot`) or when its owner leaves the world.
    ///
    /// The contract for worlds' drop tables: call it when the source gives its loot (a mob or a
    /// boss at its death, a chest or an ore when it breaks), with stacks of prefabs the item
    /// catalog has; send [`LootOutcome::events`] like any other events; the call never fails for a
    /// stack, which is reported in [`LootOutcome::left`] instead.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownWorld`] when `world` is not loaded, [`WorldError::UnknownSession`]
    /// when the owner is not in it; nothing changes then.
    pub fn drop_loot(
        &mut self,
        world: WorldId,
        drop: LootDrop,
        now: Instant,
    ) -> Result<LootOutcome, WorldError> {
        self.give_loot(world, drop.owner, drop.items, (Some(drop.at), true), now)
    }

    /// [`Registry::drop_loot`] of an admin's grant: what it gives, now or when its cubes are
    /// looted, counts as no play (badges and leaderboards design section 2.1).
    ///
    /// # Errors
    ///
    /// As [`Registry::drop_loot`].
    pub fn grant_loot(
        &mut self,
        world: WorldId,
        drop: LootDrop,
        now: Instant,
    ) -> Result<LootOutcome, WorldError> {
        self.give_loot(world, drop.owner, drop.items, (Some(drop.at), false), now)
    }

    /// Gives `items` to the player of `owner` in `world` at `now` as [`Registry::drop_loot`]
    /// does, with no cube (module docs): a broken block's item, whose cube the client draws. Each
    /// stack goes into the inventory in turn, all of it or nothing, and joins the owner's notice;
    /// one without room is lost and logged, reported in [`LootOutcome::left`].
    ///
    /// # Errors
    ///
    /// As [`Registry::drop_loot`].
    pub fn credit_loot(
        &mut self,
        world: WorldId,
        owner: SessionId,
        items: Vec<ItemStack>,
        now: Instant,
    ) -> Result<LootOutcome, WorldError> {
        self.give_loot(world, owner, items, (None, true), now)
    }

    /// [`Registry::drop_loot`] of `items` for the player of `session`, their cubes falling `at`, or
    /// with no cube at all ([`Registry::credit_loot`]); what it gives is play ([`Act::Gained`])
    /// when `counted`.
    fn give_loot(
        &mut self,
        world: WorldId,
        session: SessionId,
        items: Vec<ItemStack>,
        (at, counted): (Option<Position>, bool),
        now: Instant,
    ) -> Result<LootOutcome, WorldError> {
        let mut outcome = LootOutcome::empty();
        let wall = self.wall_ms(now);
        let (account, update) = {
            let instance = self
                .instance_mut(world)
                .ok_or(WorldError::UnknownWorld(world))?;
            let content = Arc::clone(instance.content());
            let ids = instance.ids().clone();
            let player = instance
                .player_mut(session)
                .ok_or(WorldError::UnknownSession(session))?;
            let (account, owner, standing) = (player.account, player.entity, player.position);
            let mut update = InventoryUpdate::default();
            let mut waiting = Vec::new();
            for stack in items {
                let Some(def) = content.items.get(&stack.prefab) else {
                    warn!(
                        world = %world,
                        session = %session,
                        prefab = %stack.prefab,
                        count = stack.count,
                        "loot of an item the catalog lacks is lost"
                    );
                    outcome.left.push((stack, InventoryRefusal::UnknownItem));
                    continue;
                };
                let Some(at) = at else {
                    match player.inventory.add(&stack, &content.items, &ids, wall) {
                        Ok(change) => {
                            update.merge(change);
                            outcome.given.push(stack);
                        }
                        Err(refusal) => {
                            info!(
                                world = %world,
                                session = %session,
                                prefab = %stack.prefab,
                                ?refusal,
                                "an item credited without a cube finds no room and is lost"
                            );
                            outcome.left.push((stack, refusal));
                        }
                    }
                    continue;
                };
                let cube = ids.next();
                let mut made = LootCube {
                    cube,
                    item: ids.next(),
                    owner,
                    prefab: stack.prefab.clone(),
                    count: stack.count,
                    data: stack.data.clone(),
                    collects_itself: false,
                    at,
                    toss: toss(cube),
                    flight: 0.0,
                    sound: String::new(),
                };
                if !waits(def) {
                    match player.inventory.add(&stack, &content.items, &ids, wall) {
                        Ok(change) => {
                            update.merge(change);
                            made.collects_itself = true;
                            made.flight = flight(standing, at);
                            outcome.cubes.push(made);
                            outcome.given.push(stack);
                            continue;
                        }
                        Err(refusal) => outcome.left.push((stack.clone(), refusal)),
                    }
                }
                waiting.push((made, stack));
            }
            if at.is_none() {
                for stack in &outcome.given {
                    let entry = notice_entry(&content.items, &stack.prefab);
                    instance
                        .loot_clock()
                        .notice(session, entry, stack.count, now);
                }
            }
            for cube in &outcome.cubes {
                let until = now + Duration::from_secs_f32(cube.flight);
                instance.loot_clock().fly(cube.cube, cube.at, until);
                instance.loot_clock().notice(
                    session,
                    notice_entry(&content.items, &cube.prefab),
                    cube.count,
                    now,
                );
                let told = instance.to_all(&WorldEvent::LootCollected(cube.clone()));
                outcome.events.extend(told);
            }
            for (cube, stack) in waiting {
                let told = instance.to_all(&WorldEvent::LootSpawned(cube.clone()));
                outcome.events.extend(told);
                outcome.waiting.push(cube.clone());
                let pushed_out = instance.loot_clock().wait(Waiting {
                    cube,
                    owner: session,
                    stack,
                    until: now + content.data.tuning().loot.lifetime,
                    counted,
                });
                if let Some((gone, at)) = pushed_out {
                    let told = instance.to_all(&WorldEvent::LootGone { cube: gone, at });
                    outcome.events.extend(told);
                }
            }
            (account, update)
        };
        self.note_inventory(account, &update, None);
        for stack in outcome.given.iter().filter(|_| counted) {
            self.note_act(session, Act::Gained(stack.prefab.clone(), stack.count));
        }
        outcome
            .events
            .extend(self.gear_outcome(session, update, &[]));
        Ok(outcome)
    }

    /// The player of `session` loots at `now` the waiting cubes `pick` names that it owns within
    /// [`LOOT_REACH`] (module docs; FACT, `FUN_1408ce690`, `FUN_14076af20`): each goes into its
    /// inventory in turn, all of it or nothing, flies to it ([`WorldEvent::LootPickedUp`] to every
    /// player present), goes when its flight is over and joins the owner's notice; the
    /// inventory's change follows as a drop's does. A cube the inventory has no room for stays.
    /// Nothing to loot is an empty outcome: the client asks only when something fits (FACT,
    /// `FUN_140490f80`), so a refusal has no answer.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world.
    pub fn loot(
        &mut self,
        session: SessionId,
        pick: LootPick,
        now: Instant,
    ) -> Result<LootOutcome, WorldError> {
        let mut outcome = LootOutcome::empty();
        let wall = self.wall_ms(now);
        let (account, update, gained) = {
            let instance = self.located_mut(session)?;
            let content = Arc::clone(instance.content());
            let ids = instance.ids().clone();
            let (owner, standing) = {
                let player = instance
                    .player(session)
                    .ok_or(WorldError::UnknownSession(session))?;
                (player.entity, player.position)
            };
            let near = |cube: &LootCube| {
                standing.distance_squared(cube.at).sqrt() <= f64::from(LOOT_REACH)
            };
            let taken = instance.loot_clock().take_waiting(session, |cube| {
                near(cube)
                    && match pick {
                        LootPick::One(entity) => cube.cube == entity,
                        LootPick::All { min_rarity } => {
                            content.items.get(&cube.prefab).is_none_or(|def| {
                                def.gear.is_none() || rarity_of(cube, def) >= min_rarity
                            })
                        }
                    }
            });
            let mut update = InventoryUpdate::default();
            let mut kept = Vec::new();
            let mut gained = Vec::new();
            let account = {
                let player = instance
                    .player_mut(session)
                    .ok_or(WorldError::UnknownSession(session))?;
                for mut waiting in taken {
                    let stack = &waiting.stack;
                    match player.inventory.add(stack, &content.items, &ids, wall) {
                        Ok(change) => {
                            update.merge(change);
                            if waiting.counted {
                                gained.push(Act::Gained(stack.prefab.clone(), stack.count));
                            }
                            waiting.cube.flight = flight(standing, waiting.cube.at);
                            outcome.given.push(waiting.stack);
                            outcome.cubes.push(waiting.cube);
                        }
                        Err(refusal) => {
                            outcome.left.push((stack.clone(), refusal));
                            kept.push(waiting);
                        }
                    }
                }
                player.account
            };
            for mut waiting in kept {
                waiting.until = instance
                    .loot_clock()
                    .waiting_until(waiting.cube.cube)
                    .unwrap_or(now + content.data.tuning().loot.lifetime);
                instance.loot_clock().rewait(waiting);
            }
            for cube in &outcome.cubes {
                let until = now + Duration::from_secs_f32(cube.flight);
                instance.loot_clock().fly(cube.cube, cube.at, until);
                instance.loot_clock().notice(
                    session,
                    notice_entry(&content.items, &cube.prefab),
                    cube.count,
                    now,
                );
                let told = instance.to_all(&WorldEvent::LootPickedUp {
                    cube: cube.cube,
                    collector: owner,
                    flight: cube.flight,
                });
                outcome.events.extend(told);
            }
            (account, update, gained)
        };
        self.note_inventory(account, &update, None);
        for act in gained {
            self.note_act(session, act);
        }
        outcome
            .events
            .extend(self.gear_outcome(session, update, &[]));
        Ok(outcome)
    }

    /// The cubes waiting for their owners in `world`, oldest first; none for a world not loaded.
    #[must_use]
    pub fn waiting_loot(&self, world: WorldId) -> Vec<LootCube> {
        self.instance(world)
            .map(|instance| instance.loot_waiting().cloned().collect())
            .unwrap_or_default()
    }
}
