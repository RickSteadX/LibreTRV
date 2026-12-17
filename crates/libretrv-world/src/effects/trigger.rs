//! The combat-event trigger (0x12C; FACT `FUN_140656ae0`, `FUN_140655ec0`, `FUN_140654cb0`). Its
//! holder's events queue a fire ([`Heard`]), and the fires go at the next tick (FACT: the trigger's
//! own tick fires what its listeners queued; OBSERVED: a bloom's burst came one frame after the
//! heal that filled it, S1). A fire whose holder's cooldown for its effect's path runs, whose
//! effect CanApply refuses on its target, or whose draw from the instance's dice passes f5 does
//! nothing (FACT). Its effect goes on its holder, or with s2.f6 false on the event's other side
//! ([`libretrv_content::tables::Applies`]). The sources of the events:
//! - A hit it deals with f16's tag and none of f30's among the hit's prefab tags (INFERRED: a hit
//!   carries its bullet's tags or its effect's), with f13 a critical one (FACT), with
//!   f26 one of damage type f27, a type 4 taken as its dealer's class's (FACT
//!   `FUN_140655720`, `FUN_140765e60`), with f28 one that leaves its victim at or below f7 × its
//!   most (FACT `FUN_140655720`). A minion's or an ability entity's hit is its chain's player's
//!   too, f26's as f1's (INFERRED; the exe gives a minion's hit to the
//!   minion alone, `FUN_14076e410`, `FUN_1408c1460`).
//! - A hit it lives through crossing f7 × its most (f3, FACT `FUN_1406554e0`; a death save's too,
//!   INFERRED), any hit of at least 1 it lives through (f0, FACT the same), with f8 one whose
//!   attacker has a brain (FACT the same and `FUN_1408d9450`), with f35 one that leaves it at or
//!   below f7 × its most, each such hit while it stays low (FACT the same, +0x4C8; a death save's
//!   too, OBSERVED aw: the one death save with the Knight subclass started its shield's
//!   cooldown).
//! - Its begin of an item at the slot type f14 (FACT `FUN_140654f20`), none at f14's −1 (FACT: no
//!   listener on the combat input then); its death (f2; FACT `FUN_14066c0c0`); a hostile mob's
//!   death within [`NEAR_DEATH_REACH`] (f9, FACT `FUN_140655a20`); its own kill of a mob or of a
//!   minion, a PvP kill of another player's pet among them (f17, FACT the same: the killer is the
//!   holder itself and the dead holds a brain, 0x56, as every minion does; `Sim::dealer_of` names
//!   a bullet's, a blast's and a damage over time's owner, so those kills are its, and a minion's
//!   own swing names the minion, so that kill is no one's, INFERRED from `FUN_14076e410`); a set
//!   of its player holder's energy across f33 or f34 (FACT `FUN_140655980`, `FUN_1408c2030`).
//! - f22 gates every hit and death event on the tag its entity holds as it is heard: a dealt
//!   hit's victim, a taken or crossing hit's holder, the dead (FACT `FUN_1406551e0`,
//!   `FUN_140655a20`, `FUN_1407a2350`); f16 and f30 gate the hits alone, never a death (FACT:
//!   their tests sit in the hit gate `FUN_1406551e0` alone).
//! - With f23 above 1 only every f23rd event queues a fire (FACT `FUN_1406561e0`; INFERRED that a
//!   refresh keeps the count).
//! - A fire on a target dead but still placed takes its drops alone (`Sim::takes_dead`; INFERRED,
//!   the exe's fire path, `FUN_140656050`, `FUN_140654cb0`,
//!   `FUN_1406bbd80` and `FUN_1406c16c0`, checks no target alive, so how long the authority keeps
//!   a corpse decides); a `RandomVelocity` throw starts from its holder, a `Basic`
//!   spawn at the effect's holder (INFERRED from S1's one Mini Bloom seed, its 0x11A on the victim
//!   by s2.f6 false, born at its player and naming it as its parent; the counter-case for the next
//!   exe read is `npcdeath_explosion_spawner`); a player holder's cooldown of f4 seconds starts
//!   once it lands (INFERRED: the exe asks whether its target holds it; Final Fairy's 200 s is on
//!   such a 0x5C). A fire that refreshes its target's held copy starts none (FACT `FUN_1406c16c0`
//!   returns 0 for a refresh, and `FUN_140655ec0` starts the cooldown only on a new copy); the
//!   refreshed effect's own apply cooldown still starts (FACT `FUN_1406c0be0`).
//! - On its dead holder an f2's effect runs at the next tick, the holder counting as live for that
//!   one apply while it lingers ([`crate::ability_entities::DEATH_LINGER`] for a minion; ours).
//!
//! The jump trigger (0x388) applies its effect at its holder's jump of phase `Started`, in the
//! jump's tick (FACT `FUN_140687030`, `FUN_1406c16c0`). The ride trigger (0x5A) fires and unfires
//! with its player holder's ride ([`crate::abilities::Ride`]; FACT `FUN_1406fa050`,
//! `FUN_1406f9f20`, `FUN_1406f9e70`, `FUN_1406c16c0`, `FUN_1406c1650`); an unfire in the air waits
//! for the landing, up to [`LANDING_WAIT`] (OBSERVED 5 of 8 landings at 0.03 to 0.46 s; the exe's
//! 0x310 reads the ground each tick, FACT `FUN_14062c710`).
//!
//! The block trigger (0x310) hears the block ids its player holder's last move read
//! ([`Instance::follow_blocks`]): the cell 0.01 below its feet (FACT the exe's 0.01 query of mask
//! 0x40E, `FUN_1408f7980`; INFERRED the same bits as `block_kinds::COLLIDING`) and the liquid at
//! its body ([`crate::liquids`]), else [`NO_BLOCK`]; a changed list ends what no longer matches,
//! then applies each matching entry (FACT `FUN_14062c710`, `FUN_14062c830`, `FUN_14062c590`). A
//! mob's never fires (ours).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    BLOCK_TRIGGER_COMPONENT, BlockEntry, EffectDetail, JUMP_STARTED, NEAR_DEATH_REACH, NO_BLOCK,
};

