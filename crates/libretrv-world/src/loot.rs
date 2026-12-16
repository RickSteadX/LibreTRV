//! Loot: what falls for a player, and how it reaches the player
//! (docs/research/gear-inventory.md section 5).
//!
//! Worlds' drop tables (`libretrv_world::drops`) decide what a mob, a boss, a chest, an ore or a plant
//! gives and to whom, as a [`LootDrop`] of [`ItemStack`]s, and hand it to [`Registry::drop_loot`].
//! Every stack falls as a loot cube (kind 46) at [`LootDrop::at`], owned by the drop's owner, the
//! one player who may collect it (FACT, `FUN_14076af20`). A stack that collects itself goes into
//! the inventory at once and its cube flies to the owner (OBSERVED, section 5.5;
//! [`WorldEvent::LootCollected`]); gear, gems and a stack without room wait
//! ([`WorldEvent::LootSpawned`]) until looted ([`Registry::loot`] within [`LOOT_REACH`]; FACT
//! `FUN_1408ce690`; which items wait is INFERRED) or for `lifetime`. A broken block's item comes
//! with no cube ([`Registry::credit_loot`]), a stack without room lost (FACT,
//! docs/research/drops.md).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{ItemCatalog, ItemDef};
use libretrv_store::WorldId;
use tracing::{info, warn};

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
    /// catalog names it (`libretrv_content::tables::ItemCatalog`; ASCII case ignored).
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
    /// The player it is for, who must be in the world it falls in. It is the
    /// cubes' owner, the one player who may collect them (the cube's field 2, FACT,
    /// `FUN_14076af20`).
    pub owner: SessionId,
    /// Where it falls: where its cubes appear.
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
    /// The particles it carries, its own section's field 9: empty but on a piece Magic Find
    /// raised ([`crate::drops::MAGIC_FIND_PARTICLES`]).
    pub particles: String,
    /// The sound it carries, its own section's field 10: empty but on a drop's ([`crate::effects`])
    /// and a piece Magic Find raised ([`crate::drops::MAGIC_FIND_SOUND`]).
    pub sound: String,
}

/// How [`Registry::give_loot`] gives: where its cubes fall (`None`: no cube, a credit), whether
/// what it gives is play ([`Act::Gained`]), and the places of its stacks Magic Find raised.
struct Given<'a> {
    at: Option<Position>,
    counted: bool,
    raised: &'a [usize],
}

/// A cube waiting for its owner's `Loot`.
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
    /// On the fixed cadence ([`LootClock::on_cadence`]): each present player's start, when this
    /// world's clock first saw it; `None` off it.
    cadence: Option<BTreeMap<SessionId, Instant>>,
}

impl LootClock {
    /// Whether no cube flies or waits and no item waits to be noticed.
    pub(crate) fn is_empty(&self) -> bool {
        self.flying.is_empty() && self.unnoticed.is_empty() && self.waiting.is_empty()
    }

    /// `cube` at `at` flies until `until`.
    pub(crate) fn fly(&mut self, cube: EntityId, at: Position, until: Instant) {
        self.flying.push((until, cube, at));
    }

