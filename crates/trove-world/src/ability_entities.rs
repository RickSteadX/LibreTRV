//! An instance's ability entities: its players' bullets and what the abilities spawn, icicles,
//! explosions and impact entities, flown, swept, hit and removed at the tick. Only the authority
//! spawns impact entities and lands hits (FACT), so [`AbilityEntities`] is troved's copy of what it
//! holds, one per instance, with ids from the registry's counter ([`crate::EntityIds`]). The
//! target finder of 0x1B0 is [`finder`].
//!
//! An entity is born from a prefab of [`trove_content::tables::Effects`], and its components say
//! what it does. A 0xAE projectile flies under its gravity, swept in 1/30 s steps up to a tick
//! ahead. A mask bit beside bit 0 lets it meet the bodies of hostile live entities (an upright
//! column; ours), and bit 0 the blocks. At the first contact it stops, hits every body it met in
//! that step, spawns its 0x146 impact, and is gone at the next tick; one that flies its life out
//! goes with no impact. A 0xB2 explosion hits once at the next tick, nearest first, at most f5, and
//! goes a tick later. A 0x142 removes its entity after f0 seconds. A 0x140 makes the entity an
//! effect holder that applies its lists to itself. Any other entity stands until it is removed.
//!
//! `Instance::fire` fires a shot's bullet: the shooter's first bullet prefab at the client's
//! direction × f0 × stat 27 for f1 seconds, from the client's origin unless that is too far from
//! the owner (`ORIGIN_REACH`; troved keeps no bones). `FIRE_SPACING` caps a player at one bullet
//! per 0.1 s of arrivals (ours). `Instance::run_spawns` spawns a 0x11A's prefabs at its holder,
//! the holder as parent; its flags f3, f9 and f12 hand on the caster, the team and the stats
//! (INFERRED; which is which is UNKNOWN). What an item casts is its player's (ours: troved keeps no
//! item entities). Spawn chains stop at `MAX_SPAWN_DEPTH`, an instance at `MAX_ENTITIES`.
//!
//! A hit is the entity's `DamageParameters` landed through the target's side ([`crate::combat`])
//! on the hostile live entities: a player chain's mobs, and its other players in a PvP world, or a
//! mob chain's players. The caster deals it, or the stats the entity inherited ([`InheritedStats`])
//! when the caster is neither a player nor a mob. Its f16 goes on the target with a projectile's
//! id + 1 as source (OBSERVED), even when it is of type −1 and lands nothing (`NEVER_APPLIED`). A
//! kill gives the caster's player a strike's experience. Not run: knockback, hits on blocks, f20
//! and hit invincibility.
//!
//! The entities' part of the tick comes after the mobs'. Each entity, in id order, is gone when it
//! stopped, ran out its time, or would never go and its caster has; else it flies or explodes. A
//! projectile is also swept at its birth, so its first hits go in its spawn's frame. A leave takes
//! the player's entities with it; a death leaves them flying.
//!
//! Research, "the note" below: docs/research/abilities-icemage.md, sections 2.1, 3.7, 3.8 and 4.1
//! to 4.3.
//!
//! No position, stat or health value goes to a log.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::{debug, trace};
use trove_content::tables::{
    DamageParameters, EffectDetail, EffectPrefab, INLINE_EFFECT_CLASSES, UseKind, prefab_key,
};

use crate::abilities::Fire;
use crate::combat::{
    CombatStats, HitForm, HitKind, MOB_HEIGHT, MeleeReach, PreferredType, TARGET_RADIUS,
};
use crate::content::WorldContent;
use crate::effects::{SERVER_ONLY, SpawnRequest, Via, team_of};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::{Dealer, HitPath, Instance, Player, preferred_type};
use crate::mobs::Mob;
use crate::motion::{Blocks, Terrain};
use crate::stats::STAT_COUNT;

pub mod finder;

/// A projectile's step, in seconds: 1/30 s (FACT `FUN_140787340`, `FUN_140786340`: steps of 1/30
/// s on both sides, the note's section 3.7).
pub(crate) const STEP_SECONDS: f32 = 1.0 / 30.0;

/// The least time between the arrivals of the shots of two of a player's bullets (ours: under the
/// fastest OBSERVED cadence, a shot every 0.223 s under Frozen Ward, the note's section 4.1). The
/// arrivals are measured, not the fires, so the shots one queue run releases at once fire as they
/// came; of two that the network bunches within it the second fires none, its predicted bullet
/// never confirmed: at that cadence it takes a jitter of more than 0.12 s between two shots (the
/// plan's rule, kept).
pub(crate) const FIRE_SPACING: Duration = Duration::from_millis(100);

/// The exe replaces a shot's origin farther than this from the server's bone point, in blocks:
/// √10 (FACT `FUN_14078e3e0`, on the authority only; the note's sections 1.1 and 4.1).
pub(crate) const ORIGIN_REACH: f32 = 3.162_278;

/// How far above its owner's feet troved stands in for the bone a shot leaves from, in blocks
/// (ours: troved keeps no bones; a hand's height).
pub(crate) const BONE_HEIGHT: f32 = 1.0;

/// How much farther than [`ORIGIN_REACH`] from the stand-in a shot's origin may lie before it is
/// replaced, in blocks (ours: the owner's position as troved holds it lags the client's by its
/// movement updates).
pub(crate) const ORIGIN_ALLOWANCE: f32 = 2.0;

/// `ShootProjectileSpeedMultiplier`, the stat a shot's speed is multiplied by (FACT
/// `FUN_14078e3e0`, the note's section 4.1).
pub(crate) const PROJECTILE_SPEED: usize = 27;

/// The collision mask's bit of the world's blocks (INFERRED: mask 1, which the spawn of Ice
/// Crash's icicle sets, hits blocks alone, the note's section 4.2 and open question 8).
pub(crate) const TERRAIN_MASK: i64 = 1;

/// The place class of a 0x11A that spawns at its holder (FACT, the install: the ice mage's two
/// explosion spawners, the note's section 2.1).
pub(crate) const BASIC_PLACE: &str = "Basic";

/// The damage type of a hit that is never applied: a bullet's or an explosion's lands no damage
/// and tells nothing (FACT `FUN_1408c0850` for a projectile's, the note's section 2.1; ours for
/// an explosion's, as a projectile's).
pub(crate) const NEVER_APPLIED: i64 = -1;

