//! Combat: players' strikes on mobs and, in a PvP world, on each other, mobs' hits on players,
//! players' deaths and respawns, and the players' health coming back.
//!
//! A player's attacks reach [`crate::Registry::strike`] as [`Strike`]s. The registry decides every
//! hit itself, as the official server did: no client message names the mob. A hit takes what the
//! formula gives, makes the mob chase the attacker and kills it at 0; the mob goes away
//! `remove_after_death_ms` later (data/tuning.yaml's `combat`). With PvP on
//! ([`crate::Registry::set_pvp`]) the other players the attacker sees are hit too, with the
//! victim's stats. A mob's swing costs a player `mob_hit_share` of its maximum, and a hurt player
//! gets `regen_share` back every `regen_period`.
//!
//! A hit that would leave a player below 1 leaves it at 1 when the death save allows it, every
//! player alike: at least half of its most before the hit, or 10 s since its last save (FACT
//! `FUN_1408c2750`). Else it kills it ([`crate::WorldEvent::PlayerDied`] after its
//! [`crate::WorldEvent::PlayerHurt`]). A dead player is out of the fight: nothing sees, hits or
//! heals it, and it strikes nothing. `respawn_delay` later it may respawn
//! ([`crate::WorldEvent::RespawnAllowed`], to it alone), and [`crate::Registry::respawn`] brings it
//! back at the world's spawn with full health. The order follows the PS4 server stub's death
//! capture (docs/research/ps4-stub.md section 4). With deaths off
//! ([`crate::Registry::set_player_death`]) such a hit is a [`crate::WorldEvent::Knockout`] instead.
//!
//! A player's hit is the client's own formula ([`damage_dealt`], [`damage_taken`]): the ability's
//! `DamageInfo` from the install and both sides' stats, a Shadow Tower member's outgoing factor
//! times its class bonus ([`crate::pads::Pads::class_bonus`]). A strike whose ability has no known
//! damage hits as [`unknown_attack`]. A mob's stats are its seed's
//! ([`crate::mobs::MobSeed::stats`]). An effect's mods count in a player's hits; on a mob they go
//! to its sheet ([`crate::mobs::sheet`]) and change no hit.
//!
//! Every hit on a mob or a player then takes the target's side (`instance/hits.rs`): the
//! modifiers, the target's shields in id order, then its health and events. The engine's hits, an
//! effect's, a bullet's or an explosion's, differ in three ways: damage type 4 takes the caster's
//! class's preferred type ([`class_preferred`]), so a mob's type-4 hit lands nothing; a hit that
//! takes nothing tells only the attacker's player ([`crate::WorldEvent::NothingDealt`]) and
//! provokes no one; and they roll the instance's dice, not the registry's. Strikes and mobs'
//! swings and bullets keep today's path: type 4 as it is, and a hit of 0 lands as a hit. A double
//! hit lands as two hits. A hit that takes 1 or more from a player opens its hit window, in which
//! nothing lands on it for tuning.yaml's `combat.hit_window_ms`; mobs have none
//! (`instance/hits.rs`). A mob's hit on a player who lives on pushes it by the exe's formula, on
//! from the player's own velocity ([`knockback`]; none on a save, OBSERVED); no hit pushes a mob
//! (a pull moves one, [`crate::effects`]), nor a player's hit in a PvP world (ours).
//!
//! The dice for critical and double hits are xorshift64s with a fixed seed, one per registry and
//! one per instance, so the same hits roll the same way in every run.
//!
//! Research: docs/research/s8-combat.md.

use trove_content::tables::DamageInfo;

use crate::ability_entities::Target;
use crate::ability_entities::sweep::Body;
use crate::data::Combat;
use crate::events::{EntityId, Outgoing};
use crate::mobs;

mod hit;
mod melee;

pub use hit::{
    CRITICAL_HIT_CHANCE, CRITICAL_HIT_DAMAGE, CombatStats, DARK, DOUBLE_HIT_CHANCE, Dealt,
    INCOMING_DAMAGE, LIGHT, NO_DAMAGE_FACTORS, OUTGOING_DAMAGE, PHYSICAL_DAMAGE, SPELL_DAMAGE,
    STABILITY, damage_dealt, damage_taken, knockback, light_factor,
};
// docs/abilities-plan.md step 5: damage type 4.
pub use hit::{CLASS_PREFERRED, PreferredType, class_preferred};
pub(crate) use melee::bound;
pub(crate) use melee::rotate;
pub(crate) use melee::segment_segment;
pub use melee::{Anchor, HAND_REACH, MAX_ANCHORS, MeleeReach, Sweep, TARGET_RADIUS};