use super::{Outcome, SpawnRequest, Via, has_tag};
use crate::SessionId;
use crate::abilities::Ride;
use crate::ability_entities::root_of;
use crate::block_kinds;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::geom::Position;
use crate::instance::{Instance, Landed, Sim};

/// How far below a player's feet the block it stands on is read (FACT `FUN_1408f7980`).
const FEET_DROP: f32 = 0.01;

/// How long a 0x5A's unfire waits for its holder's landing (ours: the longest OBSERVED fold to
/// the ground took 0.88 s; module docs).
pub(crate) const LANDING_WAIT: Duration = Duration::from_secs(2);

/// A fire a trigger's event queued for the next tick (module docs).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fire {
    /// The trigger.
    trigger: EntityId,
    /// What its effect goes on.
    target: EntityId,
    /// A death's: the dead holder and the trigger's prefab.
    death: Option<(EntityId, String)>,
    /// The trigger's map, for its marker once a death ended it unseen ([`Sim::mark_trigger`]).
    map: super::EffectMap,
}

/// An event a holder's triggers hear (module docs).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Heard<'a> {
    /// It dealt `victim` a hit of `damage_type` (a type 4 its dealer's class's) that took
    /// health, `critical` or not, through the ability entity `by` if any, or an effect's of tags
    /// `tags`, leaving it at `health` of its most `max`.
    Dealt {
        victim: EntityId,
        by: Option<EntityId>,
        tags: &'a [String],
        damage_type: i64,
        critical: bool,
        health: f64,
        max: f64,
    },
    /// `healer`'s heal took it from `before` to `after` of its most `max`.
    Healed {
        healer: EntityId,
        before: f64,
        after: f64,
        max: f64,
    },
    /// A hit of `by`, an effect's or not, took its health from `before` to `after` of its most
    /// `max`.
    Fell {
        by: EntityId,
        effect: bool,
        before: f64,
        after: f64,
        max: f64,
    },
    /// A hit of `attacker`, through `by` if any, of tags `tags`, an effect's or not, took at least
    /// 1 of its health, and it lives at `health` of its most `max`.
    Taken {
        attacker: EntityId,
        by: Option<EntityId>,
        tags: &'a [String],
        effect: bool,
        health: f64,
        max: f64,
    },
    /// It began an item of this slot type.
    Began(i64),
    /// A hit of `killer` took it to 0.
    Died { killer: EntityId },
    /// Its hit, its bullet's, its blast's or its damage over time's, killed the mob `dead`.
    Killed { dead: EntityId },
    /// A lethal hit left it at 1, by the death save.
    Saved,
    /// The mob `dead` died near it, hostile to it.
    NearDeath { dead: EntityId },
    /// The creature `dead` died near it, of its side, or it itself (f32).
    AllyDied { dead: EntityId },
    /// It, a creature, took `target` where it held none (f11, [`crate::delves::mods`]).
    Aggro { target: EntityId },
    /// Its whole energy was set, changed, to this share of its integer maximum.
    Energy(f32),
}

/// The share `share` of `max` as the exe takes it for f3, f28 and f35: of the integer most,
/// truncated to an int64 (FACT `FUN_1406554e0`, `FUN_140655720`: the most is an int64 there).
fn threshold(max: f64, share: f64) -> f64 {
    ((max as i64) as f64 * share) as i64 as f64
}

/// The s2 slot type and kind of `found`, a 0x5A.
fn ride_fields(found: &libretrv_content::tables::Prefab) -> Option<(i64, i64)> {
    match found.effect.as_ref()?.detail {
        EffectDetail::RideTrigger { slot, kind, .. } => Some((slot, kind)),
        _ => None,
    }
}

