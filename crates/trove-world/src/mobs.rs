//! What a spawned mob does between its birth and its removal: it idles and wanders about its home,
//! chases a player who comes near, swings at one in reach, gives up after a while and walks home,
//! and dies when its health runs out.
//!
//! The official server moves a mob; the client only shows what it is told and carries the mob along
//! its last velocity in between (OBSERVED). So each mob has a mind that decides, every [`TICK`],
//! what the players should be told. [`crate::Registry::tick`] runs them and turns what they decide
//! into events ([`crate::WorldEvent::MobMoved`] and the variants after it).
//!
//! The official mobs wander on a 1.335 s think, take the nearest player within about 13.5 blocks,
//! chase at 6.8 blocks/s, swing in reach, give up 5 s after the aggro and walk home, and troved's
//! do the same. Ours: a wanderer past `wander_tether` heads home; a chase steers only when off by
//! `steer_angle`; the give-up also counts from the last swing, or comes past `leash_radius`;
//! mobs after one player each take a place around it ([`surround_offset`]); and a swing lands
//! [`HIT_DELAY`] later if the target is still within `hit_reach` (data/tuning.yaml's `ai`, which
//! each mob's seed carries, [`MobSeed`]).
//!
//! A mob moves over the blocks by the client's motion rules ([`crate::motion`]), with its own box
//! and gravity ([`MobSeed`]), as the official server simulated its mobs (INFERRED): it climbs and
//! drops one-block steps, falls with a velocity told every tick, and stops on a blocked axis. One
//! held on its way home for `give_up` makes its home where it stands (ours). It is born on the
//! ground under its spot ([`settle`]).
//!
//! A `shooterBasic` mob, the firefly, attacks from afar ([`MobAttack::Ranged`]). Out of range it
//! runs at its target. In range it stands, circles or backs away by a tactic it picks every
//! [`TACTIC_PERIOD`], and shoots on its way every [`Ranged::period`]. The client moves a creature
//! along its facing (FACT), so a moving shooter faces its way and tells its pace, and it holds its
//! course for `engage` after the chase begins so the client turns its model to the target. Its
//! bullet is the instance's, checked a tick ahead, and its hit lands as a swing's.
//!
//! An effect's mods go into the mob's modifier sheet ([`sheet`]). Their MovementSpeed scales its
//! speed: a snare slows it, and a factor of 0 roots it where it stands, told once. A stun also
//! stops its mind: it neither moves, turns, swings nor shoots, and its timers resume where they
//! stood. Its prefab's tags ([`MobSeed::tags`]) count when an effect checks immunity tags.
//!
//! [`crate::Registry::spawn_mobs`] brings mobs of one kind beside a player, one per offset of
//! tuning.yaml's `admin_spawn`, and at most its `world.max_mobs` per world. Mobs live in memory
//! with their instance and do not survive a restart.
//!
//! Research: docs/research/s8-mob-motion.md and docs/research/s8-mob-attacks.md.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use trove_content::tables::{
    Behaviour, BlockAttacks, DamageInfo, PROJECTILE_COMPONENT, Prefab, Prefabs, SHOOTER_COMPONENT,
    Sequence,
};

use crate::combat::CombatStats;
use crate::data::{Ai, Data, MobId, MoveTuning, Shot};
use crate::events::EntityId;
use crate::geom::Position;
use crate::motion::{FALL_LIMIT, STEP_DOWN, STEP_REST, Terrain, body_box, climb, overlaps, sweep};

pub mod sheet;

/// How often the mobs think: the official server's tick (OBSERVED, frames every 40.7 ms median,
/// s8-mob-motion section 1). troved runs [`crate::Registry::tick`] this often.
pub const TICK: Duration = Duration::from_millis(40);

/// How long after a swing its hit lands: 0.32 s from `UseItemInSlot` to the damage in the one melee
/// hit the PS4 server stub measured (INFERRED for PC, docs/research/ps4-stub.md section 3; S1 caught
/// no clean melee hit, s8-mob-attacks section 3). One delay for every mob for now; it is to come from
/// each mob's own attack later (the owner, 2026-10-25; docs/backlog.md).
pub const HIT_DELAY: Duration = Duration::from_millis(320);

/// The place of the mob `index` of the `count` that chase one player, by entity id (troved's
/// owner check O5 of 2026-10-23: five mobs that chase one player bunched into one spot, OBSERVED):
/// an offset from the player on the ground plane, `[dx, dz]`, the places evenly around it at
/// `radius`, the first at +z. `None` for a mob that chases alone, which runs straight at the
/// player and stops within its `close_in`.
pub fn surround_offset(index: usize, count: usize, radius: f32) -> Option<[f32; 2]> {
    if count < 2 || index >= count {
        return None;
    }
    // Both below the world's few dozen mobs, so the conversions are exact.
    let angle = index as f32 * std::f32::consts::TAU / count as f32;
    Some([angle.sin() * radius, angle.cos() * radius])
}

/// A mob's AI state as the players are shown it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    /// It died.
    Dead,
}

/// The collision box of a mob whose host gives none, in blocks (width, height, depth): 0x2A field
/// 0 of the prefab of every mob troved spawns, the fae's, the spider's and the T-rex's alike
/// (OBSERVED in the install, 2026-10-25).
pub const MOB_BOUNDS: [f32; 3] = [0.5, 1.5, 0.5];

/// The gravity of a mob whose host gives none, in blocks per second squared: 0x2E field 3 of the
/// prefab of every mob troved spawns (OBSERVED in the install, 2026-10-25), and the official mobs'
/// falls (29.0 median, s8-mob-motion section 7).
pub const MOB_GRAVITY: f32 = -29.0;

/// A shooting mob picks its tactic anew this often (FACT: the `shootattack` state's 6 s timer,
/// `FUN_140612be0`; module docs).
pub const TACTIC_PERIOD: Duration = Duration::from_secs(6);

/// Each pick of circling multiplies circling's weight by this, and a pick of standing sets it back
/// to 1 (FACT: `FUN_14061e570`).
pub const CIRCLE_DECAY: f32 = 0.7;

/// How a mob attacks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MobAttack {
    /// It runs at its target and swings at it within its reach ([`MobSeed::reach`]; module docs).
    Melee,
    /// It shoots at its target from afar (`shooterBasic`; module docs).
    Ranged(Ranged),
}

/// What a shooting mob's attack takes (module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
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
    /// How long a bullet flies at most (FACT: the client removes a projectile its lifetime plus 1 s
    /// after its spawn, and the firefly's bullets get a lifetime of 1 s).
    pub flight: Duration,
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
}

/// The numbers of a mob prefab's `shooterBasic` behaviour, 0xDE f0's f1, as the client's
/// `shootattack` state takes them (FACT, docs/research/s8-mob-attacks.md section 8.2); troved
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

/// The firefly's bullet speed, 0xBA s1 f0 of `abilities/npc/firefly_shoot` (FACT, the install),
/// for content of no install: tests and troved's placeholder, as [`ShooterBasic::FIREFLY`].
pub const FIREFLY_SHOT_SPEED: f32 = 45.0;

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

impl Ranged {
    /// A mob that fires `shot` with its prefab's `shooterBasic` numbers, its bullet flying at
    /// `speed`.
    #[must_use]
    pub fn of(shot: &Shot, shooter: &ShooterBasic, speed: f32) -> Self {
        Self {
            range: shooter.range,
            keep_away: shooter.keep_away,
            back_away: shooter.back_away,
            give_up: Duration::from_secs_f64(shooter.give_up.max(0.0)),
            period: Duration::from_millis(shot.period_ms),
            wind_up: Duration::from_millis(shot.wind_up_ms),
            speed,
            flight: Duration::from_millis(shot.lifetime_ms) + Duration::from_secs(1),
            walk_slow: shot.walk_slow,
            cast: Duration::from_millis(shot.cast_ms),
            cast_slow: shot.cast_slow,
        }
    }
}

/// The firefly's attack, for tests: its shot from the data, its prefabs' numbers.
#[cfg(test)]
pub(crate) fn firefly_attack() -> Ranged {
    let firefly = Data::builtin().named("firefly").unwrap();
    let shot = firefly.shot.as_ref().unwrap();
    Ranged::of(shot, &ShooterBasic::FIREFLY, FIREFLY_SHOT_SPEED)
}

/// What kind of mob [`crate::Registry::spawn_mobs`] brings into being.
#[derive(Debug, Clone, PartialEq)]
pub struct MobSeed {
    /// The host's name for the kind (troved: the data's roster's name, `fae`), kept in every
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
    /// Its stats in a hit, as attacker and as target ([`crate::combat::damage_dealt`],
    /// [`crate::combat::damage_taken`]; [`base_stats`] unless a tier's are given, [`TierStats`]).
    pub stats: CombatStats,
    /// What one of its swings or shots deals ([`mob_swing`] unless a tier's is given).
    pub swing: DamageInfo,
    /// How its mind works: the AI tuning of [`MobSeed::new`]'s data, which its brain keeps. The
    /// instance and the host read the same values from the registry's data, so it is that data's.
    pub(crate) ai: Ai,
    /// Its moves ([`BossMove`]) when its prefab has several ability sequences; empty for one with
    /// one, which swings its basic attack.
    pub moves: Vec<BossMove>,
    /// Whether it is a dungeon's boss ([`MobRank::Boss`]): as the client's `meleeboss` it neither
    /// wanders nor walks home.
    pub boss: bool,
    /// Its prefab's own tags, 0xD4 f0 and f1, which an effect's immunity tags are checked against
    /// beside the tags of the effects it holds (FACT `FUN_1407a2200`; [`crate::effects`]): a
    /// piñata's `pinata_abuse_prevention` keeps the iceshards explosion off it (INFERRED,
    /// docs/research/abilities-icemage.md section 4.1). Empty by [`MobSeed::new`]; its kind
    /// gives them ([`MobKind::of`]).
    pub tags: Vec<String>,
}

/// A mob's stats without a tier: the incoming and outgoing factors at 1, every other stat 0, so
/// that a hit on it is the attacker's side alone and its swing deals its [`DamageInfo`] as it is
/// (ours, the seam with gear, docs/gear-plan.md step 12).
#[must_use]
pub fn base_stats() -> CombatStats {
    let mut values = [0.0; crate::stats::STAT_COUNT];
    values[crate::combat::INCOMING_DAMAGE] = 1.0;
    values[crate::combat::OUTGOING_DAMAGE] = 1.0;
    CombatStats::from_values(values)
}

/// A mob's swing without a tier: the data's mob hit share of the player's maximum health,
/// physical (ours, as before mobs had stats).
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn mob_swing(data: &Data) -> DamageInfo {
    DamageInfo {
        health_share: data.tuning().combat.mob_hit_share as f32,
        flat: 0,
        damage_type: 0,
        factor: 1.0,
        ..DamageInfo::DEFAULT
    }
}

/// One of a boss's moves (docs/worlds-plan.md step W12). FACT, the install: a boss prefab's brain
/// (0x56) holds its ability sequences in f19, each `{0: [ability paths], 2: an int, 4: a
/// condition}`; the Death Knight's are the basic melee attack (5), `slam`, `winduppunch` and
/// `spike_bomb` (1 each), all with the condition `none`. Its behaviour host (0xDE) is
/// `meleeBasic` and its ability slots (0x16) are empty: the server fills them. FACT, the exe:
/// `NPCBrain.meleeboss` keeps only the `meleeattack` state (2), clearing `idlewander` (1) and
/// `return` (6) (`FUN_14074d7d0`). How the server's brain picks a sequence was not found
/// (UNKNOWN; the melee state only moves, faces and gives up, `FUN_14061de30`). Ours, until a
/// capture shows a boss fight: a sequence's int is its weight in a draw among the moves whose
/// reach covers the target, each sequence takes the ability slot of its index (S1's births put
/// the basic attack in slot 0, OBSERVED), and a move's reach, area, delay and power come from its
/// ability's prefab (troved).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BossMove {
    /// The ability slot its ability stands in, which `UseItemInSlot` names.
    pub slot: u8,
    /// Its weight in a draw (its sequence's f2).
    pub weight: u32,
    /// It is drawn only for a target this near, in blocks.
    pub reach: f32,
    /// It hits a player this near where it lands, in blocks.
    pub area: f32,
    /// From the move to its hit.
    pub delay: Duration,
    /// A thrown move lands where the target stood when it was thrown; any other where the boss
    /// stands.
    pub thrown: bool,
    /// Its hit's share of the boss's swing.
    pub power: f32,
}

