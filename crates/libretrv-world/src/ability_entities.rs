//! Ability entities in an instance: bullets and what abilities spawn (icicles, explosions, impact
//! entities), moved, swept, hit and removed at the tick.

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::TAU;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    AtSpawn, BlockAttack, BoneLaunch, DamageInfo, DamageParameters, EffectDetail, Explosion, Fan,
    INLINE_EFFECT_CLASSES, LURE_CHECK_COMPONENT, MeleeShape, Multishot, NPC_RANKED, NPC_ZONE,
    PULSE_COMPONENT, Prefab, Prefabs, Projectile, RANKED_INLINE_CLASS, RandomVelocity, Ring,
    Scatter, SpawnPrefabs, ThrowTarget, UseKind, prefab_key,
};
use tracing::{debug, trace};

use crate::abilities::Fire;
use crate::columns::COLUMN_HEIGHT;
use crate::combat::{HitForm, HitKind, MOB_HEIGHT, MeleeReach, TARGET_RADIUS, rotate};
use crate::conveyance_forms::MARKER_RISE;
use crate::effects::{EffectMap, NO_CASTER, Outcome, SpawnRequest, Via, shows};
use crate::entities::{Birth, Chain, Entities};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::{Dealer, Hit, HitPath, Landing, Player, Rolls, Sim, Vitals};
use crate::lootbox::Pinata;
use crate::mobs::sheet::MOVEMENT_SPEED;
use crate::mobs::{CREATURE_KIND, MobAttack, MobRole, MobSeed, MobView};
use crate::motion::{Blocks, Terrain, body_box, overlaps};
use crate::stats::{MAX_HEALTH, STAT_COUNT, client_base_stats};
use crate::traps::lob;

pub(crate) use beam::Fall;
use contact::{Flown, Walk};
pub use minion::MinionView;
pub(crate) use minion::{DEATH_LINGER, Minion, NO_LOOT};
use sweep::{Body, Core};
pub(crate) use turret::{ACTION_TIME_MOD, NO_AGGRO, RETRY_SHARE};
pub(crate) use uses::Uses;
pub(crate) use walker::{HOLD_SHARE, SEARCH_MARGIN};

mod beam;
pub(crate) mod cells;
mod contact;
mod dash;
pub mod finder;
mod grapple;
mod minion;
mod summon;
pub mod sweep;
mod turret;
mod uses;
mod walker;

/// The tag of a boss's clone, which a spawn's mob is born [`MobRole::Clone`] by (the
/// clones' `clone noaffix nokillcredit noloot`).
const CLONE_TAG: &str = "clone";

/// 0x0C f1's default, a team that belongs to no one (the component's default), which a spawn of a
/// prefab without one keeps.
const NO_TEAM: i64 = 0;

/// A bone's turn where its holder poses none: no turn, as the exe's for a bone the skeleton lacks.
pub(crate) const UNTURNED: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// The range of the share of the way from straight up to the line at which a `ThrowTarget` throws
/// at a target out of its reach (`FUN_14086cc20` -> `FUN_140905dc0(0.3, 0.7)`).
const OUT_OF_REACH: [f32; 2] = [0.3, 0.7];

/// A projectile's step, in seconds: 1/30 s (`FUN_140787340`, `FUN_140786340`: steps of 1/30
/// s on both sides).
pub(crate) const STEP_SECONDS: f32 = 1.0 / 30.0;

/// The span within which a player's shots fire at most [`SHOTS_PER_SPACING`], measured between
/// their Shots' arrivals (a pass of the shot loop fires up to three at once, the bow's bomb
/// triple).
pub(crate) const FIRE_SPACING: Duration = Duration::from_millis(100);

/// The most shots a player fires within [`FIRE_SPACING`]: the shot events of one pass of the shot
/// loop, 5, 6 and 7 (`FUN_14078df20`), each a fan's or a multishot's whole volley.
pub(crate) const SHOTS_PER_SPACING: usize = 3;

/// The collision mask a shot or a launcher gives its bullet over its prefab's
/// (`FUN_14078e3e0`, `FUN_140659d10`).
pub(crate) const SHOT_MASK: i64 = 0x40F;

/// The distance, in blocks, beyond which the exe replaces a shot's origin with the server's bone
/// point: sqrt(10) (`FUN_14078e3e0`, on the authority only). For a
/// breath, the exe uses its owner's position instead (`FUN_140658390`).
pub(crate) const ORIGIN_REACH: f32 = 3.162_278;

/// The exe replaces a launcher's origin farther than this from its f8 bone, in blocks: a distance
/// squared above 64 (`FUN_140659d10`, on the authority); trvd allows
/// [`ORIGIN_ALLOWANCE`] more.
pub(crate) const LAUNCH_REACH: f32 = 8.0;

/// How far above its owner's feet trvd places the stand-in for the bone that a shooter's or a
/// launcher's shot leaves from, in blocks (a hand's height). The shot's origin must lie near it
/// ([`ORIGIN_REACH`], [`LAUNCH_REACH`]).
pub(crate) const BONE_HEIGHT: f32 = 1.0;

/// How much farther than [`ORIGIN_REACH`] or [`LAUNCH_REACH`] from the stand-in a shot's origin may
/// lie before it is replaced, in blocks (the owner's position as trvd holds it lags the client's by
/// its movement updates).
pub(crate) const ORIGIN_ALLOWANCE: f32 = 2.0;

/// `ShootProjectileSpeedMultiplier`, the stat a shot's speed is multiplied by
/// (`FUN_14078e3e0`).
pub(crate) const PROJECTILE_SPEED: usize = 27;

/// How far a throw lifts its aim along the up of the aim's own frame: atan 0.4, 21.8 degrees
/// (`FUN_1407aa350`, the float at `0x14135c22c`).
pub(crate) const THROW_LIFT: f32 = 0.4;

/// Below this horizontal speed, in blocks per second, a thrower stands and throws from its class's
/// release pose; otherwise it throws from the rest pose (the poses at 0 and about 4).
pub(crate) const THROW_STILL_SPEED: f32 = 0.5;

/// The longest a throw carries its thrower's feet from its last move, forward or back (the
/// moves come every 0.205 s, median, seen).
pub(crate) const THROW_CARRY: Duration = Duration::from_millis(250);

/// The collision mask's bit of the world's blocks (`FUN_1408bd140`, `FUN_14090e690`: a
/// projectile walks the blocks with bit 0 and meets bodies with its other bits; mask 1, which the
/// spawn of Ice Crash's icicle sets, meets blocks alone).
pub(crate) const TERRAIN_MASK: i64 = 1;

/// The place class of a 0x11A that spawns at its holder (the install: the ice mage's two
/// explosion spawners).
pub(crate) const BASIC_PLACE: &str = libretrv_content::tables::BASIC;

/// The entity kind of an item or an effect prefab, which a 0x11A list may name but which is no
/// entity to spawn. `FUN_140794040` queues it as any path; with no holder, probably nothing
/// comes of it.
const EFFECT_KIND: u8 = 0x36;

/// The damage type of a hit that is never applied: a bullet's or an explosion's hit lands no damage
/// and sends nothing (`FUN_1408c0850` for a projectile's; we treat an
/// explosion's the same as a projectile's).
pub(crate) const NEVER_APPLIED: i64 = -1;

/// Most cast entities (the owner store) one instance holds, its mobs, players, props and allies
/// not among them. It holds as many again for its traps', against content that spawns without
/// end. They are apart, so that a busy dungeon's traps never take the casters' room.
pub(crate) const MAX_ENTITIES: usize = 512;

/// How deep one spawn chain goes, with an entity's birth spawning another (the ice mage's chain
/// goes two deep: the impact entity's explosion).
pub(crate) const MAX_SPAWN_DEPTH: u8 = 8;

/// The product of the sides of a shape's box +/-1 from which an explosion's block pass walks nothing
/// (`FUN_140928ec0`, `FUN_140928a60`).
pub(crate) const MAX_BLAST_CELLS: i64 = 68_922;

/// The halvings that find where a step first meets a body (a step of a bullet at
/// 170 blocks/s is 5.7 blocks, which 24 halvings take below a millionth of a block).
pub(crate) const SEARCH_HALVINGS: u32 = 24;

/// How many seconds past its spawn's f11 a zone spawn's mob stays unhurt: 0.1. The spawn's 0x102
/// entry goes 0.56 to 0.61 s after the birth, and no minion takes damage before 0.644 s.
const UNHURT_HOLD: f64 = 0.1;

/// The world yaws a Titan's zone spawn's mob may face at its birth, in 0x2E f6 and 0x56 f26.
/// They're 0 degrees, 90 degrees and 180 degrees, never 270 degrees. The Pinata God's are placed at
/// the posed bone.
const SUMMON_TURNS: [f32; 3] = [0.0, std::f32::consts::FRAC_PI_2, -std::f32::consts::PI];

/// A projectile's flight (its steps are [`sweep`]'s).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Flight {
    /// Where it was born.
    pub origin: [f32; 3],
    /// Its velocity at its birth, in blocks per second.
    pub velocity: [f32; 3],
    /// Its gravity in blocks per second squared: its spawn's value (a throw's f2), overriding its
    /// prefab's 0x2E f3.
    pub gravity: f32,
    /// Its life in seconds.
    pub life: f32,
    /// Its collision mask, 0xAE f6.
    pub mask: i64,
    /// Its collision group, 0xAE f10.
    pub group: i64,
    /// What it passes through, 0xAE f7: a shot's is its shooter's.
    pub pierce: i64,
    /// The area hit about a contact with a body, 0xAE f18; `None` for none.
    pub area: Option<MeleeShape>,
    /// The radius of the sphere it sweeps bodies with, 0xAE f23 when f22 is set (any other shape
    /// as a sphere of its extent), else 0 ([`libretrv_content::tables::Projectile::body`]).
    pub radius: f32,
    /// Whether liquids stop it too, 0xAE f21.
    pub liquids: bool,
    /// What its hits do.
    pub hit: ShotHit,
    /// A mob bullet's hit: its mob's swing, overriding the prefab's 0xAE f3. `None` for any other
    /// entity.
    pub(crate) swing: Option<DamageInfo>,
    /// What it hit and the blocks it passed.
    pub(crate) touched: Touched,
    /// How many of its steps are swept.
    pub(crate) steps: u32,
    /// How many seconds after its birth [`Flight::origin`] and [`Flight::velocity`] hold: its
    /// last turn's, else 0.
    pub(crate) since: f32,
    /// A 0x22A's turn; `None` for a 0xAE.
    pub(crate) returner: Option<Turning>,
    /// The turns swept ahead of the clock and not yet sent ([`HeldTurn`]).
    pub(crate) held_turns: Vec<HeldTurn>,
}

/// A 0x22A turn that the sweep found ahead of its time (`contact`). Its viewers' update waits for
/// it, since the client reads f7 before its turn test (`FUN_1407851a0`), so an early update could
/// take the client's boomerang through what it was about to turn at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HeldTurn {
    /// How many seconds after its birth it comes.
    pub(crate) at: f32,
    /// What it passes through from then on, f7.
    pub(crate) pierce: i64,
    /// Its hit up to then.
    pub(crate) from: DamageInfo,
    /// Its hit from then on.
    pub(crate) to: DamageInfo,
}

/// A 0x22A's turn as its flight holds it ([`libretrv_content::tables::Returner`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Turning {
    /// Where it started, s1.f2.
    pub(crate) start: [f32; 3],
    /// How far from there it turns.
    pub(crate) distance: f32,
    /// What it turns on, f11.
    pub(crate) on: i64,
    /// The turns it makes, f12.
    pub(crate) turns: i64,
    pub(crate) made: i64,
    /// How it turns, f13.
    pub(crate) mode: i64,
    /// Its speed's factor at a turn, f26.
    pub(crate) speed_factor: f32,
}

impl Flight {
    /// The flight of `spawn` of `prefab`, whose 0xAE is `projectile`: the spawn's own values over
    /// the prefab's, its life clamped to 0 and up.
    pub(crate) fn new(prefab: &Prefab, projectile: &Projectile, spawn: &EntitySpawn) -> Self {
        let life = spawn.life.unwrap_or(projectile.life);
        Self {
            origin: spawn.position,
            velocity: spawn.velocity,
            // No transform, no fall.
            gravity: spawn
                .gravity
                .or(prefab.gravity)
                .filter(|g| g.is_finite())
                .unwrap_or(0.0),
            life: if life.is_finite() { life.max(0.0) } else { 0.0 },
            mask: spawn.mask.unwrap_or(projectile.mask),
            group: projectile.group,
            pierce: spawn.pierce.unwrap_or(projectile.pierce),
            area: projectile.shape,
            radius: projectile.body.map_or(0.0, |body| body.extent()),
            // A pole's projectile meets liquids by its spawn's group 0x1040 (`crate::fishing`).
            liquids: projectile.meets_liquids
                || matches!(
                    spawn.fishing,
                    Some(crate::fishing::FishingSpawn::Projectile { .. })
                ),
            hit: spawn.hit,
            swing: spawn.swing,
            touched: Touched::default(),
            steps: 0,
            since: 0.0,
            returner: projectile.returner.as_ref().map(|returner| Turning {
                start: spawn.position,
                distance: returner.distance,
                on: spawn.turns_on.unwrap_or(returner.turns_on),
                turns: returner.turns,
                made: 0,
                mode: returner.mode,
                speed_factor: returner.speed_factor,
            }),
            held_turns: Vec::new(),
        }
    }

    /// Whether it meets bodies: a mask with bits beside the terrain's.
    fn hits_bodies(&self) -> bool {
        self.mask & !TERRAIN_MASK != 0
    }
}

/// An explosion, 0xB2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Blast {
    /// Whether it has hit.
    pub(crate) spent: bool,
}

/// Returns when an entity of `prefab` born at `born` goes away: at its 0x142 f0, or for a portal (a
/// bottle world's, `crate::town_portal`) after the seconds its 0x134 lasts. `None` for one that
/// never goes, or for a life that is not finite and at least 0.
pub(crate) fn life_end(prefab: &Prefab, born: Instant) -> Option<Instant> {
    let portal = prefab.portal.as_ref().and_then(|portal| portal.seconds);
    prefab
        .lifetime
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
        .or(portal)
        .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
        .and_then(|lasts| born.checked_add(lasts))
}

/// Returns when an entity of `prefab` born at `born`, with no end of its own and cast in a mob's
/// chain, goes away. That is at the end of the last finite effect, from `prefabs`, that its 0x140
/// puts on it at its birth.
pub(crate) fn held_end(prefab: &Prefab, prefabs: &Prefabs, born: Instant) -> Option<Instant> {
    let lasts = |held: &Prefab| {
        let base = &held.effect.as_ref()?.base;
        let seconds = f64::from(base.duration) * f64::from(base.factor);
        Duration::try_from_secs_f64(seconds)
            .ok()
            .filter(|lasts| !lasts.is_zero())
    };
    let born_with = prefab
        .at_spawn
        .iter()
        .flat_map(|at| spawn_effects(at, false));
    born_with
        .filter_map(|path| prefabs.get(path))
        .flat_map(|held| (held.inline_list()).unwrap_or(std::slice::from_ref(&held.path)))
        .filter_map(|path| prefabs.get(path))
        .filter_map(lasts)
        .max()
        .and_then(|lasts| born.checked_add(lasts))
}

/// What a projectile met: each body it hit, once (`FUN_140784ac0`, `FUN_140784a00`), and each
/// block it passed (`FUN_140785650`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Touched {
    pub(crate) bodies: BTreeSet<EntityId>,
    pub(crate) blocks: BTreeSet<BlockPos>,
}

