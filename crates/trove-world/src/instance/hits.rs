//! The target's side of every hit on a mob or a player, and the effects' hits
//! (docs/abilities-plan.md step 5; [`crate::combat`]).
//!
//! A strike's hits on mobs and, in a PvP world, on players, a mob's swing or bullet on a player, a
//! damage over time's hits ([`crate::effects`]) and the hits of a player's bullets and of the
//! ability entities ([`crate::ability_entities`]) all land here, each with its damage as its dealer
//! deals it ([`Dealer::deals`], which the hit asks itself): the formula's two halves, then each
//! landing (two on a double hit) through the target's shields ([`crate::effects`]), then its health
//! and its events. The shields a landing used up go after the hit, with their removals. A hit its
//! dealer deals nothing of lands nothing, and `Sim::hit_mob` and `Sim::hit_player` answer
//! `None` for it.
//!
//! A dealer is on one of two paths ([`HitPath`]). On the engine's, an effect's hit and a bullet's
//! or an explosion's, damage type 4 takes the dealer's class's
//! ([`crate::combat::class_preferred`]), and a landing that takes nothing tells only the attacker's
//! player ([`WorldEvent::NothingDealt`]) and leaves the target as it was, unprovoked. On today's, a
//! strike's and a mob's swing or bullet, both stay as they were before step 5 (the plan's rule that
//! every ability the engine does not run keeps today's path): type 4 as it is, and a landing of 0
//! lands as a hit of 0, unless a shield took it to nothing.
//!
//! An effect's hit takes its caster as its attacker: a player of the instance (its class's
//! preferred type, [`HitKind::Ability`]) or one of its mobs until its removal (no class,
//! [`HitKind::Mob`]). Every hit on a player reads the instance's deaths switch, which the
//! registry sets on every instance (`Instance::set_deaths`). Its f16 is applied to the target
//! after the hit (INFERRED: the order inside `FUN_1408bfb90` was not read), also when the hit took
//! nothing, as a hit's ([`crate::effects::Via::Hit`], no source). What that apply leads to comes
//! with the landing ([`Landed`]): its events, the hits of the damage over time it adds, landed
//! after it, and the spawns a 0x11A among it asks for, which the landing's caller hands to
//! `Instance::run_spawns`; its steps stay its own.
//!
//! The engine's hits, an effect's and a bullet's or an explosion's, land through
//! `Sim::engine_hit`: on a mob of the instance through `Sim::hit_mob`, on a player
//! through `Sim::hit_player`, rolling the instance's own dice (ours: one per instance, as the
//! deaths switch; they land at its tick or in a chain of its, outside a strike, which rolls the
//! registry's). A bullet's or an explosion's dealer is its caster's `Sim::dealer` as a shot's
//! (`Dealer { kind: HitKind::Shot, ..dealer }`, so that troved writes the projectile form
//! (0, P, P, 0) and not an ability's; [`crate::ability_entities`]), in [`HitForm::Direct`]. A hit
//! on a target that is neither a player nor a mob of the instance lands nothing (ours: an ability
//! entity has no health here), and neither does a hit its dealer deals nothing of: `engine_hit`
//! answers `None` for both, and neither applies its f16 nor spawns.

use std::sync::Arc;
use std::time::Instant;

use tracing::debug;
use trove_content::tables::DamageInfo;

use super::{Sim, Wounded, after_hurt, tell, wound};
use crate::class::ClassId;
use crate::combat::{
    CombatStats, HitForm, HitKind, PreferredType, class_preferred, damage_dealt, damage_taken,
};
use crate::content::WorldContent;
use crate::effects::{EFFECT_HIT_FLAG, EffectHit, Incoming, MAX_EFFECT_HITS, SpawnRequest, Via};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};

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

/// Which rules a hit's damage follows (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HitPath {
    /// A strike's, or a mob's swing or bullet: the forms they had before step 5, type 4 as it is
    /// and a landing of 0 a hit of 0 (the plan's rule).
    Today,
    /// An effect's hit, or a bullet's or an explosion's: type 4 resolved, and a landing that takes
    /// nothing tells its attacker's player alone.
    Engine,
}

/// Who deals a hit, as its target's side reads it ([`Sim::dealer`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Dealer {
    /// Its entity, the attacker the events name.
    pub(crate) entity: EntityId,
    /// Its player's session, which a landing that took nothing tells; `None` for a mob.
    pub(crate) session: Option<SessionId>,
    /// Its stats.
    pub(crate) stats: CombatStats,
    /// Where it stands, its feet; `None` where that is not known (a bullet whose mob is gone).
    pub(crate) at: Option<[f32; 3]>,
    /// What hit, in the events.
    pub(crate) kind: HitKind,
    /// Its class's preferred damage type, for type 4: [`PreferredType::Classless`] for a mob.
    pub(crate) preferred: PreferredType,
    /// Which rules its hits follow.
    pub(crate) path: HitPath,
}