/// What a 0x5A of s2 `(slot, kind)` does at its holder's ride change from `was` to `ride`
/// (module docs): fire (true), unfire (false) or nothing; −1 names nothing.
fn ride_change(was: Ride, ride: Ride, (slot, kind): (i64, i64)) -> Option<bool> {
    let named = |field: i64, value: Option<i64>| field != -1 && value == Some(field);
    let kind_changed = ride.kind != was.kind;
    if ride == Ride::FOOT {
        Some(false)
    } else if (ride.slot != was.slot && named(slot, ride.slot))
        || (kind_changed && named(kind, ride.kind))
    {
        Some(true)
    } else {
        (kind_changed && named(kind, was.kind)).then_some(false)
    }
}

impl Sim {
    /// Queues the fires of `holder`'s triggers that `event` sets off (module docs).
    pub(crate) fn hear(&mut self, holder: EntityId, event: Heard<'_>) {
        // A modded mob's triggers hear the hits it takes and deals (crate::mobs::affixes).
        let struck = match event {
            Heard::Taken { attacker, .. } => Some((attacker, false)),
            Heard::Dealt { victim, .. } => Some((victim, true)),
            _ => None,
        };
        if let Some((other, dealt)) = struck
            && let Some(mind) = self.ents.brain.get(&holder)
            && mind
                .affix
                .as_ref()
                .is_some_and(|affixed| affixed.hears(dealt))
        {
            self.affix_struck.push((holder, other, dealt));
        }
        if self.effects.is_empty() {
            return;
        }
        let content = &self.content;
        let tags = match event {
            Heard::Dealt { by: Some(by), .. } | Heard::Taken { by: Some(by), .. } => {
                self.ents.tags.get(&by).map_or(&[][..], Vec::as_slice)
            }
            Heard::Dealt { tags, .. } | Heard::Taken { tags, .. } => tags,
            _ => &[],
        };
        // The entity whose tags f22 reads (module docs); none for another listener's event.
        let gate = match event {
            Heard::Dealt { victim, .. } => Some(victim),
            Heard::Taken { .. } | Heard::Fell { .. } => Some(holder),
            Heard::NearDeath { dead } | Heard::Killed { dead } | Heard::AllyDied { dead } => {
                Some(dead)
            }
            _ => None,
        };
        // What a death trigger's effect sets off on its dead player outlives the triggers too.
        let mourned =
            self.effects.mourned == Some(holder) && self.ents.session.contains_key(&holder);
        // A dead holder hears its own death on f32 as on f2 (gap-2-10 §2.4).
        let own_death = matches!(event, Heard::AllyDied { dead } if dead == holder);
        let mourning = matches!(event, Heard::Died { .. }) || mourned || own_death;
        let by_brain = matches!(event, Heard::Taken { attacker, .. }
            if self.ents.brain.contains_key(&attacker));
        let heard: Vec<(Fire, u32)> = self
            .effects
            .on(holder)
            .filter_map(|held| {
                let found = content.prefabs.get(&held.prefab)?;
                let EffectDetail::Trigger(trigger) = &found.effect.as_ref()?.detail else {
                    return None;
                };
                let tagged = trigger.dealt_tag.is_empty() || has_tag(tags, &trigger.dealt_tag);
                let blocked = trigger.blocked_tags.iter().any(|tag| has_tag(tags, tag));
                let gated = trigger.dead_tag.is_empty()
                    || gate.is_some_and(|entity| self.holds_tag(entity, &trigger.dead_tag));
                let (fires, other) = match event {
                    Heard::Dealt {
                        victim,
                        damage_type,
                        critical,
                        health,
                        max,
                        ..
                    } => {
                        let left = health.trunc();
                        let low = left > 0.0 && left <= threshold(max, trigger.health_share);
                        let heard = trigger.on_dealt
                            || trigger.on_dealt_type == Some(damage_type)
                            || (trigger.on_critical && critical)
                            || (trigger.on_low_victim && low);
                        (heard && tagged && !blocked, victim)
                    }
                    Heard::Healed {
                        healer,
                        before,
                        after,
                        max,
                    } => {
                        let at = trigger.health_share * max;
                        (trigger.on_healed && before < at && after >= at, healer)
                    }
                    Heard::Fell {
                        by,
                        effect,
                        before,
                        after,
                        max,
                    } => {
                        let at = threshold(max, trigger.health_share);
                        let heard = trigger.on_fell && !(effect && trigger.fell_unheard_effects);
                        (heard && before > at && at >= after, by)
                    }
                    Heard::Taken {
                        attacker,
                        effect,
                        health,
                        max,
                        ..
                    } => {
                        let low = health.trunc() <= threshold(max, trigger.health_share);
                        let heard = (trigger.on_taken
                            || (trigger.on_taken_by_brain && by_brain)
                            || (trigger.on_low && low))
                            && !(effect && trigger.fell_unheard_effects);
                        (heard && tagged && !blocked, attacker)
                    }
                    Heard::Began(slot_type) => (
                        trigger.on_begin != -1 && trigger.on_begin == slot_type,
                        holder,
                    ),
                    Heard::Died { killer } => (trigger.on_death, killer),
                    Heard::Saved => (trigger.on_saved, holder),
                    Heard::NearDeath { dead } => (trigger.on_near_death, dead),
                    Heard::AllyDied { dead } => (trigger.on_ally_death, dead),
                    Heard::Aggro { target } => (trigger.on_aggro, target),
                    Heard::Killed { dead } => (trigger.on_kill, dead),
                    Heard::Energy(share) => {
                        let low = trigger.energy_at_most.is_some_and(|at| share <= at);
                        let high = trigger.energy_at_least.is_some_and(|at| at <= share);
                        (low || high, holder)
                    }
                };
                let target = if trigger.on_holder { holder } else { other };
                let death = mourning.then(|| (holder, held.prefab.clone()));
                let fire = Fire {
                    trigger: held.id,
                    target,
                    death,
                    map: held.map,
                };
                (fires && gated).then_some((fire, trigger.every))
            })
            .collect();
        for (fire, every) in heard {
            // Every f23rd event alone fires, counted on the trigger (module docs).
            if every > 1 {
                let Some(held) = self.effects.get_mut(fire.trigger) else {
                    continue;
                };
                held.state.heard += 1;
                if held.state.heard < every {
                    continue;
                }
                held.state.heard = 0;
            }
            self.effects.fires.push(fire);
        }
    }

