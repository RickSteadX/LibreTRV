//! An instance's ability entities: its bullets and what the abilities spawn, icicles,
//! explosions and impact entities, flown, swept, hit and removed at the tick. Only the authority
//! spawns impact entities and lands hits (FACT), so the sim's entity stores (`entities.rs`) are
//! troved's copy of what it holds, one per instance, with ids from the registry's counter
//! ([`crate::EntityIds`]). 0x1B0's target finder is [`finder`]; a 0x16E's release, `summon`; a
//! creature an ability spawns, a minion ([`MinionView`]), `minion`; a turret minion's brain,
//! `turret`; a walking minion's, `walker`, whose uses `uses` runs, as it runs a mob's.
//!
//! An entity is born from a prefab of [`trove_content::tables::Prefabs`], and its components say
//! what it does. A 0xAE projectile flies under its gravity, swept in 1/30 s steps up to a tick
//! ahead as the client sweeps it ([`sweep`]): a ray and a point probe against the bodies of
//! hostile live entities, and of its friends when its 0xAE f17 heals, and a walk of the blocks it
//! crosses, their contacts handled in order until one stops it (`contact`). It rests there, an
//! impact at its contact born there too (FACT `FUN_140784670`), and is gone at the next tick; one
//! that flies its life out goes, its impact spawned only with 0xAE f20; one that falls below
//! y −10 goes with none. A 0xB2 explosion hits once at the next tick, nearest first, at most f5,
//! then wears the blocks of its shape by the exe's falloff (`Sim::blast_blocks`, `cells`), and
//! goes a tick later, but a mob's chain's of f4 0 stays (FACT; Shadow Titans L9). A 0x142 removes
//! its entity after f0 seconds, but one that neither flies nor blasts goes at its spawner's f8
//! where that is set, else a mob's chain's at the end of the last finite timed thing its 0x140
//! puts on it (`held_end`; Shadow Titans T5). A 0x140 makes the entity an effect holder that
//! applies its lists to itself, an inline `spawneffectseffect` as the 0x5C it is, flags and all
//! (bard step BD6), an ability entity in f1 born at it (FACT `FUN_1406be050`; Shadow Titans step
//! DN1), in a mob's chain told to no one, its hits kept (OBSERVED 103-463 capture 2026-11-14:
//! none of the Dreadnought's 24 salvo bursts was told; its hit FACT data, none seen in 2 chances;
//! step T5). A fuse ([`Prefab::is_fuse`]) stands where its projectile
//! rests with its prefab's health and stats, its 0x13C's effect ends it, cast by no one, nothing
//! else hits it (ours), its 0x12C spawns what follows at the next tick, and it goes a tick after
//! that, as a dead minion does (OBSERVED, docs/research/strikes.md section 8). So does any body
//! ([`Prefab::is_body`]), one with no 0x13C killed by a drain or a hit dealt by no one alone, its
//! 0x142 no death (ours; the bard's step BD4). One on the mob side
//! ([`Prefab::on_mob_side`]) that a player's chain casts shows its prefab's team and is a side of
//! its own: every player's chain takes it, its thrower's and their minions' too, no mob's or
//! trap's, each hit within its 0x02 clamp, and its death is no kill (ours, INFERRED from the
//! Dracolyte's idols' team 2; dracolyte step DR8). A minion is activated at its first tick, and a
//! turret or a walker acts from the next; a state a minion plays fires its text keys. Any other
//! entity stands until it is removed, or falls first when a spawn threw it.
//!
//! A 0x22A flies as a 0xAE and turns back once (`Flight::turn`): past its s1.f0 blocks from its
//! start, or at what its f11 turns on (`contact`), then flies straight at where its owner's body
//! was at that moment, and its owner's body stops it. A shot writes its f11, 0x40F.
//! Its 0x140 may hold an aura, a 0x108 of its own shape, and its impact 0x108s whose `IsOwner`
//! finder puts buffs on its owner within reach ([`crate::effects`], [`finder`]): a catch.
//!
//! What a spawn threw with no flight of its own falls and rests, and a 0x244 and a 0x158 pulse
//! about it (`beam`). A 0x162 goes at any entity's birth (`minion`'s module docs).
//!
//! `Instance::fire` fires a shot's bullet: the shooter's 0xBA f8 prefabs in turn by the shot's
//! number in its hold (FACT `FUN_14078d6f0`; each Begin starts again, ours), at the direction × f0
//! × stat 27 for f1 seconds, its mask 0x40F and its pierce from f17 and f18, facing the shooter's
//! yaw or, with 0xAE f14, its flight (FACT `FUN_14078e3e0`), from the client's origin unless that
//! is far from the owner (`ORIGIN_REACH`). A charged shooter's (0xBE) is its tier's bullet at the
//! tier's f2 × stat 27 for that bullet's own life, its mask 0x40F with f13 else 1 and its pierce
//! from f11 and f12, as a shot's (FACT `FUN_140642460`). A throw's (0x72) is f0 from the class's
//! throw bone as its client throws it (`Sim::throw_origin`) at f1 along the aim lifted by
//! `THROW_LIFT`, under f2's gravity, with its projectile's own life and pierce and f24's mask or
//! its own (FACT `FUN_1407a9b70`, `FUN_1407aa350`). A launcher's (0x222) is f1 from the client's
//! origin unless that is far from the stand-in (`LAUNCH_REACH`), at f3 along the aim lifted by f11,
//! under f4's gravity, for f16 when above 0, its mask 0x40F (FACT `FUN_140659d10`, `FUN_14065a440`;
//! no stat 27). `FIRE_SPACING` caps a player at three shots per 0.1 s of arrivals, a fan's or a
//! multishot's volley one (`Sim::fire_volley`). A
//! `ShotHit::DamageOnly` shot deals its damage alone (abilities plan step 8), a mob's its swing
//! (`Sim::mob_shot`); a trap's ([`crate::traps`]) hits as a trap, rolling nothing, in the effect
//! form of no source, a blast of it in the direct form in its own name, and its stop on a block is
//! told as a mob's bullet's (OBSERVED: a removal alone on a player); its impact is a trap's, of its
//! team. `Instance::run_spawns` spawns a 0x11A's prefabs but an effect prefab (`EFFECT_KIND`) at
//! its holder, a `Basic` place's offset from there (FACT `FUN_14086bfc0`), its flags handing on
//! the caster, the team and the stats (INFERRED), a player's chain's minion of f9 false born with
//! `noloot` (FACT f9's help text; the Solarion's step SO9), or from a `RandomVelocity` place
//! throws them from its offset at its velocity turned by a yaw and times a factor, each drawn in
//! its range with the instance's dice (INFERRED, one seed of S1's Mini Bloom), or from a `Ring` place sets
//! them evenly round its holder's heading (FACT `FUN_14086c630`), each at f0 from the holder, f2
//! from there, at f1 turned as its way out (OBSERVED, every group of the new capture); an item's
//! cast is its player's (ours). A zone spawn's creature ([`NPC_ZONE`]) is a mob instead: the
//! roster's of its prefab at the world's level, a Titan's at the level the Titan tells, as it tells
//! it too (Shadow Tower step T7B), of Normal rank (INFERRED), its spawn's f18 tags added, its
//! caster its owner (f3), unhurt for f11 and `UNHURT_HOLD` more, gone at f8 or its 0x142, the f14
//! on it cast by the caster, within the world's `max_mobs` (Shadow Titans step S3b), naming the
//! spawner's holder as where it came from ([`MobView::from`]); a Titan's wakes after tuning.yaml's
//! `ai.summon_wake_ms`, faces one of `SUMMON_TURNS`, not its place's heading (B5), and carries
//! the Titan's world tags (T4); so is a
//! zone impact's (0x146 f1 2), born where its projectile rests, its caster's (HK5), from its
//! caster, and a mob's
//! chain's ranked one's (f1 1), of its own 0x0E's MaxHealth and MovementSpeed (one of
//! 0 never walking, home neither: [`MobSeed::ranked`]) and its caster's f7 stats (LU1), its
//! 0x140's inline 0x11A applied at its birth (LU2,
//! [`RANKED_INLINE_CLASS`]), with no world tags. A mob's or a player's 0x210 holder is not born
//! out of its owner's check (`Sim::owner_keeps`), but a mob whose owner is in the world, which is
//! born and goes at the next tick (T4), nor is a dead Titan's summon (LU1; B5: its live ones
//! leave after it, `Sim::summons_leave`); a player's holder with a class goes, as at the end of
//! its life, at the first tick its owner fails the check, of another class the client numbers or
//! with f3 dead (`Sim::owner_fails`; INFERRED the moments of the exe's further listener, the
//! Dracolyte's step DR9).
//! Spawn chains stop at `MAX_SPAWN_DEPTH`, an instance at `MAX_ENTITIES`, the traps' entities
//! counted apart. A `Bone` place's launch throws its spawns at f0 times a factor, turned by the
//! bone's world turn, or with its f2 by the heading alone, then by a yaw about the up axis, each
//! drawn anew (FACT `FUN_14086d570`), and a zone spawn's mob is born where its place stands, out of
//! the blocks, falling at that velocity as a walker is thrown (Shadow Titans step WP4). A
//! `ThrowTarget` place throws from its bone, else its holder's throw bone, at its caster's brain
//! target: the lob at f0 under f1 to the target's box centre, led by its velocity, that its f6
//! takes (`traps::lob`), else any lob, else a line between straight up and the target; each entry,
//! one a listed prefab at most, leaves at it as a `Bone` launch does, heading along it, and flies
//! at its own gravity (FACT `FUN_14086cc20`; Shadow Titans step HK2). An `Arc` place fans its
//! list before its holder, entry i of n at f0 and heading X, its holder's heading plus f4 plus
//! i × f3 ÷ max(n − 1, 1) degrees, f2 from there, facing X and leaving at f1 turned by X (FACT
//! `FUN_14086bbc0`; step DN3), a player's chain's too (the Shadow Hunter's step SH3); a `Target`
//! place stands entry i at what its finder found i-th about its holder plus f2, at rest, heading 0
//! (FACT `FUN_14086ca40`; step DN4), and a `RandomInRadius` place each entry on a cell's floor
//! about its holder (`Sim::scattered`; step LU4), a player's chain's too (the Lunar Lancer's step
//! LL5). An entity's 0x216 that hides, a minion's too (piratelord step PC2), sets its bits in the
//! hide flags of its owner (f2) or itself from its birth to its removal (`Sim::hide_mask`, step
//! LL5). A Titan's zone spawns' mobs count apart, within the world's `titan_summons` (PG6). A
//! player's throw's creature whose tags name a piñata's rolls is born so too, of no owner
//! ([`crate::lootbox`]), as is such a creature of a 0x11A of a player's chain (a Bobble Pod's).
//! A 0x1A0, a thrown sponge's, asks its thrower's world at its first tick to take the liquid about
//! it (`crate::instance::Soak`) and goes a tick later, as an explosion does. A breath's
//! (0x198) is the f3 of the tier its owner's pool met at its RPC ([`crate::abilities`]) at f6 for
//! that bullet's own life, its mask 0x40F, from the client's origin unless that is past √10 from
//! the owner's place (FACT `FUN_140658390`).
//!
//! A hit is the entity's `DamageParameters` landed through the target's side ([`crate::combat`])
//! on the live entities hostile to its chain's root (`Sim::hostile`, by the target's own root),
//! dealt by the caster or the stats the entity inherited ([`InheritedStats`]). Its f16 goes on the
//! target with a projectile's id + 1 as source (OBSERVED), even for type −1, which lands nothing
//! (`NEVER_APPLIED`), on a target it killed only as its drops (the Candy Barbarian's step CB1),
//! and its f20 on the chain's root with that source, once however many it lands on (ours;
//! `Sim::second_holder`). A kill gives the caster's player a strike's experience. Not run: a
//! player's knockback, the f14 bullets' pitch, lag compensation. Explosions and the finder meet a
//! target's capsules as a swing does (`Target::reached`), a player's `Body::PLAYER` too. What a
//! mob's chain casts, but its bullet, hits in the mob's form, a blast pushing from where it stands
//! (FACT `FUN_1407d9ac0`) and a beam along its forward (FACT `FUN_140610a90`), wears blocks as the
//! mob's use does, is told its last velocity where it stops, as a mob's bullet (OBSERVED, the
//! thrown bombs), and once the mob is gone deals nothing (FACT for a 0x244; INFERRED for the rest;
//! WP4 and WP5). A player's minion and what its chain casts wear no block (`Sim::wear_from`;
//! ours, the owner's rule).
//!
//! The entities' part of the tick comes after the mobs'. Each entity, in id order, is gone when it
//! stopped, ran out its time, or would never go and its caster has; else it flies or explodes. A
//! projectile is also swept at its birth, so its first hits go in its spawn's frame. A leave takes
//! the player's entities with it; a death leaves them flying. Research, "the note" below:
//! docs/research/abilities-icemage.md, sections 2.1, 3.7, 3.8 and 4.1 to 4.3. No position, stat
//! or health value goes to a log.

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::TAU;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::{debug, trace};
use trove_content::tables::{
    AtSpawn, BlockAttack, BoneLaunch, DamageInfo, DamageParameters, EffectDetail, Explosion, Fan,
    INLINE_EFFECT_CLASSES, MeleeShape, Multishot, NPC_RANKED, NPC_ZONE, PULSE_COMPONENT, Prefab,
    Prefabs, Projectile, RANKED_INLINE_CLASS, RandomVelocity, Ring, Scatter, SpawnPrefabs,
    ThrowTarget, UseKind, prefab_key,
};