/// Most moves a boss keeps (ours: the boss prefabs hold up to four sequences).
pub const MAX_BOSS_MOVES: usize = 8;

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
    /// A boss's moves ([`BossMove`]); empty for any other mob.
    pub moves: Vec<BossMove>,
    /// Its prefab's tags ([`MobSeed::tags`]).
    pub tags: Vec<String>,
}

/// The thrower component, which a boss's thrown move's ability holds (FACT, the install:
/// `abilities/NPC/spike_bomb`).
const THROWER: u64 = 0x72;

/// The entity kind of a creature's prefab, a mob's among them (OBSERVED: 1,619 of the 1,629 npc
/// prefabs, and every full-form npc spawn, docs/research/s7-mob-assets.md sections 1.3 and 2).
pub const CREATURE_KIND: u8 = 0x58;

impl MobKind {
    /// The kind of each mob of `data`'s roster whose prefab in `prefabs` is a creature's: the
    /// mobs the world spawns. troved's births check more of a prefab (its components and counts),
    /// and its startup warns of a mob of a kind whose birth it refuses, which no player would see.
    #[must_use]
    pub fn all(data: &Data, prefabs: &Prefabs, attacks: &BlockAttacks) -> BTreeMap<MobId, Self> {
        data.roster()
            .filter_map(|(id, mob)| {
                let prefab = prefabs
                    .get(&mob.prefab)
                    .filter(|p| p.kind == CREATURE_KIND)?;
                Some((id, Self::of(mob, prefab, prefabs, attacks, data)))
            })
            .collect()
    }

    /// The kind of `mob` born from `prefab`: its attack, from afar ([`Ranged::of`]) when the data
    /// gives it a shot, its prefab's behaviour is `shooterBasic` and its ability's shooter a speed,
    /// else in melee; its box and gravity ([`MOB_BOUNDS`] and [`MOB_GRAVITY`] where the prefab has
    /// no bounds or transform; a transform without f3 gives the schema's −10, as the client reads
    /// it); its `meleeBasic` reach, its tags and, for a prefab of more than one ability sequence, a
    /// boss's moves ([`BossMove`]).
    #[must_use]
    pub fn of(
        mob: &crate::data::Mob,
        prefab: &Prefab,
        prefabs: &Prefabs,
        attacks: &BlockAttacks,
        data: &Data,
    ) -> Self {
        let behaviour = prefab.behaviour.as_ref();
        let reach = behaviour
            .filter(|behaviour| behaviour.is("meleeBasic"))
            .map_or(Behaviour::DEFAULT.reach, |melee| melee.reach);
        let moves = if prefab.sequences.len() > 1 {
            boss_moves(&prefab.sequences, reach, prefabs, attacks, data)
        } else {
            Vec::new()
        };
        let speed = prefabs
            .get(&mob.ability)
            .and_then(|ability| ability.shooter.as_ref())
            .map(|shooter| shooter.speed)
            .filter(|speed| speed.is_finite() && *speed > 0.0);
        let attack = match (
            mob.shot.as_ref(),
            behaviour.and_then(ShooterBasic::of),
            speed,
        ) {
            (Some(shot), Some(shooter), Some(speed)) => {
                MobAttack::Ranged(Ranged::of(shot, &shooter, speed))
            }
            _ => MobAttack::Melee,
        };
        Self {
            attack,
            bounds: prefab.bounds.unwrap_or(MOB_BOUNDS),
            gravity: prefab.gravity.unwrap_or(MOB_GRAVITY),
            reach,
            moves,
            tags: prefab.tags.clone(),
        }
    }
}

/// A boss's moves from its prefab's ability sequences ([`BossMove`]): sequence `i` in slot `i`,
/// its int its weight, the first its basic attack (its melee `reach`, the area and delay of its
/// hit, docs/worlds-plan.md step W12); the others thrown when their first ability's prefab throws
/// or shoots (a thrower 0x72, a shooter 0xBA or a projectile 0xAE, FACT the install), else strong
/// (`data`'s boss moves); each move's power its ability's damage against the basic attack's,
/// where `attacks` gives both, else the data's, within 0.5 to 4.
fn boss_moves(
    sequences: &[Sequence],
    reach: f32,
    prefabs: &Prefabs,
    attacks: &BlockAttacks,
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
    let base = sequences
        .first()
        .and_then(|first| share(&first.abilities[0]));
    sequences
        .iter()
        .enumerate()
        .filter_map(|(slot, sequence)| {
            let slot = u8::try_from(slot).ok()?;
            let thrown = throws(&sequence.abilities[0]);
            let tuning = match (slot, thrown) {
                (_, true) => moves.thrown,
                (0, false) => basic,
                (_, false) => moves.strong,
            };
            let power = match (base, share(&sequence.abilities[0])) {
                (Some(base), Some(own)) if slot > 0 => (own / base).clamp(0.5, 4.0),
                _ => tuning.power,
            };
            Some(BossMove {
                slot,
                weight: sequence.weight,
                reach: tuning.reach,
                area: tuning.area,
                delay: tuning.delay,
                thrown,
                power,
            })
        })
        .collect()
}

/// A mob's place in a dungeon, which its tier's stats scale by ([`TierStats::of`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MobRank {
    /// An ordinary mob.
    Normal,
    /// A lesser boss of a dungeon.
    Elite,
    /// A dungeon's boss.
    Boss,
}

/// A mob's health, stats and swing at a zone level (seam 3 with gear; ours, an interim table until
/// a capture holds mobs of two tiers, docs/worlds-plan.md step W14).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TierStats {
    /// Its health at birth.
    pub max_health: f64,
    /// Its stats ([`base_stats`] with its physical damage).
    pub stats: CombatStats,
    /// Its swing.
    pub swing: DamageInfo,
}

impl TierStats {
    /// A mob of `rank` at zone level `level`, by the data's tiers (data/tuning.yaml): health,
    /// swing and physical damage scaled by level and rank; the incoming and outgoing factors at 1.
    #[must_use]
    pub fn of(data: &Data, level: u8, rank: MobRank) -> Self {
        let tiers = &data.tuning().tiers;
        let level = f64::from(level.min(tiers.top_level));
        let scale = match rank {
            MobRank::Normal => tiers.normal,
            MobRank::Elite => tiers.elite,
            MobRank::Boss => tiers.boss,
        };
        let mut values = [0.0; crate::stats::STAT_COUNT];
        values[crate::combat::INCOMING_DAMAGE] = 1.0;
        values[crate::combat::OUTGOING_DAMAGE] = 1.0;
        #[allow(clippy::cast_possible_truncation)]
        let physical = (tiers.physical * (1.0 + level)) as f32;
        values[crate::combat::PHYSICAL_DAMAGE] = physical;
        let hit_share = data.tuning().combat.mob_hit_share;
        #[allow(clippy::cast_possible_truncation)]
        let share = (hit_share * (1.0 + level / tiers.swing_step) * scale.swing) as f32;
        Self {
            max_health: f64::from(data.mob_health) * (1.0 + level) * (1.0 + level) * scale.health,
            stats: CombatStats::from_values(values),
            swing: DamageInfo {
                health_share: share,
                ..mob_swing(data)
            },
        }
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
            stats: base_stats(),
            swing: mob_swing(data),
            ai: data.tuning().ai,
            moves: Vec::new(),
            boss: false,
            tags: Vec::new(),
        }
    }

    /// This seed with its kind: its attack, its body, its reach, its tags and a boss's moves (at
    /// most [`MAX_BOSS_MOVES`]).
    #[must_use]
    pub fn with_kind(self, kind: &MobKind) -> Self {
        let mut seed = self
            .with_body(kind.bounds, kind.gravity)
            .with_attack(kind.attack)
            .with_tags(kind.tags.iter().cloned());
        seed.reach = kind.reach;
        seed.moves = kind.moves.iter().take(MAX_BOSS_MOVES).copied().collect();
        seed
    }

    /// A melee mob of `kind` of `rank` at zone level `level` ([`TierStats::of`]).
    pub fn of_tier(kind: impl Into<String>, data: &Data, level: u8, rank: MobRank) -> Self {
        let tier = TierStats::of(data, level, rank);
        Self {
            stats: tier.stats,
            swing: tier.swing,
            boss: rank == MobRank::Boss,
            ..Self::new(kind, data, tier.max_health)
        }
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
}

// docs/abilities-plan.md step 6: a mob's own tags.
impl MobSeed {
    /// This seed with `tags` as its prefab's own tags ([`MobSeed::tags`]).
    #[must_use]
    pub fn with_tags<T: Into<String>>(mut self, tags: impl IntoIterator<Item = T>) -> Self {
        self.tags = tags.into_iter().map(Into::into).collect();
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
    /// The entity id of its ability, the basic attack in its slot 0: the one after its own.
    pub ability: EntityId,
    /// Its kind ([`MobSeed::kind`]).
    pub kind: String,
    /// Where it was born: the centre of its home block, at the block's floor.
    pub position: [f32; 3],
    /// Its home block.
    pub home: [i32; 3],
    /// The way it faced at birth, in radians (0 faces +z, growing towards +x).
    pub yaw: f32,
    /// Its health at birth and most ([`MobSeed::max_health`]).
    pub max_health: f64,
    /// The entity ids of a boss's abilities in the slots after 0, by slot ([`BossMove::slot`]);
    /// empty for any other mob.
    pub slots: Vec<(u8, EntityId)>,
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
    /// The mob's velocity changed on its way, a fall or a block in its way (module docs).
    Velocity { velocity: [f32; 3] },
    /// Where the mob is now, while it moves (a correction of the client's own reckoning).
    Position {
        position: [f32; 3],
        velocity: [f32; 3],
        yaw: f32,
    },
    /// Its AI state changed.
    State(MobState),
    /// The mob swings at the player entity `target`, facing it, with the ability of `slot` (0,
    /// its basic attack, but for a boss's moves); a shooting mob shoots at it.
    Swing { target: EntityId, slot: u8 },
    /// A shooting mob's pace changes: it runs (its walking slow off, `None`), or it walks round
    /// its target or away from it (`Some` slow); `casting` says whether a shot's slow is on
    /// beside it ([`Act::Cast`]).
    Pace { slow: Option<f32>, casting: bool },
    /// A shooting mob's shot slows it (`Some` slow) or stops slowing it (`None`); `walking` says
    /// whether its walking slow is on beside it ([`Act::Pace`]).
    Cast { slow: Option<f32>, walking: bool },
    /// A shooting mob's bullet leaves it from `from` at `velocity`, towards `target`.
    Shoot {
        target: EntityId,
        from: [f32; 3],
        velocity: [f32; 3],
    },
    /// Its swing lands on the player entity `target`, with `power` times its swing's damage (1
    /// but for a boss's moves).
    Hit { target: EntityId, power: f32 },
    /// It is home and whole again: its health is `health`.
    Healed { health: f64 },
}

/// What a hit did to a mob.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Hurt {
    /// Its health after the hit, 0 when it died.
    pub(crate) health: f64,
    /// Whether the hit killed it.
    pub(crate) died: bool,
    /// Whether the hit made it chase the attacker (it was not chasing before).
    pub(crate) provoked: bool,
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

/// One mob's mind (module docs).
#[derive(Debug, Clone)]
pub(crate) struct Brain {
    /// The centre of its home block, at its floor.
    home: [f32; 3],
    /// Where it was at `since`, and how it has moved since.
    origin: [f32; 3],
    velocity: [f32; 3],
    since: Instant,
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
    /// pick (module docs).
    tactic: Tactic,
    tactic_until: Instant,
    circle_weight: f32,
    /// Whether the players were last told it runs (its chase, the walking modifier off) rather
    /// than walks (its birth's activation and a give-up, the modifier on).
    running: bool,
    /// Where a shooting mob looks while it fights: its target's bearing
    /// (docs/research/s8-mob-attacks.md section 8.2); `None` when it looks ahead.
    look: Option<f32>,
    /// Until when a shooting mob's last shot slows it ([`Ranged::cast`]).
    cast_until: Option<Instant>,
    /// When its chase began, aggro or provoked (its AI's `engage`).
    fight_from: Instant,
    /// The ground speed it was last told to move at.
    told_speed: f32,
    /// When its chase began or it last swung.
    engaged: Instant,
    /// Its place around its target while others chase the same one ([`surround_offset`]).
    place: Option<[f32; 2]>,
    /// Its collision box, gravity and melee reach ([`MobSeed`]).
    bounds: [f32; 3],
    gravity: f32,
    reach: f32,
    /// Whether it stands on the ground; it falls when not.
    grounded: bool,
    /// Since when a block stops its move altogether, while one does.
    held: Option<Instant>,
    health: f64,
    max_health: f64,
    /// xorshift64 state, seeded from the entity id: each mob wanders its own way, the same way
    /// each run.
    rng: u64,
    /// Its moves ([`BossMove`]); empty for a mob of one ability sequence.
    moves: Vec<BossMove>,
    /// Whether it is a dungeon's boss ([`MobSeed::boss`]).
    boss: bool,
    /// A boss's move on its way: when it lands, on whom, the move, and where a thrown one lands.
    boss_swing: Option<(Instant, EntityId, BossMove, Option<[f32; 3]>)>,
    /// The factor its effects put on its speed ([`sheet::MobSheet::movement_factor`]), 1 without
    /// one.
    speed_factor: f32,
    /// The factor its velocity was last set with ([`Brain::set_motion`]).
    velocity_factor: f32,
    // docs/abilities-plan.md step 5 (module docs).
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
        let max_health = seed.max_health;
        Self {
            home: position,
            origin: position,
            velocity: [0.0; 3],
            since: now,
            yaw,
            state: State::Idle,
            awake: now + seed.ai.wake,
            next_think: now + seed.ai.wander_think,
            told_position: now,
            steered: now,
            next_swing: now,
            swing: None,
            engaged: now,
            place: None,
            attack: seed.attack,
            tactic: Tactic::Stand,
            tactic_until: now,
            circle_weight: 1.0,
            running: false,
            look: None,
            cast_until: None,
            fight_from: now,
            told_speed: 0.0,
            bounds: seed.bounds,
            gravity: seed.gravity,
            reach: seed.reach,
            grounded: true,
            held: None,
            health: max_health,
            max_health,
            rng: entity.0.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
            moves: seed.moves.clone(),
            boss: seed.boss,
            boss_swing: None,
            speed_factor: 1.0,
            velocity_factor: 1.0,
            meant: [0.0; 3],
            stunned: false,
            stunned_since: None,
            ai: seed.ai,
        }
    }