/// Most ability entities one instance holds (ours, against content that spawns without end).
pub(crate) const MAX_ENTITIES: usize = 512;

/// How deep one spawn's chain goes, an entity's birth spawning another's (ours: the ice mage's
/// goes two deep, the impact entity's explosion).
pub(crate) const MAX_SPAWN_DEPTH: u8 = 8;

/// How finely a step is searched for the world's blocks, in blocks (ours, as a mob's bullet).
pub(crate) const BLOCK_SAMPLE: f32 = 0.25;

/// The halvings that find where a step first meets a body or a block (ours: a step of a bullet at
/// 170 blocks/s is 5.7 blocks, which 24 halvings take below a millionth of a block).
pub(crate) const SEARCH_HALVINGS: u32 = 24;

/// An instance's bullets and ability entities (module docs), with when each player last fired.
#[derive(Clone, Debug, Default)]
pub struct AbilityEntities {
    pub(crate) entities: BTreeMap<EntityId, AbilityEntity>,
    /// When the Shot of each player's last bullet arrived (`FIRE_SPACING`).
    pub(crate) last_fired: BTreeMap<EntityId, Instant>,
}

impl AbilityEntities {
    /// Every entity, in id order.
    pub fn iter(&self) -> impl Iterator<Item = &AbilityEntity> {
        self.entities.values()
    }

    /// The entity of id `id`.
    #[must_use]
    pub fn get(&self, id: EntityId) -> Option<&AbilityEntity> {
        self.entities.get(&id)
    }

    /// How many it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }
}

/// One bullet or ability entity (module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct AbilityEntity {
    /// Its id, the registry's counter's.
    pub id: EntityId,
    /// Its prefab ([`prefab_key`]).
    pub prefab: String,
    /// The entity that cast it, 0x0C f0: a bullet's owner.
    pub caster: EntityId,
    /// The entity it came from, 0x0C f2: a 0x11A's holder.
    pub parent: Option<EntityId>,
    /// Its team.
    pub team: i64,
    /// Where it is as of the last tick, or where it stopped.
    pub position: [f32; 3],
    /// Its facing (0 faces +z, growing towards +x), when it has one.
    pub yaw: Option<f32>,
    /// Its birth, on the instance's clock.
    pub spawned: Instant,
    /// What it does at the tick.
    pub body: Body,
    /// When its timed removal (0x142) falls.
    pub remove_at: Option<Instant>,
    /// Where it stopped or spent itself: it is gone at the next tick.
    pub gone: Option<[f32; 3]>,
    /// A fired bullet's draw, field 7.
    pub draw: Option<u64>,
    /// The stats it took from its caster.
    pub inherited: Option<InheritedStats>,
    /// The players told of its birth.
    pub(crate) told: Vec<SessionId>,
    /// Whether it was made an effect holder (0x140).
    pub(crate) holds_effects: bool,
}

/// What an ability entity does at the tick (module docs).
#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    /// A projectile (0xAE).
    Flying(Flight),
    /// An explosion (0xB2); `spent` once it has hit.
    Blast {
        /// Whether it has hit.
        spent: bool,
    },
    /// Neither: it waits for its timed removal.
    Still,
}

/// A projectile's flight (module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct Flight {
    /// Where it was born.
    pub origin: [f32; 3],
    /// Its velocity at its birth, in blocks per second.
    pub velocity: [f32; 3],
    /// Its gravity, 0x2E f3, in blocks per second squared.
    pub gravity: f32,
    /// Its life in seconds.
    pub life: f32,
    /// Its collision mask.
    pub mask: i64,
    /// The radius of its hit sphere, its f18 shape's extent; `None` for no shape.
    pub reach: Option<f32>,
    /// How many of its steps are swept.
    pub(crate) steps: u32,
}

impl Flight {
    /// Where it is `t` seconds after its birth.
    #[must_use]
    pub fn at(&self, t: f32) -> [f32; 3] {
        [
            self.origin[0] + self.velocity[0] * t,
            self.origin[1] + self.velocity[1] * t + 0.5 * self.gravity * t * t,
            self.origin[2] + self.velocity[2] * t,
        ]
    }

    /// Whether it meets bodies: a shape, and a mask with bits beside the terrain's.
    fn hits_bodies(&self) -> bool {
        self.reach.is_some() && self.mask & !TERRAIN_MASK != 0
    }

    /// Whether it meets the world's blocks.
    fn hits_blocks(&self) -> bool {
        self.mask & TERRAIN_MASK != 0
    }

    /// Sweeps its steps not yet swept that begin before `ahead` seconds after its birth and before
    /// its life ends (module docs), against the bodies of `targets` and the blocks of `terrain`:
    /// where it stopped and what it hit, `None` while it flies on.
    fn sweep(&mut self, ahead: f32, targets: &[Target], terrain: &impl Terrain) -> Option<Stop> {
        let until = ahead.min(self.life);
        loop {
            #[allow(clippy::cast_precision_loss)]
            let begin = self.steps as f32 * STEP_SECONDS;
            if begin >= until {
                return None;
            }
            let end = (begin + STEP_SECONDS).min(self.life);
            self.steps += 1;
            let (a, b) = (self.at(begin), self.at(end));
            let block = if self.hits_blocks() {
                first_solid(a, b, terrain)
            } else {
                None
            };
            let limit = block.map_or(1.0, |(along, _)| along);
            let mut met: Vec<(f32, Target)> = match self.reach {
                Some(reach) if self.hits_bodies() => targets
                    .iter()
                    .filter_map(|target| {
                        first_touch(a, b, target.feet, reach + TARGET_RADIUS)
                            .filter(|along| *along <= limit)
                            .map(|along| (along, *target))
                    })
                    .collect(),
                _ => Vec::new(),
            };
            if !met.is_empty() {
                met.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.entity.cmp(&y.1.entity)));
                return Some(Stop {
                    point: lerp(a, b, met[0].0),
                    hits: met.into_iter().map(|(_, target)| target).collect(),
                });
            }
            if let Some((_, point)) = block {
                return Some(Stop {
                    point,
                    hits: Vec::new(),
                });
            }
        }
    }
}

/// Where a projectile stopped, and the bodies it hit there.
#[derive(Clone, Debug, PartialEq)]
struct Stop {
    point: [f32; 3],
    hits: Vec<Target>,
}