use crate::abilities::Fire;
use crate::columns::COLUMN_HEIGHT;
use crate::combat::{HitForm, HitKind, MOB_HEIGHT, MeleeReach, TARGET_RADIUS, rotate};
use crate::effects::{EffectMap, NO_CASTER, Outcome, SpawnRequest, Via, shows};
use crate::entities::{Birth, Entities};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::{Dealer, Hit, HitPath, Landing, Player, Rolls, Sim, Vitals};
use crate::lootbox::Pinata;
use crate::mobs::sheet::MOVEMENT_SPEED;
use crate::mobs::{CREATURE_KIND, MobAttack, MobRank, MobSeed, MobView};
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

/// A bone's turn where its holder poses none: no turn, as the exe's for a bone the skeleton lacks.
pub(crate) const UNTURNED: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// The range of the share of the way from straight up to the line at which a `ThrowTarget` throws
/// at a target out of its reach (FACT `FUN_14086cc20` → `FUN_140905dc0(0.3, 0.7)`, Shadow Titans
/// HK exe-reads row 3).
const OUT_OF_REACH: [f32; 2] = [0.3, 0.7];

/// A projectile's step, in seconds: 1/30 s (FACT `FUN_140787340`, `FUN_140786340`: steps of 1/30
/// s on both sides, the note's section 3.7).
pub(crate) const STEP_SECONDS: f32 = 1.0 / 30.0;

/// The span within which a player's shots fire at most [`SHOTS_PER_SPACING`], measured between
/// their Shots' arrivals (ours: a pass of the shot loop fires up to three at once, the bow's bomb
/// triple, OBSERVED within about 1 ms, and the fastest OBSERVED cadence is a pass every 0.223 s).
/// The arrivals are measured, not the fires, so the shots one queue run releases at once fire as
/// they came; a shot over the cap fires none, its predicted bullet never confirmed, and still
/// draws.
pub(crate) const FIRE_SPACING: Duration = Duration::from_millis(100);

/// The most shots a player fires within [`FIRE_SPACING`]: the shot events of one pass of the
/// shot loop, 5, 6 and 7 (FACT `FUN_14078df20`), a fan's or a multishot's whole volley each (the
/// Solarion design's 2.11). Its worst case is three volleys of the largest row, 21 bullets per
/// 0.1 s on 103-457, each one frame to every watcher: 21 frames per 0.1 s, well inside a
/// watcher's 512-frame outbox (troved's `OUTBOX_MESSAGES`), and the real client's fastest is one
/// volley per 0.223 s (OBSERVED), about 31 bullets a second.
pub(crate) const SHOTS_PER_SPACING: usize = 3;

/// The collision mask a shot or a launcher gives its bullet over its prefab's (FACT
/// `FUN_14078e3e0`, `FUN_140659d10`).
pub(crate) const SHOT_MASK: i64 = 0x40F;

/// The exe replaces a shot's origin farther than this from the server's bone point, in blocks:
/// √10 (FACT `FUN_14078e3e0`, on the authority only; the note's sections 1.1 and 4.1), and a
/// breath's from its owner's place (FACT `FUN_140658390`).
pub(crate) const ORIGIN_REACH: f32 = 3.162_278;

/// The exe replaces a launcher's origin farther than this from its f8 bone, in blocks: a distance
/// squared above 64 (FACT `FUN_140659d10`, on the authority); troved allows
/// [`ORIGIN_ALLOWANCE`] more.
pub(crate) const LAUNCH_REACH: f32 = 8.0;

/// How far above its owner's feet troved stands in for the bone a shooter's or a launcher's shot
/// leaves from, in blocks, which the shot's origin must lie near ([`ORIGIN_REACH`],
/// [`LAUNCH_REACH`]) (ours: a hand's height).
pub(crate) const BONE_HEIGHT: f32 = 1.0;

/// How much farther than [`ORIGIN_REACH`] or [`LAUNCH_REACH`] from the stand-in a shot's origin
/// may lie before it is replaced, in blocks (ours: the owner's position as troved holds it lags the
/// client's by its movement updates).
pub(crate) const ORIGIN_ALLOWANCE: f32 = 2.0;

/// `ShootProjectileSpeedMultiplier`, the stat a shot's speed is multiplied by (FACT
/// `FUN_14078e3e0`, the note's section 4.1).
pub(crate) const PROJECTILE_SPEED: usize = 27;

/// How far a throw lifts its aim along the up of the aim's own frame: atan 0.4, 21.8° (FACT
/// `FUN_1407aa350`, the float at `0x14135c22c`; docs/research/strikes.md section 6).
pub(crate) const THROW_LIFT: f32 = 0.4;