    /// Every cube in flight or waiting, which every player present was told of, and where it
    /// appeared.
    pub(crate) fn cubes(&self) -> impl Iterator<Item = (EntityId, Position)> + '_ {
        let flying = self.flying.iter().map(|&(_, cube, at)| (cube, at));
        let waiting = (self.waiting.iter()).map(|waiting| (waiting.cube.cube, waiting.cube.at));
        flying.chain(waiting)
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
        if let Some(starts) = &mut self.cadence {
            starts.entry(session).or_insert(now);
        }
        let (_, items) = self.unnoticed.entry(session).or_insert((now, Vec::new()));
        match items.iter_mut().find(|(key, ..)| *key == name_key) {
            Some((_, held, _)) => *held = held.saturating_add(count),
            None => items.push((name_key, count, block)),
        }
    }

    /// Its notices from now on on the fixed cadence of tuning.yaml's `loot.notice_every`: each
    /// player's at the ticks of its own clock from its start, when items wait, every one of them
    /// in one notice in name key order (OBSERVED pinatas §5.1, the hub: `OnQueuedText` 22 gaps of
    /// 2.021-2.029 s, 1 to 6 entries; gap-1-10 §5 in a cave, about 2.02 s). The hub's and a cave's
    /// (`Registry::open`).
    pub(crate) fn on_cadence(&mut self) {
        self.cadence.get_or_insert_with(BTreeMap::new);
    }

    /// When the notice of `session`'s items, the first of them come at `since`, is due: on the
    /// cadence, the first tick of its clock after its start at or after `since`; else `loot`'s
    /// `notice_after` after `since`.
    fn noticed_at(&self, session: SessionId, since: Instant, loot: &Loot) -> Instant {
        let start = self
            .cadence
            .as_ref()
            .and_then(|starts| starts.get(&session));
        let Some(&start) = start else {
            return since + loot.notice_after;
        };
        let every = loot.notice_every.as_nanos().max(1);
        let ticks = since
            .saturating_duration_since(start)
            .as_nanos()
            .div_ceil(every);
        let ticks = u32::try_from(ticks.max(1)).unwrap_or(u32::MAX);
        start + loot.notice_every.saturating_mul(ticks)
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

    /// The cubes waiting in this world, oldest first (for a newcomer's view and tests).
    pub(crate) fn waiting(&self) -> impl Iterator<Item = &LootCube> {
        self.waiting.iter().map(|waiting| &waiting.cube)
    }

    /// What is due by `now` for the players `present`: each cube whose flight is over goes, to
    /// every player present ([`WorldEvent::LootGone`]), and so does each waiting cube whose
    /// lifetime ran out or whose owner is not present; each player's notice once `notice_after`
    /// has passed since its first item, `notice_items` items a notice, or at its cadence's tick
    /// ([`LootClock::on_cadence`]) ([`WorldEvent::LootNoticed`], each of `loot`). A player no
    /// longer present loses its notice.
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
        if let Some(starts) = &mut self.cadence {
            starts.retain(|session, _| present.contains(session));
            for &session in present {
                starts.entry(session).or_insert(now);
            }
        }
        let ready: Vec<SessionId> = (self.unnoticed.iter())
            .filter(|&(&session, &(since, _))| self.noticed_at(session, since, loot) <= now)
            .map(|(session, _)| *session)
            .collect();
        for session in ready {
            let Some((_, mut items)) = self.unnoticed.remove(&session) else {
                continue;
            };
            let most = if self.cadence.is_some() {
                items.sort_by(|(a, ..), (b, ..)| a.cmp(b));
                items.len()
            } else {
                loot.notice_items
            };
            for chunk in items.chunks(most.max(1)) {
                let event = WorldEvent::LootNoticed {
                    items: chunk.to_vec(),
                };
                events.push(Outgoing::new(session, event));
            }
        }
        events
    }
}

/// The toss of [`LootCube::toss`] for the cube `cube`: a horizontal direction of the cube's id,
/// `(dx, 1, dz)` scaled to 11 blocks a second.
pub(crate) fn toss(cube: EntityId) -> [f32; 3] {
    // A golden-ratio turn per id spreads the directions of cubes that fall together.
    let turn = (cube.0 % 1024) as f32 * 2.399_963;
    let (dz, dx) = turn.sin_cos();
    let scale = CUBE_TOSS_SPEED / 2.0f32.sqrt();
    [dx * scale, scale, dz * scale]
}

/// What a drop or a pick-up did.
#[derive(Clone, Debug, Default, PartialEq)]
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

/// Whether the item `def` waits for its owner's `Loot` rather than collect itself: gear and gems
/// (INFERRED).
fn waits(def: &ItemDef) -> bool {
    def.gear.is_some() || def.gem.is_some()
}

/// The rarity the loot-all filter reads of `cube` of `def`: its own, else its prefab's.
fn rarity_of(cube: &LootCube, def: &ItemDef) -> i64 {
    cube.data.rarity().unwrap_or(def.rarity)
}

/// The flight time of a cube at `at` to a player standing at `standing`: the distance over
/// [`CUBE_FLIGHT_SPEED`].
pub(crate) fn flight(standing: Position, at: Position) -> f32 {
    (standing.distance_squared(at).sqrt() as f32) / CUBE_FLIGHT_SPEED
}