/// The stats an ability entity took from its caster at its birth (module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct InheritedStats {
    /// Every stat of the caster's then.
    pub values: Box<[f32; STAT_COUNT]>,
    /// The stats its spawner names (0x11A f17, 0x146 f7), in its order; empty for none named.
    pub listed: Vec<i64>,
}

/// An ability entity's birth as the players are told it
/// ([`crate::WorldEvent::AbilityEntitySpawned`]): a form-A spawn of its prefab without fields 6 and
/// 7, 0x2E {f0 its position, f6 its facing}, 0xAE {f1 its start} for what flies, 0x0C {f0 its
/// caster, f2 its parent}, 0x0E the stats it inherited, 0x102 f1 the effects it holds from its
/// birth, then an update of the scale (0x2E f4) and the collision mask (0xAE f6) its spawner set
/// (OBSERVED, the note's sections 3.7 and 4.2).
#[derive(Clone, Debug, PartialEq)]
pub struct AbilityEntityView {
    /// Its id.
    pub entity: EntityId,
    /// Its prefab, short form.
    pub prefab: String,
    /// Where it was born.
    pub position: [f32; 3],
    /// Its facing; `None` leaves it out.
    pub yaw: Option<f32>,
    /// Its caster, 0x0C f0.
    pub caster: EntityId,
    /// Its team.
    pub team: i64,
    /// The entity it came from, 0x0C f2; `None` leaves it out (OBSERVED: only the explosions
    /// carry it, section 3.7).
    pub parent: Option<EntityId>,
    /// Whether it flies (a projectile, 0xAE), whose start goes in 0xAE f1.
    pub flies: bool,
    /// Its birth on the instance's clock.
    pub start: Instant,
    /// The scale its spawner set, 0x2E f4.
    pub scale: Option<f32>,
    /// The collision mask its spawner set, 0xAE f6.
    pub mask: Option<i64>,
    /// The stats it inherited from its caster.
    pub stats: Option<InheritedStats>,
    /// The effects it holds from its birth (0x140), in id order.
    pub effects: Vec<BirthEffect>,
}

/// An effect an ability entity holds from its birth, as its spawn's 0x102 f1 carries it: what
/// [`crate::WorldEvent::EffectAdded`] carries of any other add.
#[derive(Clone, Debug, PartialEq)]
pub struct BirthEffect {
    /// The effect's id.
    pub effect: EntityId,
    /// Its prefab, short form.
    pub prefab: String,
    /// The wire id of its effect component.
    pub component: u64,
    /// Section 0 f1: its holder's id + 1 (OBSERVED, the lava converter's, section 3.6).
    pub source: Option<i64>,
    /// Its caster, 0x0C f0.
    pub caster: EntityId,
    /// Its caster's team, 0x0C f1.
    pub team: i64,
    /// The entity it came from, 0x0C f2: the holder (OBSERVED, 27 of 27).
    pub from: EntityId,
    /// Its start on the instance's clock, section 0 f5.
    pub start: Instant,
    /// Whether 0xD4 f1 carries `transient`.
    pub transient: bool,
    /// A damage over time's next tick, s1.f7.
    pub next_tick: Option<Instant>,
}

/// What a spawn of one ability entity sets (module docs): `Instance::spawn_entity`'s.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EntitySpawn {
    /// Its prefab.
    pub(crate) prefab: String,
    /// Where it is born.
    pub(crate) position: [f32; 3],
    /// Its facing.
    pub(crate) yaw: Option<f32>,
    /// Its caster.
    pub(crate) caster: EntityId,
    /// Its team; `None` takes its caster's.
    pub(crate) team: Option<i64>,
    /// The entity it came from.
    pub(crate) parent: Option<EntityId>,
    /// Its velocity at its birth, for what flies.
    pub(crate) velocity: [f32; 3],
    /// Its life in seconds, for what flies: a shooter's f1 over the prefab's 0xAE f2.
    pub(crate) life: Option<f32>,
    /// The scale its spawner sets.
    pub(crate) scale: Option<f32>,
    /// The collision mask its spawner sets, over the prefab's 0xAE f6.
    pub(crate) mask: Option<i64>,
    /// The stats its spawner names, when it inherits its caster's ([`InheritedStats`]).
    pub(crate) inherit: Option<Vec<i64>>,
    /// A fired bullet's draw: its birth is a [`crate::WorldEvent::BulletFired`].
    pub(crate) draw: Option<u64>,
}

impl EntitySpawn {
    /// A spawn of `prefab` at `position`, cast by `caster`, with nothing else set.
    pub(crate) fn new(prefab: &str, position: [f32; 3], caster: EntityId) -> Self {
        Self {
            prefab: prefab_key(prefab),
            position,
            yaw: None,
            caster,
            team: None,
            parent: None,
            velocity: [0.0; 3],
            life: None,
            scale: None,
            mask: None,
            inherit: None,
            draw: None,
        }
    }
}

/// The parts of an instance the ability entities read (`Instance::entity_view`).
pub(crate) struct View<'a> {
    pub(crate) entities: &'a AbilityEntities,
    pub(crate) players: &'a BTreeMap<SessionId, Player>,
    pub(crate) mobs: &'a [Mob],
    pub(crate) content: &'a WorldContent,
    pub(crate) pvp: bool,
    pub(crate) blocks: Blocks<'a>,
}

/// An entity a hit, an explosion or the finder may take (module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Target {
    /// Its id.
    pub(crate) entity: EntityId,
    /// Its feet.
    pub(crate) feet: [f32; 3],
    /// Whether it is hostile to the caster.
    pub(crate) hostile: bool,
    /// Whether it is on the caster's side.
    pub(crate) friendly: bool,
    /// Whether the caster can hurt it (module docs; [`finder::HURTABLE`]): in troved the targets
    /// hostile to the caster, a player caster's live mobs and PvP foes, a mob caster's players
    /// (ours: troved keeps no target its foe cannot hurt).
    pub(crate) hurtable: bool,
    /// What it is.
    pub(crate) who: Who,
}

/// What a target is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Who {
    /// A mob of the instance.
    Mob,
    /// The player of this session.
    Player(SessionId),
}

/// Which side a caster is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Players,
    Mobs,
}

