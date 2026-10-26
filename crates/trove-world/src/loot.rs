//! Loot: what falls for a player, and how it reaches the player (the gear plan's seam with the
//! worlds work, docs/gear-plan.md).
//!
//! Worlds' drop tables (`trove_world::drops`) decide what a mob, a boss, a chest, an ore or a
//! plant gives and to whom, as a [`LootDrop`] of [`ItemStack`]s, and hand it to
//! [`Registry::drop_loot`]. Each stack goes into the owner's inventory at once
//! ([`crate::Inventory::add`]) and falls as a loot cube (kind 46) that collects itself, the
//! official form of a mined ore (OBSERVED, docs/research/gear-inventory.md section 5.5): every
//! player present sees the cube appear where the loot fell and fly to its owner
//! ([`WorldEvent::LootCollected`]), it goes when its flight is over ([`WorldEvent::LootGone`]),
//! and the owner gets a "+n" notice of what it gained ([`WorldEvent::LootNoticed`]). Cubes that
//! wait for their owner to loot them are gear step 13's.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::warn;
use trove_store::WorldId;

use crate::error::WorldError;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::Position;
use crate::inventory::{InventoryRefusal, InventoryUpdate, ItemData};
use crate::registry::Registry;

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
}

impl ItemStack {
    /// `count` of the prefab `prefab`, with nothing beyond the prefab.
    pub fn new(prefab: impl Into<String>, count: u32) -> Self {
        Self {
            prefab: prefab.into(),
            count,
            data: ItemData::Plain,
        }
    }

    /// This stack holding `data` (a rolled piece of gear, a gem).
    #[must_use]
    pub fn with_data(mut self, data: ItemData) -> Self {
        self.data = data;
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

/// How long after the first item a player collects its "+n" notice goes, naming everything it
/// collected by then: the official notices came 0.2 to 2 s after a collection, one for several
/// (OBSERVED, gear-inventory.md section 5.5; the second is ours).
pub const NOTICE_AFTER: Duration = Duration::from_secs(1);

/// The most items one notice names (OBSERVED: 1 to 5 entries).
pub const NOTICE_ITEMS: usize = 5;

/// A loot cube that collects itself (entity kind 46, docs/research/gear-inventory.md section 5):
/// it appears at [`LootCube::at`] holding its item and flies to its owner at once.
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
    /// Where it appears.
    pub at: Position,
    /// The velocity it is thrown up at: the client's own form for a cube it makes, 11 blocks a
    /// second along `(dx, 1, dz)` for a horizontal unit `(dx, dz)` (FACT, `FUN_14076aff0`); the
    /// direction is the cube's own (ours).
    pub toss: [f32; 3],
    /// Its flight to the owner, in seconds: the distance over [`CUBE_FLIGHT_SPEED`].
    pub flight: f32,
}

/// The cubes in flight and the notices due of one world (crate::instance's tick sends them).
#[derive(Clone, Debug, Default)]
pub(crate) struct LootClock {
    /// Each cube in flight: when it goes, and where it is.
    flying: Vec<(Instant, EntityId, Position)>,
    /// Per player: when its first unnoticed item came, and the items by name key with counts, in
    /// the order they came.
    unnoticed: BTreeMap<SessionId, (Instant, Vec<(String, u32)>)>,
}

impl LootClock {
    /// `cube` at `at` flies until `until`.
    pub(crate) fn fly(&mut self, cube: EntityId, at: Position, until: Instant) {
        self.flying.push((until, cube, at));
    }

    /// `count` of the item named `name_key` reached `session`'s player at `now`, for its notice.
    pub(crate) fn notice(
        &mut self,
        session: SessionId,
        name_key: String,
        count: u32,
        now: Instant,
    ) {
        let (_, items) = self.unnoticed.entry(session).or_insert((now, Vec::new()));
        match items.iter_mut().find(|(key, _)| *key == name_key) {
            Some((_, held)) => *held = held.saturating_add(count),
            None => items.push((name_key, count)),
        }
    }