/// The attack of a strike of `kind` whose ability troved knows no damage of (a puppet's, or an
/// ability whose attack hurts through a part troved does not read): `combat`'s `player_damage`
/// flat plus the attacker's physical damage, its `ability_factor` times both for a class ability,
/// critical at the attacker's chance with the knight's multiplier 1. Ours.
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn unknown_attack(kind: HitKind, combat: &Combat) -> DamageInfo {
    let factor = kind.factor(combat);
    DamageInfo {
        flat: (combat.player_damage * factor) as i64,
        damage_type: 0,
        factor: factor as f32,
        critical: 1.0,
        ..DamageInfo::DEFAULT
    }
}

/// A player's swing hits targets this near on the ground plane, this far above or below, and
/// within this angle of its facing or this near at any angle (INFERRED from the hits of S1,
/// s8-combat section 8.4). Since 2026-10-27 the rule of a swing whose ability has no melee volume
/// in the install ([`Strike::Swing`]); one that has swings it ([`Strike::Melee`], [`MeleeReach`]),
/// which keeps the arc, the close range and the height for a shape on a bone.
pub const SWING_REACH: f32 = 3.0;
/// See [`SWING_REACH`].
pub const SWING_HEIGHT: f32 = 2.0;
/// See [`SWING_REACH`].
pub const SWING_ARC: f32 = std::f32::consts::FRAC_PI_3;
/// See [`SWING_REACH`].
pub const SWING_CLOSE: f32 = 1.0;

/// A class ability hits every target this near, at any angle; ours.
pub const ABILITY_REACH: f32 = 5.0;

/// A shot flies this far, and hits a target whose axis passes this near its line, in blocks; ours
/// (ice shards flew 170 blocks/s for 0.17 s, s8-combat section 3.4; a mob's hitbox is 0.5 wide).
pub const SHOT_RANGE: f32 = 30.0;
/// See [`SHOT_RANGE`].
pub const SHOT_RADIUS: f32 = 0.9;
/// A target's body, from its feet up, in blocks; ours (a mob's hitbox half-height is 1.5,
/// s7-spawn-and-chat section 3.4).
pub const MOB_HEIGHT: f32 = 2.5;
/// A shot whose origin lies farther than this from where the registry has its shooter is refused,
/// in blocks; ours (the client sends the origin, a hand's height above its feet).
pub const SHOT_ORIGIN_SLACK: f32 = 4.0;

/// Why a respawn was refused ([`crate::Registry::respawn`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RespawnRefusal {
    /// The session is in no world.
    #[error("the player is in no world")]
    NotInWorld,
    /// The player is alive.
    #[error("the player is alive")]
    Alive,
    /// The player died less than its `respawn_delay` ago (the client's death screen waits for
    /// the server's word, FACT, docs/research/ps4-stub.md section 4).
    #[error("the player died too recently to respawn")]
    TooSoon,
}

/// The dice's seed (module docs); ours.
const DICE_SEED: u64 = 0x2545_F491_4F6C_DD1D;

/// A player's attack (module docs).
#[derive(Debug, Clone, PartialEq)]
pub enum Strike {
    /// A swing of a held basic attack, facing `yaw` (troved: the last `SetInput`'s; `None` before
    /// one came).
    Swing {
        /// The attacker's facing, in radians (0 faces +z, growing towards +x).
        yaw: Option<f32>,
    },
    /// A class ability: every target near.
    Ability,
    /// A swing or a class ability whose ability has a melee volume ([`MeleeReach`], from the
    /// install), facing `yaw` as [`Strike::Swing`]'s.
    Melee {
        /// The attacker's facing, in radians.
        yaw: Option<f32>,
        /// What it reaches.
        reach: MeleeReach,
        /// Whether it is a class ability's rather than a basic attack's swing.
        ability: bool,
    },
    /// A shot from `origin` along `direction`.
    Shot {
        /// Where the shot starts.
        origin: [f32; 3],
        /// Which way it flies (any length but 0).
        direction: [f32; 3],
    },
}