/// Below this horizontal speed, in blocks per second, a thrower stands and throws from its
/// class's release pose, else from the rest pose (ours; OBSERVED the poses at 0 and about 4).
pub(crate) const THROW_STILL_SPEED: f32 = 0.5;

/// The longest a throw carries its thrower's feet from its last move, forward or back (ours; the
/// moves come every 0.205 s, median, OBSERVED).
pub(crate) const THROW_CARRY: Duration = Duration::from_millis(250);

/// The collision mask's bit of the world's blocks (FACT `FUN_1408bd140`, `FUN_14090e690`: a
/// projectile walks the blocks with bit 0 and meets bodies with its other bits; mask 1, which the
/// spawn of Ice Crash's icicle sets, meets blocks alone, the note's section 4.2).
pub(crate) const TERRAIN_MASK: i64 = 1;

/// The place class of a 0x11A that spawns at its holder (FACT, the install: the ice mage's two
/// explosion spawners, the note's section 2.1).
pub(crate) const BASIC_PLACE: &str = trove_content::tables::BASIC;

/// The entity kind of an item or an effect prefab, which a 0x11A list may name but which is no
/// entity to spawn (FACT `FUN_140794040` queues it as any path; INFERRED that with no holder
/// nothing comes of it; the Solarion's D8). An object that holds an effect, the Dreadnought's
/// World Ender mark, is spawned as before.
const EFFECT_KIND: u8 = 0x36;

/// The damage type of a hit that is never applied: a bullet's or an explosion's lands no damage
/// and tells nothing (FACT `FUN_1408c0850` for a projectile's, the note's section 2.1; ours for
/// an explosion's, as a projectile's).
pub(crate) const NEVER_APPLIED: i64 = -1;

/// Most cast entities (the owner store) one instance holds, its mobs, players, props and allies
/// not among them, and as many again for its traps' (ours, against content that spawns without
/// end; apart, so that a busy dungeon's traps never take the casters' room).
pub(crate) const MAX_ENTITIES: usize = 512;

/// How deep one spawn's chain goes, an entity's birth spawning another's (ours: the ice mage's
/// goes two deep, the impact entity's explosion).
pub(crate) const MAX_SPAWN_DEPTH: u8 = 8;

/// The product of the sides of a shape's box ±1 from which an explosion's block pass walks nothing
/// (FACT `FUN_140928ec0`, `FUN_140928a60`).
pub(crate) const MAX_BLAST_CELLS: i64 = 68_922;

/// The halvings that find where a step first meets a body (ours: a step of a bullet at
/// 170 blocks/s is 5.7 blocks, which 24 halvings take below a millionth of a block).
pub(crate) const SEARCH_HALVINGS: u32 = 24;

/// How many seconds past its spawn's f11 a zone spawn's mob stays unhurt (module docs): 0.1
/// (OBSERVED 103-463 capture 2026-11-14: the spawn's 0x102 entry, INFERRED f11's 0.5 s unhurt,
/// went 0.56 to 0.61 s after the birth, eyes 14 of 14, and no minion took damage before 0.644 s,
/// 91 of 91; INFERRED the hold a mob's damage copies have past their lives, `effects`'s).
const UNHURT_HOLD: f64 = 0.1;

/// The world yaws a Titan's zone spawn's mob may face at its birth, in 0x2E f6 and 0x56 f26
/// (OBSERVED 103-463 capture 2026-11-14: 0°, 90° and 180°, never 270°, 152 of 152 minion births,
/// the Pinata God's 25, 40 and 26 times, its place the posed bone's). Which one is UNKNOWN; ours,
/// in turn by how many summons the world holds, so each comes as often.
const SUMMON_TURNS: [f32; 3] = [0.0, std::f32::consts::FRAC_PI_2, -std::f32::consts::PI];

/// A projectile's flight (module docs; its steps are [`sweep`]'s).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Flight {
    /// Where it was born.
    pub origin: [f32; 3],
    /// Its velocity at its birth, in blocks per second.
    pub velocity: [f32; 3],
    /// Its gravity in blocks per second squared: its spawn's, a throw's f2, over its prefab's
    /// 0x2E f3.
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
    /// as a sphere of its extent, ours), else 0 ([`trove_content::tables::Projectile::body`]).
    pub radius: f32,
    /// Whether liquids stop it too, 0xAE f21.
    pub liquids: bool,
    /// What its hits do.
    pub hit: ShotHit,
    /// A mob's bullet's hit, its mob's swing over the prefab's 0xAE f3; `None` for any other.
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
    /// The turns swept ahead of the clock, not told yet ([`HeldTurn`]).
    pub(crate) held_turns: Vec<HeldTurn>,
}

/// A 0x22A's turn the sweep found ahead of its time (`contact`): its viewers' update waits for it,
/// since the client reads f7 before its turn test (FACT `FUN_1407851a0`), so an early one could
/// take its own boomerang through what it was about to turn at (INFERRED).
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

/// A 0x22A's turn as its flight holds it ([`trove_content::tables::Returner`]).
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
    /// The turns it has made.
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
            // No transform, no fall (ours).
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
            liquids: projectile.meets_liquids,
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

/// When an entity of `prefab` born at `born` goes, its 0x142 f0: `None` for one that stands, or
/// for a life that is not finite and 0 or above.
pub(crate) fn life_end(prefab: &Prefab, born: Instant) -> Option<Instant> {
    prefab
        .lifetime
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
        .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
        .and_then(|lasts| born.checked_add(lasts))
}

/// When an entity of `prefab` born at `born` with no end of its own goes, cast in a mob's chain:
/// at the end of the last finite effect its 0x140 puts on it at its birth, of `prefabs`; one held
/// for good counts for nothing (ours, INFERRED: an effect's expiry is server code, FACT stub; the
/// Daughter's L9). Its own timed class counts for nothing: the World Ender's reticle, of base f4
/// 1, stood until its player left (OBSERVED 103-463 capture 2026-11-14, 3 of 3 lived 20 to 82 s;
/// Shadow Titans T5). An inline 0x5C has no time of its own: what it lists counts (the Daughter's
/// meteor geyser; bard step BD6). `None` for none.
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

/// What a projectile met: each body it hit, once (FACT `FUN_140784ac0`, `FUN_140784a00`), and each
/// block it passed (`FUN_140785650`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Touched {
    pub(crate) bodies: BTreeSet<EntityId>,
    pub(crate) blocks: BTreeSet<BlockPos>,
}

/// What a shot's hits do (module docs), as troved marks its begin
/// ([`crate::abilities::AbilityInput::Begin`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShotHit {
    /// All its prefab says: the damage, its f16 and that effect's spawns, its impact.
    #[default]
    Full,
    /// Its damage and its block wear alone, no f16, f20 or fuel (`contact::landed`, `Sim::fire`),
    /// no impact (`Sim::fly`) and no birth effects (`Sim::spawn_at`): every class's basic shot
    /// until its class step (the owner, docs/abilities-plan.md step 8), and a mob's bullet on
    /// today's path (`Sim::mob_shot`).
    DamageOnly,
}

/// The stats an ability entity took from its caster at its birth (module docs): its spawner's
/// list, told in place when its prefab holds a 0x0E, else told whole as [`Self::sheet`]
/// (OBSERVED: the impact entity's 3, and the icicles' and explosions' 47, 93 of 93).
#[derive(Clone, Debug, PartialEq)]
pub struct InheritedStats {
    /// Every stat of the caster's then, which deals its hits once the caster is gone (ours).
    pub values: Box<[f32; STAT_COUNT]>,
    /// The stats it took: its spawner's (0x11A f17, 0x146 f7), in its order.
    pub listed: Vec<i64>,
    /// Whether its prefab holds no 0x0E, so that its 47 are told whole.
    pub whole: bool,
}

impl InheritedStats {
    /// Its 47 told whole: the client's base array with the listed stats the caster's (OBSERVED:
    /// the official icicles and explosions differ from it at ids 1, 7 and 22 alone; the ice
    /// mage's impact prefab holds that array).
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

/// What a 0x22A's spawn says beside a bullet's, in its place of 0xAE (OBSERVED 75 of 75, the new
/// capture N): f7 when set, f11, s1.f2.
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

/// An ability entity's birth as the players are told it
/// ([`crate::WorldEvent::AbilityEntitySpawned`]): a form-A spawn of its prefab without fields 6 and
/// 7, 0x2E {f0 its position, f6 its facing}, 0xAE {f1 its start} for what flies, 0x0C {f0 its
/// caster, f2 its parent}, 0x0E the stats it inherited, 0x102 the effects it holds from its
/// birth, each in its map, then an update of the scale (0x2E f4) and the collision mask (0xAE f6)
/// its spawner set (OBSERVED, the note's sections 3.7 and 4.2).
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
    /// Its caster, 0x0C f0.
    pub caster: EntityId,
    /// Its team.
    pub team: i64,
    /// The entity it came from, 0x0C f2; `None` leaves it out (OBSERVED: the explosions, section
    /// 3.7; a spawner's entities and their impacts, the 103-463 capture of 2026-11-14's tears and
    /// blasts, 40 of 40 each).
    pub parent: Option<EntityId>,
    /// Whether it flies (a projectile, 0xAE), whose start goes in 0xAE f1.
    pub flies: bool,
    /// Its velocity at its birth, 0x2E f1, for what a spawn threw; `None` leaves it out
    /// (OBSERVED: Mini Bloom's seed, S1; 14 cyclones).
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
    /// in the spawn (FACT, exe 103-457 `FUN_14055cf30`, `FUN_140555740`, `FUN_140558cd0`).
    pub trap: bool,
    /// The stats it inherited from its caster.
    pub stats: Option<InheritedStats>,
    /// A fuse's health at its birth, 0x02 f22 (OBSERVED 2 of 2: its MaxHealth).
    pub health: Option<f64>,
    /// The effects it holds from its birth (0x140), in id order.
    pub effects: Vec<BirthEffect>,
}

