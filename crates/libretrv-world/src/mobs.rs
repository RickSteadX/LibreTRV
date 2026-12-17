//! What a spawned mob does between its birth and its removal: it idles and wanders about its home,
//! chases a player who comes near, swings at one in reach, gives up after a while and walks home,
//! and dies when a hit takes its vitals to 0.
//!
//! The official server moves a mob; the client only shows what it is told and carries the mob along
//! its last velocity in between (OBSERVED). So each mob has a mind that decides, every [`TICK`],
//! what the players should be told. [`crate::Registry::tick`] runs them and turns what they decide
//! into events ([`crate::WorldEvent::MobMoved`] and the variants after it).
//!
//! The official mobs wander on a 1.335 s think, take the nearest player within about 13.5 blocks
//! (trvd: its 0x56 f6), chase at 6.8 blocks/s, swing in reach, give up 5 s after the aggro and
//! walk home, and trvd's do the same; the tuning is data/tuning.yaml's `ai`, which each mob's
//! seed carries ([`MobSeed`]). Mobs live in memory with their instance and do not survive a
//! restart. The sources of the rules:
//! - A player holding `noaggro` is out of the fight (FACT `FUN_14077a7c0`; at once, INFERRED); a
//!   lure is picked before the nearest and one whose lure goes picks anew (FACT `FUN_14077a140`); a
//!   player's minion the mobs fight stands after the lures (`Sim::fought`; INFERRED);
//!   a taunt turns the chase to the taunter (FACT `FUN_1407a2780`, `FUN_1407a2ba0`; its order
//!   and pins INFERRED).
//! - A mob moves by the client's motion rules ([`crate::motion`]), as the official server simulated
//!   its mobs (INFERRED); in the air with a target its give-up's clock stands (FACT
//!   `FUN_140612f90`); a chaser but a Titan walks its chase walk's path
//!   ([`crate::walks::Query::chase`]; FACT `FUN_1406130a0`).
//! - The client moves a creature along its facing (FACT), so a moving shooter faces its way.
//! - A `meleeBoss`, a Titan, draws a sequence ([`BossPlan`]) at the first due tick with no use
//!   running (OBSERVED 103-463 capture), at any distance (FACT); with no target it turns
//!   and sometimes steps every [`NO_TARGET_THINK`] (FACT `FUN_14061de30`, `FUN_140613300`,
//!   `FUN_140613750`, `FUN_140613240`); it turns only while its 0x56 f17 word is 0 ([`ROTATE_OFF`],
//!   [`NO_ROTATE`]; FACT `FUN_14077ae10`, `FUN_14077bff0`, `FUN_14077b280`); each drawn ability's
//!   cooldown is told at its end (OBSERVED 103-463 capture); its 0x270 phase is not sent
//!   (FACT, the schema), the client running its own copy (INFERRED).
//! - A `throwerBasic` backs off facing one nearer than f0 with chance f3 for [`BACK_OFF`] at most
//!   (FACT `FUN_14061afc0`, `FUN_14061b2b0`); the use gates are read at the tick's start (OBSERVED
//!   103-463 capture: a Titan's summons used first the tick after their targets).
//! - A `meleeBoss`'s 0x10E use ends at its state's [`INTERRUPTIBLE`] (FACT `FUN_1407426d0`), its
//!   0x72's there once it has thrown (FACT `LAB_1407aa750`).
//!
//! Research: docs/research/s8-mob-motion.md and docs/research/s8-mob-attacks.md.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    Behaviour, BlockAttacks, BrainShape, CHANNEL_USE, Condition, CreatureKeys, CreatureShots,
    CreatureSwings, DamageInfo, HitClamp, INTERRUPTIBLE, LEAP_EVENTS, MELEE_COMPONENT,
    PATTERN_EVENTS, PROJECTILE_COMPONENT, PhaseRule, PhaseWay, Prefab, Prefabs, Projectile,
    Readiness, SHOOTER_COMPONENT, SelfCast, Shooter, THROW_EVENTS, TRANSFORM_COMPONENT, TimedUse,
    prefab_key,
};

use crate::ability_entities::Target;
use crate::ability_entities::sweep::Body;
use crate::ability_entities::{
    ACTION_TIME_MOD, HOLD_SHARE, PROJECTILE_SPEED, RETRY_SHARE, SEARCH_MARGIN, Uses,
};
use crate::combat::{Anchor, CombatStats, MOB_HEIGHT, MeleeReach, Sweep, TARGET_RADIUS};
use crate::data::{Ai, Data, MobId, MoveTuning, Shot};
use crate::events::{EntityId, WorldEvent};
use crate::geom::Position;
use crate::motion::{FALL_LIMIT, STEP_DOWN, STEP_REST, Terrain, body_box, climb, overlaps, sweep};
use crate::walks::FLEE_TRIES;

pub mod affixes;
mod critter;
pub(crate) mod leap;
pub(crate) mod parts;
mod played;
pub mod sheet;

pub use critter::{Critter, Escape, Idle};

/// A mob's heal at home raises its HealthRegen (stat 4) by this many times its most (OBSERVED: aw
/// and na, 175 of 175 heals, `HealingState`).
pub const HEAL_REGEN: f64 = 2.0;

/// The share of its most a healing mob regains a second: a tenth of its HealthRegen a second (FACT
/// `FUN_1408c2810`, the client's rate; OBSERVED: aw's damaged arrivals ended when that rate
/// made them whole, 0.889 s for 0.875 s predicted).
pub const HEAL_SHARE: f64 = HEAL_REGEN * 0.1;

/// How often the mobs think: the official server's tick (OBSERVED, frames every 40.7 ms median,
/// s8-mob-motion section 1). trvd runs [`crate::Registry::tick`] this often.
pub const TICK: Duration = Duration::from_millis(40);

/// How much a pull's velocity changes, in blocks a second, before its mob's velocity is told anew
/// (ours), and so the least pull that moves it (ours).
const PULL_STEP: f32 = 0.5;

/// How long after a swing its hit lands: 0.32 s from `UseItemInSlot` to the damage in the one melee
/// hit the PS4 server stub measured (INFERRED for PC, docs/research/ps4-stub.md section 3; S1 caught
/// no clean melee hit, s8-mob-attacks section 3), for a mob that draws nothing and a move the engine
/// does not run; a drawn swing hits in its animation's window.
pub const HIT_DELAY: Duration = Duration::from_millis(320);

/// The search of a mob of no prefab, in blocks: the roster `meleeBasic`'s 0x56 f6 (FACT, 46 of
/// them). A known tension: the idle aggro OBSERVED came at 13.6 at most and none at 13.9.
pub const ROSTER_SEARCH: f32 = 14.0;

/// How often an idle mob looks for a target (ours: the exe's think period is unread; OBSERVED
/// aggro delays of 0.2 to 2.6 s fit).
const IDLE_PICK: Duration = Duration::from_millis(200);

/// A chaser asks its path anew this long after its last ask once its target moved more than √2,
/// and [`ROUTE_LATE`] past that whatever it did (FACT `FUN_1406138f0`: its stamp now + 0.5, then
/// stamp + 2); one whose walk found none waits for the late one (ours).
const ROUTE_SOON: Duration = Duration::from_millis(500);
const ROUTE_LATE: Duration = Duration::from_secs(2);

/// A brain's path: a chaser's to its target ([`Brain::route`]), or one's home after its give-up
/// ([`Brain::route_home`]).
#[derive(Debug, Clone, PartialEq)]
struct Route {
    /// Its target's entity, `None` for its home.
    target: Option<EntityId>,
    /// Its ask plus [`ROUTE_SOON`], and where its target or its home stood then.
    stamp: Instant,
    asked_at: [f32; 3],
    /// Its cells from its start's, `None` for none found; empty for its goal's cell its own.
    cells: Option<Vec<[i32; 3]>>,
    /// The cell it heads for next, and where it last set its course ([`Brain::set_motion`]).
    next: usize,
    steered_at: [f32; 3],
}

/// A mob on its way home that a block stops this near its home is there, and stops where it
/// stands (ours: 8 of the 9 official returns ended within 0.35 of the home block's middle,
/// OBSERVED s8-mob-motion 6.3).
const HOME_REACHED: f32 = 0.5;

/// Whether a mob at `here` stands at a walk's point `to` (a cell's foot middle): in its column,
/// within a step of its height (ours: a body wider than a block rests on a ledge a step over the
/// cell the walk picked, and two mobs that head for one cell's middle push each other off it for
/// good, as their crowd's push does; either way a pass by distance alone never comes).
fn stands_at(here: [f32; 3], to: [f32; 3]) -> bool {
    let column = |k: usize| here[k].floor() == to[k].floor();
    column(0) && column(2) && (here[1] - to[1]).abs() <= STEP_DOWN
}

/// A back-off picks its next spot this long after its last pick, once it passed that one (FACT
/// `FUN_140613a40`: world time + 0.5).
const FLEE_PICK: Duration = Duration::from_millis(500);

/// A back-off's leg (FACT `FUN_140613a40`, `FUN_140704e10`): the spot it heads for, `None` with
/// none found, once it passed it, or once a block held it (ours), where it stands
/// (`FUN_140705220`); where it set off; and when it may pick anew.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FleeLeg {
    spot: Option<[f32; 3]>,
    from: [f32; 3],
    next: Instant,
}

/// What a backing-off brain asks of the terrain for its next leg ([`crate::walks::flee_spot`]):
/// from where, along which heading, how far, and the try it begins at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FleeAsk {
    pub from: [f32; 3],
    pub away: f32,
    pub radius: f32,
    pub first: usize,
}

/// The place of the mob `index` of the `count` that chase one player, by entity id, so they do
/// not bunch into one spot: an offset from the player on the ground plane, `[dx, dz]`, the places
/// evenly around it at `radius`, the first at +z. `None` for a mob that chases alone, which runs
/// straight at the player and stops within its `close_in`.
pub fn surround_offset(index: usize, count: usize, radius: f32) -> Option<[f32; 2]> {
    if count < 2 || index >= count {
        return None;
    }
    // Both below the world's few dozen mobs, so the conversions are exact.
    let angle = index as f32 * std::f32::consts::TAU / count as f32;
    Some([angle.sin() * radius, angle.cos() * radius])
}

/// A mob's AI state as the players are shown it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MobState {
    /// Idle or wandering, back home.
    Idle,
    /// Chasing the player entity `target`.
    Chase {
        /// The target.
        target: EntityId,
    },
    /// It gave up and walks home.
    GiveUp,
    /// A walking minion goes to its owner (`Leader`).
    Follow,
    /// It died.
    Dead,
    /// A cave critter runs from a player at `pace` (its state 9, `escape`; `critter`).
    Escape {
        /// Its `npcmovement` share.
        pace: f32,
    },
    /// A cave critter stopped running, back at `pace` (its state 1; `critter`).
    Calm {
        /// Its `npcmovement` share.
        pace: f32,
    },
}

/// The owner a walking minion follows at a tick ([`Brain::lead`]): where it stands, the distance
/// it stops within, the one past which it sets off from standing, and the pace it goes at, in
/// blocks a second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Leader {
    pub(crate) at: [f32; 3],
    pub(crate) within: f32,
    pub(crate) starts: f32,
    pub(crate) speed: f32,
}

/// The collision box of a mob whose host gives none, in blocks (width, height, depth): 0x2A field
/// 0 of the prefab of every mob trvd spawns, the fae's, the spider's and the T-rex's alike
/// (OBSERVED in the install).
pub const MOB_BOUNDS: [f32; 3] = [0.5, 1.5, 0.5];

/// The gravity of a mob whose host gives none, in blocks per second squared: 0x2E field 3 of the
/// prefab of every mob trvd spawns (OBSERVED in the install), and the official mobs'
/// falls (29.0 median, s8-mob-motion section 7).
pub const MOB_GRAVITY: f32 = -29.0;

/// A shooting mob picks its tactic anew this often (FACT: the `shootattack` state's 6 s timer,
/// `FUN_140612be0`).
pub const TACTIC_PERIOD: Duration = Duration::from_secs(6);

/// Each pick of circling multiplies circling's weight by this, and a pick of standing sets it back
/// to 1 (FACT: `FUN_14061e570`).
pub const CIRCLE_DECAY: f32 = 0.7;

/// How near a mob crowding pushes it from, in blocks (FACT `FUN_14077b610`; [`crowding`]).
pub const CROWD_RADIUS: f32 = 2.0;

/// The most crowding pushes it on the ground plane (FACT `FUN_14077b610`), in blocks a second
/// (INFERRED: the exe adds the push to its motion input).
pub const CROWD_PUSH: f32 = 3.0;

/// Nearer than this a crowding neighbour gives no direction, though it counts (FACT
/// `FUN_14077b610`).
pub const CROWD_SAME_SPOT: f32 = 1e-5;

/// The push crowding gives a mob at `here` from the crowding live mobs at `others`, its own side's
/// (FACT `FUN_14077b610`): the average, over those within [`CROWD_RADIUS`], of the unit direction
/// away from each over its distance, on the ground plane at most [`CROWD_PUSH`] long, `[x, z]`.
/// One where it stands, within [`CROWD_SAME_SPOT`], gives no direction but counts in the
/// average (FACT; the exe's count takes every crowding creature its sphere's query finds, ours
/// those within its radius).
#[must_use]
pub fn crowding(here: [f32; 3], others: impl IntoIterator<Item = [f32; 3]>) -> [f32; 2] {
    let (mut sum, mut near) = ([0.0f32; 2], 0.0f32);
    for there in others {
        let away: [f32; 3] = std::array::from_fn(|k| here[k] - there[k]);
        let square: f32 = away.iter().map(|axis| axis * axis).sum();
        if square > CROWD_RADIUS * CROWD_RADIUS {
            continue;
        }
        near += 1.0;
        if square > CROWD_SAME_SPOT * CROWD_SAME_SPOT {
            sum = [sum[0] + away[0] / square, sum[1] + away[2] / square];
        }
    }
    let push = sum.map(|axis| axis / near.max(1.0));
    let length = push[0].hypot(push[1]);
    if length > CROWD_PUSH {
        push.map(|axis| axis * CROWD_PUSH / length)
    } else {
        push
    }
}

/// The live mobs by the square of [`CROWD_RADIUS`] they stand in on the ground plane: what may
/// crowd a mob stands in the squares about its own ([`crowding`] counts none farther).
pub(crate) struct CrowdSquares(HashMap<[i32; 2], Vec<usize>>);

impl CrowdSquares {
    /// The squares of `live`, each mob by its index there.
    pub(crate) fn new<T>(live: &[(T, [f32; 3])]) -> Self {
        let mut squares: HashMap<[i32; 2], Vec<usize>> = HashMap::new();
        for (index, (_, at)) in live.iter().enumerate() {
            squares.entry(Self::square(*at)).or_default().push(index);
        }
        Self(squares)
    }

    fn square(at: [f32; 3]) -> [i32; 2] {
        [at[0], at[2]].map(|axis| (axis / CROWD_RADIUS).floor() as i32)
    }

    /// The indices of the mobs in the squares about `at`'s, rising: in their order in `live`.
    pub(crate) fn near(&self, at: [f32; 3]) -> impl Iterator<Item = usize> {
        let [x, z] = Self::square(at);
        let about = (x - 1..=x + 1).flat_map(|x| (z - 1..=z + 1).map(move |z| [x, z]));
        let mut near: Vec<usize> = about
            .filter_map(|at| self.0.get(&at))
            .flatten()
            .copied()
            .collect();
        near.sort_unstable();
        near.into_iter()
    }
}

/// How a mob attacks.
#[derive(Debug, Clone, PartialEq)]
pub enum MobAttack {
    /// It runs at its target and swings at it within its reach ([`MobSeed::reach`]).
    Melee,
    /// It shoots at its target from afar (`shooterBasic`).
    Ranged(Ranged),
    /// It only chases its target: a zone spawn's mob whose brain the engine does not run
    /// (`MobSeed::zoned`).
    Chase,
}

/// What a shooting mob's attack takes.
#[derive(Debug, Clone, PartialEq)]
pub struct Ranged {
    /// It shoots at a target this near (3D), and chases one farther away, in blocks (FACT: the
    /// `shootattack` state's +0x180, `shooterBasic` field 1; the firefly's 12).
    pub range: f32,
    /// A target nearer than this, in blocks, may be backed away from (FACT: the state's +0x150,
    /// `shooterBasic` field 0; the firefly's 8).
    pub keep_away: f32,
    /// The chance that a pick of its tactic with the target that near backs away (FACT: the
    /// state's +0x1B0, `shooterBasic` field 3; the firefly's 0.2).
    pub back_away: f32,
    /// A chase ends this long after its aggro or its last shot (FACT: the state's +0x120,
    /// `shooterBasic` field 2; the firefly's 10 s).
    pub give_up: Duration,
    /// Time between two shots (OBSERVED: the firefly's shots 1.94 to 2.03 s apart).
    pub period: Duration,
    /// From the shot to its bullet's spawn (OBSERVED: the firefly's 0.525 to 0.528 s).
    pub wind_up: Duration,
    /// The bullet's speed, in blocks per second: its ability's shooter's, 0xBA s1 f0 (FACT, the
    /// install: the firefly's 45; OBSERVED, each of its bullets in S1).
    pub speed: f32,
    /// The bullet's prefab: its ability's shooter's first, 0xBA s1 f8 (FACT, the install: the
    /// firefly's `abilities/npc/firefly_shoot_bullet`).
    pub bullet: Arc<str>,
    /// How long a bullet flies at most, in seconds: its ability's shooter's life, 0xBA s1 f1 (FACT,
    /// the install: the firefly's 1 s; the client removes it 1 s later as a fallback,
    /// `FUN_140787340`).
    pub life: f32,
    /// Its walking slow in a fight: round its target or away from it, it walks at
    /// its AI's chase speed times this (OBSERVED: the firefly's ×0.4, 2.72 blocks/s, where its
    /// activation's and a give-up's slow is ×0.3).
    pub walk_slow: f32,
    /// How long each shot slows it, from the shot (OBSERVED: the firefly's 0.84 to 0.85 s, four
    /// shots).
    pub cast: Duration,
    /// The slow of a shot while it lasts, on top of its walking slow (OBSERVED: the firefly's
    /// ×0.6, 1.63 blocks/s).
    pub cast_slow: f32,
    /// Its ability, whose 0x11E gate its due shot asks (`Sim::gate`).
    pub ability: Arc<str>,
    /// Its shooter's f26: its aim leads its target by the target's velocity times this (FACT
    /// `FUN_14078d860`).
    pub lead: f32,
}

/// The numbers of a mob prefab's `shooterBasic` behaviour, 0xDE f0's f1, as the client's
/// `shootattack` state takes them (FACT, docs/research/s8-mob-attacks.md section 8.2); trvd
/// reads them from the install.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShooterBasic {
    /// Field 0: a target nearer than this, in blocks, may be backed away from.
    pub keep_away: f32,
    /// Field 1: it shoots at a target this near, in blocks.
    pub range: f32,
    /// Field 2: its chase ends this long after the aggro, in seconds.
    pub give_up: f64,
    /// Field 3: the chance that a pick of its tactic with a target that near backs away.
    pub back_away: f32,
}

/// The firefly's shooter, 0xBA s1 of `abilities/npc/firefly_shoot` (FACT, the install: 45
/// blocks/s, a life of 1 s, [`firefly_bullet`], a lead of 1), for content of no install: tests
/// and trvd's placeholder, as [`ShooterBasic::FIREFLY`].
#[must_use]
pub fn firefly_shooter() -> Shooter {
    Shooter {
        speed: 45.0,
        life: 1.0,
        bullets: vec![firefly_bullet().path],
        lead: 1.0,
        ..Shooter::default()
    }
}

/// The firefly's bullet, `abilities/npc/firefly_shoot_bullet` (FACT, the install: its 0xAE's
/// mask 0x40F, group 0x40, life 10, pierce 0 and no area; gravity 0), as [`firefly_shooter`].
#[must_use]
pub fn firefly_bullet() -> Prefab {
    Prefab {
        path: "abilities/npc/firefly_shoot_bullet".to_owned(),
        components: vec![TRANSFORM_COMPONENT, PROJECTILE_COMPONENT],
        projectile: Some(Box::new(Projectile::default())),
        gravity: Some(0.0),
        ..Prefab::default()
    }
}

impl ShooterBasic {
    /// The firefly's (FACT, its prefab: 8, 12, 10.0 and 0.2), for content of no install.
    pub const FIREFLY: Self = Self {
        keep_away: 8.0,
        range: 12.0,
        give_up: 10.0,
        back_away: 0.2,
    };

    /// The numbers of a prefab's `behaviour` when it is `shooterBasic`; `None` for any other.
    #[must_use]
    pub fn of(behaviour: &Behaviour) -> Option<Self> {
        behaviour.is("shooterBasic").then_some(Self {
            keep_away: behaviour.near,
            range: behaviour.reach,
            give_up: behaviour.give_up,
            back_away: behaviour.back_away,
        })
    }
}

/// How a shooting mob moves in its fight: the firefly's [`Ranged`] numbers, or a
/// drawing `shooterBasic`'s ([`BossPlan::shoots`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tactics {
    /// [`Ranged::range`].
    pub range: f32,
    /// [`Ranged::keep_away`].
    pub keep_away: f32,
    /// [`Ranged::back_away`].
    pub back_away: f32,
    /// [`Ranged::walk_slow`].
    pub walk_slow: f32,
    /// [`Ranged::cast_slow`]: 1 for a drawing mob, whose shots' mods go on its sheet.
    pub cast_slow: f32,
}

impl Ranged {
    /// How it moves.
    #[must_use]
    pub fn tactics(&self) -> Tactics {
        Tactics {
            range: self.range,
            keep_away: self.keep_away,
            back_away: self.back_away,
            walk_slow: self.walk_slow,
            cast_slow: self.cast_slow,
        }
    }

    /// A mob that fires `shot` of `ability` with its prefab's `shooterBasic` numbers, its
    /// ability's `shooter`'s first bullet flying at its speed for its life; `None` unless it has a
    /// bullet, the speed is finite and above 0 and the life a `Duration` above 0.
    #[must_use]
    pub fn of(ability: &str, shot: &Shot, basic: &ShooterBasic, shooter: &Shooter) -> Option<Self> {
        let life = Duration::try_from_secs_f32(shooter.life).ok()?;
        let bullet = Arc::from(shooter.bullets.first()?.as_str());
        (shooter.speed.is_finite() && shooter.speed > 0.0 && !life.is_zero()).then(|| Self {
            range: basic.range,
            keep_away: basic.keep_away,
            back_away: basic.back_away,
            give_up: Duration::from_secs_f64(basic.give_up.max(0.0)),
            period: Duration::from_millis(shot.period_ms),
            wind_up: Duration::from_millis(shot.wind_up_ms),
            speed: shooter.speed,
            bullet,
            life: shooter.life,
            walk_slow: shot.walk_slow,
            cast: Duration::from_millis(shot.cast_ms),
            cast_slow: shot.cast_slow,
            ability: Arc::from(ability),
            lead: shooter.lead,
        })
    }
}

/// The firefly's attack, for tests: its shot from the data, its prefabs' numbers.
#[cfg(test)]
pub(crate) fn firefly_attack() -> Ranged {
    let firefly = Data::builtin().named("firefly").unwrap();
    let (shot, basic) = (firefly.shot.as_ref().unwrap(), ShooterBasic::FIREFLY);
    Ranged::of(&firefly.ability, shot, &basic, &firefly_shooter()).unwrap()
}

