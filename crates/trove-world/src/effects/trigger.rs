//! The combat-event trigger (0x12C; FACT `FUN_140656ae0`, `FUN_140655ec0`, `FUN_140654cb0`,
//! census exe section 1). Its holder's events queue a fire ([`Heard`]): a hit it deals that takes
//! health, with f16's tag and none of f30's among its entity's prefab tags or an effect's hit's
//! prefab's (INFERRED: a hit carries its bullet's tags or its effect's; a strike, of neither,
//! none, but an engine-run swing its item's, the Lunar Lancer's step LL3), with f13 a critical one
//! (FACT census exe section 1; the Tomb Raiser's step TR9), and with f28 one that leaves its victim
//! at or below f7 × its most, both truncated as f3's, but above 0 (FACT `FUN_140655720`, after the
//! hit's health write), a heal that takes it from below f7 × its most to at least that, a hit it
//! lives through, a death save's too (INFERRED), of at least 1 that takes its health from above f7
//! × its most, as an int64, to at or below it, with f25 not an effect's (f3, FACT `FUN_1406554e0`;
//! Shadow Titans step PG3, on a player since faetrickster step FT1), a hit of at least 1 it lives
//! through, but a fall's, a spike's, one of flag 2 or with f25 an effect's, f16 and f30 read as
//! f1's (f0, FACT the same; knight step KN5), and with f8 such a hit whose attacker has a brain,
//! a mob's bullet's its mob (FACT the same and `FUN_1408d9450`; one fire for f0 and f8 both,
//! ours; the Candy Barbarian's step CB2), its begin of an item at the slot type f14 above 0, an
//! engine-run item's own or an Other's where its bar binds it (FACT `FUN_140654f20`; the gunslinger
//! design's D24), none at f14's −1 (FACT: no listener on the combat input then), its death by
//! a hit or a drain (f2; FACT `FUN_14066c0c0`), which outlives the trigger gone with it, its death
//! save (f10), a mob's death, whoever killed it, within [`NEAR_DEATH_REACH`] of it, 3D, a
//! mob hostile to it (f9, FACT `FUN_140655a20`; the Tomb Raiser's step TR6) holding none of f30's
//! tags among its own (INFERRED, as f1's hit tags) and f22's among its own or its effects' as it
//! dies (FACT `FUN_1407a2350`; the Dino Tamer's step DT2), and a set of its player holder's whole
//! energy, a spend's, a heal's or a drain's but not regeneration's, to a share of the integer
//! maximum at or below f33 or at or above f34 (FACT `FUN_140655980`, `FUN_1408c2030`; the
//! Solarion's step SO4). On its dead holder an f2's effect runs at the next tick, a dead player's
//! before that tick ends its effects, a spawn where it fell, and anything else by a carve-out
//! (ours, the Tomb Raiser's design section 2.6): while it still lingers
//! ([`crate::ability_entities::DEATH_LINGER`] for a minion) the holder counts as live for that one
//! apply and what it applies to it, so a 0x108 put on it fires at once with the place it fell, and
//! goes with it; on a dead player the fires its triggers hear from that apply run so too, in that
//! tick or the next (ours, the Lunar Lancer's D32: a death's energy set ends the Lancer's form and
//! its fuel; a listed class's other player death triggers, the Boomeranger chicken pack's, only
//! spawn); nothing else adds to a dead holder.
//!
//! With f23 above 1 only every f23rd of the events it hears queues a fire, the count kept on the
//! held trigger, from 0 at its add, through its refreshes (FACT `FUN_1406561e0`, after the event's
//! own tests and before the queue; INFERRED that a refresh keeps it; faetrickster step FT1).
//!
//! The fires go at the next tick (FACT: the trigger's own tick fires what its listeners queued;
//! OBSERVED: a bloom's burst came one frame after the heal that filled it, S1). A fire whose
//! holder's cooldown for its effect's path runs, whose effect CanApply refuses on its target, or
//! whose draw from the instance's dice passes f5 does nothing (FACT; ours: no draw at f5 1 or
//! more). A fire on a target dead but still placed, not its own dead holder, takes its drops
//! alone, as a kill's f16 does, and one of another effect draws nothing (`Sim::takes_dead`;
//! INFERRED, the Shadow Hunter's step SH2: an orb off a mob its blast killed). A player's chain's whose effect carries f16's tag refreshes its
//! caster's copy on the target where one is held, which starts its base f9 as a landed apply
//! does, and starts its cooldown, as before gaps step G4 (ours: its own hit would set it off at
//! every tick once a re-apply adds a copy; the Gunslinger's execute keeps one per hit, its
//! design's D10).
//! Its effect goes on its holder, or with s2.f6 false on the event's other side, cast and
//! mapped as its s1 says ([`trove_content::tables::Applies`]); what it throws from a
//! `RandomVelocity` place starts from its holder all the same, while a `Basic` spawn starts at the
//! effect's holder (INFERRED from S1's one Mini Bloom seed, its 0x11A on the victim by s2.f6
//! false, born at its player and naming it as its parent; the counter-case for the next exe read
//! is `npcdeath_explosion_spawner`, a `Basic` one whose gem has killed enemies explode). Once it
//! is added, refreshed, run as a 0x5C not held or asks for a spawn (INFERRED: the exe asks whether
//! its target holds it; Final Fairy's 200 s is on such a 0x5C), a player holder's cooldown of f4
//! seconds starts, keyed by the effect's path, its owner told. With s2.f20 or f21, what it applied
//! is its own, and any end of its holder's use of an item it heard begin ends it, told, and drops
//! its fires still queued, as a begin and its end may come in one tick (the Dracolyte's design,
//! D16; `Sim::hear_end`); its own end takes it with it too (ours: an effect that never ends stays
//! nowhere without its trigger).
//!
//! The jump trigger (0x388) fires at its holder's jump, in the listener's own call, so in the
//! jump's tick: one of phase `Started` applies its effect to its holder, through CanApply, a held
//! copy from the same caster refreshed; any other phase never fires, nor does a landing end what
//! it applied (FACT `FUN_140687030`, `FUN_1406c16c0`; faetrickster step FT3).
//!
//! The ride trigger (0x5A) hears its player holder's ride as the authority's 0xA2 stands
//! ([`crate::abilities::Ride`]): it fires at its add when the player rides a conveyance of s2's
//! slot type or kind, and at a ride change to a slot type of s2 f0 or a kind of s2 f1; it unfires
//! at the ride's end, at a change of kind away from s2 f1 and at its own end. A fire applies s1 to
//! its holder through CanApply, the trigger its parent, unless the holder holds that effect under
//! it already; an unfire ends what it applied, told (FACT `FUN_1406fa050`, `FUN_1406f9f20`,
//! `FUN_1406f9e70`, `FUN_1406c16c0`, `FUN_1406c1650`; the Vanguardian's step CF3). An unfire heard
//! while its holder's feet read no block and a 0x310 its applies laid is held waits for the
//! landing: it runs right after the block triggers of the first move whose feet find a block, or
//! at once at a jump, a fire of that 0x5A, the holder's death, or [`LANDING_WAIT`] on (the client
//! dismounts before its landing move, OBSERVED 5 of 8 landings at 0.03 to 0.46 s, while the exe's
//! 0x310 reads the ground each tick, FACT `FUN_14062c710`; ours the wait; glitches step GL4).
//!
//! The block trigger (0x310) hears the block ids its player holder's last move read
//! ([`Instance::follow_blocks`]): under the feet, the kind of the cell 0.01 below its position when
//! that cell stops a player (ours: troved has no grounded flag; FACT the exe's 0.01 query of mask
//! 0x40E, `FUN_1408f7980`; INFERRED the same bits as `block_kinds::COLLIDING`), and at the body the
//! liquid its 0x26 names ([`crate::liquids`]), else [`NO_BLOCK`]. At its add and at each move a
//! list whose id changed from its last, both [`NO_BLOCK`] at the add, first ends what each tracked
//! entry no longer matching applied, told, then applies each matching entry not held from it,
//! through CanApply, cast by its caster with f4, else by its holder, the trigger its parent (FACT
//! `FUN_14062c710`, `FUN_14062c830`, `FUN_14062c590`). The applies come after the walk, as one may
//! end the trigger (ours: the Vanguardian's Touchdown removes its own 0x310); those after it have
//! no parent. A mob's never fires (ours: troved reads no mob's block).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::tables::{
    BLOCK_TRIGGER_COMPONENT, BlockEntry, EffectDetail, JUMP_STARTED, NEAR_DEATH_REACH, NO_BLOCK,
};