impl View<'_> {
    /// The player or mob that cast `entity`'s chain: an ability entity's caster, followed back
    /// through the entities that cast entities; `entity` itself for any other (module docs).
    fn owner_of(&self, entity: EntityId) -> EntityId {
        let mut owner = entity;
        // At most one hop an entity, against a chain that loops.
        for _ in 0..=MAX_ENTITIES {
            match self.entities.get(owner) {
                Some(found) if found.caster != owner => owner = found.caster,
                _ => break,
            }
        }
        owner
    }

    /// Whether `entity` is a player, a mob (dead or not) or an ability entity of the instance.
    fn present(&self, entity: EntityId) -> bool {
        self.players.values().any(|player| player.entity == entity)
            || self.mobs.iter().any(|mob| mob.view.entity == entity)
            || self.entities.get(entity).is_some()
    }

    /// The side of `owner`, a player or a mob: the mobs' for a mob, else the players'.
    fn side(&self, owner: EntityId) -> Side {
        if self.mobs.iter().any(|mob| mob.view.entity == owner) {
            Side::Mobs
        } else {
            Side::Players
        }
    }

    /// Where `entity`, a player, a mob or an ability entity of the instance, is at `now`.
    pub(crate) fn position(&self, entity: EntityId, now: Instant) -> Option<[f32; 3]> {
        if let Some(player) = self.players.values().find(|player| player.entity == entity) {
            return Some(player.position.to_array());
        }
        if let Some(mob) = self.mobs.iter().find(|mob| mob.view.entity == entity) {
            return Some(mob.brain.position(now));
        }
        self.entities.get(entity).map(|found| found.position)
    }

    /// Which way `entity` faces, when it does.
    pub(crate) fn yaw(&self, entity: EntityId) -> Option<f32> {
        if let Some(player) = self.players.values().find(|player| player.entity == entity) {
            return Some(player.rotation.yaw);
        }
        if let Some(mob) = self.mobs.iter().find(|mob| mob.view.entity == entity) {
            return Some(mob.brain.yaw());
        }
        self.entities.get(entity).and_then(|found| found.yaw)
    }

    /// The stats `entity` hits with: a player's sheet, a mob's seed's (module docs).
    fn stats_of(&self, entity: EntityId) -> Option<CombatStats> {
        if let Some(player) = self.players.values().find(|player| player.entity == entity) {
            return Some(CombatStats::of(&player.stats));
        }
        self.mobs
            .iter()
            .find(|mob| mob.view.entity == entity)
            .map(|mob| mob.stats)
    }

    /// The live entities `caster` may take at `now` (module docs): the live mobs, in spawn order,
    /// then the players alive and done loading, in session order, never the caster or the one that
    /// cast its chain, each marked hostile to its side, on its side, and hurtable by it.
    pub(crate) fn targets(&self, caster: EntityId, now: Instant) -> Vec<Target> {
        let owner = self.owner_of(caster);
        let side = self.side(owner);
        let other = |entity: EntityId| entity != caster && entity != owner;
        let mobs = self
            .mobs
            .iter()
            .filter(|mob| mob.remove_at.is_none() && !mob.brain.dead())
            .filter(|mob| other(mob.view.entity))
            .map(|mob| Target {
                entity: mob.view.entity,
                feet: mob.brain.position(now),
                hostile: side == Side::Players,
                friendly: side == Side::Mobs,
                // A mob hurts no mob.
                hurtable: side == Side::Players,
                who: Who::Mob,
            });
        let players = self
            .players
            .iter()
            .filter(|(_, player)| player.in_play() && other(player.entity))
            .map(|(&session, player)| {
                let hostile = side == Side::Mobs || self.pvp;
                Target {
                    entity: player.entity,
                    feet: player.position.to_array(),
                    hostile,
                    friendly: !hostile,
                    hurtable: hostile,
                    who: Who::Player(session),
                }
            });
        mobs.chain(players).collect()
    }
}

impl Instance {
    /// The instance's bullets and ability entities ([`crate::ability_entities`]).
    #[must_use]
    pub fn ability_entities(&self) -> &AbilityEntities {
        self.entity_view().entities
    }

    /// Fires at `now` the bullet of `fire`, a player's shot that the interaction let through
    /// (module docs): its [`WorldEvent::BulletFired`] to every player present, then
    /// what its first sweep hits; nothing when it does not fire. The interactions' hand-off calls
    /// it for each shot ([`crate::abilities`]).
    pub(crate) fn fire(&mut self, fire: Fire, now: Instant) -> Vec<Outgoing> {
        let Some(shot) = self.aim_shot(&fire) else {
            return Vec::new();
        };
        self.entities_mut()
            .last_fired
            .insert(fire.owner, fire.arrived);
        self.spawn_at(
            EntitySpawn {
                draw: Some(fire.draw),
                ..shot
            },
            now,
            0,
        )
    }

    /// The spawn of the bullet of `fire`, `None` when it fires none (module docs).
    fn aim_shot(&self, fire: &Fire) -> Option<EntitySpawn> {
        let Fire {
            owner,
            path,
            origin,
            direction,
            arrived,
            ..
        } = fire;
        let (owner, origin, direction) = (*owner, *origin, *direction);
        let view = self.entity_view();
        let Some(player) = view.players.values().find(|player| player.entity == owner) else {
            debug!(owner = %owner, "a shot of no player here; no bullet");
            return None;
        };
        if player.death.is_some() {
            debug!(owner = %owner, "a dead player's shot; no bullet");
            return None;
        }
        if view
            .entities
            .last_fired
            .get(&owner)
            .is_some_and(|last| arrived.saturating_duration_since(*last) < FIRE_SPACING)
        {
            debug!(owner = %owner, "a shot within the rate cap of the last; no bullet");
            return None;
        }
        let Some(UseKind::Shooter(shooter)) = view
            .content
            .abilities
            .get(path.as_str())
            .map(|use_| &use_.kind)
        else {
            debug!(owner = %owner, "a shot of no shooter; no bullet");
            return None;
        };
        let Some(prefab) = shooter
            .bullets
            .first()
            .and_then(|bullet| view.content.effects.get(bullet))
            .filter(|prefab| prefab.projectile.is_some())
        else {
            debug!(owner = %owner, "a shooter's bullet the content does not hold; no bullet");
            return None;
        };
        let speed = shooter.speed * player.stats.value(PROJECTILE_SPEED);
        let Some(velocity) = unit(direction)
            .map(|way| way.map(|axis| axis * speed))
            .filter(|velocity| velocity.iter().all(|axis| axis.is_finite()))
        else {
            debug!(owner = %owner, "a shot of no direction; no bullet");
            return None;
        };
        let feet = player.position.to_array();
        let bone = [feet[0], feet[1] + BONE_HEIGHT, feet[2]];
        let near = origin.iter().all(|axis| axis.is_finite())
            && distance(origin, bone) <= ORIGIN_REACH + ORIGIN_ALLOWANCE;
        if !near {
            debug!(owner = %owner, "a shot's origin far from its owner; the owner's stands in");
        }
        Some(EntitySpawn {
            yaw: Some(yaw_of(velocity)),
            velocity,
            life: Some(shooter.life),
            ..EntitySpawn::new(&prefab.path, if near { origin } else { bone }, owner)
        })
    }