/// What a shot's hits do, as trvd marks its begin
/// ([`crate::abilities::AbilityInput::Begin`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShotHit {
    /// Everything its prefab says: the damage, its f16 and that effect's spawns, and its impact.
    #[default]
    Full,
    /// Its damage and its block wear alone, no f16, f20 or fuel (`contact::landed`, `Sim::fire`),
    /// no impact (`Sim::fly`) and no birth effects (`Sim::spawn_at`): every class's basic shot
    /// until its class is built, and a mob's bullet (`Sim::mob_shot`).
    DamageOnly,
}

/// The stats an ability entity took from its caster at its birth: its spawner's list. They're sent
/// in place when its prefab holds a 0x0E. Otherwise they're sent whole as [`Self::sheet`] (the
/// impact entity's 3, and the icicles' and explosions' 47).
#[derive(Clone, Debug, PartialEq)]
pub struct InheritedStats {
    /// Every stat of the caster's then, which deals its hits once the caster is gone.
    pub values: Box<[f32; STAT_COUNT]>,
    /// The stats it took: its spawner's (0x11A f17, 0x146 f7), in its order.
    pub listed: Vec<i64>,
    /// Whether its prefab holds no 0x0E, so that its 47 stats are sent whole.
    pub whole: bool,
}

impl InheritedStats {
    /// Returns its 47 stats to send whole: the client's base array with the listed stats taken from
    /// the caster. The official icicles and explosions differ from the base array only at ids 1, 7
    /// and 22. The ice mage's impact prefab holds that array.
    #[must_use]
    pub fn sheet(&self) -> [f32; STAT_COUNT] {
        let base = client_base_stats();
        std::array::from_fn(|stat| {
            if i64::try_from(stat).is_ok_and(|id| self.listed.contains(&id)) {
                self.values[stat]
            } else {
                base[stat]
            }
        })
    }
}

/// What a 0x22A's spawn says beside a bullet's, in its place of 0xAE: f7 when set, f11,
/// s1.f2.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReturnerSpawn {
    /// What it passes through, f7.
    pub pierce: i64,
    /// What it turns on, f11.
    pub turns_on: i64,
    /// Where it started, s1.f2.
    pub start: [f32; 3],
}

impl ReturnerSpawn {
    fn of(flight: &Flight) -> Option<Self> {
        let turning = flight.returner.as_ref()?;
        Some(Self {
            pierce: flight.pierce,
            turns_on: turning.on,
            start: turning.start,
        })
    }
}

/// An ability entity's birth as the players are sent it
/// ([`crate::WorldEvent::AbilityEntitySpawned`]). It is a form-A spawn of its prefab without fields
/// 6 and 7. It carries 0x2E {f0 its position, f6 its facing}, and 0xAE {f1 its start} for what
/// flies. It also carries 0x0C {f0 its caster, f2 its parent} and 0x0E the stats it inherited. Last
/// is 0x102, the effects it holds from its birth, each in its map.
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
    /// Its spawner's turn after the facing, 0x146 f8 ([`spawn_rotation`]).
    pub turn: [f32; 3],
    /// A rotation set whole after its birth, in place of its facing and turn: a 0xAE f15 or f24
    /// impact's (the module docs).
    pub whole: Option<[f32; 4]>,
    /// Its caster, 0x0C f0.
    pub caster: EntityId,
    pub team: i64,
    /// The entity it came from, 0x0C f2; `None` leaves it out. That's the
    /// explosions, and a spawner's entities and their impacts, such as tears and
    /// blasts.
    pub parent: Option<EntityId>,
    /// Whether it flies (a projectile, 0xAE), whose start goes in 0xAE f1.
    pub flies: bool,
    /// Its velocity at its birth, 0x2E f1, for what a spawn threw; `None` leaves it out
    /// (Mini Bloom's seed, S1; 14 cyclones).
    pub velocity: Option<[f32; 3]>,
    /// Its birth on the instance's clock.
    pub start: Instant,
    /// The scale its spawner set, 0x2E f4.
    pub scale: Option<f32>,
    /// The collision mask its spawner set, 0xAE f6.
    pub mask: Option<i64>,
    /// The life its spawner set, 0xAE f2; `None` keeps the prefab's.
    pub life: Option<f32>,
    /// Whether a trap cell spawned it, which sets its life and mask before its birth, so they go
    /// in the spawn (exe 103-457 `FUN_14055cf30`, `FUN_140555740`, `FUN_140558cd0`).
    pub trap: bool,
    /// The gravity a trap cell set, overriding its prefab's 0x2E f3: an aimed trap's entry's.
    /// It's `FUN_1401ebd30`'s +0x24, set by `FUN_1408fbaa0` before its birth, like its life and
    /// mask. That it goes in the spawn is a guess, and a flat shot's 0 is unconfirmed.
    pub gravity: Option<f32>,
    /// The stats it inherited from its caster.
    pub stats: Option<InheritedStats>,
    /// A fuse's health at its birth, 0x02 f22: its MaxHealth.
    pub health: Option<f64>,
    /// The effects it holds from its birth (0x140), in id order.
    pub effects: Vec<BirthEffect>,
    /// A fishing pole projectile's gravity or a bobber's bite fields, which its spawn carries
    /// ([`crate::fishing::FishingSpawn`]). `None` for any other entity.
    pub fishing: Option<crate::fishing::FishingSpawn>,
}

impl AbilityEntityView {
    /// Its rotation, 0x2E f6: the one set whole, else its facing then its spawner's turn
    /// ([`spawn_rotation`]).
    #[must_use]
    pub fn rotation(&self) -> Option<[f32; 4]> {
        self.whole.or_else(|| spawn_rotation(self.yaw, self.turn))
    }
}

/// An effect an ability entity holds from its birth, as its spawn's 0x102 carries it: what
/// [`crate::WorldEvent::EffectAdded`] carries of any other add.
#[derive(Clone, Debug, PartialEq)]
pub struct BirthEffect {
    /// The effect's id.
    pub effect: EntityId,
    /// The map it's in: f1 for what its 0x140 lists (the impact entity's lava
    /// converter). f0 for what a 0x236 there puts on as a hit's (the Hydrakken
    /// pool's converter).
    pub map: EffectMap,
    /// Its prefab, short form.
    pub prefab: String,
    /// The wire id of its effect component.
    pub component: u64,
    /// Section 0 f1: its holder's id + 1 (the lava converter's).
    pub source: Option<i64>,
    /// Its caster, 0x0C f0.
    pub caster: EntityId,
    /// Its caster's team, 0x0C f1.
    pub team: i64,
    /// The entity it came from, 0x0C f2: the holder.
    pub from: EntityId,
    /// Its start on the instance's clock, section 0 f5.
    pub start: Instant,
    /// Whether 0xD4 f1 carries `transient`.
    pub transient: bool,
    /// A damage over time's next tick, s1.f7.
    pub next_tick: Option<Instant>,
}

/// What a spawn of one ability entity sets: `Sim::spawn_at`'s.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EntitySpawn {
    pub(crate) prefab: String,
    /// Where it is born.
    pub(crate) position: [f32; 3],
    /// Its facing.
    pub(crate) yaw: Option<f32>,
    /// Its nose's pitch relative to its facing, which its client keeps along its flight: set for a
    /// conveyance form's throw ([`WorldEvent::BulletFired`]'s `pitch`).
    pub(crate) pitch: Option<f32>,
    /// Its spawner's turn, 0x146 f8 ([`AbilityEntityView::turn`]).
    pub(crate) turn: [f32; 3],
    /// A rotation set whole after its birth, which overrides the sent facing and turn: an impact's
    /// under 0xAE f15 or f24 (`Sim::impact`; `FUN_140784670`).
    pub(crate) rotation: Option<[f32; 4]>,
    pub(crate) caster: EntityId,
    /// Its team; `None` takes its caster's.
    pub(crate) team: Option<i64>,
    /// The entity it came from.
    pub(crate) parent: Option<EntityId>,
    /// Its velocity at its birth, for what flies.
    pub(crate) velocity: [f32; 3],
    /// Its gravity, for what flies: a thrower's f2 or a launcher's f4, overriding the prefab's 0x2E
    /// f3.
    pub(crate) gravity: Option<f32>,
    /// Its life in seconds, for what flies: a shooter's f1 or a launcher's f16, overriding the
    /// prefab's 0xAE f2.
    pub(crate) life: Option<f32>,
    /// The scale its spawner sets.
    pub(crate) scale: Option<f32>,
    /// Whether its rig is armed with its caster's shown weapon, a 0x16E's f8
    /// ([`MinionView::armed`]).
    pub(crate) armed: bool,
    /// The collision mask its spawner sets, over the prefab's 0xAE f6.
    pub(crate) mask: Option<i64>,
    /// The stats its spawner names, when it inherits its caster's ([`InheritedStats`]).
    pub(crate) inherit: Option<Vec<i64>>,
    /// A walking minion's 0x11A f14: the stat effects it is born under (`walker`).
    pub(crate) mods: Vec<String>,
    /// A fired bullet's draw: its birth is a [`crate::WorldEvent::BulletFired`].
    pub(crate) draw: Option<u64>,
    /// A launcher's shot's item and direction, which its birth tells the others.
    pub(crate) aim: Option<(u64, [f32; 3])>,
    /// Whether its owner's client predicted nothing of it ([`WorldEvent::BulletFired`]'s
    /// `unpredicted`).
    pub(crate) unpredicted: bool,
    /// What it passes through, overriding the prefab's 0xAE f7: the value of the shot's shooter.
    pub(crate) pierce: Option<i64>,
    /// What it turns on, over the prefab's 0x22A f11: a shot's.
    pub(crate) turns_on: Option<i64>,
    /// What its hits do.
    pub(crate) hit: ShotHit,
    /// A mob bullet's hit: its mob's swing ([`Sim::mob_shot`]). `None` for any other entity.
    pub(crate) swing: Option<DamageInfo>,
    /// Whether a trap cell spawns it ([`AbilityEntityView::trap`]).
    pub(crate) trap: bool,
    /// Its spawner's f8: an entity that neither flies nor blasts goes this many seconds after its
    /// birth, whatever its 0x142.
    pub(crate) lasts: Option<f64>,
    /// Whether what spawns it is of a mob's chain ([`crate::entities::Spawned::mob`]), which its
    /// mob's removal does not change.
    pub(crate) mob: bool,
    /// Whether it is a creature's shot of its 0xBA (`turret`'s volley), which takes a number of its
    /// own.
    pub(crate) shot: bool,
    /// Whether its birth and removal are sent to no one: set for an entity in a mob's chain that a
    /// 0x140 lists.
    pub(crate) untold: bool,
    /// The tags its spawner adds to a minion's tags, its birth's 0xD4 f1: [`NO_LOOT`] for a 0x11A
    /// of f9 false in a player's chain.
    pub(crate) tags: Vec<String>,
    /// A fishing pole's projectile or bobber ([`crate::fishing::FishingSpawn`]); `None` for any
    /// other.
    pub(crate) fishing: Option<crate::fishing::FishingSpawn>,
}

impl EntitySpawn {
    /// A spawn of `prefab` at `position`, cast by `caster`, with nothing else set.
    pub(crate) fn new(prefab: &str, position: [f32; 3], caster: EntityId) -> Self {
        Self {
            prefab: prefab_key(prefab),
            position,
            yaw: None,
            pitch: None,
            turn: [0.0; 3],
            rotation: None,
            caster,
            team: None,
            parent: None,
            velocity: [0.0; 3],
            gravity: None,
            life: None,
            scale: None,
            armed: false,
            mask: None,
            inherit: None,
            mods: Vec::new(),
            draw: None,
            aim: None,
            unpredicted: false,
            pierce: None,
            turns_on: None,
            hit: ShotHit::Full,
            swing: None,
            trap: false,
            lasts: None,
            mob: false,
            shot: false,
            untold: false,
            tags: Vec::new(),
            fishing: None,
        }
    }
}

/// What a shot or a throw launches by its ability's use (`Sim::aim_shot`): its bullet, its speed
/// along its way, where it leaves from, and what its spawn sets over the prefab's values.
struct Launch<'a> {
    bullet: Option<&'a str>,
    speed: f32,
    way: Option<[f32; 3]>,
    origin: [f32; 3],
    gravity: Option<f32>,
    life: Option<f32>,
    mask: Option<i64>,
    pierce: Option<i64>,
}

/// An entity a hit, an explosion or the finder may take.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    /// Its id.
    pub(crate) entity: EntityId,
    pub(crate) feet: [f32; 3],
    /// Its facing, which turns a compound body's shapes.
    pub(crate) yaw: f32,
    /// The scale it is drawn at, which places a compound body's shapes.
    pub(crate) scale: f32,
    /// Whether it is hostile to the caster, else on its side.
    pub(crate) hostile: bool,
    /// What a sweep can touch of it, the body store's; `None` for nothing.
    pub(crate) body: Option<Body>,
}

impl Target {
    /// Returns the radius of a ball around its feet that holds its body ([`Body::reach`]); `None`
    /// without a body.
    pub(crate) fn reach(&self) -> Option<f32> {
        Some(self.body.as_ref()?.reach(self.yaw, self.scale))
    }

    /// Returns its body's capsules at its current position ([`Body::cores`]); none without a body.
    pub(crate) fn cores(&self) -> impl Iterator<Item = Core> + '_ {
        let body = self.body.iter();
        body.flat_map(move |body| body.cores(self.feet, self.yaw, self.scale))
    }

    /// How far `point` lies outside its body, below 0 inside it: the least of its capsules' gaps
    /// and its box's ([`Body::aabb`]); `None` without a body.
    pub(crate) fn gap(&self, point: [f32; 3]) -> Option<f32> {
        let aabb = self.body.as_ref().and_then(Body::aabb);
        let boxed = aabb.map(|aabb| aabb.gap(self.feet, point));
        let cores = self.cores().map(|core| core.gap(point));
        cores.chain(boxed).min_by(f32::total_cmp)
    }

    /// Whether `reach` from feet at `at` facing `yaw` meets it. It tests each capsule of its
    /// body (a player's is `Body::PLAYER`, its place on the feet a guess), or its box (a
    /// chest's; [`MeleeReach::reaches_box`]). Without a body, it tests the column of
    /// [`TARGET_RADIUS`] and [`MOB_HEIGHT`] on its feet (`crate::combat`).
    pub(crate) fn reached(&self, reach: &MeleeReach, at: [f32; 3], yaw: Option<f32>) -> bool {
        if let Some(aabb) = self.body.as_ref().and_then(Body::aabb) {
            return reach.reaches_box(at, yaw, aabb.centre(self.feet), aabb.half);
        }
        let mut cores = self.cores().peekable();
        if cores.peek().is_none() {
            return reach.reaches(at, yaw, self.feet, TARGET_RADIUS, MOB_HEIGHT);
        }
        cores.any(|core| reach.reaches_capsule(at, yaw, (core.from, core.to), core.radius))
    }
}

/// `bone` pulled back out of the first block between `axis` and it over `blocks` by as far as
/// it went in, as a throw leaves (`FUN_1409004b0`; `Sim::throw_origin`).
pub(crate) fn pulled_back(blocks: &Blocks, axis: [f32; 3], bone: [f32; 3]) -> [f32; 3] {
    match sweep::first_block(axis, bone, blocks) {
        Some((entry, normal)) => {
            let back = distance(axis, entry);
            [0, 1, 2].map(|k| entry[k] + back * normal[k])
        }
        None => bone,
    }
}