impl Dealer {
    /// `info` as this dealer deals it (module docs), which `Sim::hit_mob` and
    /// `Sim::hit_player` ask: on the engine's path damage type 4 resolved to its class's
    /// ([`class_preferred`]), `None` for a type-4 hit without a class, which lands nothing at all;
    /// on today's, `info` as it is.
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
    fn extend(&mut self, other: Self) {
        self.events.extend(other.events);
        self.spawns.extend(other.spawns);
    }
}

/// The health of what can be hit, 0x02 f22 and 0x0E stat 2: now and most; alive while `now` is
/// above 0. `now` is private to this module and `heal` only raises it to `max`, so the death tail
/// (`Sim::mob_dies`) alone writes 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Vitals {
    now: f64,
    pub(crate) max: f64,
}

impl Vitals {
    /// Whole: `max` now.
    pub(crate) fn full(max: f64) -> Self {
        debug_assert!(max > 0.0, "born dead: {max}");
        Self { now: max, max }
    }

    /// Its health now.
    pub(crate) fn now(&self) -> f64 {
        self.now
    }

    /// Whether `now` is above 0.
    pub(crate) fn alive(&self) -> bool {
        self.now > 0.0
    }

    /// `amount` (none below 0) off `now`: what is left, `None` for a killing hit, which leaves
    /// `now` to the death tail.
    fn lower(&mut self, amount: f64) -> Option<f64> {
        let left = (self.now - amount.max(0.0)).max(0.0);
        (left > 0.0).then(|| {
            self.now = left;
            left
        })
    }

    /// Whole again: its most, when it lives and was below it.
    pub(crate) fn heal(&mut self) -> Option<f64> {
        (self.alive() && self.now < self.max).then(|| {
            self.now = self.max;
            self.max
        })
    }
}

/// What a hit did to a mob.
#[derive(Debug, Default)]
pub(crate) struct MobLanding {
    /// What every player present, and the attacker's player for what took nothing, is told.
    pub(crate) events: Vec<Outgoing>,
    /// The kills it made, a boss's counting as tuning.yaml's `xp.boss_kill_share`.
    pub(crate) kills: u32,
}

