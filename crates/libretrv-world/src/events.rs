//! Outgoing events, addressed to sessions.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use libretrv_store::{AccountId, ObjectId, WorldId, WorldKind};

use crate::block::Block;
use crate::class::ClassId;
use crate::combat::HitKind;
use crate::cornerstone::PlotView;
use crate::geom::{BlockPos, Position, Rotation};
use crate::inventory::InventoryUpdate;
use crate::liquids::Liquid;
use crate::mobs::{MobState, MobView};
use crate::objects::ObjectView;
use crate::progress::Progress;
use crate::provisional;
use crate::stats::StatChange;

/// trvd's handle for one connected client. Opaque to this crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(pub u64);

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// An entity id, never 0 ([`crate::provisional::FIRST_ENTITY_ID`]): a player's, a placed object's,
/// or one the host drew for an entity it manages itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityId(pub u64);

impl fmt::Display for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// The single counter of entity ids a registry hands out ([`crate::Registry::new`]), each id once.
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

    /// The next id, with the id after it drawn too and handed to nothing: the id + 1 a
    /// projectile's hits and an ability entity's birth effects carry as their source, which names
    /// no entity ([`crate::ability_entities`]).
    pub(crate) fn next_with_spare(&self) -> EntityId {
        EntityId(self.0.fetch_add(2, Ordering::Relaxed))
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

    /// `k` ids in a row, drawn at once: no other draw takes one between them (a delve tier's
    /// devices and rooms).
    pub fn next_run(&self, k: u64) -> IdRun {
        IdRun {
            first: self.0.fetch_add(k, Ordering::Relaxed),
            len: k,
        }
    }

    /// Moves the counter past `id`, an id the host chose, so that no later id equals it.
    pub(crate) fn skip_past(&self, id: EntityId) {
        self.0.fetch_max(id.0.saturating_add(1), Ordering::Relaxed);
    }
}

/// Ids in a row ([`EntityIds::next_run`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdRun {
    first: u64,
    len: u64,
}

impl IdRun {
    /// Its first id.
    #[must_use]
    pub fn first(self) -> EntityId {
        EntityId(self.first)
    }

    /// How many it holds.
    #[must_use]
    pub fn len(self) -> u64 {
        self.len
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.len == 0
    }

    /// Its `i`th id, from 0; `None` past its end.
    #[must_use]
    pub fn get(self, i: u64) -> Option<EntityId> {
        (i < self.len).then(|| EntityId(self.first + i))
    }

    /// Its ids in order.
    pub fn iter(self) -> impl Iterator<Item = EntityId> {
        (self.first..self.first + self.len).map(EntityId)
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

/// A damage over time's hit a refresh grew, each value where it changed (`FUN_140669c90`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrownHit {
    /// Its field in the 0x138's s1: 1 for the start, 2 for the end, 3 for the tick.
    pub hit: u64,
    /// Its `DamageParameters` f12, the stat's factor.
    pub factor: Option<f32>,
    /// Its f32, the flat amount.
    pub flat: Option<i64>,
}

/// A player's minion that its owner's skin may dress ([`WorldEvent::MobPartsLost`]). trvd finds its
/// pieces in that dressing, from key 0 as at its birth, where the prefab's rig holds none of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dressed {
    /// Its owner, whose worn skin dresses it.
    pub owner: EntityId,
    /// Its skeleton, 0x50 f0.
    pub skeleton: String,
    /// The attach points of every part off, those just lost too.
    pub off: Vec<String>,
}

/// The tombstone a dead player leaves where it fell, `prefabs/player_tombstone`, until its respawn:
/// its entity, its position and the player's facing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tombstone {
    pub entity: EntityId,
    /// Its position: where its player fell.
    pub position: [f32; 3],
    /// Its yaw, its player's.
    pub yaw: f32,
}

/// What other players see of a player.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerView {
    /// Entity id in this instance.
    pub entity: EntityId,
    /// Local account id (safe to log; never a Glyph id).
    pub account: AccountId,
    /// In-game display name, when known (never an email: libretrv-store refuses `@` in names).
    pub name: Option<String>,
    /// Current class.
    pub class: ClassId,
    /// Current position.
    pub position: Position,
    /// Current facing.
    pub rotation: Rotation,
    /// When its last movement arrived, if it has moved since it came or was put somewhere.
    pub moved_at: Option<std::time::Instant>,
}