/// Returns what the 0x140 `at_spawn` applies, in order. First each inline of a class the engine
/// runs (and a `ranked` creature's [`RANKED_INLINE_CLASS`]). Then its effect, or its list when it
/// has no effect (a list read as an effect applies itself). Then the paths of f1.
pub(crate) fn spawn_effects(at_spawn: &AtSpawn, ranked: bool) -> Vec<&String> {
    let inline = at_spawn.inline.iter().filter(|inline| {
        let class = inline.class.as_str();
        let runs =
            INLINE_EFFECT_CLASSES.contains(&class) || (ranked && class == RANKED_INLINE_CLASS);
        if !runs {
            debug!(class = %inline.class, "an inline effect class the engine does not run");
        }
        runs
    });
    inline
        .flat_map(|inline| match &inline.prefab {
            Some(held) => vec![&held.path],
            None => inline.effects.iter().collect(),
        })
        .chain(at_spawn.effects.iter())
        .collect()
}

/// The player or mob that cast `entity`'s chain. That is an ability entity's caster,
/// followed back through the entities that cast entities as they stood at its birth. So a
/// turret's bullets stay its player's once the turret is gone
/// ([`crate::entities::Spawned`]'s root). `entity` itself for any other.
pub(crate) fn root_of(ents: &Entities, entity: EntityId) -> EntityId {
    ents.spawned
        .get(&entity)
        .map_or(entity, |spawned| spawned.root)
}

impl Sim {
    /// The live entities `caster` may take at `now`. First the live mobs in id order, then the
    /// players alive and done loading in session order (rule 2 of `entities.rs`). Then the live
    /// minions by id. For a player's chain, then the live fuses on the mob side and the props its
    /// hits take by id ([`Sim::takes_hits`]). It never takes the caster or the root of its chain.
    /// Each is marked hostile to it ([`Sim::hostile`]), else on its side, with its body.
    pub(crate) fn targets(&self, caster: EntityId, now: Instant) -> Vec<Target> {
        self.chain_targets(caster, false, now)
    }

    /// [`Sim::targets`] of an entity a mob's chain cast when `mob` ([`crate::entities::Spawned`]'s
    /// flag): its chain stays a mob's once that mob is gone, which the brain store no longer says.
    pub(crate) fn chain_targets(&self, caster: EntityId, mob: bool, now: Instant) -> Vec<Target> {
        let root = root_of(&self.ents, caster);
        self.listed(caster, mob, [Some(caster), Some(root)], now)
    }

    /// [`Sim::targets`] leaving out `left` alone, if any: a 0x108 fire's (`FUN_1405fc500`;
    /// [`finder::Leaves`]).
    pub(crate) fn targets_but(
        &self,
        caster: EntityId,
        left: Option<EntityId>,
        now: Instant,
    ) -> Vec<Target> {
        self.listed(caster, false, [left, None], now)
    }

    /// The live entities but `left` as targets of `caster`'s chain, a mob's when `mob`.
    fn listed(
        &self,
        caster: EntityId,
        mob: bool,
        left: [Option<EntityId>; 2],
        now: Instant,
    ) -> Vec<Target> {
        let side = self.side_of(caster, mob);
        self.standing(left, side.0, now)
            .map(|(entity, feet)| self.target_as(entity, feet, side, now))
            .collect()
    }

    /// The root of `caster`'s chain, and whether the chain is a mob's: `mob`, or its root is one.
    pub(crate) fn side_of(&self, caster: EntityId, mob: bool) -> (EntityId, bool) {
        let root = root_of(&self.ents, caster);
        (root, mob || self.ents.brain.contains_key(&root))
    }