    /// What is due by `now` for the players `present`: each cube whose flight is over goes, to
    /// every player present ([`WorldEvent::LootGone`]); each player's notice once
    /// [`NOTICE_AFTER`] has passed since its first item, [`NOTICE_ITEMS`] items a notice
    /// ([`WorldEvent::LootNoticed`]). A player no longer present loses its notice.
    pub(crate) fn due(&mut self, now: Instant, present: &[SessionId]) -> Vec<Outgoing> {
        let mut events = Vec::new();
        let (gone, flying): (Vec<_>, Vec<_>) = self
            .flying
            .drain(..)
            .partition(|(until, _, _)| *until <= now);
        self.flying = flying;
        for (_, cube, at) in gone {
            let event = WorldEvent::LootGone { cube, at };
            events.extend(present.iter().map(|&to| Outgoing::new(to, event.clone())));
        }
        self.unnoticed
            .retain(|session, _| present.contains(session));
        let ready: Vec<SessionId> = self
            .unnoticed
            .iter()
            .filter(|(_, (since, _))| now.saturating_duration_since(*since) >= NOTICE_AFTER)
            .map(|(session, _)| *session)
            .collect();
        for session in ready {
            if let Some((_, items)) = self.unnoticed.remove(&session) {
                for chunk in items.chunks(NOTICE_ITEMS) {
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
fn toss(cube: EntityId) -> [f32; 3] {
    // A golden-ratio turn per id spreads the directions of cubes that fall together.
    #[allow(clippy::cast_precision_loss)]
    let turn = (cube.0 % 1024) as f32 * 2.399_963;
    let (dz, dx) = turn.sin_cos();
    let scale = 11.0 / 2.0f32.sqrt();
    [dx * scale, scale, dz * scale]
}

/// What a drop did.
#[derive(Clone, Debug, PartialEq)]
pub struct LootOutcome {
    /// For the players present: to every one, [`WorldEvent::LootCollected`] for each stack that
    /// went in; to the owner, [`crate::WorldEvent::InventoryChanged`] with every slot the drop
    /// filled; to each other player, the same event with the slots of the containers they are
    /// shown ([`InventoryUpdate::for_others`]), when there are any.
    pub events: Vec<Outgoing>,
    /// The stacks that went into the owner's inventory, in order.
    pub given: Vec<ItemStack>,
    /// The stacks that did not, each with the reason: no room, or a prefab the item catalog
    /// lacks. Until step 13 they are lost (and logged); from then they wait in the world as cubes.
    pub left: Vec<(ItemStack, InventoryRefusal)>,
    /// The cubes of the stacks that went in, in order.
    pub cubes: Vec<LootCube>,
}

impl Registry {
    /// Gives `drop` to its owner in `world`, at `now`: each stack goes into the owner's inventory
    /// in turn, all of it or nothing ([`crate::Inventory::add`]: into the container its category
    /// names, onto a stack of the same item first), and the outcome says which went and what the
    /// players present are told. The registry writes the change to the store at its next flush
    /// ([`Registry::flush_due`]).
    ///
    /// Each stack that went in falls as a cube at [`LootDrop::at`] that flies to its owner at once
    /// ([`LootCube`]): every player present is told ([`WorldEvent::LootCollected`]), the cube goes
    /// when its flight is over and the owner's notice follows, which the world's tick sends
    /// ([`Registry::tick`]), `now` timing both.
    ///
    /// The contract for worlds' drop tables, which holds from step 13 on as well: call it when the
    /// source gives its loot (a mob or a boss at its death, a chest or an ore when it breaks), with
    /// stacks of prefabs the item catalog has; send [`LootOutcome::events`] like any other events;
    /// the call never fails for a stack, which is reported in [`LootOutcome::left`] instead. From
    /// step 13 the items that do not collect themselves wait as cubes at [`LootDrop::at`] until
    /// the owner loots them, so their inventory events come at the pick-up rather than here.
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
        let (account, update, given, left, cubes, mut events) = {
            let instance = self
                .instance_mut(world)
                .ok_or(WorldError::UnknownWorld(world))?;
            let content = Arc::clone(instance.content());
            let ids = instance.ids().clone();
            let player = instance
                .player_mut(drop.owner)
                .ok_or(WorldError::UnknownSession(drop.owner))?;
            let (account, owner, standing) = (player.account, player.entity, player.position);
            let mut update = InventoryUpdate::default();
            let mut given = Vec::new();
            let mut left = Vec::new();
            let mut cubes = Vec::new();
            for stack in drop.items {
                match player.inventory.add(&stack, &content.items, &ids) {
                    Ok(change) => {
                        update.merge(change);
                        let cube = ids.next();
                        #[allow(clippy::cast_possible_truncation)]
                        let flight =
                            (standing.distance_squared(drop.at).sqrt() as f32) / CUBE_FLIGHT_SPEED;
                        cubes.push(LootCube {
                            cube,
                            item: ids.next(),
                            owner,
                            prefab: stack.prefab.clone(),
                            count: stack.count,
                            at: drop.at,
                            toss: toss(cube),
                            flight,
                        });
                        given.push(stack);
                    }
                    Err(refusal) => {
                        warn!(
                            world = %world,
                            session = %drop.owner,
                            prefab = %stack.prefab,
                            count = stack.count,
                            %refusal,
                            "loot did not go into its owner's inventory and is lost"
                        );
                        left.push((stack, refusal));
                    }
                }
            }
            let mut events = Vec::new();
            for cube in &cubes {
                let until = now + Duration::from_secs_f32(cube.flight);
                instance.loot_clock().fly(cube.cube, cube.at, until);
                let name_key = content
                    .items
                    .get(&cube.prefab)
                    .map_or_else(|| cube.prefab.clone(), |item| item.name_key.clone());
                instance
                    .loot_clock()
                    .notice(drop.owner, name_key, cube.count, now);
                events.extend(instance.to_all(&WorldEvent::LootCollected(cube.clone())));
            }
            (account, update, given, left, cubes, events)
        };
        self.note_inventory(account, &update, None);
        events.extend(self.gear_outcome(drop.owner, update, &[]));
        Ok(LootOutcome {
            events,
            given,
            left,
            cubes,
        })
    }
}
