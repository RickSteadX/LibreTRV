//! Outgoing events, addressed to sessions.
//!
//! Every state change returns the events it causes as [`Outgoing`] values; troved encodes each one
//! for the session it names, once the wire messages are known (S7b for presence and chunks, S7c for
//! edits, cornerstones and class changes). An event never names a session of another instance.
//!
//! Who receives what:
//!
//! | Cause | Event | Recipients |
//! |---|---|---|
//! | join | [`WorldEvent::Joined`], then [`WorldEvent::PlayerSpawned`] per present player and [`WorldEvent::CornerstonePlaced`] per placed cornerstone | the newcomer |
//! | join | [`WorldEvent::PlayerSpawned`] | every other player |
//! | leave | [`WorldEvent::PlayerDespawned`] | every other player |
//! | move | [`WorldEvent::PlayerMoved`] | other players within the interest radius (and the mover, for players that just came into range) |
//! | class switch | [`WorldEvent::ClassChanged`] | every other player |
//! | block edit | [`WorldEvent::BlocksChanged`] | every other player |
//! | a hit of the block tool on blocks ([`crate::Registry::hit_blocks`]) or on placed objects ([`crate::Registry::hit_objects`]) | [`WorldEvent::BlockDamaged`] per block or object hit, player by player | every player present, the hitter included |
//! | the block tool takes a block away ([`crate::Registry::break_block`]) | [`WorldEvent::BlockDamaged`] with the rest of its health, then [`WorldEvent::BlocksChanged`] | the hit to every player present, the change to every other player |
//! | cornerstone placed or removed, admin reset | [`WorldEvent::BlocksChanged`], [`WorldEvent::CornerstonePlaced`], [`WorldEvent::CornerstoneRemoved`] | every player present, the owner included (its client cannot know the saved content) |
//! | admin stamp, taking it back | [`WorldEvent::BlocksChanged`] | every player present, the admin included |
//! | object placed (by a player, an admin, a stamp) | [`WorldEvent::ObjectPlaced`] | every player present that holds its map column ([`crate::Instance::has_column`]), the one who acted included (its client does not spawn the object itself) |
//! | object removed (by a player, an admin, an admin reset) | [`WorldEvent::ObjectRemoved`] | every player present |
//! | mobs spawned ([`crate::Registry::spawn_mobs`]) | [`WorldEvent::MobSpawned`] per mob | every player present, the spawner included |
//! | mobs activated ([`crate::Registry::activate_mobs`]) | [`WorldEvent::MobActivated`] per mob | the players told of their births who are still present |
//! | a player who comes after mobs' births ([`crate::Registry::show_mobs`]) | per live mob [`WorldEvent::MobSpawned`], [`WorldEvent::MobActivated`], then [`WorldEvent::MobMoved`], [`WorldEvent::MobState`], a fighting shooter's [`WorldEvent::MobPace`] and [`WorldEvent::MobCast`], and [`WorldEvent::MobHealth`] where it moved, is not idle, has its slows on or is hurt | that player |
//! | mobs despawned ([`crate::Registry::despawn_mobs`]) | [`WorldEvent::MobRemoved`] per mob | every player present |
//! | a strike ([`crate::Registry::strike`]) | [`WorldEvent::MobHit`] per mob hit, then [`WorldEvent::PlayerHurt`] (and [`WorldEvent::PlayerDied`] after it, or [`WorldEvent::Knockout`] with deaths off) per player hit | every player present, the attacker included |
//! | the tick ([`crate::Registry::tick`]): mobs | what the mobs do ([`WorldEvent::MobMoved`], [`WorldEvent::MobPosition`], [`WorldEvent::MobTurned`], [`WorldEvent::MobState`], [`WorldEvent::MobAttack`], [`WorldEvent::MobPace`], [`WorldEvent::MobCast`], [`WorldEvent::MobHealed`]) and the bullets ([`WorldEvent::MobShot`], [`WorldEvent::BulletGone`]) in mob order, [`WorldEvent::MobRemoved`] for the dead ones due, then [`WorldEvent::PlayerHurt`] (and [`WorldEvent::PlayerDied`] after it) per swing or bullet that lands, then [`WorldEvent::BulletStopped`] per bullet that stops | every player present |
//! | the tick: health and wear | [`WorldEvent::HealthRegenerated`] per player whose health came back, then [`WorldEvent::BlockRegrown`] per regrown block | every player present |
//! | a strike's kill of a mob | [`WorldEvent::ExperienceGained`] for the killer after the kill's [`WorldEvent::MobHit`] | every player present |
//! | the tick: deaths | [`WorldEvent::RespawnAllowed`] per dead player whose [`crate::combat::RESPAWN_DELAY`] ran out | that player |
//! | a respawn ([`crate::Registry::respawn`]) | [`WorldEvent::PlayerRespawned`] | every player present, the respawned one included |
//! | a player's placed objects at its entry ([`crate::Registry::show_objects`]) | [`WorldEvent::ObjectPlaced`] per placed object in the columns it holds | that player |
//! | streaming ([`crate::Registry::columns_due`]) | [`WorldEvent::ColumnsDue`] and [`WorldEvent::ObjectPlaced`] per placed object in those columns | that player |
//! | a protection switch's re-send ([`crate::Registry::resend_due`]) | [`WorldEvent::ColumnsDue`], then [`WorldEvent::ObjectPlaced`] per placed object in those columns | that player |
//! | loot given ([`crate::Registry::drop_loot`]) | [`WorldEvent::LootCollected`] per stack that went in | every player present, the owner included |
//! | loot given ([`crate::Registry::drop_loot`]) | [`WorldEvent::InventoryChanged`] with every slot it filled | the owner |
//! | loot given | [`WorldEvent::InventoryChanged`] with the slots of the containers others are shown, when there are any | every other player present |
//! | loot given that waits (gear, gems, no room) | [`WorldEvent::LootSpawned`] per cube | every player present, the owner included |
//! | a player's ally chosen or taken away ([`crate::Registry::set_ally`]), its player's leaving | [`WorldEvent::AllyGone`] of the old one, [`WorldEvent::AllySpawned`] of the new | every player present |
//! | an ally follows its player (the tick) | [`WorldEvent::AllyMoved`] at each start, turn and stop | every player present |
//! | a player's `Loot` ([`crate::Registry::loot`]) | [`WorldEvent::LootPickedUp`] per cube looted, then [`WorldEvent::InventoryChanged`] as for loot given | every player present; the change as for loot given |
//! | a loot cube's flight is over, or a waiting cube's lifetime or its owner's presence (the world's tick, [`crate::Registry::tick`]) | [`WorldEvent::LootGone`] | every player present |
//! | a player's collected loot, [`crate::loot::NOTICE_AFTER`] after its first item (the tick) | [`WorldEvent::LootNoticed`] | that player |
//! | a player's inventory request ([`crate::Registry::inventory_request`]) | [`WorldEvent::InventoryChanged`] with every slot it changed | that player |
//! | a player's inventory request | [`WorldEvent::InventoryChanged`] with the slots of the containers others are shown, when there are any | every other player present |
//! | a player's stats change ([`crate::stats`]: a class switch, a level up) | [`WorldEvent::StatsChanged`] | every player present, that player included |
//! | an equip, an unequip ([`crate::gear`]) or an inventory change of the active class's gear slots | [`WorldEvent::EquipmentChanged`], in place of [`WorldEvent::InventoryChanged`] | every player present: the player every changed slot, the others the containers they are shown |
//! | a player's power rank changes | [`WorldEvent::PowerRankChanged`], after the [`WorldEvent::StatsChanged`] that changed it | that player |
//!
//! The acting player learns the outcome of its own edit, move or class switch from the return
//! value, not from an event.
//!
//! Every entity id the registry hands out comes from one counter, [`EntityIds`]: players who join
//! without an id of the host's, placed objects the first time a player is shown them
//! ([`crate::ObjectView::entity`]), spawned mobs and their abilities
//! ([`crate::Registry::spawn_mobs`]) and whatever the host draws itself
//! ([`crate::Registry::next_entity_id`]).

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use trove_store::{Aabb, AccountId, ObjectId, WorldId, WorldKind};