    /// `holder`'s whole energy set, changed, to `energy` of its integer maximum `most`, heard as
    /// its share, 0 at a maximum of 0 (FACT `FUN_1408c2030`; module docs).
    pub(crate) fn hear_energy(&mut self, holder: EntityId, energy: i32, most: i32) {
        let share = if most == 0 {
            0.0
        } else {
            energy as f32 / most as f32
        };
        self.hear(holder, Heard::Energy(share));
    }

    /// Offers the death of the mob `dead` at `now` to each live holder of an f9 trigger within
    /// [`NEAR_DEATH_REACH`] of it, to which it was hostile (module docs).
    pub(crate) fn hear_near_death(&mut self, dead: EntityId, now: Instant) {
        let content = &self.content;
        let near_death = |prefab: &str| {
            let found = content.prefabs.get(prefab);
            let detail = found.and_then(|found| Some(&found.effect.as_ref()?.detail));
            matches!(detail, Some(EffectDetail::Trigger(trigger)) if trigger.on_near_death)
        };
        let holders: BTreeSet<EntityId> = (self.effects.iter())
            .filter(|held| near_death(&held.prefab))
            .map(|held| held.holder)
            .collect();
        let Some(fell) = self.at(dead, now) else {
            return;
        };
        for holder in holders {
            let near = self.at(holder, now).is_some_and(|at| {
                let gap: f32 = (0..3).map(|k| (at[k] - fell[k]).powi(2)).sum();
                gap < NEAR_DEATH_REACH * NEAR_DEATH_REACH
            });
            let root = root_of(&self.ents, holder);
            let hostile = self.hostile((root, self.ents.brain.contains_key(&root)), dead);
            if holder != dead && near && hostile && self.live(holder) {
                self.hear(holder, Heard::NearDeath { dead });
            }
        }
        self.hear_ally_death(dead, now);
    }

    /// Offers the death of the creature `dead` at `now` to each holder of an f32 trigger within
    /// [`NEAR_DEATH_REACH`] of it of its side, living, and to `dead` itself (FACT
    /// `FUN_140655a20`; module docs).
    fn hear_ally_death(&mut self, dead: EntityId, now: Instant) {
        let content = &self.content;
        let mourns = |prefab: &str| {
            let found = content.prefabs.get(prefab);
            let detail = found.and_then(|found| Some(&found.effect.as_ref()?.detail));
            matches!(detail, Some(EffectDetail::Trigger(trigger)) if trigger.on_ally_death)
        };
        let holders: BTreeSet<EntityId> = (self.effects.iter())
            .filter(|held| mourns(&held.prefab))
            .map(|held| held.holder)
            .collect();
        if holders.is_empty() {
            return;
        }
        let Some(fell) = self.at(dead, now) else {
            return;
        };
        for holder in holders {
            if holder == dead {
                self.hear(holder, Heard::AllyDied { dead });
                continue;
            }
            let near = self.at(holder, now).is_some_and(|at| {
                let gap: f32 = (0..3).map(|k| (at[k] - fell[k]).powi(2)).sum();
                gap < NEAR_DEATH_REACH * NEAR_DEATH_REACH
            });
            let root = root_of(&self.ents, holder);
            let hostile = self.hostile((root, self.ents.brain.contains_key(&root)), dead);
            if near && !hostile && self.live(holder) {
                self.hear(holder, Heard::AllyDied { dead });
            }
        }
    }

    /// The triggers' part of the tick at `now`, before the periodic kinds: the fires queued since
    /// the last, in order; what the players are told and the spawns asked for. The
    /// damage over time's hits they queue land with the tick's own ([`Sim::tick_damage`]).
    pub(crate) fn tick_triggers(&mut self, now: Instant) -> Landed {
        let fires = std::mem::take(&mut self.effects.fires);
        self.run_fires(fires, now)
    }

