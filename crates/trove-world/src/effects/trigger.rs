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
//! f1's (f0, FACT the same; knight step KN5), its begin of an item at the slot type f14 above 0, an
//! engine-run item's own or an Other's where its bar binds it (FACT `FUN_140654f20`; the gunslinger
//! design's D24), none at f14's −1 (FACT: no listener on the combat input then), its death by
//! a hit or a drain (f2; FACT `FUN_14066c0c0`), which outlives the trigger gone with it, its death
//! save (f10), a mob's death, whoever killed it, within [`NEAR_DEATH_REACH`] of it, 3D, a
//! mob hostile to it (f9, FACT `FUN_140655a20`; the Tomb Raiser's step TR6) holding none of f30's
//! tags among its own (INFERRED, as f1's hit tags), and a set of its player holder's whole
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
//! more). Its effect goes on its holder, or with s2.f6 false on the event's other side, cast and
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

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use trove_content::tables::{EffectDetail, JUMP_STARTED, NEAR_DEATH_REACH};

use super::{Outcome, SpawnRequest, Via, has_tag};
use crate::ability_entities::root_of;
use crate::events::{EntityId, Outgoing};
use crate::instance::{Landed, Sim};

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
                        let heard = trigger.on_taken && !(effect && trigger.fell_unheard_effects);
                        (heard && tagged && !blocked, attacker)
                    }
                    Heard::Began(slot_type) => (
                        trigger.on_begin != -1 && trigger.on_begin == slot_type,
                        holder,
                    ),
                    Heard::Died { killer } => (trigger.on_death, killer),
                    Heard::Saved => (trigger.on_saved, holder),
                    Heard::NearDeath { dead } => (trigger.on_near_death && !blocked, dead),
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
            if cooling || !holder_counts || !(on_dead || self.live(target)) {
                continue;
            }
            if self.check(target, path, effect, now).is_err()
                || (trigger.chance < 1.0 && f64::from(self.dice.unit()) > trigger.chance)
            {
                continue;
            }
            let caster = self.cast_by(holder, &trigger.applies);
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
            // The dead holder's carve-out, for this apply alone (module docs).
            self.effects.mourned = on_dead.then_some(holder);
            let applied = self.apply_under(who, parent, path, Via::of(&trigger.applies), now);
            self.effects.mourned = None;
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