/// What kind of mob [`crate::Registry::spawn_mobs`] brings into being.
#[derive(Debug, Clone, PartialEq)]
pub struct MobSeed {
    /// The host's name for the kind (trvd: the data's roster's name, `fae`), kept in every
    /// [`MobView`].
    pub kind: String,
    /// Its health at birth, which is also its most: finite and above 0
    /// ([`crate::WorldError::InvalidMaxHealth`]).
    pub max_health: f64,
    /// Its collision box, width, height and depth in blocks ([`MOB_BOUNDS`] unless the host gives
    /// its prefab's).
    pub bounds: [f32; 3],
    /// Its gravity, in blocks per second squared ([`MOB_GRAVITY`] unless the host gives its
    /// prefab's).
    pub gravity: f32,
    /// How it attacks ([`MobAttack::Melee`] unless the host says it shoots).
    pub attack: MobAttack,
    /// It swings at a target this near, in blocks: its prefab's `meleeBasic` f1, else the
    /// constructor's 2 ([`Behaviour::DEFAULT`]; FACT s8-mob-attacks section 8.1).
    pub reach: f32,
    /// It backs away from a target nearer than this, in blocks (FACT `FUN_140613750`): a walking
    /// minion's brain's f0, 0 for a mob (ours, mobs as they were).
    pub near: f32,
    /// It looks for a target this near, in blocks: its prefab's 0x56 f6 ([`MobSeed::with_kind`]),
    /// else [`ROSTER_SEARCH`]; a drawing Titan's or zone spawn's its plan's ([`BossPlan`]).
    pub search: f32,
    /// Its stats in a hit, as attacker and as target ([`crate::combat::damage_dealt`],
    /// [`crate::combat::damage_taken`]; [`base_stats`] unless a tier's are given, [`TierStats`],
    /// or its own numbers, [`MobSeed::with_numbers`]).
    pub stats: CombatStats,
    /// The stats of `stats` its birth tells over mobs.yaml's `birth_stats` (0x0E f0): a tiered
    /// mob's [`TierStats::told`], a Titan's and its summons' own numbers, a ranked creature's
    /// copies; none for any other mob, whose birth tells the data's (OBSERVED: S1's births).
    pub told: BTreeSet<usize>,
    /// What one of its swings or shots deals: its kind's attack's [`DamageInfo`]
    /// ([`MobSeed::with_kind`]), else [`mob_swing`].
    pub swing: DamageInfo,
    /// How its mind works: the AI tuning of [`MobSeed::new`]'s data, which its brain keeps. The
    /// instance and the host read the same values from the registry's data, so it is that data's.
    pub(crate) ai: Ai,
    /// Its moves ([`BossMove`]) when its prefab has several ability sequences; for one with one,
    /// its move where [`MobKind::of`] gives one, else none: it swings its basic attack.
    pub moves: Vec<BossMove>,
    /// A `meleeBoss`'s, a `meleeBasic`'s or a `throwerBasic`'s brain, which draws its sequences
    /// instead ([`BossPlan`]).
    pub plan: Option<Arc<BossPlan>>,
    /// Its health at birth when below its most (`!titan`'s share).
    pub health: Option<f64>,
    /// Whether it is a boss ([`MobRole::is_boss`]): as the client's `meleeboss` it neither
    /// wanders nor walks home.
    pub boss: bool,
    /// Its prefab, which its kind gives ([`MobKind::of`]); `None` by [`MobSeed::new`]. Its birth
    /// takes the prefab's own tags, 0xD4 f0 and f1, which an effect's immunity tags are checked
    /// against beside the tags of the effects it holds (FACT `FUN_1407a2200`; [`crate::effects`]):
    /// a piñata's `pinata_abuse_prevention` keeps the iceshards explosion off it (INFERRED,
    /// docs/research/abilities-icemage.md section 4.1).
    pub prefab: Option<Arc<Prefab>>,
    /// What a player's bullet, swing and blast can touch of it: its prefab's capsule or compound,
    /// mask and group when its kind gives them ([`MobKind::of`]), else [`Body::MOB`] (ours).
    pub body: Body,
    /// The tags its birth adds to its prefab's: a Titan's floor set's world tags.
    pub tags: Vec<String>,
    /// The name key its birth gives it, for a prefab that holds none (0x56 f4).
    pub name: Option<String>,
    /// The level its birth tells (0x56 f10): a tiered mob's zone level ([`MobSeed::of_tier`]), a
    /// Titan's its floor set's, and the same for the mobs its zone spawns bear, −1 for a creature
    /// its chain's ranked impact bears (OBSERVED: the official births of hostile mobs and their
    /// summons told their zone level, the ability-made ones −1); none at level 0.
    pub level: Option<i32>,
    /// Its owner, a zone spawn's caster (0x11A f3; `MobSeed::zoned`).
    pub owner: Option<EntityId>,
    /// What a hit takes of it, its prefab's 0x02 clamp: a Titan's and a mob's a chain bears;
    /// no other's (ours: 292 creatures hold an f24 of 0, the hub's too).
    pub clamp: Option<HitClamp>,
    /// Whether crowding pushes it ([`crowding`]): its prefab's 0x56 f16 ([`MobSeed::with_kind`];
    /// FACT `FUN_14077b3c0`, 907 of the install's 1,619 npc creatures), a Titan's and its zone
    /// summons' only as shadow_tower.yaml's `crowding` says (ours).
    pub crowds: bool,
    /// Whether it walks ([`MobKind::walks`]), never where its brain stands ([`Stance`]).
    pub walks: bool,
    /// What its brain lets it do ([`MobKind::stance`]; [`Stance::Walks`] by [`MobSeed::new`]).
    pub stance: Stance,
    /// Its side, 0x0C f1 as the world holds it: the mobs' ([`crate::effects::MOB_TEAM`]) but for a
    /// delve's NPC, which keeps its prefab's, the players' ([`crate::delves::births::seed`]):
    /// a player's hit takes no creature on the players' side and no chain counts it a foe.
    pub team: i64,
    /// Whether a mob's chain's ranked impact bears it: one that never
    /// walks stays where it is when it loses its target, never walking home to be made whole
    /// (ours).
    pub ranked: bool,
    /// Whether its birth spot takes a stationary target that goes with it
    /// ([`crate::ability_entities::finder`]): trvd's `!titan`, as data/shadow_tower.yaml's
    /// `titan_marker` says.
    pub marked: bool,
    /// How much larger than its prefab it is drawn: an affixed birth's
    /// ([`MobSeed::affixed`]), else 1.
    pub scale: f32,
    /// The boss modification its birth takes by name (mob_tiers.yaml's `mods`), in place of the
    /// draw an affixed birth makes ([`affixes`]); one the table lacks takes none.
    pub affix: Option<String>,
    /// A delve birth's own ([`crate::delves::births`]): its form, Dark and spawn effects; its
    /// `told` the stats over its prefab's own.
    pub delve: Option<Box<crate::delves::births::DelveBirth>>,
}

/// A seed's stats without a tier, [`MobSeed::new`]'s (a player's walker's brain, a host's own
/// seed): the incoming and outgoing factors at 1, every other stat 0, so that a hit on it is the
/// attacker's side alone and its swing deals its [`DamageInfo`] as it is (ours). A roster mob is
/// born of its tier ([`TierStats`]), an untiered one of level 0's.
#[must_use]
pub fn base_stats() -> CombatStats {
    let mut values = [0.0; crate::stats::STAT_COUNT];
    values[crate::combat::INCOMING_DAMAGE] = 1.0;
    values[crate::combat::OUTGOING_DAMAGE] = 1.0;
    CombatStats::from_values(values)
}

/// A mob's swing where its kind gives no attack: `abilities/npc/basic_attack_melee`'s DamageInfo,
/// physical damage times 1 with no share of the target's health and no flat amount (FACT, the
/// install: f11 0, f12 1, f5 0; every roster mob's attack but the firefly's spell bullet holds the
/// same). A hit makes it the mob's stat 0 times its stat 12 before the target's side (FACT
/// `FUN_1408bfb90`, [`crate::combat::damage_dealt`] and [`crate::combat::damage_taken`]; OBSERVED
/// 1 : 2 : 4 hits at Uber 9).
#[must_use]
pub fn mob_swing() -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        factor: 1.0,
        ..DamageInfo::DEFAULT
    }
}

/// One of a boss's moves. FACT the install: a boss prefab's brain (0x56) holds its ability
/// sequences in f19, each `{0: [ability paths], 2: an int, 4: a condition}`, and its ability
/// slots (0x16) are empty: the server fills them, slot `i` with the `i`th distinct ability of the
/// sequences (FACT `FUN_14077a9e0`). How the server picks a sequence is UNKNOWN; ours: a
/// sequence's int is its weight in a draw among the moves whose reach covers the target, and a
/// move's reach, area, delay and power come from its ability's prefab.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BossMove {
    /// The ability slot its ability stands in, which `UseItemInSlot` names.
    pub slot: u8,
    /// Its weight in a draw (its sequence's f2).
    pub weight: u32,
    /// It is drawn only for a target this near, in blocks; where it lands itself, not thrown,
    /// with its body level with the mob's (`Brain::within`).
    pub reach: f32,
    /// It hits a player this near, in blocks, where it lands itself, not thrown: with its body
    /// level with the mob's (`Brain::within`).
    pub area: f32,
    /// From the move to its hit.
    pub delay: Duration,
    /// Its ability throws or shoots: off the engine, it fires its projectile at its delay
    /// (`Act::Fire`); any other lands where the boss stands.
    pub thrown: bool,
    /// Its hit as a multiple of the boss's swing.
    pub power: f32,
    /// From the move to its use's end, when its sequence's next starts: a 0x6C's `interruptible`
    /// in its swing, else its end (FACT `FUN_14076f890`); a 0x184's release
    /// ([`libretrv_content::tables::ChannelUse::release`]); a 0x164's [`TimedUse::lasts`]; a 0x78's
    /// latest, its hit ending it sooner (`Brain::end_leap`); else its hit and the AI's
    /// `boss_recovery` (ours, until the 0x10E is timed).
    pub lasts: Duration,
    /// How long its ability cools from the move: 0x6C f23, 0x10E s1 f3, 0x184 s1 f17 or 0x78 s1
    /// f24, or a 0x164's s1 f8 from its use's end (FACT `FUN_14063b1b0`, `FUN_14075cd50`).
    pub cooldown: Duration,
    /// Whether a mob uses it on the engine (`crate::ability_entities`), drawn or picked: its
    /// sequence's every ability a mob's use the engine runs whole, with its swing read, its shots
    /// read whole ([`libretrv_content::tables::ShotTimes::whole`]) or its 0x164's states read,
    /// each key its states fire run whole ([`Readiness::of_brain_use`], [`CreatureKeys::runs`]),
    /// and each creature its chain bears as a mob ([`Prefabs::reach_mob`]) one of the roster's,
    /// which alone can be born; else it lands as above (ours, the gate per sequence).
    pub engine: bool,
    /// Whether it aims at nothing, a 0x10E with no 0x1B0 of its own: its sequence goes on to it
    /// when its target is lost (ours).
    pub aimless: bool,
}

/// One ability sequence of a mob that draws them, a `meleeBoss`, a roster `meleeBasic` or a zone
/// spawn's mob.
#[derive(Debug, Clone, PartialEq)]
pub struct BossSequence {
    /// f2; 0, never drawn, for one holding a swing whose state its creature's set lacks (FACT
    /// `FUN_14076dda0`).
    pub weight: u32,
    /// f4, what must hold for its draw.
    pub condition: Option<Condition>,
    /// Its first ability's 0x11E shape, which must find the target where it stands
    /// (`Sim::gate_anchors`); `None` always finds it.
    pub gate: Option<BrainShape>,
    /// Its first ability, whose 0x11E gate of no shape, `Shoot`, `Throw` or `finder`, must find
    /// its target (`Sim::aim_gate`).
    pub first: Option<String>,
    /// Its abilities' moves, in turn.
    pub moves: Vec<BossMove>,
}

/// A `meleeBoss`'s brain from its prefab.
#[derive(Debug, Clone, PartialEq)]
pub struct BossPlan {
    /// Its sequences, by index.
    pub sequences: Vec<BossSequence>,
    /// 0x56 f3: seconds between draws, times its stat 24.
    pub action: f32,
    /// 0x56 f6 + 10: it takes a target this near (FACT `FUN_14061de30`); ours for its first one
    /// too, which `idlewander` may take within f6 alone (INFERRED).
    pub search: f32,
    /// 0xDE f2: how often it takes the nearest player anew.
    pub retarget: Duration,
    /// 0xDE f0: it backs away from a target nearer.
    pub near: f32,
    /// 0x56 f13: the share of its speed it backs away at, facing its way, its flee path's next
    /// cell (FACT `FUN_140613240`, speed mode 4; `FUN_140612780`, `FUN_140705120`).
    pub back: f32,
    /// It holds within this of a moving target, and within its reach of a standing one:
    /// √(reach² − 0.3 × (reach² − f0²)) (FACT `FUN_140613750`).
    pub hold: f32,
    /// Its prefab holds [`STAY_IN_COMBAT`]; a roster birth gives up as one without (ours, where
    /// FACT `FUN_140612f90` stops its give-up's clock: the tower's roster spider walks home).
    pub stays: bool,
    /// A `throwerBasic`'s 0xDE f3: the chance at a pick that it backs off ([`BACK_OFF`]); it holds
    /// within f1 of any target.
    pub throws: Option<f32>,
    /// A `shooterBasic`'s moves, the firefly's by its 0xDE f0, f1 and f3, walking at 0x56 f13 (FACT
    /// `FUN_140613240` backing off; the firefly's OBSERVED ×0.4 circling is its f13 too).
    pub shoots: Option<Tactics>,
    /// Its brain's give-up state is `return` (FACT `FUN_14074daf0`, `FUN_14074f1a0`: a
    /// `meleeBasic`'s or `shooterBasic`'s state 6): past its leash it walks back to where it took
    /// its target, then takes the nearest player anew (ours, the roster's walk home).
    pub returns: bool,
    /// A zone spawn's `meleeBasic`'s: its next draw comes [`BossPlan::action`] after its use's
    /// end, not after its draw (OBSERVED 103-463 capture: the pinmen's slams 3.04 s
    /// apart in 8 of 19 gaps, the rest retries, and a swipe to a slam 1.66 s; INFERRED the brain's
    /// rule, as the pinfae, a `shooterBasic`, drew every 2.02 s from their draws).
    pub from_end: bool,
    /// A roster birth's, a `meleeBasic`'s: its draw timer re-arms as a Titan's
    /// (`Brain::rearm_draws`; OBSERVED the roster's basic uses 1.31 to 1.34 s apart, 9 gaps of 6
    /// kinds), its take and its picks leave its home at its spawner's, and its first target is
    /// within its seed's search (OBSERVED 8 of 9 returns to the home block, idle aggro at
    /// 13.6 at most).
    pub roster: bool,
    /// Its 0x270 phases' ways on, by phase; `None` without 0x270. It is born in phase 0
    /// (INFERRED).
    pub phases: Option<Vec<Vec<BossWay>>>,
    /// A `meleeBoss`'s `idlewander`, its state past its leash; `None` for any other brain.
    pub wander: Option<Wander>,
}

impl BossPlan {
    /// Whether it is a `meleeBoss`'s, a Titan's: the one brain with an `idlewander`.
    #[must_use]
    pub fn titan(&self) -> bool {
        self.wander.is_some()
    }
}

/// A `meleeBoss`'s `idlewander` (FACT SW exe reads row 18): each AI `wander_think`
/// it walks to a random point within [`WANDER_RADIUS`] with chance [`WANDER_WALKS`], standing
/// within [`WANDER_REACHED`] of it, else stands, turning with chance [`WANDER_TURNS`]. A walk
/// thinks nothing until it stands (INFERRED, the walk step `FUN_14061cd00`), one a block stops
/// stands there, and its next think comes a `wander_think` after it stands (ours).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wander {
    /// 0x56 f6: it takes a target this near (INFERRED `FUN_14077a590`).
    pub sight: f32,
    /// 0x56 f12: the share of its speed it walks at (FACT `FUN_14061ca00`, `FUN_14077af10`).
    pub pace: f32,
}

/// A way on from a `meleeBoss`'s phase ([`PhaseWay`]): to `next` when its condition holds on it,
/// or when its use of the ability in slot `used` ends (INFERRED); with neither, never.
#[derive(Debug, Clone, PartialEq)]
pub struct BossWay {
    /// The phase it leads to.
    pub next: i64,
    /// A `requirement`'s condition.
    pub condition: Option<Condition>,
    /// An `interaction`'s ability's slot.
    pub used: Option<u8>,
}

impl BossWay {
    /// `way` of a prefab whose slot `i` holds `slots[i]`.
    fn of(way: &PhaseWay, slots: &[&str]) -> Self {
        let (condition, used) = match &way.rule {
            PhaseRule::Requirement(condition) => (Some(condition.clone()), None),
            PhaseRule::Interaction(ability) => {
                let slot = slots.iter().position(|s| s.eq_ignore_ascii_case(ability));
                (None, slot.and_then(|slot| u8::try_from(slot).ok()))
            }
            PhaseRule::Other(_) => (None, None),
        };
        Self {
            next: way.next,
            condition,
            used,
        }
    }
}

/// The tag that keeps a mob's attack state from giving up by time (FACT `FUN_140612f90`).
pub const STAY_IN_COMBAT: &str = "stay in combat";

/// A `meleeBoss` with no target thinks this often (FACT `FUN_140613300`).
pub const NO_TARGET_THINK: Duration = Duration::from_millis(750);

/// The bit of a mob's 0x56 f17 turn word its played state's `rotate_off` sets and its
/// `rotate_on` clears (FACT `FUN_14077ae10`).
pub const ROTATE_OFF: u32 = 1;

/// The bit of that word a prefab tagged [`NO_ROTATE_TAG`] holds from its birth (FACT
/// `FUN_14077bff0`).
pub const NO_ROTATE: u32 = 1 << 3;

/// The tag of a mob that never turns.
pub const NO_ROTATE_TAG: &str = "norotate";

/// One of this many of those thinks steps (FACT `FUN_140613300`, `FUN_140905e00(5)`).
pub const NO_TARGET_STEP: f32 = 5.0;

/// A think of [`Wander`] walks with this chance, its f1 (FACT `FUN_14061cbb0`; `meleeBoss` keeps
/// `idlewander`'s defaults).
pub const WANDER_WALKS: f32 = 0.2;

/// A think of [`Wander`] that stands turns with this chance, its f2 (FACT `FUN_14061cbb0`).
pub const WANDER_TURNS: f32 = 0.1;

/// A walk of [`Wander`] goes to a random point this near, its f0 (FACT `FUN_14061cbb0`).
pub const WANDER_RADIUS: f32 = 5.0;

/// A walk of [`Wander`] stands this near its point, √0.1 (FACT `FUN_14061cd00`).
pub const WANDER_REACHED: f32 = 0.316_227_77;

/// A thrower backs off from a target nearer than its 0xDE f0 for at most this, then picks again
/// (FACT `FUN_14061b180`); it picks every [`TACTIC_PERIOD`] (FACT `FUN_140612be0`).
pub const BACK_OFF: Duration = Duration::from_secs(2);

/// The brain whose attack state is `throwattack` (FACT `FUN_14074f380`).
const THROWER_BRAIN: &str = "throwerBasic";

/// The brains whose state 6 is `return` ([`BossPlan::returns`]).
const RETURN_BRAINS: [&str; 2] = ["meleeBasic", "shooterBasic"];

/// What a mob's brain class, 0xDE f0, lets it do beside its attack ([`MobKind::stance`]). The
/// client builds a brain's states from its class (FACT `FUN_14074f4a0` for `turret`,
/// `FUN_14074de00` for `immobile`); a delve's births carried those states (OBSERVED delves
/// capture: the spitsFire turrets' `idleimmobilehostile` and `shootattackimmobile`, 100 of 100;
/// the NPCs' `idleimmobile` and `emote`, Pell's 9 of 9 and the cannot-advance one's 1 of 1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Stance {
    /// It walks: it wanders, chases, backs off and walks home (every other brain).
    #[default]
    Walks,
    /// A `turret`'s: it never steps. It turns to its target alone and attacks from where it
    /// stands, within its gate's reach ([`MobKind::of`]); with no target it neither turns nor
    /// steps; it drops a target when no player is within its search, and gives up where it
    /// stands (FACT `FUN_14077a140`; `FUN_140619360`: its attack state turns only to its target
    /// and has no move step; no `return` state). Its sheet holds no walking slow (OBSERVED: 118
    /// of 118 turrets' activations without 0x0E).
    Turret,
    /// An `immobile`'s, where its birth keeps its brain's states, a delve's ([`Stance::roster`]):
    /// no attack state, so it never takes a target, steps, turns or attacks, and a hit does not
    /// provoke it (FACT `FUN_14074de00`: `idleimmobile` and `emote` alone). Its sheet holds no
    /// walking slow (OBSERVED: 10 of 10 NPCs' activations without 0x0E).
    Immobile,
}

impl Stance {
    /// The stance of the brain `behaviour`, a prefab's 0xDE; one of none walks.
    #[must_use]
    pub fn of(behaviour: Option<&Behaviour>) -> Self {
        match behaviour {
            Some(brain) if brain.is("turret") => Self::Turret,
            Some(brain) if brain.is("immobile") => Self::Immobile,
            _ => Self::Walks,
        }
    }

    /// Whether it ever walks, and so holds the walking slow.
    #[must_use]
    pub fn walks(self) -> bool {
        self == Self::Walks
    }

    /// The stance of a roster birth of this brain ([`MobKind::all`]). trvd tells a roster birth
    /// the mob states (`idlewander`, its attack, `heal`, `return`; OBSERVED hub captures, the
    /// greybox hoppets among them, whose prefab's brain is `immobile`), so an `immobile` brain
    /// walks and fights there as a mob; a `turret` still stands, its class having no move step
    /// (FACT `FUN_140619360`). A delve birth keeps its brain's own ([`crate::delves::births`]).
    #[must_use]
    pub fn roster(self) -> Self {
        match self {
            Self::Immobile => Self::Walks,
            other => other,
        }
    }
}

/// How far a `turret`'s first ability's gate finds a target from where it stands: the extent of
/// its 0x11E shape, else of its gate finder's (FACT `FUN_140619360`: its attack state uses its
/// sequence once the gate finds its target; ours the extent from its feet, its bone's offset left
/// out: 4 for the spitsFire turret's capsule and the blastflowers' sphere). `None` for one of no
/// shaped gate.
fn gate_reach(prefab: &Prefab, prefabs: &Prefabs) -> Option<f32> {
    let first = prefabs.get(prefab.sequences.first()?.abilities.first()?)?;
    let gate = first.brain_shape.as_ref().map(|gate| gate.shape.extent());
    let finder = || {
        first
            .gate_finder
            .as_deref()?
            .shape
            .as_ref()
            .map(|s| s.extent())
    };
    gate.or_else(finder)
        .filter(|reach| reach.is_finite() && *reach > 0.0)
}

/// How many halvings find where a drive's box leaves the ground ([`Brain::drive`]; ours, to a
/// 256th of its way).
const EDGE_STEPS: usize = 8;

/// What a kind of mob is beyond its tier, from its prefab ([`MobKind::of`]), which every birth of
/// the kind takes ([`MobSeed::with_kind`]).
#[derive(Debug, Clone, PartialEq)]
pub struct MobKind {
    /// How it attacks.
    pub attack: MobAttack,
    /// Its collision box.
    pub bounds: [f32; 3],
    /// Its gravity.
    pub gravity: f32,
    /// Its melee reach ([`MobSeed::reach`]).
    pub reach: f32,
    /// A boss's moves ([`BossMove`]), its sequences' first, or the one move thrown on the engine
    /// of a mob of one sequence and no plan; empty for any other mob.
    pub moves: Vec<BossMove>,
    /// A `meleeBoss`'s, a `meleeBasic`'s or a `throwerBasic`'s brain, which a roster birth draws
    /// by.
    pub plan: Option<Arc<BossPlan>>,
    /// Another brain's, whose every sequence runs on the engine, which a zone spawn's birth draws
    /// by (`MobSeed::zoned`).
    pub zone_plan: Option<Arc<BossPlan>>,
    /// Its prefab, which each of its births carries ([`MobSeed::prefab`]).
    pub prefab: Arc<Prefab>,
    /// Its prefab's body, when its rigid body 0x0A is a capsule or a box, or a compound's shapes
    /// in its skeleton's rest pose ([`MobSeed::body`]).
    pub body: Option<Body>,
    /// Its ability's hit (a shooter's, its bullet's), which its swing is.
    pub hit: Option<DamageInfo>,
    /// Whether it walks ([`CreatureKeys::walks`]).
    pub walks: bool,
    /// What its brain lets it do ([`Stance::of`] its prefab's 0xDE; a roster kind's
    /// [`Stance::roster`]).
    pub stance: Stance,
}

/// What a mob's kind reads beside its prefabs ([`MobKind::of`]).
pub type KindTables<'a> = (
    &'a BlockAttacks,
    &'a CreatureSwings,
    &'a CreatureKeys,
    &'a CreatureShots,
);

/// The thrower component, which a boss's thrown move's ability holds (FACT, the install:
/// `abilities/NPC/spike_bomb`).
const THROWER: u64 = 0x72;

/// The entity kind of a creature's prefab, a mob's among them (OBSERVED: 1,619 of the 1,629 npc
/// prefabs, and every full-form npc spawn, docs/research/s7-mob-assets.md sections 1.3 and 2).
pub const CREATURE_KIND: u8 = 0x58;

impl MobKind {
    /// The kind of each mob of `data`'s roster whose prefab in `prefabs` is a creature's: the
    /// mobs the world spawns, each in its roster stance ([`Stance::roster`]). trvd's births check more of a prefab (its components and counts),
    /// and its startup warns of a mob of a kind whose birth it refuses, which no player would see.
    #[must_use]
    pub fn all(
        data: &Data,
        prefabs: &Prefabs,
        attacks: &BlockAttacks,
        swings: &CreatureSwings,
        keys: &CreatureKeys,
        shots: &CreatureShots,
    ) -> BTreeMap<MobId, Self> {
        data.roster()
            .filter_map(|(id, mob)| {
                let prefab = prefabs
                    .get(&mob.prefab)
                    .filter(|p| p.kind == CREATURE_KIND)?;
                let tables = (attacks, swings, keys, shots);
                let mut kind = Self::of(mob, prefab, prefabs, tables, data);
                kind.stance = kind.stance.roster();
                Some((id, kind))
            })
            .collect()
    }