    /// The fires of dead players' death triggers queued since the last tick, run at `now` before
    /// the effects' part ends those players' effects (module docs).
    pub(crate) fn tick_deaths(&mut self, now: Instant) -> Landed {
        let (deaths, rest) = std::mem::take(&mut self.effects.fires)
            .into_iter()
            .partition(|fire| {
                let dead = fire.death.as_ref().map(|(holder, _)| holder);
                dead.is_some_and(|holder| self.ents.session.contains_key(holder))
            });
        self.effects.fires = rest;
        self.run_fires(deaths, now)
    }

    /// Runs `fires` at `now`, in order (module docs).
    fn run_fires(&mut self, fires: Vec<Fire>, now: Instant) -> Landed {
        let mut landed = Landed::default();
        let content = Arc::clone(&self.content);
        for fire in fires {
            let (holder, prefab) = match (&fire.death, self.effects.get(fire.trigger)) {
                (Some((holder, prefab)), _) => (*holder, prefab.as_str()),
                (None, Some(held)) => (held.holder, held.prefab.as_str()),
                (None, None) => continue,
            };
            let detail = content
                .prefabs
                .get(prefab)
                .and_then(|found| Some(&found.effect.as_ref()?.detail));
            let Some(EffectDetail::Trigger(trigger)) = detail else {
                continue;
            };
            let path = &trigger.applies.effect;
            let Some(effect) = content.prefabs.get(path) else {
                continue;
            };
            // A creature's keyed on its mind, as an effect's own (`Sim::cool`).
            let cooling = self
                .player_of(holder)
                .is_some_and(|(_, player)| player.cooldowns().remaining(path) > 0.0)
                || (self.ents.brain.get(&holder))
                    .and_then(|mind| mind.cooling.get(path))
                    .is_some_and(|&until| until > now);
            let target = fire.target;
            let on_dead = fire.death.is_some() && target == holder;
            let holder_counts = fire.death.is_some() || self.live(holder);
            // A target dead but still placed takes its drops alone (module docs).
            let killed = !on_dead && !self.live(target);
            let placed = self.ents.holder.contains_key(&target);
            let caster = self.cast_by(holder, &trigger.applies);
            let refused_dead = killed && !self.drops_only(caster, effect);
            if cooling || !holder_counts || !(on_dead || placed) || refused_dead {
                continue;
            }
            if !trigger.on_aggro {
                let mark = self.mark_trigger(holder, fire.trigger, fire.map, fire.death.is_some());
                landed.events.extend(mark);
            }
            if self.check(target, path, effect, now).is_err()
                || (trigger.chance < 1.0 && f64::from(self.dice.unit()) > trigger.chance)
            {
                continue;
            }
            // One whose effect carries the tag it hears refreshes its caster's copy (module docs).
            let feeds = !trigger.dealt_tag.is_empty()
                && has_tag(&effect.tags, &trigger.dealt_tag)
                && self.player_of(root_of(&self.ents, caster)).is_some();
            let own = |held: &&super::Effect| held.prefab == *path && held.caster == caster;
            let held = (self.effects.on(target).find(own)).filter(|_| feeds && !killed);
            if let (Some(held), Some(base)) = (held.map(|held| held.id), effect.effect.as_ref()) {
                // A refresh starts the effect's own cooldown, not the trigger's (module docs).
                self.refresh_effect(held, None, &base.base, now, &mut landed.events);
                self.cool(target, (path, effect), now, true, &mut landed.events);
                continue;
            }
            if on_dead && effect.is_spawn() {
                landed.spawns.push(SpawnRequest {
                    prefab: path.clone(),
                    holder,
                    caster,
                    source: None,
                });
                continue;
            }
            let (who, parent) = ((target, caster, None), trigger.removes_at_end);
            let parent = parent.then_some(fire.trigger);
            // The dead holder's carve-out, and a dead target's drops, for this apply alone (module
            // docs).
            self.effects.mourned = on_dead.then_some(holder);
            self.effects.just_killed = killed.then_some(target);
            let applied = self.apply_under(who, parent, path, Via::of(&trigger.applies), now);
            (self.effects.mourned, self.effects.just_killed) = (None, None);
            let took = matches!(
                applied.outcome(),
                Some(Outcome::Added(_) | Outcome::Ran | Outcome::Spawn)
            );
            landed.events.extend(applied.events);
            // A throw starts from the trigger's holder (module docs).
            let thrown = |spawn: &SpawnRequest| {
                let detail = content
                    .prefabs
                    .get(&spawn.prefab)
                    .and_then(|found| Some(&found.effect.as_ref()?.detail));
                matches!(detail, Some(EffectDetail::Spawn(made)) if made.random.is_some())
            };
            let spawns = applied.spawns.into_iter().map(|spawn| {
                if thrown(&spawn) {
                    SpawnRequest { holder, ..spawn }
                } else {
                    spawn
                }
            });
            landed.spawns.extend(spawns);
            if took {
                landed
                    .events
                    .extend(self.cool_down(holder, path, trigger.cooldown));
                let cools = Duration::try_from_secs_f64(trigger.cooldown).ok();
                if let Some(cools) = cools.filter(|cools| !cools.is_zero())
                    && let Some(mind) = self.ents.brain.get_mut(&holder)
                {
                    mind.cooling.insert(path.clone(), now + cools);
                }
            }
        }
        landed
    }