use crate::block::Block;
use crate::class::ClassId;
use crate::combat::HitKind;
use crate::geom::{BlockPos, Position, Rotation};
use crate::inventory::InventoryUpdate;
use crate::mobs::{MobState, MobView};
use crate::objects::ObjectView;
use crate::progress::Progress;
use crate::provisional;
use crate::stats::StatChange;

/// troved's handle for one connected client. Opaque to this crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(pub u64);

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// An entity id, never 0 ([`crate::provisional::FIRST_ENTITY_ID`]): a player's, a placed
/// object's, or one the host drew for an entity of its own. The registry's ids come from one
/// counter ([`EntityIds`]), so they are unique across its worlds. A player gets a new id in every
/// instance it joins: the counter's next one, or the one the host chose
/// ([`crate::PlayerSeed::entity`]; troved draws those from the same counter).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityId(pub u64);

impl fmt::Display for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// The one counter of entity ids a registry hands out ([`crate::Registry::new`]), each once.
///
/// A clone shares the counter, so a host can draw ids where the registry does not run: troved
/// gives each player its id, and those of the entities its own entity embeds, at the world login,
/// before the player enters (module docs). The counter starts above every id the host gives
/// entities of its own (troved: above every id its hub entry uses) and does not run out in
/// practice: it holds 2^64 ids.
#[derive(Clone, Debug)]
pub struct EntityIds(Arc<AtomicU64>);