    /// Spawns the one ability entity `spawn` sets at `now` (module docs; step 9's summon): what the
    /// players are told of its birth, of what its birth applied and spawned, and of what its first
    /// sweep hits.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "a summon's icicle, docs/abilities-plan.md step 9")
    )]
    pub(crate) fn spawn_entity(&mut self, spawn: EntitySpawn, now: Instant) -> Vec<Outgoing> {
        self.spawn_at(spawn, now, 0)
    }

    /// Runs the spawns of 0x11A effects an apply or a landing asked for at `now` (module docs):
    /// what the players are told of each birth.
    pub(crate) fn run_spawns(&mut self, spawns: Vec<SpawnRequest>, now: Instant) -> Vec<Outgoing> {
        self.run_spawns_at(spawns, now, 0)
    }

    /// Applies the effect `prefab` to `holder` as [`crate::effects`]' apply does at `now`, then
    /// runs the spawns it asked for: what the players are told of both.
    pub(crate) fn apply_effect(
        &mut self,
        who: (EntityId, EntityId, Option<i64>),
        prefab: &str,
        via: Via,
        now: Instant,
    ) -> Vec<Outgoing> {
        self.apply_effect_at(who, prefab, via, now, 0)
    }

    /// Removes, each told gone, the bullets and ability entities `owner` cast: its leave
    /// (module docs).
    pub(crate) fn drop_ability_entities_of(&mut self, owner: EntityId) -> Vec<Outgoing> {
        let entities = self.entities_mut();
        entities.last_fired.remove(&owner);
        let theirs: Vec<(EntityId, [f32; 3])> = entities
            .iter()
            .filter(|entity| entity.caster == owner)
            .map(|entity| (entity.id, entity.gone.unwrap_or(entity.position)))
            .collect();
        let mut events = Vec::new();
        for (id, at) in theirs {
            events.extend(self.remove_entity(id, at));
        }
        events
    }

    /// The ability entities' part of the tick at `now` (module docs).
    pub(crate) fn tick_ability_entities(&mut self, now: Instant) -> Vec<Outgoing> {
        let ids: Vec<EntityId> = self.ability_entities().entities.keys().copied().collect();
        let mut events = Vec::new();
        for id in ids {
            events.extend(self.tick_entity(id, now));
        }
        events
    }

    /// One entity's part of the tick (module docs): nothing for one born at this tick, whose part
    /// starts at the next.
    fn tick_entity(&mut self, id: EntityId, now: Instant) -> Vec<Outgoing> {
        let Some(entity) = self
            .ability_entities()
            .get(id)
            .filter(|entity| now > entity.spawned)
        else {
            return Vec::new();
        };
        let (gone, due, at) = (
            entity.gone,
            entity.remove_at.is_some_and(|at| now > at),
            entity.position,
        );
        // One that would never go goes with its caster (module docs).
        let orphaned = matches!(entity.body, Body::Still)
            && entity.remove_at.is_none()
            && !self.entity_view().present(entity.caster);
        let (flies, blasts) = match entity.body {
            Body::Flying(_) => (true, false),
            Body::Blast { spent } => (false, !spent),
            Body::Still => (false, false),
        };
        if let Some(stopped) = gone {
            return self.remove_entity(id, stopped);
        }
        if due {
            return self.remove_entity(id, at);
        }
        if orphaned {
            debug!(entity = %id, "an ability entity that never goes lost its caster; removed");
            return self.remove_entity(id, at);
        }
        if flies {
            self.fly(id, now, 0)
        } else if blasts {
            self.blast(id, now)
        } else {
            Vec::new()
        }
    }

    /// A projectile's sweep at `now`, at its birth `depth` spawns deep or at the tick (0)
    /// (module docs).
    fn fly(&mut self, id: EntityId, now: Instant, depth: u8) -> Vec<Outgoing> {
        let view = self.entity_view();
        let Some(entity) = view.entities.get(id) else {
            return Vec::new();
        };
        let Body::Flying(flight) = &entity.body else {
            return Vec::new();
        };
        let elapsed = now.saturating_duration_since(entity.spawned).as_secs_f32();
        // The steps that begin before the next tick (module docs).
        let ahead = elapsed + crate::mobs::TICK.as_secs_f32();
        let targets: Vec<Target> = if flight.hits_bodies() {
            view.targets(entity.caster, now)
                .into_iter()
                .filter(|target| target.hostile)
                .collect()
        } else {
            Vec::new()
        };
        let mut flight = flight.clone();
        let stop = flight.sweep(ahead, &targets, &view.blocks);
        let (caster, prefab, yaw) = (entity.caster, entity.prefab.clone(), entity.yaw);
        let expired = stop.is_none() && elapsed > flight.life;
        let at = match &stop {
            Some(stop) => stop.point,
            None => flight.at(elapsed.min(flight.life)),
        };
        if let Some(entity) = self.entities_mut().entities.get_mut(&id) {
            entity.body = Body::Flying(flight);
            entity.position = at;
            if stop.is_some() {
                entity.gone = Some(at);
            }
        }
        if expired {
            trace!(entity = %id, "a projectile flew its life out");
            return self.remove_entity(id, at);
        }
        let Some(stop) = stop else {
            return Vec::new();
        };
        trace!(entity = %id, hits = stop.hits.len(), "a projectile stopped");
        let content = Arc::clone(self.content());
        let Some(found) = content.effects.get(&prefab) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        if let Some(projectile) = &found.projectile
            && !stop.hits.is_empty()
        {
            events.extend(self.hit_targets(
                (id, caster, spare_of(id)),
                &stop.hits,
                &projectile.hit,
                now,
                depth,
            ));
        }
        if let Some(impact) = &found.spawner {
            let spawn = EntitySpawn {
                yaw,
                inherit: (!impact.stats.is_empty()).then(|| impact.stats.clone()),
                ..EntitySpawn::new(&impact.prefab, stop.point, caster)
            };
            events.extend(self.spawn_at(spawn, now, depth + 1));
        }
        events
    }

    /// An explosion's part of the tick (module docs).
    fn blast(&mut self, id: EntityId, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let view = self.entity_view();
        let Some(entity) = view.entities.get(id) else {
            return Vec::new();
        };
        let Some(explosion) = content
            .effects
            .get(&entity.prefab)
            .and_then(|prefab| prefab.explosion.as_ref())
        else {
            return Vec::new();
        };
        let (caster, at, yaw) = (entity.caster, entity.position, entity.yaw.unwrap_or(0.0));
        let mut met: Vec<(f32, Target)> = match explosion.shape {
            Some(shape) => {
                let reach = MeleeReach {
                    shape,
                    on_bone: false,
                    sweep: None,
                };
                view.targets(caster, now)
                    .into_iter()
                    .filter(|target| {
                        target.hostile
                            && reach.reaches(at, Some(yaw), target.feet, TARGET_RADIUS, MOB_HEIGHT)
                    })
                    .map(|target| (distance(at, target.feet), target))
                    .collect()
            }
            None => Vec::new(),
        };
        met.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.entity.cmp(&y.1.entity)));
        // At most f5; all for one below 0 (ours).
        met.truncate(usize::try_from(explosion.max_targets).unwrap_or(usize::MAX));
        let targets: Vec<Target> = met.into_iter().map(|(_, target)| target).collect();
        if let Some(entity) = self.entities_mut().entities.get_mut(&id) {
            entity.body = Body::Blast { spent: true };
            entity.gone = Some(entity.position);
        }
        trace!(entity = %id, hits = targets.len(), "an explosion hit");
        self.hit_targets((id, caster, None), &targets, &explosion.hit, now, 0)
    }

    /// The hits of the entity `entity` of `caster`, born `depth` spawns deep (0 at the tick), on
    /// `targets` with `hit` at `now` (module docs), its effect's source `source`: each
    /// target's hit, its effect and that effect's spawns, then the kills' experience.
    fn hit_targets(
        &mut self,
        (entity, caster, source): (EntityId, EntityId, Option<i64>),
        targets: &[Target],
        hit: &DamageParameters,
        now: Instant,
        depth: u8,
    ) -> Vec<Outgoing> {
        let dealer = self.entity_dealer(entity, caster, now);
        // A type-4 hit of a classless caster lands nothing at all, nor its f16 (module docs).
        let Some(dealt) = dealer.resolves(&hit.hit) else {
            debug!(caster = %caster, "an ability entity's type-4 hit without a class; nothing lands");
            return Vec::new();
        };
        let mut events = Vec::new();
        let mut kills = 0u32;
        for target in targets {
            // A hit of damage type −1 is never applied; its f16 still goes on (module docs).
            if dealt.damage_type != NEVER_APPLIED {
                let Some((told, killed)) =
                    self.engine_hit(target.entity, &dealer, &hit.hit, HitForm::Direct, now)
                else {
                    continue;
                };
                events.extend(told);
                kills = kills.saturating_add(killed);
            }
            if !hit.on_hit.is_empty() {
                events.extend(self.apply_effect_at(
                    (target.entity, caster, source),
                    &hit.on_hit,
                    Via::Hit,
                    now,
                    depth + 1,
                ));
            }
        }
        if let Some(session) = dealer.session {
            events.extend(self.kill_experience(session, kills));
        }
        events
    }

    /// The dealer of the hits of the entity `entity` of `caster` at `now` (module docs):
    /// a player's or a mob's of the instance ([`Instance::dealer`]) as a shot's. For a caster that
    /// is neither, an ability entity or one gone: the stats `entity` inherited, else a mob's
    /// neutral ones (ours), where the caster or else `entity` stands, damage type 4 from the class
    /// of the player its chain leads back to (FACT `FUN_140931d80` asks the attacker and its
    /// owner; ours further back), and no player to tell of a hit that took nothing or to give a
    /// kill's experience.
    fn entity_dealer(&self, entity: EntityId, caster: EntityId, now: Instant) -> Dealer {
        if let Some(dealer) = self.dealer(caster, now) {
            return Dealer {
                kind: HitKind::Shot,
                ..dealer
            };
        }
        let view = self.entity_view();
        let inherited = view
            .entities
            .get(entity)
            .and_then(|found| found.inherited.as_ref())
            .map(|stats| CombatStats::from_values(*stats.values));
        let owner = view.owner_of(caster);
        let preferred = view
            .players
            .values()
            .find(|player| player.entity == owner)
            .map_or(PreferredType::Classless, |player| {
                preferred_type(view.content, player.class)
            });
        Dealer {
            entity: caster,
            session: None,
            stats: inherited.unwrap_or_else(crate::mobs::base_stats),
            at: view
                .position(caster, now)
                .or_else(|| view.position(entity, now)),
            kind: HitKind::Shot,
            preferred,
            path: HitPath::Engine,
        }
    }

    /// [`Instance::apply_effect`] `depth` spawns deep.
    fn apply_effect_at(
        &mut self,
        (holder, caster, source): (EntityId, EntityId, Option<i64>),
        prefab: &str,
        via: Via,
        now: Instant,
        depth: u8,
    ) -> Vec<Outgoing> {
        let application = crate::effects::apply(self, holder, caster, source, prefab, via, now);
        let mut events = application.events;
        events.extend(self.run_spawns_at(application.spawns, now, depth));
        events
    }

    /// Runs `spawns` at `now`, `depth` spawns deep (module docs).
    fn run_spawns_at(
        &mut self,
        spawns: Vec<SpawnRequest>,
        now: Instant,
        depth: u8,
    ) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for request in spawns {
            let content = Arc::clone(self.content());
            let Some(EffectDetail::Spawn(spawn)) = content
                .effects
                .get(&request.prefab)
                .and_then(|prefab| prefab.effect.as_ref())
                .map(|effect| &effect.detail)
            else {
                continue;
            };
            let view = self.entity_view();
            let Some(at) = view.position(request.holder, now) else {
                debug!(holder = %request.holder, "a spawn at a holder that is gone; nothing spawned");
                continue;
            };
            if spawn.place != BASIC_PLACE {
                debug!(place = %spawn.place, "a spawn place the engine does not know; at the holder");
            }
            let [owner, team, stats] = [spawn.flags[0], spawn.flags[1], spawn.flags[2]];
            let caster = if owner {
                request.caster
            } else {
                request.holder
            };
            let team = team_of(
                view.mobs,
                if team { request.caster } else { request.holder },
            );
            let yaw = view.yaw(request.holder);
            for prefab in &spawn.prefabs {
                let birth = EntitySpawn {
                    yaw,
                    team: Some(team),
                    parent: Some(request.holder),
                    inherit: stats.then(|| spawn.stats.clone()),
                    ..EntitySpawn::new(prefab, at, caster)
                };
                events.extend(self.spawn_at(birth, now, depth));
            }
        }
        events
    }

    /// Spawns `spawn` at `now`, `depth` spawns deep (module docs).
    fn spawn_at(&mut self, spawn: EntitySpawn, now: Instant, depth: u8) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let Some(prefab) = content.effects.get(&spawn.prefab) else {
            debug!(prefab = %spawn.prefab, "an ability entity the content does not hold; not spawned");
            return Vec::new();
        };
        if depth > MAX_SPAWN_DEPTH || self.ability_entities().len() >= MAX_ENTITIES {
            debug!(prefab = %spawn.prefab, depth, "too many ability entities; not spawned");
            return Vec::new();
        }
        // What may carry its id + 1 as a source, a projectile's hits and a holder's birth effects,
        // takes that id with its own, so that it names no entity (module docs).
        let id = if prefab.projectile.is_some() || prefab.at_spawn.is_some() {
            self.ids().next_with_spare()
        } else {
            self.ids().next()
        };
        let view = self.entity_view();
        let team = spawn
            .team
            .unwrap_or_else(|| team_of(view.mobs, spawn.caster));
        let inherited = spawn.inherit.as_ref().and_then(|listed| {
            let stats = view.stats_of(spawn.caster)?;
            Some(InheritedStats {
                values: Box::new(std::array::from_fn(|stat| stats.stat(stat))),
                listed: listed.clone(),
            })
        });
        let told: Vec<SessionId> = view.players.keys().copied().collect();
        let body = body_of(prefab, &spawn);
        let remove_at = prefab
            .lifetime
            .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
            .and_then(|lasts| now.checked_add(lasts));
        let life = match &body {
            Body::Flying(flight) => flight.life,
            Body::Blast { .. } | Body::Still => 0.0,
        };
        self.entities_mut().entities.insert(
            id,
            AbilityEntity {
                id,
                prefab: prefab.path.clone(),
                caster: spawn.caster,
                parent: spawn.parent,
                team,
                position: spawn.position,
                yaw: spawn.yaw,
                spawned: now,
                body: body.clone(),
                remove_at,
                gone: None,
                draw: spawn.draw,
                inherited: inherited.clone(),
                told: told.clone(),
                holds_effects: prefab.at_spawn.is_some(),
            },
        );
        let (later, spawns) = self.birth_effects(id, spawn.caster, prefab, now);
        let event = match spawn.draw {
            Some(draw) => WorldEvent::BulletFired {
                bullet: id,
                owner: spawn.caster,
                team,
                draw,
                prefab: prefab.path.clone(),
                origin: spawn.position,
                velocity: spawn.velocity,
                yaw: spawn.yaw.unwrap_or(0.0),
                life: Duration::try_from_secs_f32(life).unwrap_or_default(),
                start: now,
            },
            None => WorldEvent::AbilityEntitySpawned(AbilityEntityView {
                entity: id,
                prefab: prefab.path.clone(),
                position: spawn.position,
                yaw: spawn.yaw,
                caster: spawn.caster,
                team,
                parent: spawn.parent,
                flies: matches!(body, Body::Flying(_)),
                start: now,
                scale: spawn.scale,
                mask: spawn.mask,
                stats: inherited,
                effects: self.held_from_birth(id),
            }),
        };
        debug!(entity = %id, prefab = %prefab.path, "ability entity spawned");
        let mut events: Vec<Outgoing> = told
            .iter()
            .map(|&to| Outgoing::new(to, event.clone()))
            .collect();
        events.extend(later);
        events.extend(self.run_spawns_at(spawns, now, depth + 1));
        // A projectile's first sweep, at its birth (module docs).
        if matches!(body, Body::Flying(_)) {
            events.extend(self.fly(id, now, depth));
        }
        events
    }

    /// The effects at spawn (0x140) of the new entity `id` of `prefab`, cast by `caster` (module
    /// docs): what the players are told of them beside its spawn, and the spawns they ask for.
    fn birth_effects(
        &mut self,
        id: EntityId,
        caster: EntityId,
        prefab: &EffectPrefab,
        now: Instant,
    ) -> (Vec<Outgoing>, Vec<SpawnRequest>) {
        let Some(at_spawn) = &prefab.at_spawn else {
            return (Vec::new(), Vec::new());
        };
        self.add_effect_holder(id, prefab.tags.clone());
        // Its id + 1 (OBSERVED, the lava converter's, the note's section 3.6), drawn with its own.
        let source = spare_of(id);
        let inline = at_spawn.inline.iter().filter(|inline| {
            let runs = INLINE_EFFECT_CLASSES.contains(&inline.class.as_str());
            if !runs {
                debug!(class = %inline.class, "an inline effect class the engine does not run");
            }
            runs
        });
        let paths: Vec<&String> = inline
            .flat_map(|inline| inline.effects.iter())
            .chain(at_spawn.effects.iter())
            .collect();
        let mut events = Vec::new();
        let mut spawns = Vec::new();
        for path in paths {
            let application =
                crate::effects::apply(self, id, caster, source, path, Via::Applier, now);
            // Its own adds go in its spawn.
            events.extend(application.events.into_iter().filter(|out| {
                !matches!(
                    out.event,
                    WorldEvent::EffectAdded { holder, .. } | WorldEvent::EffectRefreshed { holder, .. }
                        if holder == id
                )
            }));
            spawns.extend(application.spawns);
        }
        (events, spawns)
    }

    /// The effects the entity `id` holds, as its spawn carries them (module docs).
    fn held_from_birth(&self, id: EntityId) -> Vec<BirthEffect> {
        let mobs = self.entity_view().mobs;
        self.effects()
            .on(id)
            .filter(|effect| !SERVER_ONLY.contains(&effect.component))
            .map(|effect| BirthEffect {
                effect: effect.id,
                prefab: effect.prefab.clone(),
                component: effect.component,
                source: effect.source,
                caster: effect.caster,
                team: team_of(mobs, effect.caster),
                from: id,
                start: effect.start,
                transient: effect.transient,
                next_tick: effect.state.next_tick,
            })
            .collect()
    }

    /// Takes the entity `id` away, last at `position`: its effects go silently, and the players
    /// told of its birth who are still present are told ([`crate::events`]).
    fn remove_entity(&mut self, id: EntityId, position: [f32; 3]) -> Vec<Outgoing> {
        let Some(entity) = self.entities_mut().entities.remove(&id) else {
            return Vec::new();
        };
        if entity.holds_effects {
            self.remove_effect_holder(id);
        }
        trace!(entity = %id, "ability entity gone");
        let event = WorldEvent::AbilityEntityGone {
            entity: id,
            position,
        };
        entity
            .told
            .iter()
            .copied()
            .filter(|&session| self.player_state(session).is_some())
            .map(|to| Outgoing::new(to, event.clone()))
            .collect()
    }
}