    /// The live entities but `left` that the chain rooted at `root` may take, with where each
    /// stands at `now`, in [`Sim::targets`]' order.
    pub(crate) fn standing(
        &self,
        left: [Option<EntityId>; 2],
        root: EntityId,
        now: Instant,
    ) -> impl Iterator<Item = (EntityId, [f32; 3])> + '_ {
        let other = move |id: EntityId| !left.contains(&Some(id));
        let mobs = self
            .ents
            .brain
            .iter()
            .filter(move |&(&id, _)| !self.ents.dead(id) && other(id))
            .map(move |(&id, mind)| (id, mind.ai.position(now)));
        let players = self
            .players
            .values()
            .filter(move |player| player.in_play() && other(player.entity))
            .map(|player| (player.entity, player.position.to_array()));
        let placed = |&id: &EntityId| Some((id, self.ents.place.get(&id)?.at));
        let minions = self
            .ents
            .minion
            .keys()
            .filter(move |&&id| !self.ents.dead(id) && other(id))
            .filter_map(placed);
        // A prop and a fuse on the mob side are no one's friends: listed for a player's chain
        // alone.
        let player_chain = self.ents.session.contains_key(&root);
        let sided = (self.ents.sided.keys())
            .filter(move |&&id| player_chain && !self.ents.dead(id) && other(id))
            .filter_map(placed);
        let props = self
            .ents
            .prop
            .keys()
            .filter(move |&&id| player_chain && self.takes_hits(id))
            .filter_map(placed);
        let things = sided.chain(props);
        mobs.chain(players).chain(minions).chain(things)
    }

    /// Whether `id` is a live body or fuse ([`Prefab::is_body`]): an ability entity born with
    /// vitals, no mob and no minion, its health left.
    pub(crate) fn is_body(&self, id: EntityId) -> bool {
        let ents = &self.ents;
        ents.spawned.contains_key(&id)
            && ents.vitals.get(&id).is_some_and(Vitals::alive)
            && !ents.brain.contains_key(&id)
            && !ents.minion.contains_key(&id)
    }

    /// Whether a player's hit takes the prop `id` (`crate::dungeon_runs`, `crate::skulls`). It does
    /// for a chest with health left, or a Cursed Skulls totem whose body meets hits. The totem's
    /// mask is not 0 until its waves begin (the client's pair test; seen, the official start's mask
    /// 0).
    pub(crate) fn takes_hits(&self, id: EntityId) -> bool {
        let ents = &self.ents;
        let chest = ents.vitals.get(&id).is_some_and(Vitals::alive);
        chest || (self.is_totem(id) && ents.body.get(&id).is_some_and(|body| body.mask != 0))
    }

    /// Whether `id` is a quest's trigger: a Cursed Skulls totem (`crate::skulls`) or a Dark Heart
    /// (`crate::dark_hearts`).
    pub(crate) fn is_totem(&self, id: EntityId) -> bool {
        (self.ents.prop.get(&id)).is_some_and(|prop| prop.prop.triggers())
    }

    /// Returns `owner` as a target of its own entities, which [`Sim::targets`] leaves out: on their
    /// side.
    pub(crate) fn own_target(&self, owner: EntityId, now: Instant) -> Option<Target> {
        let target = self.target(owner, self.at(owner, now)?, owner, now);
        Some(Target {
            hostile: false,
            ..target
        })
    }

    /// `entity` on `feet` at `now` as a target of the chain rooted at `root`, with its body, and a
    /// compound body's facing and scale, its shapes posed as it plays ([`Sim::pose`]).
    pub(crate) fn target(
        &self,
        entity: EntityId,
        feet: [f32; 3],
        root: EntityId,
        now: Instant,
    ) -> Target {
        let side = (root, self.ents.brain.contains_key(&root));
        self.target_as(entity, feet, side, now)
    }

    /// [`Sim::target`] of the chain rooted at `root`, a mob's when `mob`.
    pub(crate) fn target_as(
        &self,
        entity: EntityId,
        feet: [f32; 3],
        (root, mob): (EntityId, bool),
        now: Instant,
    ) -> Target {
        let body = self.ents.body.get(&entity);
        let compound = body.is_some_and(Body::is_compound);
        // One look-up of what it plays poses every shape.
        let playing = compound.then(|| self.playing(entity, now)).flatten();
        Target {
            entity,
            feet,
            yaw: compound.then(|| self.yaw(entity)).flatten().unwrap_or(0.0),
            scale: if compound { self.scale_of(entity) } else { 1.0 },
            hostile: self.hostile((root, mob), entity),
            body: body.map(|body| match playing {
                Some((times, elapsed)) => body.posed(|bone| times.pose(bone, elapsed)),
                None => body.clone(),
            }),
        }
    }

    /// Whether what the chain rooted at `root`, a mob's when `mob`, casts hurts `target`. It
    /// goes by the sides of the chains' roots, and players by a PvP match's teams
    /// ([`Sim::rivals`]). One chain's own entities are friends (`FUN_140784200`). A creature on
    /// the players' side is no one's foe ([`crate::entities::Entities::players_side`]).
    pub(crate) fn hostile(&self, (root, mob): (EntityId, bool), target: EntityId) -> bool {
        if self.ents.prop.contains_key(&target) {
            return self.ents.session.contains_key(&root);
        }
        if self.ents.sided.contains_key(&target) {
            return !mob && self.ents.session.contains_key(&root);
        }
        let target = root_of(&self.ents, target);
        if target == root {
            return false;
        }
        if root == NO_CASTER {
            return self.ents.session.contains_key(&target);
        }
        match (mob, self.ents.brain.contains_key(&target)) {
            (true, true) => false,
            (false, false) => self.rivals(root, target),
            (false, true) => !self.ents.players_side(target),
            (true, false) => true,
        }
    }

    /// Fires at `now` the bullet of `fire`, a player's shot that the interaction let through,
    /// over `blocks`. First its [`WorldEvent::BulletFired`] goes to every player present,
    /// then what its first sweep hits. Then comes its shooter's fuel spend ([`crate::fuel`];
    /// none for a damage-only shot). Nothing when it does not fire.
    pub(crate) fn fire(&mut self, blocks: &Blocks, fire: Fire, now: Instant) -> Vec<Outgoing> {
        self.fire_volley(blocks, vec![fire], now)
    }

    /// Fires at `now` over `blocks` the bullets of `volley`, one shot's, in order, each as
    /// [`Sim::fire`] does, the rate cap counting them as one shot.
    pub(crate) fn fire_volley(
        &mut self,
        blocks: &Blocks,
        volley: Vec<Fire>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let (mut events, mut counted) = (Vec::new(), false);
        for fire in volley {
            if !counted && self.capped(fire.owner, fire.arrived) {
                debug!(owner = %fire.owner, "a shot over the rate cap; no bullet");
                break;
            }
            let Some(shot) = self.aim_shot(blocks, &fire) else {
                continue;
            };
            if !counted {
                self.count_shot(&fire);
                counted = true;
            }
            events.extend(self.fire_aimed(blocks, fire, shot, now));
        }
        events
    }

    /// Counts `fire`, an aimed shot, toward its owner's rate cap.
    fn count_shot(&mut self, fire: &Fire) {
        // `aim_shot` refused a shot of no player here.
        if let Some(&session) = self.ents.session.get(&fire.owner)
            && let Some(player) = self.players.get_mut(&session)
        {
            player.last_fired.push(fire.arrived);
            if player.last_fired.len() > SHOTS_PER_SPACING {
                player.last_fired.remove(0);
            }
        }
    }

    /// Spawns `shot`, the aimed bullet of `fire`, at `now` over `blocks`, then a form launcher's
    /// marker where it will land and its shooter's fuel spend ([`Sim::fire`]).
    fn fire_aimed(
        &mut self,
        blocks: &Blocks,
        fire: Fire,
        shot: EntitySpawn,
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let mut events = self.spawn_at(
            blocks,
            EntitySpawn {
                draw: Some(fire.draw),
                unpredicted: content.forms.has_throw(&fire.path),
                ..shot
            },
            now,
            0,
        );
        if let Some(marker) = content.forms.marker_of(&fire.path) {
            events.extend(self.mark_landing(blocks, &events, (marker, fire.owner), now));
        }
        if let Some(UseKind::Shooter(shooter)) = content.abilities.get(&fire.path).map(|u| &u.kind)
            && let Some(spend) = shooter.fuel_spend().filter(|_| fire.hit == ShotHit::Full)
        {
            events.extend(self.spend_fuel(fire.owner, spend, now));
        }
        events
    }

    /// Spawns `marker`, cast by `owner`, where the bullet whose birth `born` tells will land on
    /// `blocks`, [`MARKER_RISE`] over it, to go with the bullet ([`crate::conveyance_forms`]).
    fn mark_landing(
        &mut self,
        blocks: &Blocks,
        born: &[Outgoing],
        (marker, owner): (&str, EntityId),
        now: Instant,
    ) -> Vec<Outgoing> {
        let bullet = born.iter().find_map(|out| match out.event {
            WorldEvent::BulletFired { bullet, .. } => Some(bullet),
            _ => None,
        });
        let Some((bullet, [x, y, z])) =
            bullet.and_then(|bullet| Some((bullet, self.landing_of(blocks, bullet)?)))
        else {
            return Vec::new();
        };
        let spawn = EntitySpawn {
            yaw: Some(0.0),
            ..EntitySpawn::new(marker, [x, y + MARKER_RISE, z], owner)
        };
        let prefab = spawn.prefab.clone();
        let events = self.spawn_at(blocks, spawn, now, 1);
        let id = events.iter().find_map(|out| match &out.event {
            WorldEvent::AbilityEntitySpawned(view) if view.prefab == prefab => Some(view.entity),
            _ => None,
        });
        if let Some(id) = id {
            self.ents.landing.insert(bullet, id);
        }
        events
    }

    /// Shoots at `now` over `blocks` the bullet of the mob `mob`, leaving `from` at the speed of
    /// `velocity` at its target ([`Sim::shot_aim`]) as a `DamageOnly` shot
    /// ([`WorldEvent::BulletFired`]), hitting the first player in its way (`Sim::fly`).
    pub(crate) fn mob_shot(
        &mut self,
        blocks: &Blocks,
        (mob, from, velocity): (EntityId, [f32; 3], [f32; 3]),
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(mind) = self.ents.brain.get(&mob) else {
            return Vec::new();
        };
        let MobAttack::Ranged(ranged) = mind.ai.attack() else {
            return Vec::new();
        };
        // Led as every non-player's shot.
        let speed = velocity.iter().map(|axis| axis * axis).sum::<f32>().sqrt();
        let aimed = self.shot_aim(mob, from, (ranged.lead, ranged.speed), now);
        let velocity = aimed.map_or(velocity, |way| way.map(|axis| axis * speed));
        let faces_flight = self
            .content
            .prefabs
            .get(&ranged.bullet)
            .and_then(|prefab| prefab.projectile.as_deref())
            .is_some_and(|projectile| projectile.faces_flight);
        let spawn = EntitySpawn {
            yaw: Some(shot_yaw(faces_flight, mind.ai.yaw(), velocity)),
            velocity,
            life: Some(ranged.life),
            mask: Some(SHOT_MASK),
            inherit: Some(Vec::new()),
            hit: ShotHit::DamageOnly,
            swing: Some(mind.swing),
            ..EntitySpawn::new(&ranged.bullet, from, mob)
        };
        self.spawn_at(blocks, spawn, now, 0)
    }

    /// Whether `owner`'s shots fired of those that arrived within [`FIRE_SPACING`] before
    /// `arrived` reach [`SHOTS_PER_SPACING`].
    fn capped(&self, owner: EntityId, arrived: Instant) -> bool {
        self.player_of(owner).is_some_and(|(_, player)| {
            let near = player
                .last_fired
                .iter()
                .filter(|at| arrived.saturating_duration_since(**at) < FIRE_SPACING);
            near.count() >= SHOTS_PER_SPACING
        })
    }

    /// Returns the spawn of the bullet of `fire` (a shooter's, a thrower's or a launcher's) over
    /// `blocks`; `None` when it fires none.
    fn aim_shot(&self, blocks: &Blocks, fire: &Fire) -> Option<EntitySpawn> {
        let Fire {
            owner,
            item,
            path,
            origin,
            direction,
            arrived,
            shot,
            hit,
            hook,
            ..
        } = fire;
        let (owner, origin, direction) = (*owner, *origin, *direction);
        let Some((_, player)) = self.player_of(owner) else {
            debug!(owner = %owner, "a shot of no player here; no bullet");
            return None;
        };
        if player.death.is_some() {
            debug!(owner = %owner, "a dead player's shot; no bullet");
            return None;
        }
        let feet = player.position.to_array();
        let bone = [feet[0], feet[1] + BONE_HEIGHT, feet[2]];
        // The client's origin, or `about` for one farther than `reach` from it.
        let origin_within = |about: [f32; 3], reach: f32| {
            let near =
                origin.iter().all(|axis| axis.is_finite()) && distance(origin, about) <= reach;
            if !near {
                debug!(owner = %owner, "a shot's origin far from its owner; the owner's stands in");
            }
            if near { origin } else { about }
        };
        let kind = self
            .content
            .abilities
            .get(path.as_str())
            .map(|use_| &use_.kind);
        let launch = match kind {
            Some(
                UseKind::Shooter(shooter)
                | UseKind::Fan(Fan { shooter, .. })
                | UseKind::Multishot(Multishot { shooter, .. }),
            ) => {
                // Its prefabs in turn, by the shot's number in its hold.
                let turn = usize::try_from(*shot).unwrap_or(0) % shooter.bullets.len().max(1);
                Launch {
                    bullet: shooter.bullets.get(turn).map(String::as_str),
                    speed: shooter.speed * player.stats.value(PROJECTILE_SPEED),
                    way: unit(direction),
                    origin: origin_within(bone, ORIGIN_REACH + ORIGIN_ALLOWANCE),
                    gravity: None,
                    life: Some(shooter.life),
                    mask: Some(SHOT_MASK),
                    pierce: Some(shooter.pierce()),
                }
            }
            // The tier the shot names, with its bullet's own life.
            Some(UseKind::Charged(charged)) => {
                let tier = charged.tiers.get(&u64::from(*shot));
                Launch {
                    bullet: tier.map(|tier| tier.bullet.as_str()),
                    speed: tier.map_or(0.0, |tier| tier.speed)
                        * player.stats.value(PROJECTILE_SPEED),
                    way: unit(direction),
                    origin: origin_within(bone, ORIGIN_REACH + ORIGIN_ALLOWANCE),
                    gravity: None,
                    life: None,
                    mask: Some(if charged.meets_bodies {
                        SHOT_MASK
                    } else {
                        TERRAIN_MASK
                    }),
                    pierce: Some(charged.pierce()),
                }
            }
            // The tier the breath fired, at its f6 with no stat and its mask 0x40F, from its
            // owner's position for an origin farther than sqrt(10) from it, with the familiar's f5 empty
            // (`FUN_140658390`).
            Some(UseKind::Breath(breath)) => {
                let tier = breath.tiers.get(&u64::from(*shot));
                Launch {
                    bullet: tier.map(|tier| tier.shot.as_str()),
                    speed: tier.map_or(0.0, |tier| tier.speed),
                    way: unit(direction),
                    origin: origin_within(feet, ORIGIN_REACH),
                    gravity: None,
                    life: None,
                    mask: Some(SHOT_MASK),
                    pierce: None,
                }
            }
            Some(UseKind::Launcher(launcher)) => Launch {
                bullet: Some(launcher.bullet.as_str()),
                speed: launcher.speed,
                way: lifted(direction, launcher.lift),
                origin: origin_within(bone, LAUNCH_REACH + ORIGIN_ALLOWANCE),
                gravity: Some(launcher.gravity),
                life: launcher.life,
                mask: Some(SHOT_MASK),
                pierce: None,
            },
            // Its hook at f0 for f1, from the client's origin brought within sqrt(10) of its owner's
            // middle (`FUN_1406e2980`, `FUN_1406e3ee0`; using the middle is our choice). A cave
            // tool's hook and life are picked by its owner's modifiers (`HookPick`).
            Some(UseKind::Grapple(grapple)) => {
                let way = [0, 1, 2].map(|k| origin[k] - bone[k]);
                let length = way.iter().map(|k| k * k).sum::<f32>().sqrt();
                let picked = hook.and_then(|pick| self.content.tools.hook(path, pick.index));
                Launch {
                    bullet: Some(picked.unwrap_or(grapple.hook.as_str())),
                    speed: grapple.speed,
                    way: unit(direction),
                    origin: match length {
                        length if length <= ORIGIN_REACH => origin,
                        length if length.is_finite() => {
                            [0, 1, 2].map(|k| bone[k] + way[k] / length * ORIGIN_REACH)
                        }
                        _ => bone,
                    },
                    gravity: None,
                    life: Some(hook.map_or(grapple.life, |pick| pick.life)),
                    mask: Some(SHOT_MASK),
                    pierce: None,
                }
            }
            // A 0x2F8's the tier the throw names (`FUN_14063c770`, `FUN_14063c7d0`,
            // `FUN_14063c720`), else the 0x72's.
            Some(UseKind::Thrower(throw)) => {
                let tiers = throw.charge.as_ref().map(|charge| &charge.tiers);
                let tier = tiers.and_then(|tiers| tiers.get(&u64::from(*shot)));
                Launch {
                    bullet: Some(tier.map_or(throw.bullet.as_str(), |t| t.projectile.as_str())),
                    speed: tier.map_or(throw.speed, |tier| tier.speed),
                    way: lifted(direction, THROW_LIFT),
                    origin: self.throw_origin(blocks, player, direction, *arrived),
                    gravity: Some(tier.map_or(throw.gravity, |tier| tier.gravity)),
                    life: None,
                    mask: throw.mask(),
                    pierce: None,
                }
            }
            _ => {
                debug!(owner = %owner, "a shot of no shooter, thrower or launcher; no bullet");
                return None;
            }
        };
        let Some((prefab, projectile)) = launch
            .bullet
            .and_then(|bullet| self.content.prefabs.get(bullet))
            .and_then(|prefab| Some((prefab, prefab.projectile.as_deref()?)))
        else {
            debug!(owner = %owner, "a bullet the content does not hold; no bullet");
            return None;
        };
        let Some(velocity) = launch
            .way
            .map(|way| way.map(|axis| axis * launch.speed))
            .filter(|velocity| velocity.iter().all(|axis| axis.is_finite()))
        else {
            debug!(owner = %owner, "a shot of no direction; no bullet");
            return None;
        };
        // A form's throw faces its flight, nose included, which its client keeps.
        let form = self.content.forms.has_throw(path);
        let yaw = shot_yaw(
            projectile.faces_flight || form,
            player.rotation.yaw,
            velocity,
        );
        let launcher = matches!(kind, Some(UseKind::Launcher(_)));
        Some(EntitySpawn {
            yaw: Some(yaw),
            pitch: form.then(|| pitch_of(velocity)),
            velocity,
            aim: launcher.then_some((*item, direction)),
            gravity: launch.gravity,
            life: launch.life,
            mask: launch.mask,
            pierce: launch.pierce,
            turns_on: matches!(
                kind,
                Some(UseKind::Shooter(_) | UseKind::Fan(_) | UseKind::Multishot(_))
            )
            .then_some(SHOT_MASK),
            hit: *hit,
            ..EntitySpawn::new(&prefab.path, launch.origin, owner)
        })
    }

    /// Returns where `player`'s throw along `aim`, arrived at `arrived`, leaves from over `blocks`,
    /// as its client throws it (`FUN_140765830`, `FUN_1409004b0`; seen with the real client): its
    /// class's throw bone, or its conveyance form's look's point
    /// ([`ConveyanceForms::throw_points`](crate::conveyance_forms::ConveyanceForms::throw_points))
    /// ([`THROW_STILL_SPEED`], [`THROW_CARRY`]).
    pub(crate) fn throw_origin(
        &self,
        blocks: &Blocks,
        player: &Player,
        aim: [f32; 3],
        arrived: Instant,
    ) -> [f32; 3] {
        let [vx, _, vz] = player.velocity;
        let classes = &self.content.classes;
        let class = classes.get(player.class).map_or("", |class| &class.key);
        // A form's rider throws from its look's bone (`crate::conveyance_forms`).
        let points = &self.content.throw_points;
        let look = self.content.forms.look_worn(player.form.0.iter());
        let point = look.and_then(|look| points.look(look));
        let point = point.unwrap_or_else(|| points.get(class));
        let bone = if vx.hypot(vz) < THROW_STILL_SPEED {
            point.release
        } else {
            point.rest
        };
        // The heading's sine and cosine, atan2(x, z) as the yaw (ψ 0 along +z).
        let flat = aim[0].hypot(aim[2]);
        let (sin, cos) = if flat > 1e-6 {
            (aim[0] / flat, aim[2] / flat)
        } else {
            player.rotation.yaw.sin_cos()
        };
        let scale = self.scale_of(player.entity);
        // The bone turned to the heading and scaled: its offset along x and z.
        let dx = scale * (bone[0] * cos + bone[2] * sin);
        let dz = scale * (bone[2] * cos - bone[0] * sin);
        let axis = |feet: [f32; 3]| [feet[0], feet[1] + scale * bone[1], feet[2]];
        let feet = player.position.to_array();
        // Signed: a move the host applied before the throw may have arrived after it.
        let carry = player.moved_at.map_or(0.0, |moved| {
            let limit = THROW_CARRY.as_secs_f32();
            let since = match arrived.checked_duration_since(moved) {
                Some(after) => after.as_secs_f32(),
                None => -moved.duration_since(arrived).as_secs_f32(),
            };
            since.clamp(-limit, limit)
        });
        let carried = [feet[0] + vx * carry, feet[1], feet[2] + vz * carry];
        let feet = match sweep::first_block(axis(feet), axis(carried), blocks) {
            Some(_) => feet,
            None => carried,
        };
        let from = axis(feet);
        pulled_back(blocks, from, [from[0] + dx, from[1], from[2] + dz])
    }

    /// Runs the spawns of 0x11A effects that an apply or a landing asked for at `now` over
    /// `blocks`. Returns what the players are sent of each birth.
    pub(crate) fn run_spawns(
        &mut self,
        blocks: &Blocks,
        spawns: Vec<SpawnRequest>,
        now: Instant,
    ) -> Vec<Outgoing> {
        self.run_spawns_at(blocks, spawns, now, 0)
    }

    /// Removes the bullets and ability entities `owner` cast, sending each removal: used for its
    /// leave or a mob's `!despawn`.
    pub(crate) fn drop_ability_entities_of(&mut self, owner: EntityId) -> Vec<Outgoing> {
        let theirs: Vec<EntityId> = self
            .ents
            .owner
            .iter()
            .filter(|&(_, &caster)| caster == owner)
            .map(|(&id, _)| id)
            .collect();
        let mut events = Vec::new();
        for id in theirs {
            events.extend(self.despawn(id));
        }
        events
    }

    /// The ability entities' part of the tick at `now`, over `blocks`: one pass over
    /// the cast entities (the owner store, which holds no mob) there were before it, in id order
    /// (rule 1 of `entities.rs`). What it tells goes after `events`.
    pub(crate) fn flights(&mut self, blocks: &Blocks, now: Instant, events: &mut Vec<Outgoing>) {
        let ids: Vec<EntityId> = self.ents.owner.keys().copied().collect();
        let taunts = self.walker_taunts();
        for id in ids {
            events.extend(self.step(blocks, (id, &taunts), now));
        }
    }

    /// One entity's part of the tick, by what it has: nothing for one born at this
    /// tick, whose part starts at the next, or one already gone.
    fn step(
        &mut self,
        blocks: &Blocks,
        (id, taunts): (EntityId, &BTreeMap<EntityId, Vec<EntityId>>),
        now: Instant,
    ) -> Vec<Outgoing> {
        let ents = &self.ents;
        if ents
            .spawned
            .get(&id)
            .is_none_or(|spawned| spawned.born >= now)
        {
            return Vec::new();
        }
        if ents.stopped.contains_key(&id)
            || ents.end(id).is_some_and(|at| now > at)
            || self.owner_fails(id, now)
        {
            return self.despawn(id);
        }
        // One that would never go goes with its caster, a player, a mob (dead or not) or an
        // ability entity of the instance.
        let worlds = ents.spawned.get(&id).is_some_and(|s| s.trap)
            && ents.owner.get(&id) == Some(&NO_CASTER)
            && ents.vitals.contains_key(&id);
        let still = !ents.projectile.contains_key(&id)
            && ents.blast.get(&id).is_none_or(|blast| blast.spent)
            && !ents.lifetime.contains_key(&id)
            && !worlds;
        let present = |caster: &EntityId| {
            ents.session.contains_key(caster)
                || ents.brain.contains_key(caster)
                || ents.spawned.contains_key(caster)
        };
        if still && ents.owner.get(&id).is_some_and(|caster| !present(caster)) {
            debug!(entity = %id, "an ability entity that never goes lost its caster; removed");
            return self.despawn(id);
        }
        // A minion a mob's chain cast goes with that mob, its lifetime left: the minions' side
        // is read from its root's brain (`Sim::hostile`), so it would turn on the mobs
        // (no shipped mob casts one).
        let mobs_minion = ents.minion.contains_key(&id)
            && ents.spawned.get(&id).is_some_and(|spawned| {
                spawned.chain == Chain::Player
                    && spawned.root != NO_CASTER
                    && !present(&spawned.root)
            });
        if mobs_minion {
            debug!(minion = %id, "a mob's minion lost its mob; removed");
            return self.despawn(id);
        }
        if ents.projectile.contains_key(&id) {
            self.fly(blocks, id, now, 0)
        } else if ents.blast.get(&id).is_some_and(|blast| !blast.spent) {
            self.blast(blocks, id, now)
        } else {
            self.soak(id);
            self.lure(id);
            self.net(id);
            // A turret and a walker act from the tick after its activation.
            let mut events = self.turret(blocks, id, now);
            events.extend(self.walker(blocks, (id, taunts), now));
            events.extend(self.activate_minion(id));
            events.extend(self.text_keys(blocks, id, now));
            self.fall(blocks, id, now);
            events.extend(self.beam(blocks, id, now));
            events.extend(self.area(blocks, id, now));
            events
        }
    }

    /// A projectile's sweep at `now`, at its birth `depth` spawns deep or at the tick (0).
    fn fly(&mut self, blocks: &Blocks, id: EntityId, now: Instant, depth: u8) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let ents = &self.ents;
        let (Some(spawned), Some(&caster), Some(flight)) = (
            ents.spawned.get(&id),
            ents.owner.get(&id),
            ents.projectile.get(&id),
        ) else {
            return Vec::new();
        };
        let Some(prefab) = content.prefabs.get(&spawned.prefab) else {
            return Vec::new();
        };
        let Some(projectile) = &prefab.projectile else {
            return Vec::new();
        };
        let elapsed = now.saturating_duration_since(spawned.born).as_secs_f32();
        let (swing, trap, cast) = (flight.swing.is_some(), spawned.trap, spawned.mob());
        let heals = !swing && flight.hit == ShotHit::Full && projectile.heal.heals();
        // A mob's bullet hits players and the minions the mobs fight (`Sim::fought`) alone: once
        // its mob is removed, `Sim::hostile` takes the chain for a player's.
        let hits = |target: &Target| {
            let player = ents.session.contains_key(&target.entity);
            let friend = heals && (player || ents.owner.get(&target.entity) == Some(&caster));
            target.body.is_some()
                && if swing {
                    player || self.fought(target.entity)
                } else {
                    target.hostile || friend
                }
        };
        let mut targets: Vec<Target> = if flight.hits_bodies() {
            // Those too far for its steps to meet are left out before their bodies are posed.
            let ball = flight.ball(elapsed + crate::mobs::TICK.as_secs_f32());
            let side = self.side_of(caster, cast);
            self.standing([Some(caster), Some(side.0)], side.0, now)
                .filter(|&(entity, feet)| {
                    let near = |body: &Body| ball.is_none_or(|ball| body.may_meet(feet, ball));
                    ents.body.get(&entity).is_some_and(near)
                })
                .map(|(entity, feet)| self.target_as(entity, feet, side, now))
                .filter(hits)
                .collect()
        } else {
            Vec::new()
        };
        // A returner meets its owner's body too, unless the owner is dead (`contact`).
        let owner_out = self
            .player_of(caster)
            .is_some_and(|(_, player)| !player.in_play());
        if flight.returner.is_some() && !owner_out {
            targets.extend(self.own_target(caster, now));
        }
        let yaw = ents.place.get(&id).and_then(|place| place.yaw);
        let mut flight = flight.clone();
        let walk = Walk {
            id,
            caster,
            depth,
            now,
            blocks,
            targets: &targets,
            heals,
            prefab,
            projectile,
        };
        let (mut events, end) = self.sweep_steps(&walk, &mut flight, elapsed);
        let at = match end {
            Flown::Stopped(stop) => stop.rest,
            Flown::Fell(at) => at,
            Flown::On | Flown::Expired => flight.at(elapsed.min(flight.life)),
        };
        let hit = flight.hit;
        let last = match end {
            Flown::Stopped(stop) if swing || cast || (trap && stop.on_block) => {
                Some(WorldEvent::BulletStopped {
                    bullet: id,
                    velocity: stop_velocity(&flight, elapsed, stop.rest),
                })
            }
            _ => None,
        };
        // Written back before any spawn reads where it is.
        if let Some(stored) = self.ents.projectile.get_mut(&id) {
            *stored = flight;
        }
        if let Some(place) = self.ents.place.get_mut(&id) {
            place.at = at;
        }
        // Where its impact goes, and the normal there: none at its life's end
        // (`FUN_140785d00` passes zero).
        let impact_at = match end {
            Flown::Stopped(stop) => {
                trace!(entity = %id, "a projectile stopped");
                self.ents.stopped.insert(id, stop.rest);
                stop.impact_at.map(|at| (at, stop.normal))
            }
            Flown::Expired => {
                trace!(entity = %id, "a projectile flew its life out");
                projectile.impact_at_end.then_some((at, [0.0; 3]))
            }
            Flown::On | Flown::Fell(_) => None,
        };
        // A mob's bullet, or what its chain cast, or a trap's bullet on a block, is sent its last
        // velocity in the tick it stops.
        if let Some(last) = last {
            let told = self.ents.told.get(&id).map_or(&[][..], Vec::as_slice);
            events.extend(self.to_told(told, &last));
        }
        // A form launcher's marker goes away as its bullet ends its flight, before its blast.
        if end != Flown::On
            && let Some(marker) = self.ents.landing.remove(&id)
        {
            events.extend(self.despawn(marker));
        }
        // A damage-only shot spawns no impact.
        if let Some(at) = impact_at.filter(|_| hit == ShotHit::Full) {
            events.extend(self.impact(&walk, yaw, at));
        }
        if matches!(end, Flown::Expired | Flown::Fell(_)) {
            events.extend(self.despawn(id));
        }
        events
    }

    /// Spawns the impact (0x146) of the projectile of `walk` facing `yaw` at `at`. A minion, a body
    /// or a zone impact's mob goes where the projectile rests, off the face it met, with a minion
    /// placed below it.
    fn impact(
        &mut self,
        walk: &Walk<'_>,
        yaw: Option<f32>,
        (at, normal): ([f32; 3], [f32; 3]),
    ) -> Vec<Outgoing> {
        let Some(impact) = &walk.prefab.spawner else {
            return Vec::new();
        };
        let content = Arc::clone(&self.content);
        let rest = self.ents.stopped.get(&walk.id).copied();
        let creature = content.prefabs.get(&impact.prefab).map(|own| own.kind);
        let chain = self.ents.spawned.get(&walk.id).is_some_and(|s| s.mob());
        let ranked = chain && impact.spawn_type == NPC_RANKED;
        let zone = (impact.spawn_type == NPC_ZONE || ranked) && creature == Some(CREATURE_KIND);
        let stands = |prefab: &Prefab| prefab.is_minion() || prefab.is_body();
        let at = match rest {
            Some(rest) if zone || content.prefabs.get(&impact.prefab).is_some_and(stands) => rest,
            _ => at,
        };
        // A player's throw's piñata, which the world bears.
        if let Some(pinata) = self.pinata_of(&impact.prefab, walk.caster) {
            let (born_at, pinata) = ((at, yaw.unwrap_or(0.0)), (impact.prefab.as_str(), pinata));
            return self.pinata_born(walk.blocks, pinata, walk.caster, born_at, walk.now);
        }
        if zone {
            // A zone mob owned by the projectile's caster, as its f3 says,
            // or a mob's ranked one, which takes its f7.
            let mut born = SpawnPrefabs::default();
            born.flags[0] = impact.owned[0];
            (born.spawn_type, born.stats) = (impact.spawn_type, impact.stats.clone());
            let born_at = (at, yaw.unwrap_or(0.0), [0.0; 3]);
            let prefab = (&born, impact.prefab.as_str());
            let cast = (walk.caster, walk.caster);
            return self.zone_born(walk.blocks, prefab, cast, born_at, walk.now);
        }
        // A trap's impact belongs to the trap, with its projectile's team and its prefab's; a mob
        // chain's impact belongs to that chain.
        let spawned = self.ents.spawned.get(&walk.id);
        let (trap, mob) = (
            spawned.is_some_and(|s| s.trap),
            spawned.is_some_and(|s| s.mob()),
        );
        let spawn = EntitySpawn {
            yaw,
            turn: impact.turn,
            rotation: impact_rotation(walk.projectile, yaw, normal),
            team: walk.prefab.team.filter(|_| trap),
            parent: spawned.and_then(|s| s.parent),
            inherit: (!impact.stats.is_empty()).then(|| impact.stats.clone()),
            trap,
            mob,
            ..EntitySpawn::new(&impact.prefab, at, walk.caster)
        };
        self.spawn_at(walk.blocks, spawn, walk.now, walk.depth + 1)
    }

    /// An explosion's part of the tick.
    fn blast(&mut self, blocks: &Blocks, id: EntityId, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let ents = &self.ents;
        let (Some(spawned), Some(&caster), Some(place)) = (
            ents.spawned.get(&id),
            ents.owner.get(&id),
            ents.place.get(&id),
        ) else {
            return Vec::new();
        };
        let Some(explosion) = content
            .prefabs
            .get(&spawned.prefab)
            .and_then(|prefab| prefab.explosion.as_deref())
        else {
            return Vec::new();
        };
        let (at, yaw) = (place.at, place.yaw.unwrap_or(0.0));
        // A mob's chain's that does not remove itself stays.
        let stays = spawned.mob() && !explosion.removes;
        let turned = cells::turned(explosion.offset, yaw);
        let anchor = [0, 1, 2].map(|axis| at[axis] + turned[axis]);
        let mut met: Vec<(f32, Target)> = match explosion.shape {
            Some(shape) => {
                let reach = MeleeReach {
                    shape,
                    on_bone: false,
                    sweep: None,
                };
                (self.chain_targets(caster, spawned.mob(), now).into_iter())
                    .filter(|target| target.hostile && target.reached(&reach, anchor, Some(yaw)))
                    .map(|target| (distance(at, target.feet), target))
                    .collect()
            }
            None => Vec::new(),
        };
        met.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.entity.cmp(&y.1.entity)));
        // At most f5; all for one below 0.
        met.truncate(usize::try_from(explosion.max_targets).unwrap_or(usize::MAX));
        let targets: Vec<Target> = met.into_iter().map(|(_, target)| target).collect();
        if let Some(blast) = self.ents.blast.get_mut(&id) {
            blast.spent = true;
        }
        if !stays {
            self.ents.stopped.insert(id, at);
        }
        trace!(entity = %id, hits = targets.len(), "an explosion hit");
        let mut events = self.hit_targets(
            blocks,
            (id, caster, None),
            (&targets, &explosion.hit),
            now,
            0,
        );
        events.extend(self.blast_blocks(blocks, id, explosion, (at, yaw), now));
        events
    }

    /// The blocks `explosion`, the blast `id`'s, at `at` facing `yaw` wears
    /// (`FUN_1407d9720`): each cell of [`cells::blast_cells`] takes one hit at f2 of its amount
    /// through [`Sim::wear_from`], with no stat 14, which takes nothing of the air.
    fn blast_blocks(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        explosion: &Explosion,
        (at, yaw): ([f32; 3], f32),
        now: Instant,
    ) -> Vec<Outgoing> {
        let (Some(shape), Some(attack)) = (explosion.shape, explosion.hit.hit.block_attack())
        else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for (pos, damage) in cells::blast_cells(at, yaw, (shape, explosion.offset), attack.damage) {
            let hit = BlockAttack {
                damage,
                mining_factor: None,
                ..attack
            };
            events.extend(self.wear_from(blocks, id, pos, hit, now));
        }
        events
    }

    /// The block parts the shaped hits queued since the last tick, worn at `now` over `blocks`
    /// (`crate::effects`'s `shaped`): each cell its shape meets that its filter takes, one hit.
    pub(crate) fn tick_wearing(&mut self, blocks: &Blocks, now: Instant) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for wearing in std::mem::take(&mut self.wearing) {
            let (part, attack) = (wearing.part, wearing.attack);
            let offset = cells::turned(part.offset, wearing.yaw);
            let anchor = [0, 1, 2].map(|axis| wearing.at[axis] + offset[axis]);
            for pos in cells::shape_cells(part.shape, anchor, wearing.yaw) {
                let shown = blocks.shown_cell(pos);
                if shown.is_some_and(|cell| crate::attack::wears(&part, cell.kind, cell.data)) {
                    events.extend(self.wear_from(blocks, wearing.caster, pos, attack, now));
                }
            }
        }
        events
    }

    /// The hits of the entity `entity` of `caster`, born `depth` spawns deep (0 at the tick), on
    /// `targets` with `hit` at `now` over `blocks`. Its effect's source is `source`. Each
    /// target's hit comes with its effect and that effect's spawns, then its f20 once.
    pub(crate) fn hit_targets(
        &mut self,
        blocks: &Blocks,
        (entity, caster, source): (EntityId, EntityId, Option<i64>),
        (targets, hit): (&[Target], &DamageParameters),
        now: Instant,
        depth: u8,
    ) -> Vec<Outgoing> {
        // What a mob's chain cast deals nothing once that mob is gone.
        let cast = self.ents.spawned.get(&entity).is_some_and(|s| s.mob());
        if cast && !self.ents.brain.contains_key(&root_of(&self.ents, caster)) {
            debug!(entity = %entity, "a mob's ability entity whose mob is gone deals nothing");
            return Vec::new();
        }
        // Through `entity`, a dealer always answers; a player's own hit, its teleport's, is its
        // ability's.
        let own = entity == caster && self.player_of(caster).is_some();
        let Some(dealer) = self.dealer_of(caster, (!own).then_some(entity), now) else {
            debug_assert!(
                false,
                "a dealer through an entity or its own always answers"
            );
            return Vec::new();
        };
        // A mob's bullet, and its own use (`uses`), hits as its mob's swing and rolls nothing.
        let swing = (self.ents.projectile.get(&entity))
            .is_some_and(|flight| flight.swing.is_some())
            || self.ents.brain.contains_key(&entity);
        let trap = self.ents.spawned.get(&entity).is_some_and(|s| s.trap);
        let blast = self.ents.blast.contains_key(&entity);
        let beam = self
            .prefab_of(entity)
            .is_some_and(|prefab| prefab.beam.is_some());
        let dealer = if swing || cast {
            let place = self.ents.place.get(&entity);
            let forward = |yaw: Option<f32>| cells::turned([0.0, 0.0, 1.0], yaw.unwrap_or(0.0));
            Dealer {
                kind: HitKind::Mob,
                path: if swing { HitPath::Today } else { dealer.path },
                at: place.filter(|_| blast).map(|place| place.at).or(dealer.at),
                along: place.filter(|_| beam).map(|place| forward(place.yaw)),
                ..dealer
            }
        } else if trap {
            Dealer {
                kind: HitKind::Trap,
                entity: if blast { entity } else { dealer.entity },
                ..dealer
            }
        } else {
            dealer
        };
        // A type-4 hit of a classless caster lands nothing at all, nor its f16.
        if dealer.resolves(&hit.hit).is_none() {
            debug!(caster = %caster, "an ability entity's type-4 hit without a class; nothing lands");
            return Vec::new();
        }
        let form = if trap && !blast {
            HitForm::Effect {
                names_holder: false,
                flags: hit.hit.flags,
            }
        } else {
            HitForm::Direct
        };
        let blow = Hit {
            dealer,
            damage: hit.hit,
            form,
            tags: &[],
            spike: false,
        };
        let targets: Vec<EntityId> = targets.iter().map(|target| target.entity).collect();
        let rolled = !(swing || cast || trap);
        self.land_all(
            blocks,
            (caster, source),
            (&targets, Some(hit)),
            (now, depth),
            |sim, target| {
                let rolls = if rolled { Rolls::Own } else { Rolls::Never };
                sim.land(target, &blow, now, rolls)
            },
        )
    }

    /// Lands a hit on each of `targets` in turn by `land`, then `hit`'s f16 on each it landed on,
    /// `depth` spawns deep, and its f20 once on the chain's root; a hit of type -1 is
    /// never applied.
    pub(crate) fn land_all(
        &mut self,
        blocks: &Blocks,
        (caster, source): (EntityId, Option<i64>),
        (targets, hit): (&[EntityId], Option<&DamageParameters>),
        (now, depth): (Instant, u8),
        mut land: impl FnMut(&mut Self, EntityId) -> Option<Landing>,
    ) -> Vec<Outgoing> {
        let (mut events, mut second) = (Vec::new(), None);
        let mut took = Vec::new();
        // The leeches that hear each landing as it lands, which an f20 refresh must not replay.
        let heard: Vec<EntityId> = match hit {
            Some(hit) if !hit.second_effect.is_empty() => self.unspent_leeches(caster, now),
            _ => Vec::new(),
        }
        .into_iter()
        .map(|(id, ..)| id)
        .collect();
        for &target in targets {
            let owner = hit.and_then(|hit| self.second_holder(hit, target, caster));
            let alive = self.live(target);
            if hit.is_none_or(|hit| hit.hit.damage_type != NEVER_APPLIED) {
                let Some(landing) = land(self, target) else {
                    continue;
                };
                events.extend(landing.events);
                took.extend(landing.took);
            }
            if let Some(hit) = hit.filter(|hit| !hit.on_hit.is_empty()) {
                // A target this hit killed takes its drops alone (`crate::effects`).
                self.effects.just_killed = (alive && self.ents.dead(target)).then_some(target);
                let applied = self.apply((target, caster, source), &hit.on_hit, Via::Hit, now);
                self.effects.just_killed = None;
                events.extend(applied.events);
                events.extend(self.run_spawns_at(blocks, applied.spawns, now, depth + 1));
            }
            second = second.or(owner);
        }
        if let (Some(owner), Some(hit)) = (second, hit) {
            let applied = self.apply((owner, owner, source), &hit.second_effect, Via::Hit, now);
            events.extend(applied.events);
            let added: Vec<EntityId> = (applied.steps.iter())
                .filter_map(|step| match step.outcome {
                    Outcome::Added(id) | Outcome::Refreshed(id) => Some(id),
                    _ => None,
                })
                .filter(|id| !heard.contains(id))
                .collect();
            if owner == caster && !added.is_empty() {
                for taken in took {
                    events.extend(self.leech(owner, taken, now, Some(&added)));
                }
            }
            events.extend(self.run_spawns_at(blocks, applied.spawns, now, depth + 1));
        }
        events
    }

    /// Runs `spawns` at `now` over `blocks`, `depth` spawns deep.
    fn run_spawns_at(
        &mut self,
        blocks: &Blocks,
        spawns: Vec<SpawnRequest>,
        now: Instant,
        depth: u8,
    ) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for request in spawns {
            let content = Arc::clone(&self.content);
            let Some(EffectDetail::Spawn(spawn)) = content
                .prefabs
                .get(&request.prefab)
                .and_then(|prefab| prefab.effect.as_ref())
                .map(|effect| &effect.detail)
            else {
                continue;
            };
            // A delve's summons are delve births (`crate::delves::mods`).
            if self.delve_summon(&request, spawn) {
                continue;
            }
            let Some(at) = self.at(request.holder, now) else {
                debug!(holder = %request.holder, "a spawn at a holder that is gone; nothing spawned");
                continue;
            };
            if spawn.random.is_none()
                && spawn.ring.is_none()
                && spawn.arc.is_none()
                && spawn.bone.is_none()
                && spawn.target.is_none()
                && spawn.scatter.is_none()
                && !spawn.place.eq_ignore_ascii_case(BASIC_PLACE)
            {
                debug!(place = %spawn.place, "a spawn place the engine does not know; at the holder");
            }
            // f3 hands on the caster as owner, f12 the spawner's team, f9 the loot.
            let [owner, loot, team] = [spawn.flags[0], spawn.flags[1], spawn.flags[2]];
            // The caster's stats go with f12, and with f17's list whatever f12 says
            // (`FUN_140795d90` copies f17's list alone into the impact's 0x146 f7; the f12 gate
            // for a spawn that lists none is trvd's).
            let stats = team || !spawn.stats.is_empty();
            let held_by_mob = (self.ents.spawned.get(&request.holder)).is_some_and(|s| s.mob());
            // A player's chain's spawn of f9 false drops no loot.
            let player = self
                .player_of(root_of(&self.ents, request.caster))
                .is_some();
            let lootless = (player && !held_by_mob && !loot).then_some(NO_LOOT);
            let caster = if owner {
                request.caster
            } else {
                request.holder
            };
            // The spawner's team is its caster's (`FUN_1406c22a0` fills the 0x11A's 0x0C from the
            // caster alone); without f12 a spawn keeps its own prefab's team.
            let team = team.then(|| self.ents.team(request.caster));
            // At a mob's or a player's bone, facing its heading, else at the holder, unturned
            // (`crate::mobs`'s `played`).
            let bone = spawn.bone.as_deref();
            let posed = bone.and_then(|bone| self.spawn_posed(request.holder, bone, now));
            let facing = self.yaw(request.holder);
            let (at, yaw, turn) =
                posed.map_or((at, facing, UNTURNED), |(at, y, turn)| (at, Some(y), turn));
            // A clone spawner (f13) that lists no prefab probably spawns its holder's own, as
            // the affixes' `spawn_clone_effect` does with its f16 empty.
            let holder_own = (self.ents.spawned.get(&request.holder))
                .filter(|_| spawn.prefabs.is_empty() && spawn.flags[3])
                .map(|own| vec![own.prefab.clone()]);
            let listed = holder_own.as_ref().unwrap_or(&spawn.prefabs);
            // A `Ring`'s first entry heads its holder's way (`FUN_14086c630`).
            let start = facing.unwrap_or(0.0);
            let gap = TAU / listed.len().max(1) as f32;
            // A `ThrowTarget`'s entries, one a prefab it lists at most.
            let most = listed.len();
            let throws = (spawn.throw.as_deref())
                .map(|throw| self.throws_at(blocks, throw, (request.caster, at), most, now));
            // A `Target`'s entries, at what its finder finds about the holder, in its order
            // (`FUN_14086ca40`).
            let targeted = spawn.target.as_deref().map(|target| {
                let found = finder::find(self, request.holder, &target.finder, now);
                let found = found.into_iter().filter_map(|id| self.at(id, now));
                let offset = |at: [f32; 3]| [0, 1, 2].map(|k| at[k] + target.offset[k]);
                found.map(offset).collect::<Vec<_>>()
            });
            let count = throws.as_ref().map_or(most, Vec::len);
            let count = targeted.as_ref().map_or(count, |at| at.len().min(count));
            for (place, prefab) in listed.iter().enumerate().take(count) {
                let throw = throws.as_ref().map(|throws| throws[place]);
                let marked = targeted.as_ref().map(|found| found[place]);
                // An `Arc`'s entry heads its fan's way.
                let fanned = spawn.arc.map(|arc| {
                    let step = arc.span / (count.max(2) - 1) as f32;
                    facing.unwrap_or(0.0) + (arc.start + step * place as f32).to_radians()
                });
                let yaw = throw.map_or(yaw, |(_, heading)| Some(heading));
                let yaw = fanned.or(yaw);
                let places = (&spawn.random, &spawn.ring, &spawn.arc, &spawn.launch);
                let (from, velocity) = match places {
                    (Some(random), ..) => self.thrown(at, random),
                    (None, Some(ring), ..) => ringed(at, ring, start + gap * place as f32),
                    (None, None, Some(arc), _) => {
                        let ring = Ring {
                            radius: arc.radius,
                            velocity: arc.launch,
                            offset: arc.offset,
                        };
                        ringed(at, &ring, fanned.unwrap_or(0.0))
                    }
                    // A `Basic` start velocity from its offset, zero for any other place.
                    (None, None, None, Some(launch)) => {
                        let turns = (turn, facing.unwrap_or(0.0), yaw.unwrap_or(0.0));
                        let from = [0, 1, 2].map(|k| at[k] + spawn.offset[k]);
                        (from, self.launched(launch, turns))
                    }
                    (None, None, None, None) => {
                        ([0, 1, 2].map(|k| at[k] + spawn.offset[k]), [0.0; 3])
                    }
                };
                let velocity = throw.map_or(velocity, |(launch, _)| launch);
                let yaw = marked.map_or(yaw, |_| Some(0.0));
                let (from, velocity) = marked.map_or((from, velocity), |at| (at, [0.0; 3]));
                // A `RandomInRadius`'s entry, scattered about the holder, heading 0.
                let scatter = spawn.scatter.as_deref();
                let scattered = scatter.map(|scatter| self.scattered(blocks, at, scatter));
                let (from, yaw) = scattered.map_or((from, yaw), |cell| (cell, Some(0.0)));
                // A piñata in a player's chain: a Bobble Pod's.
                if let Some(pinata) = self.pinata_of(prefab, caster) {
                    let (born, at) = ((prefab.as_str(), pinata), (from, yaw.unwrap_or(0.0)));
                    events.extend(self.pinata_born(blocks, born, caster, at, now));
                    continue;
                }
                let creature = content.prefabs.get(prefab).map(|own| own.kind);
                if creature == Some(EFFECT_KIND) {
                    debug!(prefab = %prefab, "an effect in a spawn list; not spawned");
                    continue;
                }
                if spawn.spawn_type == NPC_ZONE && creature == Some(CREATURE_KIND) {
                    let born = (from, yaw.unwrap_or(0.0), velocity);
                    let cast = (caster, request.holder);
                    events.extend(self.zone_born(blocks, (spawn, prefab), cast, born, now));
                    continue;
                }
                let own = content.prefabs.get(prefab).and_then(|own| own.team);
                let birth = EntitySpawn {
                    yaw,
                    team: Some(team.unwrap_or(own.unwrap_or(NO_TEAM))),
                    parent: Some(request.holder),
                    velocity,
                    inherit: stats.then(|| spawn.stats.clone()),
                    mods: spawn.field_14.clone(),
                    lasts: spawn.lasts,
                    mob: held_by_mob,
                    tags: lootless.iter().map(|&tag| tag.to_owned()).collect(),
                    ..EntitySpawn::new(prefab, from, caster)
                };
                events.extend(self.spawn_at(blocks, birth, now, depth));
            }
        }
        events
    }

    /// Bears the creature `prefab` from the zone spawn `spawn` cast by `caster` from `from`, at
    /// `at`, facing `yaw` and thrown at `velocity` at `now`, over `blocks`. Returns what the
    /// players are sent of its birth.
    fn zone_born(
        &mut self,
        blocks: &Blocks,
        (spawn, prefab): (&SpawnPrefabs, &str),
        (caster, from): (EntityId, EntityId),
        (at, yaw, velocity): ([f32; 3], f32, [f32; 3]),
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        // A Titan's summons count apart from the world's other mobs.
        let tower = crate::tower::TowerData::builtin();
        let cast = self.ents.spawned.get(&caster);
        let summoned = cast.is_some_and(|cast| tower.is_titan(&cast.prefab));
        // A dead Titan bears none: its live ones leave after it (Sim::summons_leave).
        let left = summoned && self.ents.dead(caster);
        let world = content.data.tuning().world;
        let most = if summoned {
            world.titan_summons
        } else {
            world.max_mobs
        };
        let held = self.mobs_held(summoned);
        let full = held >= most;
        let Some(kind) = content.data.by_prefab(prefab).filter(|_| !full && !left) else {
            debug!(
                prefab,
                full, "a zone spawn's mob the roster lacks, or past the most"
            );
            return Vec::new();
        };
        // A caster that sends its level (a tiered mob or a Titan) bears its mobs at that level, and
        // they send it too, except a ranked creature, which sends -1. Any other caster's mobs are
        // at the world's level, sent as its births are.
        let told = (self.ents.brain.get(&caster)).and_then(|mind| mind.view.level);
        let told = told.and_then(|level| u8::try_from(level).ok());
        let level = told.unwrap_or_else(|| u8::try_from(self.level).unwrap_or(u8::MAX));
        let plan = (content.mob_kinds.get(&kind)).and_then(|kind| kind.zone_plan.as_ref());
        // A boss's clone (`spawnclonemultiple`) is recognised by its prefab's or its spawn's
        // `clone` tag; any other is ordinary, and an affix's creature and a small summon go by
        // their prefab rows (mob_tiers.yaml).
        let own = content.prefabs.get(prefab).map(|own| &own.tags);
        let mut tags = (own.into_iter().flatten()).chain(&spawn.tags);
        let cloned = spawn.flags[3];
        let role = if cloned || tags.any(|tag| tag.eq_ignore_ascii_case(CLONE_TAG)) {
            MobRole::Clone
        } else {
            MobRole::Normal
        };
        let mut seed = content.mob_seed(kind, level, role).zoned(plan);
        let ranked = spawn.spawn_type == NPC_RANKED;
        if let Some(level) = told {
            seed.level = Some(if ranked { -1 } else { i32::from(level) });
        }
        // A Titan's summon wakes to take its target the tick after its activation and draws at
        // the next (crate::mobs).
        if summoned {
            seed.ai.wake = content.data.tuning().ai.summon_wake;
        }
        let yaw = if summoned && !ranked {
            SUMMON_TURNS[held % SUMMON_TURNS.len()]
        } else {
            yaw
        };
        seed.tags.extend(spawn.tags.iter().cloned());
        // f13 adds the `clone` tag (`FUN_140795d90`).
        if cloned
            && !seed
                .tags
                .iter()
                .any(|tag| tag.eq_ignore_ascii_case(CLONE_TAG))
        {
            seed.tags.push(CLONE_TAG.to_owned());
        }
        // A Titan's zone summon carries its world tags too, those of its tags a floor set names
        // (names; seen in a 103-463 capture by length: snakes, Spikebots, eyes and
        // Pinata minions; none on the ranked pistol and Sawblade).
        if summoned && !ranked {
            let levels = content.floor_sets.sets.iter().flat_map(|set| &set.levels);
            let world: Vec<&String> = levels.flat_map(|level| &level.world_tags).collect();
            let titan = self.ents.brain.get(&caster).map(|mind| &mind.view.tags);
            let tags = titan
                .into_iter()
                .flatten()
                .filter(|tag| world.contains(tag));
            seed.tags.extend(tags.cloned());
        }
        seed.owner = spawn.flags[0].then_some(caster);
        let own = seed.prefab.clone();
        seed.clamp = own.as_ref().and_then(|own| own.clamp);
        if ranked {
            self.ranked(&mut seed, &spawn.stats, caster);
        }
        // One its 0x210 refuses is born and goes at the next tick, with no death.
        // 103-463 capture: 2 pool snakes born 42.5 and 43 from the Hydrakken went 0.041
        // s on. One whose owner has left the world is not born (as an entity's).
        let owner = (own.as_deref()).zip(seed.owner);
        let refused = owner.is_some_and(|(own, owner)| !self.owner_keeps(own, owner, at, now));
        if refused
            && seed
                .owner
                .is_some_and(|owner| self.at(owner, now).is_none())
        {
            debug!(prefab, "a mob's 0x210 refused its birth");
            return Vec::new();
        }
        // A Titan's summons crowd only as their Titan does (shadow_tower.yaml's `crowding`); any
        // other caster's by their prefab's f16 ([`MobSeed::with_kind`]).
        if summoned {
            let crowding = &crate::tower::TowerData::builtin().crowding;
            let crowds = cast.is_some_and(|cast| crowding.contains(&cast.prefab));
            seed.crowds = crowds && seed.prefab.as_ref().is_some_and(|prefab| prefab.crowds);
        }
        let home = at.map(|axis| axis.floor() as i32);
        let view = self.born(blocks, &seed, at, home, yaw, now);
        // It goes where it is placed, unless that is inside the blocks; it falls from there.
        let inside = overlaps(body_box(at, seed.bounds), blocks);
        let view = MobView {
            position: if inside { view.position } else { at },
            velocity,
            from: Some(from),
            ..view
        };
        let after = |secs: f64| now.checked_add(Duration::try_from_secs_f64(secs).ok()?);
        let life = seed.prefab.as_deref().and_then(|own| life_end(own, now));
        let life = if refused { Some(now) } else { life };
        if let Some(mind) = self.ents.brain.get_mut(&view.entity) {
            mind.ai.throw(view.position, velocity);
            mind.view.from = Some(from);
            mind.remove_at = life.into_iter().chain(spawn.lasts.and_then(after)).min();
            let unhurt = (spawn.invincible > 0.0).then_some(spawn.invincible + UNHURT_HOLD);
            mind.unhurt_until = unhurt.and_then(after);
            mind.summoned = summoned;
        }
        self.zone_born.push(view.entity);
        self.birth_told(blocks, &view, (&spawn.field_14, caster), now)
    }

    /// The piñata `pinata` of the creature `prefab` thrown by `caster`, born at `at` facing `yaw`
    /// at `now` over `blocks` as a mob's ranked impact bears one ([`Sim::zone_born`]), of no owner,
    /// so that every player's hits take it.
    fn pinata_born(
        &mut self,
        blocks: &Blocks,
        (prefab, pinata): (&str, Pinata),
        caster: EntityId,
        (at, yaw): ([f32; 3], f32),
        now: Instant,
    ) -> Vec<Outgoing> {
        let born = SpawnPrefabs {
            spawn_type: NPC_RANKED,
            ..SpawnPrefabs::default()
        };
        let before = self.zone_born.len();
        let cast = (caster, caster);
        let events = self.zone_born(blocks, (&born, prefab), cast, (at, yaw, [0.0; 3]), now);
        let mob = self.zone_born.get(before).copied();
        if let Some(mind) = mob.and_then(|mob| self.ents.brain.get_mut(&mob)) {
            debug!(prefab, "a piñata born");
            self.thrown_pinatas.push(pinata.thrower);
            mind.pinata = Some(pinata);
        }
        events
    }

    /// The piñata creature `prefab` born for the player `player` at `at` facing `yaw` at `now`
    /// over `blocks`, as one they threw is ([`Sim::pinata_born`]): a reward's
    /// ([`crate::Registry::give_pinata`]). Nothing for a prefab that is no piñata.
    pub(crate) fn pinata_given(
        &mut self,
        blocks: &Blocks,
        prefab: &str,
        player: EntityId,
        (at, yaw): ([f32; 3], f32),
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(pinata) = self.pinata_of(prefab, player) else {
            debug!(prefab, "a piñata given that is no piñata; not born");
            return Vec::new();
        };
        self.pinata_born(blocks, (prefab, pinata), player, (at, yaw), now)
    }

    /// Handles a sponge's 0x1A0 on `id` at its first tick: records its position for its thrower's
    /// world to soak up ([`crate::instance::Soak`]), then removes it, as an explosion goes.
    fn soak(&mut self, id: EntityId) {
        let ents = &self.ents;
        let (Some(spawned), Some(&caster), Some(place)) = (
            ents.spawned.get(&id),
            ents.owner.get(&id),
            ents.place.get(&id),
        ) else {
            return;
        };
        let own = self.content.prefabs.get(&spawned.prefab);
        let Some(sponge) = own.and_then(|own| own.sponge.clone()) else {
            return;
        };
        let at = place.at;
        if let Some(&thrower) = ents.session.get(&root_of(ents, caster)) {
            self.soaks.push(crate::instance::Soak {
                thrower,
                at,
                sponge: *sponge,
            });
        }
        self.ents.stopped.insert(id, at);
    }

    /// Handles a pole explosion's 0x204 on `id` at its first tick: records its position for its
    /// fisher's world to check for a liquid ([`crate::fishing::Lure`]), then removes it, as the
    /// authority's removes itself either way (`FUN_1406d7790`).
    fn lure(&mut self, id: EntityId) {
        let ents = &self.ents;
        let (Some(spawned), Some(&caster), Some(place)) = (
            ents.spawned.get(&id),
            ents.owner.get(&id),
            ents.place.get(&id),
        ) else {
            return;
        };
        let own = self.content.prefabs.get(&spawned.prefab);
        if !own.is_some_and(|own| own.has(LURE_CHECK_COMPONENT)) {
            return;
        }
        let at = place.at;
        if let Some(&fisher) = ents.session.get(&root_of(ents, caster)) {
            let explosion = id;
            self.lures.push(crate::fishing::Lure {
                fisher,
                explosion,
                at,
            });
        }
        self.ents.stopped.insert(id, at);
    }

    /// Handles a net explosion's 0x7F6 on `id` at its first tick: records its position for its
    /// thrower's world to fish ([`crate::nets::NetAsk`]), then removes it, as an explosion goes.
    fn net(&mut self, id: EntityId) {
        let ents = &self.ents;
        let (Some(spawned), Some(&caster), Some(place)) = (
            ents.spawned.get(&id),
            ents.owner.get(&id),
            ents.place.get(&id),
        ) else {
            return;
        };
        let own = self.content.prefabs.get(&spawned.prefab);
        if !own.is_some_and(|own| own.has(libretrv_content::tables::NET_CATCH_COMPONENT)) {
            return;
        }
        let at = place.at;
        if let Some(&fisher) = ents.session.get(&root_of(ents, caster)) {
            self.nets.push(crate::nets::NetAsk {
                fisher,
                explosion: prefab_key(&spawned.prefab),
                at,
            });
        }
        self.ents.stopped.insert(id, at);
    }

    /// Returns the piñata that the creature `prefab` cast by `caster` is: its first tag the rule
    /// names, its thrower being the player at its chain's root, and its reach its 0x4E f19. `None`
    /// for any other prefab, or one in a mob's chain.
    fn pinata_of(&self, prefab: &str, caster: EntityId) -> Option<Pinata> {
        let own = self.content.prefabs.get(prefab);
        let own = own.filter(|own| own.kind == CREATURE_KIND)?;
        let tag = self.content.lootboxes.pinata_tag(&own.tags)?.to_owned();
        let hatted = own.tags.contains(&format!("{tag}_hat"));
        let thrower = *self.ents.session.get(&root_of(&self.ents, caster))?;
        Some(Pinata {
            thrower,
            tag,
            hatted,
            reach: own.loot.map(|loot| loot.reach),
        })
    }

    /// Sets up `seed` for a creature a mob's ranked impact bears (the meaning of rank -1 is
    /// unknown). It takes its own 0x0E's MaxHealth and MovementSpeed (one of 0 or less never
    /// walks). It takes the stats `listed` from `caster`'s sheet, which its birth sends. 103-463
    /// capture: the Moon Pistol's and the Sawblade's creatures sent her PhysicalDamage,
    /// SpellDamage, and stats 12, 45 and 46.
    fn ranked(&self, seed: &mut MobSeed, listed: &[i64], caster: EntityId) {
        let own = seed.prefab.as_ref().and_then(|own| own.stats.clone());
        let own = own.unwrap_or_default();
        let mut values: [f32; STAT_COUNT] = std::array::from_fn(|stat| seed.stats.stat(stat));
        if let Some(&most) = own.get(MAX_HEALTH).filter(|most| **most > 0.0) {
            (seed.max_health, values[MAX_HEALTH]) = (f64::from(most), most);
        }
        if let Some(&speed) = own.get(MOVEMENT_SPEED) {
            seed.ai = seed.ai.at_speed(speed);
            seed.walks &= speed > 0.0;
        }
        seed.ranked = true;
        let from = self.combat_stats(caster).unwrap_or(seed.stats);
        for (stat, value) in values.iter_mut().enumerate() {
            if i64::try_from(stat).is_ok_and(|id| listed.contains(&id)) {
                *value = from.stat(stat);
                seed.told.insert(stat);
            }
        }
        seed.stats = crate::combat::CombatStats::from_values(values);
    }

    /// Whether 0x210's check keeps `prefab` at `at`, by the mob or player `owner` at `now`
    /// ([`libretrv_content::tables::OwnerCheck`]). It checks the class against a player's, by a
    /// client's number alone (a mob chain's class, unset in every Titan's, stays unread).
    fn owner_keeps(&self, prefab: &Prefab, owner: EntityId, at: [f32; 3], now: Instant) -> bool {
        let Some(check) = prefab.owner_check else {
            return true;
        };
        let Some(there) = self.at(owner, now) else {
            return false;
        };
        let far = check.range > 0.0 && crate::mobs::distance_3d(at, there) > check.range;
        let own = self.class_number(owner);
        let other = check
            .class
            .is_some_and(|class| own.is_some_and(|own| own != class));
        !far && !other && !(check.with_owner && self.ents.dead(owner))
    }

    /// Whether the ability entity `id`, a holder of 0x210's class check cast by a player, fails
    /// it at `now`.
    fn owner_fails(&self, id: EntityId, now: Instant) -> bool {
        let ents = &self.ents;
        let (Some(spawned), Some(&owner)) = (ents.spawned.get(&id), ents.owner.get(&id)) else {
            return false;
        };
        if !ents.session.contains_key(&owner) {
            return false;
        }
        let Some(prefab) = self.content.prefabs.get(&spawned.prefab) else {
            return false;
        };
        if prefab.owner_check.is_none_or(|check| check.class.is_none()) {
            return false;
        }
        let at = self.at(id, now).unwrap_or_default();
        !self.owner_keeps(prefab, owner, at, now)
    }

    /// Returns where an entry of a `RandomInRadius` place of `scatter` around `at` goes over
    /// `blocks` (`FUN_14086d420`, `FUN_140905ef0`, `FUN_140583a70`): out of a solid cell, into the
    /// first free cell above it (as off the moon altar's dais).
    fn scattered(&mut self, blocks: &Blocks, at: [f32; 3], scatter: &Scatter) -> [f32; 3] {
        let [low, high] = scatter.radius.map(|r| r * r);
        let radius = (self.dice.unit() * (high - low) + low).sqrt();
        let (sin, cos) = (TAU * self.dice.unit()).sin_cos();
        let off = if low < high { radius } else { 0.0 };
        let offset = [sin * off, 0.0, cos * off];
        let [x, mut y, z] = [0, 1, 2].map(|k| (at[k] + offset[k]).floor() as i32);
        while blocks.solid([x, y, z]) && y < COLUMN_HEIGHT {
            y += 1;
        }
        let below = (1..y).rev().find(|&below| blocks.solid([x, below, z]));
        if let Some(floor) = below.filter(|_| scatter.drops) {
            y = floor + 1;
        }
        [x as f32 + 0.5, y as f32, z as f32 + 0.5]
    }

    /// Where a spawn of the `RandomVelocity` place `random` starts from `at`, and its velocity:
    /// the yaw turns its velocity's ahead (+z) as a facing does.
    fn thrown(&mut self, at: [f32; 3], random: &RandomVelocity) -> ([f32; 3], [f32; 3]) {
        let mut draw = |[low, high]: [f32; 2]| low + (high - low) * self.dice.unit();
        let (sin, cos) = draw(random.yaw).to_radians().sin_cos();
        let factor = draw(random.factor);
        let [x, y, z] = random.velocity;
        let velocity = [x * cos + z * sin, y, z * cos - x * sin].map(|axis| axis * factor);
        ([0, 1, 2].map(|k| at[k] + random.offset[k]), velocity)
    }

    /// The launches and headings of `throw`'s entries from `from` at the brain target of `caster`
    /// at `now` over `blocks`, `most` at most (`FUN_14086cc20`): none without a
    /// target.
    fn throws_at(
        &mut self,
        blocks: &Blocks,
        throw: &ThrowTarget,
        (caster, from): (EntityId, [f32; 3]),
        most: usize,
        now: Instant,
    ) -> Vec<([f32; 3], f32)> {
        let mind = self.ents.brain.get(&caster);
        let target = mind.and_then(|mind| mind.ai.target());
        let Some((aim, moving)) = target.and_then(|target| self.aim_at(target, now)) else {
            return Vec::new();
        };
        let lobs = lob::lobs(from, aim, moving, throw.speed, throw.gravity);
        let picked = lob::pick(blocks, from, &lobs, (throw.speed, throw.gravity), throw.arc);
        // None picked, any of them; none at all, between straight up and the line.
        let way = if let Some((_, _, way)) = picked {
            way
        } else if let Some(last) = lobs.len().checked_sub(1) {
            let any = (self.dice.unit() * lobs.len() as f32) as usize;
            lobs[any.min(last)].2
        } else {
            let [low, high] = OUT_OF_REACH;
            let r = low + (high - low) * self.dice.unit();
            let (d, l) = ([0, 1, 2].map(|k| aim[k] - from[k]), distance(aim, from));
            unit([r * d[0], l + r * (d[1] - l), r * d[2]]).unwrap_or([0.0, 1.0, 0.0])
        };
        let launch = BoneLaunch {
            velocity: way.map(|k| k * throw.speed),
            factor: throw.factor,
            yaw: throw.yaw,
            level: false,
        };
        let entries = usize::try_from(throw.entries).unwrap_or(0).min(most);
        let heading = way[0].atan2(way[2]);
        (0..entries)
            .map(|_| (self.launched(&launch, (UNTURNED, 0.0, 0.0)), heading))
            .collect()
    }

    /// The velocity `launch` gives a spawn at a bone of the turn `turn` in its holder's frame, its
    /// holder facing `facing`, the bone heading `heading`: its factor and yaw drawn
    /// with the instance's dice.
    fn launched(
        &mut self,
        launch: &BoneLaunch,
        (turn, facing, heading): ([f32; 4], f32, f32),
    ) -> [f32; 3] {
        let mut draw = |[low, high]: [f32; 2]| low + (high - low) * self.dice.unit();
        let factor = draw(launch.factor);
        let yaw = draw(launch.yaw).to_radians();
        let velocity = launch.velocity.map(|axis| axis * factor);
        if launch.level {
            cells::turned(velocity, heading + yaw)
        } else {
            cells::turned(rotate(turn, velocity), facing + yaw)
        }
    }

    /// Spawns `spawn` at `now` over `blocks`, `depth` spawns deep.
    pub(crate) fn spawn_at(
        &mut self,
        blocks: &Blocks,
        spawn: EntitySpawn,
        now: Instant,
        depth: u8,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let Some(prefab) = content.prefabs.get(&spawn.prefab) else {
            debug!(prefab = %spawn.prefab, "an ability entity the content does not hold; not spawned");
            return Vec::new();
        };
        let traps = self.ents.spawned.values().filter(|s| s.trap).count();
        let held = if spawn.trap {
            traps
        } else {
            self.ents.owner.len().saturating_sub(traps)
        };
        if depth > MAX_SPAWN_DEPTH || held >= MAX_ENTITIES {
            debug!(prefab = %spawn.prefab, depth, "too many ability entities; not spawned");
            return Vec::new();
        }
        // A mob's or a player's holder of 0x210 goes at its birth as its check says.
        let mob = self.ents.of_mob(&spawn);
        let player = self.ents.session.contains_key(&spawn.caster);
        if (mob || player) && !self.owner_keeps(prefab, spawn.caster, spawn.position, now) {
            debug!(prefab = %spawn.prefab, "a 0x210 refused its birth");
            return Vec::new();
        }
        if prefab.is_minion() {
            return self.spawn_minion(blocks, spawn, prefab, now, depth);
        }
        // What may carry its id + 1 as a source (a projectile's hits and a holder's birth effects)
        // takes that id along with its own, so that the source names no entity. A mob's bullet
        // never names it and takes one id (`Sim::mob_shot`).
        let spare = prefab.projectile.is_some() || prefab.at_spawn.is_some();
        let id = if spare && spawn.swing.is_none() {
            self.ids.next_with_spare()
        } else {
            self.ids.next()
        };
        let team = spawn.team.unwrap_or_else(|| self.ents.team(spawn.caster));
        // A minion's cast keeps the minion's stats from its birth, which its hits use once the
        // minion is gone (`Sim::dealer_of`). None of them is listed, so none is sent.
        let minions = self.ents.minion.contains_key(&spawn.caster);
        let listed = spawn.inherit.clone().or_else(|| minions.then(Vec::new));
        let inherited = listed.and_then(|listed| {
            let stats = self.combat_stats(spawn.caster)?;
            Some(InheritedStats {
                values: Box::new(std::array::from_fn(|stat| stats.stat(stat))),
                listed,
                whole: prefab.stats.is_none(),
            })
        });
        let told: Vec<SessionId> = if spawn.untold {
            Vec::new()
        } else {
            self.told_of_cast(spawn.caster)
        };
        let sheet = prefab.is_body().then(|| minion::sheet_of(prefab));
        let birth = Birth::Ability {
            prefab,
            spawn: &spawn,
            stats: inherited.clone(),
            sheet,
            told: told.clone(),
            born: now,
            held: mob
                .then(|| held_end(prefab, &content.prefabs, now))
                .flatten(),
        };
        self.ents.spawn(id, birth);
        // A town portal's spawn opens its portal at the next tick (crate::town_portal).
        if let Some(seconds) = prefab.town_portal {
            let (owner, at) = (spawn.caster, spawn.position);
            (self.town_portals).push(crate::town_portal::PortalDue {
                spawn: id,
                owner,
                at,
                seconds,
            });
        }
        let hides = self.ents.hide.get(&id).copied();
        // A fuse on the mob side shows its prefab's team.
        let team = (prefab.team.filter(|_| self.ents.sided.contains_key(&id))).unwrap_or(team);
        // The flight's life when it flies, as `Entities::spawn` clamped it.
        let life = self.ents.projectile.get(&id).map(|flight| flight.life);
        let flies = life.is_some();
        let (later, spawns) = match spawn.hit {
            ShotHit::Full => self.birth_effects(blocks, (id, spawn.caster), prefab, (now, depth)),
            ShotHit::DamageOnly => (Vec::new(), Vec::new()),
        };
        // A mob's bullet and shot and a minion's take a number of their own.
        let numbered = spawn.swing.is_some()
            || (flies && (spawn.shot || self.ents.minion.contains_key(&spawn.caster)));
        let draw = spawn.draw.or(numbered.then(|| bullet_number(id)));
        let event = match draw {
            Some(draw) => WorldEvent::BulletFired {
                bullet: id,
                owner: spawn.caster,
                team,
                draw,
                prefab: prefab.path.clone(),
                origin: spawn.position,
                velocity: spawn.velocity,
                gravity: spawn.gravity,
                yaw: spawn.yaw.unwrap_or(0.0),
                pitch: spawn.pitch,
                life: Duration::try_from_secs_f32(life.unwrap_or(0.0)).unwrap_or_default(),
                mask: spawn.mask.filter(|&mask| mask != SHOT_MASK),
                start: now,
                aim: spawn.aim,
                returner: (self.ents.projectile.get(&id).and_then(ReturnerSpawn::of)).map(Box::new),
                flies,
                unpredicted: spawn.unpredicted,
            },
            None => WorldEvent::AbilityEntitySpawned(Box::new(AbilityEntityView {
                entity: id,
                prefab: prefab.path.clone(),
                position: spawn.position,
                yaw: spawn.yaw,
                turn: spawn.turn,
                whole: spawn.rotation,
                caster: spawn.caster,
                team,
                parent: spawn.parent,
                flies,
                velocity: Some(spawn.velocity).filter(|v| *v != [0.0; 3]),
                start: now,
                scale: spawn.scale,
                mask: spawn.mask,
                life: spawn.life,
                trap: spawn.trap,
                gravity: (spawn.gravity).filter(|&g| spawn.trap && Some(g) != prefab.gravity),
                stats: inherited.filter(|stats| !stats.listed.is_empty()),
                health: sheet.map(|sheet| f64::from(sheet[2])),
                effects: self.held_from_birth(id),
                fishing: spawn.fishing,
            })),
        };
        debug!(entity = %id, prefab = %prefab.path, "ability entity spawned");
        self.keep_birth(id, &event);
        let mut events: Vec<Outgoing> = told
            .iter()
            .map(|&to| Outgoing::new(to, event.clone()))
            .collect();
        if let Some((on, hide)) = hides {
            events.extend(self.tell_hidden(on, hide.slot));
        }
        events.extend(self.cap(id, prefab));
        events.extend(later);
        events.extend(self.run_spawns_at(blocks, spawns, now, depth + 1));
        // A projectile's first sweep, at its birth.
        if flies {
            events.extend(self.fly(blocks, id, now, depth));
        }
        events
    }

    /// Applies the effects at spawn (0x140) of the new entity `id` of `prefab`, cast by `caster`,
    /// `depth` spawns deep, over `blocks`.
    fn birth_effects(
        &mut self,
        blocks: &Blocks,
        (id, caster): (EntityId, EntityId),
        prefab: &Prefab,
        (now, depth): (Instant, u8),
    ) -> (Vec<Outgoing>, Vec<SpawnRequest>) {
        let Some(at_spawn) = &prefab.at_spawn else {
            return (Vec::new(), Vec::new());
        };
        // A prefab whose world's owner runs its effects at spawn (a cave's trap cloud,
        // crate::geode::clouds): noted for it, nothing applied.
        let held = &self.effects.held_births;
        if held
            .iter()
            .any(|path| path.eq_ignore_ascii_case(&prefab.path))
        {
            self.effects.born_held.push(id);
            return (Vec::new(), Vec::new());
        }
        // Its id + 1 (the lava converter's), drawn together with its own
        // id.
        let source = spare_of(id);
        let mut events = Vec::new();
        let mut spawns = Vec::new();
        let content = Arc::clone(&self.content);
        for path in spawn_effects(at_spawn, false) {
            let listed = content.prefabs.get(path);
            let entity = listed.filter(|listed| {
                let effect = listed.effect.is_some() || listed.sets_removal.is_some();
                !effect && listed.kind != CREATURE_KIND
            });
            if let (Some(entity), Some(at)) = (entity, self.at(id, now)) {
                let held = self.ents.spawned.get(&id);
                let mob = held.is_some_and(|held| held.mob());
                let birth = EntitySpawn {
                    yaw: self.yaw(id),
                    team: Some(self.ents.team(id)),
                    parent: Some(id),
                    trap: held.is_some_and(|held| held.trap),
                    mob,
                    untold: mob,
                    ..EntitySpawn::new(&entity.path, at, caster)
                };
                events.extend(self.spawn_at(blocks, birth, now, depth + 1));
                continue;
            }
            let application = self.apply((id, caster, source), path, Via::Applier, now);
            // Its own adds go in its spawn, and its scales' starts with them, in its prefab's shape
            // (crate::effects's `scale`).
            events.extend(application.events.into_iter().filter(|out| {
                !matches!(
                    out.event,
                    WorldEvent::EffectAdded { holder, .. }
                        | WorldEvent::EffectRefreshed { holder, .. }
                        | WorldEvent::Reshaped { entity: holder, .. }
                        if holder == id
                )
            }));
            spawns.extend(application.spawns);
        }
        (events, spawns)
    }

    /// Returns the effects the entity `id` holds, as its spawn carries them. There's no 0x108: the
    /// boomerang catches' explosions spawn with no 0x102, their 0x108s showing nothing. The
    /// exception, on the entity of a mob's chain, is one that shows something (`effects::shows`).
    /// That's a guess from a twin, the lava converter's: the Daughter's geysers.
    fn held_from_birth(&self, id: EntityId) -> Vec<BirthEffect> {
        let mob = self
            .ents
            .spawned
            .get(&id)
            .is_some_and(|spawned| spawned.mob());
        let shows = |path: &str| self.content.prefabs.get(path).is_some_and(shows);
        self.effects
            .on(id)
            .filter(|effect| {
                let pulse = effect.component == PULSE_COMPONENT;
                effect.told && (!pulse || (mob && shows(&effect.prefab)))
            })
            .map(|effect| BirthEffect {
                effect: effect.id,
                map: effect.map,
                prefab: effect.prefab.clone(),
                component: effect.component,
                source: effect.source,
                caster: effect.caster,
                team: self.ents.team(effect.caster),
                from: id,
                start: effect.start,
                transient: effect.transient,
                next_tick: effect.state.next_tick,
            })
            .collect()
    }

    /// Removes the cast entity `id` (rule 4 of `entities.rs`); never a mob, a player, a prop or an
    /// ally (`Sim::remove_mob`, `Sim::take_player`, `Sim::remove_prop`, `Sim::ally_gone`).
    pub(crate) fn despawn(&mut self, id: EntityId) -> Vec<Outgoing> {
        debug_assert!(
            !(self.ents.brain.contains_key(&id)
                || self.ents.session.contains_key(&id)
                || self.ents.prop.contains_key(&id)
                || self.ents.ally.contains_key(&id)),
            "{id} is a mob, a player, a prop or an ally: its kind's door removes it"
        );
        let Some(gone) = self.ents.despawn(id) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        if gone.held {
            events = self.drop_effects_of(id);
        }
        if let Some(marker) = gone.landing {
            events.extend(self.despawn(marker));
        }
        trace!(entity = %id, "ability entity gone");
        let event = WorldEvent::AbilityEntityGone {
            entity: id,
            position: gone.at,
        };
        events.extend(self.to_told(&gone.told, &event));
        if let Some((on, hide)) = gone.hide {
            events.extend(self.tell_hidden(on, hide.slot));
        }
        events
    }

    /// Addresses `event` about `entity` to the players who see it: those sent its birth, for a cast
    /// entity (minions included), otherwise every player present.
    pub(crate) fn to_viewers(&self, entity: EntityId, event: &WorldEvent) -> Vec<Outgoing> {
        match self.ents.told.get(&entity) {
            Some(told) => self.to_told(told, event),
            None => self.to_all(event),
        }
    }

    /// Addresses `event` to the players of `told` (those who were sent an entity's birth) who are
    /// still present.
    fn to_told(&self, told: &[SessionId], event: &WorldEvent) -> Vec<Outgoing> {
        told.iter()
            .copied()
            .filter(|&session| self.players.contains_key(&session))
            .map(|to| Outgoing::new(to, event.clone()))
            .collect()
    }
}