impl EntityIds {
    /// Ids from `first` on, and never below [`provisional::FIRST_ENTITY_ID`].
    pub fn new(first: u64) -> Self {
        Self(Arc::new(AtomicU64::new(
            first.max(provisional::FIRST_ENTITY_ID),
        )))
    }

    /// The next id.
    pub fn next(&self) -> EntityId {
        EntityId(self.0.fetch_add(1, Ordering::Relaxed))
    }

    /// The next id, or `None` once the counter is at its end.
    pub(crate) fn try_next(&self) -> Option<EntityId> {
        let mut next = self.0.load(Ordering::Relaxed);
        loop {
            let after = next.checked_add(1)?;
            match self
                .0
                .compare_exchange_weak(next, after, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return Some(EntityId(next)),
                Err(now) => next = now,
            }
        }
    }

    /// Whether the counter is at its end.
    pub(crate) fn exhausted(&self) -> bool {
        self.0.load(Ordering::Relaxed) == u64::MAX
    }

    /// Moves the counter past `id`, an id the host chose, so that no later id equals it.
    pub(crate) fn skip_past(&self, id: EntityId) {
        self.0.fetch_max(id.0.saturating_add(1), Ordering::Relaxed);
    }
}

/// One block that now holds a different value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlockChange {
    /// Where.
    pub pos: BlockPos,
    /// The block now visible there.
    pub block: Block,
}

/// What other players see of a player.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerView {
    /// Entity id in this instance.
    pub entity: EntityId,
    /// Local account id (safe to log; never a Glyph id).
    pub account: AccountId,
    /// In-game display name, when known (never an email: trove-store refuses `@` in names).
    pub name: Option<String>,
    /// Current class.
    pub class: ClassId,
    /// Current position.
    pub position: Position,
    /// Current facing.
    pub rotation: Rotation,
}

