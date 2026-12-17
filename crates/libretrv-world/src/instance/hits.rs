//! The target's side of every hit and heal, and the effects' hits ([`crate::combat`]).
//!
//! [`Sim::land`] lands one hit on anything with vitals, a mob, a player or a dungeon chest, and the
//! target's kind picks the tail; [`Rolls`] says whose dice roll its critical and double hits. The
//! damage is the dealer's ([`Dealer::deals`]): the formula's two halves, then each landing through
//! the target's shields, then its health and its events. A mob lives while its health is above 0; a
//! player lives at 1 or more, and [`Sim::wound`] is the only maker of its hurt, death save, death
//! or knock-out. A dealer is on one of two paths ([`HitPath`]), the engine's or today's. The
//! sources of the rules:
//! - A hit that takes 1 or more from a player opens its hit window of `combat.hit_window_ms` (FACT
//!   `FUN_1408bfb90`: the target's +0x590 until now + +0x2a8; OBSERVED 103-463 capture: no two
//!   effect hits on the player 0.324 s or less apart, 19 of 19); mobs and familiars have none
//!   (OBSERVED: hits on the Titans 0.04 s apart, 221 times, and on a familiar every 0.12 s); a held
//!   0x17A does the same for its holder (FACT: its bits go in +0x590).
//! - Its f16 goes on the target after the hit (INFERRED: the order inside `FUN_1408bfb90` was not
//!   read); its f20 on the hit's owner after its f16 (FACT `FUN_140765e60`; at an effect's hit
//!   INFERRED), not at a block (INFERRED from the exe's team check), once however many it lands on
//!   (ours; the official server touched it once a hit frame, OBSERVED).
//! - A hit override (0x276) swaps a whole strike, resolved once ([`Sim::hit_override`]; INFERRED
//!   from the exe's queued removal, `FUN_1408c4f70`); a damage share (0x32C) moves a part of each
//!   landing to its caster ([`Sim::share_out`]; FACT `FUN_14069ae20`, the window ours).
//! - A damage reflect (0x2A0) its target holds deals each landing's share back to the attacker
//!   ([`Sim::reflect`]; FACT `FUN_140733eb0`, its order after the target's hurt INFERRED).
//! - A heal ([`Sim::heal`]) raises anything with vitals up to its most (FACT `FUN_140765970`, role
//!   0 only); the triggers of a player's chain's entities hear its landings ([`Heard`]; INFERRED).
//! - A mob's death tail ([`Sim::mob_dies`]) records one [`MobDeath`], its killer the dealer's
//!   player whatever stands between them (a minion's, an ally's or a summon's owner), and grants
//!   nothing itself: the registry settles each death once after the strike, the tick or the ability
//!   input that made it (`Registry::settle_deaths`): the kill experience of the killer and of each
//!   player near, then each looter's own roll. A thrown piñata's death is its breaker's kill alone,
//!   and its loot is its own (`Registry::drop_broken_pinatas`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    CRIT_ON_TAGS_COMPONENT, DamageInfo, DamageParameters, EffectDetail, HealingParameters,
    HitClamp, SAVE_BLOCK_COMPONENT,
};
use tracing::debug;

use super::{Death, Health, Sim};
use crate::ability_entities::{DEATH_LINGER, root_of};
use crate::class::ClassId;
use crate::combat::{
    CLASS_PREFERRED, CombatStats, Dealt, Dice, HitForm, HitKind, OUTGOING_DAMAGE, PreferredType,
    STABILITY, class_preferred, damage_dealt, damage_taken, knockback,
};
use crate::content::WorldContent;
use crate::converters::MINIGAME_WORLD_TYPE;
use crate::data::Xp;
use crate::dungeons::KitClass;
use crate::effects::{
    EFFECT_HIT_FLAG, EffectHit, Heard, Incoming, MAX_EFFECT_HITS, NO_CASTER, SpawnRequest, Via,
};
use crate::events::{EntityId, Outgoing, SessionId, Tombstone, WorldEvent};
use crate::mobs::base_stats;
use crate::stats::MAX_HEALTH;
use crate::worlds::ZoneLevel;

/// The tag of a mob whose kill counts for nothing (FACT values: a zone spawn's f18).
const NO_KILL_CREDIT: &str = "nokillcredit";

/// The brain component, which a dead entity holds for its kill to fire its killer's f17 (FACT
/// `FUN_140655a20`: component index 0x2B).
const BRAIN_COMPONENT: u64 = 0x56;

/// The preferred damage type of `class`, its class prefab's f18 ([`class_preferred`]):
/// [`PreferredType::Unknown`] where the content holds no gear table for it, or the table no f18.
pub(crate) fn preferred_type(content: &WorldContent, class: ClassId) -> PreferredType {
    content
        .classes
        .get(class)
        .and_then(|entry| content.class_gear.get(&entry.key))
        .and_then(|gear| gear.preferred_damage_type)
        .map_or(PreferredType::Unknown, PreferredType::Of)
}

/// The tuning.yaml `xp` row a grant reads ([`Sim::experience`]).
#[derive(Clone, Copy)]
enum Row {
    Kill,
    Lair,
}

/// Which rules a hit's damage follows (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HitPath {
    /// A strike's, or a mob's swing or bullet: type 4 as it is, and a landing of 0 a hit of 0.
    Today,
    /// An effect's hit, or a bullet's or an explosion's: type 4 resolved, and a landing that takes
    /// nothing tells its attacker's player alone.
    Engine,
}

/// Who deals a hit, as its target's side reads it ([`Sim::dealer_of`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Dealer {
    /// Its entity, the attacker the events name.
    pub(crate) entity: EntityId,
    /// The player or mob that roots its chain ([`root_of`]), read through the entity whose hit it
    /// is, which outlives a middle caster gone since that entity's birth: its entity itself for a
    /// player's or a mob's own hit.
    pub(crate) root: EntityId,
    /// Its player's session, which a landing that took nothing tells; `None` for a mob, or a
    /// caster that is neither.
    pub(crate) session: Option<SessionId>,
    /// Its stats.
    pub(crate) stats: CombatStats,
    /// Where it stands, its feet; `None` where that is not known.
    pub(crate) at: Option<[f32; 3]>,
    /// The way its hits push, a mob's beam's forward (FACT `FUN_140610a90`); `None`, away from
    /// `at`.
    pub(crate) along: Option<[f32; 3]>,
    /// What hit, in the events.
    pub(crate) kind: HitKind,
    /// Its class's preferred damage type, for type 4: [`PreferredType::Classless`] for a mob.
    pub(crate) preferred: PreferredType,
    /// Which rules its hits follow.
    pub(crate) path: HitPath,
    /// The ability entity whose hit it is, whose prefab tags are the hit's ([`Heard::Dealt`]): a
    /// bullet, or the minion whose effect applied the effect that hits.
    pub(crate) by: Option<EntityId>,
}

impl Dealer {
    /// No one, the dealer of an effect's hit cast by no one on a minion ([`Sim::minion_hurt`]),
    /// with a mob's base stats and no class (ours); a spike's, of its own kind ([`Sim::spiked`]).
    fn nobody() -> Self {
        Self {
            entity: NO_CASTER,
            root: NO_CASTER,
            session: None,
            stats: base_stats(),
            at: None,
            along: None,
            kind: HitKind::Mob,
            preferred: PreferredType::Classless,
            path: HitPath::Engine,
            by: None,
        }
    }

    /// `info` as this dealer deals it (module docs), which [`Sim::land`] asks: on the engine's
    /// path damage type 4 resolved to its class's ([`class_preferred`]), `None` for a type-4 hit
    /// without a class, which lands nothing at all; on today's, `info` as it is.
    fn deals(&self, info: &DamageInfo) -> Option<DamageInfo> {
        let dealt = self.resolves(info);
        if dealt.is_none() {
            debug!(attacker = %self.entity, "a type-4 hit of an attacker without a class; nothing lands");
        }
        dealt
    }

    /// `info` as this dealer deals it, as [`Dealer::deals`] has it but telling no log: for a hit
    /// that asks before it lands, as a bullet's or an explosion's does whether it deals any damage
    /// with type 4 resolved ([`crate::ability_entities`]).
    pub(crate) fn resolves(&self, info: &DamageInfo) -> Option<DamageInfo> {
        match self.path {
            HitPath::Engine => class_preferred(info, self.preferred),
            HitPath::Today => Some(*info),
        }
    }

    /// Whether a landing of `before` before the shields and `after` after them took nothing
    /// (module docs): on the engine's path one that takes no health, on today's one that a shield
    /// took to nothing.
    fn took_nothing(&self, before: i64, after: i64) -> bool {
        after <= 0 && (self.path == HitPath::Engine || before > 0)
    }
}

/// What landing effect hits did ([`Sim::land_effect_hits`]).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Landed {
    /// What the players are told.
    pub(crate) events: Vec<Outgoing>,
    /// The spawns the 0x11A their f16 reached asked for, `Instance::run_spawns`' to make, as an
    /// apply's ([`crate::effects::Application::spawns`]).
    pub(crate) spawns: Vec<SpawnRequest>,
}

impl Landed {
    /// `other`'s events and spawns after this one's.
    pub(crate) fn extend(&mut self, other: Self) {
        self.events.extend(other.events);
        self.spawns.extend(other.spawns);
    }
}

/// The least health a mob lives at: anything above 0 ([`Vitals::lower`]).
const MOB_LEAST: f64 = 0.0;
/// The least health a player lives at: a hit that leaves it below 1 is saved, kills it or knocks
/// it out.
const PLAYER_LEAST: f64 = 1.0;
/// The least health a drain leaves its minion at: one it would leave below dies (FACT
/// `FUN_140674200`).
const DRAIN_LEAST: f64 = 1.0;
/// A death save comes this long after the last, whatever the health (FACT `FUN_1408c2750`).
const SAVE_GAP: Duration = Duration::from_secs(10);
/// A death save comes at any time from at least this share of the most (FACT `FUN_1408c2750`).
const SAVE_SHARE: f64 = 0.5;
/// Health regenerates by stat 4 HealthRegen times this a second (FACT, the f32 0.1 of
/// `FUN_1408c2810`).
const REGEN_SCALE: f32 = 0.1;
/// A player with HealthRegen above 0 also regenerates this share of its most a second (FACT, the
/// f32 0.005 of `FUN_1408c2810`).
const REGEN_MOST_SCALE: f32 = 0.005;

/// The health of what can be hit, 0x02 f22 and 0x0E stat 2: now and most; alive while `now` is
/// above 0. `now` is written only here: a birth sets it (`full`, `arriving`, `fixed`), a hit lowers
/// it, as does a minion's drain (`Sim::drain_minion`), the death tails (`Sim::mob_dies`,
/// `Sim::wound`, `Sim::prop_hit`, `Sim::minion_falls`) write 0, a knockout and a respawn make it
/// the most, `restore`, `regen` and `regenerate` raise it (`regenerate` lowers it too, for a
/// HealthRegen below 0) and `follow` clamps it. `max` is written by the birth, `follow` and the
/// respawn alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Vitals {
    now: f64,
    pub(crate) max: f64,
    /// What every hit takes, whatever it deals: a dungeon chest's; `None` for the formula's.
    pub(crate) per_hit: Option<f64>,
}