impl AbilityEntityView {
    /// Its rotation, 0x2E f6: its facing then its spawner's turn ([`spawn_rotation`]).
    #[must_use]
    pub fn rotation(&self) -> Option<[f32; 4]> {
        spawn_rotation(self.yaw, self.turn)
    }
}

/// An effect an ability entity holds from its birth, as its spawn's 0x102 carries it: what
/// [`crate::WorldEvent::EffectAdded`] carries of any other add.
#[derive(Clone, Debug, PartialEq)]
pub struct BirthEffect {
    /// The effect's id.
    pub effect: EntityId,
    /// The map it is in: f1 for what its 0x140 lists (OBSERVED: the impact entity's lava
    /// converter, 27 of 27), f0 for what a 0x236 there puts on as a hit's (OBSERVED 103-463
    /// capture 2026-11-14: the Hydrakken pool's converter, 32 of 32).
    pub map: EffectMap,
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

/// What a spawn of one ability entity sets (module docs): `Sim::spawn_at`'s.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EntitySpawn {
    /// Its prefab.
    pub(crate) prefab: String,
    /// Where it is born.
    pub(crate) position: [f32; 3],
    /// Its facing.
    pub(crate) yaw: Option<f32>,
    /// Its spawner's turn, 0x146 f8 ([`AbilityEntityView::turn`]).
    pub(crate) turn: [f32; 3],
    /// Its caster.
    pub(crate) caster: EntityId,
    /// Its team; `None` takes its caster's.
    pub(crate) team: Option<i64>,
    /// The entity it came from.
    pub(crate) parent: Option<EntityId>,
    /// Its velocity at its birth, for what flies.
    pub(crate) velocity: [f32; 3],
    /// Its gravity, for what flies: a thrower's f2 or a launcher's f4 over the prefab's 0x2E f3.
    pub(crate) gravity: Option<f32>,
    /// Its life in seconds, for what flies: a shooter's f1 or a launcher's f16 over the prefab's
    /// 0xAE f2.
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
    /// What it passes through, over the prefab's 0xAE f7: a shot's shooter's.
    pub(crate) pierce: Option<i64>,
    /// What it turns on, over the prefab's 0x22A f11: a shot's.
    pub(crate) turns_on: Option<i64>,
    /// What its hits do.
    pub(crate) hit: ShotHit,
    /// A mob's bullet's hit, its mob's swing ([`Sim::mob_shot`]); `None` for any other.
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
    /// Whether its birth and its removal are told to no one: a mob's chain's entity a 0x140 lists
    /// (module docs).
    pub(crate) untold: bool,
    /// The tags its spawner adds to a minion's, its birth's 0xD4 f1: [`NO_LOOT`] for a player's
    /// chain's 0x11A of f9 false.
    pub(crate) tags: Vec<String>,
}

impl EntitySpawn {
    /// A spawn of `prefab` at `position`, cast by `caster`, with nothing else set.
    pub(crate) fn new(prefab: &str, position: [f32; 3], caster: EntityId) -> Self {
        Self {
            prefab: prefab_key(prefab),
            position,
            yaw: None,
            turn: [0.0; 3],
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
        }
    }
}

/// What a shot or a throw launches by its ability's use (`Sim::aim_shot`, module docs): its
/// bullet, its speed along its way, where it leaves, and what its spawn sets over the prefab's.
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

/// An entity a hit, an explosion or the finder may take (module docs).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    /// Its id.
    pub(crate) entity: EntityId,
    /// Its feet.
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
    /// Its body's capsules where it stands ([`Body::cores`]); none without a body.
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

    /// Whether `reach` from feet at `at` facing `yaw` meets it: each capsule of its body (a
    /// player's is `Body::PLAYER`, its place on the feet INFERRED), else, for no body or a box,
    /// the column of [`TARGET_RADIUS`] and [`MOB_HEIGHT`] on its feet (`crate::combat`).
    pub(crate) fn reached(&self, reach: &MeleeReach, at: [f32; 3], yaw: Option<f32>) -> bool {
        let mut cores = self.cores().peekable();
        if cores.peek().is_none() {
            return reach.reaches(at, yaw, self.feet, TARGET_RADIUS, MOB_HEIGHT);
        }
        cores.any(|core| reach.reaches_capsule(at, yaw, (core.from, core.to), core.radius))
    }
}

/// `bone` pulled back out of the first block between `axis` and it over `blocks` by as far as
/// it went in, as a throw leaves (FACT `FUN_1409004b0`; `Sim::throw_origin`).
pub(crate) fn pulled_back(blocks: &Blocks, axis: [f32; 3], bone: [f32; 3]) -> [f32; 3] {
    match sweep::first_block(axis, bone, blocks) {
        Some((entry, normal)) => {
            let back = distance(axis, entry);
            [0, 1, 2].map(|k| entry[k] + back * normal[k])
        }
        None => bone,
    }
}

/// What the 0x140 `at_spawn` applies, in order: each inline of a class the engine runs, a
/// `ranked` creature's [`RANKED_INLINE_CLASS`] too, its own effect, or its list when it is none
/// (one read as an effect applies its list itself; bard step BD6), then the paths of f1.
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

/// The player or mob that cast `entity`'s chain: an ability entity's caster, followed back
/// through the entities that cast entities; `entity` itself for any other (module docs).
pub(crate) fn root_of(ents: &Entities, entity: EntityId) -> EntityId {
    let mut root = entity;
    // At most one hop an entity, against a chain that loops.
    for _ in 0..=MAX_ENTITIES {
        match ents.owner.get(&root) {
            Some(&caster) if caster != root => root = caster,
            _ => break,
        }
    }
    root
}

impl Sim {
    /// The live entities `caster` may take at `now` (module docs): the live mobs in id order, then
    /// the players alive and done loading in session order (rule 2 of `entities.rs`), then the
    /// live minions by id, then for a player's chain the live fuses on the mob side and the props
    /// its hits take by id ([`Sim::takes_hits`]), never the caster or the root of its chain, each
    /// marked hostile to it ([`Sim::hostile`]), else on its side, with its body.
    pub(crate) fn targets(&self, caster: EntityId, now: Instant) -> Vec<Target> {
        self.chain_targets(caster, false, now)
    }

    /// [`Sim::targets`] of an entity a mob's chain cast when `mob` ([`crate::entities::Spawned`]'s
    /// flag): its chain stays a mob's once that mob is gone, which the brain store no longer says.
    pub(crate) fn chain_targets(&self, caster: EntityId, mob: bool, now: Instant) -> Vec<Target> {
        let root = root_of(&self.ents, caster);
        self.listed(caster, mob, [Some(caster), Some(root)], now)
    }