/// An engine-run melee's own hit, its 0x6C's f0, and its item's 0x82 slot type, which a held hit
/// override of that slot type replaces for one strike (knight steps KN1 and KN2,
/// [`crate::Registry::strike_with`]), and its item's tags, which its hits carry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EngineMelee<'a> {
    /// Its hit.
    pub hit: &'a trove_content::tables::DamageParameters,
    /// Its item's slot type, `None` without one.
    pub slot_type: Option<i64>,
    /// Its item's 0xD4 tags, the 0x6C's own item's and not a picker's (INFERRED; the Lunar
    /// Lancer's design D27), which its holder's 0x12C f16 and f30 read.
    pub tags: &'a [String],
}

/// What hit, in an event about a hit ([`crate::WorldEvent::MobHit`],
/// [`crate::WorldEvent::PlayerHurt`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    /// A mob's swing at a player.
    Mob,
    /// A player's swing of a held basic attack.
    Swing,
    /// A player's class ability.
    Ability,
    /// A player's shot.
    Shot,
    /// A trap's, or another effect's on a player, cast by no one ([`crate::traps`]).
    Trap,
}

impl HitKind {
    /// The kind of `strike`'s hits.
    pub fn of(strike: &Strike) -> Self {
        match strike {
            Strike::Swing { .. } | Strike::Melee { ability: false, .. } => Self::Swing,
            Strike::Ability | Strike::Melee { ability: true, .. } => Self::Ability,
            Strike::Shot { .. } => Self::Shot,
        }
    }

    /// How much harder than a swing it hits (`combat`'s `ability_factor` for an ability).
    pub fn factor(self, combat: &Combat) -> f64 {
        match self {
            Self::Ability => combat.ability_factor,
            Self::Mob | Self::Swing | Self::Shot | Self::Trap => 1.0,
        }
    }
}

// ----- docs/abilities-plan.md step 5: the effect form of a hit -----

/// How a hit's `DamageReceived` names it, beside what hit ([`HitKind`]): what troved needs to
/// tell an effect's hit from a strike's (docs/research/abilities-icemage.md section 3.8), in
/// [`crate::WorldEvent::MobHit`] and [`crate::WorldEvent::PlayerHurt`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HitForm {
    /// A strike's, or a mob's swing or bullet: the forms troved writes by the kind, (1, A, A, 0)
    /// for a swing or an ability and (0, P, P, 0) for a shot or a mob's hit (OBSERVED, s8-combat
    /// section 4.2; the note's section 3.8).
    #[default]
    Direct,
    /// A damage over time's (0x138) start hit, tick or end hit: `DamageReceived (0, A, +0x38,
    /// flags)`. FACT, the 0x138 path `FUN_1406699a0` sets the hit's `DamageParameters` f21 to
    /// "the attacker is the holder" and its f18 (the record's flags, rec+0x80) `|= 1`; f21 puts
    /// the attacker in the record's +0x38, and with +0x38 at 0 `FUN_1408bfb90` sends the target
    /// `SetHitInvincibility (uint 2)` (OBSERVED (0, P, 0, 1) 61 times, each with
    /// `SetHitInvincibility` on its target). A spike's hit takes it too, its +0x38 the player
    /// itself and its flags 0 ([`crate::traps`]).
    Effect {
        /// Whether +0x38 names the holder: on an effect its caster holds itself, or one cast by no
        /// one (OBSERVED S1: (0, 0, H, 1) on the bloom its death killed).
        names_holder: bool,
        /// The 4th parameter, the record's flags: the hit's f18 with the effect path's 1 or'd
        /// in (OBSERVED 1 in the ice mage's 61, and 3 in the `damage_shield` mob affix's, the
        /// note's sections 3.8 and 4.4).
        flags: i64,
    },
}

/// What a strike did ([`crate::Registry::strike`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StrikeOutcome {
    /// How many mobs and players it hit, no chest counted.
    pub hits: usize,
    /// The hits for every player of the world: [`crate::WorldEvent::MobHit`] per mob hit and the
    /// kills' [`crate::WorldEvent::ExperienceGained`], then [`crate::WorldEvent::PlayerHurt`] (and
    /// [`crate::WorldEvent::PlayerDied`]) per player hit, then [`crate::WorldEvent::PropHit`] per
    /// dungeon chest hit, then [`crate::WorldEvent::MobPartsLost`] per mob that lost parts; then a
    /// level up's restat and a broken chest's loot.
    pub events: Vec<Outgoing>,
}