impl Vitals {
    /// Whole: `max` now.
    pub(crate) fn full(max: f64) -> Self {
        debug_assert!(max > 0.0, "born dead");
        Self {
            now: max,
            max,
            per_hit: None,
        }
    }

    /// At `now` of `max`, a minion's at its birth (`crate::ability_entities`); `None` for a `now`
    /// or a `max` not above 0, or a `now` above `max`.
    pub(crate) fn born(now: f64, max: f64) -> Option<Self> {
        (now > 0.0 && now <= max).then_some(Self {
            now,
            max,
            per_hit: None,
        })
    }

    /// Whole at `max`, each hit taking `per_hit`: a dungeon chest's, `max` its whole hits.
    pub(crate) fn fixed(max: f64, per_hit: f64) -> Self {
        debug_assert!(max > 0.0 && per_hit > 0.0, "born dead, or never hurt");
        Self {
            now: max,
            max,
            per_hit: Some(per_hit),
        }
    }

    /// As a player arrives: its health as it left its last world (0 when it arrives dead), or
    /// full at a join.
    pub(crate) fn arriving(health: &Health) -> Self {
        debug_assert!(
            health.max > 0.0 && (0.0..=health.max).contains(&health.now),
            "arrives outside 0 to its most"
        );
        Self {
            now: health.now,
            max: health.max,
            per_hit: None,
        }
    }

    /// Its health now.
    pub(crate) fn now(&self) -> f64 {
        self.now
    }

    /// Whether `now` is above 0.
    pub(crate) fn alive(&self) -> bool {
        self.now > 0.0
    }

    /// `now` in whole hits, 0 to 255: a chest's hits left, exact for its whole `max` and loss.
    pub(crate) fn hits_left(&self) -> u8 {
        self.now.clamp(0.0, f64::from(u8::MAX)) as u8
    }

    /// Its most follows `max`, stat 2 of a sheet, and `now` stays within it. A `max` that is not
    /// finite and above 0 changes nothing (a restat's rule and the effects', which were one).
    pub(crate) fn follow(&mut self, max: f64) {
        if max.is_finite() && max > 0.0 {
            self.max = max;
            self.now = self.now.min(max);
        }
    }

    /// Its most goes to `max`, a rise raising `now` by as much while it lives, a fall keeping `now`
    /// within it: a minion's (`crate::effects`). A `max` not finite and above 0 changes nothing.
    pub(crate) fn grow(&mut self, max: f64) {
        if max.is_finite() && max > 0.0 {
            if self.alive() {
                self.now += (max - self.max).max(0.0);
            }
            self.max = max;
            self.now = self.now.min(max);
        }
    }

    /// Raises `now` by `share` of its most, up to it: a mob's heal at home. Only while it lives.
    pub(crate) fn regen(&mut self, share: f64) -> f64 {
        debug_assert!(self.alive());
        self.now = (self.now + self.max * share).min(self.max);
        debug_assert!(self.alive(), "regenerated to 0 or less");
        self.now
    }

    /// `seconds` of a player's regeneration, as the client predicts it (FACT `FUN_1408c2810`, the
    /// health tick every side runs each frame while health is above 0): `now` gains `seconds` ×
    /// (`regen` × 0.1), `regen` its stat 4 HealthRegen, and while `regen` is above 0 also
    /// `seconds` × (its most truncated × 0.005), each product an f32 as the exe's; below 1 it is
    /// then 1, above its most its most. The exe's player kind alone gets the second term (its
    /// entity's slot 14 returns 0; every other kind's a number above 0). A `regen` at 0, an
    /// effect's HealthRegen × 0 for one, stops it; one below 0 wears it down to 1. Its most is
    /// stat 2 itself where the exe's is truncated (ours: the client shows the whole number either
    /// way). Whether `now` changed; nothing while it is dead.
    pub(crate) fn regenerate(&mut self, seconds: f64, regen: f32) -> bool {
        if !self.alive() {
            return false;
        }
        let mut health = self.now + seconds * f64::from(regen * REGEN_SCALE);
        if regen > 0.0 {
            health += seconds * f64::from(self.max.trunc() as f32 * REGEN_MOST_SCALE);
        }
        let before = self.now;
        self.now = if health < PLAYER_LEAST {
            PLAYER_LEAST
        } else {
            health.min(self.max)
        };
        self.now != before
    }

    /// `amount` (none below 0) off `now`: what is left while it lives, which is above 0 and at
    /// least `least` ([`MOB_LEAST`], [`PLAYER_LEAST`]). `None` for a hit that would leave less:
    /// `now` is then the death tail's to write.
    fn lower(&mut self, amount: f64, least: f64) -> Option<f64> {
        let left = self.now - amount.max(0.0);
        (left > 0.0 && left >= least).then(|| {
            self.now = left;
            left
        })
    }

    /// An explorer's G.A.S. at `now` of the most `max` (`crate::geode::explorer`: its loss, its
    /// death and its rescale, which no hit's floor of 1 bounds), `now` within 0 and `max`. A `max`
    /// not finite and above 0 changes nothing.
    pub(crate) fn set_gas(&mut self, now: f64, max: f64) {
        if max.is_finite() && max > 0.0 {
            self.max = max;
            self.now = now.clamp(0.0, max);
        }
    }

    /// Raises `now` by `amount` up to its most, only while it lives: a heal. What it gained.
    pub(crate) fn restore(&mut self, amount: f64) -> f64 {
        let before = self.now;
        if self.alive() && amount > 0.0 {
            self.now = (self.now + amount).min(self.max);
        }
        self.now - before
    }
}

/// One hit as its target's side reads it ([`Sim::land`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hit<'a> {
    /// Who deals it.
    pub(crate) dealer: Dealer,
    /// What it deals, before its dealer's rules ([`Dealer::deals`]).
    pub(crate) damage: DamageInfo,
    /// Its form in the events.
    pub(crate) form: HitForm,
    /// An effect's hit's: its prefab's tags ([`Heard::Dealt`]).
    pub(crate) tags: &'a [String],
    /// A spike's ([`Sim::spiked`]), which its target's triggers do not hear taken (ours: the
    /// exe's record kind 2, which only the spike sets, FACT `FUN_14056c2c0`).
    pub(crate) spike: bool,
}

impl Hit<'_> {
    /// Whether its target's 0x12C hears it, f0 and f3 alike: not a fall's (type 2), a spike's or
    /// one of flag 2 (FACT `FUN_1406554e0`, the exe's `KDamageType`).
    fn heard(&self) -> bool {
        !self.spike && self.damage.damage_type != 2 && self.damage.flags & 2 == 0
    }
}

/// Whose dice a hit's critical and double rolls come from (module docs).
pub(crate) enum Rolls<'a> {
    /// These: a strike's, the registry's.
    With(&'a mut Dice),
    /// The instance's own ([`Sim::dice`]): the engine's hits.
    Own,
    /// None, every roll 1.0: a mob's swing or bullet.
    Never,
}

impl Rolls<'_> {
    /// One roll: from its dice, from `own` (the instance's), or 1.0.
    fn unit(&mut self, own: &mut Dice) -> f32 {
        match self {
            Self::With(dice) => dice.unit(),
            Self::Own => own.unit(),
            Self::Never => 1.0,
        }
    }
}

/// What one hit did ([`Sim::land`]).
#[derive(Debug, Default)]
pub(crate) struct Landing {
    /// What every player present, and the dealer's player for what took nothing, is told.
    pub(crate) events: Vec<Outgoing>,
    /// The damage each of its dealer's landings dealt, before the target's health capped it, in
    /// order, which a leech hears ([`crate::effects`]).
    pub(crate) took: Vec<f64>,
}

/// A mob's death ([`Sim::mob_dies`]), which waits on [`Sim::mob_deaths`] for the registry's one
/// pass (`Registry::settle_deaths`): its kill and its loot.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MobDeath {
    /// The mob, for the delve hook ([`crate::delves::hooks::on_mob_death`]).
    pub(crate) mob: EntityId,
    /// Its prefab, whose 0x4E rules its gear and its reach.
    pub(crate) prefab: String,
    /// Its tags, its prefab's and its birth's, whose data/loot_tags.yaml rows it rolls.
    pub(crate) tags: Vec<String>,
    /// Where it fell.
    pub(crate) at: [f32; 3],
    /// The player whose hit killed it, a minion's, an ally's or a summon's owner; `None` for a
    /// trap's or a mob's.
    pub(crate) killer: Option<SessionId>,
    /// The class of the run's kit whose boss it was ([`crate::mobs::Mind::boss_of`]).
    pub(crate) boss: Option<KitClass>,
    /// A thrown piñata's: its loot is [`Sim::broken_pinatas`]', and its kill its breaker's alone.
    pub(crate) pinata: bool,
}

/// A player's hit on a delve device ([`Sim::land`]), which waits on [`Sim::device_hits`] for its
/// hook (`crate::delves::hooks::on_prop_hit`): the device, the hit's root, the loss a hit takes
/// (0 for a device no hit breaks) and when.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DeviceHit {
    pub(crate) prop: EntityId,
    pub(crate) attacker: EntityId,
    pub(crate) amount: f64,
    pub(crate) at: Instant,
}

/// A dungeon chest a hit broke ([`Sim::prop_hit`]): which, whose chain broke it, when and where
/// it stood.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Broken {
    pub(crate) entity: EntityId,
    pub(crate) prop: crate::dungeon_runs::Prop,
    /// The player whose chain broke it, whose loot falls.
    pub(crate) by: SessionId,
    pub(crate) broke: Instant,
    pub(crate) at: [f32; 3],
}

/// What every landing of one hit shares.
struct Struck<'h> {
    target: EntityId,
    hit: &'h Hit<'h>,
    critical: bool,
    /// The target's feet as the hit came.
    feet: [f32; 3],
    /// Every player present as the hit came, in session order.
    sessions: Vec<SessionId>,
    /// When it came.
    now: Instant,
    /// Whether it is a share a damage share moved ([`Sim::share_out`]).
    moved: bool,
}

/// What a hit did to a player ([`Sim::wound`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wounded {
    /// It lives on.
    Hurt,
    /// A lethal hit left it at 1, by the death save.
    Saved,
    /// It died.
    Killed,
    /// With deaths off, it was knocked out: whole again.
    KnockedOut,
}

/// `hurt`, then `died` (a death or a knockout) after it, to every player of `sessions`, in session
/// order.
fn tell(sessions: &[SessionId], hurt: WorldEvent, died: Option<WorldEvent>) -> Vec<Outgoing> {
    sessions
        .iter()
        .flat_map(|&to| {
            std::iter::once(Outgoing::new(to, hurt.clone()))
                .chain(died.clone().map(|event| Outgoing::new(to, event)))
        })
        .collect()
}