/// A replication event. One goes to each player it is for, through every list on its way out, so
/// its large variants are boxed.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum WorldEvent {
    /// The recipient joined this world: its own entity, its position and its class.
    Joined {
        world: WorldId,
        /// Hub or adventure.
        kind: WorldKind,
        /// The recipient's entity id.
        entity: EntityId,
        /// Where the recipient appears.
        position: Position,
        /// Its facing.
        rotation: Rotation,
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
    /// Garden plants' bodies changed in place (crate::garden), each with its state when that
    /// changed.
    PlantsChanged(Vec<(BlockPos, Option<u32>)>),
    /// Garden plants were watered (crate::garden): their bodies changed, and their data words
    /// with the state, which each has when it changed.
    PlantsWatered(Vec<(BlockPos, Option<u32>)>),
    /// Garden plants were harvested (crate::garden): their cells, their data words changed with
    /// their bodies, each with its state since.
    PlantsHarvested(Vec<(BlockPos, Option<u32>)>),
    /// A cornerstone is placed on a plot, its plot under construction until
    /// [`WorldEvent::CornerstoneReady`]; its blocks follow layer by layer.
    CornerstonePlaced {
        /// The plot's entity id.
        plot: EntityId,
        /// Owner's account.
        owner: AccountId,
        /// The plot it stood on before, when the claim moved it.
        moved_from: Option<EntityId>,
    },
    /// A claim's plot is ready: its owner may build.
    CornerstoneReady {
        /// The plot's entity id.
        plot: EntityId,
    },
    /// A chunk of a ready plot's column is relit.
    CornerstoneLit {
        /// The plot's entity id.
        plot: EntityId,
        /// The chunk's index in the column, from the bottom.
        chunk: u32,
    },
    /// A placed cornerstone's owner made it damageable or not: whether the owner's hits of every
    /// damage type pass in its lot ([`crate::CornerstoneSettings::damageable`]).
    CornerstoneDamage {
        /// The plot's entity id.
        plot: EntityId,
        /// The cornerstone's owner.
        owner: AccountId,
        /// Whether it is damageable now.
        damageable: bool,
    },
    /// A cornerstone was picked up, its plot free again; its blocks reverted in the accompanying
    /// [`WorldEvent::BlocksChanged`].
    CornerstoneRemoved {
        /// The plot's entity id.
        plot: EntityId,
        /// Owner's account.
        owner: AccountId,
        /// Whether a claim moves it (its [`WorldEvent::CornerstonePlaced`] follows).
        part_of_move: bool,
    },
    /// A placed object is there for the recipient: just placed, there when the recipient entered
    /// ([`crate::Registry::show_objects`]), or in a map column it was just sent
    /// ([`WorldEvent::ColumnsDue`]); with the entity id it is shown with
    /// ([`ObjectView::entity`]).
    ObjectPlaced(ObjectView),
    /// A plot is there for the recipient, in its current state: present when the recipient entered
    /// ([`crate::Registry::show_objects`]) or in a map column it was just sent
    /// ([`WorldEvent::ColumnsDue`]).
    PlotShown(PlotView),
    /// A placed object went away.
    ObjectRemoved {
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
        position: [f32; 3],
        /// Its facing (0 faces +z, growing towards +x): a prism's turn; `None` for one that
        /// faces as its prefab does.
        yaw: Option<f32>,
        /// A chest's hits left ([`crate::WorldContent::chest_health`]), a prism's; 0 for a
        /// portal, or a chest whose prefab gives no health.
        health: u8,
        /// A Cursed Skulls totem's quest ([`WorldEvent::QuestShown`]) or a Dark Heart's
        /// ([`WorldEvent::HeartShown`]), which the client looks up at the Loot key or a hit;
        /// `None` for another prop.
        quest: Option<EntityId>,
        /// A vault's lock ([`crate::locks`]); `None` for another prop.
        lock: Option<Box<crate::locks::Lock>>,
    },
    /// A vault's lock changed ([`crate::locks`]): a member is shown opening it, through, or no
    /// longer opening it.
    LockChanged {
        vault: EntityId,
        /// Its lock now.
        lock: Box<crate::locks::Lock>,
    },
    /// A vault's loot item came into being for the member who opened it ([`crate::locks`]), its
    /// tags' loot dropped beside it.
    LootItemSpawned {
        /// Its entity id.
        entity: EntityId,
        prefab: String,
        /// The member's entity, its owner.
        owner: EntityId,
        position: [f32; 3],
    },
    /// The recipient is through a floor's vault ([`crate::locks`]): the host gives it the floor's
    /// souls there on its first `souls_per_week` openings of the week ([`crate::locks::Souls`]).
    VaultOpened {
        /// The floor, from 1.
        floor: usize,
        difficulty: crate::tower::Difficulty,
        souls: Vec<crate::loot::ItemStack>,
        /// How many of the recipient's openings a week pay them (shadow_tower.yaml).
        souls_per_week: u32,
        /// The vault's position.
        at: [f32; 3],
    },
    /// A Cursed Skulls totem's quest is there for the recipient, not started ([`crate::skulls`]):
    /// once its totem may start, or for a player who comes later. Without it the client refuses
    /// the totem's Loot key and hits itself (`FUN_14082d200`).
    QuestShown {
        /// The quest's entity.
        quest: EntityId,
        /// Its totem's spot.
        at: [i32; 3],
        /// Its name, its 0xC0 f21 ([`crate::world_quests`]).
        name: Option<String>,
        /// Its waves' mobs' prefabs.
        waves: Vec<Vec<String>>,
        /// For a Pinnacle: its floor's text and region size (`quest` in shadow_tower.yaml).
        titan: Option<crate::tower::FloorQuest>,
    },
    /// A totem's quest changed ([`crate::skulls`]): a wave of it began, mobs of it died, a wipe
    /// armed it again, or it ended.
    QuestChanged {
        quest: EntityId,
        totem: EntityId,
        /// Its current stage.
        stage: crate::skulls::Stage,
    },
    /// The Shadow Colosseum's quest changed ([`crate::invasions`]): it started, called or bore an
    /// invader, invaders died or went, a wipe armed its skull again, or a player came while it
    /// runs.
    InvasionChanged {
        quest: EntityId,
        /// Its skull.
        totem: EntityId,
        /// What changed.
        change: crate::invasions::InvasionChange,
    },
    /// A Dark Heart's quest is there for the recipient ([`crate::dark_hearts`]), as its trigger
    /// stood or for a player who comes later.
    HeartShown(crate::dark_hearts::HeartQuest),
    /// A Dark Heart's quest started or ended ([`crate::dark_hearts`]).
    HeartChanged {
        quest: EntityId,
        trigger: EntityId,
        /// How.
        change: crate::dark_hearts::HeartChange,
    },
    /// An effect that landed on the recipient's player asks something of its objectives (0x392's
    /// trigger, 0x854's removal, 0x856's track; [`libretrv_content::tables::Prefab::objective`]),
    /// which the world host keeps.
    ObjectiveChanged {
        /// The recipient's player entity.
        player: EntityId,
        /// What it asks.
        change: libretrv_content::tables::ObjectiveChange,
    },
    /// A quest the recipient took part in ended for it, before the experience it pays. It is a
    /// dungeon's clear for each player in it. Or it is a lesser boss's or a Shadow Tower room's
    /// quest end for each player in its dungeon or room ([`crate::skulls`]). Or it is a Dark
    /// Heart's end for each player it credits ([`crate::dungeon_runs`]).
    QuestCompleted {
        /// The recipient's player entity.
        player: EntityId,
        /// The quest's name, its 0xC0 f21 ([`crate::world_quests`]); `None` for one unnamed.
        name: Option<String>,
        /// The role of the chest its end left, which the counters go by; `None` for none.
        chest: Option<crate::dungeon_runs::ChestRole>,
    },
    /// A dungeon the recipient stood in was cleared, a lair too but not a run's
    /// room, after its [`WorldEvent::QuestCompleted`] and experience: nothing goes on the wire
    /// for it; the host pays the recipient's Chaos Factor (`libretrvd`'s `chaos_factor`).
    DungeonCompleted {
        /// The recipient's player entity.
        player: EntityId,
    },
    /// A hit landed on a dungeon's chest: it lost one hit, and at 0 it broke
    /// ([`crate::dungeon_runs`]); it goes tuning.yaml's `dungeons.break_removal_ms` later.
    PropHit {
        /// The chest.
        entity: EntityId,
        /// Who hit it.
        attacker: EntityId,
        /// What struck.
        kind: crate::combat::HitKind,
        /// Its hits left.
        health_after: u8,
        /// Whether the hit rolled critical, which its number shows.
        critical: bool,
        /// The kind its number shows, as [`WorldEvent::MobHit`]'s.
        text: i64,
        /// The way from the chest to its attacker as a yaw, which its breaking flies along
        /// (14 official breaks: `PlayDyingEffects` points at the breaker, within 15 degrees).
        yaw: f32,
    },
    /// A dungeon boss's quest is there for the recipient ([`crate::kill_quests`]): at its dungeon's
    /// waking, or in its current state for a player who arrives later.
    KillQuestShown(Box<crate::kill_quests::KillQuest>),
    /// A dungeon boss's quest ended with its boss's death ([`crate::kill_quests`]), in its current
    /// state: its rewards granted at `granted`, where its chest came.
    KillQuestEnded {
        quest: Box<crate::kill_quests::KillQuest>,
        /// Where its rewards are granted.
        granted: [f32; 3],
    },
    /// The world's cleared dungeons changed, or a player who comes is shown them: the world
    /// map's dungeons go again with the cleared ones marked ([`crate::dungeon_runs`];
    /// [`crate::Instance::dungeon_cleared`]).
    DungeonsCleared,
    /// Dungeons past the world map's first rings came near a player
    /// ([`crate::adventure::dungeons::MAP_REACH`]): the map's cells of `hexes` go again, each
    /// whole, with them ([`crate::Instance::found_dungeons`]).
    DungeonsFound {
        /// The cells that took a dungeon, each once.
        hexes: Vec<crate::zones::Hex>,
    },
    /// A run's last room, its floor's Pinnacle, was cleared ([`crate::dungeon_runs`]): its floor
    /// is cleared at its difficulty for the recipient ([`crate::tower::Clears`]).
    FloorCleared {
        /// The floor, from 1.
        floor: usize,
        difficulty: crate::tower::Difficulty,
        /// The run's time in seconds, from its first totem's first start ([`crate::skulls`]);
        /// `None` when none started.
        seconds: Option<f32>,
        /// Whether the recipient hasn't died since the run's clock started, for the
        /// `Flawless...UltraKills` counters' "flawless". With no clock, whether it never died here.
        flawless: bool,
    },
    /// A dungeon's prop or a totem's quest went away.
    PropRemoved {
        /// Its entity id.
        entity: EntityId,
        /// Where it stood.
        position: [f32; 3],
    },
    /// A mob came into being, as it was born: at its birth, or for a player who comes later.
    MobSpawned(Box<MobView>),
    /// The mob may act now: trvd sends its activation.
    MobActivated {
        mob: EntityId,
        /// Whether it took its target in its birth's frame ([`WorldEvent::MobAwoke`]): its walking
        /// slow goes off, and it stays in its attack state.
        fighting: bool,
    },
    /// A Pinnacle Titan's first update, in its birth's frame (`crate::mobs`): its floor's search
    /// radius, where the floor sets one, and the player it took, if any. Its activation follows at
    /// the next tick.
    MobAwoke {
        mob: EntityId,
        /// Its 0x56 f6, shadow_tower.yaml's `search`.
        search: Option<f32>,
        /// The player it took.
        target: Option<EntityId>,
    },
    /// The mob turned to `yaw` and moves at `velocity` from `position`, or stopped there (a zero
    /// velocity); for a player who comes later, where it is and how it moves now. A client that
    /// misses it shows the mob walking on.
    MobMoved {
        mob: EntityId,
        /// Where it sets off or stops.
        position: [f32; 3],
        /// The way it faces.
        yaw: f32,
        /// The way it looks: a shooting mob's target's bearing while it fights, else `yaw`
        /// (crate::mobs).
        look: f32,
        /// Its velocity, in blocks per second.
        velocity: [f32; 3],
    },
    /// The mob turned to `yaw` and moves at `velocity` from where its client carries it: a start or
    /// a steer of its brain, which leaves where it is to its next [`WorldEvent::MobPosition`]
    /// (tuning.yaml's `ai.transform_on_steer` off; seen, the official server's).
    MobSteered {
        mob: EntityId,
        /// The way it faces.
        yaw: f32,
        /// The way it looks, as [`WorldEvent::MobMoved`]'s.
        look: f32,
        /// Its velocity, in blocks per second.
        velocity: [f32; 3],
    },
    /// Where a moving mob is now: a correction of the client's own reckoning, which may be
    /// missed.
    MobPosition {
        mob: EntityId,
        /// Where it is.
        position: [f32; 3],
        velocity: [f32; 3],
        /// The way it faces.
        yaw: f32,
    },
    /// Where a mob is now, its place alone: while its played state's root motion drives it, which
    /// its client plays itself, and where that drive ends (crate::mobs's `played`). A
    /// client that misses it is put right by the mob's next move.
    MobPlaced {
        mob: EntityId,
        /// Where it is.
        position: [f32; 3],
    },
    /// The mob's velocity changed on its way: each tick of a fall, its landing (vertical 0), a
    /// block that stopped an axis of its move (crate::mobs). A client that misses it carries the
    /// mob on along the velocity before.
    MobVelocity {
        mob: EntityId,
        /// Its velocity now, in blocks per second.
        velocity: [f32; 3],
    },
    /// The push of a mob's crowd, or its pulls' pull, changed its velocity while it moves on
    /// (crate::mobs). A client that misses it is put right by the mob's next
    /// [`WorldEvent::MobPosition`].
    MobPushed {
        mob: EntityId,
        /// Its velocity now, in blocks per second.
        velocity: [f32; 3],
    },
    /// A player's hit that a mob lived through knocked it back, after the hit's
    ///
    /// [`WorldEvent::MobHit`]: it flies off at `velocity` under its gravity until it lands
    /// ([`crate::combat`]).
    MobKnocked {
        mob: EntityId,
        /// The push, with its own velocity included, in blocks per second.
        velocity: [f32; 3],
    },
    /// A mob's bullet stops within the next tick, where it hits a player or meets a block: it
    /// flies there at `velocity`, its way, and is gone at the next tick
    /// ([`WorldEvent::AbilityEntityGone`]).
    BulletStopped {
        bullet: EntityId,
        /// The velocity that takes it to where it stops in a tick, at most its speed.
        velocity: [f32; 3],
    },
    /// A mob's pace changed. A shooting mob runs at its target with its walking slow off, or walks
    /// around its target or away from it with the slow on. A Titan past its leash walks at its
    /// 0x56 f12 (crate::mobs).
    MobPace {
        mob: EntityId,
        /// Its walking slow, a factor on its movement speed; `None` while it runs.
        slow: Option<f32>,
        /// Whether a shot's slow is on beside it ([`WorldEvent::MobCast`]).
        casting: bool,
        /// How many entries its modifier sheet holds after the change, counting its effects' mods
        /// ([`crate::mobs::sheet`]): the map's count at the time the change was sent.
        size: usize,
    },
    /// A shooting mob's shot began or ended slowing it (crate::mobs).
    MobCast {
        mob: EntityId,
        /// Its ability, the source of the slow ([`crate::MobView::ability`]).
        ability: EntityId,
        /// The shot's slow, a factor on its movement speed; `None` when it ends.
        slow: Option<f32>,
        /// Whether its walking slow is on beside it ([`WorldEvent::MobPace`]).
        walking: bool,
        /// How many entries its modifier sheet holds after the change, counting its effects' mods
        /// ([`crate::mobs::sheet`]): the map's count at the time the change was sent.
        size: usize,
    },
    /// A mob's leap jumped at `velocity` (`SetLeapVelocity`, `FUN_14075c980`).
    MobLeapt {
        mob: EntityId,
        /// Its leap's ability item.
        item: EntityId,
        /// Its velocity, in blocks per second.
        velocity: [f32; 3],
    },
    /// An Origin Portal Potion's portal opened ([`crate::town_portal`]): to every player of the
    /// world.
    TownPortalOpened {
        /// The portal's entity.
        portal: EntityId,
        position: [f32; 3],
        /// Its thrower.
        owner: EntityId,
        /// Its thrower's name, empty for none.
        name: String,
    },
    /// An Origin Portal Potion's portal closed ([`crate::town_portal`]): to every player of the
    /// world.
    TownPortalClosed {
        /// The portal's entity.
        portal: EntityId,
        /// Where it stood.
        position: [f32; 3],
    },
    /// The mob turned on the spot.
    MobTurned {
        mob: EntityId,
        /// The way it faces now.
        yaw: f32,
    },
    /// The mob's AI state changed; for a player who comes later, its state when it is not idle.
    MobState { mob: EntityId, state: MobState },
    /// The mob swings its basic attack at the player entity `target`.
    MobAttack {
        mob: EntityId,
        /// The player it swings at; itself for a use that aims at nothing.
        target: EntityId,
        /// The ability slot it uses (0, its basic attack, but for a boss's moves).
        slot: u8,
        /// What its first use of the slot touches of the slot's item.
        touch: Option<crate::mobs::SlotTouch>,
    },
    /// A Titan's drawn ability cooled down, in the walkers' form: `CooldownComplete`, the ability's
    /// path with two empty strings, where its prefab holds 0x112. The 103-463 capture shows the
    /// Spike Walker's Spikebots, the Hydrakken's snakes and 36 of the Dreadnought's. Its cleave's
    /// and its salvo's never came, for unknown reasons.
    MobCooled {
        mob: EntityId,
        /// The ability's prefab, or the effect's.
        path: String,
        /// Whether it is an effect's apply cooldown.
        effect: bool,
        /// Whether that effect's prefab is tagged `silentcooldown`, so its end has no
        /// sound. `FUN_14065ccf0` makes the start silent; the end is assumed to follow.
        silent: bool,
    },
    /// The mob came home from its give-up and heals (crate::mobs): its `HealingState` raises its
    /// HealthRegen by `regen` until it is whole, with its walking slow at 0, in its `heal` state.
    /// With no `regen`, an aggro ended its heal.
    MobHealing {
        mob: EntityId,
        /// Its heal's HealthRegen, twice its most.
        regen: Option<f32>,
        /// Its modifier sheet's size after the change.
        size: usize,
    },
    /// The mob is home and whole again: its heal ends, and it is idle.
    MobHealed {
        mob: EntityId,
        /// Its health now, its most.
        health: f64,
        /// Its modifier sheet's size after the change.
        size: usize,
    },
    /// For a player who comes after a mob was hurt, or at a drain's tick on a minion: its health
    /// now.
    MobHealth { mob: EntityId, health: f64 },
    /// Parts of a mob, or a player's minion, came off (crate::mobs). They come off after the
    /// tick's hits or a strike's that took its health below their shares. That is at its first
    /// tick below them or after its death. For a player who comes later, it is all a mob lost.
    MobPartsLost {
        /// The mob, or the minion.
        mob: EntityId,
        /// The parts, by their index in its 0x1B2 list, in its order.
        parts: Vec<(usize, libretrv_content::tables::PartEntry)>,
        /// How many entries the list holds.
        entries: usize,
        /// How many pieces its rig holds once they are off.
        pieces: usize,
        /// Whether they came off now, so that each client throws their debris: not for a player
        /// who comes later.
        now: bool,
        /// For a minion: its owner and skeleton, and every part taken off; `None` for a mob.
        dressed: Option<Dressed>,
    },
    /// A player's hit on a mob, or a minion's own death ([`crate::ability_entities`]).
    MobHit {
        /// Whether it has a creature's state, which its death clears; a fuse has
        /// none.
        creature: bool,
        /// The mob, or the minion.
        mob: EntityId,
        /// The player entity that hit it, or the minion.
        attacker: EntityId,
        /// What hit it.
        kind: HitKind,
        /// Its health after the hit, 0 when it died.
        health_after: f64,
        /// Whether the hit killed it; a mob goes away after tuning.yaml's
        /// `combat.remove_after_death_ms` ([`WorldEvent::MobRemoved`]), a minion two ticks later
        /// ([`WorldEvent::AbilityEntityGone`]).
        died: bool,
        /// Whether the hit made it chase the attacker (it was not chasing before).
        provoked: bool,
        /// The damage the hit did, critical or not.
        amount: f64,
        /// Whether the hit was critical.
        critical: bool,
        /// The kind its number shows, the hit's f22 ([`libretrv_content::tables::DamageInfo::text`]).
        text: i64,
        /// The way the mob faces.
        yaw: f32,
        /// Where a mob that was moving when it died stopped; `None` for one that stood, or lives.
        stopped: Option<[f32; 3]>,
        /// How its `DamageReceived` names it: a strike's, or an effect's with
        /// `SetHitInvincibility`.
        form: crate::combat::HitForm,
        /// The player whose minion `attacker` is, or whose minion's effect applied the effect that
        /// hit, whose client shows the number.
        owner: Option<EntityId>,
    },
    /// A mob went away: dead, or despawned.
    MobRemoved {
        mob: EntityId,
        /// Where it was.
        position: [f32; 3],
    },
    /// The world's mobs whose prefabs are `WorldHealth`
    /// ([`libretrv_content::tables::Prefab::world_health`]) changed by a birth or a removal, or a
    /// player who comes is shown them: the world health bar's list (0x2CE f0), which only the
    /// server writes (`FUN_1407c99a0`, `FUN_1407c9d60`).
    WorldHealthMobs {
        /// Those mobs, in spawn order, the dead ones not yet gone among them.
        mobs: Vec<EntityId>,
    },
    /// A player was hurt: by a mob's swing ([`HitKind::Mob`]), a trap ([`HitKind::Trap`]) or, in
    /// a PvP world, by another player.
    PlayerHurt {
        /// The player entity hurt.
        victim: EntityId,
        /// The mob or player entity that hit it.
        attacker: EntityId,
        /// What hit it.
        kind: HitKind,
        /// Its health after the hit: 0 when the hit killed it, 1 when it was saved.
        health_after: f64,
        /// The health the hit took; a save's, the whole blow.
        amount: f64,
        /// Whether a player's hit was critical; a mob's never is.
        critical: bool,
        /// The kind of number a player's hit shows, as for [`WorldEvent::MobHit`].
        text: i64,
        /// When a lethal hit left it at 1 by the death save, which this is ([`crate::combat`]).
        saved: Option<Instant>,
        /// How its `DamageReceived` names it: as a swing, a bullet, or an effect with
        /// `SetHitInvincibility`.
        form: crate::combat::HitForm,
        /// The velocity a mob's hit pushes it with, its own velocity included
        /// ([`crate::combat::knockback`]), when it does.
        push: Option<[f32; 3]>,
    },
    /// A player's regeneration moved its health since its last such update, which comes every
    /// tuning.yaml's `combat.regen_period` (`Instance::regenerate`).
    HealthRegenerated {
        /// The player entity.
        entity: EntityId,
        /// Its health now.
        health: f64,
        /// Whether it is whole again, which ends its updates.
        full: bool,
    },
    /// A heal restored health ([`crate::effects`]: a 0x1D6 heal's add, a projectile's heal of a
    /// friend).
    Healed {
        /// The entity healed.
        target: EntityId,
        /// Its healer: the heal's caster, else its holder.
        healer: EntityId,
        /// The health it restored, within the target's most.
        amount: f64,
        /// The target's health after it.
        health_after: f64,
    },
    /// A player died of the hit before it, a [`WorldEvent::PlayerHurt`] to 0: it is
    /// out of the fight until its respawn ([`crate::combat`]).
    PlayerDied {
        /// The player entity.
        victim: EntityId,
        /// The mob or player entity whose hit killed it.
        killer: EntityId,
        /// The unit vector on the ground plane from the killer to it (+z when both are on the same
        /// spot).
        away: [f32; 3],
        /// Whether it died in a Pinnacle, whose dead the server raises itself ([`crate::skulls`]).
        raised: bool,
        /// The tombstone it left where it fell ([`crate::combat`]); `None` for a raised one's or
        /// in a minigame.
        tombstone: Option<Tombstone>,
    },
    /// A dead player's respawn waits on the server (a wave holds it, or tuning.yaml's
    /// `combat.respawn_delay_ms` is not past): its gate closes until a
    /// [`WorldEvent::RespawnAllowed`]; to that player alone, in the tick of its death.
    RespawnHeld {
        /// The player entity.
        entity: EntityId,
    },
    /// The tombstone of a player who died before the one told arrived, as its death's
    /// [`WorldEvent::PlayerDied`] showed it to those present.
    TombstoneShown {
        /// The dead player's entity.
        victim: EntityId,
        /// The mob or player entity whose hit killed it.
        killer: EntityId,
        tombstone: Tombstone,
    },
    /// A tombstone went away with its player's respawn or leave; sent to the players who were sent
    /// it, except that player ([`crate::combat`]).
    TombstoneGone {
        tombstone: EntityId,
        /// Where it stood.
        position: [f32; 3],
    },
    /// With deaths off ([`crate::Registry::set_player_death`]), a hit that would have killed a
    /// player knocks it out instead. It is whole again and goes to the world's spawn, in a
    /// run's world the start of its room. This comes after its [`WorldEvent::PlayerHurt`],
    /// which shows 1.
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
        /// How many kills it is for.
        kills: u32,
    },
    /// A dead player's respawn that was held ([`WorldEvent::RespawnHeld`]) is allowed: its wave is
    /// over and tuning.yaml's `combat.respawn_delay_ms` past its death; to that player alone.
    RespawnAllowed {
        /// The player entity.
        entity: EntityId,
    },
    /// A dead player lives again ([`crate::Registry::respawn`]), or a Pinnacle's dead was raised
    /// where it was taken ([`WorldEvent::PlayerTaken`]).
    PlayerRespawned {
        /// The player entity.
        entity: EntityId,
        /// Its health again, its most.
        health: f64,
        /// Where it lives again: the world's spawn.
        spawn: Position,
        /// Whether the server raised it, with no request.
        raised: bool,
        /// The tombstone its death left, which goes away with its respawn ([`crate::combat`]). Its
        /// own client learns that from this event's frames, and the others from
        /// [`WorldEvent::TombstoneGone`].
        tombstone: Option<Tombstone>,
    },
    /// The server moved a player: a Pinnacle's dead to its room's arrival, to be raised there
    /// ([`crate::skulls`]), or one fallen out of the world back where it last stood
    /// ([`crate::void_rescue`]).
    PlayerTaken {
        /// The player entity.
        entity: EntityId,
        /// Where it went.
        spawn: Position,
    },
    /// The liquid at a player's feet changed ([`crate::liquids`]): its 0x26 goes from `was` to
    /// `now`, each field that differs.
    LiquidChanged {
        /// The player entity.
        player: EntityId,
        /// The state its 0x26 had.
        was: Liquid,
        /// The state it has now.
        now: Liquid,
    },
    /// A hit of the block tool wore the block, or the placed object, at `pos` down by `amount`.
    /// It is never 0 (the client takes a hit of 0 as the end of the block's crack). It is a hit
    /// the client's gates let through ([`crate::Registry::hit_blocks`]), or one on a placed
    /// object its hitter may take ([`crate::Registry::hit_objects`]). Or it is the last hit of
    /// the rest of a block's health when the block tool takes it away
    /// ([`crate::Registry::break_block`]).
    BlockDamaged {
        /// The block, or the cell the placed object is on.
        pos: BlockPos,
        /// The damage the hit did, at most what the block had left of its maximum.
        amount: u32,
        /// The power of what hit it: the block tool, an attack or a trampling mount
        /// (`MAPDATA_BLOCK_DAMAGE` field 4; the client never reads it).
        power: u32,
        /// The player entity that hit it, or a mob, for its own use.
        hitter: EntityId,
    },
    /// A projectile's block contact or an explosion's block pass wore out the block at `pos`
    /// (`crate::ability_entities`).
    BlockWornOut {
        /// The block.
        pos: BlockPos,
        /// The power and the hit that wore it.
        tool: crate::wear::BlockTool,
    },
    /// A worn block that is still there healed a step ([`crate::wear`]): `wear.regrow_after_ms`
    /// (from tuning.yaml) after its last hit or heal, by `wear.regrow_share` of its maximum.
    BlockRegrown {
        /// The block.
        pos: BlockPos,
        /// The damage it healed.
        damage: u32,
    },
    /// Map columns the recipient is sent now, in this order. Each goes as the world sends it
    /// ([`crate::Instance::column`]: the world's edits inside it) in the variant `open` names.
    /// They are streamed to it as it moves ([`crate::Registry::columns_due`]). Or they are a
    /// protection switch's re-send of the columns it holds ([`crate::Registry::resend_due`]).
    ColumnsDue {
        /// The columns' origins, their minimum corners, in the order they go.
        origins: Vec<[i32; 2]>,
        /// Whether they go out opened: the world's protection switch is off.
        open: bool,
    },
    /// Slots of a player's inventory changed: to the player, every slot that changed; to the
    /// others, the slots of the containers they are shown ([`InventoryUpdate::for_others`]).
    InventoryChanged {
        /// The player entity whose inventory it is.
        player: EntityId,
        /// What changed.
        update: InventoryUpdate,
    },
    /// A player's Loot Collector collected or bought back items ([`crate::deconstruct`]): its
    /// slots as [`WorldEvent::InventoryChanged`] has them, then its records added (`Some`) or
    /// dropped (`None`) by key, and how many it holds after them.
    Deconstructed {
        /// The player entity.
        player: EntityId,
        /// What changed.
        update: InventoryUpdate,
        /// The records that changed.
        log: Vec<crate::deconstruct::RecordChange>,
        /// The records held after them.
        held: usize,
    },
    /// Records of a player's `BuyBack` were not bought back ([`crate::deconstruct`]): how many
    /// were (`FUN_1402494b0`).
    BuyBackFailed {
        /// The player entity.
        player: EntityId,
        /// The records bought back.
        bought: i64,
    },
    /// Items of a player's `Deconstruct` were not collected ([`crate::deconstruct`]): how many
    /// were, and the flags the client picks its text by (`FUN_1402495c0`).
    DeconstructFailed {
        /// The player entity.
        player: EntityId,
        /// The items collected.
        collected: i64,
        /// Whether one failed for a reason the window has no text for.
        unknown: bool,
        /// Whether one failed for want of room.
        full: bool,
    },
    /// Loot fell as a cube that collects itself ([`crate::loot::LootCube`]): it appears holding its
    /// item and flies to its owner at once.
    LootCollected(Box<crate::loot::LootCube>),
    /// A community chest's slots changed ([`crate::chests`]): its entity and the change.
    ChestChanged {
        /// The chest's entity.
        chest: EntityId,
        /// Its changed slots.
        change: crate::inventory::InventoryChange,
    },
    /// A club chest's slots changed, its club's storage of `kind` ([`crate::chests`]), which every
    /// chest of that kind in the club's world shows.
    ClubChestChanged {
        /// Which of the club's chests.
        kind: crate::chests::ChestKind,
        /// Its changed slots.
        change: crate::inventory::InventoryChange,
    },
    /// A player's ally came into being beside it, or a familiar on its bone ([`crate::allies`]).
    AllySpawned(crate::allies::AllyView),
    /// An ally set off, turned, changed its pace, stopped or was put back beside its player at
    /// `position`: at each start, turn, change of pace, stop and catch-up.
    AllyMoved {
        ally: EntityId,
        /// Where it is.
        position: [f32; 3],
        /// Its velocity from there.
        velocity: [f32; 3],
        /// The way it faces.
        yaw: f32,
        /// How fast the clients let it go from now.
        pace: crate::allies::Pace,
        /// How fast they let it go until now.
        was: crate::allies::Pace,
    },
    /// An ally went away from `position`: its player chose another or none, or left.
    AllyGone {
        ally: EntityId,
        /// Where it was.
        position: [f32; 3],
    },
    /// `player`'s first held no-ride (0x300) came, `on`, or its last went: while one holds, it
    /// rides and glides on nothing (`FUN_14066f9b0`, `FUN_14066fa30`).
    RideBlocked {
        player: EntityId,
        /// Whether one holds now.
        on: bool,
    },
    /// A held 0x298 or polymorph, or an ability entity's 0x216, came or went: `player`'s slot
    /// type `slot` has the hide flags `mask` now.
    SlotHidden {
        player: EntityId,
        /// The slot type.
        slot: i64,
        /// Its reason bits, 0x84 f2's element.
        mask: i64,
    },
    /// Loot fell as a cube that waits for its owner's `Loot` ([`crate::loot::LootCube`], with
    /// `collects_itself` false), or as a drop that the server picks up ([`crate::effects`]). It
    /// appears tossed up, holding its item, and stays.
    LootSpawned(Box<crate::loot::LootCube>),
    /// A waiting cube was looted or a drop's picked up: it flies to `collector` over `flight`
    /// seconds, then goes ([`WorldEvent::LootGone`]).
    LootPickedUp {
        cube: EntityId,
        /// The player entity that looted it, which is its owner.
        collector: EntityId,
        /// Its flight, in seconds.
        flight: f32,
    },
    /// A collected cube's flight is over: it goes from `at`.
    LootGone {
        cube: EntityId,
        /// Where it appeared.
        at: Position,
    },
    /// What the player collected lately, for its "+n" notice: each item's name key and how many,
    /// at most tuning.yaml's `loot.notice_items`.
    LootNoticed {
        /// Name key, count and whether it went to the build bag, in the order they came.
        items: Vec<(String, u32, bool)>,
    },
    /// The player found loot whose roll tells it so ([`crate::loot_tags::Found`]), such as a
    /// Chaos Chest.
    ItemFound(crate::loot_tags::Found),
    /// The recipient's Magic Find raised the piece whose cube spawns next ([`crate::drops`]). Its
    /// chat says so, with `$MagicFind_Triggered` right before the raised piece's cube.
    MagicFindTriggered {
        /// The recipient's player entity.
        player: EntityId,
    },
    /// An item's use added `amount` to the player's counter `metric` (0x810, [`crate::boosts`]).
    /// The host keeps it; it is sent to no client.
    MetricAdded {
        /// The player's entity.
        player: EntityId,
        /// The counter, its place in `PLAYER_METRICS`.
        metric: usize,
        /// What it adds.
        amount: i64,
    },
    /// The player broke a dungeon chest, whose loot fell for it (trvd's rewards of play,
    /// [`crate::Registry::chest_credited`]).
    ChestBroken {
        /// The props row that placed it.
        role: crate::dungeon_runs::ChestRole,
        /// Where it stood.
        at: [f32; 3],
        /// The biome of a dungeon's boss chest, `None` for a Shadow Tower room's (the hourly
        /// challenges score by it).
        biome: Option<crate::worlds::Biome>,
    },
    /// A player's active class's gear changed ([`crate::gear`]): an equip, an unequip, or a change
    /// of its class inventory's slots of the class.
    EquipmentChanged {
        /// The player entity.
        player: EntityId,
        /// The slots that changed.
        update: InventoryUpdate,
        /// Each slot type whose binding the change set, and its global slot or -1.
        bindings: Vec<(i64, i64)>,
        /// What the change made of its stats.
        stats: StatChange,
    },
    /// A player's gem was upgraded ([`crate::forge`]): the registry index of the container holding
    /// it, the gem and the result, a `gem_upgrade_result`, which the gem windows show
    /// (`FUN_140683110`).
    UpgradeFinished {
        /// The player entity.
        player: EntityId,
        /// The registry index of the gem's container.
        container: u32,
        /// The gem.
        item: EntityId,
        /// What came of it.
        result: i64,
    },
    /// A player's open of its lockbox was refused ([`crate::lootbox`]): the registry index of the
    /// container holding the box, and the box.
    LockboxRefused {
        /// The player entity.
        player: EntityId,
        /// The registry index of the box's container.
        container: u32,
        /// The box.
        item: EntityId,
    },
    /// A player's lockbox opened ([`crate::lootbox`]): the registry index of the container that
    /// held the box, the box, what it gave, the slots it changed and, when it changed them, the
    /// player's karma counts whole.
    LockboxOpened {
        /// The player entity.
        player: EntityId,
        /// The registry index of the box's container.
        container: u32,
        /// The box.
        item: EntityId,
        /// What it gave.
        reward: crate::lootbox::Reward,
        /// The slots it changed.
        update: InventoryUpdate,
        /// The player's karma, when the open changed it.
        karma: Option<crate::lootbox::Karma>,
    },
    /// A player used up its ring box ([`crate::lootbox`]): the registry index of the container that
    /// held the box, the box, its path, the cube that brings the ring, collected at once, and the
    /// slots the use changed.
    BoxUsed {
        /// The player entity.
        player: EntityId,
        /// The registry index of the box's container.
        container: u32,
        /// The box.
        item: EntityId,
        /// The box's prefab path.
        path: String,
        /// The ring's cube.
        cube: Box<crate::loot::LootCube>,
        /// The slots it changed.
        update: InventoryUpdate,
    },
    /// A player used up one of its 0x31C items, a boost ([`crate::boosts`]) or a gearcraft item
    /// ([`crate::gearcraft`]): the registry index of the container that held it, the item, its
    /// path, and the slots the use changed.
    ConsumableUsed {
        /// The player entity.
        player: EntityId,
        /// The registry index of the item's container.
        container: u32,
        item: EntityId,
        /// The item's prefab path.
        path: String,
        /// The slots it changed.
        update: InventoryUpdate,
    },
    /// A player's use of its 0x31C item was refused and kept it: a gearcraft item's that gave
    /// nothing ([`crate::gearcraft`]), a running boost's again, or one whose effects' requirements
    /// fail ([`crate::boosts`]).
    ConsumableBlocked {
        /// The player entity.
        player: EntityId,
        /// The registry index of the item's container.
        container: u32,
        item: EntityId,
        /// The answer's bool: true when a copy already runs, which the client shows as
        /// `$Effect_Consumable_Already_Applied` (`FUN_140138e00`).
        applied: bool,
        /// The answer's reason, shown as it is when not empty: the failing requirements' texts
        /// (`FUN_140735250`).
        reason: String,
    },
    /// What a player's forge window would show of an upgrade ([`crate::forge`]): the item as the
    /// upgrade would make it, under a new id, and the id of the item it is made from. `None` when
    /// there is nothing to show.
    UpgradePreviewed {
        /// The player entity.
        player: EntityId,
        /// The item made, and the item's id.
        preview: Option<Box<(crate::inventory::Item, EntityId)>>,
    },
    /// A player's stats changed ([`crate::stats`]): the keys of its modifier map that went, the
    /// entries that came and the context when it changed, for its stats component's delta.
    StatsChanged {
        /// The player entity.
        player: EntityId,
        /// What changed.
        change: StatChange,
    },
    /// The player's power rank changed ([`crate::Registry::power_rank`]); to that player.
    PowerRankChanged {
        /// The player entity.
        player: EntityId,
        /// Its power rank now.
        power_rank: i64,
    },
    // The interaction ([`crate::abilities`])
    /// A player's ability started on the engine: the others see `BeginInteraction (item)`
    /// (mode 2); its owner gets nothing.
    InteractionStarted {
        /// The player entity.
        player: EntityId,
        /// The ability item's entity id.
        item: u64,
    },
    /// A player's ability ended on the engine: the others see `EndInteraction ()` (mode 2).
    InteractionEnded {
        /// The player entity.
        player: EntityId,
    },
    /// A player's teleport or charge 0x78 was aimed: the others' copies of its item go to `target`
    /// from `position`, as its client sent them (`SetPositionTarget`; `FUN_14075cb10`, mode 2).
    DashAimed {
        /// The player entity.
        player: EntityId,
        /// The dash's item's entity id.
        item: u64,
        /// Where it goes.
        target: [f32; 3],
        /// Where its client had it.
        position: [f32; 3],
    },
    /// A player's leap 0x78 jumped at `velocity`: the others' copies of its item are sent it
    /// (`SetLeapVelocity`; `FUN_14075c980`, mode 2).
    DashLeapt {
        /// The player entity.
        player: EntityId,
        /// The leap's item's entity id.
        item: u64,
        /// Its velocity, in blocks per second.
        velocity: [f32; 3],
    },
    /// A player's interaction of `counter` was cancelled or refused: `CancelInteractionRPC
    /// (counter)` to its owner alone or to every viewer, as `to` says (modes 1 and 3).
    InteractionCancelled {
        /// The player entity.
        player: EntityId,
        /// The interaction's counter.
        counter: i64,
        /// Who gets it.
        to: crate::abilities::CancelTo,
    },
    /// A player's fishing state, 0x202 f0, changed ([`crate::fishing`]), sent to every player
    /// present.
    FishingState {
        /// The player entity.
        player: EntityId,
        /// `KFishingState`: 0 none, 1 casting, 2 fishing, 3 reeling (`0x141358580`).
        state: i64,
    },
    /// A player's bobber floats: `SpawnedLure (int64 bobber)` on 0x202 (257), to every player
    /// present (`FUN_1406d4640`, the authority's 0x202 slot 25;
    /// [`crate::fishing`]).
    LureSpawned {
        /// The player entity.
        player: EntityId,
        /// The bobber.
        lure: EntityId,
    },
    /// The server ended a player's cast: `CancelFishing ()` on 0x202 (257), the owner's client
    /// resetting at it alone, as the others' copies do ([`crate::fishing`]).
    FishingCancelled {
        /// The player entity.
        player: EntityId,
    },
    /// A world's nibble chance rose ([`crate::fishing`]): `WORLD_ENTITY_UPDATE {0: the service
    /// holding FishingService 0x7F4, 1: its body, f0 the chance}` to every player present.
    NibbleRose {
        /// The chance, 0 to 1.
        chance: f32,
    },
    /// A cast ended, after its state 0 ([`crate::fishing`]): `WORLD_AREA_TAG {0:
    /// "FishingPoolGroup"}` to the others (S1, 9 in the hub).
    FishingAreaTag,
    /// A player's reel landed a catch, whose drop went out ahead: `SpawnedLoot (int rarity)` on
    /// 0x202 (257), to its owner alone, whose client plays `Play_fishing_catch_<rarity>`
    /// (`FUN_1406d43e0`; [`crate::fishing`]).
    FishCaught {
        /// The player entity.
        player: EntityId,
        /// The caught item's own rarity, 0x62 f9 (the boot's 0).
        rarity: i64,
    },
    /// A player's energy was set to a new whole number ([`crate::energy`]): `SetCombatEnergyLocal
    /// (int)` to its owner (`FUN_1408c2030`, mode 1), or `SetNChargeLocal (int)` while its
    /// energy is N-Charge (hotbar mode 3, [`crate::energy::EnergyStats::routed`]).
    EnergySet {
        /// The player entity.
        player: EntityId,
        /// Its energy now, the whole number.
        energy: i32,
    },
    /// A player's N-Charge was set to a new whole number by a cave's own change
    /// ([`crate::geode::ncharge`]): `SetNChargeLocal (int)` to its owner (`FUN_1408c2470`).
    NChargeSet {
        /// The player entity.
        player: EntityId,
        /// Its N-Charge now, the whole number.
        ncharge: i32,
    },
    /// A heal with s1.f8 forgot a player's last death save (`Sim::rearm_save`): its 0x02 f11 at
    /// -10, to its owner (`FUN_1408c1be0`; seen in the hub-world capture, after each of 7 automatic
    /// drinks of the Death-Defying Vial).
    SaveRearmed {
        /// The player entity.
        player: EntityId,
    },
    /// A fuel pool's add, spend or reset ([`crate::fuel`]): `OnFuelChanged (type, old, new)` and
    /// the pool's 0x1CC entry, to every player present (`FUN_1406dc030`, mode 3).
    FuelChanged {
        /// The pool's holder.
        entity: EntityId,
        /// The fuel type.
        kind: u32,
        /// The amount before.
        old: f32,
        /// The amount after.
        new: f32,
        /// When the call wrote the pool's time, if it did.
        at: Option<Instant>,
    },
    /// A fuel pool a class switch dropped with no event ([`crate::fuel`]): its 0x1CC entry back to
    /// 0, to every player present.
    FuelDropped {
        /// The pool's holder.
        entity: EntityId,
        /// The fuel type.
        kind: u32,
        /// The amount it held.
        old: f32,
    },
    /// A cooldown of a player's made its entry ([`crate::cooldowns`]): the whole entry, a 0x112 op
    /// 1, to its owner.
    CooldownStarted {
        /// The player entity.
        player: EntityId,
        /// The entry after the start.
        started: crate::cooldowns::Started,
    },
    /// A cooldown effect changed a player's running cooldown (0x22C), the tick wrapped what it left
    /// at 0, or a charge was spent on a live entry. The event is a 0x112 op 2 of `remaining`, and
    /// of `charges` at a wrap or a spend.
    CooldownChanged {
        /// The player entity.
        player: EntityId,
        /// The item's prefab path.
        path: String,
        /// The time left in seconds.
        remaining: f64,
        /// The charges left, at a wrap or a spend.
        charges: Option<i32>,
    },
    /// A cooldown of a player's came back to its maximum charges: `CooldownComplete (path, vfx,
    /// sound)` to its owner (`FUN_14065ce70`, mode 1), and its entry gone.
    CooldownCompleted {
        /// The player entity.
        player: EntityId,
        completion: crate::cooldowns::Completion,
    },
    // Effects ([`crate::effects`])
    /// An effect was added to `holder` ([`crate::effects`]). It carries what the 0x102 add
    /// carries: its map, its id, its prefab and the wire id of its effect component. Then its
    /// section 0 f1 and f5, and its caster and the caster's team (0x0C f0 and f1). Last, its 0xD4
    /// `transient` and its kind's fields.
    EffectAdded {
        /// The holder, section 0 f0.
        holder: EntityId,
        /// The effect's id, the map's key and the prefab reference's id.
        effect: EntityId,
        map: crate::effects::EffectMap,
        /// Its prefab, short form.
        prefab: String,
        /// The wire id of its effect component.
        component: u64,
        /// Section 0 f1, as the apply carried it; `None` leaves it out.
        source: Option<i64>,
        /// The caster, 0x0C f0.
        caster: EntityId,
        /// The caster's team, 0x0C f1.
        team: i64,
        /// Its start on the instance's clock, section 0 f5 in the world clock's seconds once the
        /// host has turned it ([`crate::effects`]).
        start: Instant,
        /// Whether 0xD4 f1 carries `transient`.
        transient: bool,
        /// A damage over time's next tick on the instance's clock, s1.f7 in the world clock's
        /// seconds; `None` for any other kind.
        next_tick: Option<Instant>,
        /// The entity it came from, 0x0C f2. It's the holder for an effect an ability entity
        /// holds from its birth (the lava converter on Ice Crash's impact entity,
        /// [`crate::ability_entities`]). Else it's the caster.
        from: EntityId,
    },
    /// A held effect was refreshed in place. Every player present gets the 0x102 patch of its
    /// effect component. Then comes `ResetActivationTime` with the component's index, an effect
    /// RPC of mode 1. On a player holder it goes to that player's session alone. On any other
    /// holder it's assumed to go to everyone.
    EffectRefreshed {
        holder: EntityId,
        /// The effect's id.
        effect: EntityId,
        map: crate::effects::EffectMap,
        /// The wire id of its effect component.
        component: u64,
        /// The component's index, half its wire id (136 for 0x110).
        index: u64,
        /// The patched section 0 f1, where its add carried one; `None` leaves it as it was.
        source: Option<i64>,
        /// The refresh on the instance's clock, section 0 f5 in the world clock's seconds once the
        /// host has turned it ([`crate::effects`]).
        start: Instant,
        /// The hits of a damage over time the refresh grew, in the patch to everyone (exe
        /// reads).
        grown: Vec<GrownHit>,
        /// Whether the patch goes out. It's false for an effect sent by its mods alone
        /// ([`crate::effects::Via::System`]). Its refresh is just its `ResetActivationTime`, sent
        /// to its player holder.
        patch: bool,
    },
    /// A held trigger's first activation in a delve's world, its event heard and its cooldown
    /// free, before its chance (an empty patch of its 0x102 entry, custom_raw `0100`,
    /// once a holder; never on an f11 trigger, [`crate::delves::mods`]).
    EffectMarked {
        holder: EntityId,
        /// The trigger's id.
        effect: EntityId,
        map: crate::effects::EffectMap,
    },
    /// A held effect ended: the 0x102 removal from its map.
    EffectRemoved {
        holder: EntityId,
        /// The effect's id.
        effect: EntityId,
        map: crate::effects::EffectMap,
    },
    /// An effect's mods came on a player's stats or went ([`crate::stats::Source::Effect`]): its
    /// stats component's delta as [`WorldEvent::StatsChanged`]'s, the entries added in the effect
    /// form, `source` their f4 (the effect, or the player when the effect's s1.f9 says so).
    EffectStatsChanged {
        /// The player entity.
        player: EntityId,
        effect: EntityId,
        /// The entries' source, f4.
        source: EntityId,
        /// What changed.
        change: StatChange,
    },
    /// A mob's modifier sheet changed by an effect's mods or a key's slow ([`crate::mobs::sheet`]):
    /// its stats component's delta, the added entries, the removed keys and the map's size after
    /// them, its slows counted.
    MobSheetChanged {
        mob: EntityId,
        /// What changed.
        change: crate::mobs::sheet::SheetChange,
    },
    // Stun, damage over time and the shield
    /// A hit took no health ([`crate::combat`]): only `OnDamageDealt (target, 0)` to its attacker's
    /// player alone; a hit of 0 on today's
    /// path stays a hit of 0.
    NothingDealt {
        /// The player entity that dealt it.
        attacker: EntityId,
        /// The mob or player entity it hit.
        target: EntityId,
    },
    /// A damage modifier (0x20A) that shows it scaled a hit on its holder, before the hit's own
    /// events: its effect RPC `OnDamageModified` on the holder, to every client, which plays its
    /// particles and sound (`FUN_1406f89d0`, mode 3).
    DamageModified {
        /// Its holder, whose hit it scaled.
        holder: EntityId,
        /// The modifier, a held effect.
        effect: EntityId,
    },
    /// A mob's AI flags changed: at its first stun's start and its last stun's end
    /// ([`crate::effects`]), and at its played state's `rotate_off` and `rotate_on`, its use's end
    /// and the next use's begin (`crate::mobs`'s `played`).
    MobAiFlags {
        mob: EntityId,
        /// 0x56 f17.
        flags: i64,
    },
    // Bullets and ability entities
    /// A player's or a mob's bullet was fired (`Instance::fire`, `Sim::mob_shot`,
    /// [`crate::ability_entities`]). It's a form-A spawn of its prefab with the owner in field 6
    /// and the draw in field 7. Its own client re-keys its prediction of that id (`FUN_1404ebb50`).
    /// It carries 0x2E {f0 origin, f1 velocity, f6 rotation} and 0xAE {f1 the clock, f2 life}. Then
    /// 0x0C {f0 owner, f1 team} and 0x28 {f0 true}.
    BulletFired {
        /// The bullet, from the registry's counter.
        bullet: EntityId,
        /// The player or mob entity that fired it.
        owner: EntityId,
        /// The owner's team, 0x0C f1.
        team: i64,
        /// The draw of the owner's prediction generator that its shot took, field 7; for a mob's
        /// bullet, a number of its own.
        draw: u64,
        /// Its prefab, short form, field 2.
        prefab: String,
        /// Where it leaves, 0x2E f0.
        origin: [f32; 3],
        /// Its velocity in blocks per second, 0x2E f1.
        velocity: [f32; 3],
        /// Its gravity, 0x2E f3, when its spawn sets one over its prefab's: a throw's f2.
        gravity: Option<f32>,
        /// The way it faces, 0x2E f6's turn about y (0 faces +z, growing towards +x).
        yaw: f32,
        /// Its nose's pitch after the yaw, about the facing's left (`ability_entities::pitch_of`):
        /// a conveyance form's throw's, which its spawn sets with 0xAE f14 so that its client
        /// keeps the nose along the flight (`FUN_140786630`); `None` for any other.
        pitch: Option<f32>,
        /// Its life, 0xAE f2: the shooter's f1.
        life: std::time::Duration,
        /// Its collision mask, 0xAE f6, when its spawn sets one but the schema's default: a throw's
        /// f24.
        mask: Option<i64>,
        /// Its spawn on the instance's clock, 0xAE f1 in the world clock's seconds once the host
        /// has turned it.
        start: Instant,
        /// A launcher's item and the direction its Shot sent, which the others are sent, unlifted
        /// (`SetAimDirection`, `FUN_14065a870`).
        aim: Option<(u64, [f32; 3])>,
        /// A 0x22A's spawn's own; `None` for a 0xAE.
        returner: Option<Box<crate::ability_entities::ReturnerSpawn>>,
        /// Whether it flies; one that does not, a blast leap's explosion, spawns with 0x2E f0 and
        /// 0x0C alone beside 0x28.
        flies: bool,
        /// Whether its owner's client predicted nothing of it: set for a conveyance form's throw
        /// (crate::conveyance_forms), which its owner is sent like anyone else's.
        unpredicted: bool,
    },
    /// A 0x22A turned ([`crate::ability_entities`]): one update of it, no velocity, as the client
    /// flies the same turn itself (`FUN_1406319e0`).
    BulletTurned {
        bullet: EntityId,
        /// What it passes through from now on, f7.
        pierce: i64,
        /// Its hit up to now, f3.
        from: Box<libretrv_content::tables::DamageInfo>,
        /// Its hit from now on, s1.f1, of which f3 tells what differs.
        to: Box<libretrv_content::tables::DamageInfo>,
    },
    /// An ability entity came into being: an icicle, an explosion, an impact entity (a form-A
    /// spawn without fields 6 and 7, then the scale and the collision mask its spawner set;
    /// [`crate::ability_entities::AbilityEntityView`]).
    AbilityEntitySpawned(Box<crate::ability_entities::AbilityEntityView>),
    /// A player's minion came into being, a creature its ability spawned (a form-A spawn without
    /// fields 6 and 7; [`crate::ability_entities::MinionView`]).
    MinionSpawned(Box<crate::ability_entities::MinionView>),
    /// A minion's activation, at its first tick: the mobs' activation without 0x0E.
    MinionActivated { minion: EntityId },
    /// A walking minion's activation, at its first tick: a mob's activation, on its brain's state
    /// component.
    WalkerActivated {
        minion: EntityId,
        /// Its brain's class, 0xDE f0's.
        brain: String,
    },
    /// A walking minion's AI state changed: a mob's form, on its brain's state component
    /// (crate::ability_entities's `walker`).
    WalkerState {
        minion: EntityId,
        /// Its brain's class, 0xDE f0's.
        brain: String,
        state: MobState,
    },
    /// A turret minion took a target, or lost it: 0x56 f8 and f18, 0x76 its state (the
    /// plants of capture C).
    MinionTargeted {
        minion: EntityId,
        /// Its target; `None` for none.
        target: Option<EntityId>,
    },
    /// A turret minion turned to its target: `SetRotationLocal` and 0x2E f6 (15 of
    /// each on the plants of capture C).
    MinionTurned {
        minion: EntityId,
        /// Its facing.
        yaw: f32,
    },
    /// A turret minion used the ability of its slot `slot`: `UseItemInSlot`, as a
    /// mob's.
    MinionUsed { minion: EntityId, slot: u8 },
    /// A walking minion's ability cooled: `CooldownComplete`, the ability's path with two empty
    /// strings.
    MinionCooled {
        minion: EntityId,
        /// The ability's prefab.
        path: String,
    },
    /// What a 0x2BC its entity holds, or a 0x156 on a minion, changed of its drawn size
    /// ([`crate::effects`]). It's 0x2E f4, 0x0A f4's f1 and f2, and 0x2A f0, each in
    /// one update.
    Scaled {
        entity: EntityId,
        /// Its scale, 0x2E f4.
        scale: f32,
        /// Its capsule's radius and height, 0x0A f4 f1 and f2, when its prefab has one.
        capsule: Option<[f32; 2]>,
        /// Its box, 0x2A f0, when its prefab has one.
        bounds: Option<[f32; 3]>,
    },
    /// A 0x2BC's add rewrote its holder's drawn size at its start factor ([`crate::effects`]'s
    /// `scale`): the parts that changed (`None` for each that did not), in one update after the
    /// add's.
    Reshaped {
        entity: EntityId,
        /// Its scale, 0x2E f4.
        scale: Option<f32>,
        /// Its capsule's radius, 0x0A f4 f1.
        radius: Option<f32>,
        /// Its capsule's height, 0x0A f4 f2.
        height: Option<f32>,
        /// Its box, 0x2A f0.
        bounds: Option<[f32; 3]>,
    },
    /// A 0x156 on a player began or ended ([`crate::effects`]): its size is `factor` times its
    /// normal size.
    PlayerResized {
        /// The player's entity.
        player: EntityId,
        /// What its held scales make.
        factor: f32,
    },
    /// A player's head scale 0x156 began or ended ([`crate::effects`]'s `scale`): the players who
    /// see it are sent its head's scale times `factor`.
    PlayerHeadResized {
        /// The player's entity.
        player: EntityId,
        /// What its held head scales make.
        factor: f32,
    },
    /// A bullet or an ability entity went, where it was:
    /// `WORLD_ENTITY_POSITION`.
    AbilityEntityGone {
        /// The bullet or the entity.
        entity: EntityId,
        /// Where it was.
        position: [f32; 3],
    },
    /// A player's craft began ([`crate::crafting`]), at the tick after its request.
    CraftStarted {
        /// The player entity.
        player: EntityId,
        /// The recipe's id, as the recipe collection spells it.
        recipe: String,
        /// How many items it makes.
        count: u32,
    },
    /// A player's craft made items at a tick, or ended ([`crate::crafting`]): the slots those items
    /// changed (ingredients taken, results given), and its progress.
    Crafted {
        /// The player entity.
        player: EntityId,
        /// The slots its items changed; empty when it ended having made none since.
        update: InventoryUpdate,
        progress: Box<crate::crafting::CraftProgress>,
        /// The results the host grants, when it made items ([`crate::CraftRequest::lacks`]).
        grants: Vec<libretrv_content::tables::RecipeItem>,
    },
    /// A player's crafting histories reset at the tick ([`crate::crafting`]): each anew, by its
    /// reset kind.
    CraftingReset {
        /// The player entity.
        player: EntityId,
        /// The histories, empty, with their next timepoints.
        histories: std::collections::BTreeMap<i64, crate::History>,
    },
    /// A trading post's pending players or running trades changed ([`crate::trade`]): to every
    /// player of its world, the post's 0x3C delta (and `PendingPlayerAdded` or
    /// `PendingPlayerRemoved` on the post for a pending player).
    TradePost {
        /// The post's entity.
        post: EntityId,
        /// What changed.
        change: crate::trade::PostChange,
    },
    /// A trade at a post ended ([`crate::trade`]): `TradeTerminated (key, reason)` on the post, to
    /// each side it is sent to, always while the post still exists. Its entry's removal follows as
    /// a [`WorldEvent::TradePost`].
    TradeEnded {
        /// The post's entity.
        post: EntityId,
        /// The trade's key in the post's map.
        key: i64,
        /// Why, the code the client shows.
        reason: crate::trade::Reason,
        /// Why a swap failed, for the telemetry; `None` for any other end.
        cause: Option<crate::trade::TradeRefusal>,
    },
    /// The post a player's Escrow names changed ([`crate::trade`]): the player's own 0xE2 s1.0,
    /// sent to that player only.
    EscrowPost {
        /// The player entity.
        player: EntityId,
        /// The post, `None` for none (0 on the wire).
        post: Option<EntityId>,
    },
    /// A delve's own wire item ([`crate::delves::events`]).
    Delve(crate::delves::events::DelveEvent),
    /// A cave explorer's wire item ([`crate::geode::explorer`]).
    Explorer(crate::geode::explorer::ExplorerEvent),
    /// A cave claim's update, for trvd's tome bars ([`crate::geode::gather`]).
    Gather(crate::geode::gather::GatherEvent),
    /// A cave hazard's wire item: a blastflower's trigger, a cloud's energy loss, a flower's health
    /// ([`crate::geode::flowers::HazardEvent`]).
    Hazard(crate::geode::flowers::HazardEvent),
    /// A suit loadout's update: a rebind's answer, a Space Expander's slot
    /// ([`crate::geode::loadout`]).
    Loadout(crate::geode::loadout::LoadoutEvent),
    /// A cave companion follower's wire item: its spawn, its updates, and its item's NPC id
    /// ([`crate::geode::companion`]).
    Companion(crate::geode::companion::CompanionEvent),
    /// A Thumper totem's wire item: a glow's 0x316 entry ([`crate::geode::reveal`]).
    Reveal(crate::geode::reveal::RevealEvent),
    /// A cave critter's own wire item: a hit of its chain that dealt a player nothing
    /// ([`crate::geode::behaviours`]).
    Critter(crate::geode::behaviours::CritterEvent),
    /// The Shadow Colosseum's invasion quest's own wire item: a warning or an explosion
    /// ([`crate::invasions`]).
    Invasion(crate::invasions::InvasionEvent),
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

    /// `event` for each of `to`, in their order.
    pub fn each(
        to: impl IntoIterator<Item = SessionId>,
        event: &WorldEvent,
    ) -> impl Iterator<Item = Self> {
        to.into_iter().map(|to| Self::new(to, event.clone()))
    }
}