    /// [`Sim::targets`] leaving out `left` alone, if any: a 0x108 fire's (FACT `FUN_1405fc500`;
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
        let root = root_of(&self.ents, caster);
        let side = (root, mob || self.ents.brain.contains_key(&root));
        let other = |id: EntityId| !left.contains(&Some(id));
        let target = |entity: EntityId, feet: [f32; 3]| self.target_as(entity, feet, side, now);
        let mobs = self
            .ents
            .brain
            .iter()
            .filter(|&(&id, _)| !self.ents.dead(id) && other(id))
            .map(|(&id, mind)| target(id, mind.ai.position(now)));
        let players = self
            .players
            .values()
            .filter(|player| player.in_play() && other(player.entity))
            .map(|player| target(player.entity, player.position.to_array()));
        let minions = self
            .ents
            .minion
            .keys()
            .filter(|&&id| !self.ents.dead(id) && other(id))
            .filter_map(|&id| Some(target(id, self.ents.place.get(&id)?.at)));
        // A prop and a fuse on the mob side are no one's friends: listed for a player's chain
        // alone.
        let player_chain = self.ents.session.contains_key(&root);
        let sided = (self.ents.sided.keys())
            .filter(|&&id| player_chain && !self.ents.dead(id) && other(id))
            .filter_map(|&id| Some(target(id, self.ents.place.get(&id)?.at)));
        let props = self
            .ents
            .prop
            .keys()
            .filter(|&&id| player_chain && self.takes_hits(id))
            .filter_map(|&id| Some(target(id, self.ents.place.get(&id)?.at)));
        let things = sided.chain(props);
        mobs.chain(players).chain(minions).chain(things).collect()
    }

    /// Whether `id` is a live body or fuse ([`Prefab::is_body`]): an ability entity born with
    /// vitals, no mob and no minion, its health left (the bard's step BD5).
    pub(crate) fn is_body(&self, id: EntityId) -> bool {
        let ents = &self.ents;
        ents.spawned.contains_key(&id)
            && ents.vitals.get(&id).is_some_and(Vitals::alive)
            && !ents.brain.contains_key(&id)
            && !ents.minion.contains_key(&id)
    }

    /// Whether a player's hit takes the prop `id` (`crate::dungeon_runs`, `crate::skulls`): a chest
    /// with health left, or a Cursed Skulls totem whose body meets hits, its mask not 0 until its
    /// waves begin (FACT, the client's pair test; OBSERVED, the official start's mask 0).
    pub(crate) fn takes_hits(&self, id: EntityId) -> bool {
        let ents = &self.ents;
        let chest = ents.vitals.get(&id).is_some_and(Vitals::alive);
        chest || (self.is_totem(id) && ents.body.get(&id).is_some_and(|body| body.mask != 0))
    }

    /// Whether `id` is a Cursed Skulls totem (`crate::skulls`).
    pub(crate) fn is_totem(&self, id: EntityId) -> bool {
        let skulls = Some(crate::dungeon_runs::Prop::Skulls);
        self.ents.prop.get(&id).map(|prop| prop.prop) == skulls
    }

    /// `owner` as a target of its own entities, which [`Sim::targets`] leaves out: on their side.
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
    fn target_as(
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

    /// Whether what the chain rooted at `root`, a mob's when `mob`, casts hurts `target` (the
    /// owner's rule, 2026-10-29): by the sides of the two chains' roots, never by team, since every
    /// player is team 1. A dungeon prop is hurt by a player's chain alone, a mob's by no mob's, a
    /// player's by a player's only in a PvP world, a chain cast by no one, a trap's, hurts players'
    /// alone (ours); any other pair is hostile, but for one chain's own entities, a player's
    /// minions among them (FACT `FUN_140784200`: the caster's own entity is a friend). A fuse on
    /// the mob side is hurt by every player's chain alone, its own thrower's too (module docs).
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
            (false, false) => self.pvp,
            _ => true,
        }
    }

    /// Fires at `now` the bullet of `fire`, a player's shot that the interaction let through
    /// (module docs), over `blocks`: its [`WorldEvent::BulletFired`] to every player present, then
    /// what its first sweep hits, then its shooter's fuel spend ([`crate::fuel`]; none for a
    /// damage-only shot); nothing when it does not fire. The interactions' hand-off calls it for
    /// each shot ([`crate::abilities`]).
    pub(crate) fn fire(&mut self, blocks: &Blocks, fire: Fire, now: Instant) -> Vec<Outgoing> {
        self.fire_volley(blocks, vec![fire], now)
    }

    /// Fires at `now` over `blocks` the bullets of `volley`, one shot's, in order, each as
    /// [`Sim::fire`] does, the rate cap counting them as one shot (module docs).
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

    /// Counts `fire`, one aimed, toward its owner's rate cap (module docs).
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

    /// Spawns `shot`, the aimed bullet of `fire`, at `now` over `blocks`, then its shooter's fuel
    /// spend ([`Sim::fire`]).
    fn fire_aimed(
        &mut self,
        blocks: &Blocks,
        fire: Fire,
        shot: EntitySpawn,
        now: Instant,
    ) -> Vec<Outgoing> {
        let mut events = self.spawn_at(
            blocks,
            EntitySpawn {
                draw: Some(fire.draw),
                ..shot
            },
            now,
            0,
        );
        let content = Arc::clone(&self.content);
        if let Some(UseKind::Shooter(shooter)) = content.abilities.get(&fire.path).map(|u| &u.kind)
            && let Some(spend) = shooter.fuel_spend().filter(|_| fire.hit == ShotHit::Full)
        {
            events.extend(self.spend_fuel(fire.owner, spend, now));
        }
        events
    }

    /// Shoots at `now` over `blocks` the bullet of the mob `mob`, leaving `from` at the speed of
    /// `velocity` at its target ([`Sim::shot_aim`]), else along it (module docs): a `DamageOnly`
    /// shot of its shooter's prefab on one id, for its life, mask 0x40F, facing the mob's way
    /// unless 0xAE f14 says its flight (`shot_yaw`), with the mob's whole sheet and swing; its
    /// [`WorldEvent::BulletFired`] to every player present, then what its first sweep hits. It hits
    /// players alone, the first in its way (`Sim::fly`); nothing for a mob that does not shoot.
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
        // Led as every non-player's shot (the glitches step ML5).
        let speed = velocity.iter().map(|axis| axis * axis).sum::<f32>().sqrt();
        let aimed = self.shot_aim(mob, from, (ranged.lead, ranged.speed), now);
        let velocity = aimed.map_or(velocity, |way| way.map(|axis| axis * speed));
        let faces_flight = self
            .content
            .prefabs
            .get(&ranged.bullet)
            .and_then(|prefab| prefab.projectile.as_ref())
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
    /// `arrived` reach [`SHOTS_PER_SPACING`] (module docs).
    fn capped(&self, owner: EntityId, arrived: Instant) -> bool {
        self.player_of(owner).is_some_and(|(_, player)| {
            let near = player
                .last_fired
                .iter()
                .filter(|at| arrived.saturating_duration_since(**at) < FIRE_SPACING);
            near.count() >= SHOTS_PER_SPACING
        })
    }

    /// The spawn of the bullet of `fire`, a shooter's, a thrower's or a launcher's, over `blocks`;
    /// `None` when it fires none (module docs).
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
                // Its prefabs in turn, by the shot's number in its hold (module docs).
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
            // The tier the shot names, with its bullet's own life (module docs).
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
            // The tier the breath fired, at its f6 with no stat, its mask 0x40F, from its owner's
            // place for an origin farther than √10 from it, the familiar's f5 empty (FACT
            // `FUN_140658390`).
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
            // Its hook at f0 for f1 from the client's origin brought within √10 of its owner's
            // middle (FACT `FUN_1406e2980`, `FUN_1406e3ee0`; ours the middle, the design's D15).
            Some(UseKind::Grapple(grapple)) => {
                let way = [0, 1, 2].map(|k| origin[k] - bone[k]);
                let length = way.iter().map(|k| k * k).sum::<f32>().sqrt();
                Launch {
                    bullet: Some(grapple.hook.as_str()),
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
                    life: Some(grapple.life),
                    mask: Some(SHOT_MASK),
                    pierce: None,
                }
            }
            // A 0x2F8's the tier the throw names (FACT `FUN_14063c770`, `FUN_14063c7d0`,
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
            .and_then(|prefab| Some((prefab, prefab.projectile.as_ref()?)))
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
        let yaw = shot_yaw(projectile.faces_flight, player.rotation.yaw, velocity);
        let launcher = matches!(kind, Some(UseKind::Launcher(_)));
        Some(EntitySpawn {
            yaw: Some(yaw),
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

    /// Where `player`'s throw along `aim`, arrived at `arrived`, leaves over `blocks`, as its client
    /// throws it (FACT `FUN_140765830`, `FUN_1409004b0`; OBSERVED on the rig, 2026-10-31,
    /// docs/research/strikes.md section 6): its class's throw bone, the release pose's while it
    /// stands ([`THROW_STILL_SPEED`]), at its scale, turned to the aim's heading (the player's yaw
    /// for an aim straight up or down), from its feet carried along its velocity from its last
    /// move to the throw, at most [`THROW_CARRY`] either way and not through a block (ours); then
    /// pulled back out of the first block between its body's axis and the bone by as far as it
    /// went in. On foot; a mounted throw is unverified.
    fn throw_origin(
        &self,
        blocks: &Blocks,
        player: &Player,
        aim: [f32; 3],
        arrived: Instant,
    ) -> [f32; 3] {
        let [vx, _, vz] = player.velocity;
        let classes = &self.content.classes;
        let class = classes.get(player.class).map_or("", |class| &class.key);
        let point = self.content.throw_points.get(class);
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

    /// Runs the spawns of 0x11A effects an apply or a landing asked for at `now` over `blocks`
    /// (module docs): what the players are told of each birth.
    pub(crate) fn run_spawns(
        &mut self,
        blocks: &Blocks,
        spawns: Vec<SpawnRequest>,
        now: Instant,
    ) -> Vec<Outgoing> {
        self.run_spawns_at(blocks, spawns, now, 0)
    }

    /// Removes, each told gone, the bullets and ability entities `owner` cast: its leave or a
    /// mob's `!despawn` (module docs).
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

    /// The ability entities' part of the tick at `now`, over `blocks` (module docs): one pass over
    /// the cast entities (the owner store, which holds no mob) there were before it, in id order
    /// (rule 1 of `entities.rs`).
    pub(crate) fn flights(&mut self, blocks: &Blocks, now: Instant) -> Vec<Outgoing> {
        let ids: Vec<EntityId> = self.ents.owner.keys().copied().collect();
        let taunts = self.walker_taunts();
        let mut events = Vec::new();
        for id in ids {
            events.extend(self.step(blocks, (id, &taunts), now));
        }
        events
    }

    /// One entity's part of the tick (module docs), by what it has: nothing for one born at this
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
        // ability entity of the instance (module docs).
        let still = !ents.projectile.contains_key(&id)
            && ents.blast.get(&id).is_none_or(|blast| blast.spent)
            && !ents.lifetime.contains_key(&id);
        let present = |caster: &EntityId| {
            ents.session.contains_key(caster)
                || ents.brain.contains_key(caster)
                || ents.spawned.contains_key(caster)
        };
        if still && ents.owner.get(&id).is_some_and(|caster| !present(caster)) {
            debug!(entity = %id, "an ability entity that never goes lost its caster; removed");
            return self.despawn(id);
        }
        if ents.projectile.contains_key(&id) {
            self.fly(blocks, id, now, 0)
        } else if ents.blast.get(&id).is_some_and(|blast| !blast.spent) {
            self.blast(blocks, id, now)
        } else {
            self.soak(id);
            // A turret and a walker act from the tick after its activation (module docs).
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

    /// A projectile's sweep at `now`, at its birth `depth` spawns deep or at the tick (0)
    /// (module docs).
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
        // its mob is removed, `Sim::hostile` takes the chain for a player's. What its chain cast
        // meets what it met (`Sim::chain_targets`). A friend is a player or the caster's own
        // (FACT `FUN_140784200`).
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
            let targets = self.chain_targets(caster, cast, now);
            targets.into_iter().filter(hits).collect()
        } else {
            Vec::new()
        };
        // A returner meets its owner's body too (`contact`), but a dead one's (ours).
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
        let impact_at = match end {
            Flown::Stopped(stop) => {
                trace!(entity = %id, "a projectile stopped");
                self.ents.stopped.insert(id, stop.rest);
                stop.impact_at
            }
            Flown::Expired => {
                trace!(entity = %id, "a projectile flew its life out");
                projectile.impact_at_end.then_some(at)
            }
            Flown::On | Flown::Fell(_) => None,
        };
        // A mob's bullet or what its chain cast, or a trap's on a block, is told its last velocity
        // in the tick it stops (module docs).
        if let Some(last) = last {
            let told = self.ents.told.get(&id).map_or(&[][..], Vec::as_slice);
            events.extend(self.to_told(told, &last));
        }
        // A damage-only shot spawns no impact (module docs).
        if let Some(point) = impact_at.filter(|_| hit == ShotHit::Full) {
            events.extend(self.impact(&walk, yaw, point));
        }
        if matches!(end, Flown::Expired | Flown::Fell(_)) {
            events.extend(self.despawn(id));
        }
        events
    }

    /// The impact (0x146) of the projectile of `walk` facing `yaw`, spawned at `at` (module docs);
    /// a minion, a body or a zone impact's mob where the projectile rests, off the face it met, a
    /// minion to stand below it.
    fn impact(&mut self, walk: &Walk<'_>, yaw: Option<f32>, at: [f32; 3]) -> Vec<Outgoing> {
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
        // A player's throw's piñata, which the world bears (lootbox step LB10).
        if let Some(pinata) = self.pinata_of(&impact.prefab, walk.caster) {
            let (born_at, pinata) = ((at, yaw.unwrap_or(0.0)), (impact.prefab.as_str(), pinata));
            return self.pinata_born(walk.blocks, pinata, walk.caster, born_at, walk.now);
        }
        if zone {
            // A zone mob owned by the projectile's caster, as its f3 says (Shadow Titans step HK5),
            // or a mob's ranked one, which takes its f7 (step LU1).
            let mut born = SpawnPrefabs::default();
            born.flags[0] = impact.owned[0];
            (born.spawn_type, born.stats) = (impact.spawn_type, impact.stats.clone());
            let born_at = (at, yaw.unwrap_or(0.0), [0.0; 3]);
            let prefab = (&born, impact.prefab.as_str());
            let cast = (walk.caster, walk.caster);
            return self.zone_born(walk.blocks, prefab, cast, born_at, walk.now);
        }
        // A trap's impact is a trap's, with its projectile's team, its prefab's; a mob's chain's is
        // that chain's (module docs). It names what its projectile came from (OBSERVED 103-463
        // capture 2026-11-14: the Prophet's 40 tear blasts named it, as their tears did; the
        // icicle's impact entity, of an icicle that names none, names none, abilities-icemage
        // section 3.7; INFERRED the rule).
        let spawned = self.ents.spawned.get(&walk.id);
        let (trap, mob) = (
            spawned.is_some_and(|s| s.trap),
            spawned.is_some_and(|s| s.mob()),
        );
        let spawn = EntitySpawn {
            yaw,
            turn: impact.turn,
            team: walk.prefab.team.filter(|_| trap),
            parent: spawned.and_then(|s| s.parent),
            inherit: (!impact.stats.is_empty()).then(|| impact.stats.clone()),
            trap,
            mob,
            ..EntitySpawn::new(&impact.prefab, at, walk.caster)
        };
        self.spawn_at(walk.blocks, spawn, walk.now, walk.depth + 1)
    }

    /// An explosion's part of the tick (module docs).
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
            .and_then(|prefab| prefab.explosion.as_ref())
        else {
            return Vec::new();
        };
        let (at, yaw) = (place.at, place.yaw.unwrap_or(0.0));
        // A mob's chain's that does not remove itself stays (module docs; Shadow Titans L9).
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
        // At most f5; all for one below 0 (ours).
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

    /// The blocks `explosion`, the blast `id`'s, at `at` facing `yaw` wears (module docs, FACT
    /// `FUN_1407d9720`): each cell of [`cells::blast_cells`] takes one hit at f2 of its amount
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
    /// `targets` with `hit` at `now` over `blocks` (module docs), its effect's source `source`:
    /// each target's hit, its effect and that effect's spawns, then its f20 once and the kills'
    /// experience.
    pub(crate) fn hit_targets(
        &mut self,
        blocks: &Blocks,
        (entity, caster, source): (EntityId, EntityId, Option<i64>),
        (targets, hit): (&[Target], &DamageParameters),
        now: Instant,
        depth: u8,
    ) -> Vec<Outgoing> {
        // What a mob's chain cast deals nothing once that mob is gone (module docs).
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
        // A mob's bullet, and its own use (`uses`), hits as its mob's swing, on today's path,
        // rolling nothing, and what its chain casts in its form too, on the engine's path, a blast
        // pushing from where it stands, a beam along its forward; a trap's entity as a trap, in
        // the effect form of no source, but a blast in the direct form naming itself (module docs).
        let swing = (self.ents.projectile.get(&entity))
            .is_some_and(|flight| flight.swing.is_some())
            || self.ents.brain.contains_key(&entity);
        let trap = self.ents.spawned.get(&entity).is_some_and(|s| s.trap);
        let blast = self.ents.blast.contains_key(&entity);
        let beam = (self.ents.spawned.get(&entity))
            .and_then(|spawned| self.content.prefabs.get(&spawned.prefab))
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
        // A type-4 hit of a classless caster lands nothing at all, nor its f16 (module docs).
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
            (caster, source, dealer.session),
            (&targets, Some(hit)),
            (now, depth),
            |sim, target| {
                let rolls = if rolled { Rolls::Own } else { Rolls::Never };
                sim.land(target, &blow, now, rolls)
            },
        )
    }

    /// Lands a hit on each of `targets` in turn by `land`, then, with `hit` its `DamageParameters`
    /// cast by `caster` with the source `source`, its f16 on each it landed on and that effect's
    /// spawns, `depth` spawns deep, and its f20 once on the chain's root, however many it landed
    /// on, a leech it adds or refreshes there hearing the landings of `caster`, its holder, but one
    /// unspent at the start, which heard them (`crate::effects`'s `leech`); last the kills'
    /// experience for `session`'s player (module docs). An engine's hit's tail, and an engine-run
    /// melee strike's (`Instance::strike`); with no `hit` a strike of today's, which lands alone. A
    /// hit of damage type −1 is never applied; its f16 still goes on.
    pub(crate) fn land_all(
        &mut self,
        blocks: &Blocks,
        (caster, source, session): (EntityId, Option<i64>, Option<SessionId>),
        (targets, hit): (&[EntityId], Option<&DamageParameters>),
        (now, depth): (Instant, u8),
        mut land: impl FnMut(&mut Self, EntityId) -> Option<Landing>,
    ) -> Vec<Outgoing> {
        let (mut events, mut kills, mut second) = (Vec::new(), 0u32, None);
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
                kills = kills.saturating_add(landing.kills);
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
        if let Some(session) = session {
            events.extend(self.kill_experience(session, kills));
        }
        events
    }

    /// Runs `spawns` at `now` over `blocks`, `depth` spawns deep (module docs).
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
            let [owner, team, stats] = [spawn.flags[0], spawn.flags[1], spawn.flags[2]];
            let held_by_mob = (self.ents.spawned.get(&request.holder)).is_some_and(|s| s.mob());
            // A player's chain's spawn of f9 false drops no loot (module docs).
            let player = self
                .player_of(root_of(&self.ents, request.caster))
                .is_some();
            let lootless = (player && !held_by_mob && !spawn.flags[1]).then_some(NO_LOOT);
            let caster = if owner {
                request.caster
            } else {
                request.holder
            };
            let team = self
                .ents
                .team(if team { request.caster } else { request.holder });
            // At a mob's or a player's bone, facing its heading, else at the holder, unturned
            // (`crate::mobs`'s `played`).
            let bone = spawn.bone.as_deref();
            let posed = bone.and_then(|bone| self.spawn_posed(request.holder, bone, now));
            let facing = self.yaw(request.holder);
            let (at, yaw, turn) =
                posed.map_or((at, facing, UNTURNED), |(at, y, turn)| (at, Some(y), turn));
            // A `Ring`'s first entry heads its holder's way (FACT `FUN_14086c630`).
            let start = facing.unwrap_or(0.0);
            let gap = TAU / spawn.prefabs.len().max(1) as f32;
            // A `ThrowTarget`'s entries, one a prefab it lists at most (the Dreadnought's C17).
            let most = spawn.prefabs.len();
            let throws = (spawn.throw.as_deref())
                .map(|throw| self.throws_at(blocks, throw, (request.caster, at), most, now));
            // A `Target`'s entries, at what its finder finds about the holder, in its order
            // (FACT `FUN_14086ca40`).
            let targeted = spawn.target.as_deref().map(|target| {
                let found = finder::find(self, request.holder, &target.finder, now);
                let found = found.into_iter().filter_map(|id| self.at(id, now));
                let offset = |at: [f32; 3]| [0, 1, 2].map(|k| at[k] + target.offset[k]);
                found.map(offset).collect::<Vec<_>>()
            });
            let count = throws.as_ref().map_or(most, Vec::len);
            let count = targeted.as_ref().map_or(count, |at| at.len().min(count));
            for (place, prefab) in spawn.prefabs.iter().enumerate().take(count) {
                let throw = throws.as_ref().map(|throws| throws[place]);
                let marked = targeted.as_ref().map(|found| found[place]);
                // An `Arc`'s entry heads its fan's way (module docs).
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
                    (None, None, None, Some(launch)) => {
                        let turns = (turn, facing.unwrap_or(0.0), yaw.unwrap_or(0.0));
                        (at, self.launched(launch, turns))
                    }
                    (None, None, None, None) => {
                        ([0, 1, 2].map(|k| at[k] + spawn.offset[k]), [0.0; 3])
                    }
                };
                let velocity = throw.map_or(velocity, |(launch, _)| launch);
                let yaw = marked.map_or(yaw, |_| Some(0.0));
                let (from, velocity) = marked.map_or((from, velocity), |at| (at, [0.0; 3]));
                // A `RandomInRadius`'s entry, scattered about the holder, heading 0 (module docs).
                let scatter = spawn.scatter.as_deref();
                let scattered = scatter.map(|scatter| self.scattered(blocks, at, scatter));
                let (from, yaw) = scattered.map_or((from, yaw), |cell| (cell, Some(0.0)));
                // A player's chain's piñata, a Bobble Pod's (gardening step GD7).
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
                let birth = EntitySpawn {
                    yaw,
                    team: Some(team),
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

    /// The creature `prefab` the zone spawn `spawn` cast by `caster` from `from` bears at `at`
    /// facing `yaw` and thrown at `velocity` at `now`, over `blocks` (module docs): what the
    /// players are told of its birth.
    fn zone_born(
        &mut self,
        blocks: &Blocks,
        (spawn, prefab): (&SpawnPrefabs, &str),
        (caster, from): (EntityId, EntityId),
        (at, yaw, velocity): ([f32; 3], f32, [f32; 3]),
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        // A Titan's summons count apart from the world's other mobs (the owner's PG Q2).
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
        // A caster that tells its level, a Titan, bears its mobs at it, and they tell it too, a
        // ranked creature −1 (Shadow Tower step T7B); any other caster's are at the world's.
        let told = (self.ents.brain.get(&caster)).and_then(|mind| mind.view.level);
        let told = told.and_then(|level| u8::try_from(level).ok());
        let level = told.unwrap_or_else(|| u8::try_from(self.level).unwrap_or(u8::MAX));
        let plan = (content.mob_kinds.get(&kind)).and_then(|kind| kind.zone_plan.as_ref());
        let mut seed = content.mob_seed(kind, level, MobRank::Normal).zoned(plan);
        let ranked = spawn.spawn_type == NPC_RANKED;
        seed.level = told.map(|level| if ranked { -1 } else { i32::from(level) });
        // A Titan's summon wakes to take its target the tick after its activation and draws at
        // the next (crate::mobs). One of a zone spawn faces a quarter turn, a ranked one its
        // projectile's heading (OBSERVED 103-463 capture 2026-11-14: the pistol's and the
        // Sawblade's f26; module docs).
        if summoned {
            seed.ai.wake = content.data.tuning().ai.summon_wake;
        }
        let yaw = if summoned && !ranked {
            SUMMON_TURNS[held % SUMMON_TURNS.len()]
        } else {
            yaw
        };
        seed.tags.extend(spawn.tags.iter().cloned());
        // A Titan's zone summon carries its world tags too, those of its tags a floor set names
        // (FACT names; OBSERVED 103-463 capture 2026-11-14 by length: snakes, Spikebots, eyes and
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
        // One its 0x210 refuses is born and goes at the next tick, with no death (OBSERVED
        // 103-463 capture 2026-11-14: 2 pool snakes born 42.5 and 43 from the Hydrakken went
        // 0.041 s on); one whose owner has left the world is not born (ours, as an entity's).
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
        // A crowding Titan's summons crowd too (Shadow Titans step PG6).
        let crowding = &crate::tower::TowerData::builtin().crowding;
        let crowds = cast.is_some_and(|cast| crowding.contains(&cast.prefab));
        seed.crowds = crowds && seed.prefab.as_ref().is_some_and(|prefab| prefab.crowds);
        #[allow(clippy::cast_possible_truncation)]
        let home = at.map(|axis| axis.floor() as i32);
        let view = self.born(blocks, &seed, at, home, yaw, now);
        // Where it stands, unless that is in the blocks: it falls from there (module docs).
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
    /// so that every player's hits take it (lootbox step LB10).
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

    /// A sponge's 0x1A0 on `id` at its first tick (module docs): where it stands, for its thrower's
    /// world to take up ([`crate::instance::Soak`]); then it goes, as an explosion does.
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
                sponge,
            });
        }
        self.ents.stopped.insert(id, at);
    }

    /// The piñata the creature `prefab` cast by `caster` is: its first tag the rule names, its
    /// thrower the player at its chain's root; `None` for any other prefab, or a mob's chain's.
    fn pinata_of(&self, prefab: &str, caster: EntityId) -> Option<Pinata> {
        let own = self.content.prefabs.get(prefab);
        let own = own.filter(|own| own.kind == CREATURE_KIND)?;
        let tag = self.content.lootboxes.pinata_tag(&own.tags)?.to_owned();
        let thrower = *self.ents.session.get(&root_of(&self.ents, caster))?;
        Some(Pinata { thrower, tag })
    }

    /// `seed` of a creature a mob's ranked impact bears (module docs; Shadow Titans step LU1,
    /// ours, rank −1's meaning UNKNOWN): its own 0x0E's MaxHealth and MovementSpeed, one of 0 or
    /// less never walking (step HK1), and the stats `listed` of `caster`'s over its sheet, which
    /// its birth tells (OBSERVED 103-463 capture 2026-11-14: the Moon Pistol's and the Sawblade's
    /// told her PhysicalDamage, SpellDamage, stats 12, 45 and 46).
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

    /// Whether 0x210's check keeps `prefab` at `at` by the mob or player `owner` at `now`
    /// ([`trove_content::tables::OwnerCheck`]; Shadow Titans step LU1): its class against a
    /// player's of a client's number alone (ours: a mob's chain's, unset in every Titan's, stays
    /// unread).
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
    /// it at `now` (module docs).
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

    /// Where an entry of a `RandomInRadius` place of `scatter` about `at` stands over `blocks`
    /// (module docs; FACT `FUN_14086d420`, `FUN_140905ef0`, `FUN_140583a70`): out of a solid cell,
    /// the first free one above it (ours, as off the moon altar's dais).
    fn scattered(&mut self, blocks: &Blocks, at: [f32; 3], scatter: &Scatter) -> [f32; 3] {
        let [low, high] = scatter.radius.map(|r| r * r);
        let radius = (self.dice.unit() * (high - low) + low).sqrt();
        let (sin, cos) = (TAU * self.dice.unit()).sin_cos();
        let off = if low < high { radius } else { 0.0 };
        let offset = [sin * off, 0.0, cos * off];
        #[allow(clippy::cast_possible_truncation)]
        let [x, mut y, z] = [0, 1, 2].map(|k| (at[k] + offset[k]).floor() as i32);
        while blocks.solid([x, y, z]) && y < COLUMN_HEIGHT {
            y += 1;
        }
        let below = (1..y).rev().find(|&below| blocks.solid([x, below, z]));
        if let Some(floor) = below.filter(|_| scatter.drops) {
            y = floor + 1;
        }
        #[allow(clippy::cast_precision_loss)]
        [x as f32 + 0.5, y as f32, z as f32 + 0.5]
    }

    /// Where a spawn of the `RandomVelocity` place `random` starts from `at`, and its velocity
    /// (module docs): the yaw turns its velocity's ahead (+z) as a facing does.
    fn thrown(&mut self, at: [f32; 3], random: &RandomVelocity) -> ([f32; 3], [f32; 3]) {
        let mut draw = |[low, high]: [f32; 2]| low + (high - low) * self.dice.unit();
        let (sin, cos) = draw(random.yaw).to_radians().sin_cos();
        let factor = draw(random.factor);
        let [x, y, z] = random.velocity;
        let velocity = [x * cos + z * sin, y, z * cos - x * sin].map(|axis| axis * factor);
        ([0, 1, 2].map(|k| at[k] + random.offset[k]), velocity)
    }

    /// The launches and headings of `throw`'s entries from `from` at the brain target of `caster`
    /// at `now` over `blocks`, `most` at most (module docs; FACT `FUN_14086cc20`): none without a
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
        // None picked, any of them; none at all, between straight up and the line (FACT).
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        #[allow(clippy::cast_precision_loss)]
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
    /// holder facing `facing`, the bone heading `heading` (module docs): its factor and yaw drawn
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

    /// Spawns `spawn` at `now` over `blocks`, `depth` spawns deep (module docs).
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
        // A mob's or a player's holder of 0x210 goes at its birth as its check says (steps LU1
        // and the Dracolyte's DR9).
        let mob = self.ents.of_mob(&spawn);
        let player = self.ents.session.contains_key(&spawn.caster);
        if (mob || player) && !self.owner_keeps(prefab, spawn.caster, spawn.position, now) {
            debug!(prefab = %spawn.prefab, "a 0x210 refused its birth");
            return Vec::new();
        }
        if prefab.is_minion() {
            return self.spawn_minion(blocks, spawn, prefab, now, depth);
        }
        // What may carry its id + 1 as a source, a projectile's hits and a holder's birth effects,
        // takes that id with its own so that it names no entity (module docs); a mob's bullet
        // never names it and takes one id (`Sim::mob_shot`).
        let spare = prefab.projectile.is_some() || prefab.at_spawn.is_some();
        let id = if spare && spawn.swing.is_none() {
            self.ids.next_with_spare()
        } else {
            self.ids.next()
        };
        let team = spawn.team.unwrap_or_else(|| self.ents.team(spawn.caster));
        let inherited = spawn.inherit.as_ref().and_then(|listed| {
            let stats = self.combat_stats(spawn.caster)?;
            Some(InheritedStats {
                values: Box::new(std::array::from_fn(|stat| stats.stat(stat))),
                listed: listed.clone(),
                whole: prefab.stats.is_none(),
            })
        });
        let told: Vec<SessionId> = if spawn.untold {
            Vec::new()
        } else {
            self.players.keys().copied().collect()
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
        let hides = self.ents.hide.get(&id).copied();
        // A fuse on the mob side shows its prefab's team (module docs).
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
                life: Duration::try_from_secs_f32(life.unwrap_or(0.0)).unwrap_or_default(),
                mask: spawn.mask.filter(|&mask| mask != SHOT_MASK),
                start: now,
                aim: spawn.aim,
                returner: self.ents.projectile.get(&id).and_then(ReturnerSpawn::of),
                flies,
            },
            None => WorldEvent::AbilityEntitySpawned(AbilityEntityView {
                entity: id,
                prefab: prefab.path.clone(),
                position: spawn.position,
                yaw: spawn.yaw,
                turn: spawn.turn,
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
                stats: inherited.filter(|stats| !stats.listed.is_empty()),
                health: sheet.map(|sheet| f64::from(sheet[2])),
                effects: self.held_from_birth(id),
            }),
        };
        debug!(entity = %id, prefab = %prefab.path, "ability entity spawned");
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
        // A projectile's first sweep, at its birth (module docs).
        if flies {
            events.extend(self.fly(blocks, id, now, depth));
        }
        events
    }

    /// The effects at spawn (0x140) of the new entity `id` of `prefab`, cast by `caster`, `depth`
    /// spawns deep over `blocks` (module docs): what the players are told of them beside its
    /// spawn, and the spawns they ask for. An ability entity it lists is born at it, as its
    /// caster's (FACT `FUN_1406be050`; Shadow Titans step DN1), told to no one in a mob's chain
    /// (step T5).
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
        // Its id + 1 (OBSERVED, the lava converter's, the note's section 3.6), drawn with its own.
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

    /// The effects the entity `id` holds, as its spawn carries them (module docs): no 0x108
    /// (OBSERVED: the boomerang catches' explosions spawn with no 0x102, 75 of 75, their 0x108s
    /// showing nothing), but on a mob's chain's entity one that shows something (`effects::shows`;
    /// INFERRED from a twin, the lava converter's, 33 of 33: the Daughter's geysers).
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

    /// Takes the cast entity `id` away (rule 4 of `entities.rs`), never a mob, a player, a prop or
    /// an ally (`Sim::remove_mob`, `Sim::take_player`, `Sim::remove_prop`, `Sim::ally_gone`): its
    /// effects go silently but for their children's ends elsewhere (`Sim::drop_effects_of`), and
    /// the players told of its birth who are still present are told it is
    /// gone where it stopped, else where it was ([`crate::events`]).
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

    /// `event` about `entity` to those who see it: the players told of its birth, for an entity
    /// cast (a minion among them), else every player present.
    pub(crate) fn to_viewers(&self, entity: EntityId, event: &WorldEvent) -> Vec<Outgoing> {
        match self.ents.told.get(&entity) {
            Some(told) => self.to_told(told, event),
            None => self.to_all(event),
        }
    }

    /// `event` to the players of `told`, those told of an entity's birth, who are still present.
    fn to_told(&self, told: &[SessionId], event: &WorldEvent) -> Vec<Outgoing> {
        told.iter()
            .copied()
            .filter(|&session| self.players.contains_key(&session))
            .map(|to| Outgoing::new(to, event.clone()))
            .collect()
    }
}