/// Returns a mob's or a minion's bullet's field 7: a number for the bullet `id` alone, below 2^63
/// as the official ones were (one per bullet, and the
/// chloromancer capture's plant bullets; the numbering is ours).
fn bullet_number(id: EntityId) -> u64 {
    id.0.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 1
}

/// Returns where a spawn of the `Ring` place `ring` around `at` goes on its way out at `angle`, and
/// its velocity.
fn ringed(at: [f32; 3], ring: &Ring, angle: f32) -> ([f32; 3], [f32; 3]) {
    let out = cells::turned([0.0, 0.0, ring.radius], angle);
    let from = [0, 1, 2].map(|axis| at[axis] + out[axis] + ring.offset[axis]);
    (from, cells::turned(ring.velocity, angle))
}

/// Returns the velocity along `flight`'s way that takes it from where it is `elapsed` seconds after
/// its birth to `rest` within a tick, capped at its own speed (a mob bullet's, in its hit's frame,
/// the cap is ours).
fn stop_velocity(flight: &Flight, elapsed: f32, rest: [f32; 3]) -> [f32; 3] {
    let here = flight.at(elapsed);
    let square: f32 = flight.velocity.iter().map(|axis| axis * axis).sum();
    if square <= f32::EPSILON {
        return [0.0; 3];
    }
    let along: f32 = (0..3)
        .map(|axis| flight.velocity[axis] * (rest[axis] - here[axis]))
        .sum();
    let share = (along / square / crate::mobs::TICK.as_secs_f32()).clamp(0.0, 1.0);
    flight.velocity.map(|axis| axis * share)
}