    /// The kind of `mob` born from `prefab`: its attack, from afar ([`Ranged::of`]) when the data
    /// gives it a shot, its prefab's behaviour is `shooterBasic` and its ability's shooter a speed,
    /// a life and a first bullet with a projectile, else in melee; its box and gravity
    /// ([`MOB_BOUNDS`] and [`MOB_GRAVITY`] where the prefab has no bounds or transform; a transform
    /// without f3 gives the schema's −10, as the client reads it); its `meleeBasic` or `meleeBoss`
    /// reach (f1, which both copy into their attack state, FACT `FUN_14074daf0`, `FUN_14074d7d0`),
    /// a `turret`'s its first ability's gate's, its brain's [`Stance`], the prefab itself, for a
    /// prefab of more than one ability sequence a boss's moves ([`BossMove`]), and a `meleeBoss`'s
    /// or a `meleeBasic`'s brain ([`BossPlan`], its uses timed by `swings` and `shots`, and a timed
    /// use's states by `keys`, whose keys are its work), and another brain's for a zone spawn's
    /// births.
    #[must_use]
    pub fn of(
        mob: &crate::data::Mob,
        prefab: &Prefab,
        prefabs: &Prefabs,
        (attacks, swings, keys, shots): KindTables<'_>,
        data: &Data,
    ) -> Self {
        let behaviour = prefab.behaviour.as_ref();
        let stance = Stance::of(behaviour);
        let reach = behaviour
            .filter(|behaviour| behaviour.is("meleeBasic") || behaviour.is("meleeBoss"))
            .map_or(Behaviour::DEFAULT.reach, |melee| melee.reach);
        // A turret attacks from where it stands, as far as its gate finds its target.
        let gate = (stance == Stance::Turret).then(|| gate_reach(prefab, prefabs));
        let reach = gate.flatten().unwrap_or(reach);
        // Each sequence's abilities in turn: every ability has a slot, so they line up.
        let tables = (attacks, swings, keys, shots);
        let mut moves = boss_moves(mob, prefab, reach, prefabs, tables, data).into_iter();
        let boss = behaviour.is_some_and(|behaviour| behaviour.is("meleeBoss"));
        let casts = |used: &Prefab| {
            let cast = used.self_cast.as_deref();
            cast.is_some_and(|cast| cast_ends(keys, prefab, cast).is_some())
        };
        // A state read runs whole what its keys apply; a timed use's states must be read.
        let fires = |state: &str| {
            keys.get(&prefab.path, state).is_none() || keys.runs(prefab, state, prefabs)
        };
        let plays = |used: &Prefab| {
            let read = match &used.timed {
                Some(timed) => timed.states().all(|s| keys.runs(prefab, s, prefabs)),
                None => {
                    let shot = shots.get(&prefab.path, &used.path);
                    let shoots = shot.is_some_and(libretrv_content::tables::ShotTimes::whole);
                    let leaps = leap_ends(keys, prefab, used).is_some();
                    let throws = throw_ends(keys, prefab, used).is_some();
                    let patterned = pattern_times(keys, &prefab.path, used).is_some();
                    let swung = swings.get(&prefab.path, &used.path).is_some();
                    swung || casts(used) || shoots || leaps || throws || patterned
                }
            };
            read && used.use_states().all(fires)
        };
        // Each creature its chain bears, by its keys too, is the roster's.
        let roster = |creature: &&Prefab| {
            (data.roster()).any(|(_, mob)| prefab_key(&mob.prefab) == creature.path)
        };
        let bears = |used: &Prefab| {
            let fired = used
                .use_states()
                .flat_map(|state| keys.fired(prefab, state));
            let reach = prefabs.reach_mob(std::iter::once(used.path.as_str()).chain(fired));
            reach.borne.iter().all(roster)
        };
        let sequences: Vec<BossSequence> = (prefab.sequences.iter())
            .map(|sequence| {
                let engine = behaviour.is_some()
                    && sequence.abilities.iter().all(|ability| {
                        let used = prefabs.get(ability);
                        used.is_some_and(|used| plays(used) && bears(used))
                            && Readiness::of_brain_use(ability, prefabs).chain_ready()
                    });
                let moves = moves.by_ref().take(sequence.abilities.len());
                let first = prefabs.get(&sequence.abilities[0]);
                let absent = |ability: &String| swings.absent(&prefab.path, ability);
                let played = !sequence.abilities.iter().any(absent);
                BossSequence {
                    weight: if played { sequence.weight } else { 0 },
                    condition: sequence.condition.clone(),
                    gate: first.and_then(|first| first.brain_shape.clone()),
                    first: sequence.abilities.first().cloned(),
                    moves: moves.map(|mv| BossMove { engine, ..mv }).collect(),
                }
            })
            .collect();
        let moves: Vec<BossMove> = if prefab.sequences.len() > 1 {
            sequences
                .iter()
                .filter_map(|s| s.moves.first())
                .copied()
                .collect()
        } else {
            Vec::new()
        };
        // One sequence's move thrown on the engine, which a mob of no plan shoots or throws as a
        // mob of moves picks them rather than swing its plain attack (ours: a `shooterBasic`'s
        // roster birth, which does not draw).
        let single = match &sequences[..] {
            [only] => only
                .moves
                .first()
                .copied()
                .filter(|mv| mv.thrown && mv.engine),
            _ => None,
        };
        let stays = prefab
            .tags
            .iter()
            .any(|tag| tag.eq_ignore_ascii_case(STAY_IN_COMBAT));
        // Another brain draws, for a zone spawn's births, only where its every sequence runs whole.
        let whole = sequences.iter().any(|sequence| !sequence.moves.is_empty())
            && (sequences.iter()).all(|sequence| sequence.moves.iter().all(|mv| mv.engine));
        let throws = behaviour.filter(|b| b.is(THROWER_BRAIN));
        let basic = behaviour.and_then(ShooterBasic::of);
        let melee = behaviour.is_some_and(|behaviour| behaviour.is("meleeBasic"));
        let plan = behaviour.filter(|_| boss || melee || throws.is_some() || whole);
        let plan = plan.map(|brain| {
            let near = brain.near;
            let slots = prefab.brain_abilities();
            let phases = prefab.phases.as_ref().map(|phases| {
                let ways =
                    |ways: &[PhaseWay]| ways.iter().map(|w| BossWay::of(w, &slots)).collect();
                phases.iter().map(|phase| ways(phase)).collect()
            });
            BossPlan {
                sequences,
                action: prefab.action_time.unwrap_or(0.0),
                search: prefab.search.unwrap_or(0.0) + SEARCH_MARGIN,
                retarget: Duration::try_from_secs_f64(brain.give_up).unwrap_or_default(),
                near,
                back: prefab.back_pace.unwrap_or_default(),
                hold: throws.map_or_else(|| hold(reach, near), |throws| throws.reach),
                stays,
                throws: throws.map(|throws| throws.back_away),
                shoots: basic.map(|basic| Tactics {
                    range: basic.range,
                    keep_away: basic.keep_away,
                    back_away: basic.back_away,
                    walk_slow: prefab.back_pace.unwrap_or_default(),
                    cast_slow: 1.0,
                }),
                returns: RETURN_BRAINS.iter().any(|class| brain.is(class)),
                from_end: brain.is("meleeBasic"),
                roster: false,
                phases,
                wander: boss.then(|| Wander {
                    sight: prefab.search.unwrap_or(0.0),
                    pace: prefab.idle_pace.unwrap_or_default(),
                }),
            }
        });
        // A roster birth draws as a `meleeBoss`, a `meleeBasic` or a `throwerBasic`, its period
        // from its draw (OBSERVED aw and na: lair and mini bosses' uses f3 × stat 24 apart from
        // draw to draw, 13 gaps at 1.3 s and 5 at 2.0 s, the mushroom cave boss's throws among
        // them), a zone spawn's where whole.
        let zone_plan = (plan.clone()).filter(|_| !boss && whole).map(Arc::new);
        let (roster, from_end) = (!boss, false);
        let plan = plan.filter(|_| boss || melee || throws.is_some());
        let plan = plan.map(|plan| {
            Arc::new(BossPlan {
                roster,
                from_end,
                ..plan
            })
        });
        let shooter = prefabs
            .get(&mob.ability)
            .and_then(|ability| ability.shooter.as_deref())
            .filter(|shooter| {
                let bullet = shooter.bullets.first().and_then(|path| prefabs.get(path));
                bullet.is_some_and(|bullet| bullet.projectile.is_some())
            });
        let ranged = match (mob.shot.as_ref(), basic, shooter) {
            (Some(shot), Some(basic), Some(shooter)) => {
                Ranged::of(&mob.ability, shot, &basic, shooter)
            }
            _ => None,
        };
        let attack = ranged.map_or(MobAttack::Melee, MobAttack::Ranged);
        let moves = match single {
            Some(mv) if plan.is_none() && attack == MobAttack::Melee => vec![mv],
            _ => moves,
        };
        Self {
            attack,
            bounds: prefab.bounds.unwrap_or(MOB_BOUNDS),
            gravity: prefab.gravity.unwrap_or(MOB_GRAVITY),
            reach,
            moves,
            plan,
            zone_plan,
            prefab: Arc::new(prefab.clone()),
            body: prefab.rigid_body.as_ref().and_then(|rigid| {
                let rest = |bone: &str| keys.rest(&prefab.path, bone);
                Body::of(rigid).or_else(|| Body::compound(rigid, rest))
            }),
            hit: attacks.damage(&mob.ability),
            walks: keys.walks(&prefab.path),
            stance,
        }
    }

    /// Whether a roster birth of it draws a sequence the engine does not run whole, whose moves
    /// land as a plain swing ([`BossMove::engine`]).
    #[must_use]
    pub fn falls_back(&self) -> bool {
        let roster = self.plan.as_ref().filter(|plan| plan.roster);
        let mut drawn = roster.iter().flat_map(|plan| &plan.sequences);
        drawn.any(|s| s.weight > 0 && s.moves.iter().any(|mv| !mv.engine))
    }
}

/// Within this of a moving target a mob of `reach` that backs off nearer than `near` holds:
/// √(reach² − 0.3 × (reach² − near²)) (FACT `FUN_140613750`).
fn hold(reach: f32, near: f32) -> f32 {
    (reach * reach - HOLD_SHARE * (reach * reach - near * near)).sqrt()
}

/// A boss's moves from `prefab`'s ability sequences ([`BossMove`]), each sequence's abilities in
/// turn in their slots, its int their weight: one of the basic attack (`mob`'s, data/mobs.yaml's
/// `ability`, where a sequence holds it, else slot 0's but for a `meleeBoss`, so that the roster
/// bosses keep their tuning) its basic move (its melee `reach`, the area and delay of its hit);
/// the others thrown when their prefab throws or shoots (a thrower
/// 0x72, a shooter 0xBA or a projectile 0xAE, FACT the install), else strong (`data`'s boss
/// moves); each move's power its ability's damage against the basic attack's, where `attacks`
/// gives both, else the data's, within 0.5 to 4; its use's end and cooldown by `swings` and the
/// prefab ([`BossMove`]).
fn boss_moves(
    mob: &crate::data::Mob,
    prefab: &Prefab,
    reach: f32,
    prefabs: &Prefabs,
    (attacks, swings, keys, shots): KindTables<'_>,
    data: &Data,
) -> Vec<BossMove> {
    let basic = MoveTuning {
        reach,
        area: data.tuning().ai.hit_reach,
        delay: HIT_DELAY,
        power: 1.0,
    };
    let moves = data.boss_moves();
    let share = |path: &str| {
        attacks
            .damage(path)
            .map(|info| info.health_share)
            .filter(|share| share.is_finite() && *share > 0.0)
    };
    let throws = |path: &str| {
        let parts = [THROWER, SHOOTER_COMPONENT, PROJECTILE_COMPONENT];
        prefabs
            .get(path)
            .is_some_and(|prefab| parts.iter().any(|&wire| prefab.has(wire)))
    };
    let slots = prefab.brain_abilities();
    // The basic attack: the roster's where a sequence holds it, else slot 0's but for a `meleeBoss`.
    let held = slots
        .iter()
        .find(|slot| slot.eq_ignore_ascii_case(&mob.ability));
    let boss = prefab
        .behaviour
        .as_ref()
        .is_some_and(|behaviour| behaviour.is("meleeBoss"));
    let attack = held.or(slots.first().filter(|_| !boss)).copied();
    let base = attack.and_then(share);
    let secs = |secs: f64| Duration::try_from_secs_f64(secs).unwrap_or_default();
    prefab
        .sequences
        .iter()
        .flat_map(|sequence| sequence.abilities.iter().map(move |path| (sequence, path)))
        .filter_map(|(sequence, ability)| {
            let ability = ability.as_str();
            let slot = slots
                .iter()
                .position(|slot| slot.eq_ignore_ascii_case(ability));
            let slot = u8::try_from(slot?).ok()?;
            let thrown = throws(ability);
            let is_basic = attack.is_some_and(|attack| attack.eq_ignore_ascii_case(ability));
            let tuning = match (is_basic, thrown) {
                (_, true) => moves.thrown,
                (true, false) => basic,
                (false, false) => moves.strong,
            };
            let power = match (base, share(ability)) {
                (Some(base), Some(own)) if !is_basic => (own / base).clamp(0.5, 4.0),
                _ => tuning.power,
            };
            let own = prefabs.get(ability);
            let timed = own.and_then(|own| own.timed.as_deref());
            let cast = own.and_then(|own| own.self_cast.as_deref());
            let channel = own.and_then(|own| own.channel.as_deref());
            let interruptible = cast.and_then(|cast| cast_ends(keys, prefab, cast));
            let shot = shots.get(&prefab.path, ability);
            let ends = swings
                .get(&prefab.path, ability)
                .map(|swing| match channel {
                    Some(channel) => f64::from(channel.release(swing)),
                    None => f64::from(swing.interruptible().unwrap_or(swing.duration)),
                })
                .or(shot.map(|shot| f64::from(shot.interruptible.unwrap_or(shot.duration))))
                .or(timed.map(TimedUse::lasts))
                .or(interruptible.map(f64::from))
                .or(own
                    .and_then(|own| leap_ends(keys, prefab, own))
                    .map(f64::from))
                .or(own
                    .and_then(|own| throw_ends(keys, prefab, own))
                    .map(f64::from))
                .or(own
                    .and_then(|own| pattern_times(keys, &prefab.path, own))
                    .map(|(_, end)| f64::from(end)))
                .map(secs);
            let cooldown = own.and_then(|own| own.swing.as_deref().map(|swing| swing.cooldown));
            let cooldown = cooldown.or(cast.map(|cast| cast.cooldown));
            let cooldown = cooldown.or(channel.map(|channel| channel.cooldown));
            let cooldown = cooldown.or(timed.map(|timed| timed.lasts() + timed.cooldown));
            let cooldown = cooldown.or(own.and_then(|own| Some(own.leap.as_deref()?.cooldown)));
            let thrown_cools = own.and_then(|own| Some(own.thrower.as_deref()?.thrower.cooldown));
            let cooldown = cooldown.or(thrown_cools);
            let pattern_cools = own.and_then(|own| Some(own.pattern.as_deref()?.cooldown));
            let cooldown = cooldown.or(pattern_cools);
            Some(BossMove {
                slot,
                weight: sequence.weight,
                reach: tuning.reach,
                area: tuning.area,
                delay: tuning.delay,
                thrown,
                power,
                lasts: ends.unwrap_or(tuning.delay + data.tuning().ai.boss_recovery),
                cooldown: secs(cooldown.unwrap_or(0.0)),
                engine: false,
                aimless: cast.is_some() && own.is_some_and(|own| own.finder.is_none()),
            })
        })
        .collect()
}

/// When `creature`'s use of `used`'s throw ends, its state read: at its `interruptible` once its
/// `throw` has fired (FACT `LAB_1407aa750`); `None` for a state of neither, which holds its use.
fn throw_ends(keys: &CreatureKeys, creature: &Prefab, used: &Prefab) -> Option<f32> {
    let times = keys.get(&creature.path, &used.thrower.as_deref()?.state)?;
    let [throw, end] = THROW_EVENTS.map(|event| times.first(event));
    Some(throw?.max(end?))
}

/// When `creature`'s use of `used`'s spawn pattern spawns and when it ends, its state read: it
/// spawns at the state's `hit_begin`, else at its `interruptible` (FACT `FUN_1407966b0`: events 0
/// and 3), at its begin for one of no state (FACT `FUN_140796990`), and ends at its
/// `interruptible`, else at its state's end, not before it spawned (ours, as a mob's use is
/// released at it); `None` for a state of neither key.
pub(crate) fn pattern_times(
    keys: &CreatureKeys,
    creature: &str,
    used: &Prefab,
) -> Option<(f32, f32)> {
    let pattern = used.pattern.as_deref()?;
    if pattern.state.is_empty() {
        return Some((0.0, 0.0));
    }
    let times = keys.get(creature, &pattern.state)?;
    let end = times.first(INTERRUPTIBLE);
    let spawns = times.first(PATTERN_EVENTS[0]).or(end)?;
    let whole: f32 = times.clips.iter().map(|clip| clip.duration).sum();
    Some((spawns, end.unwrap_or(whole).max(spawns)))
}

/// The latest `creature`'s use of `used`'s leap ends, its states read: at its landing's hit after
/// its jump and its flight's [`leap::LEAP_LONGEST`] (FACT `FUN_14075d820`, `FUN_14075bfc0`).
fn leap_ends(keys: &CreatureKeys, creature: &Prefab, used: &Prefab) -> Option<f32> {
    let [begin, flight, landing] = &used.leap.as_deref()?.states;
    let jump = keys.get(&creature.path, begin)?.first(LEAP_EVENTS[0])?;
    keys.get(&creature.path, flight)?;
    let hit = keys.get(&creature.path, landing)?.first(LEAP_EVENTS[1])?;
    Some(jump + leap::LEAP_LONGEST + hit)
}

/// When `creature`'s use of the self-cast `cast` ends: at its state's [`INTERRUPTIBLE`] (FACT
/// `FUN_1407426d0`, with f11 false, [`libretrv_content::tables::SelfCast::runs_on_mob`]).
fn cast_ends(keys: &CreatureKeys, creature: &Prefab, cast: &SelfCast) -> Option<f32> {
    keys.get(&creature.path, &cast.state)?.first(INTERRUPTIBLE)
}

/// What a mob is where it is born, which its tier's stats scale by (mob_tiers.yaml's `roles`,
/// [`TierStats::of`]). The official server's rule for a spawn's role was not found (UNKNOWN);
/// trvd's is each caller's, from the births' tags. Data names a role as mob_tiers.yaml's `roles`
/// do (`mini_boss`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MobRole {
    /// An ordinary mob: a column's resident, a dungeon's or a run room's.
    Normal,
    /// A lair's or assault's wave mob (tags `assaultquest quest`, or `quest minion`), a Shadow
    /// Tower room's wave.
    Wave,
    /// A lair's mini boss (`affixes killquest quest`), a dungeon's elite, a Shadow Tower room's
    /// mini boss and its Dream Monster.
    MiniBoss,
    /// A lair's boss, any dungeon's boss but a large one's, a Shadow Titan (until the Titans take
    /// their own table).
    Boss,
    /// A large dungeon's boss (INFERRED from the births' tags: `elite boss dungeon killquest
    /// quest` and a trophy tag).
    DungeonBoss,
    /// A world boss (`affixes elite worldboss`): an open-ground mob promoted or of a world boss's
    /// prefab ([`crate::spawner::SpawnLayers::birth`]).
    WorldBoss,
    /// A boss's clone (`clone noaffix nokillcredit noloot`, its `spawnclonemultiple`).
    Clone,
    /// An elite of the shadow invasion, a `shadow_knight` (its prefab's tag `elite` and three the
    /// invasion adds).
    Elite,
    /// A large dungeon boss's kill-quest add (`quest boss minion`; [`crate::kill_quests`]).
    BossMinion,
}

impl MobRole {
    /// The boss of a dungeon of `class`: a large dungeon's [`MobRole::DungeonBoss`], any other's
    /// [`MobRole::Boss`] (INFERRED).
    #[must_use]
    pub fn boss_of(class: crate::dungeons::KitClass) -> Self {
        if class == crate::dungeons::KitClass::Large {
            Self::DungeonBoss
        } else {
            Self::Boss
        }
    }

    /// Its factors in `roles`.
    #[must_use]
    pub fn factors(self, roles: &crate::data::MobRoles) -> &crate::data::RoleFactors {
        match self {
            Self::Normal => &roles.normal,
            Self::Wave => &roles.wave,
            Self::MiniBoss => &roles.mini_boss,
            Self::Boss => &roles.boss,
            Self::DungeonBoss => &roles.dungeon_boss,
            Self::WorldBoss => &roles.world_boss,
            Self::Clone => &roles.clone,
            Self::Elite => &roles.elite,
            Self::BossMinion => &roles.boss_minion,
        }
    }

    /// Whether it is a boss whose brain neither wanders nor walks home ([`MobSeed::boss`]).
    #[must_use]
    pub fn is_boss(self) -> bool {
        matches!(self, Self::Boss | Self::DungeonBoss | Self::WorldBoss)
    }
}

/// The stats a tiered mob's birth tells over mobs.yaml's `birth_stats` ([`TierStats::told`]):
/// PhysicalDamage, SpellDamage, Stability and stat 12 (OBSERVED: every official birth told its
/// tier's).
pub const TIER_TOLD: [usize; 4] = [
    crate::combat::PHYSICAL_DAMAGE,
    crate::combat::SPELL_DAMAGE,
    crate::combat::STABILITY,
    crate::combat::OUTGOING_DAMAGE,
];

/// A mob's health and stats at a zone level, by its role and its prefab (mob_tiers.yaml).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TierStats {
    /// The zone level its numbers are of: the world's, clamped to the table, or Novice's for an
    /// `untiered` prefab, which its birth tells in 0x56 f10 (OBSERVED: every tiered world's npc
    /// births, aw 5,781 and na 210; the untiered ones 0).
    pub level: u8,
    /// Its health at birth.
    pub max_health: f64,
    /// Its stats: its level's physical and spell damage, stability and Dark, its stat 12 by its
    /// level, prefab and role, its incoming factor at 1.
    pub stats: CombatStats,
}

impl TierStats {
    /// A mob of `role` with `prefab` at zone level `level` (mob_tiers.yaml): the level's row (level
    /// 0's for an `untiered` prefab, level 15's past it), its health the row's times the prefab's
    /// health factor plus the role's `health_add`, its stat 12 the row's times the prefab's and
    /// the role's damage factors, its stats 0, 1 and 6 the row's, and 40 the row's times the
    /// role's Dark factor. A prefab no row fits, or
    /// none, has factors 1 and 1.
    #[must_use]
    pub fn of(data: &Data, level: u8, role: MobRole, prefab: Option<&Prefab>) -> Self {
        let tiers = data.mob_tiers();
        let own = prefab.and_then(|prefab| {
            let host = prefab.behaviour.as_ref().map(|host| host.class.as_str());
            tiers.prefab(&prefab.path, host)
        });
        let level = match own {
            Some(own) if own.untiered => crate::worlds::ZoneLevel::NOVICE,
            _ => crate::worlds::ZoneLevel::clamped(level.into()),
        };
        let row = tiers.level(level);
        let level = level.get();
        let (health, damage) = own.map_or((1.0, 1.0), |own| (own.health, own.damage));
        let role = role.factors(&tiers.roles);
        let mut values = [0.0; crate::stats::STAT_COUNT];
        values[crate::combat::INCOMING_DAMAGE] = 1.0;
        values[crate::combat::OUTGOING_DAMAGE] = row.outgoing * damage * role.damage;
        values[crate::combat::PHYSICAL_DAMAGE] = row.physical;
        values[crate::combat::SPELL_DAMAGE] = row.physical;
        values[crate::combat::STABILITY] = row.stability;
        values[crate::combat::DARK] = row.dark * role.dark;
        Self {
            level,
            max_health: row.health * (health + role.health_add),
            stats: CombatStats::from_values(values),
        }
    }

    /// The stats of its sheet its birth tells over mobs.yaml's `birth_stats` ([`MobSeed::told`]):
    /// [`TIER_TOLD`], and its Dark where it has any (ours: the official births of levels 0 to 12
    /// told none, OBSERVED, and carried none).
    pub fn told(&self) -> impl Iterator<Item = usize> {
        let dark = self.stats.stat(crate::combat::DARK) > 0.0;
        TIER_TOLD
            .into_iter()
            .chain(dark.then_some(crate::combat::DARK))
    }
}

impl MobSeed {
    /// A melee mob of `kind` born with `max_health`, with [`MOB_BOUNDS`] and [`MOB_GRAVITY`], the
    /// [`base_stats`], the [`mob_swing`] and the AI tuning of `data`, the registry's.
    pub fn new(kind: impl Into<String>, data: &Data, max_health: f64) -> Self {
        Self {
            kind: kind.into(),
            max_health,
            bounds: MOB_BOUNDS,
            gravity: MOB_GRAVITY,
            attack: MobAttack::Melee,
            reach: Behaviour::DEFAULT.reach,
            near: 0.0,
            search: ROSTER_SEARCH,
            stats: base_stats(),
            told: BTreeSet::new(),
            swing: mob_swing(),
            ai: data.tuning().ai,
            moves: Vec::new(),
            plan: None,
            health: None,
            boss: false,
            prefab: None,
            body: Body::MOB,
            tags: Vec::new(),
            name: None,
            level: None,
            owner: None,
            clamp: None,
            crowds: false,
            walks: true,
            stance: Stance::Walks,
            team: crate::effects::MOB_TEAM,
            ranked: false,
            marked: false,
            scale: 1.0,
            affix: None,
            delve: None,
        }
    }

    /// Its 0x56 f17 turn word at birth: [`NO_ROTATE`] for one tagged [`NO_ROTATE_TAG`], by its
    /// prefab or its own tags (FACT `FUN_14077bff0`), else 0.
    #[must_use]
    pub fn turn_word(&self) -> u32 {
        let tags = self.prefab.iter().flat_map(|prefab| &prefab.tags);
        let never_turns =
            (tags.chain(&self.tags)).any(|tag| tag.eq_ignore_ascii_case(NO_ROTATE_TAG));
        if never_turns { NO_ROTATE } else { 0 }
    }

    /// This seed born of a zone spawn (`crate::ability_entities`): with no `meleeBoss` brain, a
    /// roster birth's dropped ([`BossPlan::roster`]), it draws by `plan`, its kind's
    /// [`MobKind::zone_plan`] (ours), a thrower holding within its f1, else only chases
    /// ([`MobAttack::Chase`]), closing to its hold of its reach, either rather than to a place
    /// round its target (FACT `FUN_140613750`); with [`STAY_IN_COMBAT`] it never gives up by time
    /// (FACT `FUN_140612f90`).
    #[must_use]
    pub(crate) fn zoned(mut self, plan: Option<&Arc<BossPlan>>) -> Self {
        if self.plan.take_if(|plan| plan.roster).is_some() {
            self.near = 0.0;
        }
        if let Some(plan) = plan.filter(|_| self.plan.is_none()) {
            self.draws(plan);
            if plan.throws.is_some() {
                self.reach = plan.hold;
            }
            self.ai.surround_radius = 0.0;
        } else if self.plan.is_none() {
            self.attack = MobAttack::Chase;
            (self.ai.close_in, self.ai.surround_radius) = (hold(self.reach, self.near), 0.0);
        }
        let mut tags = self.prefab.iter().flat_map(|prefab| &prefab.tags);
        if tags.any(|tag| tag.eq_ignore_ascii_case(STAY_IN_COMBAT)) {
            self.ai.give_up = Duration::MAX;
        }
        self
    }

    /// This seed with its kind: its attack, its box, its reach, its brain's stance (one that
    /// stands never walks), its prefab, its body, its swing
    /// (its attack's [`DamageInfo`] whole, [`MobKind::hit`]), a boss's moves, a `meleeBoss`'s or
    /// `meleeBasic`'s brain with its search, hold and give-up, and its prefab's stats (0x0E)
    /// under its own MaxHealth, PhysicalDamage, SpellDamage and the stats it tells
    /// ([`MobSeed::told`], a tier's Dark; FACT: the Titans' and the roster's hold stats 11, 12,
    /// 24, 45 and 46 at 1), stat 27 at 1 where they give 0.
    #[must_use]
    pub fn with_kind(self, kind: &MobKind) -> Self {
        let mut seed = self
            .with_body(kind.bounds, kind.gravity)
            .with_attack(kind.attack.clone());
        seed.prefab = Some(Arc::clone(&kind.prefab));
        seed.crowds = kind.prefab.crowds;
        seed.search = kind.prefab.search.unwrap_or(ROSTER_SEARCH);
        seed.reach = kind.reach;
        seed.stance = kind.stance;
        seed.walks = kind.walks && kind.stance.walks();
        if let Some(hit) = kind.hit {
            seed.swing = hit;
        }
        seed.moves.clone_from(&kind.moves);
        if let Some(body) = &kind.body {
            seed.body = body.clone();
        }
        if let Some(plan) = &kind.plan {
            seed.draws(plan);
        }
        let mut values: [f32; crate::stats::STAT_COUNT] =
            std::array::from_fn(|stat| seed.stats.stat(stat));
        if let Some(own) = kind.prefab.stats.as_deref() {
            values
                .iter_mut()
                .zip(own)
                .for_each(|(to, from)| *to = *from);
            let own = [crate::combat::PHYSICAL_DAMAGE, crate::combat::SPELL_DAMAGE];
            for stat in own.into_iter().chain(seed.told.iter().copied()) {
                values[stat] = seed.stats.stat(stat);
            }
            let most = seed.max_health as f32;
            values[crate::stats::MAX_HEALTH] = most;
        }
        // Its bullets fly at their shooter's speed (ours; OBSERVED: the official births set
        // stat 27 to 1, mobs.yaml's `birth_stats`).
        if values[PROJECTILE_SPEED] == 0.0 {
            values[PROJECTILE_SPEED] = 1.0;
        }
        seed.stats = CombatStats::from_values(values);
        seed
    }