use super::{Outcome, SpawnRequest, Via, has_tag};
use crate::SessionId;
use crate::abilities::Ride;
use crate::ability_entities::root_of;
use crate::block_kinds;
use crate::events::{EntityId, Outgoing};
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
}

/// An event a holder's triggers hear (module docs).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Heard<'a> {
    /// It dealt `victim` a hit that took health, `critical` or not, through the ability entity
    /// `by` if any, or an effect's of tags `tags`, leaving it at `health` of its most `max`.
    Dealt {
        victim: EntityId,
        by: Option<EntityId>,
        tags: &'a [String],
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
    /// 1 of its health, and it lives.
    Taken {
        attacker: EntityId,
        by: Option<EntityId>,
        tags: &'a [String],
        effect: bool,
    },
    /// It began an item of this slot type.
    Began(i64),
    /// A hit of `killer` took it to 0.
    Died { killer: EntityId },
    /// A lethal hit left it at 1, by the death save.
    Saved,
    /// The mob `dead` died near it, hostile to it.
    NearDeath { dead: EntityId },
    /// Its whole energy was set, changed, to this share of its integer maximum.
    Energy(f32),
}

/// The share `share` of `max` as the exe takes it, truncated to an int64 (FACT `FUN_1406554e0`).
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn threshold(max: f64, share: f64) -> f64 {
    (max * share) as i64 as f64
}