impl Sim {
    /// The dealer of an engine's hit whose attacker is `caster` at `now`: an effect's caster, and
    /// the caster of a bullet or an ability entity ([`crate::ability_entities`], which sets
    /// [`HitKind::Shot`]). A player of the instance, with its class's preferred type and
    /// [`HitKind::Ability`], or one of its mobs until its removal, without a class and with
    /// [`HitKind::Mob`]; `None` for one that is missing.
    pub(crate) fn dealer(&self, caster: EntityId, now: Instant) -> Option<Dealer> {
        if let Some((&session, player)) = self
            .players
            .iter()
            .find(|(_, player)| player.entity == caster)
        {
            return Some(Dealer {
                entity: caster,
                session: Some(session),
                stats: CombatStats::of(&player.stats),
                at: Some(player.position.to_array()),
                kind: HitKind::Ability,
                preferred: preferred_type(&self.content, player.class),
                path: HitPath::Engine,
            });
        }
        let (mind, &stats) = self
            .ents
            .brain
            .get(&caster)
            .zip(self.ents.stats.get(&caster))?;
        Some(Dealer {
            entity: caster,
            session: None,
            stats,
            at: Some(mind.ai.position(now)),
            kind: HitKind::Mob,
            preferred: PreferredType::Classless,
            path: HitPath::Engine,
        })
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

    /// `dealer`'s hit of `damage`, as it deals it ([`Dealer::deals`]), on the mob `target` at
    /// `now`, in the form `form`, its rolls from `roll` (module docs): it loses health, chases the
    /// attacker or dies, every player present told; a dead mob takes nothing. `None` when its
    /// dealer deals nothing of it, which lands nothing.
    pub(crate) fn hit_mob(
        &mut self,
        target: EntityId,
        dealer: &Dealer,
        damage: &DamageInfo,
        form: HitForm,
        now: Instant,
        roll: &mut dyn FnMut() -> f32,
    ) -> Option<MobLanding> {
        let damage = &dealer.deals(damage)?;
        let mut landing = MobLanding::default();
        if self.ents.dead(target) {
            return Some(landing);
        }
        let ents = &self.ents;
        let (Some(mind), Some(vitals), Some(&target_stats)) = (
            ents.brain.get(&target),
            ents.vitals.get(&target),
            ents.stats.get(&target),
        ) else {
            return Some(landing);
        };
        let (at, max) = (mind.ai.position(now), vitals.max);
        let sessions: Vec<SessionId> = self.players.keys().copied().collect();
        // The hit through the client's formula with the attacker's stats and the mob's (seam 3).
        #[allow(clippy::cast_possible_truncation)]
        let dealt = damage_dealt(Some(&dealer.stats), damage, max as i64, roll);
        let amount = damage_taken(&dealt, Some(&dealer.stats), Some(&target_stats));
        let mut spent = Vec::new();
        for _ in 0..if dealt.double { 2 } else { 1 } {
            let incoming = Incoming::of(damage, amount, dealer.at, at, max);
            let shielded = self.effects.shield(&self.content, target, &incoming);
            spent.extend(shielded.spent);
            if dealer.took_nothing(amount, shielded.amount) {
                landing.events.extend(Self::nothing_dealt(dealer, target));
                continue;
            }
            #[allow(clippy::cast_precision_loss)]
            let amount = shielded.amount as f64;
            let Some(mind) = self.ents.brain.get_mut(&target) else {
                break;
            };
            let was_moving = mind.ai.moving();
            let found = self.ents.vitals.get_mut(&target);
            let Some(vitals) = found.filter(|vitals| vitals.alive()) else {
                break;
            };
            let (health_after, died, provoked) = match vitals.lower(amount) {
                Some(left) => (left, false, mind.ai.provoke(dealer.entity, now)),
                None => {
                    landing.kills += self.mob_dies(target, now);
                    (0.0, true, false)
                }
            };
            // The mind again: `mob_dies` took the whole sim.
            let Some(mind) = self.ents.brain.get_mut(&target) else {
                break;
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
                critical: dealt.critical,
                yaw: mind.ai.yaw(),
                stopped,
                form,
            };
            // A provoking hit takes the walking slow off its sheet (crate::mobs::sheet).
            mind.sheet.follow(&mut event);
            landing
                .events
                .extend(sessions.iter().map(|&to| Outgoing::new(to, event.clone())));
            if died {
                break;
            }
        }
        landing.events.extend(self.end_spent_shields(spent));
        Some(landing)
    }

    /// The death tail of the hit that took the mob `id` to 0 at `now`, the only writer of its 0
    /// vitals and its dead state: it stops where it fell, its body goes after tuning.yaml's
    /// `combat.remove_after_death_ms`, and it gives its kills (a boss's `boss_kill_share`).
    fn mob_dies(&mut self, id: EntityId, now: Instant) -> u32 {
        let tuning = self.content.data.tuning();
        let found = (self.ents.vitals.get_mut(&id), self.ents.brain.get_mut(&id));
        let (Some(vitals), Some(mind)) = found else {
            return 0;
        };
        vitals.now = 0.0;
        mind.ai.die(now);
        mind.remove_at = Some(now + tuning.combat.remove_after_death);
        if mind.ai.is_boss() {
            tuning.xp.boss_kill_share
        } else {
            1
        }
    }

    /// `dealer`'s hit of `damage`, as it deals it ([`Dealer::deals`]), on the player of `victim`
    /// at `now`, in the form `form`, its rolls from `roll` (module docs): it loses health, and a
    /// hit that would leave it below 1 kills it, or with the instance's deaths switch off knocks it
    /// out; every player present is told. A dead player takes nothing. `None` when its dealer
    /// deals nothing of it, which lands nothing.
    pub(crate) fn hit_player(
        &mut self,
        victim: SessionId,
        dealer: &Dealer,
        damage: &DamageInfo,
        form: HitForm,
        now: Instant,
        roll: &mut dyn FnMut() -> f32,
    ) -> Option<Vec<Outgoing>> {
        let damage = &dealer.deals(damage)?;
        let (spawn, deaths) = (self.spawn, self.deaths);
        let Some(player) = self
            .players
            .get(&victim)
            .filter(|player| player.death.is_none())
        else {
            return Some(Vec::new());
        };
        let target_stats = CombatStats::of(&player.stats);
        let (entity, at, max) = (player.entity, player.position.to_array(), player.health.max);
        let sessions: Vec<SessionId> = self.players.keys().copied().collect();
        let regen = self.content.data.tuning().combat.regen_period;
        #[allow(clippy::cast_possible_truncation)]
        let dealt = damage_dealt(Some(&dealer.stats), damage, max as i64, roll);
        let amount = damage_taken(&dealt, Some(&dealer.stats), Some(&target_stats));
        let mut told = Vec::new();
        let mut spent = Vec::new();
        for _ in 0..if dealt.double { 2 } else { 1 } {
            let incoming = Incoming::of(damage, amount, dealer.at, at, max);
            let shielded = self.effects.shield(&self.content, entity, &incoming);
            spent.extend(shielded.spent);
            if dealer.took_nothing(amount, shielded.amount) {
                told.extend(Self::nothing_dealt(dealer, entity));
                continue;
            }
            let Some(player) = self
                .players
                .get_mut(&victim)
                .filter(|player| player.death.is_none())
            else {
                break;
            };
            #[allow(clippy::cast_precision_loss)]
            let (before, after, wounded) =
                wound(player, shielded.amount as f64, now, deaths, regen);
            if wounded != Wounded::Hurt && dealer.kind != HitKind::Mob {
                debug!(attacker = %dealer.entity, victim = %entity, ?wounded, "a player's hit to 0");
            }
            let hurt = WorldEvent::PlayerHurt {
                victim: entity,
                attacker: dealer.entity,
                kind: dealer.kind,
                health_after: after,
                amount: before - after,
                critical: dealt.critical,
                killed: wounded == Wounded::Killed,
                form,
            };
            let died = after_hurt(
                wounded,
                player,
                dealer.entity,
                dealer.at.unwrap_or(at),
                spawn,
            );
            told.extend(tell(&sessions, hurt, died));
            if wounded != Wounded::Hurt {
                break;
            }
        }
        told.extend(self.end_spent_shields(spent));
        Some(told)
    }

    /// The kill experience of `kills` for the player of `session` (as a strike's, ours: × (1 +
    /// the world's zone level)), told to every player present.
    pub(crate) fn kill_experience(&mut self, session: SessionId, kills: u32) -> Vec<Outgoing> {
        if kills == 0 {
            return Vec::new();
        }
        let level = self.level;
        let kill = self.content.data.tuning().xp.kill;
        let Some(gained) = self.grant(
            session,
            kill.saturating_mul(kills).saturating_mul(1 + level),
        ) else {
            return Vec::new();
        };
        self.to_all(&gained)
    }

    /// `amount` experience for the active class of `session`'s player (crate::progress): its
    /// [`WorldEvent::ExperienceGained`]; `None` when it is not here.
    fn grant(&mut self, session: SessionId, amount: u32) -> Option<WorldEvent> {
        let player = self.players.get_mut(&session)?;
        let class = player.class;
        let before = player.progress.get(&class).copied().unwrap_or_default();
        let (progress, levels) = before.gain(amount);
        player.progress.insert(class, progress);
        Some(WorldEvent::ExperienceGained {
            player: player.entity,
            class,
            amount,
            progress,
            levels,
        })
    }

    /// `dealer`'s engine hit of `damage` on `target` at `now`, in the form `form`, rolling the
    /// instance's own dice (module docs): on a mob of the instance [`Sim::hit_mob`]'s, its
    /// events and its kills, on a player [`Sim::hit_player`]'s events and no kill. `None` when
    /// its dealer deals nothing of it, or `target` is neither, which lands nothing.
    pub(crate) fn engine_hit(
        &mut self,
        target: EntityId,
        dealer: &Dealer,
        damage: &DamageInfo,
        form: HitForm,
        now: Instant,
    ) -> Option<(Vec<Outgoing>, u32)> {
        let mut dice = std::mem::take(&mut self.dice);
        let landed = if self.ents.brain.contains_key(&target) {
            self.hit_mob(target, dealer, damage, form, now, &mut || dice.unit())
                .map(|landing| (landing.events, landing.kills))
        } else if let Some(victim) = self
            .players
            .iter()
            .find(|(_, player)| player.entity == target)
            .map(|(&session, _)| session)
        {
            self.hit_player(victim, dealer, damage, form, now, &mut || dice.unit())
                .map(|told| (told, 0))
        } else {
            None
        };
        self.dice = dice;
        landed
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

    /// One effect hit at `now` (module docs): the effect path's form, the target's side, damage
    /// type 4 resolved to its caster's class's among it, then its f16 unless nothing landed.
    fn land_effect_hit(&mut self, hit: &EffectHit, now: Instant) -> Landed {
        let mut landed = Landed::default();
        let content = Arc::clone(&self.content);
        let Some(params) = hit.params(&content) else {
            return landed;
        };
        let Some(dealer) = self.dealer(hit.caster, now) else {
            debug!(effect = %hit.effect, part = ?hit.part, "an effect's hit without its caster; skipped");
            return landed;
        };
        // The effect path (`FUN_1406699a0`): flags | 1, the attacker in +0x38 on its own holder
        // alone.
        let mut info = params.hit;
        info.flags |= EFFECT_HIT_FLAG;
        let form = HitForm::Effect {
            names_attacker: hit.caster == hit.holder,
            flags: info.flags,
        };
        let Some((told, kills)) = self.engine_hit(hit.holder, &dealer, &info, form, now) else {
            return landed;
        };
        landed.events.extend(told);
        if let Some(session) = dealer.session {
            landed.events.extend(self.kill_experience(session, kills));
        }
        if !params.on_hit.is_empty() {
            let who = (hit.holder, hit.caster, None);
            let applied = self.apply_queued(who, &params.on_hit, Via::Hit, now);
            landed.events.extend(applied.events);
            landed.spawns.extend(applied.spawns);
        }
        landed
    }
}