/// The unit vector on the ground plane from `from` to `to`; +z when they stand on one spot.
fn away(from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
    let (dx, dz) = (to[0] - from[0], to[2] - from[2]);
    let length = (dx * dx + dz * dz).sqrt();
    if length < 1e-4 {
        [0.0, 0.0, 1.0]
    } else {
        [dx / length, 0.0, dz / length]
    }
}

impl Sim {
    /// The dealer of an engine's hit by `caster` at `now`, through `by`, the ability entity whose
    /// hit it is, if any (module docs): a player's or a mob's of the instance, dead or not, a
    /// shot's through an entity. Else, through an entity only: `by`'s inherited stats (a mob's
    /// neutral ones without; a minion's bullet keeps its minion's, [`Sim::spawn_at`]), type 4
    /// from its chain's player (FACT `FUN_140931d80`; ours further back) and no player to tell.
    /// Its chain is `by`'s where there is one, which stays its player's once its caster is gone.
    /// `None` skips an effect's hit whose caster is neither.
    pub(crate) fn dealer_of(
        &self,
        caster: EntityId,
        by: Option<EntityId>,
        now: Instant,
    ) -> Option<Dealer> {
        // A Shadow Tower member's class bonus, its chain's player's at the hit.
        let root = root_of(&self.ents, by.unwrap_or(caster));
        let chain = self.player_of(root);
        let bonus = chain.map_or(1.0, |(_, player)| self.class_bonus(player.class));
        // An owned mob's hit takes its owner's stats while its owner is in the world (FACT
        // `FUN_140765e60`), but its own stat 12, which the target's half
        // reads of the hitting entity (INFERRED `FUN_1408bfb90`; OBSERVED 103-463 capture:
        // 8 of 8 eye bolts at 2 × 12 × 600, 15 of 15 Pinata minion hits at × 1,100).
        let owner = (self.ents.brain.get(&caster)).and_then(|mind| mind.view.owner);
        let source = owner.filter(|owner| self.ents.brain.contains_key(owner));
        let stats = self.combat_stats(source.unwrap_or(caster)).map(|stats| {
            let own = source.and_then(|_| self.combat_stats(caster));
            own.map_or(stats, |own| {
                stats.with_stat(OUTGOING_DAMAGE, own.stat(OUTGOING_DAMAGE))
            })
        });
        if let Some(stats) = stats {
            let player = self.player_of(caster);
            let (own, preferred) = match player {
                Some((_, player)) => (
                    HitKind::Ability,
                    preferred_type(&self.content, player.class),
                ),
                // A minion's type 4 is its chain's player's (FACT `FUN_140931d80`).
                None => (
                    HitKind::Mob,
                    chain.map_or(PreferredType::Classless, |(_, player)| {
                        preferred_type(&self.content, player.class)
                    }),
                ),
            };
            return Some(Dealer {
                entity: caster,
                root,
                session: player.map(|(session, _)| session),
                stats: stats.dealing(bonus),
                at: self.at(caster, now),
                along: None,
                kind: if by.is_some() { HitKind::Shot } else { own },
                preferred,
                path: HitPath::Engine,
                by,
            });
        }
        let by = by?;
        let preferred = chain.map_or(PreferredType::Classless, |(_, player)| {
            preferred_type(&self.content, player.class)
        });
        let stats = self.ents.stats.get(&by).copied().unwrap_or_else(base_stats);
        Some(Dealer {
            entity: caster,
            root,
            session: None,
            stats: stats.dealing(bonus),
            at: self.at(caster, now).or_else(|| self.at(by, now)),
            along: None,
            kind: HitKind::Shot,
            preferred,
            path: HitPath::Engine,
            by: Some(by),
        })
    }

    /// Who takes the f20 of `hit` by `caster` on `target` (module docs), asked before it lands:
    /// the root of the caster's chain while it lives, when `target` is a live mob, player or
    /// minion; `None` for a chest or a totem, a dead target, or a hit with no f20.
    pub(crate) fn second_holder(
        &self,
        hit: &DamageParameters,
        target: EntityId,
        caster: EntityId,
    ) -> Option<EntityId> {
        if hit.second_effect.is_empty() {
            return None;
        }
        let ents = &self.ents;
        let creature = ents.brain.contains_key(&target)
            || ents.session.contains_key(&target)
            || ents.minion.contains_key(&target);
        let owner = root_of(ents, caster);
        (creature && !ents.dead(target) && self.live(owner)).then_some(owner)
    }

    /// The hit `holder`'s newest held hit override of `slot_type` deals in place of `own`, a
    /// strike's (module docs): its own `DamageParameters`, keeping `own`'s damage type where its
    /// is 4 (FACT `FUN_1406f51d0`); `None` when it holds none.
    pub(crate) fn hit_override(
        &self,
        holder: EntityId,
        slot_type: i64,
        own: &DamageInfo,
    ) -> Option<DamageParameters> {
        let mut hit = (self.effects.on(holder))
            .filter_map(|effect| self.content.prefabs.get(&effect.prefab)?.effect.as_ref())
            .filter_map(|effect| match &effect.detail {
                EffectDetail::HitOverride(over) if over.slot_type == slot_type => Some(&over.hit),
                _ => None,
            })
            .last()?
            .clone();
        if hit.hit.damage_type == CLASS_PREFERRED {
            hit.hit.damage_type = own.damage_type;
        }
        Some(hit)
    }

    /// [`WorldEvent::NothingDealt`] of `dealer` on `target`, to its player alone; nothing for a
    /// mob's.
    fn nothing_dealt(dealer: &Dealer, target: EntityId) -> Vec<Outgoing> {
        dealer
            .session
            .map(|to| {
                Outgoing::new(
                    to,
                    WorldEvent::NothingDealt {
                        attacker: dealer.entity,
                        target,
                    },
                )
            })
            .into_iter()
            .collect()
    }

    /// `hit` on `target` at `now`, its rolls from `rolls` (module docs). It lands on anything with
    /// vitals: a chest takes its fixed loss ([`Sim::prop_hit`]), else a mob by its id or a player
    /// by its session takes the formula's. A dead target takes nothing, nor does a chest a hit no
    /// player's chain dealt, nor a player in its hit window, though all answer `Some`. `None` for
    /// a target with no vitals, a minion or a fuse but for a hit dealt by no one (or on a fuse on
    /// the mob side, by a player's chain, on a minion the mobs fight, by a mob's or in a PvP world
    /// another player's, or on a creature minion, by itself), a creature on the players' side, or
    /// a hit its dealer deals nothing of; each lands nothing, f16 and spawns included. A Cursed
    /// Skulls totem, which has none, is noted as struck by a player's chain
    /// ([`Sim::struck_totems`]). Its holder's triggers hear a death it deals, and its dealer's the
    /// death of a mob.
    pub(crate) fn land(
        &mut self,
        target: EntityId,
        hit: &Hit,
        now: Instant,
        rolls: Rolls<'_>,
    ) -> Option<Landing> {
        self.landing(target, hit, now, rolls, None)
    }