/// The id after `id`, drawn with it and given to nothing (`EntityIds::next_with_spare`): the
/// source of a projectile's hits' effects and of an entity's birth effects.
fn spare_of(id: EntityId) -> Option<i64> {
    i64::try_from(id.0.saturating_add(1)).ok()
}

fn lerp(a: [f32; 3], b: [f32; 3], along: f32) -> [f32; 3] {
    [0, 1, 2].map(|axis| a[axis] + (b[axis] - a[axis]) * along)
}

pub(crate) fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// `way` made one block long; `None` for one of no length or not finite.
pub(crate) fn unit(way: [f32; 3]) -> Option<[f32; 3]> {
    let length = distance([0.0; 3], way);
    (length.is_finite() && length > f32::EPSILON).then(|| way.map(|axis| axis / length))
}

/// Returns `aim` plus `by` times the up vector of its own frame, normalised to one block: turned up
/// by atan `by`, keeping its yaw (`FUN_1407aa350`, and a launcher's `FUN_14065a440`). `None` for an
/// aim of zero length. A straight up or down aim has no frame and stays as it is.
fn lifted(aim: [f32; 3], by: f32) -> Option<[f32; 3]> {
    let way = unit(aim)?;
    // The world's up less its part along the aim.
    let Some(up) = unit([-way[1] * way[0], 1.0 - way[1] * way[1], -way[1] * way[2]]) else {
        return Some(way);
    };
    unit([0, 1, 2].map(|axis| way[axis] + by * up[axis]))
}