/// What an entity of `prefab` born as `spawn` does (module docs).
fn body_of(prefab: &EffectPrefab, spawn: &EntitySpawn) -> Body {
    if let Some(projectile) = &prefab.projectile {
        let life = spawn.life.unwrap_or(projectile.life);
        return Body::Flying(Flight {
            origin: spawn.position,
            velocity: spawn.velocity,
            // No transform, no fall (ours).
            gravity: prefab.gravity.filter(|g| g.is_finite()).unwrap_or(0.0),
            life: if life.is_finite() { life.max(0.0) } else { 0.0 },
            mask: spawn.mask.unwrap_or(projectile.mask),
            reach: projectile.shape.map(|shape| shape.extent()),
            steps: 0,
        });
    }
    if prefab.explosion.is_some() {
        Body::Blast { spent: false }
    } else {
        Body::Still
    }
}

/// The id after `id`, drawn with it and given to nothing (`EntityIds::next_with_spare`): the
/// source of a projectile's hits' effects and of an entity's birth effects (module docs).
fn spare_of(id: EntityId) -> Option<i64> {
    i64::try_from(id.0.saturating_add(1)).ok()
}

/// The point `along` (0 to 1) of the way from `a` to `b`.
fn lerp(a: [f32; 3], b: [f32; 3], along: f32) -> [f32; 3] {
    [0, 1, 2].map(|axis| a[axis] + (b[axis] - a[axis]) * along)
}