    /// [`Sim::land`], or with `moved` the share of `hit` a damage share moved to `target`, its
    /// caster ([`Sim::share_out`]): dealt as it is, whatever the target's hit window, opening none,
    /// with no push, no fuel, no share of its own and no dealing heard (ours: the blow is heard
    /// dealt once).
    fn landing(
        &mut self,
        target: EntityId,
        hit: &Hit,
        now: Instant,
        mut rolls: Rolls<'_>,
        moved: Option<i64>,
    ) -> Option<Landing> {
        let root = hit.dealer.root;
        let struck = self.is_totem(target) && self.player_of(root).is_some();
        if struck && !self.struck_totems.contains(&target) {
            self.struck_totems.push(target);
        }
        // A player's hit on a delve device standing is noted for its hook
        // (`crate::delves::hooks::on_prop_hit`), whatever it deals.
        let held = self.ents.vitals.get(&target).copied();
        if self.ents.device.contains_key(&target)
            && self.player_of(root).is_some()
            && held.is_none_or(|vitals| vitals.alive())
        {
            let amount = held.and_then(|vitals| vitals.per_hit).unwrap_or(0.0);
            (self.device_hits).push(DeviceHit {
                prop: target,
                attacker: root,
                amount,
                at: now,
            });
        }
        // A creature on the players' side, a delve's NPC, takes no one's hit (FACT its prefab's
        // 0x0C f1 1 and 0x02 f6 0, Pell's; [`crate::entities::Entities::players_side`]).
        if self.ents.players_side(target) {
            return None;
        }
        let vitals = held?;
        let dealer = &hit.dealer;
        let mut damage = dealer.deals(&hit.damage)?;
        damage.critical_chance += self.crit_on_tags(root, target);
        let damage = &damage;
        let mut landing = Landing::default();
        if !vitals.alive() {
            return Some(landing);
        }
        // A chest's tail comes before the formula: it takes its one loss whatever the hit deals,
        // and the formula's rolls give only the critical its number shows (OBSERVED: the
        // official chest numbers all read 1, 44 of 52 of them critical; the roll INFERRED).
        if let Some(loss) = vitals.per_hit {
            let roll = &mut || rolls.unit(&mut self.dice);
            let critical = damage_dealt(Some(&dealer.stats), damage, 0, roll).critical;
            landing.events = self.prop_hit(target, dealer, (loss, critical, damage.text), now);
            return Some(landing);
        }
        // A minion or a fuse, the cast with vitals, takes nothing (OBSERVED,
        // `crate::ability_entities`), its f16 neither, but a hit dealt by no one, its own death's,
        // a player's chain's on a fuse on the mob side (ours), a foe's on a minion the mobs fight
        // and a creature minion's own effect's, as no one's.
        // Nor does a zone spawn's mob yet unhurt.
        let unhurt = self
            .ents
            .brain
            .get(&target)
            .and_then(|mind| mind.unhurt_until);
        if unhurt.is_some_and(|until| now < until) {
            return Some(landing);
        }
        // Nor does a player in its hit window, and no one is told (`Sim::wound`).
        let window = (self.ents.session.get(&target))
            .and_then(|session| self.players.get(session)?.hit_window);
        if moved.is_none() && window.is_some_and(|until| now < until) {
            return Some(landing);
        }
        let minion = self.ents.owner.contains_key(&target);
        let sided = self.ents.sided.contains_key(&target) && self.player_of(root).is_some();
        // The mobs fight a player's minion of 0x02 f6, and in a PvP world so do the other players
        // (INFERRED: f6 lets a hostile hit in, and the sides are the roots', FACT
        // `FUN_140784200`).
        let foe = self.ents.brain.contains_key(&root)
            || (self.ents.session.contains_key(&root)
                && root != root_of(&self.ents, target)
                && self.rivals(root, root_of(&self.ents, target)));
        let fought = minion && foe && self.fought(target);
        let own = dealer.entity == target
            && self.ents.minion.contains_key(&target)
            && matches!(hit.form, HitForm::Effect { .. });
        if minion && dealer.entity != NO_CASTER && !own && !sided && !fought {
            return None;
        }
        // Nor does one its clamp takes to 0, and no one is told (FACT `FUN_1408bfb90`: no
        // `DamageReceived` under 1; OBSERVED: a plant's 41 swings).
        if minion
            && self
                .minion_clamp(target, hit)
                .is_some_and(|clamp| clamp.takes_nothing())
        {
            return Some(landing);
        }
        // Nor does one that would land on a holder of an immunity, a share's too (`Sim::immune`).
        if self.immune(target, now) {
            return Some(landing);
        }
        // A mob or a minion first, as the engine's hits always asked (`None` below means one);
        // else a player by its session.
        let player = if self.ents.brain.contains_key(&target) || minion {
            None
        } else {
            Some(*self.ents.session.get(&target)?)
        };
        let max = vitals.max;
        let (Some(stats), Some(feet)) = (self.combat_stats(target), self.at(target, now)) else {
            return Some(landing);
        };
        // The hit through the client's formula with the dealer's stats and the target's.
        let attacker = Some(&dealer.stats);
        // A share is the copy's: all of it unscaled by the attacker, no roll (FACT
        // `FUN_14069ae20`).
        let dealt = match moved {
            Some(amount) => Dealt {
                share: amount,
                amount,
                critical: false,
                double: false,
                flags: damage.flags,
            },
            None => damage_dealt(attacker, damage, max as i64, &mut || {
                rolls.unit(&mut self.dice)
            }),
        };
        let amount = damage_taken(&dealt, attacker, Some(&stats));
        let sessions = self.players.keys().copied().collect();
        let struck = Struck {
            target,
            hit,
            critical: dealt.critical,
            feet,
            sessions,
            now,
            moved: moved.is_some(),
        };
        let mut spent = Vec::new();
        // A kill of one with a brain (0x56) is its dealer's (`Heard::Killed`): a mob, or a minion,
        // all of which hold one in the install (FACT `FUN_140655a20`), asked before its death
        // changes it.
        let brained = self.ents.brain.contains_key(&target)
            || (minion
                && self
                    .prefab_of(target)
                    .is_some_and(|p| p.has(BRAIN_COMPONENT)));
        // The damage modifiers read a type 4 as its dealer's class has it, on either path.
        let typed = class_preferred(damage, dealer.preferred).unwrap_or(*damage);
        for _ in 0..if dealt.double { 2 } else { 1 } {
            let incoming = Incoming::of(&typed, amount, dealer.at, feet, max);
            let shielded = self.effects.shield(&self.content, target, &incoming);
            spent.extend(shielded.spent);
            for effect in shielded.modified {
                let modified = WorldEvent::DamageModified {
                    holder: target,
                    effect,
                };
                landing.events.extend(self.to_all(&modified));
            }
            if dealer.took_nothing(amount, shielded.amount) {
                landing.events.extend(Self::nothing_dealt(dealer, target));
                let grazed = crate::geode::behaviours::grazed(self, hit, target, feet);
                landing.events.extend(grazed);
                continue;
            }
            // A guard: a landing that kills ends the hit itself, and neither tail may lower a dead
            // target (`wound` would begin a second death).
            if self.ents.dead(target) {
                break;
            }
            let kept = if moved.is_some() {
                shielded.amount
            } else {
                self.share_out(&struck, (shielded.amount, shielded.shares), &mut landing)
            };
            let amount = kept as f64;
            let ended = match player {
                Some(session) => {
                    self.player_hurt(session, &struck, (amount, shielded.push), &mut landing)
                }
                None if minion => self.minion_hurt(&struck, amount, &mut landing),
                None => self.mob_hurt(&struck, amount, &mut landing),
            };
            let health = self.ents.vitals.get(&target).map_or(0.0, Vitals::now);
            let dealt = Heard::Dealt {
                victim: target,
                by: dealer.by,
                tags: hit.tags,
                damage_type: typed.damage_type,
                critical: struck.critical,
                health,
                max,
            };
            // A minion's own hit is no one's: no leech, nor any dealer, hears it.
            if moved.is_none() && !own {
                // A leech hears what names its dealer the attacker ([`crate::effects`]'s `leech`).
                if !matches!(
                    hit.form,
                    HitForm::Effect {
                        names_holder: false,
                        ..
                    }
                ) {
                    landing.took.push(amount);
                    let healed = self.leech(dealer.entity, amount, now, None);
                    landing.events.extend(healed);
                }
                self.hear(dealer.entity, dealt);
                // A minion's or an ability entity's is its chain's player's too.
                let root = dealer.root;
                if root != dealer.entity && self.player_of(root).is_some() {
                    self.hear(root, dealt);
                }
            }
            // Its own triggers hear a landing of at least 1 it lives through.
            if !ended && amount >= 1.0 && hit.heard() {
                let taken = Heard::Taken {
                    attacker: dealer.entity,
                    by: dealer.by,
                    tags: hit.tags,
                    effect: hit.damage.flags & EFFECT_HIT_FLAG != 0,
                    health,
                    max,
                };
                self.hear(target, taken);
            }
            // Its damage reflects hit back what it took, a reflected hit or share not again.
            if moved.is_none() && !own && amount >= 1.0 {
                let back = self.reflect(target, dealer.entity, &typed, amount, now);
                landing.events.extend(back);
            }
            if ended {
                if self.ents.dead(target) {
                    self.hear(
                        target,
                        Heard::Died {
                            killer: dealer.entity,
                        },
                    );
                    // The killing hit's dealer alone, no chain's player (FACT `FUN_140655a20`).
                    if brained && moved.is_none() && !own {
                        self.hear(dealer.entity, Heard::Killed { dead: target });
                    }
                }
                break;
            }
        }
        landing.events.extend(self.end_spent_shields(spent));
        if dealer.entity != NO_CASTER
            && moved.is_none()
            && !own
            && let Some((kind, amount)) = damage.fuel_gain()
        {
            let gained = self.change_fuel(dealer.entity, kind, amount, now);
            landing.events.extend(gained);
        }
        Some(landing)
    }

    /// A spike's hit of `share` of its most health on the player `target` at `now`
    /// ([`crate::traps`]): physical, from no one as a trap, so with no stat part, critical, double
    /// or mob's extras (FACT exe 103-457, `FUN_14056c2c0`: the share alone, the record of type 2
    /// whose source is the player), its incoming-damage factor applied as on every hit (ours).
    pub(crate) fn spiked(&mut self, target: EntityId, share: f32, now: Instant) -> Vec<Outgoing> {
        let hit = Hit {
            dealer: Dealer {
                kind: HitKind::Trap,
                ..Dealer::nobody()
            },
            damage: DamageInfo {
                health_share: share,
                damage_type: 0,
                ..DamageInfo::DEFAULT
            },
            form: HitForm::Effect {
                names_holder: true,
                flags: 0,
            },
            tags: &[],
            spike: true,
        };
        let landing = self.land(target, &hit, now, Rolls::Never);
        landing.map(|landing| landing.events).unwrap_or_default()
    }

    /// The hits `holder`'s damage reflects (0x2A0) deal `attacker` at `now` for its landing of
    /// `amount` of `damage` ([`libretrv_content::tables::Reflect`]): each one's share of it,
    /// truncated, from the holder, of the damage type taken, dealt as it is as a share's is
    /// ([`Sim::landing`] with `moved`), so a reflected hit is never reflected (FACT
    /// `FUN_140733eb0`: the event's +0x8C, which the hit it makes sets; INFERRED the same flag).
    /// None on itself, from no one, or on an attacker holding a tag the reflect spares.
    fn reflect(
        &mut self,
        holder: EntityId,
        attacker: EntityId,
        damage: &DamageInfo,
        amount: f64,
        now: Instant,
    ) -> Vec<Outgoing> {
        if attacker == holder || attacker == NO_CASTER {
            return Vec::new();
        }
        let content = Arc::clone(&self.content);
        let detail = |prefab: &str| Some(&content.prefabs.get(prefab)?.effect.as_ref()?.detail);
        let spares = |tags: &[String]| tags.iter().any(|tag| self.holds_tag(attacker, tag));
        let shares: Vec<f32> = (self.effects.on(holder))
            .filter_map(|held| match detail(&held.prefab) {
                Some(EffectDetail::Reflect(reflect)) if !spares(&reflect.spared_tags) => {
                    Some(reflect.share)
                }
                _ => None,
            })
            .collect();
        let Some(dealer) = shares.first().and(self.dealer_of(holder, None, now)) else {
            return Vec::new();
        };
        let hit = Hit {
            dealer,
            damage: DamageInfo {
                damage_type: damage.damage_type,
                ..DamageInfo::DEFAULT
            },
            form: HitForm::Direct,
            tags: &[],
            spike: false,
        };
        let mut events = Vec::new();
        for share in shares {
            let back = (amount * f64::from(share)).trunc() as i64;
            if back < 1 {
                continue;
            }
            let landing = self.landing(attacker, &hit, now, Rolls::Never, Some(back));
            events.extend(landing.map(|landing| landing.events).unwrap_or_default());
        }
        events
    }

    /// What a landing of `amount` of `struck` leaves its target after the damage shares `shares` it
    /// holds (0x32C), in id order, the shield pass's (module docs; FACT `FUN_14069ae20`): each
    /// moves round(what is left × its share) to its caster's root, present, alive and not the
    /// target, a mob or a player, as a fresh landing of that, whose events come first
    /// ([`Sim::landing`]).
    fn share_out(
        &mut self,
        struck: &Struck<'_>,
        (amount, shares): (i64, Vec<(EntityId, f32)>),
        out: &mut Landing,
    ) -> i64 {
        let mut kept = amount;
        for (caster, share) in shares {
            let receiver = root_of(&self.ents, caster);
            let creature = self.ents.session.contains_key(&receiver)
                || self.ents.brain.contains_key(&receiver);
            let vitals = self.ents.vitals.get(&receiver);
            let alive = vitals.is_some_and(Vitals::alive);
            let moved = ((kept as f64 * f64::from(share)).round() as i64).min(kept);
            if receiver == struck.target || !creature || !alive || moved < 1 {
                continue;
            }
            kept -= moved;
            let share = self.landing(receiver, struck.hit, struck.now, Rolls::Never, Some(moved));
            if let Some(landing) = share {
                out.events.extend(landing.events);
            }
        }
        kept
    }