    /// `holder`'s jump at `now` (module docs): what its held 0x388 of `Started` apply to it, told,
    /// and the spawns they ask for.
    pub(crate) fn hear_jump(&mut self, holder: EntityId, now: Instant) -> Landed {
        let mut landed = Landed::default();
        let content = Arc::clone(&self.content);
        let jumps: Vec<_> = (self.effects.on(holder))
            .filter_map(
                |held| match &content.prefabs.get(&held.prefab)?.effect.as_ref()?.detail {
                    EffectDetail::JumpTrigger { applies, phase, .. } if *phase == JUMP_STARTED => {
                        Some(applies)
                    }
                    _ => None,
                },
            )
            .collect();
        for applies in jumps {
            let path = &applies.effect;
            let Some(effect) = content.prefabs.get(path) else {
                continue;
            };
            if !self.live(holder) || self.check(holder, path, effect, now).is_err() {
                continue;
            }
            let who = (holder, self.cast_by(holder, applies), None);
            let applied = self.apply_under(who, None, path, Via::of(applies), now);
            landed.events.extend(applied.events);
            landed.spawns.extend(applied.spawns);
        }
        landed
    }

    /// `session`'s player rides `ride` from `now` on (module docs): what its 0x5A fire or unfire
    /// tells, and the spawns they ask for.
    pub(crate) fn hear_ride(&mut self, session: SessionId, ride: Ride, now: Instant) -> Landed {
        let Some(player) = self.players.get_mut(&session) else {
            return Landed::default();
        };
        let (was, holder) = (std::mem::replace(&mut player.ride, ride), player.entity);
        let aloft = player.blocks[0] == NO_BLOCK;
        let content = Arc::clone(&self.content);
        let heard: Vec<(EntityId, bool)> = (self.effects.on(holder))
            .filter_map(|held| {
                let fields = ride_fields(content.prefabs.get(&held.prefab)?)?;
                Some((held.id, ride_change(was, ride, fields)?))
            })
            .collect();
        let mut landed = Landed::default();
        for (trigger, fires) in heard {
            if fires {
                landed
                    .events
                    .extend(self.alight(session, |waiting, _| waiting == trigger));
                landed.extend(self.fire_ride(trigger, now));
            } else if aloft && self.lays_block_trigger(holder, trigger) {
                let landing = self.players.get_mut(&session).map(|p| &mut p.landing);
                if let Some(landing) = landing.filter(|l| l.iter().all(|(t, _)| *t != trigger)) {
                    landing.push((trigger, now));
                }
            } else {
                landed.events.extend(self.unfire(holder, trigger));
            }
        }
        landed
    }

    /// The 0x5A `trigger`'s unfire on `holder`: what it applied ends, told.
    fn unfire(&mut self, holder: EntityId, trigger: EntityId) -> Vec<Outgoing> {
        let applied = (self.effects.on(holder))
            .filter(|effect| effect.parent == Some(trigger))
            .map(|effect| effect.id)
            .collect();
        self.end_effects(applied, true)
    }

    /// Whether `holder` holds a 0x310 that `trigger`'s applies laid, at any depth.
    fn lays_block_trigger(&self, holder: EntityId, trigger: EntityId) -> bool {
        let laid = |held: &super::Effect| {
            let parents = std::iter::successors(held.parent, |&id| self.effects.get(id)?.parent);
            parents.take(8).any(|parent| parent == trigger)
        };
        (self.effects.on(holder))
            .filter(|held| held.component == BLOCK_TRIGGER_COMPONENT)
            .any(laid)
    }

    /// Runs the unfires that `session`'s player waits to land for, those `due` picks by trigger and
    /// by when each was heard (module docs).
    pub(crate) fn alight(
        &mut self,
        session: SessionId,
        due: impl Fn(EntityId, Instant) -> bool,
    ) -> Vec<Outgoing> {
        let Some(player) = self.players.get_mut(&session) else {
            return Vec::new();
        };
        let holder = player.entity;
        let (ran, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut player.landing)
            .into_iter()
            .partition(|&(trigger, at)| due(trigger, at));
        player.landing = kept;
        let ran = ran
            .into_iter()
            .flat_map(|(trigger, _)| self.unfire(holder, trigger));
        ran.collect()
    }