/// Whether a swing from `at` facing `yaw` hits a target at `target` (module docs). Without a
/// facing, it hits what is within [`SWING_CLOSE`] and twice that at any angle.
pub(crate) fn swing_hits(at: [f32; 3], yaw: Option<f32>, target: [f32; 3]) -> bool {
    let away = mobs::distance(at, target);
    if away > SWING_REACH || (target[1] - at[1]).abs() > SWING_HEIGHT {
        return false;
    }
    match yaw {
        Some(yaw) => {
            away <= SWING_CLOSE || mobs::angle_between(mobs::yaw_to(at, target), yaw) <= SWING_ARC
        }
        None => away <= 2.0 * SWING_CLOSE,
    }
}

/// Whether `strike`, made from feet at `at`, reaches `target`, a mob's or a player's body, a
/// compound's by its shapes ([`Target::reached`]); a shot reaches nothing here ([`shot_hits`]).
pub(crate) fn strike_reaches(strike: &Strike, at: [f32; 3], target: &Target) -> bool {
    match strike {
        Strike::Swing { yaw } => swing_hits(at, *yaw, target.feet),
        Strike::Ability => ability_hits(at, target.feet),
        Strike::Melee { yaw, reach, .. } => target.reached(reach, at, *yaw),
        Strike::Shot { .. } => false,
    }
}

/// Whether a class ability used at `at` reaches a target at `target`.
pub(crate) fn ability_hits(at: [f32; 3], target: [f32; 3]) -> bool {
    mobs::distance(at, target) <= ABILITY_REACH && (target[1] - at[1]).abs() <= SWING_HEIGHT + 1.0
}

/// The first of `targets` a shot from `origin` along `direction` hits within [`SHOT_RANGE`], if
/// any, and how far along the line: the line passes within [`SHOT_RADIUS`] of the target's axis
/// between its feet and [`MOB_HEIGHT`], or of a shape of a compound body ([`Target::cores`]).
pub(crate) fn shot_hits(
    origin: [f32; 3],
    direction: [f32; 3],
    targets: impl Iterator<Item = Target>,
) -> Option<(f32, EntityId)> {
    let [dx, dy, dz] = direction;
    let length = (dx * dx + dy * dy + dz * dz).sqrt();
    if !length.is_finite() || length < f32::EPSILON || origin.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let unit = [dx / length, dy / length, dz / length];
    let end = [0, 1, 2].map(|k| origin[k] + unit[k] * SHOT_RANGE);
    let mut best: Option<(f32, EntityId)> = None;
    for target in targets {
        let compound = target.body.as_ref().is_some_and(Body::is_compound);
        let along = if compound {
            let met = target.cores().filter_map(|core| {
                let (s, _) = melee::closest(origin, end, core.from, core.to);
                let near = melee::segment_segment(origin, end, core.from, core.to);
                (near <= core.radius + SHOT_RADIUS).then_some(s * SHOT_RANGE)
            });
            met.min_by(f32::total_cmp)
        } else {
            column_hit(origin, unit, target.feet)
        };
        if let Some(t) = along
            && best.is_none_or(|(nearest, _)| t < nearest)
        {
            best = Some((t, target.entity));
        }
    }
    best
}

/// How far along the line from `origin` along `unit` a shot meets the column on `feet`
/// ([`shot_hits`]), if it does.
fn column_hit(origin: [f32; 3], unit: [f32; 3], feet: [f32; 3]) -> Option<f32> {
    // Along the line, the point nearest the target's axis on the ground plane.
    let along = (feet[0] - origin[0]) * unit[0] + (feet[2] - origin[2]) * unit[2];
    let flat = unit[0].hypot(unit[2]);
    let t = if flat > f32::EPSILON {
        (along / (flat * flat)).clamp(0.0, SHOT_RANGE)
    } else {
        0.0
    };
    let point = [0, 1, 2].map(|k| origin[k] + unit[k] * t);
    let near = mobs::distance(point, feet) <= SHOT_RADIUS;
    let level = point[1] >= feet[1] - SHOT_RADIUS && point[1] <= feet[1] + MOB_HEIGHT;
    (near && level).then_some(t)
}

/// The dice for critical hits (module docs).
#[derive(Debug, Clone)]
pub(crate) struct Dice(u64);

impl Default for Dice {
    fn default() -> Self {
        Self(DICE_SEED)
    }
}