    /// The hit of `dealer` on the dungeon chest `target` at `now` (module docs): it takes `loss`,
    /// whatever the hit deals, and at 0 the chest breaks, its loot queued on [`Sim::broken`] for
    /// the player whose chain broke it. Every player present is told ([`WorldEvent::PropHit`]),
    /// its number `critical` or not of the kind `text`. A hit no player's chain dealt takes
    /// nothing.
    fn prop_hit(
        &mut self,
        target: EntityId,
        dealer: &Dealer,
        (loss, critical, text): (f64, bool, i64),
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some((by, _)) = self.player_of(dealer.root) else {
            return Vec::new();
        };
        let ents = &mut self.ents;
        let (Some(vitals), Some(place), Some(run)) = (
            ents.vitals.get_mut(&target),
            ents.place.get(&target),
            ents.prop.get(&target),
        ) else {
            return Vec::new();
        };
        if vitals.lower(loss, MOB_LEAST).is_none() {
            vitals.now = 0.0;
            self.broken.push(Broken {
                entity: target,
                prop: run.prop,
                by,
                broke: now,
                at: place.at,
            });
        }
        let health_after = vitals.hits_left();
        let towards = dealer
            .at
            .map(|at| [at[0] - place.at[0], at[2] - place.at[2]]);
        let yaw = towards.map_or(0.0, |[dx, dz]| dx.atan2(dz));
        debug!(chest = %target, left = health_after, "a dungeon's chest was hit");
        self.to_all(&WorldEvent::PropHit {
            entity: target,
            attacker: dealer.entity,
            kind: dealer.kind,
            health_after,
            critical,
            text,
            yaw,
        })
    }

    /// A landing of `amount` of `struck` on its mob, those shown it told: it loses health
    /// and chases the dealer, or dies ([`Sim::mob_dies`]), heard by the f9 triggers near it
    /// ([`Sim::hear_near_death`]). Whether the hit ends there.
    fn mob_hurt(&mut self, struck: &Struck<'_>, amount: f64, out: &mut Landing) -> bool {
        let (target, now, dealer) = (struck.target, struck.now, &struck.hit.dealer);
        // A minion's hit, or its effect's, names its owner and provokes nobody (ours: the official
        // mobs aggro a plant and swing at it for nothing, OBSERVED, which is left out).
        let minion =
            |entity: Option<EntityId>| entity.is_some_and(|e| self.ents.minion.contains_key(&e));
        // A minion gone since its bullet's birth: the bullet stays stamped a summon's.
        let gone = dealer.entity != dealer.root && !self.ents.spawned.contains_key(&dealer.entity);
        let summons = dealer.by.is_some_and(|by| self.ents.is_summon(by));
        let owner = (minion(Some(dealer.entity)) || minion(dealer.by) || (gone && summons))
            .then_some(dealer.root);
        let Some(mind) = self.ents.brain.get_mut(&target) else {
            return true;
        };
        let was_moving = mind.ai.moving();
        let Some(vitals) = self.ents.vitals.get_mut(&target) else {
            return true;
        };
        let (before, max) = (vitals.now(), vitals.max);
        // Its clamp, but on a hit of flag 2 (FACT `FUN_1408c1350`).
        let clamp = mind.clamp.filter(|_| struck.hit.damage.flags & 2 == 0);
        let amount = clamp.map_or(amount, |clamp| clamp.taken(amount, max));
        let (health_after, died, provoked) = match vitals.lower(amount, MOB_LEAST) {
            Some(left) => (
                left,
                false,
                owner.is_none() && mind.ai.provoke(dealer.entity, now),
            ),
            None => {
                self.mob_dies(target, dealer.session, now);
                self.hear_near_death(target, now);
                (0.0, true, false)
            }
        };
        // The mind again: `mob_dies` took the whole sim.
        let Some(mind) = self.ents.brain.get_mut(&target) else {
            return true;
        };
        // A mob that dies stops where it fell rather than slide on until its removal.
        let stopped = (died && was_moving).then(|| mind.ai.position(now));
        let mut event = WorldEvent::MobHit {
            mob: target,
            attacker: dealer.entity,
            kind: dealer.kind,
            health_after,
            died,
            provoked,
            amount,
            critical: struck.critical,
            text: struck.hit.damage.text,
            yaw: mind.ai.yaw(),
            stopped,
            form: struck.hit.form,
            owner,
            creature: true,
        };
        // A provoking hit takes the walking slow off its sheet (crate::mobs::sheet).
        mind.sheet.follow(&mut event);
        // To those shown the mob (`super::sight`).
        out.events.extend(self.to_all(&event));
        if !died {
            out.events
                .extend(self.knock_mob(struck, (before - health_after, max)));
        }
        // Its 0x12C's f3 hears a hit of at least 1 it lives through ([`Hit::heard`]).
        if !died && amount >= 1.0 && struck.hit.heard() {
            let fell = Heard::Fell {
                by: dealer.entity,
                effect: struck.hit.damage.flags & EFFECT_HIT_FLAG != 0,
                before,
                after: health_after,
                max,
            };
            self.hear(target, fell);
        }
        died
    }

    /// The knockback of `struck`, a hit that took `taken` of `most` off the mob it struck, which
    /// lives on: a player's chain's hit pushes it away from its dealer by the exe's formula
    /// ([`knockback`], FACT `FUN_1408bfb90`), on from its own velocity, unless a stun, a drive or a
    /// leap locks it ([`crate::mobs::Brain::knockable`]). It flies off at once, its course gone,
    /// until it lands; its client hears the push alone, `AddExternalVelocityLocal` after the hit
    /// (OBSERVED na: 773 on mobs, each right after its `DamageReceived`; 723 the formula's, 41 of
    /// them with the mob's last velocity added), not the move.
    fn knock_mob(&mut self, struck: &Struck<'_>, (taken, most): (f64, f64)) -> Vec<Outgoing> {
        let (target, dealer) = (struck.target, &struck.hit.dealer);
        if dealer.session.is_none() || struck.moved {
            return Vec::new();
        }
        let away = (dealer.at).map(|from| std::array::from_fn(|k| struck.feet[k] - from[k]));
        let (Some(away), Some(stats)) = (dealer.along.or(away), self.combat_stats(target)) else {
            return Vec::new();
        };
        let velocity = self.velocity_of(target);
        let stability = stats.stat(STABILITY);
        let push = knockback(&struck.hit.damage, taken, most, stability, away, velocity);
        let mind = self.ents.brain.get_mut(&target);
        let (Some(push), Some(mind)) = (push, mind.filter(|mind| mind.ai.knockable())) else {
            return Vec::new();
        };
        let _untold = mind.ai.launch(struck.now, push);
        self.to_all(&WorldEvent::MobKnocked {
            mob: target,
            velocity: push,
        })
    }

    /// The 0x02 clamp of the minion or fuse `id` that `hit` goes through, as a mob's, but on a hit
    /// of flag 2 (FACT `FUN_1408c1350`: every hit but one of record bit 4; trvd reads f18 & 2,
    /// not checked): a fuse on the mob side's, or a minion's prefab's on a hit someone else
    /// deals (ours, as the Solarion's egg dies of its own hit cast by no one
    /// past its f24 0, how in the exe UNKNOWN).
    fn minion_clamp(&self, id: EntityId, hit: &Hit<'_>) -> Option<HitClamp> {
        let dealt = ![NO_CASTER, id].contains(&hit.dealer.entity);
        let clamp = match self.ents.sided.get(&id) {
            Some(&clamp) => clamp,
            None if dealt && self.ents.minion.contains_key(&id) => self.prefab_of(id)?.clamp,
            None => None,
        };
        clamp.filter(|_| hit.damage.flags & 2 == 0)
    }

    /// A landing of `amount` of `struck` on its minion, those who see it told: it loses health,
    /// within its clamp ([`Sim::minion_clamp`]), or at 0 dies with a mob's death tail, unprovoked
    /// and no kill, and goes at the first tick past [`DEATH_LINGER`] on (OBSERVED S1: the bloom's
    /// removal 0.08 s after its death). Whether the hit ends there.
    fn minion_hurt(&mut self, struck: &Struck<'_>, amount: f64, out: &mut Landing) -> bool {
        let (target, now, dealer) = (struck.target, struck.now, &struck.hit.dealer);
        let clamp = self.minion_clamp(target, struck.hit);
        let Some(vitals) = self.ents.vitals.get_mut(&target) else {
            return true;
        };
        let amount = clamp.map_or(amount, |clamp| clamp.taken(amount, vitals.max));
        let left = vitals.lower(amount, MOB_LEAST);
        if left.is_none() {
            self.minion_falls(target, now);
        }
        let event = WorldEvent::MobHit {
            mob: target,
            attacker: dealer.entity,
            kind: dealer.kind,
            health_after: left.unwrap_or(0.0),
            died: left.is_none(),
            provoked: false,
            amount,
            critical: struck.critical,
            text: struck.hit.damage.text,
            yaw: self.yaw(target).unwrap_or(0.0),
            stopped: None,
            form: struck.hit.form,
            owner: None,
            creature: self.ents.minion.contains_key(&target),
        };
        out.events.extend(self.to_viewers(target, &event));
        left.is_none()
    }

    /// A drain's tick of `amount` on the minion or body `target` at `now` ([`crate::effects`]): it
    /// loses it, its health told to those who see it, or, left under 1, it dies a minion's death,
    /// heard by its triggers and told as its own death's hit, the kill of no one, a creature's
    /// for a minion alone (FACT `FUN_140674200`; how the exe's kill of cause 4/7 shows is
    /// UNKNOWN).
    pub(crate) fn drain_minion(
        &mut self,
        target: EntityId,
        amount: f64,
        now: Instant,
    ) -> Vec<Outgoing> {
        let yaw = self.yaw(target).unwrap_or(0.0);
        let Some(vitals) = (self.ents.vitals.get_mut(&target)).filter(|vitals| vitals.alive())
        else {
            return Vec::new();
        };
        let event = match vitals.lower(amount, DRAIN_LEAST) {
            Some(health) => WorldEvent::MobHealth {
                mob: target,
                health,
            },
            None => {
                self.minion_falls(target, now);
                self.hear(target, Heard::Died { killer: NO_CASTER });
                WorldEvent::MobHit {
                    mob: target,
                    attacker: NO_CASTER,
                    kind: HitKind::Mob,
                    health_after: 0.0,
                    died: true,
                    provoked: false,
                    amount,
                    critical: false,
                    text: 0,
                    yaw,
                    stopped: None,
                    form: HitForm::Effect {
                        names_holder: true,
                        flags: 0,
                    },
                    owner: None,
                    creature: self.ents.minion.contains_key(&target),
                }
            }
        };
        self.to_viewers(target, &event)
    }

    /// The death of the minion `target` at `now` ([`Sim::minion_hurt`], [`Sim::drain_minion`]): its
    /// health 0, and its removal at the first tick past [`DEATH_LINGER`] on.
    fn minion_falls(&mut self, target: EntityId, now: Instant) {
        if let Some(vitals) = self.ents.vitals.get_mut(&target) {
            vitals.now = 0.0;
        }
        self.ents.remove_by(target, now + DEATH_LINGER);
    }