/// A mob's or a minion's bullet's field 7, a number of its own for the bullet `id`, below 2^63 as
/// the official ones were (OBSERVED: one per bullet, docs/research/s8-mob-attacks.md section 8.2,
/// and the chloromancer golden's plant bullets; ours the number). No client predicts these, so it
/// re-keys nothing.
fn bullet_number(id: EntityId) -> u64 {
    id.0.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 1
}

/// Where a spawn of the `Ring` place `ring` about `at` stands on its way out `angle`, and its
/// velocity (module docs).
fn ringed(at: [f32; 3], ring: &Ring, angle: f32) -> ([f32; 3], [f32; 3]) {
    let out = cells::turned([0.0, 0.0, ring.radius], angle);
    let from = [0, 1, 2].map(|axis| at[axis] + out[axis] + ring.offset[axis]);
    (from, cells::turned(ring.velocity, angle))
}

/// The velocity along `flight`'s way that takes it from where it is `elapsed` seconds after its
/// birth to `rest` within a tick, at most its own (OBSERVED: a mob's bullet's in its hit's frame,
/// docs/research/s8-mob-attacks.md section 8.2; ours the cap).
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
pub(crate) fn unit(way: [f32; 3]) -> Option<[f32; 3]> {
    let length = distance([0.0; 3], way);
    (length.is_finite() && length > f32::EPSILON).then(|| way.map(|axis| axis / length))
}

/// `aim` plus `by` times the up of its own frame, made one block long: turned atan `by` up, its
/// yaw kept (FACT `FUN_1407aa350`, a launcher's `FUN_14065a440`); `None` for an aim of no length.
/// A straight up or down aim has no frame and stays as it is (ours).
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
/// it by halves (ours, [`SEARCH_HALVINGS`]).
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

/// The rotation (x, y, z, w) of a spawn facing `yaw` and turned by its spawner's `turn` (0x146 f8,
/// Euler degrees): the yaw about the up axis, then the turn in its own frame about x, then y, then
/// z (INFERRED: with [90, 0, 0] the Blessing spear's model hangs point down whatever the facing,
/// FACT `FUN_14020e110`, `FUN_14079a9c0`); exactly the yaw's when it is not turned, `None` when
/// neither is set.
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

/// The yaw a shot's bullet leaving at `velocity` faces: its shooter's `facing`, or its flight's
/// when it `faces_flight` (0xAE f14, FACT `FUN_14078e3e0`).
fn shot_yaw(faces_flight: bool, facing: f32, velocity: [f32; 3]) -> f32 {
    if faces_flight {
        yaw_of(velocity)
    } else {
        facing
    }
}

#[cfg(test)]
mod tests;