    /// This seed drawing by `plan`, with its search, hold and give-up, and a Titan's steer
    /// period; a roster birth ([`BossPlan::roster`]) keeps its AI's search for its first target
    /// and its give-up ([`BossPlan::stays`]), and closes to its
    /// hold with no place round its target (FACT `FUN_140613750`, as [`MobSeed::zoned`]).
    fn draws(&mut self, plan: &Arc<BossPlan>) {
        self.near = plan.near;
        if plan.roster {
            self.ai.surround_radius = 0.0;
        } else {
            self.search = plan.search;
        }
        self.ai.close_in = plan.hold;
        if plan.stays && !plan.roster {
            self.ai.give_up = Duration::MAX;
        }
        if plan.titan() {
            self.ai.steer_period = self.ai.titan_steer_period;
        }
        self.plan = Some(Arc::clone(plan));
    }

    /// This seed's brain with `f6` as its 0x56 f6 (a Pinnacle's Titan's, shadow_tower.yaml's
    /// `search`): it takes a target within `f6` plus 10 (`SEARCH_MARGIN`), and in its `idlewander`
    /// within `f6` alone ([`BossPlan::search`], [`Wander::sight`]).
    #[must_use]
    pub fn searching(mut self, f6: f32) -> Self {
        if let Some(plan) = &self.plan {
            let mut plan = (**plan).clone();
            plan.search = f6 + SEARCH_MARGIN;
            if let Some(wander) = &mut plan.wander {
                wander.sight = f6;
            }
            self.draws(&Arc::new(plan));
        }
        self
    }

    /// A melee mob of `kind` of `role` with `prefab` at zone level `level` ([`TierStats::of`]),
    /// telling its tier's level but 0, which a birth leaves out (OBSERVED: Novice births of form A
    /// without 0x56 f10, aw 269 and na 40).
    pub fn of_tier(
        kind: impl Into<String>,
        data: &Data,
        level: u8,
        role: MobRole,
        prefab: Option<&Prefab>,
    ) -> Self {
        let tier = TierStats::of(data, level, role, prefab);
        Self {
            level: (tier.level > 0).then_some(i32::from(tier.level)),
            stats: tier.stats,
            told: tier.told().collect(),
            boss: role.is_boss(),
            ..Self::new(kind, data, tier.max_health)
        }
    }

    /// This seed born at `health`, its most, on its sheet too (an admin's spawn outside a tiered
    /// world of a roster mob at its prefab's own health, [`crate::WorldContent::own_health`]).
    #[must_use]
    pub fn with_health(mut self, health: f64) -> Self {
        let mut values: [f32; crate::stats::STAT_COUNT] =
            std::array::from_fn(|stat| self.stats.stat(stat));
        self.max_health = health;
        let most = health as f32;
        values[crate::stats::MAX_HEALTH] = most;
        self.stats = CombatStats::from_values(values);
        self
    }

    /// This seed with `numbers` in place of its tier's health and stats, each on its sheet and
    /// told at its birth ([`MobSeed::told`]; a Titan's and its summons',
    /// [`crate::tower::TitanStats::at`]).
    #[must_use]
    pub fn with_numbers(mut self, numbers: &crate::tower::MobNumbers) -> Self {
        let mut values: [f32; crate::stats::STAT_COUNT] =
            std::array::from_fn(|stat| self.stats.stat(stat));
        self.max_health = numbers.health;
        let most = numbers.health as f32;
        values[crate::stats::MAX_HEALTH] = most;
        for (&stat, &value) in &numbers.stats {
            if let Some(held) = values.get_mut(stat) {
                *held = value;
                self.told.insert(stat);
            }
        }
        self.stats = CombatStats::from_values(values);
        self
    }

    /// This seed born affixed (mob_tiers.yaml's `fixed` affixes): drawn `scale` times as large,
    /// its box with it, and with an affix kind's `numbers` in place of its own, its MovementSpeed
    /// its chase and walk at that speed.
    #[must_use]
    pub fn affixed(mut self, scale: f32, numbers: Option<&crate::tower::MobNumbers>) -> Self {
        if let Some(numbers) = numbers {
            let speed = numbers.stats.get(&sheet::MOVEMENT_SPEED).copied();
            self = self.with_numbers(numbers);
            if let Some(speed) = speed.filter(|speed| *speed > 0.0 && self.ai.speed > 0.0) {
                self.ai.walk_speed *= speed / self.ai.speed;
                self.ai.speed = speed;
                self.told.remove(&sheet::MOVEMENT_SPEED);
            }
        }
        if scale.is_finite() && scale > 0.0 {
            self.scale = scale;
            self.bounds = self.bounds.map(|side| side * scale);
        }
        self
    }

    /// This seed, of its level's row `tier`, with the boss modification `row`'s tags and numbers
    /// ([`affixes`]): the row's `health_add` and `damage_add` added to its role's factors, so its
    /// MaxHealth and stat 12 gain them times the level's health and outgoing (OBSERVED: mods add,
    /// they do not multiply; a brute quest elite's 2.8 is 4.8), its MovementSpeed (its chase and
    /// walk with it) times the row's `speed`; each told where it changes.
    #[must_use]
    pub fn modded(mut self, row: &crate::data::BossMod, tier: &crate::data::MobTier) -> Self {
        for tag in &row.tags {
            if !self.tags.iter().any(|held| held.eq_ignore_ascii_case(tag)) {
                self.tags.push(tag.clone());
            }
        }
        if row.health_add != 0.0 {
            let was = self.max_health;
            self.max_health = (was + tier.health * row.health_add).round();
            let most = self.max_health as f32;
            self.stats = self.stats.with_stat(crate::stats::MAX_HEALTH, most);
            self.health = (self.health).map(|health| health * self.max_health / was.max(1.0));
        }
        if row.speed != 1.0 {
            self.ai.speed *= row.speed;
            self.ai.walk_speed *= row.speed;
        }
        if row.damage_add != 0.0 {
            let outgoing = crate::combat::OUTGOING_DAMAGE;
            let dealt = self.stats.stat(outgoing) + tier.outgoing * row.damage_add;
            self.stats = self.stats.with_stat(outgoing, dealt);
            self.told.insert(outgoing);
        }
        self
    }

    /// This seed drawn `factor` times larger again, its box with it (an open-ground world boss's or
    /// quest elite's, [`crate::spawner::Birth`]).
    #[must_use]
    pub fn drawn(mut self, factor: f32) -> Self {
        if factor.is_finite() && factor > 0.0 {
            self.scale *= factor;
            self.bounds = self.bounds.map(|side| side * factor);
        }
        self
    }

    /// This seed attacking as `attack`.
    #[must_use]
    pub fn with_attack(mut self, attack: MobAttack) -> Self {
        self.attack = attack;
        self
    }

    /// This seed with the collision box `bounds` and the gravity `gravity` of its prefab; a value
    /// that is not finite and positive (the box) or finite and negative (the gravity) keeps the
    /// default.
    #[must_use]
    pub fn with_body(mut self, bounds: [f32; 3], gravity: f32) -> Self {
        if bounds.iter().all(|side| side.is_finite() && *side > 0.0) {
            self.bounds = bounds;
        }
        if gravity.is_finite() && gravity < 0.0 {
            self.gravity = gravity;
        }
        self
    }

    /// This seed's mind waking `wake` after its birth, where its data's `ai.wake_ms` would.
    #[must_use]
    pub fn waking_after(mut self, wake: Duration) -> Self {
        self.ai.wake = wake;
        self
    }
}

/// Where a mob of `bounds` born at `at` stands: lifted out of the blocks it would stand in, by up
/// to its AI's `birth_rise`, then set down on the ground under it within its `birth_drop`; `at`
/// when it finds no room or no ground.
pub fn settle(at: [f32; 3], bounds: [f32; 3], ai: &Ai, terrain: &impl Terrain) -> [f32; 3] {
    let mut feet = at;
    let mut rise = 0.0;
    while overlaps(body_box(feet, bounds), terrain) {
        rise += 1.0;
        if rise > ai.birth_rise {
            return at;
        }
        feet[1] = at[1] + rise;
    }
    let (down, found) = sweep(body_box(feet, bounds), 1, -ai.birth_drop, terrain);
    if found {
        feet[1] += down;
    }
    feet
}

/// A spawned mob as it was born: what the players are told of its birth.
#[derive(Debug, Clone, PartialEq)]
pub struct MobView {
    /// Its entity id.
    pub entity: EntityId,
    /// The entity id of the ability in its slot 0: the one after its own.
    pub ability: EntityId,
    /// Its kind ([`MobSeed::kind`]).
    pub kind: String,
    /// Where it was born: the centre of its home block, at the block's floor.
    pub position: [f32; 3],
    /// Its home block.
    pub home: [i32; 3],
    /// The way it faced at birth, in radians (0 faces +z, growing towards +x).
    pub yaw: f32,
    /// How it was thrown at birth, 0x2E f1: a zone spawn's mob's launch, else 0 (OBSERVED
    /// 103-463 capture: the Pinata God's minions' spawns).
    pub velocity: [f32; 3],
    /// Its health at birth and most ([`MobSeed::max_health`]): its MaxHealth, 0x0E f0.
    pub max_health: f64,
    /// The health its spawn tells, 0x02 f22: its most with its own effects' mods on
    /// ([`MobView::mods`]), `max_health` where they change none.
    pub health: f64,
    /// Its own effects' mods at its birth, which its spawn carries in 0x0E f1 under their keys
    /// ([`sheet`]).
    pub mods: Vec<(u64, sheet::MobModifier)>,
    /// The entity ids of the abilities in its slots after 0, by slot: slot `i` holds the `i`th
    /// distinct ability of its prefab's sequences ([`Prefab::brain_abilities`]).
    pub slots: Vec<(u8, EntityId)>,
    /// Its MovementSpeed (stat 8) at birth: its AI's ([`crate::data::Ai::speed`]).
    pub speed: f32,
    /// The stats its birth tells over mobs.yaml's `birth_stats`, by index ([`MobSeed::told`]).
    pub told: Vec<(usize, f32)>,
    /// [`MobSeed::tags`].
    pub tags: Vec<String>,
    /// [`MobSeed::name`].
    pub name: Option<String>,
    /// [`MobSeed::level`].
    pub level: Option<i32>,
    /// [`MobSeed::owner`].
    pub owner: Option<EntityId>,
    /// The entity it came from, 0x0C f2 with an owner: a zone spawn's holder, a zone impact's
    /// caster (OBSERVED 103-463 capture: the Hydrakken's pool snakes their pool, its
    /// spray snakes and the other summons their Titan); `None` names its owner there.
    pub from: Option<EntityId>,
    /// Its 0x56 f17 at birth, its turn word ([`MobSeed::turn_word`]): [`NO_ROTATE`] for one that
    /// never turns, else 0 (OBSERVED 103-463 capture: 8 in the Hydrakken's spawn).
    pub ai_flags: i64,
    /// [`MobSeed::scale`].
    pub scale: f32,
    /// The abilities its boss modifications put in its slots past its prefab's, by slot
    /// ([`affixes`]); their ids are in `slots`.
    pub added: Vec<(u8, String)>,
    /// Its boss modifications' entries, which its spawn carries in 0x102 f0 ([`affixes`]).
    pub affixes: Vec<affixes::AffixEntry>,
    /// [`MobSeed::delve`].
    pub delve: Option<Box<crate::delves::births::DelveBirth>>,
    /// [`MobSeed::team`]: trvd's birth names it in 0x0C f1 where its prefab holds another.
    pub team: i64,
    /// [`MobSeed::stance`]: one that stands is told its brain's states and no walking slow.
    pub stance: Stance,
}

/// Where a mob placed `offset` from a player at `at` stands: on the centre of its block, at the
/// player's feet height (OBSERVED: births stand on a block centre at a whole-number height,
/// docs/research/s7-spawn-and-chat.md section 3.5), its home block (the floor of that), and the
/// yaw that faces the player.
///
/// INFERRED: yaw 0 faces +z and grows towards +x (`atan2(dx, dz)`); S1 shows only that a
/// quaternion of 90 degrees goes with a yaw of pi/2 (section 3.2).
pub fn mob_place(at: Position, offset: [f32; 3]) -> ([f32; 3], [i32; 3], f32) {
    let block = |value: f32| f64::from(value).floor();
    let x = block(at.x + offset[0]);
    let y = f64::from(at.y + offset[1]).round();
    let z = block(at.z + offset[2]);
    let position = [(x + 0.5) as f32, y as f32, (z + 0.5) as f32];
    // In the world's bounds, so far inside the `i32` range (`as` saturates anyway).
    let home = [x as i32, y as i32, z as i32];
    let yaw = (at.x - position[0]).atan2(at.z - position[2]);
    (position, home, yaw)
}

/// What the players should be told of one mob.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Act {
    /// The mob turns to `yaw` and moves at `velocity` from `position` (a zero velocity: it stops
    /// there), looking towards `look` (docs/research/s8-mob-attacks.md section 8.2; `yaw` when it
    /// looks ahead).
    Move {
        position: [f32; 3],
        yaw: f32,
        look: f32,
        velocity: [f32; 3],
    },
    /// The mob turns where it stands.
    Turn { yaw: f32 },
    /// The mob's velocity changed on its way, a fall or a block in its way.
    Velocity { velocity: [f32; 3] },
    /// Its crowd's push changed its velocity while it moves on ([`Brain::push`]), which its
    /// periodic [`Act::Position`] tells again.
    Push { velocity: [f32; 3] },
    /// Where the mob is now, while it moves (a correction of the client's own reckoning).
    Position {
        position: [f32; 3],
        velocity: [f32; 3],
        yaw: f32,
    },
    /// Where the mob is now, its place alone, while root motion drives it and when that ends
    /// ([`Brain::drive`]).
    Placed { position: [f32; 3] },
    /// Its AI state changed.
    State(MobState),
    /// The mob swings at the player entity `target`, facing it, with the ability of `slot` (0,
    /// its basic attack, but for a boss's moves); a shooting mob shoots at it.
    Swing { target: EntityId, slot: u8 },
    /// The mob begins the use of its ability of `slot` on the engine, facing `target`, else at
    /// nothing ([`BossMove::engine`]): told as a swing.
    Use { target: Option<EntityId>, slot: u8 },
    /// The mob's pace changes: a shooting mob runs (its walking slow off, `None`), or walks round
    /// its target or away from it (`Some` slow), and a Titan past its leash walks at its
    /// [`Wander::pace`]; `casting` says whether a shot's slow is on beside it ([`Act::Cast`]).
    Pace { slow: Option<f32>, casting: bool },
    /// A shooting mob's shot slows it (`Some` slow) or stops slowing it (`None`); `walking` says
    /// whether its walking slow is on beside it ([`Act::Pace`]).
    Cast { slow: Option<f32>, walking: bool },
    /// A shooting mob's bullet leaves it from `from` at `velocity`.
    Shoot { from: [f32; 3], velocity: [f32; 3] },
    /// Its swing lands on the player entity `target`, with `power` times its swing's damage (1
    /// but for a boss's moves).
    Hit { target: EntityId, power: f32 },
    /// Its thrown move of `slot` off the engine fires its ability's projectile, which lands and
    /// hits where it meets (`Sim::fallback_fire`).
    Fire { slot: u8 },
    /// It came home and heals: `Sim::tick_mobs` regenerates its vitals until they are whole
    /// ([`Brain::healed`]).
    Home,
    /// The cooldown of its drawn ability in `slot` ended ([`Drawing::cooling`]).
    Cooled { slot: u8 },
}

impl Act {
    /// What the players are told of this act of the mob or walker `mob` where it is a motion:
    /// Move, Turn, Velocity, Push, Position and Placed; `None` for any other act.
    pub(crate) fn motion(&self, mob: EntityId) -> Option<WorldEvent> {
        Some(match *self {
            Act::Move {
                position,
                yaw,
                look,
                velocity,
            } => WorldEvent::MobMoved {
                mob,
                position,
                yaw,
                look,
                velocity,
            },
            Act::Turn { yaw } => WorldEvent::MobTurned { mob, yaw },
            Act::Velocity { velocity } => WorldEvent::MobVelocity { mob, velocity },
            Act::Push { velocity } => WorldEvent::MobPushed { mob, velocity },
            Act::Position {
                position,
                velocity,
                yaw,
            } => WorldEvent::MobPosition {
                mob,
                position,
                velocity,
                yaw,
            },
            Act::Placed { position } => WorldEvent::MobPlaced { mob, position },
            _ => return None,
        })
    }
}

/// What a brain is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    /// Standing.
    Idle,
    /// Walking a wander leg.
    Walk,
    /// Running after the player entity `target`, or standing and swinging at it.
    Chase { target: EntityId },
    /// Walking back home (no aggro on the way).
    Return,
    /// Home from its give-up, healing until it is whole ([`Brain::healed`]); it takes a target as
    /// when idle, but neither wanders nor draws (OBSERVED aw: a heal held its mob in state 3 until
    /// its health was full or its next aggro).
    Heal,
    /// A walking minion on its way to its owner ([`Leader`]).
    Follow,
    /// In a `meleeBoss`'s `idlewander` past its leash ([`Wander`]), walking to `to` or standing.
    Wander { to: Option<[f32; 3]> },
    /// Dead.
    Dead,
}

/// How a shooting mob fights while its target is in range (module docs; the `shootattack` state's
/// sub-states 0 to 2, FACT).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Tactic {
    /// It stands, facing its target.
    Stand,
    /// It circles its target, 1 to the left of the line to it, -1 to the right.
    Circle(f32),
    /// It backs away from a target nearer than its keep-away.
    BackAway,
}

/// The draws of a mob that draws its sequences.
#[derive(Debug, Clone, PartialEq)]
struct Drawing {
    plan: Arc<BossPlan>,
    /// Its plan's action times its stat 24 at birth: from one draw to the next.
    action: Duration,
    /// Whether each sequence's condition holds and its `Shoot` gate finds its target, told each
    /// tick ([`Brain::hold`]).
    holds: Vec<bool>,
    /// Where each sequence's gate stands in its frame, told each tick ([`Brain::gates`]); `None`
    /// at its feet.
    gates: Vec<Option<Anchor>>,
    /// Its target as its gates meet it, told with them.
    foe: Option<Target>,
    /// Whether its target stands, told each tick ([`Brain::target_stands`]).
    stands: bool,
    /// The drawn sequence's moves to come.
    next: VecDeque<BossMove>,
    /// When the use under way ends.
    ends: Instant,
    /// The slot of the use under way, until its end is told to its phase ([`Brain::step_phase`]).
    using: Option<u8>,
    /// Whether the last use began at a draw, not as its sequence's next move
    /// ([`Brain::drawn_use`]).
    drawn: bool,
    /// Until when each slot's ability cools; its end is told and forgets it ([`Act::Cooled`]).
    cooling: BTreeMap<u8, Instant>,
    /// When it next takes the nearest player anew.
    picks: Instant,
    /// Whether it took a target: it stays in its attack state since.
    fought: bool,
    /// Its 0x270 phase.
    phase: Option<i64>,
}

impl Drawing {
    /// The ways on from its phase.
    fn ways(&self) -> Option<&[BossWay]> {
        let phases = self.plan.phases.as_ref()?;
        phases
            .get(usize::try_from(self.phase?).ok()?)
            .map(Vec::as_slice)
    }
}

/// One mob's mind.
/// A brain's course over the terrain as it last set it: where it was at `since`, `since`, its
/// velocity and whether it stood on the ground ([`Brain::over_terrain`]).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Course {
    origin: [f32; 3],
    since: Instant,
    velocity: [f32; 3],
    grounded: bool,
}

impl Course {
    fn of(brain: &Brain) -> Self {
        Self {
            origin: brain.origin,
            since: brain.since,
            velocity: brain.velocity,
            grounded: brain.grounded,
        }
    }
}