    /// The death tail of the hit of `killer`'s player that took the mob `id` to 0 at `now`, the
    /// only writer of its 0 vitals and its dead state: it stops where it fell, its body goes after
    /// tuning.yaml's `combat.remove_after_death_ms`, and its death waits on [`Sim::mob_deaths`]
    /// for its kill and its loot; a piñata's loot waits on [`Sim::broken_pinatas`], a Titan's live
    /// summons on [`Sim::summons_leave`].
    fn mob_dies(&mut self, id: EntityId, killer: Option<SessionId>, now: Instant) {
        let tuning = self.content.data.tuning();
        let found = (self.ents.vitals.get_mut(&id), self.ents.brain.get_mut(&id));
        let (Some(vitals), Some(mind)) = found else {
            return;
        };
        vitals.now = 0.0;
        mind.ai.die(now);
        mind.remove_at = Some(now + tuning.combat.remove_after_death);
        let tower = crate::tower::TowerData::builtin();
        let titan = (self.ents.spawned.get(&id)).is_some_and(|own| tower.is_titan(&own.prefab));
        if titan {
            self.leaving.push((now + tower.summons_leave(), id));
        }
        let at = mind.ai.position(now);
        let pinata = mind.pinata.take();
        let thrown = pinata.is_some();
        if let Some(pinata) = pinata {
            self.broken_pinatas.push((pinata, at));
        }
        self.mob_deaths.push(MobDeath {
            mob: id,
            prefab: (self.ents.spawned.get(&id)).map_or_else(String::new, |own| own.prefab.clone()),
            tags: self.ents.tags.get(&id).cloned().unwrap_or_default(),
            at,
            killer,
            boss: mind.boss_of,
            pinata: thrown,
        });
    }

    /// An admin's kill of the live mob `id` at `now`, credited to the player of `killer`
    /// (`trvctl mob kill`): the death of a hit that takes it to 0 ([`Sim::mob_dies`]), heard by
    /// the triggers near it, told to those shown it as that hit, and then everything a death
    /// brings, a boss's dungeon cleared among it. Nothing for a mob dead or gone.
    pub(crate) fn admin_kill(
        &mut self,
        id: EntityId,
        killer: SessionId,
        now: Instant,
    ) -> Vec<Outgoing> {
        let alive = (self.ents.vitals.get(&id)).is_some_and(Vitals::alive);
        let Some(attacker) = self.players.get(&killer).map(|player| player.entity) else {
            return Vec::new();
        };
        if !alive || self.ents.dead(id) || !self.ents.brain.contains_key(&id) {
            return Vec::new();
        }
        let amount = self.ents.vitals.get(&id).map_or(0.0, Vitals::now);
        let was_moving = (self.ents.brain.get(&id)).is_some_and(|mind| mind.ai.moving());
        self.mob_dies(id, Some(killer), now);
        // Its f2 triggers hear the killing hit as a landed one's do.
        self.hear(id, Heard::Died { killer: attacker });
        self.hear_near_death(id, now);
        let Some(mind) = self.ents.brain.get(&id) else {
            return Vec::new();
        };
        let event = WorldEvent::MobHit {
            mob: id,
            attacker,
            kind: HitKind::Ability,
            health_after: 0.0,
            died: true,
            provoked: false,
            amount,
            critical: false,
            text: 0,
            yaw: mind.ai.yaw(),
            stopped: was_moving.then(|| mind.ai.position(now)),
            form: HitForm::Direct,
            owner: None,
            creature: true,
        };
        self.to_all(&event)
    }

    /// The kills `death` counts for its killer: none with [`NO_KILL_CREDIT`] (INFERRED from its
    /// name: the client has no reader of it, FACT), which also pays no experience, else one, a
    /// boss's too.
    pub(crate) fn kills_of(death: &MobDeath) -> u32 {
        let credit = !(death.tags.iter()).any(|tag| tag.eq_ignore_ascii_case(NO_KILL_CREDIT));
        u32::from(credit)
    }