    /// The waiting unfires of dead players, and those [`LANDING_WAIT`] old at `now`, run (module
    /// docs).
    pub(crate) fn alight_late(&mut self, now: Instant) -> Vec<Outgoing> {
        let waiting: Vec<(SessionId, bool)> = (self.players.iter())
            .filter(|(_, player)| !player.landing.is_empty())
            .map(|(session, player)| (*session, player.death.is_some()))
            .collect();
        let late = |dead| move |_, at: Instant| dead || now >= at + LANDING_WAIT;
        let waiting = waiting.into_iter();
        waiting
            .flat_map(|(session, dead)| self.alight(session, late(dead)))
            .collect()
    }

    /// The 0x5A `trigger` just added at `now`: its fire when its player holder rides as its s2
    /// asks, as a change from foot would fire it (module docs).
    pub(crate) fn ride_added(&mut self, trigger: EntityId, now: Instant) -> Landed {
        let held = self.effects.get(trigger);
        let fields = held.and_then(|held| ride_fields(self.content.prefabs.get(&held.prefab)?));
        let ride = held.and_then(|held| Some(self.player_of(held.holder)?.1.ride));
        match ride.zip(fields) {
            Some((ride, fields)) if ride_change(Ride::FOOT, ride, fields) == Some(true) => {
                self.fire_ride(trigger, now)
            }
            _ => Landed::default(),
        }
    }

    /// The 0x5A `trigger`'s fire at `now` (module docs).
    fn fire_ride(&mut self, trigger: EntityId, now: Instant) -> Landed {
        let content = Arc::clone(&self.content);
        let Some(held) = self.effects.get(trigger) else {
            return Landed::default();
        };
        let holder = held.holder;
        let found = content.prefabs.get(&held.prefab);
        let detail = found.and_then(|found| Some(&found.effect.as_ref()?.detail));
        let Some(EffectDetail::RideTrigger { applies, .. }) = detail else {
            return Landed::default();
        };
        let path = &applies.effect;
        let holds = (self.effects.on(holder))
            .any(|child| child.parent == Some(trigger) && child.prefab == *path);
        let Some(effect) = content
            .prefabs
            .get(path)
            .filter(|_| !holds && self.live(holder))
        else {
            return Landed::default();
        };
        if self.check(holder, path, effect, now).is_err() {
            return Landed::default();
        }
        let who = (holder, self.cast_by(holder, applies), None);
        let applied = self.apply_under(who, Some(trigger), path, Via::of(applies), now);
        Landed {
            events: applied.events,
            spawns: applied.spawns,
        }
    }

    /// The block trigger `trigger`'s run at `now`, at its add or at its player holder's move
    /// (module docs): what its ends and applies tell, and the spawns they ask for.
    pub(crate) fn run_blocks(&mut self, trigger: EntityId, now: Instant) -> Landed {
        let content = Arc::clone(&self.content);
        let Some(held) = self.effects.get(trigger) else {
            return Landed::default();
        };
        let (holder, caster, was) = (held.holder, held.caster, held.state.blocks);
        let found = content.prefabs.get(&held.prefab);
        let detail = found.and_then(|found| Some(&found.effect.as_ref()?.detail));
        let Some(EffectDetail::BlockTrigger {
            feet,
            body,
            with_caster,
        }) = detail
        else {
            return Landed::default();
        };
        let ids = self
            .player_of(holder)
            .map_or([NO_BLOCK; 2], |(_, p)| p.blocks);
        if let Some(held) = self.effects.get_mut(trigger) {
            held.state.blocks = Some(ids);
        }
        let was = was.unwrap_or([NO_BLOCK; 2]);
        let child = |entry: &BlockEntry| {
            (self.effects.on(holder))
                .find(|child| child.parent == Some(trigger) && child.prefab == entry.effect)
                .map(|child| child.id)
        };
        let (mut ends, mut applies) = (Vec::new(), Vec::<&str>::new());
        for (list, k) in [(feet, 0), (body, 1)] {
            if was[k] == ids[k] {
                continue;
            }
            for entry in list {
                match (entry.matches(ids[k]), child(entry)) {
                    (false, Some(applied)) if entry.tracked => ends.push(applied),
                    (true, None) if !applies.contains(&entry.effect.as_str()) => {
                        applies.push(&entry.effect);
                    }
                    _ => {}
                }
            }
        }
        let mut landed = Landed {
            events: self.end_effects(ends, true),
            spawns: Vec::new(),
        };
        let by = if *with_caster { caster } else { holder };
        for path in applies {
            let Some(effect) = content.prefabs.get(path) else {
                continue;
            };
            if !self.live(holder) || self.check(holder, path, effect, now).is_err() {
                continue;
            }
            let parent = self.effects.get(trigger).map(|_| trigger);
            let applied = self.apply_under((holder, by, None), parent, path, Via::Applier, now);
            landed.events.extend(applied.events);
            landed.spawns.extend(applied.spawns);
        }
        landed
    }