/// A replication event (see the module table for recipients).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum WorldEvent {
    /// The recipient joined this world: its own entity, where it stands and its class.
    Joined {
        /// The world.
        world: WorldId,
        /// Hub or adventure.
        kind: WorldKind,
        /// The recipient's entity id.
        entity: EntityId,
        /// Where the recipient appears.
        position: Position,
        /// Its facing.
        rotation: Rotation,
        /// Its class.
        class: ClassId,
    },
    /// Another player is present.
    PlayerSpawned(PlayerView),
    /// A player left the instance.
    PlayerDespawned {
        /// Its entity id.
        entity: EntityId,
    },
    /// A player moved or turned.
    PlayerMoved {
        /// Its entity id.
        entity: EntityId,
        /// New position.
        position: Position,
        /// New facing.
        rotation: Rotation,
    },
    /// A player switched class.
    ClassChanged {
        /// Its entity id.
        entity: EntityId,
        /// The new class.
        class: ClassId,
    },
    /// Blocks changed, in position order.
    BlocksChanged(Vec<BlockChange>),
    /// A cornerstone is placed (sent before or with its blocks).
    CornerstonePlaced {
        /// Owner's account.
        owner: AccountId,
        /// Its volume.
        volume: Aabb,
    },
    /// A cornerstone was picked up; its blocks reverted in the accompanying
    /// [`WorldEvent::BlocksChanged`].
    CornerstoneRemoved {
        /// Owner's account.
        owner: AccountId,
        /// Its volume.
        volume: Aabb,
    },
    /// A placed object is there for the recipient: just placed, there when the recipient entered
    /// ([`crate::Registry::show_objects`]), or in a map column it was just sent
    /// ([`WorldEvent::ColumnsDue`]); with the entity id it is shown with
    /// ([`ObjectView::entity`]).
    ObjectPlaced(ObjectView),
    /// A placed object went away.
    ObjectRemoved {
        /// Its id.
        id: ObjectId,
        /// The cell it stood on.
        cell: BlockPos,
        /// The entity id it was shown with ([`ObjectView::entity`]); `None` when it was never
        /// shown, so that no client holds it.
        entity: Option<EntityId>,
    },
    /// What the recipient has seen of its adventure world changed, or it entered one
    /// ([`crate::explored`]): each region whole, `WORLD_ZONE_STATE`.
    Explored {
        /// The regions, each with all of its cells.
        regions: Vec<crate::explored::Region>,
    },
    /// A dungeon's prop is there for the recipient: a cleared dungeon's chest or completion
    /// portal ([`crate::dungeon_runs`]), as it appeared or for a player who comes later.
    PropSpawned {
        /// Its entity id.
        entity: EntityId,
        /// What it is.
        prop: crate::dungeon_runs::Prop,
        /// Where it stands.
        position: [f32; 3],
        /// A chest's hits left ([`crate::dungeon_runs::CHEST_HEALTH`]); 0 for a portal.
        health: u8,
    },
    /// A player's strike reached a dungeon's chest: it lost one hit, and at 0 it broke
    /// ([`crate::dungeon_runs`]); it goes [`crate::dungeon_runs::BREAK_REMOVAL`] later.
    PropHit {
        /// The chest.
        entity: EntityId,
        /// The player who struck.
        attacker: EntityId,
        /// What struck.
        kind: crate::combat::HitKind,
        /// Its hits left.
        health_after: u8,
    },
    /// The world's cleared dungeons changed, or a player who comes is shown them: the world
    /// map's dungeons go again with the cleared ones marked ([`crate::dungeon_runs`];
    /// [`crate::Instance::dungeon_cleared`]).
    DungeonsCleared,
    /// A dungeon's prop went away.
    PropRemoved {
        /// Its entity id.
        entity: EntityId,
        /// Where it stood.
        position: [f32; 3],
    },
    /// A mob came into being, as it was born: at its birth, or for a player who comes later.
    MobSpawned(MobView),
    /// The mob may act now: troved sends its activation (docs/refactor.md step 5.2).
    MobActivated {
        /// The mob.
        mob: EntityId,
    },
    /// The mob turned to `yaw` and moves at `velocity` from `position`, or stopped there (a zero
    /// velocity); for a player who comes later, where it is and how it moves now. A client that
    /// misses it shows the mob walking on.
    MobMoved {
        /// The mob.
        mob: EntityId,
        /// Where it sets off or stops.
        position: [f32; 3],
        /// The way it faces.
        yaw: f32,
        /// The way it looks: a shooting mob's target's bearing while it fights, else `yaw`
        /// (crate::mobs, "Shooters").
        look: f32,
        /// Its velocity, in blocks per second.
        velocity: [f32; 3],
    },
    /// Where a moving mob is now: a correction of the client's own reckoning, which may be
    /// missed.
    MobPosition {
        /// The mob.
        mob: EntityId,
        /// Where it is.
        position: [f32; 3],
        /// Its velocity.
        velocity: [f32; 3],
        /// The way it faces.
        yaw: f32,
    },
    /// The mob's velocity changed on its way: each tick of a fall, its landing (vertical 0), a
    /// block that stopped an axis of its move (crate::mobs, "Over the blocks"). A client that
    /// misses it carries the mob on along the velocity before.
    MobVelocity {
        /// The mob.
        mob: EntityId,
        /// Its velocity now, in blocks per second.
        velocity: [f32; 3],
    },
    /// The shooting mob `mob`, of `kind`, shot the bullet `bullet`: a projectile entity of the
    /// kind's bullet, from the registry's counter, leaving `position` at `velocity`
    /// (crate::mobs, "Shooters").
    MobShot {
        /// The mob.
        mob: EntityId,
        /// The mob's kind ([`crate::MobSeed::kind`]): the host's name for it, which names the
        /// bullet's prefab.
        kind: String,
        /// The bullet.
        bullet: EntityId,
        /// Where it leaves the mob.
        position: [f32; 3],
        /// Its velocity, in blocks per second.
        velocity: [f32; 3],
    },
    /// A mob's bullet stops within the next tick, where it hits its target or meets a block: it
    /// flies there at `velocity`, its way, and is gone at the next tick ([`WorldEvent::BulletGone`]).
    BulletStopped {
        /// The bullet.
        bullet: EntityId,
        /// The velocity that takes it to where it stops in a tick.
        velocity: [f32; 3],
    },
    /// A mob's bullet is gone where it stopped: it hit its target, met a block or flew its time
    /// out, or its mob was despawned.
    BulletGone {
        /// The bullet.
        bullet: EntityId,
        /// Where it stopped.
        position: [f32; 3],
    },
    /// A shooting mob's pace changed: it runs at its target, its walking slow off, or it walks
    /// round its target or away from it, the slow on (crate::mobs, "Shooters").
    MobPace {
        /// The mob.
        mob: EntityId,
        /// Its walking slow, a factor on its movement speed; `None` while it runs.
        slow: Option<f32>,
        /// Whether a shot's slow is on beside it ([`WorldEvent::MobCast`]).
        casting: bool,
    },
    /// A shooting mob's shot began or ended slowing it (crate::mobs, "Shooters").
    MobCast {
        /// The mob.
        mob: EntityId,
        /// Its ability, the source of the slow ([`crate::MobView::ability`]).
        ability: EntityId,
        /// The shot's slow, a factor on its movement speed; `None` when it ends.
        slow: Option<f32>,
        /// Whether its walking slow is on beside it ([`WorldEvent::MobPace`]).
        walking: bool,
    },
    /// The mob turned where it stands.
    MobTurned {
        /// The mob.
        mob: EntityId,
        /// The way it faces now.
        yaw: f32,
    },
    /// The mob's AI state changed; for a player who comes later, its state when it is not idle.
    MobState {
        /// The mob.
        mob: EntityId,
        /// Its state.
        state: MobState,
    },
    /// The mob swings its basic attack at the player entity `target`.
    MobAttack {
        /// The mob.
        mob: EntityId,
        /// The player it swings at.
        target: EntityId,
        /// The ability slot it uses (0, its basic attack, but for a boss's moves).
        slot: u8,
    },
    /// The mob is home and whole again.
    MobHealed {
        /// The mob.
        mob: EntityId,
        /// Its health now, its most.
        health: f64,
    },
    /// For a player who comes after a mob was hurt: its health now.
    MobHealth {
        /// The mob.
        mob: EntityId,
        /// Its health.
        health: f64,
    },
    /// A player's hit on a mob.
    MobHit {
        /// The mob.
        mob: EntityId,
        /// The player entity that hit it.
        attacker: EntityId,
        /// What hit it.
        kind: HitKind,
        /// Its health after the hit, 0 when it died.
        health_after: f64,
        /// Whether the hit killed it; it goes away after
        /// [`crate::combat::REMOVE_AFTER_DEATH`] ([`WorldEvent::MobRemoved`]).
        died: bool,
        /// Whether the hit made it chase the attacker (it was not chasing before).
        provoked: bool,
        /// The damage the hit did, critical or not.
        amount: f64,
        /// Whether the hit was critical.
        critical: bool,
        /// The way the mob faces.
        yaw: f32,
        /// Where a mob that was moving when it died stopped; `None` for one that stood, or lives.
        stopped: Option<[f32; 3]>,
    },
    /// A mob went away: dead, or despawned.
    MobRemoved {
        /// The mob.
        mob: EntityId,
        /// Where it was.
        position: [f32; 3],
    },
    /// A player was hurt: by a mob's swing ([`HitKind::Mob`]) or, in a PvP world, by another
    /// player.
    PlayerHurt {
        /// The player entity hurt.
        victim: EntityId,
        /// The mob or player entity that hit it.
        attacker: EntityId,
        /// What hit it.
        kind: HitKind,
        /// Its health after the hit: 0 when the hit killed it.
        health_after: f64,
        /// The health the hit took.
        amount: f64,
        /// Whether a player's hit was critical; a mob's never is.
        critical: bool,
        /// Whether the hit killed the player ([`WorldEvent::PlayerDied`] follows it).
        killed: bool,
    },
    /// A hurt player's health came back by [`crate::combat::REGEN_SHARE`] of its maximum.
    HealthRegenerated {
        /// The player entity.
        entity: EntityId,
        /// Its health now.
        health: f64,
        /// Whether it is whole again, which ends its regeneration.
        full: bool,
    },
    /// A player died of the hit before it, a [`WorldEvent::PlayerHurt`] that `killed` it: it is
    /// out of the fight until its respawn ([`crate::combat`]).
    PlayerDied {
        /// The player entity.
        victim: EntityId,
        /// The mob or player entity whose hit killed it.
        killer: EntityId,
        /// The unit vector on the ground plane from the killer to it (+z when they stand on one
        /// spot).
        away: [f32; 3],
    },
    /// With deaths off ([`crate::Registry::set_player_death`]), a hit that would have killed a
    /// player knocks it out instead: it is whole again and goes to the world's spawn (after its
    /// [`WorldEvent::PlayerHurt`], which shows 1).
    Knockout {
        /// The player entity.
        victim: EntityId,
        /// Its health again, its most.
        health: f64,
        /// Where it goes: the world's spawn.
        spawn: Position,
    },
    /// A player's kill of a mob granted its active class experience ([`crate::progress`]), after
    /// the kill's [`WorldEvent::MobHit`].
    ExperienceGained {
        /// The player entity.
        player: EntityId,
        /// The class that gained it, the player's active one.
        class: ClassId,
        /// How much it gained.
        amount: u32,
        /// The class's progress now.
        progress: Progress,
        /// How many levels the experience took it up.
        levels: u32,
    },
    /// A dead player's respawn is allowed, [`crate::combat::RESPAWN_DELAY`] after its death; to
    /// that player alone.
    RespawnAllowed {
        /// The player entity.
        entity: EntityId,
    },
    /// A dead player lives again ([`crate::Registry::respawn`]).
    PlayerRespawned {
        /// The player entity.
        entity: EntityId,
        /// Its health again, its most.
        health: f64,
        /// Where it lives again: the world's spawn.
        spawn: Position,
    },
    /// A hit of the block tool wore the block, or the placed object, at `pos` down by `amount`,
    /// never 0 (the client takes a hit of 0 as the end of the block's crack): a hit the client's
    /// gates let through ([`crate::Registry::hit_blocks`]) or on a placed object its hitter may
    /// take ([`crate::Registry::hit_objects`]), or the last hit of the rest of a
    /// block's health when the block tool takes it away ([`crate::Registry::break_block`]).
    BlockDamaged {
        /// The block, or the cell the placed object stands on.
        pos: BlockPos,
        /// The damage the hit did, at most what the block had left of its maximum.
        amount: u32,
        /// The power of what hit it: the block tool's, an attack's or a trampling mount's
        /// (OBSERVED, `MAPDATA_BLOCK_DAMAGE` field 4; the client never reads it, FACT).
        power: u32,
        /// The player entity that hit it.
        hitter: EntityId,
    },
    /// A worn block that still stands regrew: the damage it had is gone
    /// ([`crate::wear::REGROW_AFTER`] after its last hit).
    BlockRegrown {
        /// The block.
        pos: BlockPos,
        /// The damage it had.
        damage: u32,
    },
    /// Map columns the recipient is sent now, in this order, each as the world sends it
    /// ([`crate::Instance::column`]: the world's edits inside it) in the variant `open` names:
    /// streamed to it as it moves ([`crate::Registry::columns_due`]), or a protection switch's
    /// re-send of the columns it holds ([`crate::Registry::resend_due`]). The placed objects in
    /// them follow, as [`WorldEvent::ObjectPlaced`].
    ColumnsDue {
        /// The columns' origins, their minimum corners, nearest first.
        origins: Vec<[i32; 2]>,
        /// Whether they go out opened: the world's protection switch is off.
        open: bool,
    },
    /// Slots of a player's inventory changed: to the player, every slot that changed; to the
    /// others, the slots of the containers they are shown ([`InventoryUpdate::for_others`]).
    /// Each slot holds what it holds now; an item that kept its id stays the same entity on the
    /// client, so the host sends only the slots named (docs/research/gear-inventory.md section
    /// 3.1).
    InventoryChanged {
        /// The player entity whose inventory it is.
        player: EntityId,
        /// What changed.
        update: InventoryUpdate,
    },
    /// Loot fell as a cube that collects itself ([`crate::loot::LootCube`]): it appears holding its
    /// item and flies to its owner at once.
    LootCollected(crate::loot::LootCube),
    /// A community chest's slots changed ([`crate::chests`]): its entity and the change.
    ChestChanged {
        /// The chest's entity.
        chest: EntityId,
        /// Its changed slots.
        change: crate::inventory::InventoryChange,
    },
    /// A player's ally came into being beside it ([`crate::allies`]).
    AllySpawned(crate::allies::AllyView),
    /// An ally set off, turned or stopped at `position`.
    AllyMoved {
        /// The ally.
        ally: EntityId,
        /// Where it is.
        position: [f32; 3],
        /// Its velocity from there.
        velocity: [f32; 3],
        /// The way it faces.
        yaw: f32,
    },
    /// An ally went away from `position`: its player chose another or none, or left.
    AllyGone {
        /// The ally.
        ally: EntityId,
        /// Where it was.
        position: [f32; 3],
    },
    /// Loot fell as a cube that waits for its owner's `Loot` ([`crate::loot::LootCube`], its
    /// `collects_itself` false): it appears tossed up, holding its item, and stays.
    LootSpawned(crate::loot::LootCube),
    /// A waiting cube was looted: it flies to `collector` over `flight` seconds, then goes
    /// ([`WorldEvent::LootGone`]).
    LootPickedUp {
        /// The cube.
        cube: EntityId,
        /// The player entity that looted it, its owner.
        collector: EntityId,
        /// Its flight, in seconds.
        flight: f32,
    },
    /// A collected cube's flight is over: it goes from `at`.
    LootGone {
        /// The cube.
        cube: EntityId,
        /// Where it appeared.
        at: Position,
    },
    /// What the player collected lately, for its "+n" notice: each item's name key and how many,
    /// at most [`crate::loot::NOTICE_ITEMS`].
    LootNoticed {
        /// Name key and count, in the order they came.
        items: Vec<(String, u32)>,
    },
    /// A player's active class's gear changed ([`crate::gear`]): an equip, an unequip, or a change
    /// of its class inventory's slots of the class. To the player, every slot that changed; to
    /// the others, the slots of the containers they are shown; to both, the slot types bound anew
    /// (each the global slot it binds, −1 for none) and the stats the change made
    /// ([`WorldEvent::StatsChanged`]'s form), sent together in place (OBSERVED,
    /// docs/research/gear-items.md section 3.4).
    EquipmentChanged {
        /// The player entity.
        player: EntityId,
        /// The slots that changed.
        update: InventoryUpdate,
        /// Each slot type whose binding the change set, and its global slot or −1.
        bindings: Vec<(i64, i64)>,
        /// What the change made of its stats.
        stats: StatChange,
    },
    /// A player's stats changed ([`crate::stats`]): the keys of its modifier map that went, the
    /// entries that came and the context when it changed, for its stats component's delta.
    StatsChanged {
        /// The player entity.
        player: EntityId,
        /// What changed.
        change: StatChange,
    },
    /// The player's power rank changed ([`crate::Registry::power_rank`]); to that player. Its
    /// client computes the same number from the stats it gets with the change that caused it
    /// ([`WorldEvent::StatsChanged`]), so the host sends nothing for it; it tells the world's own
    /// rules (worlds' admission).
    PowerRankChanged {
        /// The player entity.
        player: EntityId,
        /// Its power rank now.
        power_rank: i64,
    },
}

/// An event for one session.
#[derive(Clone, Debug, PartialEq)]
pub struct Outgoing {
    /// Recipient.
    pub to: SessionId,
    /// What happened.
    pub event: WorldEvent,
}

impl Outgoing {
    /// An event for `to`.
    pub fn new(to: SessionId, event: WorldEvent) -> Self {
        Self { to, event }
    }
}