/// Where along a step (0 to 1) a `gap` that is convex along it and above 0 at its start first
/// reaches 0; `None` when it never does. Its least is found by thirds and the first touch before
/// it by halves ([`SEARCH_HALVINGS`]).
fn first_touch(gap: impl Fn(f32) -> f32) -> Option<f32> {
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
    if gap(nearest) > 0.0 {
        return None;
    }
    let (mut free, mut touching) = (0.0f32, nearest);
    for _ in 0..SEARCH_HALVINGS {
        let middle = (free + touching) / 2.0;
        if gap(middle) <= 0.0 {
            touching = middle;
        } else {
            free = middle;
        }
    }
    Some(touching)
}

/// Returns the rotation (x, y, z, w) of a spawn facing `yaw` and turned by its spawner's `turn`
/// (0x146 f8, Euler degrees). The yaw is about the up axis, then the turn in the spawn's own
/// frame about x, then y, then z. That order is a guess: with [90, 0, 0] the Blessing spear's
/// model hangs point down whatever the facing (`FUN_14020e110`, `FUN_14079a9c0`).
#[must_use]
pub fn spawn_rotation(yaw: Option<f32>, turn: [f32; 3]) -> Option<[f32; 4]> {
    let about = |axis: usize, angle: f32| {
        let (sin, cos) = (angle / 2.0).sin_cos();
        let mut q = [0.0, 0.0, 0.0, cos];
        q[axis] = sin;
        q
    };
    let facing = yaw.map(|yaw| about(1, yaw));
    if turn == [0.0; 3] {
        return facing;
    }
    let turns = [0, 1, 2].map(|axis| about(axis, turn[axis].to_radians()));
    Some(
        turns
            .into_iter()
            .fold(facing.unwrap_or([0.0, 0.0, 0.0, 1.0]), product),
    )
}