impl Dice {
    /// Dice whose next [`Dice::unit`] falls within 0.005 of `unit`, for a forced draw in a test.
    #[cfg(test)]
    pub(crate) fn landing_at(unit: f32) -> Self {
        (1u64..)
            .map(|seed| Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)))
            .find(|dice| (dice.clone().unit() - unit).abs() < 0.005)
            .expect("a seed lands anywhere")
    }

    /// A number for the dice (xorshift64).
    pub(crate) fn roll(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// A number in `[0, 1)` for a hit's rolls ([`damage_dealt`]): the top 24 bits of the next
    /// roll.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn unit(&mut self) -> f32 {
        (self.roll() >> 40) as f32 / (1u64 << 24) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swings_reach_what_the_attacker_faces_and_what_stands_close() {
        let at = [0.0, 85.0, 0.0];
        let east = std::f32::consts::FRAC_PI_2;
        // Faced, within reach and height.
        assert!(swing_hits(at, Some(east), [2.5, 85.0, 0.0]));
        assert!(!swing_hits(at, Some(east), [3.5, 85.0, 0.0]), "too far");
        assert!(!swing_hits(at, Some(east), [2.0, 87.5, 0.0]), "too high");
        // Behind the attacker only when it stands close.
        assert!(!swing_hits(at, Some(east), [-2.0, 85.0, 0.0]));
        assert!(swing_hits(at, Some(east), [-0.9, 85.0, 0.0]));
        // Without a facing, twice the close range all round.
        assert!(swing_hits(at, None, [-1.9, 85.0, 0.0]));
        assert!(!swing_hits(at, None, [-2.1, 85.0, 0.0]));
        assert!(ability_hits(at, [-4.5, 87.5, 0.0]));
        assert!(!ability_hits(at, [5.5, 85.0, 0.0]));
    }

    #[test]
    fn a_shot_hits_the_nearest_target_along_its_line() {
        use crate::ability_entities::sweep::{Part, Shape};
        let target = |entity, feet, body| Target {
            entity: EntityId(entity),
            feet,
            yaw: 0.0,
            scale: 1.0,
            hostile: true,
            body,
        };
        let (near, far) = (EntityId(2), EntityId(3));
        let targets = [
            target(3, [10.5, 85.0, 0.0], None),
            target(2, [4.5, 85.0, 0.3], None),
        ];
        let shot = |direction| shot_hits([0.0, 86.5, 0.0], direction, targets.clone().into_iter());
        let (along, hit) = shot([1.0, 0.0, 0.0]).unwrap();
        assert_eq!(hit, near);
        assert!((along - 4.5).abs() < 1e-4, "{along}");
        assert_eq!(shot([-1.0, 0.0, 0.0]), None, "behind the shooter");
        assert_eq!(shot([0.0, 0.0, 0.0]), None, "no direction");
        let nan = shot_hits(
            [f32::NAN, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            targets.clone().into_iter(),
        );
        assert_eq!(nan, None);
        // A compound's ball of radius 1, 5 above its feet: met there, above the column.
        let ball = Part {
            bone: "head".into(),
            pose: trove_content::tables::SwingSample {
                time: 0.0,
                position: [0.0, 5.0, 0.0],
                orientation: [0.0, 0.0, 0.0, 1.0],
            },
            offset: [0.0; 3],
            half: [0.0; 3],
            radius: 1.0,
        };
        let shape = Shape::Compound(vec![ball].into());
        let body = Body { shape, ..Body::MOB };
        let high = [target(4, [6.0, 85.0, 0.0], Some(body)), targets[0].clone()];
        let at = |y: f32| shot_hits([0.0, y, 0.0], [1.0, 0.0, 0.0], high.clone().into_iter());
        assert_eq!(at(90.5).map(|(_, hit)| hit), Some(EntityId(4)));
        assert_eq!(
            at(91.95),
            None,
            "1.95 over its centre, past the ball and the shot's radius"
        );
        assert_eq!(at(86.5).map(|(_, hit)| hit), Some(far), "under the ball");
    }

    #[test]
    fn the_dice_roll_the_same_way_every_run() {
        let rolls = |dice: &mut Dice| (0..64).map(|_| dice.roll()).collect::<Vec<u64>>();
        let first = rolls(&mut Dice::default());
        assert_eq!(first, rolls(&mut Dice::default()));
        // Numbers in [0, 1), about a fifth of them at most 0.2.
        let mut dice = Dice::default();
        let units: Vec<f32> = (0..1000).map(|_| dice.unit()).collect();
        assert!(units.iter().all(|u| (0.0..1.0).contains(u)));
        let low = units.iter().filter(|u| **u <= 0.2).count();
        assert!((150..=250).contains(&low), "{low}");
    }
}