/// The distance between `a` and `b`.
pub(crate) fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// `way` made one block long; `None` for one of no length or not finite.
fn unit(way: [f32; 3]) -> Option<[f32; 3]> {
    let length = distance([0.0; 3], way);
    (length.is_finite() && length > f32::EPSILON).then(|| way.map(|axis| axis / length))
}

/// The yaw of `velocity` (0 faces +z, growing towards +x), as [`crate::mobs::yaw_to`]'s.
fn yaw_of(velocity: [f32; 3]) -> f32 {
    velocity[0].atan2(velocity[2])
}

/// How far `point` lies from the body standing on `feet`, an upright column
/// [`crate::combat::MOB_HEIGHT`] tall (its width is the caller's).
fn from_body(point: [f32; 3], feet: [f32; 3]) -> f32 {
    let flat = (point[0] - feet[0]).hypot(point[2] - feet[2]);
    let top = feet[1] + MOB_HEIGHT;
    let up = if point[1] < feet[1] {
        feet[1] - point[1]
    } else if point[1] > top {
        point[1] - top
    } else {
        0.0
    };
    flat.hypot(up)
}

/// Where along the way from `a` to `b` (0 to 1) a point first comes within `reach` of the body on
/// `feet`; `None` when it never does. The distance along a straight way is convex, so its least
/// is found by thirds and the first touch before it by halves (ours, [`SEARCH_HALVINGS`]).
fn first_touch(a: [f32; 3], b: [f32; 3], feet: [f32; 3], reach: f32) -> Option<f32> {
    let gap = |along: f32| from_body(lerp(a, b, along), feet);
    if gap(0.0) <= reach {
        return Some(0.0);
    }
    let (mut low, mut high) = (0.0f32, 1.0f32);
    for _ in 0..2 * SEARCH_HALVINGS {
        let (one, two) = (low + (high - low) / 3.0, high - (high - low) / 3.0);
        if gap(one) <= gap(two) {
            high = two;
        } else {
            low = one;
        }
    }
    let nearest = (low + high) / 2.0;
    if gap(nearest) > reach {
        return None;
    }
    let (mut free, mut touching) = (0.0f32, nearest);
    for _ in 0..SEARCH_HALVINGS {
        let middle = (free + touching) / 2.0;
        if gap(middle) <= reach {
            touching = middle;
        } else {
            free = middle;
        }
    }
    Some(touching)
}