/// The entry of the item `prefab` with `data` in its notice: its name key (its own look's, as a
/// ring's, OBSERVED S1; else its prefab's 0x62 field 1, else the path) and whether it goes to the
/// build bag, which the entry's field 0 flags (OBSERVED: 1 for a block credit, 0 for an item from
/// a cube, in four goldens; INFERRED for any other build-bag item, a placed object coming back
/// among them).
fn notice_entry(items: &ItemCatalog, prefab: &str, data: &ItemData) -> (String, bool) {
    let def = items.get(prefab);
    let bag =
        def.is_some_and(|def| ContainerKind::for_category(&def.category) == ContainerKind::Build);
    let name = (data.look().map(|look| &look.name_key))
        .or(def.map(|def| &def.name_key))
        .map_or_else(|| prefab.to_owned(), Clone::clone);
    (name, bag)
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
    /// Gives `drop` to its owner in `world` at `now`: a stack that collects itself
    /// goes into the inventory, the rest waits as cubes for [`Registry::loot`]; a stack never fails
    /// the call but goes to [`LootOutcome::left`].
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
        self.drop_found_loot(world, drop, &[], now)
    }

    /// [`Registry::drop_loot`] of a drop whose stacks at the places `raised` are pieces Magic Find
    /// raised ([`crate::drops`]): each one's cube carries the find's particles and sound, the
    /// owner is told [`WorldEvent::MagicFindTriggered`] right before it, and the owner's
    /// player-event listeners hear it ([`crate::effects`]' `listener`).
    ///
    /// # Errors
    ///
    /// As [`Registry::drop_loot`].
    pub(crate) fn drop_found_loot(
        &mut self,
        world: WorldId,
        drop: LootDrop,
        raised: &[usize],
        now: Instant,
    ) -> Result<LootOutcome, WorldError> {
        let given = Given {
            at: Some(drop.at),
            counted: true,
            raised,
        };
        self.give_loot(world, drop.owner, drop.items, given, now)
    }

    /// [`Registry::drop_loot`] of an admin's grant: what it gives, now or when its cubes are
    /// looted, counts as no play.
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
        let given = Given {
            at: Some(drop.at),
            counted: false,
            raised: &[],
        };
        self.give_loot(world, drop.owner, drop.items, given, now)
    }

    /// Gives `items` to the player of `owner` in `world` at `now` as [`Registry::drop_loot`]
    /// does, with no cube: a broken block's item, whose cube the client draws. Each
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
        let given = Given {
            at: None,
            counted: true,
            raised: &[],
        };
        self.give_loot(world, owner, items, given, now)
    }

    /// `items` cut to what `session`'s player may carry ([`crate::item_limits`], the stacks of its
    /// inventory counted, its expansions added): of a stack past its item's limit what fits goes
    /// on and the rest is lost, reported in `outcome`'s [`LootOutcome::left`] (ours), a stack cut
    /// to nothing kept at 0 in its place.
    fn within_limits(
        &self,
        session: SessionId,
        mut items: Vec<ItemStack>,
        outcome: &mut LootOutcome,
    ) -> Vec<ItemStack> {
        let Some(player) = self.player(session).filter(|p| !self.unlimited(p.account)) else {
            return items;
        };
        let limits = self.item_limits();
        let mut taken: BTreeMap<String, u64> = BTreeMap::new();
        for stack in &mut items {
            let prefab = stack.prefab.to_ascii_lowercase();
            let held = crate::item_limits::kept(&player.inventory, &prefab);
            let held = held + taken.get(&prefab).copied().unwrap_or(0);
            let expansion = self.expansion(player.account, &prefab);
            let Some(room) = limits.room(&prefab, held, expansion) else {
                continue;
            };
            let fits = u32::try_from(room).unwrap_or(u32::MAX).min(stack.count);
            if fits < stack.count {
                let over = stack.count - fits;
                info!(session = %session, prefab = %prefab, over, "loot past a carry limit is lost");
                let lost = ItemStack {
                    count: over,
                    ..stack.clone()
                };
                outcome.left.push((lost, InventoryRefusal::OverLimit));
                stack.count = fits;
            }
            *taken.entry(prefab).or_default() += u64::from(fits);
        }
        items
    }

    /// [`Registry::drop_loot`] of `items` for the player of `session` as `given` says
    /// ([`Given`]).
    fn give_loot(
        &mut self,
        world: WorldId,
        session: SessionId,
        items: Vec<ItemStack>,
        given: Given<'_>,
        now: Instant,
    ) -> Result<LootOutcome, WorldError> {
        let Given {
            at,
            counted,
            raised,
        } = given;
        let mut outcome = LootOutcome::default();
        let items = self.within_limits(session, items, &mut outcome);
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
            for (place, stack) in items.into_iter().enumerate() {
                // Cut to nothing by a carry limit (`Registry::within_limits`).
                if stack.count == 0 {
                    continue;
                }
                let found = raised.contains(&place);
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
                    particles: String::new(),
                    sound: String::new(),
                };
                if found {
                    made.particles = crate::drops::MAGIC_FIND_PARTICLES.to_owned();
                    made.sound = crate::drops::MAGIC_FIND_SOUND.to_owned();
                }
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
                waiting.push((made, stack, found));
            }
            if at.is_none() {
                for stack in &outcome.given {
                    let entry = notice_entry(&content.items, &stack.prefab, &stack.data);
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
                    notice_entry(&content.items, &cube.prefab, &cube.data),
                    cube.count,
                    now,
                );
                let told = instance.to_all(&WorldEvent::LootCollected(cube.clone()));
                outcome.events.extend(told);
            }
            for (cube, stack, found) in waiting {
                if found {
                    let triggered = WorldEvent::MagicFindTriggered { player: owner };
                    outcome.events.push(Outgoing::new(session, triggered));
                    let heard = instance.sim.hear_magic_find(owner, now);
                    outcome.events.extend(heard.events);
                    outcome
                        .events
                        .extend(instance.run_spawns(heard.spawns, now));
                }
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
        for stack in &outcome.given {
            self.note_given(session, &stack.prefab, stack.count, counted);
        }
        outcome
            .events
            .extend(self.gear_outcome(session, update, &[]));
        Ok(outcome)
    }

    /// The player of `session` loots at `now` the waiting cubes `pick` names that it owns within
    /// [`LOOT_REACH`] (FACT, `FUN_1408ce690`, `FUN_14076af20`); one without room
    /// stays, and nothing to loot is an empty outcome (FACT, `FUN_140490f80`).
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
        let mut outcome = LootOutcome::default();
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
                            gained.push((stack.prefab.clone(), stack.count, waiting.counted));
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
            // A cube its owner could not hold keeps its own lifetime.
            for waiting in kept {
                instance.loot_clock().rewait(waiting);
            }
            for cube in &outcome.cubes {
                let until = now + Duration::from_secs_f32(cube.flight);
                instance.loot_clock().fly(cube.cube, cube.at, until);
                instance.loot_clock().notice(
                    session,
                    notice_entry(&content.items, &cube.prefab, &cube.data),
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
        for (prefab, count, counted) in gained {
            self.note_given(session, &prefab, count, counted);
        }
        outcome
            .events
            .extend(self.gear_outcome(session, update, &[]));
        Ok(outcome)
    }

    /// `count` of `prefab` that reached `session`'s player's bag as loot: when `counted`, play, the
    /// act its counters take ([`Act::Gained`]) and the loot mark its bag's report carries
    /// ([`crate::inventory::Inventory::mark_looted`]); else an admin's, marked no play
    /// ([`crate::inventory::Inventory::mark_unplayed`]).
    fn note_given(&mut self, session: SessionId, prefab: &str, count: u32, counted: bool) {
        let world = self.world_of(session);
        let instance = world.and_then(|world| self.instance_mut(world));
        if let Some(player) = instance.and_then(|instance| instance.player_mut(session)) {
            if counted {
                player.inventory.mark_looted(prefab, count);
            } else {
                player.inventory.mark_unplayed(prefab, count);
            }
        }
        if counted {
            self.note_act(session, Act::Gained(prefab.to_owned(), count));
        }
    }

    /// The cubes waiting for their owners in `world`, oldest first; none for a world not loaded.
    #[must_use]
    pub fn waiting_loot(&self, world: WorldId) -> Vec<LootCube> {
        self.instance(world)
            .map(|instance| instance.loot_waiting().cloned().collect())
            .unwrap_or_default()
    }
}