/// The s2 slot type and kind of `found`, a 0x5A.
fn ride_fields(found: &trove_content::tables::Prefab) -> Option<(i64, i64)> {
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
        if self.effects.is_empty() {
            return;
        }
        let content = &self.content;
        let tags = match event {
            Heard::Dealt { by: Some(by), .. } | Heard::Taken { by: Some(by), .. } => {
                self.ents.tags.get(&by).map_or(&[][..], Vec::as_slice)
            }
            Heard::Dealt { tags, .. } | Heard::Taken { tags, .. } => tags,
            Heard::NearDeath { dead } => self.ents.tags.get(&dead).map_or(&[][..], Vec::as_slice),
            _ => &[],
        };
        // What a death trigger's effect sets off on its dead player outlives the triggers too.
        let mourned =
            self.effects.mourned == Some(holder) && self.ents.session.contains_key(&holder);
        let mourning = matches!(event, Heard::Died { .. }) || mourned;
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
                let (fires, other) = match event {
                    Heard::Dealt {
                        victim,
                        critical,
                        health,
                        max,
                        ..
                    } => {
                        let left = health.trunc();
                        let low = left > 0.0 && left <= threshold(max, trigger.health_share);
                        let heard = trigger.on_dealt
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
                        attacker, effect, ..
                    } => {
                        let heard = (trigger.on_taken || (trigger.on_taken_by_brain && by_brain))
                            && !(effect && trigger.fell_unheard_effects);
                        (heard && tagged && !blocked, attacker)
                    }
                    Heard::Began(slot_type) => (
                        trigger.on_begin != -1 && trigger.on_begin == slot_type,
                        holder,
                    ),
                    Heard::Died { killer } => (trigger.on_death, killer),
                    Heard::Saved => (trigger.on_saved, holder),
                    Heard::NearDeath { dead } => {
                        let gate = &trigger.dead_tag;
                        let gated = gate.is_empty() || self.holds_tag(dead, gate);
                        (trigger.on_near_death && !blocked && gated, dead)
                    }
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
                };
                fires.then_some((fire, trigger.every))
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
        #[allow(clippy::cast_precision_loss)]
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
    }

    /// The triggers' part of the tick at `now`, before the periodic kinds: the fires queued since
    /// the last, in order (module docs); what the players are told and the spawns asked for. The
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
            let cooling = self
                .player_of(holder)
                .is_some_and(|(_, player)| player.cooldowns().remaining(path) > 0.0);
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
                self.refresh_effect(held, None, &base.base, now, &mut landed.events);
                self.cool(target, path, effect, now, &mut landed.events);
                let cooled = self.cool_down(holder, path, trigger.cooldown);
                landed.events.extend(cooled);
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
                Some(Outcome::Added(_) | Outcome::Refreshed(_) | Outcome::Ran | Outcome::Spawn)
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
    fn cool_down(&mut self, holder: EntityId, path: &str, seconds: f64) -> Vec<Outgoing> {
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

impl Instance {
    /// The block ids under `session`'s live player's feet and at its body where it stands, kept,
    /// and what its block triggers then tell, with their spawns' (module docs); nothing when they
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