    /// Whether it is a dungeon's boss: as the client's `meleeboss` it neither wanders nor walks
    /// home ([`BossMove`]).
    pub(crate) fn is_boss(&self) -> bool {
        self.boss
    }

    /// Whether it makes moves of its own ([`BossMove`]) rather than swing its basic attack.
    fn has_moves(&self) -> bool {
        !self.moves.is_empty()
    }

    /// A boss's move for a target `away` blocks off: a draw by weight among the moves whose reach
    /// covers it ([`BossMove`]).
    fn pick_move(&mut self, away: f32) -> Option<BossMove> {
        let fit: Vec<BossMove> = self
            .moves
            .iter()
            .copied()
            .filter(|mv| away <= mv.reach && mv.weight > 0)
            .collect();
        let total: u32 = fit.iter().map(|mv| mv.weight).sum();
        if total == 0 {
            return None;
        }
        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss
        )]
        let mut draw = ((self.unit() * total as f32) as u32).min(total - 1);
        for mv in fit {
            if draw < mv.weight {
                return Some(mv);
            }
            draw -= mv.weight;
        }
        None
    }

    /// Where the mob is at `now`.
    pub(crate) fn position(&self, now: Instant) -> [f32; 3] {
        let elapsed = now.saturating_duration_since(self.since).as_secs_f32();
        let [x, y, z] = self.origin;
        let [vx, vy, vz] = self.velocity;
        [x + vx * elapsed, y + vy * elapsed, z + vz * elapsed]
    }

    /// How it attacks.
    pub(crate) fn attack(&self) -> MobAttack {
        self.attack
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

    /// Whether it is moving.
    pub(crate) fn moving(&self) -> bool {
        self.velocity != [0.0; 3]
    }

    /// Whether it died.
    pub(crate) fn dead(&self) -> bool {
        self.state == State::Dead
    }

    /// Its health.
    pub(crate) fn health(&self) -> f64 {
        self.health
    }

    /// Its AI state as the players see it, when it is not idle: what a player who comes later
    /// must be told.
    pub(crate) fn shown_state(&self) -> Option<MobState> {
        match self.state {
            State::Chase { target } => Some(MobState::Chase { target }),
            State::Return => Some(MobState::GiveUp),
            State::Dead => Some(MobState::Dead),
            State::Idle | State::Walk => None,
        }
    }

    /// A fighting shooter's slows as the players were last told them, beyond its chase's state:
    /// its walking slow while it walks, and a shot's slow while one lasts; `None` for any other
    /// mob. What a player who comes later must be told.
    pub(crate) fn shown_slows(&self) -> Option<(Option<f32>, Option<f32>)> {
        let MobAttack::Ranged(ranged) = self.attack else {
            return None;
        };
        matches!(self.state, State::Chase { .. }).then(|| {
            (
                (!self.running).then_some(ranged.walk_slow),
                self.cast_until.map(|_| ranged.cast_slow),
            )
        })
    }

    /// The factor its effects put on its speed from now on ([`sheet::MobSheet::movement_factor`]):
    /// its next think sets the course it holds anew at it.
    pub(crate) fn set_speed_factor(&mut self, factor: f32) {
        self.speed_factor = factor;
    }

    /// Its place around its target from now on, when others chase the same one
    /// ([`surround_offset`]); `None` runs straight at it.
    pub(crate) fn surround(&mut self, place: Option<[f32; 2]>) {
        self.place = place;
    }

    /// The player entity it is after, if any.
    pub(crate) fn target(&self) -> Option<EntityId> {
        match self.state {
            State::Chase { target } => Some(target),
            _ => None,
        }
    }

    /// The player entity `attacker` hit the mob for `amount` at `now`. A mob that dies stops where
    /// it is; one that was not chasing chases the attacker. `None` when it was dead already.
    pub(crate) fn hurt(&mut self, amount: f64, attacker: EntityId, now: Instant) -> Option<Hurt> {
        if self.dead() {
            return None;
        }
        self.health = (self.health - amount.max(0.0)).max(0.0);
        if self.health <= 0.0 {
            self.origin = self.position(now);
            self.velocity = [0.0; 3];
            self.since = now;
            self.state = State::Dead;
            self.swing = None;
            self.look = None;
            self.cast_until = None;
            return Some(Hurt {
                health: 0.0,
                died: true,
                provoked: false,
            });
        }
        let provoked = !matches!(self.state, State::Chase { .. });
        // A stunned mind's clock stands (module docs).
        let clock = self.mind_clock(now);
        if provoked {
            // The hit's frame tells the chase, the walking modifier off with it.
            self.state = State::Chase { target: attacker };
            self.running = true;
            self.fight_from = clock;
        }
        self.engaged = clock;
        Some(Hurt {
            health: self.health,
            died: false,
            provoked,
        })
    }

    /// Moves the mob to `now` over `terrain` and decides what it does, given the players of its
    /// world (entity id, position); returns what the players should be told.
    pub(crate) fn think(
        &mut self,
        now: Instant,
        players: &[(EntityId, [f32; 3])],
        terrain: &impl Terrain,
    ) -> Vec<Act> {
        let mut acts = Vec::new();
        if now < self.awake {
            return acts;
        }
        // Its last stun ended: its mind goes on where it stood (module docs).
        if !self.stunned
            && let Some(since) = self.stunned_since.take()
        {
            self.resume(now.saturating_duration_since(since));
        }
        if !self.dead() {
            self.over_terrain(now, terrain, &mut acts);
        }
        if self.stunned && !self.dead() {
            // Its mind stands, and its course stops: a stun's factor is 0.
            self.follow_factor(now, &mut acts);
            return acts;
        }
        let here = self.position(now);
        match self.state {
            State::Dead => return acts,
            State::Idle | State::Walk => {
                if let Some(target) = self.aggro(here, players) {
                    self.state = State::Chase { target };
                    self.engaged = now;
                    self.fight_from = now;
                    self.next_swing = self.next_swing.max(now);
                    acts.push(Act::State(MobState::Chase { target }));
                    self.running = true;
                    self.chase(now, here, players, &mut acts);
                } else if now >= self.next_think && !self.is_boss() && !self.rooted() {
                    self.next_think = now + self.ai.wander_think;
                    self.wander(now, here, &mut acts);
                }
            }
            State::Chase { .. } => self.chase(now, here, players, &mut acts),
            State::Return => {
                // Held on its way home this long, it makes its home where it stands.
                if self
                    .held
                    .is_some_and(|since| now.saturating_duration_since(since) >= self.ai.give_up)
                {
                    self.home = here;
                }
                if self.arrived(here, self.home) {
                    self.set_motion(now, self.home, [0.0; 3], &mut acts);
                    self.state = State::Idle;
                    self.next_think = now + self.ai.wander_think;
                    acts.push(Act::State(MobState::Idle));
                    if self.health < self.max_health {
                        self.health = self.max_health;
                        acts.push(Act::Healed {
                            health: self.health,
                        });
                    }
                }
            }
        }
        self.follow_factor(now, &mut acts);
        if self.moving()
            && now.saturating_duration_since(self.told_position) >= self.ai.transform_period
            && !acts.iter().any(|act| matches!(act, Act::Move { .. }))
        {
            self.told_position = now;
            acts.push(Act::Position {
                position: self.position(now),
                velocity: self.velocity,
                yaw: self.yaw,
            });
        }
        acts
    }

    /// Its move since the last tick against `terrain` (module docs): the client's sweep of its box,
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
        let mut at = self.origin;
        let (fall, hit_y) = sweep(body_box(at, bounds), 1, want[1], terrain);
        at[1] += fall;
        let (along_x, hit_x) = sweep(body_box(at, bounds), 0, want[0], terrain);
        at[0] += along_x;
        let (along_z, hit_z) = sweep(body_box(at, bounds), 2, want[2], terrain);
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
                // The course it means loses the blocked axis too.
                if hit_x {
                    velocity[0] = 0.0;
                    self.meant[0] = 0.0;
                }
                if hit_z {
                    velocity[2] = 0.0;
                    self.meant[2] = 0.0;
                }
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
        if at == self.position(now) && velocity == self.velocity && grounded == self.grounded {
            return;
        }
        self.origin = at;
        self.since = now;
        self.grounded = grounded;
        if velocity != self.velocity {
            self.velocity = velocity;
            acts.push(Act::Velocity { velocity });
        }
        if stepped || landed {
            self.told_position = now;
            acts.push(Act::Position {
                position: at,
                velocity,
                yaw: self.yaw,
            });
        }
    }

    /// The nearest player within its AI's `aggro_radius` (3D).
    fn aggro(&self, here: [f32; 3], players: &[(EntityId, [f32; 3])]) -> Option<EntityId> {
        players
            .iter()
            .map(|(entity, at)| (*entity, distance_3d(here, *at)))
            .filter(|(_, away)| *away <= self.ai.aggro_radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(entity, _)| entity)
    }

    /// One wander think (module docs).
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

    /// A boss's part of a chase tick ([`BossMove`]): its move on its way lands, and when it may it
    /// draws its next for the target at `at` and stops to make it. Returns whether it made one.
    fn boss_move(
        &mut self,
        now: Instant,
        here: [f32; 3],
        at: [f32; 3],
        target: EntityId,
        players: &[(EntityId, [f32; 3])],
        acts: &mut Vec<Act>,
    ) -> bool {
        if let Some((lands, on, mv, spot)) = self.boss_swing
            && now >= lands
        {
            self.boss_swing = None;
            let centre = spot.unwrap_or(here);
            if players.iter().any(|(entity, p)| {
                *entity == on
                    && distance(centre, *p) <= mv.area
                    && (p[1] - centre[1]).abs() <= self.ai.hit_height * 2.0
            }) {
                acts.push(Act::Hit {
                    target: on,
                    power: mv.power,
                });
            }
        }
        if self.boss_swing.is_some() || now < self.next_swing {
            // It stands in its move.
            return self.boss_swing.is_some();
        }
        let away = distance(here, at);
        let Some(mv) = self.pick_move(away) else {
            return false;
        };
        self.set_motion(now, here, [0.0; 3], acts);
        self.face(now, here, at, acts);
        self.next_swing = now + mv.delay + self.ai.boss_recovery;
        self.engaged = now;
        self.boss_swing = Some((now + mv.delay, target, mv, mv.thrown.then_some(at)));
        acts.push(Act::Swing {
            target,
            slot: mv.slot,
        });
        true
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
        let give_up = match self.attack {
            MobAttack::Melee => self.ai.give_up,
            MobAttack::Ranged(ranged) => ranged.give_up,
        };
        let Some(at) = found.filter(|_| {
            now.saturating_duration_since(self.engaged) < give_up
                && distance(here, self.home) <= self.ai.leash_radius
        }) else {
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
            self.running = false;
            if self.is_boss() {
                // `meleeboss` has no `return` state (FACT, [`BossMove`]): it stays where it is.
                self.home = here;
                self.set_motion(now, here, [0.0; 3], acts);
                self.state = State::Idle;
                acts.push(Act::State(MobState::Idle));
                return;
            }
            self.state = State::Return;
            acts.push(Act::State(MobState::GiveUp));
            self.head_for(now, here, self.home, self.ai.walk_speed, acts);
            return;
        };
        if let MobAttack::Ranged(ranged) = self.attack {
            self.shoot(now, here, at, target, ranged, players, acts);
            return;
        }
        if let Some((lands, on)) = self.swing
            && now >= lands
        {
            self.swing = None;
            if players.iter().any(|(entity, at)| {
                *entity == on
                    && distance(here, *at) <= self.ai.hit_reach
                    && (at[1] - here[1]).abs() <= self.ai.hit_height
            }) {
                acts.push(Act::Hit {
                    target: on,
                    power: 1.0,
                });
            }
        }
        let away = distance(here, at);
        let level = (at[1] - here[1]).abs() <= self.ai.hit_height;
        if self.has_moves() {
            if self.boss_move(now, here, at, target, players, acts) {
                return;
            }
        } else if away <= self.reach && level && now >= self.next_swing {
            self.face(now, here, at, acts);
            self.next_swing = now + self.ai.attack_period;
            self.engaged = now;
            self.swing = Some((now + HIT_DELAY, target));
            acts.push(Act::Swing { target, slot: 0 });
            return;
        }
        // Alone, at the player; with others, at its own place around it.
        let aim = match self.place {
            Some([dx, dz]) => [at[0] + dx, self.home[1], at[2] + dz],
            None => [at[0], self.home[1], at[2]],
        };
        let there = match self.place {
            Some(_) => self.arrived_within(here, aim, self.ai.place_reached),
            None => away <= self.ai.close_in,
        };
        if there {
            self.face(now, here, at, acts);
            return;
        }
        let heading = yaw_to(here, aim);
        let off = angle_between(heading, self.yaw);
        let due = now.saturating_duration_since(self.steered) >= self.ai.steer_period;
        // A mob a block holds heads anew only when its target moved aside, not into the block
        // again every tick. A rooted one does not head anew at all: it keeps the course it means
        // for when it may move again.
        let held = self.held.is_some();
        if !self.rooted()
            && ((!self.on_course() && !held) || ((due || held) && off > self.ai.steer_angle))
        {
            self.head_for(now, here, aim, self.ai.chase_speed(), acts);
        }
    }

    /// One tick of a shooting mob's chase of `target` at `at` (module docs): its bullet when the
    /// wind-up is over, a shot when one is due within range, and its way: after a target out of
    /// range, away from one too near, round one between.
    #[allow(clippy::too_many_arguments)]
    fn shoot(
        &mut self,
        now: Instant,
        here: [f32; 3],
        at: [f32; 3],
        target: EntityId,
        ranged: Ranged,
        players: &[(EntityId, [f32; 3])],
        acts: &mut Vec<Act>,
    ) {
        if let Some((leaves, on)) = self.swing
            && now >= leaves
        {
            self.swing = None;
            if let Some((_, aim)) = players.iter().find(|(entity, _)| *entity == on) {
                let from = [here[0], here[1] + self.ai.muzzle_height, here[2]];
                let to = [aim[0], aim[1] + self.ai.aim_height, aim[2]];
                let way = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
                let length = (way[0] * way[0] + way[1] * way[1] + way[2] * way[2]).sqrt();
                if length > f32::EPSILON {
                    let velocity = way.map(|axis| axis / length * ranged.speed);
                    acts.push(Act::Shoot {
                        target: on,
                        from,
                        velocity,
                    });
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
        if away <= ranged.range && now >= self.next_swing {
            self.next_swing = now + ranged.period;
            self.engaged = now;
            self.swing = Some((now + ranged.wind_up, target));
            acts.push(Act::Swing { target, slot: 0 });
            // Each shot slows it for a while, moving or not (OBSERVED, module docs).
            if self.cast_until.is_none() {
                acts.push(Act::Cast {
                    slow: Some(ranged.cast_slow),
                    walking: !self.running,
                });
            }
            self.cast_until = Some(now + ranged.cast);
        }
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
        let way = if self.tactic == Tactic::BackAway {
            if away < ranged.keep_away {
                // It backs away for as long as the target stays near (FACT).
                self.tactic_until = now + TACTIC_PERIOD;
                Some((towards + std::f32::consts::PI, walk))
            } else {
                // Far enough: it picks again at the next tick (FACT).
                self.tactic_until = now;
                None
            }
        } else if away > ranged.range {
            Some((towards, self.ai.chase_speed()))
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
        let course = self.velocity[0].atan2(self.velocity[2]);
        let off = angle_between(heading, course);
        let due = now.saturating_duration_since(self.steered) >= self.ai.steer_period;
        let held = self.held.is_some();
        let running = pace > walk;
        // A rooted one keeps its course and pace for when it may move again.
        if !self.rooted()
            && ((!self.on_course() && !held)
                || ((due || held) && off > self.ai.steer_angle)
                || running != self.running
                || (speed - self.told_speed).abs() > 1e-3)
        {
            if running != self.running {
                self.running = running;
                acts.push(Act::Pace {
                    slow: (!running).then_some(ranged.walk_slow),
                    casting,
                });
            }
            // It faces its way: the client moves it along its facing (module docs).
            self.yaw = heading;
            self.set_motion(now, here, velocity, acts);
        }
    }

    /// A shooting mob's pick of its tactic (FACT, `FUN_14061e570`; module docs), which holds
    /// [`TACTIC_PERIOD`].
    fn pick_tactic(&mut self, now: Instant, away: f32, ranged: Ranged) {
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

    /// Stands at `here` facing `at`: stops if it moves, turns if it faces away.
    fn face(&mut self, now: Instant, here: [f32; 3], at: [f32; 3], acts: &mut Vec<Act>) {
        let yaw = yaw_to(here, at);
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
    /// times its effects' factor on its speed ([`sheet`], "The mob's speed"); a falling mob keeps
    /// its fall.
    fn set_motion(&mut self, now: Instant, at: [f32; 3], velocity: [f32; 3], acts: &mut Vec<Act>) {
        let velocity = if self.grounded {
            velocity
        } else {
            [velocity[0], self.velocity[1], velocity[2]]
        };
        // The pace it means, which its decisions compare against, before its effects' factor.
        self.told_speed = velocity[0].hypot(velocity[2]);
        self.meant = velocity;
        let factor = self.factor();
        let velocity = [velocity[0] * factor, velocity[1], velocity[2] * factor];
        self.velocity_factor = factor;
        self.origin = at;
        self.velocity = velocity;
        self.held = None;
        self.since = now;
        self.steered = now;
        self.told_position = now;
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
        let speed = self.velocity[0].hypot(self.velocity[2]);
        let step = speed * TICK.as_secs_f32();
        let ahead = self.velocity[0] * (to[0] - here[0]) + self.velocity[2] * (to[2] - here[2]);
        distance(here, to) <= step.max(near) || (self.moving() && ahead <= 0.0)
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

// ----- docs/abilities-plan.md step 5: stuns and roots (module docs) -----

impl Brain {
    /// A stun holds it from `now` (module docs): its mind stands from its next think, and its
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

    /// Whether a stun holds it.
    pub(crate) fn stunned(&self) -> bool {
        self.stunned
    }

    /// The factor on the course it means: its effects' ([`Brain::set_speed_factor`]), 0 while a
    /// stun holds it (FACT: the stun blocks its locomotion, whatever its mods).
    fn factor(&self) -> f32 {
        if self.stunned { 0.0 } else { self.speed_factor }
    }

    /// Whether the factor on its course is 0, a root: it stands without heading anew.
    fn rooted(&self) -> bool {
        self.factor() <= 0.0
    }

    /// Whether it moves, or means to and a factor of 0 holds it.
    fn on_course(&self) -> bool {
        self.moving() || self.meant[0] != 0.0 || self.meant[2] != 0.0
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
        if let Some(until) = &mut self.cast_until {
            later(until);
        }
    }
}

/// A spawned mob of an instance: how it was born, its mind, and when it goes away once dead.
#[derive(Debug, Clone)]
pub(crate) struct Mob {
    pub(crate) view: MobView,
    pub(crate) brain: Brain,
    /// Its stats in a hit ([`MobSeed::stats`]).
    pub(crate) stats: CombatStats,
    /// What its swing deals ([`MobSeed::swing`]).
    pub(crate) swing: DamageInfo,
    /// When a dead mob goes away (tuning.yaml's `combat.remove_after_death_ms` after its killing
    /// blow).
    pub(crate) remove_at: Option<Instant>,
    /// Its modifier sheet ([`sheet`]).
    pub(crate) sheet: sheet::MobSheet,
    /// Its prefab's own tags ([`MobSeed::tags`]), which CanApply reads ([`crate::effects`]).
    pub(crate) tags: Vec<String>,
}

/// Whether a box of `bounds` standing on `feet` rests on a block.
fn on_ground(feet: [f32; 3], bounds: [f32; 3], terrain: &impl Terrain) -> bool {
    sweep(body_box(feet, bounds), 1, -0.01, terrain).1
}

/// Distance on the ground plane (x, z).
pub fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (b[0] - a[0]).hypot(b[2] - a[2])
}

fn distance_3d(a: [f32; 3], b: [f32; 3]) -> f32 {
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
mod tests {

    #[test]
    fn a_mobs_tier_scales_its_health_and_swing_through_the_combat_formula() {
        use crate::combat::{damage_dealt, damage_taken};
        let data = Data::builtin();
        let novice = TierStats::of(data, 0, MobRank::Normal);
        assert_eq!(novice.max_health, f64::from(data.mob_health));
        // A mob without a tier hits as before mobs had stats: 3 % of the player's maximum.
        let seed = MobSeed::new("fae", Data::builtin(), 1_100.0);
        let player = base_stats();
        let dealt = damage_dealt(Some(&seed.stats), &seed.swing, 10_000, &mut || 1.0);
        assert_eq!(damage_taken(&dealt, Some(&seed.stats), Some(&player)), 300);
        // A Novice mob adds its physical damage.
        let dealt = damage_dealt(Some(&novice.stats), &novice.swing, 10_000, &mut || 1.0);
        assert_eq!(
            damage_taken(&dealt, Some(&novice.stats), Some(&player)),
            350
        );
        // Higher levels and ranks hit harder and live longer.
        let boss = TierStats::of(data, 5, MobRank::Boss);
        let elite = TierStats::of(data, 5, MobRank::Elite);
        let normal = TierStats::of(data, 5, MobRank::Normal);
        assert_eq!(normal.max_health, 1_100.0 * 36.0);
        assert_eq!(boss.max_health, normal.max_health * 12.0);
        assert_eq!(elite.max_health, normal.max_health * 4.0);
        let hit = |tier: &TierStats| {
            let dealt = damage_dealt(Some(&tier.stats), &tier.swing, 10_000, &mut || 1.0);
            damage_taken(&dealt, Some(&tier.stats), Some(&player))
        };
        assert!(hit(&boss) > hit(&elite) && hit(&elite) > hit(&normal) && hit(&normal) > 350);
        // Past Uber 12 the table holds.
        assert_eq!(
            TierStats::of(data, 40, MobRank::Normal),
            TierStats::of(data, 15, MobRank::Normal)
        );
        let seed = MobSeed::of_tier("spider", data, 2, MobRank::Elite);
        assert_eq!(
            seed.max_health,
            TierStats::of(data, 2, MobRank::Elite).max_health
        );
    }
    use super::*;

    fn ai() -> &'static Ai {
        &Data::builtin().tuning().ai
    }

    const MOB: EntityId = EntityId(200_001);
    const PLAYER: EntityId = EntityId(113_802);
    const HEALTH: f64 = 1100.0;

    /// Solid below `top`, and in `blocks`.
    struct Ground {
        top: i32,
        blocks: Vec<[i32; 3]>,
    }

    impl Terrain for Ground {
        fn solid(&self, cell: [i32; 3]) -> bool {
            cell[1] < self.top || self.blocks.contains(&cell)
        }
    }

    /// The flat ground the mobs of these tests stand on, its top at y 85.
    fn flat() -> Ground {
        Ground {
            top: 85,
            blocks: Vec::new(),
        }
    }

    /// A fae with the default body.
    fn seed() -> MobSeed {
        MobSeed::new("fae", Data::builtin(), HEALTH)
    }

    /// A mob born its AI's `wake` before `start`: awake from `start` on.
    fn brain(at: [f32; 3], start: Instant) -> Brain {
        Brain::new(MOB, at, 0.0, &seed(), start - ai().wake)
    }

    #[test]
    fn the_mobs_after_one_player_get_places_of_their_own_around_it() {
        let radius = ai().surround_radius;
        let surround_offset = |index, count| surround_offset(index, count, radius);
        assert_eq!(surround_offset(0, 1), None, "alone: straight at it");
        assert_eq!(surround_offset(2, 2), None);
        let places: Vec<[f32; 2]> = (0..5).map(|i| surround_offset(i, 5).unwrap()).collect();
        assert!((places[0][0]).abs() < 1e-6 && (places[0][1] - radius).abs() < 1e-6);
        for (i, a) in places.iter().enumerate() {
            assert!((a[0].hypot(a[1]) - radius).abs() < 1e-5);
            for b in &places[i + 1..] {
                assert!((b[0] - a[0]).hypot(b[1] - a[1]) > 1.5, "{a:?} {b:?}");
            }
        }
        // A pair stands on either side.
        let pair = [
            surround_offset(0, 2).unwrap(),
            surround_offset(1, 2).unwrap(),
        ];
        assert!((pair[0][1] + pair[1][1]).abs() < 1e-5);
    }

    #[test]
    fn a_mob_with_a_place_stops_there_facing_the_player() {
        let start = Instant::now();
        let player = [4.5, 85.0, 0.5];
        let mut brain = brain([0.5, 85.0, 0.5], start);
        brain.surround(surround_offset(1, 4, ai().surround_radius));
        let acts = run(&mut brain, start, 2.0, &[(PLAYER, player)]);
        let end = brain.position(start + TICK * 50);
        // Its place is +x of the player (the second of four), within reach.
        let place = [player[0] + ai().surround_radius, player[2]];
        assert!(
            (end[0] - place[0]).hypot(end[2] - place[1]) <= ai().place_reached + 0.3,
            "{end:?}"
        );
        assert!(!brain.moving());
        assert!(distance(end, player) <= Behaviour::DEFAULT.reach);
        assert!(acts.iter().any(|(_, act)| matches!(act, Act::Swing { .. })));
    }

    #[test]
    fn mobs_stand_on_block_centres_facing_the_player() {
        let (position, home, yaw) = mob_place(Position::new(63.5, 85.0, 64.5), [3.0, 0.0, 0.0]);
        assert_eq!(position, [66.5, 85.0, 64.5]);
        assert_eq!(home, [66, 85, 64]);
        assert!((yaw + std::f32::consts::FRAC_PI_2).abs() < 1e-6, "{yaw}");
        // A player a hair below a whole height, off centre and at negative coordinates.
        let (position, home, _) = mob_place(Position::new(-0.2, 40.9999, -7.9), [3.0, 0.0, -2.0]);
        assert_eq!(position, [2.5, 41.0, -9.5]);
        assert_eq!(home, [2, 41, -10]);
    }

    #[test]
    fn a_newborn_mob_keeps_still_until_it_wakes() {
        let start = Instant::now();
        let mut brain = Brain::new(MOB, [0.5, 85.0, 0.5], 0.0, &seed(), start);
        let near = [(PLAYER, [2.5, 85.0, 0.5])];
        assert!(run(&mut brain, start, ai().wake.as_secs_f32() - 0.04, &near).is_empty());
        let acts = run(&mut brain, start + ai().wake - TICK, 0.08, &near);
        assert_eq!(acts[0].1, Act::State(MobState::Chase { target: PLAYER }));
    }

    fn run(
        brain: &mut Brain,
        from: Instant,
        seconds: f32,
        players: &[(EntityId, [f32; 3])],
    ) -> Vec<(Duration, Act)> {
        run_on(brain, from, seconds, players, &flat())
    }

    /// [`run`] over `terrain`.
    fn run_on(
        brain: &mut Brain,
        from: Instant,
        seconds: f32,
        players: &[(EntityId, [f32; 3])],
        terrain: &impl Terrain,
    ) -> Vec<(Duration, Act)> {
        let mut acts = Vec::new();
        let steps = (seconds / TICK.as_secs_f32()).round() as u32;
        for step in 1..=steps {
            let now = from + TICK * step;
            for act in brain.think(now, players, terrain) {
                acts.push((now - from, act));
            }
        }
        acts
    }

    /// `brain` set walking from where it stands at `now` along +x at the walking speed, as a
    /// wander leg sets it off.
    fn walk_east(brain: &mut Brain, now: Instant) {
        let here = brain.position(now);
        let mut acts = Vec::new();
        brain.head_for(
            now,
            here,
            [here[0] + 10.0, here[1], here[2]],
            ai().walk_speed,
            &mut acts,
        );
        brain.state = State::Walk;
        brain.next_think = now + Duration::from_secs(60);
    }

    fn velocities(acts: &[(Duration, Act)]) -> Vec<[f32; 3]> {
        acts.iter()
            .filter_map(|(_, act)| match act {
                Act::Velocity { velocity } => Some(*velocity),
                _ => None,
            })
            .collect()
    }

    fn positions(acts: &[(Duration, Act)]) -> Vec<[f32; 3]> {
        acts.iter()
            .filter_map(|(_, act)| match act {
                Act::Position { position, .. } => Some(*position),
                _ => None,
            })
            .collect()
    }

    /// Ground whose top is at y 85 west of x 3 and at y 80 from x 3 on.
    struct Ledge;

    impl Terrain for Ledge {
        fn solid(&self, [x, y, _]: [i32; 3]) -> bool {
            y < if x < 3 { 85 } else { 80 }
        }
    }

    #[test]
    fn a_mob_walks_off_a_ledge_falls_by_its_gravity_and_lands() {
        let start = Instant::now();
        let mut brain = brain([1.5, 85.0, 0.5], start);
        walk_east(&mut brain, start);
        let acts = run_on(&mut brain, start, 3.0, &[], &Ledge);
        // Each tick of the fall tells the velocity, its vertical part one tick of gravity more,
        // and the landing tells vertical 0 and where it landed.
        let told = velocities(&acts);
        let tick = MOB_GRAVITY * TICK.as_secs_f32();
        assert!((told[0][1] - tick).abs() < 1e-4, "{told:?}");
        for pair in told.windows(2).take_while(|pair| pair[1][1] != 0.0) {
            assert!((pair[1][1] - pair[0][1] - tick).abs() < 1e-3, "{told:?}");
        }
        let landing = told.iter().position(|v| v[1] == 0.0).unwrap();
        assert!(
            landing >= 5,
            "a fall of 5 blocks takes 6 ticks or more: {told:?}"
        );
        assert!(told[..landing].iter().all(|v| v[0] == ai().walk_speed));
        // With the landing, in the same tick, where it landed.
        let lands_at = acts
            .iter()
            .find(|(_, act)| matches!(act, Act::Velocity { velocity } if velocity[1] == 0.0))
            .map(|(at, _)| *at)
            .unwrap();
        let landed: Vec<[f32; 3]> = acts
            .iter()
            .filter(|(at, _)| *at == lands_at)
            .filter_map(|(_, act)| match act {
                Act::Position { position, .. } => Some(*position),
                _ => None,
            })
            .collect();
        assert_eq!(landed.len(), 1, "{acts:?}");
        assert!((landed[0][1] - 80.0).abs() < 1e-4, "{landed:?}");
        // It walks on below, on the ground.
        let later = brain.position(start + Duration::from_millis(3500));
        assert!((later[1] - 80.0).abs() < 1e-4 && later[0] > landed[0][0]);
    }

    #[test]
    fn a_mob_climbs_a_step_and_steps_down_one_telling_where_it_is() {
        let start = Instant::now();
        // A row of blocks one high at x 3 across the mob's way.
        let step = Ground {
            top: 85,
            blocks: (-2..=2).map(|z| [3, 85, z]).collect(),
        };
        let mut brain = brain([1.5, 85.0, 0.5], start);
        walk_east(&mut brain, start);
        let acts = run_on(&mut brain, start, 2.0, &[], &step);
        // No velocity changes on the way: up onto the row and down off it, each told at once.
        assert!(velocities(&acts).is_empty(), "{acts:?}");
        let heights: Vec<f32> = positions(&acts).iter().map(|at| at[1]).collect();
        assert_eq!(heights.len(), 2, "{acts:?}");
        assert!((heights[0] - 86.0).abs() < 1e-3 && (heights[1] - 85.0).abs() < 1e-3);
        assert!(brain.position(start + Duration::from_secs(2))[0] > 4.0);
    }

    #[test]
    fn a_wall_stops_a_chaser_until_its_target_moves_aside() {
        let start = Instant::now();
        // A wall two high at x 3, too high to climb.
        let wall = Ground {
            top: 85,
            blocks: (-3..=3).flat_map(|z| [[3, 85, z], [3, 86, z]]).collect(),
        };
        let mut brain = brain([1.5, 85.0, 0.5], start);
        let behind = [(PLAYER, [6.5, 85.0, 0.5])];
        let acts = run_on(&mut brain, start, 1.0, &behind, &wall);
        // It runs at the player, the wall zeroes its x, and it does not run into it again.
        assert_eq!(moves(&acts).len(), 1, "{acts:?}");
        let told = velocities(&acts);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0][0], 0.0);
        assert!(!brain.moving());
        let at = brain.position(start + Duration::from_secs(1));
        assert!(at[0] < 2.76 && at[0] > 2.7, "{at:?}");
        // The player steps aside along the wall: the mob heads anew.
        let aside = [(PLAYER, [2.5, 85.0, 5.5])];
        let acts = run_on(
            &mut brain,
            start + Duration::from_secs(1),
            0.2,
            &aside,
            &wall,
        );
        assert_eq!(moves(&acts).len(), 1, "{acts:?}");
    }

    /// A firefly born its AI's `wake` before `start`.
    fn shooter(at: [f32; 3], start: Instant) -> Brain {
        let seed = seed().with_attack(MobAttack::Ranged(firefly_attack()));
        Brain::new(MOB, at, 0.0, &seed, start - ai().wake)
    }

    #[test]
    fn a_shooter_runs_into_range_and_shoots_on_its_period() {
        let start = Instant::now();
        let mut brain = shooter([0.5, 85.0, 0.5], start);
        // Aggro at 13 blocks, out of its range of 12: it runs at the player first.
        let player = [(PLAYER, [13.5, 85.0, 0.5])];
        let acts = run(&mut brain, start, 5.0, &player);
        let first_move = moves(&acts)[0];
        assert!(
            (first_move.1[0] - ai().chase_speed()).abs() < 1e-3,
            "{first_move:?}"
        );
        let at = |kind: fn(&Act) -> bool| -> Vec<f32> {
            acts.iter()
                .filter(|(_, act)| kind(act))
                .map(|(t, _)| t.as_secs_f32())
                .collect()
        };
        let swings = at(|act| matches!(act, Act::Swing { .. }));
        let shots = at(|act| matches!(act, Act::Shoot { .. }));
        // A shot every 2 s once in range, each bullet leaving 0.525 s after its shot.
        assert!(swings.len() >= 2, "{acts:?}");
        assert!((swings[1] - swings[0] - 2.0).abs() < 0.05, "{swings:?}");
        for (swing, shot) in swings.iter().zip(&shots) {
            assert!((shot - swing - 0.525).abs() < 0.05, "{swings:?} {shots:?}");
        }
        // The bullet flies at 45 blocks/s from the muzzle towards the player's middle.
        let (from, velocity) = acts
            .iter()
            .find_map(|(_, act)| match act {
                Act::Shoot { from, velocity, .. } => Some((*from, *velocity)),
                _ => None,
            })
            .unwrap();
        let speed = velocity.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!((speed - 45.0).abs() < 1e-3);
        assert!((from[1] - (85.0 + ai().muzzle_height)).abs() < 1e-3);
        assert!(velocity[0] > 0.0, "towards +x: {velocity:?}");
    }

    /// The speed of `velocity` on the ground plane.
    fn ground_speed(velocity: [f32; 3]) -> f32 {
        velocity[0].hypot(velocity[2])
    }

    #[test]
    fn a_shooter_in_range_never_runs_at_a_target_that_stands_still() {
        // The owner's check of 2026-10-25: a firefly that circled its target all the time drifted
        // out of its range and ran back in, again and again.
        let start = Instant::now();
        let mut brain = shooter([0.5, 85.0, 0.5], start);
        let player = [10.5, 85.0, 0.5];
        let mut acts = Vec::new();
        for step in 1..=1500u32 {
            let now = start + TICK * step;
            acts.extend(brain.think(now, &[(PLAYER, player)], &flat()));
            // It keeps its distance, inside its range.
            let away = distance(brain.position(now), player);
            assert!((9.5..=10.5).contains(&away), "{away} at {step}");
        }
        let speeds: Vec<f32> = acts
            .iter()
            .filter_map(|act| match act {
                Act::Move { velocity, .. } => Some(ground_speed(*velocity)),
                _ => None,
            })
            .collect();
        // Never at the chase speed; both standing (stops, turns) and circling, at its walking
        // pace and, in a shot, at the shot's slower one.
        let walk = ai().chase_speed() * firefly_attack().walk_slow;
        assert!(
            speeds.iter().all(|speed| *speed <= walk + 1e-3),
            "{speeds:?}"
        );
        assert!(speeds.iter().any(|speed| (speed - walk).abs() < 1e-3));
        assert!(
            speeds
                .iter()
                .any(|speed| (speed - walk * firefly_attack().cast_slow).abs() < 1e-3)
        );
        assert!(speeds.contains(&0.0) || acts.iter().any(|act| matches!(act, Act::Turn { .. })));
        // And it shoots all the while, every 2 s.
        let shots = acts
            .iter()
            .filter(|act| matches!(act, Act::Swing { .. }))
            .count();
        assert!((29..=31).contains(&shots), "{shots}");
        // The client moves a mob along its facing (module docs): moving, it faces its
        // way, and it walks only once it told the players so (it ran at the aggro, the chase's
        // pace). It looks at its target all the while.
        let mut running = true;
        for act in &acts {
            match act {
                Act::Pace { slow, .. } => running = slow.is_none(),
                Act::Move {
                    position,
                    yaw,
                    look,
                    velocity,
                } => {
                    let bearing = yaw_to(*position, player);
                    assert!(angle_between(*look, bearing) < 1e-3, "{look} {position:?}");
                    if ground_speed(*velocity) > 0.0 {
                        let heading = velocity[0].atan2(velocity[2]);
                        assert!(angle_between(*yaw, heading) < 1e-3, "{yaw} {velocity:?}");
                        assert!(!running, "walking while told it runs");
                    }
                }
                _ => {}
            }
        }
        // It shoots on its way, as the official firefly did: it stops only to stand, a tactic it
        // picks at most every 6 s, never for a shot (the owner's check of the build that stopped
        // at each shot and set off after it: the firefly turned sideways in its shots and at
        // times showed no model after them). So some bullets leave it on the move.
        let stops = acts
            .iter()
            .filter(
                |act| matches!(act, Act::Move { velocity, .. } if ground_speed(*velocity) == 0.0),
            )
            .count();
        assert!(stops <= 11, "{stops} stops");
        let mut moving = false;
        let mut on_the_move = 0;
        for act in &acts {
            match act {
                Act::Move { velocity, .. } => moving = ground_speed(*velocity) > 0.0,
                Act::Shoot { .. } if moving => on_the_move += 1,
                _ => {}
            }
        }
        assert!(on_the_move > 0, "every bullet left a standing mob");
    }

    #[test]
    fn each_shot_slows_a_shooter_for_a_while_and_its_slows_go_out_as_they_stand() {
        // The official firefly: from each shot (`UseItemInSlot`) its ability's slow, ×0.6, for
        // 0.85 s, beside its walking slow of ×0.4; it moved at 1.63 blocks/s in it, 2.72 out of it.
        let start = Instant::now();
        let mut brain = shooter([0.5, 85.0, 0.5], start);
        let acts = run(&mut brain, start, 30.0, &[(PLAYER, [10.5, 85.0, 0.5])]);
        let firefly = firefly_attack();
        let walk = ai().chase_speed() * firefly.walk_slow;
        // The two slows as the players were last told them (the 0x0E modifiers): the aggro takes
        // the walking one off, and each change says how the other one stands.
        let (mut walking, mut casting) = (true, false);
        let mut cast_from = None;
        let mut swings = 0;
        let mut casts = 0;
        for (at, act) in &acts {
            match act {
                Act::State(MobState::Chase { .. }) => walking = false,
                Act::State(MobState::GiveUp) => {
                    assert!(!casting, "a give-up's slow beside a shot's");
                    walking = true;
                }
                Act::Pace {
                    slow,
                    casting: told,
                } => {
                    assert_eq!(*told, casting, "at {at:?}");
                    assert!(slow.is_none_or(|slow| slow == firefly.walk_slow));
                    walking = slow.is_some();
                }
                Act::Cast {
                    slow,
                    walking: told,
                } => {
                    assert_eq!(*told, walking, "at {at:?}");
                    match slow {
                        Some(slow) => {
                            assert_eq!(*slow, firefly.cast_slow);
                            assert!(!casting);
                            cast_from = Some(*at);
                            casts += 1;
                        }
                        None => {
                            let lasted = *at - cast_from.take().unwrap();
                            assert!(lasted >= firefly.cast && lasted < firefly.cast + TICK);
                        }
                    }
                    casting = slow.is_some();
                }
                Act::Swing { .. } => swings += 1,
                Act::Move { velocity, .. } => {
                    // Moving, it goes at its pace, slowed in a shot.
                    let speed = ground_speed(*velocity);
                    let pace = if casting { firefly.cast_slow } else { 1.0 };
                    if speed > 0.0 {
                        let expected = if walking { walk } else { ai().chase_speed() };
                        assert!((speed - expected * pace).abs() < 1e-3, "{speed} at {at:?}");
                    }
                }
                _ => {}
            }
        }
        assert!(swings >= 14, "{swings}");
        assert_eq!(casts, swings);
        // A give-up in a shot ends the shot's slow first.
        let mut brain = shooter([0.5, 85.0, 0.5], start);
        let fight = run(&mut brain, start, 0.2, &[(PLAYER, [10.5, 85.0, 0.5])]);
        assert!(
            fight
                .iter()
                .any(|(_, act)| matches!(act, Act::Cast { slow: Some(_), .. }))
        );
        let later = start + Duration::from_millis(200) + TICK;
        let gone = brain.think(later, &[], &flat());
        let cast_off = gone
            .iter()
            .position(|act| matches!(act, Act::Cast { slow: None, .. }));
        let give_up = gone
            .iter()
            .position(|act| matches!(act, Act::State(MobState::GiveUp)));
        assert!(cast_off.unwrap() < give_up.unwrap(), "{gone:?}");
    }

    #[test]
    fn a_shooter_keeps_its_course_a_moment_after_its_chase_begins() {
        // The real client turns a shooter's model and upper body to its target only at a
        // locomotion change it receives once its `shootattack` state is on; a firefly that circled
        // in its aggro's frame flew sideways until its next change (seen with a debugger,
        // 2026-10-25). So its first move waits engage, in range or out of it, aggro or provoked.
        for player in [[10.5, 85.0, 0.5], [13.0, 85.0, 0.5]] {
            let start = Instant::now();
            let mut brain = shooter([0.5, 85.0, 0.5], start);
            let acts = run(&mut brain, start, 3.0, &[(PLAYER, player)]);
            let chase = acts
                .iter()
                .find(|(_, act)| matches!(act, Act::State(MobState::Chase { .. })))
                .map(|(at, _)| *at)
                .unwrap();
            let first = acts
                .iter()
                .find(|(_, act)| matches!(act, Act::Move { .. } | Act::Turn { .. }))
                .map(|(at, _)| *at)
                .unwrap();
            assert!(
                first >= chase + ai().engage,
                "{player:?}: {chase:?} then {first:?}"
            );
            assert!(
                first < chase + ai().engage + TICK * 2,
                "{player:?}: {first:?}"
            );
        }
        let start = Instant::now();
        let mut brain = shooter([0.5, 85.0, 0.5], start);
        let hit = start + Duration::from_millis(400);
        assert!(brain.hurt(1.0, PLAYER, hit).unwrap().provoked);
        let mut now = hit;
        let mut first = None;
        while first.is_none() {
            now += TICK;
            let acts = brain.think(now, &[(PLAYER, [10.5, 85.0, 0.5])], &flat());
            if acts
                .iter()
                .any(|act| matches!(act, Act::Move { .. } | Act::Turn { .. }))
            {
                first = Some(now);
            }
        }
        assert!(first.unwrap() >= hit + ai().engage);
    }

    #[test]
    fn a_shooter_runs_into_range_facing_its_target_then_walks() {
        let start = Instant::now();
        let mut brain = shooter([0.5, 85.0, 0.5], start);
        // Out of range, then in: it runs at the player, then, circling or backing away, it is
        // told to walk before it walks.
        let acts = run(&mut brain, start, 6.0, &[(PLAYER, [13.5, 85.0, 0.5])]);
        let first = acts
            .iter()
            .find_map(|(_, act)| match act {
                Act::Move { yaw, velocity, .. } => Some((*yaw, *velocity)),
                _ => None,
            })
            .unwrap();
        assert!(
            (first.0 - std::f32::consts::FRAC_PI_2).abs() < 1e-3,
            "faces +x: {first:?}"
        );
        assert!((ground_speed(first.1) - ai().chase_speed()).abs() < 1e-3);
        let walk = ai().chase_speed() * firefly_attack().walk_slow;
        let mut running = true;
        for (_, act) in &acts {
            match act {
                Act::Pace { slow, .. } => running = slow.is_none(),
                Act::Move { velocity, .. } => {
                    let speed = ground_speed(*velocity);
                    if speed > walk + 1e-3 {
                        assert!(running, "running while told it walks");
                    } else if speed > 0.0 {
                        assert!(!running, "walking while told it runs");
                    }
                }
                _ => {}
            }
        }
    }

    #[test]
    fn a_near_target_is_backed_away_from_now_and_then() {
        let start = Instant::now();
        let player = [5.5, 85.0, 0.5];
        let mut backed = 0;
        let mut other = 0;
        // Many fireflies, each its own way: a pick with the target nearer than 8 backs away one
        // time in five (FACT, shooterBasic field 3); the others stand or circle.
        for n in 0..200 {
            let seed = seed().with_attack(MobAttack::Ranged(firefly_attack()));
            let mut brain = Brain::new(EntityId(MOB.0 + n), [0.5, 85.0, 0.5], 0.0, &seed, start);
            let acts = run(&mut brain, start + ai().wake, 1.0, &[(PLAYER, player)]);
            // Its first move, which it makes looking at the player: backing away, it looks behind
            // it, which the client shows as walking backwards facing the player (module docs).
            let first = acts.iter().find_map(|(_, act)| match act {
                Act::Move {
                    yaw,
                    look,
                    velocity,
                    ..
                } if ground_speed(*velocity) > 0.0 => Some((*yaw, *look, *velocity)),
                _ => None,
            });
            match first {
                Some((yaw, look, velocity)) if velocity[0] < 0.0 && velocity[2].abs() < 1e-3 => {
                    assert!((angle_between(yaw, look) - std::f32::consts::PI).abs() < 1e-3);
                    backed += 1;
                }
                _ => other += 1,
            }
        }
        // One in five of the 200 picks, give or take.
        assert!(
            (20..=60).contains(&backed),
            "backed {backed}, other {other}"
        );
    }

    #[test]
    fn a_birth_stands_on_the_ground_under_its_spot() {
        let ground = flat();
        // In the air: set down on the ground.
        assert_eq!(
            settle([0.5, 90.0, 0.5], MOB_BOUNDS, ai(), &ground),
            [0.5, 85.0, 0.5]
        );
        // In the ground: lifted out of it.
        assert_eq!(
            settle([0.5, 83.0, 0.5], MOB_BOUNDS, ai(), &ground),
            [0.5, 85.0, 0.5]
        );
        // On it: where it is.
        assert_eq!(
            settle([0.5, 85.0, 0.5], MOB_BOUNDS, ai(), &ground),
            [0.5, 85.0, 0.5]
        );
        // Deep in it: lifted out onto it all the same; too deep for any lift, where it was put.
        assert_eq!(
            settle([0.5, 30.0, 0.5], MOB_BOUNDS, ai(), &ground),
            [0.5, 85.0, 0.5]
        );
        assert_eq!(
            settle([0.5, 10.0, 0.5], MOB_BOUNDS, ai(), &ground),
            [0.5, 10.0, 0.5]
        );
        let void = Ground {
            top: 0,
            blocks: Vec::new(),
        };
        assert_eq!(
            settle([0.5, 90.0, 0.5], MOB_BOUNDS, ai(), &void),
            [0.5, 90.0, 0.5]
        );
        // A prefab's body replaces the defaults; a nonsense one does not.
        let body = seed().with_body([1.0, 2.0, 1.0], -20.0);
        assert_eq!((body.bounds, body.gravity), ([1.0, 2.0, 1.0], -20.0));
        let kept = seed().with_body([0.0, 2.0, 1.0], 5.0);
        assert_eq!((kept.bounds, kept.gravity), (MOB_BOUNDS, MOB_GRAVITY));
    }

    fn moves(acts: &[(Duration, Act)]) -> Vec<([f32; 3], [f32; 3])> {
        acts.iter()
            .filter_map(|(_, act)| match act {
                Act::Move {
                    position, velocity, ..
                } => Some((*position, *velocity)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_idle_mob_wanders_about_its_home_at_the_walking_speed() {
        let start = Instant::now();
        let home = [10.5, 85.0, 20.5];
        let mut brain = brain(home, start);
        let acts = run(&mut brain, start, 300.0, &[]);
        let moves = moves(&acts);
        assert!(moves.len() >= 20, "{} moves in five minutes", moves.len());
        for (position, velocity) in &moves {
            assert!(distance(*position, home) <= ai().wander_tether + 3.0 * ai().walk_speed * 1.4);
            assert_eq!(position[1], home[1]);
            if *velocity != [0.0; 3] {
                assert!((velocity[0].hypot(velocity[2]) - ai().walk_speed).abs() < 1e-3);
                assert_eq!(velocity[1], 0.0);
            }
        }
        // Walks get positions on the way, and some thinks only turn the mob.
        assert!(
            acts.iter()
                .any(|(_, act)| matches!(act, Act::Position { .. }))
        );
        assert!(acts.iter().any(|(_, act)| matches!(act, Act::Turn { .. })));
        assert!(
            !acts
                .iter()
                .any(|(_, act)| matches!(act, Act::Swing { .. } | Act::State(_)))
        );
    }

    #[test]
    fn a_near_player_is_chased_swung_at_and_hit() {
        let start = Instant::now();
        let mut brain = brain([0.5, 85.0, 0.5], start);
        let player = [8.5, 86.0, 0.5];
        let acts = run(&mut brain, start, 6.0, &[(PLAYER, player)]);
        assert_eq!(acts[0].1, Act::State(MobState::Chase { target: PLAYER }));
        let Act::Move { yaw, velocity, .. } = &acts[1].1 else {
            panic!("the chase starts with a move: {:?}", acts[1]);
        };
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-3, "faces +x");
        assert!((velocity[0] - ai().chase_speed()).abs() < 1e-3);
        let swings: Vec<Duration> = acts
            .iter()
            .filter(|(_, act)| {
                *act == Act::Swing {
                    target: PLAYER,
                    slot: 0,
                }
            })
            .map(|(at, _)| *at)
            .collect();
        let hits: Vec<Duration> = acts
            .iter()
            .filter(|(_, act)| {
                *act == Act::Hit {
                    target: PLAYER,
                    power: 1.0,
                }
            })
            .map(|(at, _)| *at)
            .collect();
        assert!(swings.len() >= 3, "{swings:?}");
        for pair in swings.windows(2) {
            assert!(pair[1] - pair[0] >= ai().attack_period);
        }
        for (swing, hit) in swings.iter().zip(&hits) {
            assert!(*hit - *swing >= HIT_DELAY && *hit - *swing < HIT_DELAY + TICK * 2);
        }
        // A mob that keeps swinging keeps fighting past the give-up time.
        assert_eq!(brain.target(), Some(PLAYER));
        let here = brain.position(start + Duration::from_secs(6));
        assert!(distance(here, player) <= ai().close_in);
        assert!(!brain.moving());
    }

    /// A boss with the Death Knight's sequences' shape: its basic attack (5), a strong move and a
    /// thrown one (1 each).
    fn boss(at: [f32; 3], start: Instant) -> Brain {
        let mv = |slot, weight, reach, area, delay, thrown, power| BossMove {
            slot,
            weight,
            reach,
            area,
            delay: Duration::from_millis(delay),
            thrown,
            power,
        };
        let kind = MobKind {
            attack: MobAttack::Melee,
            bounds: MOB_BOUNDS,
            gravity: MOB_GRAVITY,
            reach: Behaviour::DEFAULT.reach,
            tags: Vec::new(),
            moves: vec![
                mv(0, 5, 2.0, 3.0, 320, false, 1.0),
                mv(1, 1, 3.5, 4.5, 900, false, 2.0),
                mv(2, 1, 14.0, 3.0, 1200, true, 1.5),
            ],
        };
        let mut seed = MobSeed::new("boss", Data::builtin(), HEALTH * 12.0).with_kind(&kind);
        seed.boss = true;
        Brain::new(MOB, at, 0.0, &seed, start - ai().wake)
    }

    #[test]
    fn a_boss_makes_its_moves_by_their_weights_and_reach() {
        let start = Instant::now();
        // Close by: every move reaches; the basic attack is drawn most, each move lands with its
        // power after its delay, and the boss stands while it makes them.
        let mut brain = boss([0.5, 85.0, 0.5], start);
        let near = [1.5, 85.0, 0.5];
        let acts = run(&mut brain, start, 120.0, &[(PLAYER, near)]);
        let mut count = [0usize; 3];
        for (_, act) in &acts {
            if let Act::Swing { target, slot } = act {
                assert_eq!(*target, PLAYER);
                count[usize::from(*slot)] += 1;
            }
        }
        assert!(count[0] > count[1] + count[2], "{count:?}");
        assert!(count[1] > 0 && count[2] > 0, "{count:?}");
        let powers: Vec<f32> = acts
            .iter()
            .filter_map(|(_, act)| match act {
                Act::Hit { power, .. } => Some(*power),
                _ => None,
            })
            .collect();
        assert!(powers.contains(&1.0) && powers.contains(&2.0) && powers.contains(&1.5));
        // From afar only the thrown move reaches; it lands where the player stood.
        let mut brain = boss([0.5, 85.0, 0.5], start);
        let far = [10.5, 85.0, 0.5];
        let acts = run(&mut brain, start, 0.2, &[(PLAYER, far)]);
        assert!(acts.iter().any(|(_, act)| *act
            == Act::Swing {
                target: PLAYER,
                slot: 2
            }));
        // The player steps aside before it lands: no hit.
        let aside = [10.5, 85.0, 8.5];
        let later = run(
            &mut brain,
            start + Duration::from_millis(200),
            1.5,
            &[(PLAYER, aside)],
        );
        assert!(!later.iter().any(|(_, act)| matches!(act, Act::Hit { .. })));
    }

    #[test]
    fn a_boss_neither_wanders_nor_walks_home() {
        let start = Instant::now();
        let mut brain = boss([0.5, 85.0, 0.5], start);
        let idle = run(&mut brain, start, 20.0, &[]);
        assert!(
            !idle.iter().any(|(_, act)| matches!(act, Act::Move { .. })),
            "{idle:?}"
        );
        // A player out of every reach on a ledge: it gives up and stays where it stands.
        let ledge = [20.0, 95.0, 0.5];
        let acts = run(
            &mut brain,
            start + Duration::from_secs(20),
            30.0,
            &[(PLAYER, ledge)],
        );
        assert!(
            !acts
                .iter()
                .any(|(_, act)| *act == Act::State(MobState::GiveUp))
        );
        if acts
            .iter()
            .any(|(_, act)| *act == Act::State(MobState::Idle))
        {
            let here = brain.position(start + Duration::from_secs(50));
            let after = run(&mut brain, start + Duration::from_secs(50), 10.0, &[]);
            assert!(!after.iter().any(|(_, act)| matches!(act, Act::Move { .. })));
            assert_eq!(brain.position(start + Duration::from_secs(60)), here);
        }
    }

    #[test]
    fn a_dodged_swing_does_not_hit() {
        let start = Instant::now();
        let mut brain = brain([0.5, 85.0, 0.5], start);
        let near = [1.5, 85.0, 0.5];
        let acts = run(&mut brain, start, 0.08, &[(PLAYER, near)]);
        assert!(acts.iter().any(|(_, act)| *act
            == Act::Swing {
                target: PLAYER,
                slot: 0
            }));
        // The player steps away before the swing lands.
        let far = [5.5, 85.0, 0.5];
        let acts = run(&mut brain, start + TICK * 2, 0.4, &[(PLAYER, far)]);
        assert!(!acts.iter().any(|(_, act)| matches!(act, Act::Hit { .. })));
    }

    #[test]
    fn an_unreached_player_is_given_up_after_five_seconds_and_the_mob_walks_home() {
        let start = Instant::now();
        let home = [0.5, 85.0, 0.5];
        let mut brain = brain(home, start);
        let mut now = start;
        // The player stands on a ledge out of the mob's reach: it runs below and waits.
        let player = [6.0, 90.0, 0.5];
        let mut acts = Vec::new();
        while brain.target().is_some() || now == start {
            now += TICK;
            acts.extend(brain.think(now, &[(PLAYER, player)], &flat()));
            assert!(now - start < Duration::from_secs(7));
        }
        let gave_up = now - start;
        assert!(
            gave_up >= ai().give_up && gave_up < ai().give_up + TICK * 3,
            "{gave_up:?}"
        );
        assert!(!acts.iter().any(|act| matches!(act, Act::Swing { .. })));
        assert!(acts.contains(&Act::State(MobState::GiveUp)));
        // Home it goes at the walking speed, ignoring a player right beside it, and stands there.
        let beside = brain.position(now);
        let way = run(&mut brain, now, 1.0, &[(PLAYER, beside)]);
        assert!(
            !way.iter().any(|(_, act)| matches!(
                act,
                Act::Swing { .. } | Act::State(MobState::Chase { .. })
            ))
        );
        let back = run(&mut brain, now + Duration::from_secs(1), 25.0, &[]);
        let moves = moves(&back);
        let stop = moves.iter().find(|(_, velocity)| *velocity == [0.0; 3]);
        assert_eq!(stop, Some(&(home, [0.0; 3])));
        assert!(
            back.iter()
                .any(|(_, act)| *act == Act::State(MobState::Idle))
        );
        assert!(!back.iter().any(|(_, act)| matches!(act, Act::Swing { .. })));
    }

    #[test]
    fn hits_provoke_a_mob_wear_it_down_and_kill_it() {
        let start = Instant::now();
        let mut brain = brain([0.5, 85.0, 0.5], start);
        let far = [20.5, 85.0, 0.5];
        assert!(run(&mut brain, start, 1.0, &[(PLAYER, far)]).is_empty());
        let now = start + Duration::from_secs(1);
        let first = brain.hurt(400.0, PLAYER, now).unwrap();
        assert_eq!(
            first,
            Hurt {
                health: 700.0,
                died: false,
                provoked: true
            }
        );
        assert_eq!(brain.target(), Some(PLAYER));
        let acts = brain.think(now + TICK, &[(PLAYER, far)], &flat());
        assert!(matches!(acts[..], [Act::Move { .. }]), "{acts:?}");
        assert!(!brain.hurt(400.0, PLAYER, now + TICK).unwrap().provoked);
        let last = brain.hurt(400.0, PLAYER, now + TICK * 2).unwrap();
        assert!(last.died && last.health == 0.0);
        assert!(brain.dead() && !brain.moving());
        assert_eq!(brain.hurt(1.0, PLAYER, now + TICK * 3), None);
        assert!(
            brain
                .think(now + TICK * 4, &[(PLAYER, far)], &flat())
                .is_empty()
        );
    }

    #[test]
    fn a_hurt_mob_that_gave_up_is_whole_again_at_home() {
        let start = Instant::now();
        let home = [0.5, 85.0, 0.5];
        let mut brain = brain(home, start);
        brain.hurt(100.0, PLAYER, start).unwrap();
        // The attacker is gone: the mob gives up at once and walks the few steps it made home.
        let acts = run(&mut brain, start, 10.0, &[]);
        assert!(acts.contains(&(TICK, Act::State(MobState::GiveUp))));
        assert!(
            acts.iter()
                .any(|(_, act)| *act == Act::Healed { health: HEALTH })
        );
        assert_eq!(brain.health(), HEALTH);
    }

    #[test]
    fn a_late_tick_does_not_let_a_returning_mob_walk_past_home() {
        let start = Instant::now();
        let home = [0.5, 85.0, 0.5];
        let mut brain = brain(home, start);
        // It runs at a player for 0.3 s (2 blocks), the player goes, and it walks back...
        brain.think(start + TICK, &[(PLAYER, [8.5, 85.0, 0.5])], &flat());
        let gone = start + TICK + Duration::from_millis(300);
        let acts = brain.think(gone, &[], &flat());
        assert!(acts.contains(&Act::State(MobState::GiveUp)), "{acts:?}");
        // ...and the host's thread stalls past the moment it gets home.
        let late = gone + Duration::from_secs(3);
        let acts = brain.think(late, &[], &flat());
        assert!(acts.contains(&Act::State(MobState::Idle)), "{acts:?}");
        assert_eq!(brain.position(late), home);
        assert!(!brain.moving());
    }

    #[test]
    fn mobs_wander_their_own_ways() {
        let start = Instant::now();
        let first = |entity: EntityId| {
            let mut brain = Brain::new(entity, [0.5, 85.0, 0.5], 0.0, &seed(), start);
            run(&mut brain, start, 30.0, &[])
                .into_iter()
                .find_map(|(at, act)| matches!(act, Act::Move { .. }).then_some((at, act)))
        };
        assert_ne!(first(MOB), first(EntityId(MOB.0 + 2)));
        assert_eq!(first(MOB), first(MOB));
    }

    // ----- docs/abilities-plan.md step 5: stuns and roots -----

    /// The times of `brain`'s swings and hits on `PLAYER` in `acts`.
    fn swings_and_hits(acts: &[(Duration, Act)]) -> (Vec<Duration>, Vec<Duration>) {
        let at = |wanted: &Act| {
            acts.iter()
                .filter(|(_, act)| act == wanted)
                .map(|(at, _)| *at)
                .collect::<Vec<_>>()
        };
        (
            at(&Act::Swing {
                target: PLAYER,
                slot: 0,
            }),
            at(&Act::Hit {
                target: PLAYER,
                power: 1.0,
            }),
        )
    }

    /// `at` rounded up to a whole tick, when a think first sees it.
    fn on_tick(at: Duration) -> Duration {
        let tick = TICK.as_millis();
        Duration::from_millis(u64::try_from(at.as_millis().div_ceil(tick) * tick).unwrap())
    }

    /// The velocities `acts` set off with.
    fn courses(acts: &[(Duration, Act)]) -> Vec<[f32; 3]> {
        acts.iter()
            .filter_map(|(_, act)| match act {
                Act::Move { velocity, .. } => Some(*velocity),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_stun_holds_a_mobs_next_swing_and_the_swing_on_its_way_so_they_resume_where_they_stood() {
        let start = Instant::now();
        let mut brain = brain([0.5, 85.0, 0.5], start);
        // A player within reach: the mob swings at its first think.
        let near = [(PLAYER, [1.5, 85.0, 0.5])];
        let (swings, hits) = swings_and_hits(&run(&mut brain, start, 0.12, &near));
        assert_eq!(swings, [TICK]);
        assert!(hits.is_empty());
        // Stunned 0.12 s after the swing, 0.2 s before its hit would land, for 2 s.
        let stunned = start + Duration::from_millis(160);
        brain.stun(stunned);
        assert!(brain.stunned());
        let during = run(&mut brain, stunned, 2.0, &near);
        assert!(during.is_empty(), "{during:?}");
        brain.release_stun();
        // Its first think after the stun takes its mind up 2.04 s after it stood: the hit lands
        // 0.2 s later, and the next swing comes the rest of its period later.
        let after = start + Duration::from_millis(2_160);
        let acts = run(&mut brain, after, 3.0, &near);
        let (swings, hits) = swings_and_hits(&acts);
        let resumed = Duration::from_millis(2_040);
        let hit = TICK + HIT_DELAY + resumed;
        let swing = TICK + ai().attack_period + resumed;
        assert_eq!(
            hits.first().map(|at| after - start + *at),
            Some(on_tick(hit)),
            "{acts:?}"
        );
        assert_eq!(
            swings.first().map(|at| after - start + *at),
            Some(on_tick(swing)),
            "{acts:?}"
        );
    }

    #[test]
    fn a_stun_holds_a_shooters_bullet_and_its_shots_slow_so_they_resume_where_they_stood() {
        let start = Instant::now();
        let mut brain = shooter([0.5, 85.0, 0.5], start);
        let player = [(PLAYER, [10.5, 85.0, 0.5])];
        // It shoots at the player in its range: the shot, its slow on, its bullet on its way.
        let mut shot = None;
        for step in 1..=125u32 {
            let now = start + TICK * step;
            if brain
                .think(now, &player, &flat())
                .iter()
                .any(|act| matches!(act, Act::Swing { .. }))
            {
                shot = Some(TICK * step);
                break;
            }
        }
        let shot = shot.expect("a shot within 5 s");
        // Stunned 0.2 s into its wind-up of 0.525 s, for 1.6 s.
        let before = run(&mut brain, start + shot, 0.2, &player);
        assert!(
            !before
                .iter()
                .any(|(_, act)| matches!(act, Act::Shoot { .. })),
            "{before:?}"
        );
        let stunned = start + shot + Duration::from_millis(200);
        brain.stun(stunned);
        let during = run(&mut brain, stunned, 1.6, &player);
        assert!(
            !during.iter().any(|(_, act)| matches!(
                act,
                Act::Shoot { .. } | Act::Swing { .. } | Act::Cast { .. } | Act::Turn { .. }
            )),
            "{during:?}"
        );
        brain.release_stun();
        // Its first think after the stun takes its mind up 1.64 s after it stood: the bullet leaves
        // 0.525 s after its shot and the shot's slow goes 0.85 s after it, each that much later.
        let from = stunned + Duration::from_millis(1_600);
        let after = run(&mut brain, from, 1.5, &player);
        let first = |wanted: fn(&Act) -> bool| {
            after
                .iter()
                .find(|(_, act)| wanted(act))
                .map(|(at, _)| from - start + *at)
        };
        let paused = Duration::from_millis(1_640);
        let ranged = firefly_attack();
        assert_eq!(
            first(|act| matches!(act, Act::Shoot { .. })),
            Some(on_tick(shot + ranged.wind_up + paused)),
            "{after:?}"
        );
        assert_eq!(
            first(|act| matches!(act, Act::Cast { slow: None, .. })),
            Some(on_tick(shot + ranged.cast + paused)),
            "{after:?}"
        );
        // No new shot before its period, moved on as well, is over.
        assert!(
            !after
                .iter()
                .any(|(_, act)| matches!(act, Act::Swing { .. })),
            "{after:?}"
        );
    }

    #[test]
    fn a_stunned_mob_stops_whatever_its_mods_and_takes_its_course_up_again_after() {
        let start = Instant::now();
        let mut brain = brain([0.5, 85.0, 0.5], start);
        // Chasing a far player along +x.
        let far = [(PLAYER, [12.5, 85.0, 0.5])];
        run(&mut brain, start, 0.08, &far);
        assert!(brain.moving());
        let stunned = start + Duration::from_millis(80);
        brain.stun(stunned);
        let during = run(&mut brain, stunned, 1.0, &far);
        // One stop where it stands, and nothing more.
        assert_eq!(courses(&during), [[0.0; 3]], "{during:?}");
        let here = brain.position(stunned + Duration::from_millis(40));
        assert_eq!(brain.position(stunned + Duration::from_secs(1)), here);
        brain.release_stun();
        let after = run(&mut brain, stunned + Duration::from_secs(1), 0.04, &far);
        let [velocity] = courses(&after)[..] else {
            panic!("{after:?}");
        };
        assert!(
            (velocity[0] - ai().chase_speed()).abs() < 1e-3,
            "{velocity:?}"
        );
    }

    #[test]
    fn a_rooted_mob_stops_once_heads_nowhere_and_walks_the_course_it_meant_after() {
        let start = Instant::now();
        let mut brain = brain([0.5, 85.0, 0.5], start);
        let mut far = [(PLAYER, [12.5, 85.0, 0.5])];
        run(&mut brain, start, 0.08, &far);
        brain.set_speed_factor(0.0);
        // Its target steps aside while it is rooted: it neither moves nor heads anew.
        far[0].1 = [12.5, 85.0, 6.5];
        let during = run(&mut brain, start + Duration::from_millis(80), 1.0, &far);
        assert_eq!(courses(&during), [[0.0; 3]], "{during:?}");
        assert!(!brain.moving());
        brain.set_speed_factor(1.0);
        let after = run(&mut brain, start + Duration::from_millis(1_080), 0.04, &far);
        let velocity = courses(&after)[0];
        assert!(
            (velocity[0].hypot(velocity[2]) - ai().chase_speed()).abs() < 1e-3,
            "{after:?}"
        );
    }
}