/// Whether a box of `bounds` goes from `from` to `to` by the axis sweeps, y then x then z, with
/// nothing in its way.
fn course_clear(from: [f32; 3], to: [f32; 3], bounds: [f32; 3], terrain: &impl Terrain) -> bool {
    let mut at = from;
    for k in [1, 0, 2] {
        let delta = to[k] - at[k];
        if sweep(body_box(at, bounds), k, delta, terrain).1 {
            return false;
        }
        at[k] = to[k];
    }
    true
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Brain {
    /// The centre of its home block, at its floor.
    home: [f32; 3],
    /// Where it was at `since`, and how it has moved since.
    origin: [f32; 3],
    velocity: [f32; 3],
    since: Instant,
    /// How far its last sweep over the terrain went on its course from `origin` with nothing in
    /// its way, and the course it was (`Brain::over_terrain`).
    swept: Option<(Course, [f32; 3])>,
    yaw: f32,
    state: State,
    /// When it was born, plus its AI's `wake`.
    awake: Instant,
    /// When a wandering mob decides anew.
    next_think: Instant,
    /// When its position last went out.
    told_position: Instant,
    /// When its heading was last set.
    steered: Instant,
    /// When it may swing next.
    next_swing: Instant,
    /// The swing on its way: when it lands, and on whom; for a shooting mob, when its bullet
    /// leaves it.
    swing: Option<(Instant, EntityId)>,
    /// How it attacks ([`MobSeed`]).
    attack: MobAttack,
    /// A shooting mob's tactic in range, until when it holds, and circling's weight in its next
    /// pick; a thrower's back-off ([`Brain::throw_pick`]).
    tactic: Tactic,
    tactic_until: Instant,
    circle_weight: f32,
    /// Whether the players were last told it runs (its chase, the walking modifier off) rather
    /// than walks (its birth's activation and a give-up, the modifier on).
    running: bool,
    /// Whether a shooter's walking slow was last told negated, as its back-off's
    /// ([`Brain::walking_slow`]).
    backs: bool,
    /// Where a shooting mob looks while it fights: its target's bearing
    /// (docs/research/s8-mob-attacks.md section 8.2); `None` when it looks ahead.
    look: Option<f32>,
    /// Until when a shooting mob's last shot slows it ([`Ranged::cast`]).
    cast_until: Option<Instant>,
    /// When its chase began, aggro or provoked (its AI's `engage`).
    fight_from: Instant,
    /// The ground speed it was last told to move at.
    told_speed: f32,
    /// When its chase began or it last swung, moved on while it is in the air (FACT
    /// `FUN_140612f90`).
    engaged: Instant,
    /// When it last thought, from which that move is timed.
    thought: Instant,
    /// Whether its gate found its target for its shot due at that tick ([`Brain::sight`]).
    sighted: Option<(Instant, bool)>,
    /// How long after its gate refused its shot it tries again: [`RETRY_SHARE`] of its action
    /// time, its prefab's 0x56 f3 × its stat 24 (FACT `FUN_1406126c0`, `FUN_14077a410`), else of
    /// its shot's period (ours).
    shot_retry: Duration,
    /// Its place around its target while others chase the same one ([`surround_offset`]).
    place: Option<[f32; 2]>,
    /// Its collision box, gravity, melee reach and near distance ([`MobSeed`]).
    bounds: [f32; 3],
    gravity: f32,
    reach: f32,
    near: f32,
    /// Whether it stands on the ground; it falls when not.
    grounded: bool,
    /// Since when a block stops its move altogether, while one does.
    held: Option<Instant>,
    /// xorshift64 state, seeded from the entity id: each mob wanders its own way, the same way
    /// each run.
    rng: u64,
    /// Its moves ([`BossMove`]); empty for a mob of one ability sequence that swings its basic
    /// attack.
    moves: Vec<BossMove>,
    /// Whether each of its moves' gates finds its target, where `Sim` read them
    /// ([`Brain::hold`]): empty when read without a target; `None` never read.
    move_gates: Option<Vec<bool>>,
    /// Whether it is a dungeon's boss ([`MobSeed::boss`]).
    boss: bool,
    /// A boss's move on its way: when it lands, on whom, and the move; for a thrown one off the
    /// engine, when it fires ([`Act::Fire`]); for one on the engine, its use's end, landing
    /// nothing itself.
    boss_swing: Option<(Instant, EntityId, BossMove)>,
    /// Its draws, for a mob that draws its sequences.
    drawing: Option<Box<Drawing>>,
    /// The factor its effects put on its speed ([`sheet::MobSheet::movement_factor`]), 1 without
    /// one.
    speed_factor: f32,
    /// Its played state's pace on its walking (`played`).
    pace: f32,
    /// Its 0x56 f17 turn word ([`ROTATE_OFF`], [`NO_ROTATE`]): while it is not 0 it neither
    /// turns nor heads anew.
    turn_word: u32,
    /// Its 0x56 f17 as its players were last told it, its birth's first
    /// ([`Brain::flags_to_tell`]).
    told_flags: i64,
    /// A `meleeBoss`'s [`BossPlan::back`]; `None` turns any other mob round to back away.
    back: Option<f32>,
    /// The velocity its played state's root motion moves it at (`played`), whatever its mods: its
    /// mind waits while it holds, and a wall or a drop's edge stops it (ours).
    drive: Option<[f32; 3]>,
    /// Whether it leaps (`leap`): its mind waits and no crowd pushes it from its jump to its use's
    /// end (FACT `FUN_14075a930`: 0x58 +0x2AC |= 7).
    leaping: bool,
    /// The point its last leap aimed at (`leap`), which one with no target turns to and tests
    /// (FACT `FUN_14075a930`: +0x1460).
    leap_mark: Option<[f32; 3]>,
    /// The factor its velocity was last set with ([`Brain::set_motion`]).
    velocity_factor: f32,
    // Stuns and roots.
    /// The velocity it last set off with before its effects' factor ([`Brain::set_motion`]): the
    /// course it means, which a factor of 0 leaves as it was.
    meant: [f32; 3],
    /// Whether a stun holds it ([`Brain::stun`]).
    stunned: bool,
    /// Since when its mind has stood: from a stun's start to the think after the last stun's end,
    /// which moves its timers on by the time it stood.
    stunned_since: Option<Instant>,
    /// How its mind works ([`MobSeed::ai`]).
    ai: Ai,
    /// Its search but in a wander or a roster birth's chase ([`MobSeed::search`]).
    search_radius: f32,
    /// Whether crowding pushes it ([`MobSeed::crowds`]).
    crowds: bool,
    /// The push its crowd gives it at this tick ([`Brain::crowd`]), `[x, z]`.
    crowd: [f32; 2],
    /// The push in its velocity, which [`Brain::own`] leaves out.
    pushed: [f32; 2],
    /// The pull its pulls give it at this tick ([`Brain::pull`]), `[x, z]`.
    pull: [f32; 2],
    /// The pull in its velocity, which [`Brain::own`] leaves out too.
    pulled: [f32; 2],
    /// Per axis, the way (−1 or 1) a block stopped its pull since it last set off, 0 where none did.
    pull_blocked: [f32; 2],
    /// Whether a block stopped its push since it last set off.
    walled: bool,
    /// Whether it walks ([`MobSeed::walks`]): one that never does only turns.
    walks: bool,
    /// What its brain lets it do ([`MobSeed::stance`]).
    stance: Stance,
    /// Whether a mob's chain's ranked impact bore it ([`MobSeed::ranked`]).
    ranked: bool,
    /// The lures among those it may take at this tick ([`Brain::lure`]).
    lures: Vec<EntityId>,
    /// When it looks for a target next while idle ([`IDLE_PICK`]).
    next_pick: Instant,
    /// The target it may take at the tick it was offered ([`Brain::offer`]).
    pick: Option<(Instant, Option<EntityId>)>,
    /// Whether its target was a lure at its last chase tick.
    lured: bool,
    /// The taunter it chases at this tick, while a taunt holds it ([`Brain::taunt`]).
    taunter: Option<EntityId>,
    /// Whether a taunt's end cleared its target, so that it picks anew at its next chase tick.
    untaunted: bool,
    /// The owner it follows at this tick ([`Brain::lead`]).
    leader: Option<Leader>,
    /// Its chase's path, while it chases ([`Brain::route`]), or its way home
    /// ([`Brain::route_home`]).
    route: Option<Route>,
    /// Its back-off's leg, while it backs off ([`Brain::back_off`]), and the ask for its next.
    flee: Option<FleeLeg>,
    flee_ask: Option<FleeAsk>,
    /// How a walking minion that shoots moves in its fight ([`Brain::shooting`]).
    shooting: Option<Tactics>,
    /// A cave critter's own brain ([`critter`]); `None` for every other mob.
    critter: Option<Box<Critter>>,
}

impl Brain {
    /// A mob of `seed` born at `position` facing `yaw` at `now`, on the ground; its home is where
    /// it stands.
    pub(crate) fn new(
        entity: EntityId,
        position: [f32; 3],
        yaw: f32,
        seed: &MobSeed,
        now: Instant,
    ) -> Self {
        let turn_word = seed.turn_word();
        Self {
            home: position,
            origin: position,
            velocity: [0.0; 3],
            since: now,
            swept: None,
            yaw,
            state: State::Idle,
            awake: now + seed.ai.wake,
            next_think: now + seed.ai.wander_think,
            told_position: now,
            steered: now,
            next_swing: now,
            swing: None,
            engaged: now,
            thought: now,
            sighted: None,
            shot_retry: match &seed.attack {
                MobAttack::Ranged(ranged) => {
                    let action = seed.prefab.as_ref().and_then(|prefab| prefab.action_time);
                    let stat = seed.stats.stat(ACTION_TIME_MOD);
                    let action = action.map_or(ranged.period.as_secs_f32(), |f3| f3 * stat);
                    Duration::try_from_secs_f32(action * RETRY_SHARE).unwrap_or_default()
                }
                _ => Duration::ZERO,
            },
            place: None,
            attack: seed.attack.clone(),
            tactic: Tactic::Stand,
            tactic_until: now,
            circle_weight: 1.0,
            running: false,
            backs: false,
            look: None,
            cast_until: None,
            fight_from: now,
            told_speed: 0.0,
            bounds: seed.bounds,
            gravity: seed.gravity,
            reach: seed.reach,
            near: seed.near,
            grounded: true,
            held: None,
            rng: entity.0.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
            moves: seed.moves.clone(),
            move_gates: None,
            boss: seed.boss,
            boss_swing: None,
            drawing: seed.plan.as_ref().map(|plan| {
                let action = plan.action * seed.stats.stat(ACTION_TIME_MOD);
                Box::new(Drawing {
                    plan: Arc::clone(plan),
                    action: Duration::try_from_secs_f32(action).unwrap_or_default(),
                    holds: Vec::new(),
                    gates: Vec::new(),
                    foe: None,
                    stands: false,
                    next: VecDeque::new(),
                    ends: now,
                    using: None,
                    drawn: false,
                    cooling: BTreeMap::new(),
                    picks: now,
                    fought: false,
                    phase: plan.phases.as_ref().map(|_| 0),
                })
            }),
            speed_factor: 1.0,
            pace: 1.0,
            turn_word,
            told_flags: i64::from(turn_word),
            back: seed.plan.as_ref().map(|plan| plan.back),
            drive: None,
            leaping: false,
            leap_mark: None,
            velocity_factor: 1.0,
            meant: [0.0; 3],
            stunned: false,
            stunned_since: None,
            ai: seed.ai,
            search_radius: seed.search,
            crowds: seed.crowds,
            crowd: [0.0; 2],
            pushed: [0.0; 2],
            pull: [0.0; 2],
            pulled: [0.0; 2],
            pull_blocked: [0.0; 2],
            walled: false,
            walks: seed.walks,
            stance: seed.stance,
            ranked: seed.ranked,
            lures: Vec::new(),
            next_pick: now,
            pick: None,
            lured: false,
            taunter: None,
            untaunted: false,
            leader: None,
            route: None,
            flee: None,
            flee_ask: None,
            shooting: None,
            critter: None,
        }
    }

    /// This mind moving in its fight as a `shootattack` does by `tactics` ([`Brain::tactics`]): a
    /// walking minion's `minionShooter`, whose state 2 is that node (FACT `FUN_14074ed20`).
    pub(crate) fn shooting(mut self, tactics: Tactics) -> Self {
        self.shooting = Some(tactics);
        self
    }

    /// How it moves in its fight when it shoots: a drawing `shooterBasic`'s plan, else its own
    /// ([`Brain::shooting`]).
    fn shoots(&self) -> Option<Tactics> {
        self.plan().and_then(|plan| plan.shoots).or(self.shooting)
    }

    /// This mind thrown from `from` at `velocity`: it falls under its gravity until it lands, and
    /// what threw it ends there (a walking minion's birth).
    pub(crate) fn thrown(mut self, from: [f32; 3], velocity: [f32; 3]) -> Self {
        self.throw(from, velocity);
        self
    }

    /// It is thrown from `from` at `velocity` ([`Brain::thrown`]; a zone spawn's mob's birth).
    pub(crate) fn throw(&mut self, from: [f32; 3], velocity: [f32; 3]) {
        self.origin = from;
        self.velocity = velocity;
        (self.grounded, self.pulled, self.pull_blocked) = (false, [0.0; 2], [0.0; 2]);
    }

    /// Its chase takes the entity `target` from `now` (a walking minion's pick, a lure's pull).
    pub(crate) fn retarget(&mut self, now: Instant, target: EntityId, acts: &mut Vec<Act>) {
        self.state = State::Chase { target };
        self.new_chase(now, target);
        (self.running, self.backs) = (true, false);
        self.engaged = now;
        self.fight_from = now;
        self.swing = None;
        acts.push(Act::State(MobState::Chase { target }));
    }

    /// Whether it is a dungeon's boss: as the client's `meleeboss` it neither wanders nor walks
    /// home ([`BossMove`]).
    pub(crate) fn is_boss(&self) -> bool {
        self.boss
    }

    /// Whether it makes moves of its own ([`BossMove`]) rather than swing its basic attack: a
    /// boss's, or any that draws (a roster `meleeBasic`'s too).
    fn has_moves(&self) -> bool {
        !self.moves.is_empty() || self.drawing.is_some()
    }

    /// The brain it draws by, a `meleeBoss`'s, a roster `meleeBasic`'s or a zone spawn's mob's.
    pub(crate) fn plan(&self) -> Option<&BossPlan> {
        self.drawing.as_ref().map(|drawing| &*drawing.plan)
    }

    /// Whether each of its plan's sequences' conditions holds now, and its gate of no shape finds
    /// its target ([`BossSequence::first`]); for a mob of moves and no plan, whether each move's
    /// gate finds it ([`Brain::moves`]), none with no target.
    pub(crate) fn hold(&mut self, holds: Vec<bool>) {
        match &mut self.drawing {
            Some(drawing) => drawing.holds = holds,
            None => self.move_gates = Some(holds),
        }
    }

    /// Its moves, which it picks by their reach rather than draws by a plan ([`BossMove`]).
    pub(crate) fn moves(&self) -> &[BossMove] {
        if self.drawing.is_some() {
            &[]
        } else {
            &self.moves
        }
    }

    /// Whether a target with feet at `at` stands within `reach` of it, with feet at `here`, for a
    /// swing or move it lands itself rather than on the engine: on the ground plane, its body (a
    /// column of [`MOB_HEIGHT`]) overlapping its own box's height. Ours, the tightest rule that
    /// still lets a level mob hit, for a shape of no read: the exe's melee hit is its shape met by
    /// the body in space, with no test of the blocks between (FACT 0x6C, `FUN_14076e360`,
    /// `FUN_14076f060`).
    fn within(&self, here: [f32; 3], at: [f32; 3], reach: f32) -> bool {
        let overlaps = at[1] <= here[1] + self.bounds[1] && here[1] <= at[1] + MOB_HEIGHT;
        distance(here, at) <= reach && overlaps
    }

    /// The ability of a shooting mob's shot due at `now`, its target at `there` within its range:
    /// `Sim` asks its gate before its think ([`Brain::sight`]).
    pub(crate) fn shot_due(&self, now: Instant, there: [f32; 3]) -> Option<&str> {
        let MobAttack::Ranged(ranged) = &self.attack else {
            return None;
        };
        let due = now >= self.next_swing && distance_3d(self.position(now), there) <= ranged.range;
        due.then_some(&*ranged.ability)
    }

    /// Whether the gate of its shot due at `now` finds its target ([`Brain::shot_due`]): its
    /// shot waits for this, and a refusal tries again after its `shot_retry`.
    pub(crate) fn sight(&mut self, now: Instant, open: bool) {
        self.sighted = Some((now, open));
    }

    /// The lures among those it may take at this tick: bodies holding `redirectaggro`, which its
    /// pick takes within its search before the nearest (FACT `FUN_14077a140`).
    pub(crate) fn lure(&mut self, lures: &[EntityId]) {
        self.lures.clear();
        self.lures.extend_from_slice(lures);
    }

    /// The radius it looks for a target within at `now`, when it looks at this tick:
    /// idle every [`IDLE_PICK`]; in a chase between its sequences once its retarget is
    /// due, its taunt ended or chasing a lure; never for an [`Stance::Immobile`].
    pub(crate) fn picks(&self, now: Instant) -> Option<f32> {
        let busy = self.drive.is_some() || self.leaping || self.stance == Stance::Immobile;
        if self.dead() || self.stunned || now < self.awake || busy {
            return None;
        }
        let due = match self.state {
            State::Chase { .. } => {
                let between = |d: &Drawing| d.next.is_empty() && now >= d.ends.max(d.picks);
                self.untaunted || self.lured || self.drawing.as_deref().is_some_and(between)
            }
            State::Return | State::Dead => false,
            _ => now >= self.next_pick,
        };
        due.then(|| self.search())
    }

    /// Its search in its state: in [`Wander`] its sight, in a roster birth's chase its plan's,
    /// else its seed's ([`MobSeed::search`]).
    pub(crate) fn search(&self) -> f32 {
        let (plan, state) = (self.plan(), self.state);
        let roster = plan.filter(|plan| plan.roster);
        match (state, plan.and_then(|plan| plan.wander), roster) {
            (State::Wander { .. }, Some(wander), _) => wander.sight,
            (State::Chase { .. }, _, Some(roster)) => roster.search,
            _ => self.search_radius,
        }
    }

    /// Those of `players` within `radius` of it at `now` (3D), its lures first, then nearest
    /// first: whom its pick asks in turn (`Sim::first_valid`).
    pub(crate) fn candidates(
        &self,
        now: Instant,
        radius: f32,
        players: &[(EntityId, [f32; 3])],
    ) -> Vec<EntityId> {
        let here = self.position(now);
        let plain = |entity: &EntityId| !self.lures.contains(entity);
        let mut near: Vec<(EntityId, f32)> = (players.iter())
            .map(|(entity, at)| (*entity, distance_3d(here, *at)))
            .filter(|(_, away)| *away <= radius)
            .collect();
        near.sort_by(|a, b| plain(&a.0).cmp(&plain(&b.0)).then(a.1.total_cmp(&b.1)));
        near.into_iter().map(|(entity, _)| entity).collect()
    }

    /// The target it may take at `now`, the first valid of its candidates, `None` for none; an
    /// idle one looks again [`IDLE_PICK`] on.
    pub(crate) fn offer(&mut self, now: Instant, pick: Option<EntityId>) {
        self.pick = Some((now, pick));
        if !matches!(self.state, State::Chase { .. }) {
            self.next_pick = now + IDLE_PICK;
        }
    }

    /// Whether it asks its chase's path at `now`, its target at `at` (FACT `FUN_1406138f0`): a
    /// chaser that walks, on the ground (ours: one thrown or falling keeps its course), but a
    /// Titan (ours), with none for its target yet,
    /// [`ROUTE_SOON`] on from its last once its target moved more than √2, or past
    /// [`ROUTE_LATE`] after that.
    pub(crate) fn route_due(&self, now: Instant, at: [f32; 3]) -> bool {
        let free = self.grounded && !self.stunned && self.drive.is_none() && !self.leaping;
        let chases = self.walks && free && !self.titan();
        let Some(target) = self.chased(now).filter(|_| chases) else {
            return false;
        };
        let route = self
            .route
            .as_ref()
            .filter(|route| route.target == Some(target));
        route.is_none_or(|route| {
            let moved = distance_3d(route.asked_at, at) > std::f32::consts::SQRT_2;
            now > route.stamp + ROUTE_LATE || (now > route.stamp && moved && route.cells.is_some())
        })
    }

    /// Its chase walk's `cells` at `now` ([`Brain::route_due`]), its target at `at` then: it
    /// heads along them from the second.
    pub(crate) fn route(&mut self, now: Instant, at: [f32; 3], cells: Option<Vec<[i32; 3]>>) {
        let steered_at = self.position(now);
        self.route = self.chased(now).map(|target| Route {
            target: Some(target),
            stamp: now + ROUTE_SOON,
            asked_at: at,
            cells,
            next: 1,
            steered_at,
        });
    }

    /// Where its path has it head from `here` (FACT `FUN_1406130a0`, `FUN_140705120`,
    /// `FUN_140705260`): the foot of its next cell's middle, which it passes once it went farther
    /// from where it last steered than that lies, or once it stands at it ([`stands_at`], ours);
    /// `Some(None)` with none found, where it holds and faces its target
    /// (`FUN_140705220`, `FUN_140612a30`). `None` with none for its target yet,
    /// on a straight one, past its end or with its target's cell its own (ours, so that it stands
    /// at its place round its target), or in the air, where it runs at its target or its place.
    fn route_aim(&mut self, here: [f32; 3]) -> Option<Option<[f32; 3]>> {
        let target = self.target().filter(|_| self.grounded)?;
        self.path_aim(Some(target), here)
    }

    /// Where its path to `target` (`None`: home) has it head from `here`, as [`Brain::route_aim`].
    fn path_aim(&mut self, target: Option<EntityId>, here: [f32; 3]) -> Option<Option<[f32; 3]>> {
        let route = self.route.as_mut().filter(|route| route.target == target)?;
        let Some(cells) = &route.cells else {
            return Some(None);
        };
        if cells.len() == 2 {
            return None;
        }
        let point = |[x, y, z]: [i32; 3]| [x as f32 + 0.5, y as f32, z as f32 + 0.5];
        let from = route.steered_at;
        let gone = |to: [f32; 3]| (0..3).map(|k| (to[k] - from[k]).powi(2)).sum::<f32>();
        let passed =
            |&cell: &[i32; 3]| stands_at(here, point(cell)) || gone(point(cell)) < gone(here);
        if cells.get(route.next).is_some_and(passed) {
            route.next += 1;
        }
        Some(Some(point(*cells.get(route.next)?)))
    }

    /// A chase of `target` begins at `now`: its path goes but one asked for it at this tick.
    fn new_chase(&mut self, now: Instant, target: EntityId) {
        let asked =
            |route: &mut Route| route.target == Some(target) && route.stamp == now + ROUTE_SOON;
        self.route.take_if(|route| !asked(route));
    }

    /// Whether it asks its walk home at `now`, and to where (ours: the official mob walks home
    /// along a path, OBSERVED s8-mob-motion 6.3): one on its way home that walks, on the ground,
    /// with none asked since its give-up, or a block holding it [`ROUTE_LATE`] on its last.
    pub(crate) fn home_due(&self, now: Instant) -> Option<[f32; 3]> {
        let free = self.grounded && !self.stunned && self.drive.is_none() && !self.leaping;
        if !matches!(self.state, State::Return) || !self.walks || !free {
            return None;
        }
        let held =
            (self.held).is_some_and(|since| now.saturating_duration_since(since) >= ROUTE_LATE);
        let route = self.route.as_ref().filter(|route| route.target.is_none());
        route
            .is_none_or(|route| held && now > route.stamp)
            .then_some(self.home)
    }

    /// Its walk home's `cells` at `now` ([`Brain::home_due`]): it heads along them from the
    /// second; with none found, straight for home, until a block stops it.
    pub(crate) fn route_home(&mut self, now: Instant, cells: Option<Vec<[i32; 3]>>) {
        self.route = Some(Route {
            target: None,
            stamp: now + ROUTE_SOON,
            asked_at: self.home,
            cells,
            next: 1,
            steered_at: self.position(now),
        });
    }

    /// The terrain ask of its next back-off leg, if it made one ([`Brain::back_off`]).
    pub(crate) fn flee_due(&self) -> Option<FleeAsk> {
        self.flee_ask
    }

    /// Its next back-off leg at `now`, to `spot` ([`crate::walks::flee_spot`]).
    pub(crate) fn fled(&mut self, now: Instant, spot: Option<[f32; 3]>) {
        self.flee_ask = None;
        self.flee = Some(FleeLeg {
            spot,
            from: self.position(now),
            next: now + FLEE_PICK,
        });
    }

    /// Whether it holds a chase's path ([`Brain::route`]).
    #[cfg(test)]
    pub(crate) fn routed(&self) -> bool {
        self.route.is_some()
    }

    /// Whether it walks home, and the pace its last course told, its effects' factor on it (a
    /// test's view).
    #[cfg(test)]
    pub(crate) fn course(&self) -> (bool, f32) {
        (
            matches!(self.state, State::Return),
            self.told_speed * self.velocity_factor,
        )
    }

    /// Whom it chases at `now`: its target, else the one it was offered to take at this tick.
    pub(crate) fn chased(&self, now: Instant) -> Option<EntityId> {
        self.target().or_else(|| self.aggro(now))
    }

    fn titan(&self) -> bool {
        self.plan().is_some_and(BossPlan::titan)
    }

    /// How far its target at `at` is from `here` for its chase's band: in space (FACT
    /// `FUN_1406129b0`), a Titan's on the ground plane (ours).
    fn band(&self, here: [f32; 3], at: [f32; 3]) -> f32 {
        if self.titan() {
            distance(here, at)
        } else {
            distance_3d(here, at)
        }
    }

    /// The owner it follows at this tick, a walking minion's (`walker`): it is its home, and with
    /// no target it sets off to it past its `starts`, goes while farther than its `within`, then
    /// stands.
    pub(crate) fn lead(&mut self, leader: Option<Leader>) {
        if let Some(leader) = leader {
            self.home = leader.at;
        }
        self.leader = leader;
    }

    /// The taunter it chases at this tick, while a taunt holds it (`Sim::taunters`): its chase
    /// takes it, and neither its picks, a lure's pull, its give-up nor its leash drop it.
    pub(crate) fn taunt(&mut self, taunter: Option<EntityId>) {
        // A taunt that holds it again takes back the repick of the one before, which a stun, a
        // drive or a leap kept it from making.
        if taunter.is_some() {
            self.untaunted = false;
        }
        self.taunter = taunter;
    }

    /// Whether a taunt holds it, as at its last tick ([`Brain::taunt`]).
    pub(crate) fn taunted(&self) -> bool {
        self.taunter.is_some()
    }

    /// Its last taunt ended: a chase's target is cleared, and it picks anew at its next chase tick
    /// (FACT `FUN_1407a2ba0`).
    pub(crate) fn untaunt(&mut self) {
        self.untaunted = matches!(self.state, State::Chase { .. });
    }

    /// Whether its target stands now, for a `meleeBoss`: it holds within its reach of one that
    /// stands, and closes to its hold on one that moves (FACT `FUN_140613750`).
    pub(crate) fn target_stands(&mut self, stands: bool) {
        if let Some(drawing) = &mut self.drawing {
            drawing.stands = stands;
        }
    }

    /// Where each of its plan's sequences' gates stands now, in its frame (`Sim::gate_anchors`),
    /// and its target as they meet it.
    pub(crate) fn gates(&mut self, gates: Vec<Option<Anchor>>, foe: Option<Target>) {
        if let Some(drawing) = &mut self.drawing {
            (drawing.gates, drawing.foe) = (gates, foe);
        }
    }

    /// Its played state's `rotate_off` (`true`) or `rotate_on` sets or clears [`ROTATE_OFF`] of
    /// its turn word; a state's end frees it so.
    pub(crate) fn hold_turn(&mut self, held: bool) {
        if held {
            self.turn_word |= ROTATE_OFF;
        } else {
            self.turn_word &= !ROTATE_OFF;
        }
    }

    /// Whether it may turn: its turn word is 0 (FACT `FUN_14077b280`).
    fn turns(&self) -> bool {
        self.turn_word == 0
    }

    /// Its 0x56 f17, a word of flags: its turn word, and the stun's bit while a stun holds it
    /// (`crate::effects::STUN_AI_FLAG`). OBSERVED 103-463 capture: 1 from a use's
    /// `rotate_off` to its `rotate_on` (every Titan), 8 in a `norotate` Titan's spawn.
    pub(crate) fn ai_flags(&self) -> i64 {
        let stun = if self.stunned {
            crate::effects::STUN_AI_FLAG
        } else {
            0
        };
        i64::from(self.turn_word) | stun
    }

    /// Its 0x56 f17 where it changed since its players were last told it, now told; `None` where
    /// it did not.
    pub(crate) fn flags_to_tell(&mut self) -> Option<i64> {
        let flags = self.ai_flags();
        (flags != self.told_flags).then(|| {
            self.told_flags = flags;
            flags
        })
    }

    /// Whether its last use began at a Titan's draw, not as its drawn sequence's next move: its
    /// keys at 0 s do not fire (`played`). A summon's draws fire them.
    pub(crate) fn drawn_use(&self) -> bool {
        (self.drawing.as_ref()).is_some_and(|drawing| drawing.drawn && drawing.plan.titan())
    }

    /// Its 0x270 phase, for a `meleeBoss` of phases.
    pub(crate) fn phase(&self) -> Option<i64> {
        self.drawing.as_ref()?.phase
    }

    /// The ways on from its phase, while it lives.
    pub(crate) fn phase_ways(&self) -> Option<&[BossWay]> {
        self.drawing.as_deref().filter(|_| !self.dead())?.ways()
    }

    /// Its phase moves on at `now` where the first of its ways on that holds leads (FACT
    /// `FUN_140727600`): one whose condition holds (`holds`, by way) or whose slot's use has just
    /// ended. The phase it moved to.
    pub(crate) fn step_phase(&mut self, now: Instant, holds: &[bool]) -> Option<i64> {
        if self.dead() {
            return None;
        }
        let drawing = self.drawing.as_deref_mut()?;
        let ended = if now >= drawing.ends {
            drawing.using.take()
        } else {
            None
        };
        let next = (drawing.ways()?.iter().zip(holds))
            .find(|&(way, &holds)| holds || way.used.is_some_and(|slot| ended == Some(slot)))?
            .0
            .next;
        drawing.phase = Some(next);
        Some(next)
    }

    /// A boss's move for a target at `at` from `here`: a draw by weight among the moves whose
    /// reach covers it ([`BossMove`]), [`Brain::within`] it too but for a thrown one, and whose
    /// gate finds it where `Sim` read them ([`Brain::hold`]); none at the tick it took its target,
    /// its gates read without one.
    fn pick_move(&mut self, here: [f32; 3], at: [f32; 3]) -> Option<BossMove> {
        let gates = self.move_gates.as_deref();
        if gates.is_some_and(|gates| gates.len() != self.moves.len()) {
            return None;
        }
        let away = self.band(here, at);
        let fit: Vec<BossMove> = (self.moves.iter().copied().enumerate())
            .filter(|&(index, mv)| {
                away <= mv.reach
                    && mv.weight > 0
                    && gates.is_none_or(|gates| gates[index])
                    && (mv.thrown || self.within(here, at, mv.reach))
            })
            .map(|(_, mv)| mv)
            .collect();
        let total: u32 = fit.iter().map(|mv| mv.weight).sum();
        if total == 0 {
            return None;
        }
        let mut draw = ((self.unit() * total as f32) as u32).min(total - 1);
        for mv in fit {
            if draw < mv.weight {
                return Some(mv);
            }
            draw -= mv.weight;
        }
        None
    }

    pub(crate) fn position(&self, now: Instant) -> [f32; 3] {
        let elapsed = now.saturating_duration_since(self.since).as_secs_f32();
        let [x, y, z] = self.origin;
        let [vx, vy, vz] = self.velocity;
        [x + vx * elapsed, y + vy * elapsed, z + vz * elapsed]
    }

    /// Its collision box's sides ([`MobSeed`]).
    pub(crate) fn bounds(&self) -> [f32; 3] {
        self.bounds
    }

    /// The middle of its box at `now`.
    pub(crate) fn centre(&self, now: Instant) -> [f32; 3] {
        let [x, y, z] = self.position(now);
        [x, y + self.bounds[1] / 2.0, z]
    }

    pub(crate) fn attack(&self) -> &MobAttack {
        &self.attack
    }

    /// Its velocity (zero while it stands).
    pub(crate) fn velocity(&self) -> [f32; 3] {
        self.velocity
    }

    /// The way it faces, in radians (0 faces +z, growing towards +x).
    pub(crate) fn yaw(&self) -> f32 {
        self.yaw
    }

    /// The way it looks: its target's bearing while it shoots, else the way it faces.
    pub(crate) fn look(&self) -> f32 {
        self.look.unwrap_or(self.yaw)
    }

    pub(crate) fn moving(&self) -> bool {
        self.velocity != [0.0; 3]
    }

    /// Whether it heals at home ([`Act::Home`]).
    pub(crate) fn healing(&self) -> bool {
        self.state == State::Heal
    }

    /// Its vitals are whole again at `now` (`Sim::tick_mobs`): its heal ends and it idles.
    pub(crate) fn healed(&mut self, now: Instant) {
        if self.state == State::Heal {
            self.state = State::Idle;
            self.next_think = now + self.ai.wander_think;
        }
    }

    pub(crate) fn dead(&self) -> bool {
        self.state == State::Dead
    }

    /// Its AI state as the players see it, when it is not idle: what a player who comes later
    /// must be told.
    pub(crate) fn shown_state(&self) -> Option<MobState> {
        match self.state {
            State::Chase { target } => Some(MobState::Chase { target }),
            State::Return => Some(MobState::GiveUp),
            State::Follow => Some(MobState::Follow),
            State::Dead => Some(MobState::Dead),
            State::Idle | State::Walk | State::Wander { .. } | State::Heal => None,
        }
    }

    /// A fighting shooter's slows as the players were last told them, beyond its chase's state:
    /// its walking slow while it walks, and a shot's slow while one lasts; `None` for any other
    /// mob. What a player who comes later must be told.
    pub(crate) fn shown_slows(&self) -> Option<(Option<f32>, Option<f32>)> {
        let ranged = match &self.attack {
            MobAttack::Ranged(ranged) => ranged.tactics(),
            _ => self.shoots()?,
        };
        matches!(self.state, State::Chase { .. }).then(|| {
            (
                self.walking_slow(ranged.walk_slow),
                self.cast_until.map(|_| ranged.cast_slow),
            )
        })
    }

    /// Its time between swings from now on: a minion's upgrade's action time (`crate::fuel`).
    pub(crate) fn set_attack_period(&mut self, period: Duration) {
        self.ai.attack_period = period;
    }

    /// Its time between swings: its 0x56 f3 × stat 24, a walker's.
    pub(crate) fn attack_period(&self) -> Duration {
        self.ai.attack_period
    }

    /// The factor its effects put on its speed from now on ([`sheet::MobSheet::movement_factor`]):
    /// its next think sets the course it holds anew at it.
    pub(crate) fn set_speed_factor(&mut self, factor: f32) {
        self.speed_factor = factor;
    }

    /// Its place around its target from now on, when others chase the same one
    /// ([`surround_offset`]) and it takes places (`MobSeed::zoned`'s do not); `None` runs
    /// straight at it.
    pub(crate) fn surround(&mut self, place: Option<[f32; 2]>) {
        self.place = place.filter(|_| self.ai.surround_radius > 0.0);
    }

    /// The player entity or lure it is after, if any.
    pub(crate) fn target(&self) -> Option<EntityId> {
        match self.state {
            State::Chase { target } => Some(target),
            _ => None,
        }
    }

    /// The player entity `attacker` hit the mob at `now` and it lived: one that was not chasing
    /// chases the attacker, but an [`Stance::Immobile`]; `true` when it was not chasing before.
    pub(crate) fn provoke(&mut self, attacker: EntityId, now: Instant) -> bool {
        debug_assert!(!self.dead(), "a dead mob provoked");
        if let Some(provoked) = self.critter_provoked(attacker) {
            return provoked;
        }
        // One of no attack state stays as it is.
        if self.stance == Stance::Immobile {
            return false;
        }
        let provoked = !matches!(self.state, State::Chase { .. });
        // A stunned mind's clock stands.
        let clock = self.mind_clock(now);
        if provoked {
            if matches!(self.state, State::Wander { .. }) {
                // Its leash runs from here, as from an aggro (FACT `FUN_140613620`).
                self.home = self.position(now);
            }
            // The hit's frame tells the chase, the walking modifier off with it.
            self.state = State::Chase { target: attacker };
            self.new_chase(now, attacker);
            (self.running, self.backs) = (true, false);
            self.fight_from = clock;
        }
        self.engaged = clock;
        provoked
    }

    /// A hit killed the mob at `now` (`Sim::mob_dies` calls it): it stops where it is.
    pub(crate) fn die(&mut self, now: Instant) {
        debug_assert!(!self.dead(), "a dead mob died again");
        self.origin = self.position(now);
        self.velocity = [0.0; 3];
        (self.pull, self.pulled, self.pull_blocked) = ([0.0; 2], [0.0; 2], [0.0; 2]);
        self.drive = None;
        self.since = now;
        self.state = State::Dead;
        self.swing = None;
        self.look = None;
        self.cast_until = None;
    }

    /// Moves the mob to `now` over `terrain` and decides what it does, given the players of its
    /// world (entity id, position); returns what the players should be told, a critter's less
    /// what would hurt ([`critter`]).
    pub(crate) fn think(
        &mut self,
        now: Instant,
        players: &[(EntityId, [f32; 3])],
        terrain: &impl Terrain,
    ) -> Vec<Act> {
        let mut acts = self.thinking(now, players, terrain);
        self.harmless(&mut acts);
        acts
    }

    /// [`Brain::think`] whatever it hurts.
    fn thinking(
        &mut self,
        now: Instant,
        players: &[(EntityId, [f32; 3])],
        terrain: &impl Terrain,
    ) -> Vec<Act> {
        let mut acts = Vec::new();
        if now < self.awake {
            // One born in the air falls from its birth; its mind waits (a zone spawn's mob).
            if !self.grounded {
                self.over_terrain(now, terrain, &mut acts);
            }
            return acts;
        }
        if !self.dead() {
            self.cooled(now, &mut acts);
        }
        // Its last stun ended: its mind goes on where it stood.
        if !self.stunned
            && let Some(since) = self.stunned_since.take()
        {
            self.resume(now.saturating_duration_since(since));
        }
        if !self.dead() {
            self.over_terrain(now, terrain, &mut acts);
        }
        // In the air with a target, its give-up's clock stands (FACT `FUN_140612f90`).
        let frame = now.saturating_duration_since(self.thought);
        self.thought = now;
        if !self.grounded && self.target().is_some() && !self.stunned {
            self.engaged = self.engaged.checked_add(frame).unwrap_or(self.engaged);
        }
        if self.stunned && !self.dead() {
            // Its mind stands, and its course stops: a stun's factor is 0. A pull still moves it.
            self.follow_factor(now, &mut acts);
            self.follow_crowd(now, &mut acts);
            self.follow_pull(now, &mut acts);
            if self.pulled != [0.0; 2] {
                self.follow_position(now, &mut acts);
            }
            return acts;
        }
        if !self.dead() {
            self.rearm_draws(now);
        }
        let here = self.position(now);
        // A taunt holds it: its chase takes the taunter (FACT `FUN_1407a2780`).
        if let Some(taunter) = self.taunter.filter(|&t| {
            !self.dead() && self.target() != Some(t) && self.stance != Stance::Immobile
        }) {
            self.take(now, here, taunter);
            self.swing = None;
            acts.push(Act::State(MobState::Chase { target: taunter }));
        }
        match self.state {
            State::Dead => return acts,
            _ if self.drive.is_some() || self.leaping => {}
            State::Idle | State::Walk | State::Wander { .. } | State::Follow => {
                let beyond = |leader: Leader| distance(here, leader.at) > leader.starts;
                if self.is_critter() {
                    self.critter_think(now, here, players, &mut acts);
                } else if let Some(target) = self.aggro(now) {
                    self.take(now, here, target);
                    acts.push(Act::State(MobState::Chase { target }));
                    self.chase(now, here, players, &mut acts);
                } else if self.state == State::Follow || self.leader.is_some_and(beyond) {
                    self.follow(now, here, &mut acts);
                } else if self
                    .drawing
                    .as_ref()
                    .is_some_and(|drawing| now >= drawing.ends)
                    && let Some(mv) = self.next_move(now, false)
                {
                    // Its sequence's aimless use, its target lost.
                    acts.push(Act::Use {
                        target: None,
                        slot: mv.slot,
                    });
                } else if !self.stance.walks() {
                    // A turret with no target, or an immobile, neither turns nor steps nor
                    // wanders.
                } else if let State::Wander { to } = self.state {
                    self.wander_idly(now, here, to, &mut acts);
                } else if now >= self.next_think
                    && self.drawing.as_ref().is_some_and(|drawing| drawing.fought)
                    && !self.rooted()
                {
                    // In its attack state still, with no target.
                    self.next_think = now + NO_TARGET_THINK;
                    let yaw = self.unit() * std::f32::consts::TAU - std::f32::consts::PI;
                    if self.turns() {
                        self.yaw = yaw;
                    }
                    let steps = self.unit() * NO_TARGET_STEP < 1.0 && self.walks;
                    let speed = if steps { self.ai.walk_speed } else { 0.0 };
                    let velocity = [self.yaw.sin() * speed, 0.0, self.yaw.cos() * speed];
                    if self.walks || self.turns() {
                        self.set_motion(now, here, velocity, &mut acts);
                    }
                } else if now >= self.next_think && !self.is_boss() && !self.rooted() {
                    self.next_think = now + self.ai.wander_think;
                    self.wander(now, here, &mut acts);
                }
            }
            State::Heal => {
                if let Some(target) = self.aggro(now) {
                    self.take(now, here, target);
                    acts.push(Act::State(MobState::Chase { target }));
                    self.chase(now, here, players, &mut acts);
                }
            }
            State::Chase { .. } => self.chase(now, here, players, &mut acts),
            State::Return => {
                // Held on its way home this long, it makes its home where it stands. One back from
                // its leash waits its AI's `return_held`, as it never gives up by time, and stops
                // over its home at its own height, as it may have taken its target in the air
                // (ours).
                let back = self
                    .plan()
                    .filter(|plan| plan.returns && !plan.roster)
                    .map(|_| self.ai.return_held);
                let wait = back.unwrap_or(self.ai.give_up);
                if (self.held).is_some_and(|since| now.saturating_duration_since(since) >= wait) {
                    self.home = here;
                }
                // Its way home: along its path; straight on a straight one, past its end, or with
                // none found, where the first block that stops it ends its way (INFERRED: the
                // official spider that fell ended its return 11 blocks short, s8-mob-motion 6.3).
                let next = self.route.as_ref().map(|route| route.next);
                let aim = match self.path_aim(None, here) {
                    Some(Some(cell)) => cell,
                    Some(None) | None => self.home,
                };
                let passed = next != self.route.as_ref().map(|route| route.next);
                let arrived = aim == self.home && self.arrived(here, self.home);
                let stopped = self.walled || self.held.is_some();
                let lost = (self.route.as_ref())
                    .is_some_and(|route| route.target.is_none() && route.cells.is_none());
                if stopped && lost {
                    self.home = here;
                }
                if arrived || (stopped && distance(here, self.home) <= HOME_REACHED) {
                    let over = [self.home[0], here[1], self.home[2]];
                    let stop = match back {
                        _ if !arrived => here,
                        Some(_) => over,
                        None => self.home,
                    };
                    self.set_motion(now, stop, [0.0; 3], &mut acts);
                    // It heals there until it is whole, then idles ([`Brain::healed`]).
                    self.state = State::Heal;
                    // A roster birth home wanders again (ours).
                    if let Some(drawing) = self.drawing.as_deref_mut() {
                        drawing.fought &= !drawing.plan.roster;
                    }
                    acts.push(Act::Home);
                } else if !self.rooted() {
                    let off = angle_between(yaw_to(here, aim), self.yaw);
                    let due = now.saturating_duration_since(self.steered) >= self.ai.steer_period;
                    let held = self.held.is_some();
                    let turned = (due || held || passed) && off > self.ai.steer_angle;
                    if (!self.on_course() && !held) || turned {
                        self.head_for(now, here, aim, self.ai.walk_speed, &mut acts);
                    }
                }
            }
        }
        self.follow_factor(now, &mut acts);
        self.follow_crowd(now, &mut acts);
        self.follow_pull(now, &mut acts);
        if self.moving() {
            self.follow_position(now, &mut acts);
        }
        acts
    }

    /// Where it is, told again once its AI's `transform_period` passed since it last was, unless a
    /// move told it at this tick.
    fn follow_position(&mut self, now: Instant, acts: &mut Vec<Act>) {
        if now.saturating_duration_since(self.told_position) >= self.ai.transform_period
            && !acts.iter().any(|act| matches!(act, Act::Move { .. }))
        {
            self.told_position = now;
            acts.push(self.told_place(self.position(now)));
        }
    }

    /// Its move since the last tick against `terrain`: the client's sweep of its box,
    /// one axis at a time, with the climb of a one-block step, the step down one, the fall under its
    /// gravity and the landing. On flat ground and in the air with nothing in the way the course it
    /// set stays as it was, and nothing is told.
    fn over_terrain(&mut self, now: Instant, terrain: &impl Terrain, acts: &mut Vec<Act>) {
        let dt = now.saturating_duration_since(self.since).as_secs_f32();
        if dt <= 0.0 {
            return;
        }
        let bounds = self.bounds;
        let [vx, vy, vz] = self.velocity;
        let vy = if self.grounded {
            vy
        } else {
            (vy + self.gravity * dt).max(FALL_LIMIT)
        };
        let want = [vx * dt, vy * dt, vz * dt];
        let course = Course::of(self);
        // On a course it already swept clear, only the leg since is swept; clear, it ends where the
        // whole sweep would, and a meeting is swept whole as before.
        let clear = (self.swept)
            .filter(|(swept, _)| *swept == course)
            .is_some_and(|(_, from)| {
                let to = [0, 1, 2].map(|k| self.origin[k] + want[k]);
                course_clear(from, to, bounds, terrain)
            });
        let mut at = self.origin;
        let (fall, hit_y) = if clear {
            (want[1], false)
        } else {
            sweep(body_box(at, bounds), 1, want[1], terrain)
        };
        at[1] += fall;
        let (along_x, hit_x) = if clear {
            (want[0], false)
        } else {
            sweep(body_box(at, bounds), 0, want[0], terrain)
        };
        at[0] += along_x;
        let (along_z, hit_z) = if clear {
            (want[2], false)
        } else {
            sweep(body_box(at, bounds), 2, want[2], terrain)
        };
        at[2] += along_z;
        let mut velocity = [vx, vy, vz];
        let mut stepped = false;
        if hit_x || hit_z {
            let rest = [want[0] - along_x, want[2] - along_z];
            let onto = (self.grounded && rest[0].hypot(rest[1]) > STEP_REST)
                .then(|| climb(at, rest, bounds, terrain))
                .flatten();
            if let Some(onto) = onto {
                at = onto;
                stepped = true;
            } else {
                // The course it means loses the blocked axis too; a drive stops.
                let driven = self.drive.is_some();
                for (k, hit, v) in [(0, hit_x, vx), (1, hit_z, vz)] {
                    if hit && self.pulled[k] * v > 0.0 {
                        self.pull_blocked[k] = v.signum();
                    }
                }
                if hit_x || driven {
                    velocity[0] = 0.0;
                    (self.meant[0], self.pushed[0], self.pulled[0]) = (0.0, 0.0, 0.0);
                }
                if hit_z || driven {
                    velocity[2] = 0.0;
                    (self.meant[2], self.pushed[1], self.pulled[1]) = (0.0, 0.0, 0.0);
                }
                self.walled = true;
            }
        }
        let landed = !self.grounded && hit_y && want[1] < 0.0;
        let mut grounded = self.grounded || landed;
        if landed {
            velocity[1] = 0.0;
        }
        if self.grounded && !stepped && !on_ground(at, bounds, terrain) {
            let (drop, found) = sweep(body_box(at, bounds), 1, -STEP_DOWN, terrain);
            if found {
                at[1] += drop;
                stepped = true;
            } else if self.drive.is_some() {
                // A drive stops at the edge: where its box last stands on ground on its way.
                let from = self.origin;
                let way = |share: f32| std::array::from_fn(|k| from[k] + (at[k] - from[k]) * share);
                let (mut on, mut off) = (0.0, 1.0);
                for _ in 0..EDGE_STEPS {
                    let mid = f32::midpoint(on, off);
                    if on_ground(way(mid), bounds, terrain) {
                        on = mid;
                    } else {
                        off = mid;
                    }
                }
                (at, velocity, self.meant) = (way(on), [0.0; 3], [0.0; 3]);
                stepped = true;
            } else {
                // It walked off an edge since the last tick: one tick of gravity, as the official
                // server's first.
                grounded = false;
                velocity[1] = self.gravity * dt.min(TICK.as_secs_f32());
            }
        }
        let horizontal = |v: [f32; 3]| v[0] != 0.0 || v[2] != 0.0;
        if horizontal(self.velocity) && !horizontal(velocity) {
            self.held.get_or_insert(now);
        } else if horizontal(velocity) {
            self.held = None;
        }
        if landed {
            // What threw it ends; a course it set stays as it was.
            velocity[0] = self.meant[0] * self.velocity_factor;
            velocity[2] = self.meant[2] * self.velocity_factor;
            (self.pulled, self.pull_blocked) = ([0.0; 2], [0.0; 2]);
        }
        if at == self.position(now) && velocity == self.velocity && grounded == self.grounded {
            // The same course on: the next tick sweeps on from here.
            let swept = !(hit_x || hit_y || hit_z || stepped);
            self.swept = swept.then_some((course, at));
            return;
        }
        self.origin = at;
        self.since = now;
        self.swept = None;
        self.grounded = grounded;
        if velocity != self.velocity {
            self.velocity = velocity;
            // A drive's velocity is not told (`played`).
            if self.drive.is_none() {
                acts.push(Act::Velocity { velocity });
            }
        }
        if stepped || landed {
            self.told_position = now;
            acts.push(self.told_place(at));
        }
    }

    /// It takes `target` at `now` from `here`: its chase begins, an aggro's.
    fn take(&mut self, now: Instant, here: [f32; 3], target: EntityId) {
        self.state = State::Chase { target };
        self.new_chase(now, target);
        self.engaged = now;
        self.fight_from = now;
        self.next_swing = self.next_swing.max(now);
        (self.running, self.backs) = (true, false);
        if let Some(drawing) = &mut self.drawing {
            // Its leash runs from here (FACT `FUN_140613620`), a roster birth's from its home.
            if !drawing.plan.roster {
                self.home = here;
            }
            drawing.fought = true;
            drawing.picks = now + drawing.plan.retarget;
        }
    }

    /// A Pinnacle's Titan, born at `now`, takes the target it was offered in its birth's frame:
    /// the one it took.
    pub(crate) fn wake_fighting(&mut self, now: Instant) -> Option<EntityId> {
        let here = self.position(now);
        let target = self.aggro(now)?;
        self.take(now, here, target);
        Some(target)
    }

    /// A Titan's or a roster birth's draw timer at `now`: come due while a use runs
    /// or its sequence has moves to come, it is armed again a period on from this tick, and no
    /// draw is made.
    fn rearm_draws(&mut self, now: Instant) {
        let rearms = |drawing: &&Drawing| drawing.plan.titan() || drawing.plan.roster;
        let Some(drawing) = self.drawing.as_deref().filter(rearms) else {
            return;
        };
        let busy = now < drawing.ends || !drawing.next.is_empty();
        if busy && now >= self.next_swing {
            self.next_swing = now + drawing.action;
        }
    }

    /// The target it may take at `now`, offered at this tick ([`Brain::offer`]).
    pub(crate) fn aggro(&self, now: Instant) -> Option<EntityId> {
        self.pick.filter(|&(at, _)| at == now)?.1
    }

    /// Whether it was offered a pick at `now`, none where its walk waited: it looks again at the
    /// next tick.
    pub(crate) fn looked(&self, now: Instant) -> bool {
        self.pick.is_some_and(|(at, _)| at == now)
    }

    /// Whether a `turret` drops its target at `now`: at its pick, between sequences where it draws
    /// ([`Brain::draw`]), no player is within its search (FACT `FUN_14077a140`).
    fn drops(&self, now: Instant, players: &[(EntityId, [f32; 3])]) -> bool {
        let picks = (self.drawing.as_deref()).is_none_or(|drawing| {
            drawing.next.is_empty() && now >= drawing.ends.max(drawing.picks)
        });
        let turret = self.stance == Stance::Turret;
        turret && picks && self.candidates(now, self.search(), players).is_empty()
    }

    /// One wander think.
    fn wander(&mut self, now: Instant, here: [f32; 3], acts: &mut Vec<Act>) {
        let roll = self.unit();
        let walking = self.state == State::Walk;
        if walking && roll >= self.ai.p_continue {
            self.set_motion(now, here, [0.0; 3], acts);
            self.state = State::Idle;
            return;
        }
        if !walking && roll >= self.ai.p_start {
            if roll < self.ai.p_start + self.ai.p_turn {
                self.yaw = self.unit() * std::f32::consts::TAU - std::f32::consts::PI;
                acts.push(Act::Turn { yaw: self.yaw });
            }
            return;
        }
        // Set off, or go on in a new heading; back towards home when it strayed.
        let away = distance(here, self.home);
        let heading = if away > self.ai.wander_tether {
            yaw_to(here, self.home) + (self.unit() - 0.5) * std::f32::consts::FRAC_PI_2
        } else {
            self.unit() * std::f32::consts::TAU - std::f32::consts::PI
        };
        self.yaw = heading;
        let velocity = [
            heading.sin() * self.ai.walk_speed,
            0.0,
            heading.cos() * self.ai.walk_speed,
        ];
        self.set_motion(now, here, velocity, acts);
        self.state = State::Walk;
    }

    /// One tick of its follow from `here` ([`Brain::lead`]): on to its owner, steering anew when
    /// its owner moved off its line or its pace changed, or a stop within its `within`, standing.
    fn follow(&mut self, now: Instant, here: [f32; 3], acts: &mut Vec<Act>) {
        let Some(leader) = self
            .leader
            .filter(|leader| distance(here, leader.at) > leader.within)
        else {
            self.set_motion(now, here, [0.0; 3], acts);
            self.state = State::Idle;
            self.next_think = now + self.ai.wander_think;
            acts.push(Act::State(MobState::Idle));
            return;
        };
        let turned = angle_between(yaw_to(here, leader.at), self.yaw) > self.ai.steer_angle;
        let repaced = (self.told_speed - leader.speed).abs() > 1e-3;
        if self.state != State::Follow {
            self.state = State::Follow;
            acts.push(Act::State(MobState::Follow));
        } else if self.on_course() && !turned && !repaced {
            return;
        }
        self.head_for(now, here, leader.at, leader.speed, acts);
    }

    /// Whether it goes to its owner ([`Brain::lead`]).
    pub(crate) fn following(&self) -> bool {
        self.state == State::Follow
    }

    /// One tick of [`Wander`] from `here`, walking to `to` or standing.
    fn wander_idly(
        &mut self,
        now: Instant,
        here: [f32; 3],
        to: Option<[f32; 3]>,
        acts: &mut Vec<Act>,
    ) {
        let Some(pace) = self.plan().and_then(|plan| plan.wander).map(|w| w.pace) else {
            return;
        };
        if let Some(to) = to {
            // A walk runs to its point, thinking nothing on its way, and one a block stops ends
            // where it stands ([`Wander`]).
            let walks_on = !self.arrived_within(here, to, WANDER_REACHED) && self.held.is_none();
            if walks_on && self.on_course() {
                return;
            }
            self.set_motion(now, here, [0.0; 3], acts);
            self.state = State::Wander { to: None };
            self.next_think = now + self.ai.wander_think;
        }
        if now < self.next_think || self.rooted() {
            return;
        }
        self.next_think = now + self.ai.wander_think;
        if self.unit() < WANDER_WALKS && self.walks && self.turns() {
            let bearing = self.unit() * std::f32::consts::TAU;
            // Ours: `FUN_14080a4e0`'s draw of a reachable point (16 tries) was not read.
            let reach = self.unit() * WANDER_RADIUS;
            let [x, y, z] = here;
            let to = [x + bearing.sin() * reach, y, z + bearing.cos() * reach];
            self.head_for(now, here, to, self.ai.chase_speed() * pace, acts);
            self.state = State::Wander { to: Some(to) };
            return;
        }
        if self.unit() < WANDER_TURNS && self.turns() {
            self.yaw = self.unit() * std::f32::consts::TAU - std::f32::consts::PI;
            acts.push(Act::Turn { yaw: self.yaw });
        }
    }

    /// A boss's part of a chase tick ([`BossMove`]): its move on its way lands, and when it may it
    /// draws its next for the target at `at` and stops to make it, on the engine where it runs
    /// there, standing to its use's end. Returns whether it made one.
    fn boss_move(
        &mut self,
        now: Instant,
        here: [f32; 3],
        at: [f32; 3],
        target: EntityId,
        players: &[(EntityId, [f32; 3])],
        acts: &mut Vec<Act>,
    ) -> bool {
        if let Some((lands, on, mv)) = self.boss_swing
            && now >= lands
        {
            self.boss_swing = None;
            if mv.engine {
                // The engine lands it.
            } else if mv.thrown {
                acts.push(Act::Fire { slot: mv.slot });
            } else if players
                .iter()
                .any(|(entity, p)| *entity == on && self.within(here, *p, mv.area))
            {
                acts.push(Act::Hit {
                    target: on,
                    power: mv.power,
                });
            }
        }
        if self.drawing.is_some() {
            // It walks on through its uses.
            self.draw(now, here, at, target, acts);
            return false;
        }
        if self.boss_swing.is_some() || now < self.next_swing {
            // It stands in its move.
            return self.boss_swing.is_some();
        }
        let Some(mv) = self.pick_move(here, at) else {
            return false;
        };
        self.set_motion(now, here, [0.0; 3], acts);
        self.face(now, here, at, acts);
        let lands = if mv.engine { mv.lasts } else { mv.delay };
        self.next_swing = now + lands + self.ai.boss_recovery;
        self.engaged = now;
        self.boss_swing = Some((now + lands, target, mv));
        let slot = mv.slot;
        acts.push(if mv.engine {
            Act::Use {
                target: Some(target),
                slot,
            }
        } else {
            Act::Swing { target, slot }
        });
        true
    }

    /// A drawing mob's part of a chase tick: with no use under way it takes the
    /// nearest player anew every 0xDE f2 between sequences, then starts its sequence's next
    /// ability, or draws one when its timer is out, but for a thrower backing off.
    fn draw(
        &mut self,
        now: Instant,
        here: [f32; 3],
        at: [f32; 3],
        target: EntityId,
        acts: &mut Vec<Act>,
    ) {
        let Some(drawing) = self.drawing.as_deref() else {
            return;
        };
        let between = drawing.next.is_empty();
        if now < drawing.ends || (between && now < drawing.picks.min(self.next_swing)) {
            return;
        }
        if between && now >= drawing.picks && self.looked(now) {
            let pinned = self.taunted();
            let nearest = (self.aggro(now)).filter(|&other| other != target && !pinned);
            if let Some(drawing) = &mut self.drawing {
                drawing.picks = now + drawing.plan.retarget;
            }
            if let Some(other) = nearest {
                if !self.plan().is_some_and(|plan| plan.roster) {
                    self.home = here;
                }
                self.retarget(now, other, acts);
                return;
            }
        }
        // A thrower backing off takes the no-target step, not its attack (FACT `FUN_14061afc0`).
        let backs =
            self.tactic == Tactic::BackAway && self.plan().is_some_and(|p| p.throws.is_some());
        if between && backs {
            return;
        }
        if between && now >= self.next_swing {
            let drawn = self.pick_sequence(now, here, (target, at));
            let Some(drawing) = self.drawing.as_deref_mut() else {
                return;
            };
            // One that took its target at this tick read its gates without it: it tries again
            // at the next tick.
            let share = match drawn {
                Some(_) => 1.0,
                None if now == self.fight_from => 0.0,
                None => RETRY_SHARE,
            };
            self.next_swing = now + drawing.action.mul_f32(share);
            drawing.next = drawn.unwrap_or_default();
        }
        // Between sequences, a move comes from the draw just made.
        let Some(mv) = self.next_move(now, between) else {
            return;
        };
        // A `meleeBasic`'s next draw comes its period after its sequence's last use ends.
        let last = (self.drawing.as_deref()).filter(|d| d.plan.from_end && d.next.is_empty());
        if let Some(drawing) = last {
            self.next_swing = drawing.ends + drawing.action;
        }
        if !mv.engine {
            self.boss_swing = Some((now + mv.delay, target, mv));
        }
        if !self.on_course() {
            self.face(now, here, at, acts);
        }
        let slot = mv.slot;
        acts.push(if mv.engine {
            Act::Use {
                target: Some(target),
                slot,
            }
        } else {
            Act::Swing { target, slot }
        });
    }

    /// Its drawn sequence's next move, begun at `now`, its first when `drawn`: the use's end,
    /// slot and cooldown set.
    fn next_move(&mut self, now: Instant, drawn: bool) -> Option<BossMove> {
        let drawing = self.drawing.as_deref_mut()?;
        let mv = drawing.next.pop_front()?;
        drawing.ends = now + mv.lasts;
        drawing.using = Some(mv.slot);
        drawing.drawn = drawn;
        if !mv.cooldown.is_zero() {
            drawing.cooling.insert(mv.slot, now + mv.cooldown);
        }
        self.engaged = now;
        Some(mv)
    }

    /// The cooldowns of its drawn abilities that ended by `now`, each told and forgotten
    /// ([`Act::Cooled`]).
    fn cooled(&mut self, now: Instant, acts: &mut Vec<Act>) {
        let Some(drawing) = self.drawing.as_deref_mut() else {
            return;
        };
        drawing.cooling.retain(|&slot, until| {
            let over = *until <= now;
            if over {
                acts.push(Act::Cooled { slot });
            }
            !over
        });
    }

    /// The moves of a sequence drawn by weight among those whose condition holds, none of whose
    /// abilities cools at `now` and whose gate finds the target at `at` from `here`, its body
    /// where told ([`crate::ability_entities::Target::reached`]).
    fn pick_sequence(
        &mut self,
        now: Instant,
        here: [f32; 3],
        (target, at): (EntityId, [f32; 3]),
    ) -> Option<VecDeque<BossMove>> {
        let roll = self.unit();
        let drawing = self.drawing.as_deref()?;
        let foe = drawing.foe.as_ref().filter(|foe| foe.entity == target);
        let finds = |index: usize, gate: &BrainShape| {
            let anchor = drawing.gates.get(index).copied().flatten();
            let reach = MeleeReach {
                shape: gate.shape,
                on_bone: anchor.is_some(),
                sweep: anchor.and_then(|anchor| Sweep::new([anchor])).map(Arc::new),
            };
            let yaw = Some(self.yaw);
            foe.map_or_else(
                || reach.reaches(here, yaw, at, TARGET_RADIUS, MOB_HEIGHT),
                |foe| foe.reached(&reach, here, yaw),
            )
        };
        let cools = |mv: &BossMove| drawing.cooling.get(&mv.slot).is_some_and(|&to| now < to);
        // A move it lands itself, not thrown, only within its reach.
        let lands = |mv: &BossMove| mv.engine || mv.thrown || self.within(here, at, mv.reach);
        let open: Vec<&BossSequence> = (drawing.plan.sequences.iter())
            .zip(&drawing.holds)
            .enumerate()
            .filter(|&(index, (sequence, &holds))| {
                let gate = sequence.gate.as_ref();
                holds
                    && sequence.weight > 0
                    && gate.is_none_or(|gate| finds(index, gate))
                    && sequence.moves.first().is_none_or(lands)
            })
            .map(|(_, (sequence, _))| sequence)
            .filter(|sequence| !sequence.moves.iter().any(cools))
            .collect();
        let total: u32 = open.iter().map(|sequence| sequence.weight).sum();
        let mut left = (roll * total as f32) as u32;
        let drawn = open.into_iter().find(|sequence| {
            let lands = left < sequence.weight;
            left = left.saturating_sub(sequence.weight);
            lands
        })?;
        Some(drawn.moves.iter().copied().collect())
    }

    /// One tick of a chase: give up and go home, stop and swing, or run at the target.
    fn chase(
        &mut self,
        now: Instant,
        here: [f32; 3],
        players: &[(EntityId, [f32; 3])],
        acts: &mut Vec<Act>,
    ) {
        let State::Chase { target } = self.state else {
            return;
        };
        let found = players
            .iter()
            .find(|(entity, _)| *entity == target)
            .map(|(_, at)| *at);
        // Its taunt over, it picks anew: the nearest, else none, and it gives up (FACT
        // `FUN_1407a2ba0`); where its walk waited, at the next tick.
        let repick = (self.untaunted && self.looked(now)).then(|| self.aggro(now));
        self.untaunted &= repick.is_none();
        if let Some(Some(next)) = repick
            && next != target
        {
            self.retarget(now, next, acts);
            return;
        }
        // Its lure gone, it takes its pick anew before it gives up (FACT `FUN_14077a140`), holding
        // while its walk waits.
        let lost_lure = found.is_none() && self.lured;
        if lost_lure && !self.looked(now) {
            return;
        }
        self.lured = found.is_some() && self.lures.contains(&target);
        if let Some(next) = lost_lure.then(|| self.aggro(now)).flatten() {
            self.retarget(now, next, acts);
            return;
        }
        let give_up = match &self.attack {
            MobAttack::Melee | MobAttack::Chase => self.ai.give_up,
            MobAttack::Ranged(ranged) => ranged.give_up,
        };
        let wander = self.plan().and_then(|plan| plan.wander);
        // A `meleeBoss`'s leash is the exe's sphere (FACT `FUN_140613620`), any other's flat
        // (ours).
        let measure: fn([f32; 3], [f32; 3]) -> f32 = match wander {
            Some(_) => distance_3d,
            None => distance,
        };
        let leashed = measure(here, self.home) > self.ai.leash_radius;
        let dropped = self.drops(now, players);
        let held = now.saturating_duration_since(self.engaged) < give_up && !leashed && !dropped;
        let kept = self.taunter == Some(target) || (held && repick != Some(None));
        let Some(at) = found.filter(|_| kept) else {
            self.swing = None;
            self.look = None;
            if self.cast_until.take().is_some() {
                // Its shot's slow goes before the give-up's slow comes.
                acts.push(Act::Cast {
                    slow: None,
                    walking: !self.running,
                });
            }
            self.boss_swing = None;
            (self.running, self.backs) = (false, false);
            self.end_flee();
            let returns = leashed && self.plan().is_some_and(|plan| plan.returns);
            // Past its leash a `meleeBoss` drops its target for its `idlewander`.
            let wanders = leashed && wander.is_some();
            // A roster birth gives up as before it drew ([`BossPlan::stays`]).
            let kept_on = self.plan().is_some_and(|plan| plan.stays && !plan.roster);
            let stays = (kept_on && !returns) || self.is_boss();
            // One a chain bore that never walks has no way home ([`MobSeed::ranked`]), and a
            // turret has no `return` state ([`Stance::Turret`]).
            let stays = stays || (self.ranked && !self.walks) || !self.stance.walks();
            if let Some(drawing) = &mut self.drawing {
                // Its next an aimless use on the engine, it still comes where it stays (ours).
                let next = drawing.next.front();
                let on = stays && !wanders && next.is_some_and(|mv| mv.engine && mv.aimless);
                drawing.next.truncate(usize::from(on));
            }
            if stays {
                // `meleeboss` has no `return` state (FACT, [`BossMove`]), and `stay in combat`
                // keeps it in its attack state (FACT `FUN_140612f90`) but for a leash that takes
                // it to its `return` ([`BossPlan::returns`]) or `idlewander`: it stays where it is.
                self.home = here;
                self.set_motion(now, here, [0.0; 3], acts);
                self.state = State::Idle;
                acts.push(Act::State(MobState::Idle));
                if let Some(wander) = wander.filter(|_| wanders) {
                    // `idlewander` walks at its f12 (FACT `FUN_14061ca00`): the client is told,
                    // as its chase took the walking slow off.
                    self.state = State::Wander { to: None };
                    self.next_think = now + self.ai.wander_think;
                    acts.push(Act::Pace {
                        slow: Some(wander.pace),
                        casting: false,
                    });
                }
                return;
            }
            // It sets off straight for home; its path ([`Brain::home_due`]) steers it from the
            // next tick.
            self.state = State::Return;
            self.route = None;
            acts.push(Act::State(MobState::GiveUp));
            self.head_for(now, here, self.home, self.ai.walk_speed, acts);
            return;
        };
        if let MobAttack::Ranged(ranged) = &self.attack {
            let ranged = ranged.clone();
            self.shoot(now, here, at, target, &ranged, players, acts);
            return;
        }
        if let Some((lands, on)) = self.swing
            && now >= lands
        {
            self.swing = None;
            // A turret's gate is its whole reach ([`gate_reach`]; ours).
            let reach = match self.stance {
                Stance::Turret => self.ai.hit_reach.max(self.reach),
                _ => self.ai.hit_reach,
            };
            if (players.iter()).any(|(entity, at)| *entity == on && self.within(here, *at, reach)) {
                acts.push(Act::Hit {
                    target: on,
                    power: 1.0,
                });
            }
        }
        let away = self.band(here, at);
        // A melee mob swings at a target level with it.
        let swings = self.attack == MobAttack::Melee && self.within(here, at, self.reach);
        if self.has_moves() {
            if self.boss_move(now, here, at, target, players, acts) {
                return;
            }
        } else if away <= self.reach && swings && now >= self.next_swing {
            self.face(now, here, at, acts);
            self.next_swing = now + self.ai.attack_period;
            self.engaged = now;
            self.swing = Some((now + HIT_DELAY, target));
            acts.push(Act::Swing { target, slot: 0 });
            return;
        }
        // A drawing `shooterBasic` moves as the firefly does, and so does a minion shooter.
        if let Some(tactics) = self.shoots() {
            self.tactics(now, here, at, &tactics, acts);
            return;
        }
        // Alone, at the player; with others, at its own place around it; too near, away from it.
        let backs = match self.plan().and_then(|plan| plan.throws) {
            Some(chance) => self.throw_pick(now, away, chance),
            None => away < self.near,
        };
        if backs && self.walks {
            let range = self.flee_range();
            self.back_off(now, here, at, (self.back.unwrap_or(1.0), range), acts);
            return;
        }
        self.end_flee();
        let aim = match self.place {
            Some([dx, dz]) => [at[0] + dx, self.home[1], at[2] + dz],
            None => [at[0], self.home[1], at[2]],
        };
        // Its target overhead, within its hold on the ground plane but past its reach in space, it
        // holds and faces rather than head for its place (INFERRED).
        let overhead = !self.titan() && distance(here, at) <= self.ai.close_in && away > self.reach;
        let there = match self.place {
            _ if overhead => true,
            Some(_) => self.arrived_within(here, aim, self.ai.place_reached),
            None if self.drawing.as_ref().is_some_and(|drawing| drawing.stands) => {
                away <= self.reach
            }
            None => away <= self.ai.close_in,
        };
        // A played state's pace of 0 stands it too, facing its target where it may turn.
        // The exe's move step runs at every update, during uses too
        // (`FUN_140613750`), and turns it by its chase (`FUN_1406130a0`, to the path) or its hold
        // (`FUN_140612a30`, to the target; FACT, SW reads); `movespeed_0` as standing is ours, and
        // so is a mob that never walks standing.
        if there || self.pace <= 0.0 || !self.walks {
            self.face(now, here, at, acts);
            return;
        }
        // It walks its path, a back-off aside.
        let next = self.route.as_ref().map(|route| route.next);
        let aim = match self.route_aim(here) {
            Some(None) => return self.face(now, here, at, acts),
            Some(Some(cell)) => cell,
            None => aim,
        };
        let passed = next != self.route.as_ref().map(|route| route.next);
        let heading = yaw_to(here, aim);
        let off = angle_between(heading, self.yaw);
        let due = now.saturating_duration_since(self.steered) >= self.ai.steer_period;
        // A mob a block holds heads anew only when its target moved aside, not into the block
        // again every tick. A rooted one does not head anew at all: it keeps the course it means
        // for when it may move again.
        let held = self.held.is_some();
        if !self.rooted()
            && self.turns()
            && ((!self.on_course() && !held)
                || ((due || held || passed) && off > self.ai.steer_angle))
        {
            self.head_for(now, here, aim, self.ai.chase_speed(), acts);
        }
    }

    /// A thrower's pick at `now` of its target `away` (FACT `FUN_140612be0`, `FUN_14061b220`,
    /// `FUN_14061b180`): every [`TACTIC_PERIOD`], and at once when a back-off ends, it backs off
    /// from one nearer than its near with `chance`, for [`BACK_OFF`] at most while the target stays
    /// that near. Whether it backs off.
    fn throw_pick(&mut self, now: Instant, away: f32, chance: f32) -> bool {
        let near = away < self.near;
        if self.tactic == Tactic::BackAway && !near {
            self.tactic_until = now;
        }
        if now >= self.tactic_until {
            let backs = near && self.unit() < chance;
            self.tactic = if backs {
                Tactic::BackAway
            } else {
                Tactic::Stand
            };
            self.tactic_until = now + if backs { BACK_OFF } else { TACTIC_PERIOD };
        }
        self.tactic == Tactic::BackAway
    }

    /// A chase tick from `here` of a mob that backs off from its target at `at`: it walks its
    /// back-off's legs ([`Brain::flee_leg`]) at `share` of its chase speed (FACT `FUN_140613240`:
    /// speed mode 4, MovementSpeed × −f13), facing its way where it may turn, and stands facing
    /// its target between them (`FUN_140705220`). Standing, it turns to its way first and sets
    /// off at the next tick, and its stop turns it back to its target (OBSERVED 103-463 capture:
    /// the Dreadnought's 9 of 9 steps; INFERRED for a thrower's). It steers anew as a chase does.
    fn back_off(
        &mut self,
        now: Instant,
        here: [f32; 3],
        at: [f32; 3],
        (share, range): (f32, f32),
        acts: &mut Vec<Act>,
    ) {
        if self.rooted() {
            return;
        }
        self.flee_held(now, here, acts);
        let Some(spot) = self.flee_leg(now, here, at, range) else {
            self.face(now, here, at, acts);
            return;
        };
        let (dx, dz) = (spot[0] - here[0], spot[2] - here[2]);
        let length = dx.hypot(dz);
        if length < f32::EPSILON {
            return;
        }
        let way = dx.atan2(dz);
        let held = self.held.is_some();
        let sets_off = !self.on_course() && !held;
        if sets_off && self.turns() && angle_between(way, self.yaw) > self.ai.steer_angle {
            self.yaw = way;
            acts.push(Act::Turn { yaw: way });
            return;
        }
        let [x, _, z] = self.own();
        let off = angle_between(way, x.atan2(z));
        let due = now.saturating_duration_since(self.steered) >= self.ai.steer_period;
        if sets_off || ((due || held) && off > self.ai.steer_angle) {
            if self.turns() {
                self.yaw = way;
            }
            let speed = self.ai.chase_speed() * share;
            let velocity = [dx / length * speed, 0.0, dz / length * speed];
            self.set_motion(now, here, velocity, acts);
        }
    }

    /// The spot its back-off heads for from `here`, its target at `at` (FACT `FUN_140613a40`,
    /// `FUN_140612780`): its leg's until it passes it (`FUN_140705260`) or stands at it
    /// ([`stands_at`], ours); then none until its next pick, [`FLEE_PICK`] after its last, which it asks of the terrain ([`Brain::flee_due`]):
    /// whole blocks `√(range² − d²)` away, `d` its target's distance, on the half turn away from
    /// its target. In the air, straight away from its target.
    fn flee_leg(
        &mut self,
        now: Instant,
        here: [f32; 3],
        at: [f32; 3],
        range: f32,
    ) -> Option<[f32; 3]> {
        // In the air it backs straight away, as a chase runs straight at its target there: a
        // walk sets off from the ground (ours).
        if !self.grounded {
            self.end_flee();
            return Some([2.0 * here[0] - at[0], here[1], 2.0 * here[2] - at[2]]);
        }
        if let Some(leg) = &mut self.flee {
            let gone = |to: [f32; 3]| distance_3d(to, leg.from);
            let passed = |spot: [f32; 3]| stands_at(here, spot) || gone(spot) < gone(here);
            if leg.spot.is_some_and(passed) {
                leg.spot = None;
            }
            if leg.spot.is_some() {
                return leg.spot;
            }
        }
        if self.flee_ask.is_none() && self.flee.is_none_or(|leg| now >= leg.next) {
            let radius = (range * range - distance_3d(here, at).powi(2))
                .sqrt()
                .floor();
            let first = (self.unit() * FLEE_TRIES as f32) as usize % FLEE_TRIES;
            self.flee_ask = Some(FleeAsk {
                from: here,
                away: yaw_to(at, here),
                radius,
                first,
            });
        }
        None
    }

    /// A block stops it on its back-off's leg at `here`, its course or an axis of it: the leg
    /// ends, and it stands until its next (ours: a straight cell walk clears the way for a body a
    /// block wide).
    fn flee_held(&mut self, now: Instant, here: [f32; 3], acts: &mut Vec<Act>) {
        if self.held.is_some() || (self.walled && self.flee.is_some_and(|leg| leg.spot.is_some())) {
            self.flee.iter_mut().for_each(|leg| leg.spot = None);
            self.set_motion(now, here, [0.0; 3], acts);
        }
    }

    /// Its back-off ends: its next begins with a pick (FACT `FUN_140613a40`).
    fn end_flee(&mut self) {
        (self.flee, self.flee_ask) = (None, None);
    }

    /// How far a back-off's legs reach, as its attack state's +0x180 (FACT `FUN_140612780`): a
    /// thrower's hold, any other's reach.
    fn flee_range(&self) -> f32 {
        let thrower = self.plan().filter(|plan| plan.throws.is_some());
        thrower.map_or(self.reach, |plan| plan.hold)
    }

    /// One tick of a shooting mob's chase of `target` at `at`: its bullet when the
    /// wind-up is over, a shot when one is due within range, and its way: after a target out of
    /// range, away from one too near, round one between.
    #[allow(clippy::too_many_arguments)] // the chase's tick state: the clock, the two places, the target
    fn shoot(
        &mut self,
        now: Instant,
        here: [f32; 3],
        at: [f32; 3],
        target: EntityId,
        ranged: &Ranged,
        players: &[(EntityId, [f32; 3])],
        acts: &mut Vec<Act>,
    ) {
        if let Some((leaves, on)) = self.swing
            && now >= leaves
        {
            self.swing = None;
            if let Some((_, aim)) = players.iter().find(|(entity, _)| *entity == on) {
                // Its way, which the Sim aims anew at its target's middle, led (`Sim::shot_aim`);
                // this one where that finds none.
                let from = [here[0], here[1] + self.ai.muzzle_height, here[2]];
                let to = [aim[0], aim[1] + self.ai.aim_height, aim[2]];
                let way = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
                let length = (way[0] * way[0] + way[1] * way[1] + way[2] * way[2]).sqrt();
                if length > f32::EPSILON {
                    let velocity = way.map(|axis| axis / length * ranged.speed);
                    acts.push(Act::Shoot { from, velocity });
                }
            }
        }
        if self.cast_until.is_some_and(|until| now >= until) {
            self.cast_until = None;
            acts.push(Act::Cast {
                slow: None,
                walking: !self.running,
            });
        }
        let away = distance_3d(here, at);
        let due = away <= ranged.range && now >= self.next_swing;
        let sighted = self.sighted.filter(|&(asked, _)| asked == now);
        if due && sighted == Some((now, false)) {
            // Its gate refused: it tries again later, its give-up running on (FACT
            // `FUN_1406126c0`); unasked, at the next tick.
            self.next_swing = now + self.shot_retry;
        } else if due && sighted.is_some() {
            self.next_swing = now + ranged.period;
            self.engaged = now;
            self.swing = Some((now + ranged.wind_up, target));
            acts.push(Act::Swing { target, slot: 0 });
            // Each shot slows it for a while, moving or not (OBSERVED).
            if self.cast_until.is_none() {
                acts.push(Act::Cast {
                    slow: Some(ranged.cast_slow),
                    walking: !self.running,
                });
            }
            self.cast_until = Some(now + ranged.cast);
        }
        self.tactics(now, here, at, &ranged.tactics(), acts);
    }

    /// A shooting mob's way to its target at `at`, as `ranged` moves: after one out
    /// of range, away from one too near, round one between.
    fn tactics(
        &mut self,
        now: Instant,
        here: [f32; 3],
        at: [f32; 3],
        ranged: &Tactics,
        acts: &mut Vec<Act>,
    ) {
        let away = distance_3d(here, at);
        if now >= self.tactic_until {
            self.pick_tactic(now, away, ranged);
        }
        // It shoots on its way, as the official one did: a stop and a start at each shot would
        // change its locomotion state twice in the shot.
        let towards = yaw_to(here, at);
        self.look = Some(towards);
        // Its course holds until the client's state is ready to show its first change.
        if now < self.fight_from + self.ai.engage {
            return;
        }
        // Its way and its pace; it faces its way.
        let walk = self.ai.chase_speed() * ranged.walk_slow;
        let backs = self.tactic == Tactic::BackAway && away < ranged.keep_away;
        if !backs {
            self.end_flee();
        }
        let way = if self.tactic == Tactic::BackAway {
            if backs {
                // It backs away for as long as the target stays near (FACT), facing its way: its
                // back-off leg's spot ([`Brain::flee_leg`]; FACT `FUN_140612780`,
                // `FUN_140705120`), which the client shows walking backwards, its model turned to
                // the target by locomotion 6 (FACT `FUN_140778750`), its walking slow negated
                // ([`Brain::walking_slow`]); it stands between legs.
                self.tactic_until = now + TACTIC_PERIOD;
                self.flee_held(now, here, acts);
                let spot = self.flee_leg(now, here, at, ranged.range);
                spot.map(|spot| (yaw_to(here, spot), walk))
            } else {
                // Far enough: it picks again at the next tick (FACT).
                self.tactic_until = now;
                None
            }
        } else if away > ranged.range {
            // Out of range it chases, along its path ([`Brain::route_aim`]).
            match self.route_aim(here) {
                Some(None) => None,
                Some(Some(cell)) => Some((yaw_to(here, cell), self.ai.chase_speed())),
                None => Some((towards, self.ai.chase_speed())),
            }
        } else {
            match self.tactic {
                // Along the chord of its circle.
                Tactic::Circle(side) => Some((
                    towards + side * (std::f32::consts::FRAC_PI_2 - self.ai.steer_angle / 2.0),
                    walk,
                )),
                Tactic::Stand | Tactic::BackAway => None,
            }
        };
        let Some((heading, pace)) = way else {
            self.face(now, here, at, acts);
            return;
        };
        // A shot's slow on top of its pace.
        let casting = self.cast_until.is_some();
        let speed = if casting {
            pace * ranged.cast_slow
        } else {
            pace
        };
        let velocity = [heading.sin() * speed, 0.0, heading.cos() * speed];
        let [x, _, z] = self.own();
        let off = angle_between(heading, x.atan2(z));
        let due = now.saturating_duration_since(self.steered) >= self.ai.steer_period;
        let held = self.held.is_some();
        let running = pace > walk;
        let backs = !running && self.tactic == Tactic::BackAway;
        // A rooted one keeps its course and pace for when it may move again, and one whose turn
        // is held its course, as in a chase.
        if !self.rooted()
            && self.turns()
            && ((!self.on_course() && !held)
                || ((due || held) && off > self.ai.steer_angle)
                || (running, backs) != (self.running, self.backs)
                || (speed - self.told_speed).abs() > 1e-3)
        {
            if (running, backs) != (self.running, self.backs) {
                (self.running, self.backs) = (running, backs);
                acts.push(Act::Pace {
                    slow: self.walking_slow(ranged.walk_slow),
                    casting,
                });
            }
            // It faces its way: the client moves it along its facing.
            self.yaw = heading;
            self.set_motion(now, here, velocity, acts);
        }
    }

    /// The walking slow a shooter of `slow` is told while it walks, `None` while it runs: negated
    /// while it backs away, its speed mode 4 (FACT `FUN_14077af10`: MovementSpeed × −0x56 f13;
    /// OBSERVED aw, 6 of 6 back-offs told ×−0.4 with locomotion 6, facing their way).
    fn walking_slow(&self, slow: f32) -> Option<f32> {
        (!self.running).then_some(if self.backs { -slow } else { slow })
    }

    /// A shooting mob's pick of its tactic (FACT, `FUN_14061e570`), which holds
    /// [`TACTIC_PERIOD`].
    fn pick_tactic(&mut self, now: Instant, away: f32, ranged: &Tactics) {
        self.tactic_until = now + TACTIC_PERIOD;
        if away < ranged.keep_away && self.unit() < ranged.back_away {
            self.tactic = Tactic::BackAway;
            return;
        }
        if self.unit() * (1.0 + self.circle_weight) < 1.0 {
            self.tactic = Tactic::Stand;
            self.circle_weight = 1.0;
        } else {
            let side = if self.unit() < 0.5 { 1.0 } else { -1.0 };
            self.tactic = Tactic::Circle(side);
            self.circle_weight *= CIRCLE_DECAY;
        }
    }

    /// Stands at `here` facing `at` (where it may turn): stops if it moves, turns if it faces away.
    fn face(&mut self, now: Instant, here: [f32; 3], at: [f32; 3], acts: &mut Vec<Act>) {
        let towards = yaw_to(here, at);
        let yaw = if self.turns() { towards } else { self.yaw };
        if self.on_course() {
            self.yaw = yaw;
            self.set_motion(now, here, [0.0; 3], acts);
        } else if angle_between(yaw, self.yaw) > self.ai.steer_angle {
            self.yaw = yaw;
            acts.push(Act::Turn { yaw });
        }
    }

    /// Sets off from `here` towards `to` at `speed`, on the ground plane.
    fn head_for(
        &mut self,
        now: Instant,
        here: [f32; 3],
        to: [f32; 3],
        speed: f32,
        acts: &mut Vec<Act>,
    ) {
        let (dx, dz) = (to[0] - here[0], to[2] - here[2]);
        let length = dx.hypot(dz);
        if length < f32::EPSILON {
            return;
        }
        self.yaw = dx.atan2(dz);
        let velocity = [dx / length * speed, 0.0, dz / length * speed];
        self.set_motion(now, here, velocity, acts);
    }

    /// Sets off from `at` at `velocity` on the ground plane (a zero velocity: it stops there),
    /// times its effects' factor on its speed ([`sheet`]); a falling mob keeps
    /// its fall.
    fn set_motion(&mut self, now: Instant, at: [f32; 3], velocity: [f32; 3], acts: &mut Vec<Act>) {
        let velocity = if self.grounded {
            velocity
        } else {
            [velocity[0], self.velocity[1], velocity[2]]
        };
        let was_moving = self.moving();
        // The pace it means, which its decisions compare against, before its effects' factor.
        self.told_speed = velocity[0].hypot(velocity[2]);
        self.meant = velocity;
        self.pull_blocked = [0.0; 2];
        let (factor, push, pull) = (self.factor(), self.push(), self.pulling());
        let velocity = [
            velocity[0] * factor + push[0] + pull[0],
            velocity[1],
            velocity[2] * factor + push[1] + pull[1],
        ];
        (self.velocity_factor, self.pushed, self.walled) = (factor, push, false);
        // A steer of a moving mob leaves its transform to the timer where tuning.yaml's
        // `ai.transform_on_steer` is off (`crate::instance`'s `steered`); a start restarts the
        // timer, a stop tells where it stands.
        let steers = was_moving && velocity[0].hypot(velocity[2]) > 0.0;
        if self.ai.transform_on_steer || !steers {
            self.told_position = now;
        }
        self.pulled = pull;
        self.origin = at;
        self.velocity = velocity;
        self.held = None;
        self.since = now;
        self.steered = now;
        if let Some(route) = &mut self.route {
            route.steered_at = at;
        }
        acts.push(Act::Move {
            position: at,
            yaw: self.yaw,
            look: self.look.unwrap_or(self.yaw),
            velocity,
        });
    }

    /// Whether the mob reaches `to` before the next tick, or already passed it (a late tick must
    /// not let it walk on).
    fn arrived(&self, here: [f32; 3], to: [f32; 3]) -> bool {
        self.arrived_within(here, to, 0.05)
    }

    /// [`Brain::arrived`], or within `near` of `to`.
    fn arrived_within(&self, here: [f32; 3], to: [f32; 3], near: f32) -> bool {
        let own = self.own();
        let step = own[0].hypot(own[2]) * TICK.as_secs_f32();
        let ahead = own[0] * (to[0] - here[0]) + own[2] * (to[2] - here[2]);
        distance(here, to) <= step.max(near) || (own != [0.0; 3] && ahead <= 0.0)
    }

    /// A number in `[0, 1)`.
    fn unit(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }
}

// Stuns and roots

impl Brain {
    /// A stun holds it from `now`: its mind stands from its next think, and its
    /// timers stand from `now`; a stun on a mind that already stands keeps the time it began to.
    pub(crate) fn stun(&mut self, now: Instant) {
        self.stunned = true;
        if self.stunned_since.is_none() {
            self.stunned_since = Some(now);
        }
    }

    /// No stun holds it any more: its next think takes its mind up where it stood.
    pub(crate) fn release_stun(&mut self) {
        self.stunned = false;
    }

    pub(crate) fn stunned(&self) -> bool {
        self.stunned
    }

    /// Whether a hit's knockback moves it: not while a stun holds it, on a drive or in a leap,
    /// which lock it as they lock its crowd's push ([`Brain::push`]; ours for the knockback, as
    /// the wiki's stasis that keeps a mob from being knocked back).
    pub(crate) fn knockable(&self) -> bool {
        !self.stunned && self.drive.is_none() && !self.leaping
    }

    /// The factor on the course it means: its effects' ([`Brain::set_speed_factor`]) times its
    /// played state's pace, 0 while a stun holds it (FACT: the stun blocks its locomotion,
    /// whatever its mods); 1 on a drive ([`Brain::drive`]).
    fn factor(&self) -> f32 {
        if self.drive.is_some() {
            return 1.0;
        }
        self.pace * if self.stunned { 0.0 } else { self.speed_factor }
    }

    /// Its played state's root motion moves it at `velocity` from `now` on, whatever its mods
    /// (ours: the roll follows its state, not its MovementSpeed × 0), or no longer
    /// (`None`), where it then stands. Its client plays the root motion itself, so its move is not
    /// told (`played`): where it stands when the drive ends, [`Act::Placed`].
    pub(crate) fn drive(&mut self, now: Instant, velocity: Option<[f32; 3]>) -> Option<Act> {
        if self.drive == velocity || self.dead() {
            return None;
        }
        self.drive = velocity;
        let here = self.position(now);
        self.set_motion(now, here, velocity.unwrap_or_default(), &mut Vec::new());
        velocity.is_none().then_some(Act::Placed { position: here })
    }

    /// Where it is at `now` between its moves, as its players are told it: with its velocity and
    /// yaw, but on a drive its place alone (`played`).
    fn told_place(&self, position: [f32; 3]) -> Act {
        if self.drive.is_some() {
            Act::Placed { position }
        } else {
            Act::Position {
                position,
                velocity: self.velocity,
                yaw: self.yaw,
            }
        }
    }

    /// Its chase speed in blocks a second ([`Ai::chase_speed`]), which its walk plays by
    /// (`played`).
    pub(crate) fn chase_speed(&self) -> f32 {
        self.ai.chase_speed()
    }

    /// Whether its played state's root motion moves it ([`Brain::drive`]).
    pub(crate) fn driven(&self) -> bool {
        self.drive.is_some()
    }

    /// Its gravity, which its fall and its leap take.
    pub(crate) fn gravity(&self) -> f32 {
        self.gravity
    }

    /// It leaps from where it is at `now` at `velocity`, facing `yaw` whatever holds its turn (FACT
    /// `FUN_14075a930`: a direct set): it flies under its gravity as a thrown mob, its course gone,
    /// until its use ends ([`Brain::end_leap`]); the move as players are told it.
    pub(crate) fn leap(&mut self, now: Instant, velocity: [f32; 3], yaw: f32) -> Act {
        let position = self.position(now);
        self.throw(position, velocity);
        (self.since, self.told_position, self.yaw) = (now, now, yaw);
        (self.meant, self.pushed, self.leaping) = ([0.0; 3], [0.0; 2], true);
        Act::Move {
            position,
            yaw,
            look: yaw,
            velocity,
        }
    }

    /// It is put at `to` at `now`, still, to fall from there if it stands on nothing (a boss
    /// mod's teleport, `super::affixes`); the move as players are told it.
    pub(crate) fn teleport(&mut self, now: Instant, to: [f32; 3]) -> Act {
        self.throw(to, [0.0; 3]);
        (self.since, self.told_position) = (now, now);
        (self.meant, self.pushed) = ([0.0; 3], [0.0; 2]);
        self.route = None;
        Act::Move {
            position: to,
            yaw: self.yaw,
            look: self.look(),
            velocity: [0.0; 3],
        }
    }

    /// It is launched from where it is at `now` at `velocity` (an air vent, `crate::traps`): it
    /// flies under its gravity until it lands, its course gone; the move as players are told it.
    pub(crate) fn launch(&mut self, now: Instant, velocity: [f32; 3]) -> Act {
        let position = self.position(now);
        self.throw(position, velocity);
        (self.since, self.told_position) = (now, now);
        (self.meant, self.pushed) = ([0.0; 3], [0.0; 2]);
        Act::Move {
            position,
            yaw: self.yaw,
            look: self.look(),
            velocity,
        }
    }

    /// Whether it stands at `now`, or falls and its box meets a block within the next `secs` of
    /// its flight (FACT `FUN_14075d820`, `FUN_14075e030`: a sweep along its velocity; ours, an axis
    /// at a time, blocks alone).
    pub(crate) fn lands_within(&self, now: Instant, secs: f32, terrain: &impl Terrain) -> bool {
        let at = body_box(self.position(now), self.bounds);
        let meets = |axis: usize| sweep(at, axis, self.velocity[axis] * secs, terrain).1;
        self.grounded || (self.velocity[1] <= 0.0 && (0..3).any(meets))
    }

    /// Its leap's use ends at `now`: its mind goes on (FACT `FUN_14075c4a0`).
    pub(crate) fn end_leap(&mut self, now: Instant) {
        self.leaping = false;
        if let Some(drawing) = &mut self.drawing {
            drawing.ends = drawing.ends.min(now);
        }
    }

    /// Whether the factor on its course is 0, a root: it stands without heading anew.
    fn rooted(&self) -> bool {
        self.factor() <= 0.0
    }

    /// Whether it moves, or means to and a factor of 0 holds it.
    fn on_course(&self) -> bool {
        self.own() != [0.0; 3] || self.meant[0] != 0.0 || self.meant[2] != 0.0
    }

    /// Its velocity less its crowd's push and its pulls' pull in it ([`Brain::push`],
    /// [`Brain::pulling`]).
    fn own(&self) -> [f32; 3] {
        let [x, y, z] = self.velocity;
        let (push, pull) = (self.pushed, self.pulled);
        [x - push[0] - pull[0], y, z - push[1] - pull[1]]
    }

    /// The time its mind reads at `now`: while it stands, the time it began to.
    fn mind_clock(&self, now: Instant) -> Instant {
        self.stunned_since.map_or(now, |since| since.min(now))
    }

    /// The factor on its course changed since it set off: the course it means at the new speed, a
    /// factor of 0 standing still and the course kept.
    fn follow_factor(&mut self, now: Instant, acts: &mut Vec<Act>) {
        if (self.meant[0] != 0.0 || self.meant[2] != 0.0)
            && (self.velocity_factor - self.factor()).abs() > f32::EPSILON
        {
            let meant = [self.meant[0], self.velocity[1], self.meant[2]];
            let here = self.position(now);
            self.set_motion(now, here, meant, acts);
        }
    }

    /// Whether crowding pushes it now, and counts it in a neighbour's crowd ([`Brain::crowd`]):
    /// alive with its 0x56 f16 (FACT `FUN_14077b610` counts a neighbour by its own f16).
    pub(crate) fn crowds(&self) -> bool {
        self.crowds && !self.dead()
    }

    /// Its crowd at `now`, the live crowding mobs but itself at `others`: the push it gives a mob
    /// crowding pushes ([`crowding`]), which its think takes up; none while a stun holds it (FACT:
    /// the stun's lock bit returns `FUN_14077b610` at once).
    pub(crate) fn crowd(&mut self, now: Instant, others: impl IntoIterator<Item = [f32; 3]>) {
        if self.crowds() {
            self.crowd = if self.stunned {
                [0.0; 2]
            } else {
                crowding(self.position(now), others)
            };
        }
    }

    /// The push its velocity takes: its crowd's, a rooted or standing mob's too, but none while a
    /// stun holds it (FACT: the stun sets the lock bit, `FUN_14079dda0`, by which
    /// `FUN_14077b610` skips it), on a drive or a leap (FACT: a 0x78 leap sets that bit too,
    /// `FUN_14075a930`), in the air (ours: its fall and its throw stand as they are) or for a
    /// Titan that stands ([`Brain::standing_titan`]).
    fn push(&self) -> [f32; 2] {
        let free = self.grounded && self.drive.is_none() && !self.leaping && !self.stunned;
        if free && !self.standing_titan() {
            self.crowd
        } else {
            [0.0; 2]
        }
    }

    /// Whether it is a Titan whose course stands, or is held at 0: no
    /// crowd pushes it (OBSERVED 103-463 capture: the Pinata God got no `SetVelocity`
    /// in 6 of 6 stands with its minions 0.1 to 2.6 blocks off). One that walks is pushed
    /// (INFERRED from the Daughter's walk).
    fn standing_titan(&self) -> bool {
        let still = (self.meant[0] == 0.0 && self.meant[2] == 0.0) || self.rooted();
        still && self.plan().is_some_and(BossPlan::titan)
    }

    /// Its velocity takes its crowd's push anew when that went, or changed by more than its AI's
    /// `crowd_step` and no block stopped it since it set off (ours: the exe pushes every update),
    /// told as [`Act::Push`] while it moves on, else as the stop it is.
    fn follow_crowd(&mut self, now: Instant, acts: &mut Vec<Act>) {
        let push = self.push();
        let change = (push[0] - self.pushed[0]).hypot(push[1] - self.pushed[1]);
        let went = push == [0.0; 2] && self.pushed != [0.0; 2];
        if !went && (self.walled || change <= self.ai.crowd_step) {
            return;
        }
        self.pushed = push;
        self.tell_terms(now, acts);
    }

    /// Its pulls at this tick ([`crate::effects`]'s `pull`), `[x, z]`, which its think takes up.
    pub(crate) fn pull(&mut self, pull: [f32; 2]) {
        if !self.dead() {
            self.pull = pull;
        }
    }

    /// The pull its velocity takes: its pulls', stunned, rooted, a Titan that stands and blocked
    /// too (INFERRED: the exe adds it to its motion input, which the stun's lock bit does not
    /// stop), but none on a drive or a leap, whose root motion or throw moves it, nor in the air
    /// (ours: it pulls along the ground alone); none into a block that stopped it on its axis, and
    /// none of [`PULL_STEP`] or less (ours: a pull told stale by that much carries it no further).
    fn pulling(&self) -> [f32; 2] {
        if !self.grounded || self.drive.is_some() || self.leaping {
            return [0.0; 2];
        }
        let blocked = |k: usize| self.pull[k] * self.pull_blocked[k] > 0.0;
        let pull = std::array::from_fn(|k| if blocked(k) { 0.0 } else { self.pull[k] });
        if pull[0].hypot(pull[1]) > PULL_STEP {
            pull
        } else {
            [0.0; 2]
        }
    }

    /// Its velocity takes its pulls' pull anew when that starts, stops or changed by more than
    /// [`PULL_STEP`] (ours: the crowd's gate would lose the ramp), told as [`Brain::follow_crowd`]
    /// tells it, with where it is at a stop that leaves it standing. An axis's block holds while
    /// its pull heads into it.
    fn follow_pull(&mut self, now: Instant, acts: &mut Vec<Act>) {
        for k in 0..2 {
            if self.pull[k] * self.pull_blocked[k] <= 0.0 {
                self.pull_blocked[k] = 0.0;
            }
        }
        let pull = self.pulling();
        let change = (pull[0] - self.pulled[0]).hypot(pull[1] - self.pulled[1]);
        let stops = pull == [0.0; 2] && self.pulled != [0.0; 2];
        let starts = pull != [0.0; 2] && self.pulled == [0.0; 2];
        if !(stops || starts || change > PULL_STEP) {
            return;
        }
        self.pulled = pull;
        self.tell_terms(now, acts);
        if stops && !self.moving() {
            self.told_position = now;
            acts.push(self.told_place(self.position(now)));
        }
    }

    /// Its velocity from `now`, the course it means at its factor with the push and the pull in it,
    /// told as [`Act::Push`] while it moves on, else as the stop it is.
    fn tell_terms(&mut self, now: Instant, acts: &mut Vec<Act>) {
        (self.origin, self.since) = (self.position(now), now);
        let [push, pull] = [self.pushed, self.pulled];
        self.velocity[0] = self.meant[0] * self.velocity_factor + push[0] + pull[0];
        self.velocity[2] = self.meant[2] * self.velocity_factor + push[1] + pull[1];
        let velocity = self.velocity;
        acts.push(if self.moving() {
            Act::Push { velocity }
        } else {
            Act::Velocity { velocity }
        });
    }

    /// Its mind goes on after it stood for `paused`: its swing's, shot's, tactic's, give-up's,
    /// wander's and engagement's times move on by it, so they stand where they stood.
    fn resume(&mut self, paused: Duration) {
        let later = |at: &mut Instant| *at = at.checked_add(paused).unwrap_or(*at);
        later(&mut self.next_swing);
        later(&mut self.next_think);
        later(&mut self.engaged);
        later(&mut self.fight_from);
        later(&mut self.tactic_until);
        if let Some((lands, _)) = &mut self.swing {
            later(lands);
        }
        if let Some((lands, ..)) = &mut self.boss_swing {
            later(lands);
        }
        if let Some(drawing) = &mut self.drawing {
            later(&mut drawing.ends);
        }
        if let Some(until) = &mut self.cast_until {
            later(until);
        }
    }
}

/// A mob's own component, the brain store's (`entities.rs`): how it was born, its AI, its
/// swing, its sheet, and when it goes away once dead. Its stats and tags are the shared stores'.
#[derive(Debug, Clone)]
pub(crate) struct Mind {
    /// Its birth, which [`crate::Instance::mobs`] lends.
    pub(crate) view: MobView,
    /// Its AI with its tuning, a boss's moves and whether it died.
    pub(crate) ai: Brain,
    /// What its swing deals ([`MobSeed::swing`]).
    pub(crate) swing: DamageInfo,
    /// Its modifier sheet ([`sheet`]).
    pub(crate) sheet: sheet::MobSheet,
    /// When it goes away: dead, tuning.yaml's `combat.remove_after_death_ms` after its killing
    /// blow; alive, a zone spawn's mob at its spawner's f8 or its 0x142, the sooner.
    pub(crate) remove_at: Option<Instant>,
    /// Until when a zone spawn's mob takes no hit (its spawner's f11).
    pub(crate) unhurt_until: Option<Instant>,
    /// What a hit takes of it ([`MobSeed::clamp`]).
    pub(crate) clamp: Option<HitClamp>,
    /// Since when it last regenerated in its heal at home ([`Brain::healing`]); `None` while it
    /// does not heal.
    pub(crate) healed_at: Option<Instant>,
    /// Whether a Titan's zone spawn bore it: it counts against tuning.yaml's
    /// `world.titan_summons`, not its `max_mobs`.
    pub(crate) summoned: bool,
    /// Whether a mob's chain's ranked impact bore it: its 0x140's
    /// [`libretrv_content::tables::RANKED_INLINE_CLASS`] runs at its birth.
    pub(crate) ranked: bool,
    /// Its prefab is `WorldHealth` ([`Prefab::world_health`]): the world health bar lists it.
    pub(crate) world_health: bool,
    /// Its slots' abilities and its use under way on the engine ([`BossMove::engine`]).
    pub(crate) uses: Uses,
    /// What it plays (`played`).
    pub(crate) played: played::Played,
    /// The effect paths whose apply cooldown runs on it, until when ([`crate::effects`]).
    pub(crate) cooling: BTreeMap<String, Instant>,
    /// Who threw it, a piñata ([`crate::lootbox`]).
    pub(crate) pinata: Option<crate::lootbox::Pinata>,
    /// The class of the run's kit whose boss it is, a lair's, a dungeon's or a Shadow Tower
    /// room's, which its death names ([`crate::instance::MobDeath::boss`]).
    pub(crate) boss_of: Option<crate::dungeons::KitClass>,
    /// The slots it has used ([`Mind::first_use`]).
    used: BTreeSet<u8>,
    /// A kill-quest boss's adds, born a moment after its first ability's use
    /// ([`crate::kill_quests::ADDS_AFTER`]), and when they are due once it used one.
    pub(crate) adds: Option<(Vec<MobSeed>, Option<Instant>)>,
    /// Its boss modifications, what they put on it and when ([`affixes`]).
    pub(crate) affix: Option<Box<affixes::Affixed>>,
}

impl Mind {
    /// The mind of a mob of `seed` born at `born` as `view` says.
    pub(crate) fn new(view: MobView, seed: &MobSeed, born: Instant) -> Self {
        let slots = std::iter::once(view.ability).chain(view.slots.iter().map(|&(_, id)| id));
        let abilities = seed.prefab.as_ref().map(|prefab| prefab.brain_abilities());
        let mut items: Vec<(EntityId, String)> = slots
            .zip(abilities.unwrap_or_default())
            .map(|(id, path)| (id, path.to_owned()))
            .collect();
        // Its boss modification's, past its prefab's, each at its own slot.
        for (slot, path) in &view.added {
            let id = view.slots.iter().find(|(held, _)| held == slot);
            if let Some(&(_, id)) = id.filter(|_| usize::from(*slot) == items.len()) {
                items.push((id, path.clone()));
            }
        }
        Self {
            uses: Uses::released(&items),
            played: played::Played::default(),
            ai: Brain::new(view.entity, view.position, view.yaw, seed, born),
            swing: seed.swing,
            sheet: if seed.stance.walks() {
                sheet::MobSheet::new(&seed.ai)
            } else {
                sheet::MobSheet::standing(&seed.ai)
            },
            remove_at: None,
            unhurt_until: None,
            clamp: seed.clamp,
            cooling: BTreeMap::new(),
            pinata: None,
            boss_of: None,
            healed_at: None,
            summoned: false,
            ranked: seed.ranked,
            world_health: seed
                .prefab
                .as_ref()
                .is_some_and(|prefab| prefab.world_health),
            used: BTreeSet::new(),
            adds: None,
            affix: None,
            view,
        }
    }

    /// Whether it used an ability yet, its engage ([`Mind::first_use`]).
    pub(crate) fn engaged(&self) -> bool {
        !self.used.is_empty()
    }

    /// The share of its `HealingState`'s regeneration its effects leave it: its HealthRegen (stat
    /// 4) over the heal's own with their mods on, an 0x102's x0 holding its heal at home
    /// (FACT the client's `FUN_1408c2810` runs stat 4 as it is; 0x102 entries of op 4 and amount
    /// 0, the lava's `dot_lava` and the world bosses' `*_disable_regen`); 1 where none touches it.
    pub(crate) fn heal_factor(&self) -> f64 {
        // Within the client's bound on a stat (ours: a share alone is asked).
        let heal = (crate::mobs::HEAL_REGEN * self.view.max_health).min(1e6) as f32;
        let factor = self.sheet.value(crate::stats::HEALTH_REGEN, heal) / heal;
        if factor.is_finite() {
            f64::from(factor.max(0.0))
        } else {
            1.0
        }
    }

    /// What its use of `slot` touches of the slot's item, the first use alone ([`SlotTouch`]);
    /// `None` for a slot it used before, or whose ability has no [`TOUCHED_GROUPS`] component.
    pub(crate) fn first_use(&mut self, slot: u8, prefabs: &Prefabs) -> Option<SlotTouch> {
        if !self.used.insert(slot) {
            return None;
        }
        let (item, path) = self.uses.item(usize::from(slot))?;
        let ability = prefabs.get(path)?;
        let (component, group) =
            (TOUCHED_GROUPS.into_iter()).find(|&(wire, _)| ability.has(wire))?;
        Some(SlotTouch {
            item,
            component,
            group,
        })
    }
}

/// The components of a mob's ability whose first use touches the slot's item, each with its
/// `ModDataGroup` field, in its second section (FACT the fields, the component schema): 0x6C f19
/// and 0xBA f11 (OBSERVED, docs/research/s8-mob-attacks.md section 2.2: 8 of 8 first uses, 0 of 2
/// repeats), 0x184 f14 (OBSERVED 103-463 capture that the Pinata God's breath touched
/// its slot at its first use; INFERRED the field, by the touch's length). A 0x164's, a 0x72's and
/// a 0x10E's first use touch nothing here (OBSERVED none for the Prophet's and the Daughter's
/// 0x164s and her 0x72; her 0x10E's 2-byte touch UNKNOWN, as the s8 bee's `nova_stinger` showed
/// none).
pub const TOUCHED_GROUPS: [(u64, u64); 3] = [
    (MELEE_COMPONENT, 19),
    (SHOOTER_COMPONENT, 11),
    (CHANNEL_USE, 14),
];

/// What a mob's first use of a slot touches of the slot's item, told in that use's frame:
/// its `ModDataGroup`'s f2 set to the item's own id ([`TOUCHED_GROUPS`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotTouch {
    /// The slot's item, the ability's entity.
    pub item: EntityId,
    /// The component of the item whose group it touches.
    pub component: u64,
    /// That group's field in the component's second section.
    pub group: u64,
}

/// Whether a box of `bounds` standing on `feet` rests on a block.
fn on_ground(feet: [f32; 3], bounds: [f32; 3], terrain: &impl Terrain) -> bool {
    sweep(body_box(feet, bounds), 1, -0.01, terrain).1
}

/// Distance on the ground plane (x, z).
pub fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (b[0] - a[0]).hypot(b[2] - a[2])
}

/// Distance in space.
pub fn distance_3d(a: [f32; 3], b: [f32; 3]) -> f32 {
    distance(a, b).hypot(b[1] - a[1])
}

/// The yaw that faces `to` from `from` (0 faces +z, growing towards +x).
pub fn yaw_to(from: [f32; 3], to: [f32; 3]) -> f32 {
    (to[0] - from[0]).atan2(to[2] - from[2])
}

/// The angle between two yaws, in `[0, pi]`.
pub fn angle_between(a: f32, b: f32) -> f32 {
    let turn = (a - b).rem_euclid(std::f32::consts::TAU);
    turn.min(std::f32::consts::TAU - turn)
}

#[cfg(test)]
mod tests;