/// The rotation an impact of `projectile`, which faced `yaw`, is set to whole at a contact of
/// `normal` (`FUN_140784670`). With 0xAE f15 it is the projectile's own. With f24 alone it is the
/// shortest turn of +z onto the normal (`FUN_1409064d0`). `None` for neither, or for f24 without a
/// normal, at the end of its life, where the exe's turn of a zero normal is no rotation. trvd
/// keeps a projectile's facing as its yaw alone.
fn impact_rotation(
    projectile: &Projectile,
    yaw: Option<f32>,
    normal: [f32; 3],
) -> Option<[f32; 4]> {
    if projectile.impact_copies_facing {
        return spawn_rotation(Some(yaw.unwrap_or(0.0)), [0.0; 3]);
    }
    let length = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
    if !projectile.impact_faces_normal || length < 1e-6 {
        return None;
    }
    let [x, y, z] = normal.map(|axis| axis / length);
    // From +z onto the normal: the axis +z * n, half the angle; about y for one facing -z.
    if z < -1.0 + 1e-6 {
        return Some([0.0, 1.0, 0.0, 0.0]);
    }
    let (axis, w) = ([-y, x, 0.0], 1.0 + z);
    let size = (axis[0] * axis[0] + axis[1] * axis[1] + w * w).sqrt();
    Some([axis[0] / size, axis[1] / size, 0.0, w / size])
}

/// The Hamilton product `a` then `b` of two quaternions (x, y, z, w): `b` turned in `a`'s frame.
fn product(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    [
        aw * bx + bw * ax + ay * bz - az * by,
        aw * by + bw * ay + az * bx - ax * bz,
        aw * bz + bw * az + ax * by - ay * bx,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

/// The yaw of `velocity` (0 faces +z, growing towards +x), as [`crate::mobs::yaw_to`]'s.
fn yaw_of(velocity: [f32; 3]) -> f32 {
    velocity[0].atan2(velocity[2])
}

/// The pitch of `velocity` about the facing's left, as a 0xAE of f14 turns its projectile at each
/// step: `-asin(vy / |v|)`, so that a rising flight's nose is up (`FUN_140786630`); 0 for no
/// velocity.
pub(crate) fn pitch_of(velocity: [f32; 3]) -> f32 {
    let speed = velocity.iter().map(|axis| axis * axis).sum::<f32>().sqrt();
    if speed <= 0.0 {
        return 0.0;
    }
    -(velocity[1] / speed).clamp(-1.0, 1.0).asin()
}

/// Returns the yaw that a shot's bullet leaving at `velocity` faces: its shooter's `facing`, or its
/// flight's direction when it `faces_flight` (0xAE f14, `FUN_14078e3e0`).
fn shot_yaw(faces_flight: bool, facing: f32, velocity: [f32; 3]) -> f32 {
    if faces_flight {
        yaw_of(velocity)
    } else {
        facing
    }
}

#[cfg(test)]
mod tests;