    /// The live mobs each Titan dead by `now` less shadow_tower.yaml's `summons_leave_after` owns
    /// go with what they cast ([`Sim::take_away`]), with no death or kill; until then they act,
    /// and what they cast flies on (OBSERVED 103-463 capture: 5 of 5
    /// live summons removed alive 0.60 to 1.18 s after their Titan's death, a bolt hitting at
    /// +0.48 s and the Sawblade twice).
    pub(crate) fn summons_leave(&mut self, now: Instant) -> Vec<Outgoing> {
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.leaving)
            .into_iter()
            .partition(|(at, _)| *at <= now);
        self.leaving = later;
        let titans: Vec<EntityId> = due.into_iter().map(|(_, titan)| titan).collect();
        let minds = self.ents.brain.iter();
        let owned = minds.filter(|(_, mind)| {
            mind.view.owner.is_some_and(|owner| titans.contains(&owner)) && !mind.ai.dead()
        });
        let owned: Vec<EntityId> = owned.map(|(&mob, _)| mob).collect();
        if owned.is_empty() {
            return Vec::new();
        }
        self.take_away(owned, now)
    }

    /// A landing of `amount` of `struck` on the player of `session`, every player present told:
    /// it loses health ([`Sim::wound`]), and a death or a knockout follows ([`Sim::fell`]); a save
    /// is heard by its triggers. A mob's push on it takes `guard`, its damage modifiers' push
    /// factors ([`crate::effects`]'s shield). Whether the hit ends there.
    fn player_hurt(
        &mut self,
        session: SessionId,
        struck: &Struck<'_>,
        (amount, guard): (f64, Option<[f32; 2]>),
        out: &mut Landing,
    ) -> bool {
        let dealer = &struck.hit.dealer;
        let mobs = self.ents.brain.contains_key(&dealer.root);
        let saveless = mobs && struck.hit.damage.passes_shields;
        let blow = (amount, saveless, struck.moved);
        let Some((before, after, wounded)) = self.wound(session, blow, struck.now) else {
            return true;
        };
        let saved = wounded == Wounded::Saved;
        let ended = matches!(wounded, Wounded::Killed | Wounded::KnockedOut);
        if ended && !matches!(dealer.kind, HitKind::Mob | HitKind::Trap) {
            debug!(attacker = %dealer.entity, victim = %struck.target, ?wounded, "a player's hit to 0");
        }
        // A mob's chain's hit on a player who lives on pushes it, on from its own velocity
        // (module docs of crate::combat).
        let away = (dealer.at).map(|from| std::array::from_fn(|k| struck.feet[k] - from[k]));
        let velocity = self.players.get(&session).map_or([0.0; 3], |p| p.velocity);
        let mut pushed = struck.hit.damage;
        if let Some([strength, floor]) = guard {
            pushed.knockback *= strength;
            pushed.knockback_min *= floor;
            pushed.knockback_from = 0;
        }
        let push = match (dealer.along.or(away), self.combat_stats(struck.target)) {
            (Some(away), Some(stats)) if mobs && !struck.moved && wounded == Wounded::Hurt => {
                knockback(
                    &pushed,
                    before - after,
                    f64::from(stats.stat(MAX_HEALTH)),
                    stats.stat(STABILITY),
                    away,
                    velocity,
                )
            }
            _ => None,
        };
        let hurt = WorldEvent::PlayerHurt {
            victim: struck.target,
            attacker: dealer.entity,
            kind: dealer.kind,
            health_after: after,
            // A save tells the whole blow (OBSERVED: above the last told health, 6 of 6).
            amount: if saved { amount } else { before - after },
            critical: struck.critical,
            text: struck.hit.damage.text,
            saved: saved.then_some(struck.now),
            form: struck.hit.form,
            push,
        };
        // The hit's own `CancelFishing` resets its client: its cast ends at the next look, told
        // nothing more (`crate::fishing`).
        if let Some(cast) = (self.players.get_mut(&session)).and_then(|p| p.cast.as_mut()) {
            cast.hit = true;
        }
        let from = dealer.at.unwrap_or(struck.feet);
        let died = self.fell(wounded, (session, &struck.sessions), dealer.entity, from);
        out.events.extend(tell(&struck.sessions, hurt, died));
        if saved {
            self.hear(struck.target, Heard::Saved);
        }
        // Its 0x12C's f3 hears a hit of at least 1 it lives through, a save's too, as a mob's.
        let max = self
            .ents
            .vitals
            .get(&struck.target)
            .map(|vitals| vitals.max);
        if let Some(max) = max.filter(|_| !ended && amount >= 1.0 && struck.hit.heard()) {
            let fell = Heard::Fell {
                by: dealer.entity,
                effect: struck.hit.damage.flags & EFFECT_HIT_FLAG != 0,
                before,
                after,
                max,
            };
            self.hear(struck.target, fell);
        }
        ended
    }

    /// `amount` off the player of `session` at `now` ([`crate::combat`]): its health before and
    /// after as the hit shows it, and what the hit did. It is the only maker of a player's save,
    /// death and knockout. Below 1 it is left at 1 when [`SAVE_GAP`] passed since its last save or
    /// it had at least [`SAVE_SHARE`] of its most, every player alike, and holds no death-save
    /// block (FACT `FUN_1408c2750`, whose 0x02 f12 world entry clears and a 0x2C4 sets). Else it
    /// dies (0, its regeneration stopped, its death begun), or with the deaths switch off it is
    /// knocked out, whole again and shown at 1; either forgets its last save (FACT `FUN_1408bfb90`:
    /// f11 back to −10). Its regeneration goes on through a hurt or a save, as the client's does
    /// (`Instance::regenerate`), and one that took 1 or more opens its hit window for
    /// `combat.hit_window_ms` (module docs), unless a damage share `moved` it. A hit `saveless`, a
    /// mob's chain's with f24 set, is never saved (FACT `FUN_1408bfb90`: rec+0x8C; a player's
    /// chain's stays as it was). `None` for one not here.
    fn wound(
        &mut self,
        session: SessionId,
        (amount, saveless, moved): (f64, bool, bool),
        now: Instant,
    ) -> Option<(f64, f64, Wounded)> {
        let combat = &self.content.data.tuning().combat;
        let deaths = self.deaths;
        let player = self.players.get_mut(&session)?;
        let vitals = self.ents.vitals.get_mut(&player.entity)?;
        player.regenerate(vitals, now);
        let before = vitals.now;
        let lived = vitals
            .lower(amount, PLAYER_LEAST)
            .map(|after| (after, Wounded::Hurt))
            .or_else(|| {
                let due = before >= vitals.max * SAVE_SHARE
                    || player
                        .last_save
                        .is_none_or(|at| now.duration_since(at) >= SAVE_GAP);
                // A held death-save block is the exe's 0x02 f12 bit 4 (FACT `FUN_14066f780`).
                let blocked = (self.effects.on(player.entity))
                    .any(|held| held.component == SAVE_BLOCK_COMPONENT);
                // So is an explorer's 0x02 f12 (crate::geode::explorer).
                let due = due && !saveless && !blocked && player.explorer.is_none();
                due.then(|| {
                    vitals.now = PLAYER_LEAST;
                    player.last_save = Some(now);
                    (PLAYER_LEAST, Wounded::Saved)
                })
            });
        if let Some((after, wounded)) = lived {
            if before - after >= 1.0 && !moved {
                player.hit_window = Some(now + combat.hit_window);
            }
            return Some((before, after, wounded));
        }
        player.last_save = None;
        // An explorer's death is the cave's, whose G.A.S. no knockout refills.
        if !deaths && player.explorer.is_none() {
            vitals.now = vitals.max;
            return Some((before, 1.0, Wounded::KnockedOut));
        }
        vitals.now = 0.0;
        player.death = Some(Death::at(now));
        player.died_at = Some(now);
        Some((before, 0.0, Wounded::Killed))
    }

    /// The fall of the living player of `session` out of its minigame's map at `now`
    /// ([`crate::void_rescue`]): all its health taken by no one's hit, never saved, then its death
    /// or knockout as a hit's ([`Sim::fell`]), every player present told. Nothing for one gone.
    pub(crate) fn fall_out(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        self.fall_dead(session, now, HitForm::Direct, None)
    }

    /// The fall of the living player of `session` below its world's kill plane at `now`
    /// ([`crate::void_rescue`]): as [`Sim::fall_out`], but its hit an effect's named by no one
    /// whose flags are `cause`, which shows as `DamageReceived (0, 0, 0, cause)` with its hit
    /// window, and its dying effects facing nowhere (OBSERVED, notes/sky/timeline.md section 6.6:
    /// `DamageReceived (0, 0, 0, 4)`, `SetHitInvincibility (2)`, `PlayDyingEffects (2, (0, 0, 0),
    /// 1.0, 4.0)`; the effect path's form FACT, [`HitForm::Effect`]).
    pub(crate) fn fall_into_void(
        &mut self,
        session: SessionId,
        now: Instant,
        cause: i64,
    ) -> Vec<Outgoing> {
        let form = HitForm::Effect {
            names_holder: false,
            flags: cause,
        };
        self.fall_dead(session, now, form, Some([0.0; 3]))
    }

    /// A fall's death of the living player of `session` at `now`: its hit in `form`, its dying
    /// effects facing `facing` where given, else away from where it fell ([`Sim::fall_out`]).
    fn fall_dead(
        &mut self,
        session: SessionId,
        now: Instant,
        form: HitForm,
        facing: Option<[f32; 3]>,
    ) -> Vec<Outgoing> {
        let Some(player) = self.players.get(&session) else {
            return Vec::new();
        };
        let (victim, at) = (player.entity, player.position.to_array());
        let amount = self
            .ents
            .vitals
            .get(&victim)
            .map_or(0.0, |vitals| vitals.max);
        let Some((before, after, wounded)) = self.wound(session, (amount, true, true), now) else {
            return Vec::new();
        };
        let hurt = WorldEvent::PlayerHurt {
            victim,
            attacker: NO_CASTER,
            kind: HitKind::Trap,
            health_after: after,
            amount: before - after,
            critical: false,
            text: 0,
            saved: None,
            form,
            push: None,
        };
        let sessions: Vec<SessionId> = self.players.keys().copied().collect();
        let mut died = self.fell(wounded, (session, &sessions), NO_CASTER, at);
        if let (Some(WorldEvent::PlayerDied { away, .. }), Some(facing)) = (&mut died, facing) {
            *away = facing;
        }
        tell(&sessions, hurt, died)
    }

    /// What follows a hurt of the player of `session` by `killer` from `from`, as `wounded` says:
    /// its death, which leaves a tombstone where it fell that `told` are told of (none for a
    /// Pinnacle's dead, whom the server raises, or in a minigame; ours), or its knockout to the
    /// spawn ([`Sim::comeback`]). A cave's death whose hook handles it tells nothing here: it is
    /// noted, and the cave's tick answers it (`crate::geode::hooks::on_tick`).
    fn fell(
        &mut self,
        wounded: Wounded,
        (session, told): (SessionId, &[SessionId]),
        killer: EntityId,
        from: [f32; 3],
    ) -> Option<WorldEvent> {
        let player = self.players.get(&session)?;
        match wounded {
            Wounded::Hurt | Wounded::Saved => None,
            Wounded::Killed => {
                let fell_at = player.position.to_array();
                // A cave's death is its own: no tombstone, no respawn (crate::geode::hooks).
                let cave = crate::geode::hooks::on_player_death(self, session, fell_at);
                if cave == crate::geode::hooks::DeathHandling::Handled {
                    self.player_deaths.push((session, fell_at));
                    return None;
                }
                let player = self.players.get(&session)?;
                let raised = self.in_pinnacle(player.position);
                let stone = !raised && self.world_type != MINIGAME_WORLD_TYPE;
                let tombstone = stone.then(|| Tombstone {
                    entity: self.ids.next(),
                    position: player.position.to_array(),
                    yaw: player.rotation.yaw,
                });
                let died = WorldEvent::PlayerDied {
                    victim: player.entity,
                    killer,
                    away: away(from, player.position.to_array()),
                    raised,
                    tombstone,
                };
                let death = self.players.get_mut(&session)?.death.as_mut();
                if let (Some(death), Some(tombstone)) = (death, tombstone) {
                    death.tombstone = Some((tombstone, told.to_vec()));
                }
                // Noted for the delve hook (`crate::delves::hooks::on_player_death`).
                self.player_deaths.push((session, fell_at));
                Some(died)
            }
            Wounded::KnockedOut => Some(WorldEvent::Knockout {
                victim: player.entity,
                health: self.ents.vitals.get(&player.entity)?.max,
                spawn: self.comeback(player.entity, player.position),
            }),
        }
    }

    /// The experience of a kill at `zone` for the player of `session`, `kills` of them its own:
    /// tuning.yaml's `xp.kill` of the zone level its class counts ([`Xp::counted`] with
    /// `level_cap`), times `xp.boss`'s kills for the boss of a lair or a dungeon (`boss`), told to
    /// every player present ([`Sim::experience`]).
    pub(crate) fn kill_experience(
        &mut self,
        session: SessionId,
        zone: ZoneLevel,
        boss: Option<KitClass>,
        kills: u32,
    ) -> Vec<Outgoing> {
        let xp = &self.content.data.tuning().xp;
        let times = match boss {
            Some(KitClass::Large) => xp.boss.dungeon,
            Some(_) => xp.boss.lair,
            None => 1.0,
        };
        let capped = xp.level_cap;
        self.experience(session, (Row::Kill, capped), zone, times, kills)
    }

    /// The experience of clearing a lair or a dungeon of `class` at `zone` for the player of
    /// `session`: tuning.yaml's `xp.lair` of the zone level its class counts, or `per_kill` times
    /// its `xp.kill` where the world's file gives that (`Instance::lair_per_kill`), capped as a
    /// kill's while `cap_clears`, a large dungeon's `dungeon_factor` times that, told to every
    /// player present ([`Sim::experience`]).
    pub(crate) fn clear_experience(
        &mut self,
        session: SessionId,
        zone: ZoneLevel,
        class: KitClass,
        per_kill: Option<f64>,
    ) -> Vec<Outgoing> {
        let xp = &self.content.data.tuning().xp;
        let times = if class == KitClass::Large {
            xp.dungeon_factor
        } else {
            1.0
        };
        let capped = xp.level_cap && xp.cap_clears;
        match per_kill {
            Some(per_kill) => {
                self.experience(session, (Row::Kill, capped), zone, times * per_kill, 0)
            }
            None => self.experience(session, (Row::Lair, capped), zone, times, 0),
        }
    }

    /// `times` lair clears' experience for the player of `session` at `zone`, counted, capped,
    /// boosted and slowed as a clear's ([`Sim::clear_experience`]); at the highest zone its class
    /// level is recommended for where `zone` is none (an adventure's completion in a hub or a
    /// club world, ours).
    pub(crate) fn lair_experience(
        &mut self,
        session: SessionId,
        zone: Option<ZoneLevel>,
        times: f64,
    ) -> Vec<Outgoing> {
        let Some(player) = self.players.get(&session) else {
            return Vec::new();
        };
        let level = (player.progress.get(&player.class)).map_or(1, |class| class.level);
        let zone = zone.unwrap_or_else(|| ZoneLevel::highest_for_class(level));
        let xp = &self.content.data.tuning().xp;
        let capped = xp.level_cap && xp.cap_clears;
        self.experience(session, (Row::Lair, capped), zone, times, 0)
    }

    /// The experience of a quest's end for the player of `session`: `official`
    /// ([`Sim::fixed_experience`]).
    pub(crate) fn quest_experience(&mut self, session: SessionId, official: f64) -> Vec<Outgoing> {
        self.fixed_experience(session, official, 0)
    }

    /// `official` experience of `kills` for the player of `session`, a fixed mob's kill's or a
    /// quest end's: times its ExperienceBoost modifiers' factor, slowed ([`Xp::slowed`]), told to
    /// every player present; nothing when it is not here, or for none of either.
    pub(crate) fn fixed_experience(
        &mut self,
        session: SessionId,
        official: f64,
        kills: u32,
    ) -> Vec<Outgoing> {
        let Some(player) = self.players.get(&session) else {
            return Vec::new();
        };
        let boosted = official * self.experience_factor(player);
        let amount = (self.content.data.tuning().xp).slowed(boosted);
        if amount == 0 && kills == 0 {
            return Vec::new();
        }
        let gained = self.grant(session, amount, kills);
        gained
            .map(|gained| self.to_all(&gained))
            .unwrap_or_default()
    }

    /// `times` the amount of `row` at the zone level the player of `session` counts at `zone`
    /// ([`Xp::counted`], at most its active class's while `capped`), times the difficulty pay of
    /// `zone` over that level ([`crate::data::Above::factor`]) and its ExperienceBoost modifiers'
    /// factor ([`crate::stats::StatSheet::experience_factor`]), slowed ([`Xp::slowed`]): its grant
    /// of `kills`, told to every player present; nothing when it is not here, or for none of
    /// either.
    fn experience(
        &mut self,
        session: SessionId,
        (row, capped): (Row, bool),
        zone: ZoneLevel,
        times: f64,
        kills: u32,
    ) -> Vec<Outgoing> {
        let Some(player) = self.players.get(&session) else {
            return Vec::new();
        };
        let class = player
            .progress
            .get(&player.class)
            .copied()
            .unwrap_or_default();
        let (data, counted) = (&self.content.data, Xp::counted(zone, class.level, capped));
        let xp = &data.tuning().xp;
        let row = match row {
            Row::Kill => &xp.kill,
            Row::Lair => &xp.lair,
        };
        let above = xp.above.factor(zone, counted, data.mob_tiers());
        let official = f64::from(row[usize::from(counted.get())]) * times * above;
        let amount = xp.slowed(official * self.experience_factor(player));
        if amount == 0 && kills == 0 {
            return Vec::new();
        }
        let Some(gained) = self.grant(session, amount, kills) else {
            return Vec::new();
        };
        self.to_all(&gained)
    }

    /// `player`'s experience factor: its ExperienceBoost modifiers'
    /// ([`crate::stats::StatSheet::experience_factor`]), +1 in a Bonus XP week ([`Sim::bonus_xp`]).
    fn experience_factor(&self, player: &super::Player) -> f64 {
        player.stats.experience_factor() + if self.bonus_xp { 1.0 } else { 0.0 }
    }

    /// `amount` experience of `kills` for the active class of `session`'s player
    /// (crate::progress), none past a trial's cap ([`crate::Progress::earned`]): its
    /// [`WorldEvent::ExperienceGained`] with what counted; `None` when it is not here.
    fn grant(&mut self, session: SessionId, amount: u32, kills: u32) -> Option<WorldEvent> {
        let player = self.players.get_mut(&session)?;
        let class = player.class;
        let before = player.progress.get(&class).copied().unwrap_or_default();
        let (progress, levels, amount) = before.earned(amount, player.trial);
        player.progress.insert(class, progress);
        Some(WorldEvent::ExperienceGained {
            player: player.entity,
            class,
            amount,
            progress,
            levels,
            kills,
        })
    }

    /// A heal's s1.f8 on `holder`, a player's or nothing: its last death save forgotten, as a
    /// death forgets it, so that its next lethal hit is saved (FACT `FUN_1408c1be0`, health f11 to
    /// −10), its owner told.
    pub(crate) fn rearm_save(&mut self, holder: EntityId) -> Option<Outgoing> {
        let session = *self.ents.session.get(&holder)?;
        self.players.get_mut(&session)?.last_save = None;
        Some(Outgoing::new(
            session,
            WorldEvent::SaveRearmed { player: holder },
        ))
    }

    /// `heal` by `healer` on `target` at `now` (module docs): f1 of the target's most and f7
    /// restored up to the most, those who see the target told when it restored any
    /// ([`Sim::to_viewers`]); on a player f3 of its most energy and f2 too, as a whole number
    /// (ours: the restore `FUN_1408c05b0` was not read), the player told. Its effects are its
    /// caller's to put on, before it.
    pub(crate) fn heal(
        &mut self,
        target: EntityId,
        healer: EntityId,
        heal: &HealingParameters,
        now: Instant,
    ) -> Vec<Outgoing> {
        let mut events = Vec::new();
        // A player's regeneration first, so that the heal adds to where its client is.
        if let Some(&session) = self.ents.session.get(&target)
            && let Some(player) = self.players.get_mut(&session)
            && let Some(vitals) = self.ents.vitals.get_mut(&target)
        {
            player.regenerate(vitals, now);
        }
        if let Some(vitals) = self.ents.vitals.get_mut(&target) {
            let amount = f64::from(heal.health_share) * vitals.max + heal.health as f64;
            let before = vitals.now();
            let gained = vitals.restore(amount);
            let (after, max) = (vitals.now(), vitals.max);
            if gained > 0.0 {
                let healed = WorldEvent::Healed {
                    target,
                    healer,
                    amount: gained,
                    health_after: after,
                };
                events.extend(self.to_viewers(target, &healed));
                events.extend(self.rescale(target));
            }
            let healed = Heard::Healed {
                healer,
                before,
                after,
                max,
            };
            self.hear(target, healed);
        }
        let restores_energy = heal.energy_share != 0.0 || heal.energy != 0;
        if let Some(&session) = self.ents.session.get(&target).filter(|_| restores_energy)
            && let Some(player) = self.players.get_mut(&session)
            && player.death.is_none()
        {
            let stats = player.energy_stats();
            let energy = player.energy(now);
            let value =
                (energy.value() + heal.energy_share * stats.max + heal.energy as f32) as i32;
            if let Some(energy) = energy.set(value, stats) {
                let set = WorldEvent::EnergySet {
                    player: target,
                    energy,
                };
                events.push(Outgoing::new(session, set));
                self.hear_energy(target, energy, stats.max_integer());
            }
        }
        events
    }

    /// The player `target` loses `amount` energy at `now`, an effect hit's
    /// ([`libretrv_content::tables::DamageInfo::energy`]), down to 0 at most (ours): what it is
    /// told.
    fn lose_energy(&mut self, target: EntityId, amount: i64, now: Instant) -> Vec<Outgoing> {
        let session = self.ents.session.get(&target).copied();
        let player = session.and_then(|session| Some((session, self.players.get_mut(&session)?)));
        let Some((session, player)) = player.filter(|(_, player)| player.death.is_none()) else {
            return Vec::new();
        };
        let stats = player.energy_stats();
        let energy = player.energy(now);
        let whole = energy.integer();
        // A hit's loss stops at 0, or where a debt already stood; N-Charge's goes on into debt down
        // to the set's −75 (FACT `FUN_1408c2470`, the int path a cloud's f19 takes, ncharge-fuel §6).
        let floor = match stats.pool {
            crate::energy::Pool::NCharge => i64::from(crate::energy::MIN_ENERGY),
            crate::energy::Pool::Energy => i64::from(whole.min(0)),
        };
        let left = i64::from(whole).saturating_sub(amount).max(floor);
        let Some(energy) = energy.set(i32::try_from(left).unwrap_or(0), stats) else {
            return Vec::new();
        };
        self.hear_energy(target, energy, stats.max_integer());
        let set = WorldEvent::EnergySet {
            player: target,
            energy,
        };
        vec![Outgoing::new(session, set)]
    }

    /// Lands every effect hit waiting in the store at `now`, in order, those their landings queue
    /// after them, at most [`MAX_EFFECT_HITS`] (module docs): what the players are told and the
    /// spawns their f16 asked for.
    pub(crate) fn land_effect_hits(&mut self, now: Instant) -> Landed {
        let mut landed = Landed::default();
        let (mut count, mut dropped) = (0usize, 0usize);
        loop {
            let waiting = self.effects.take_hits();
            if waiting.is_empty() {
                break;
            }
            for hit in waiting {
                if count >= MAX_EFFECT_HITS {
                    dropped += 1;
                    continue;
                }
                count += 1;
                landed.extend(self.land_effect_hit(&hit, now));
            }
        }
        if dropped > 0 {
            debug!(dropped, "effect hits past one landing's most; dropped");
        }
        landed
    }

    /// One effect hit at `now`: the effect path's form, the target's side, damage
    /// type 4 resolved to its caster's class's among it, then its f16 unless nothing landed.
    fn land_effect_hit(&mut self, hit: &EffectHit, now: Instant) -> Landed {
        let mut landed = Landed::default();
        let content = Arc::clone(&self.content);
        let Some(params) = hit.params(&content) else {
            return landed;
        };
        // One cast by no one is dealt by no one on a minion or a fuse (`Sim::land`), and on a
        // player as a trap's, rolling nothing (`crate::traps`).
        let minion = self.ents.owner.contains_key(&hit.holder);
        let player = self.ents.session.contains_key(&hit.holder);
        let nobody = (hit.caster == NO_CASTER && (minion || player)).then(|| Dealer {
            kind: if player { HitKind::Trap } else { HitKind::Mob },
            ..Dealer::nobody()
        });
        let Some(mut dealer) = self.dealer_of(hit.caster, None, now).or(nobody) else {
            debug!(effect = %hit.effect, part = ?hit.part, "an effect's hit without its caster; skipped");
            return landed;
        };
        // One whose effect a minion's effect applied, the lasher's aura's, is the minion's (ours).
        let parent = self
            .effects
            .get(hit.effect)
            .and_then(|effect| effect.parent);
        dealer.by = parent
            .and_then(|parent| self.effects.get(parent))
            .map(|parent| parent.holder)
            .filter(|holder| self.ents.minion.contains_key(holder));
        // The effect path (`FUN_1406699a0`): flags | 1, the attacker in +0x38 on its own holder
        // alone.
        let mut info = params.hit;
        info.flags |= EFFECT_HIT_FLAG;
        // A player's own cost is no critical hit at any chance and rolls no dice, as a trap's, so
        // it doubles only at a double chance of 100 % or more (ours, INFERRED from the fixed shares
        // every text gives).
        let own_cost = player && hit.caster == hit.holder;
        if own_cost {
            info.critical = 0.0;
        }
        let form = HitForm::Effect {
            names_holder: hit.caster == hit.holder || hit.caster == NO_CASTER,
            flags: info.flags,
        };
        let tags = content
            .prefabs
            .get(&hit.prefab)
            .map_or(&[][..], |found| &found.tags);
        let blow = Hit {
            dealer,
            damage: info,
            form,
            tags,
            spike: false,
        };
        let rolls = if dealer.kind == HitKind::Trap || own_cost {
            Rolls::Never
        } else {
            Rolls::Own
        };
        let owner = self.second_holder(&params, hit.holder, hit.caster);
        if info.energy != 0 && player {
            landed
                .events
                .extend(self.lose_energy(hit.holder, info.energy, now));
        }
        let Some(landing) = self.land(hit.holder, &blow, now, rolls) else {
            return landed;
        };
        landed.events.extend(landing.events);
        if !params.on_hit.is_empty() {
            let who = (hit.holder, hit.caster, None);
            let applied = self.apply_queued(who, &params.on_hit, Via::Hit, now);
            landed.events.extend(applied.events);
            landed.spawns.extend(applied.spawns);
        }
        if let Some(owner) = owner {
            let applied =
                self.apply_queued((owner, owner, None), &params.second_effect, Via::Hit, now);
            landed.events.extend(applied.events);
            landed.spawns.extend(applied.spawns);
        }
        landed
    }
}

impl Sim {
    /// The critical chance the 0x2DA effects `dealer` holds add to its hit on `target`: each whose
    /// dealer tags `dealer` holds and target tags `target` holds
    /// ([`libretrv_content::tables::CritOnTags`]; FACT
    /// `FUN_140696a30`, `FUN_140696820`).
    fn crit_on_tags(&self, dealer: EntityId, target: EntityId) -> f32 {
        let holds = |who: EntityId, tags: &[String], all: bool| {
            let held = |tag: &String| self.holds_tag(who, tag);
            tags.is_empty()
                || if all {
                    tags.iter().all(held)
                } else {
                    tags.iter().any(held)
                }
        };
        let rule = |prefab: &str| match &self.content.prefabs.get(prefab)?.effect.as_ref()?.detail {
            EffectDetail::CritOnTags(rule) => Some(rule),
            _ => None,
        };
        (self.effects.on(dealer))
            .filter(|effect| effect.component == CRIT_ON_TAGS_COMPONENT)
            .filter_map(|effect| rule(&effect.prefab))
            .filter(|rule| holds(dealer, &rule.dealer, rule.dealer_all))
            .filter(|rule| holds(target, &rule.target, rule.target_all))
            .map(|rule| rule.chance)
            .sum()
    }
}