/// Where along the way from `a` to `b` (0 to 1) it first enters a block of `terrain`, and the
/// last point before it: searched every [`BLOCK_SAMPLE`] and then by halves; `None` when it meets
/// none. A way that starts in a block stops where it starts. The mobs' bullets keep their own
/// search (`instance.rs`'s `first_block`), which gives the point alone and whose stops, and so
/// their events, stay as they are; a step here needs the share along too, which its bodies are
/// cut at.
fn first_solid(a: [f32; 3], b: [f32; 3], terrain: &impl Terrain) -> Option<(f32, [f32; 3])> {
    #[allow(clippy::cast_possible_truncation)]
    let solid = |along: f32| terrain.solid(lerp(a, b, along).map(|axis| axis.floor() as i32));
    if solid(0.0) {
        return Some((0.0, a));
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let samples = (distance(a, b) / BLOCK_SAMPLE).ceil().clamp(1.0, 4096.0) as u32;
    let mut free = 0.0f32;
    for sample in 1..=samples {
        #[allow(clippy::cast_precision_loss)]
        let along = sample as f32 / samples as f32;
        if solid(along) {
            let mut inside = along;
            for _ in 0..SEARCH_HALVINGS {
                let middle = (free + inside) / 2.0;
                if solid(middle) {
                    inside = middle;
                } else {
                    free = middle;
                }
            }
            return Some((free, lerp(a, b, free)));
        }
        free = along;
    }
    None
}

#[cfg(test)]
mod tests;