    /// The end of `holder`'s use of an item of the slot type `slot_type` (module docs): what each of
    /// its triggers with f20 that hears that slot type applied ends, told, and their queued fires
    /// go.
    pub(crate) fn hear_end(&mut self, holder: EntityId, slot_type: i64) -> Vec<Outgoing> {
        let content = &self.content;
        let removing: Vec<EntityId> = (self.effects.on(holder))
            .filter(|held| {
                let found = content.prefabs.get(&held.prefab);
                let detail = found.and_then(|found| Some(&found.effect.as_ref()?.detail));
                matches!(detail, Some(EffectDetail::Trigger(trigger))
                    if trigger.removes_at_end && trigger.on_begin == slot_type)
            })
            .map(|held| held.id)
            .collect();
        if removing.is_empty() {
            return Vec::new();
        }
        self.effects
            .fires
            .retain(|fire| !removing.contains(&fire.trigger));
        let applied = self
            .effects
            .iter()
            .filter(|effect| (effect.parent).is_some_and(|parent| removing.contains(&parent)));
        let applied = applied.map(|effect| effect.id).collect();
        self.end_effects(applied, true)
    }

    /// The player `holder`'s cooldown of `seconds` for `path`, its owner told; nothing for a holder
    /// that is no player (module docs).
    pub(super) fn cool_down(
        &mut self,
        holder: EntityId,
        path: &str,
        seconds: f64,
    ) -> Vec<Outgoing> {
        let Some(&session) = self.ents.session.get(&holder) else {
            return Vec::new();
        };
        let Some(player) = self.players.get_mut(&session) else {
            return Vec::new();
        };
        // One charge, no ready VFX or sound, at the holder's CooldownSpeed (FACT `FUN_140655ec0`
        // → `FUN_14065ca10`).
        let started = player
            .cooldowns_mut()
            .start(path, seconds, "", "", 1, false);
        started
            .map(|started| Outgoing::new(session, started.told(holder)))
            .into_iter()
            .collect()
    }
}

impl Sim {
    /// The marker of `holder`'s trigger `trigger` in `map`, at its first activation, in a delve's
    /// world alone ([`WorldEvent::EffectMarked`], [`crate::delves::mods`]); nothing once it was
    /// told. A death's fire marks a trigger its holder's death ended unseen (`dead`): its holder's
    /// players still hold it, and it fires once.
    pub(crate) fn mark_trigger(
        &mut self,
        holder: EntityId,
        trigger: EntityId,
        map: super::EffectMap,
        dead: bool,
    ) -> Vec<Outgoing> {
        if self.delve_mods.is_none() {
            return Vec::new();
        }
        let told = match self.effects.get_mut(trigger) {
            Some(held) => std::mem::replace(&mut held.state.marked, true),
            None => !dead,
        };
        if told {
            return Vec::new();
        }
        let event = WorldEvent::EffectMarked {
            holder,
            effect: trigger,
            map,
        };
        self.to_all(&event)
    }

    /// The mobs' state changes of a tick, `states`, in a delve's world: each that took a target
    /// where it held none heard on its f11 triggers ([`Heard::Aggro`]; module docs).
    pub(crate) fn hear_states(&mut self, states: Vec<(EntityId, crate::mobs::MobState)>) {
        let Some(mods) = self.delve_mods.as_mut() else {
            return;
        };
        let mut aggro = Vec::new();
        for (mob, state) in states {
            if let crate::mobs::MobState::Chase { target } = state {
                if mods.chasing.insert(mob) {
                    aggro.push((mob, target));
                }
            } else {
                mods.chasing.remove(&mob);
            }
        }
        for (mob, target) in aggro {
            self.hear(mob, Heard::Aggro { target });
        }
    }
}

impl Instance {
    /// The block ids under `session`'s live player's feet and at its body where it stands, kept,
    /// and what its block triggers then tell, with their spawns'; nothing when they
    /// are the ones kept.
    pub(crate) fn follow_blocks(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let player = self.sim.players.get(&session);
        let Some(player) = player.filter(|player| player.death.is_none()) else {
            return Vec::new();
        };
        let (holder, feet, liquid) = (player.entity, player.position, player.liquid.kind);
        let was = player.blocks;
        let under = Position::new(feet.x, feet.y - FEET_DROP, feet.z)
            .block()
            .and_then(|pos| self.cell_at(pos, self.is_open()))
            .filter(|cell| block_kinds::collides(cell.kind));
        let blocks = [
            under.map_or(NO_BLOCK, |cell| cell.kind),
            if liquid == 0 { NO_BLOCK } else { liquid },
        ];
        // Each held 0x310 heard the kept ids at its add or the last move.
        if blocks == was {
            return Vec::new();
        }
        if let Some(player) = self.sim.players.get_mut(&session) {
            player.blocks = blocks;
        }
        let triggers: Vec<EntityId> = (self.sim.effects.on(holder))
            .filter(|held| held.component == BLOCK_TRIGGER_COMPONENT)
            .map(|held| held.id)
            .collect();
        let mut events = Vec::new();
        for trigger in triggers {
            let landed = self.sim.run_blocks(trigger, now);
            events.extend(landed.events);
            events.extend(self.run_spawns(landed.spawns, now));
        }
        if blocks[0] != NO_BLOCK {
            events.extend(self.sim.alight(session, |_, _| true));
        }
        events
    }
}
