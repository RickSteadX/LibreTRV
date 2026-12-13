//! The periodic self-apply (0x13C; FACT `FUN_140705870`, `FUN_140705690`): it applies its s1.f0 to
//! its holder with its own source, cast and mapped as its s1 says
//! ([`libretrv_content::tables::Applies`]), in map f0 or through a 0x5C in f1 (OBSERVED S1). It fires
//! one period after its add, or with s2.f2 inside its add (FACT `FUN_1407055b0`, `FUN_140705630`;
//! inside a 0x5C list INFERRED), then at the first tick at or past each period after the tick it
//! fired on (OBSERVED: a plant's heals 0.36 s apart at the 0.33 s period, golden C); without s2.f1
//! a holder with a brain fires only in its brain state 2, its attack state (FACT; trvd: a mob's or
//! a walking minion's chase, a turret's target), and one failing its own 0x1DE skips the fire
//! (FACT).
//!
//! The periodic spawner (0x108; FACT `FUN_1405fcc90`, `FUN_1405fc500`) fires at its add, or s2.f6
//! seconds later, then on the same rule; each fire runs its finder
//! ([`crate::ability_entities::finder`]) or its own shape at its holder or bone (FACT
//! `FUN_1405fc160`), its s1.f0 going on each found as its child, an aura ending when it no longer
//! finds its holder (`aura`). A fire by its own shape leaves a copy held alone (ours; OBSERVED a
//! melee boomerang's entry never stretched, why UNKNOWN).
//!
//! A delayed 0x5C fires once at the first tick at or past its delay, before its end
//! ([`crate::effects`]). A block converter (0x1F4) acts at its add and each f2 after
//! ([`crate::converters`]; FACT `FUN_140623930`, `FUN_1406237b0`), but none of a summon's
//! ([`crate::entities::Entities::summons`]).
//! A 0x13C the server put on a player (`Via::System`) applies as the server's own, its child told
//! by its mods and its refreshes alone (INFERRED: the omni tool's `mining_boost_effect`, OBSERVED
//! only as a 0x0E mod and index-136 resets, never in 0x102, plan G2b).

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{BlockTransformer, EffectDetail, Periodic, Pulse};
use tracing::debug;

use super::{Application, Ask, Refresh, Via};
use crate::ability_entities::{cells, finder};
use crate::converters::Conversion;
use crate::events::EntityId;
use crate::instance::{Landed, Sim};
use crate::mobs::MobState;

/// `seconds` as a period; `None` for one that is not finite and above 0, which never fires again
/// (ours). Also a damage over time's step ([`super::dot`]).
pub(super) fn period(seconds: f64) -> Option<Duration> {
    (seconds.is_finite() && seconds > 0.0)
        .then(|| Duration::try_from_secs_f64(seconds).ok())
        .flatten()
}

/// The first apply of `periodic` added at `start` (module docs).
pub(super) fn first_fire(periodic: &Periodic, start: Instant) -> Option<Instant> {
    if periodic.at_once {
        return Some(start);
    }
    period(f64::from(periodic.period)).and_then(|step| start.checked_add(step))
}

/// The first fire of `pulse` added at `start`: then, or its delay later (module docs).
pub(super) fn first_pulse(pulse: &Pulse, start: Instant) -> Option<Instant> {
    match period(pulse.delay) {
        Some(delay) => start.checked_add(delay),
        None => Some(start),
    }
}

impl Sim {
    /// Whether the held effect `id` is due to fire at `now`.
    pub(super) fn due(&self, id: EntityId, now: Instant) -> bool {
        self.effects
            .get(id)
            .and_then(|effect| effect.state.next_fire)
            .is_some_and(|at| at <= now)
    }

    /// The periodic kinds' part of the tick at `now`, after the effects' ends: each held 0x13C or
    /// 0x108, a delayed 0x5C, a drain ([`super::drain`]) or a taunt's finder ([`super::taunt`]),
    /// whose next fire `now` reached fires, in id order (module docs), then the walks of the tier
    /// managers added since the last ([`super::tiers`]); what the players are told
    /// and the spawns asked for. The damage over time's hits these queue land with the tick's own
    /// ([`Sim::tick_damage`]). One whose holder died since the tick's ends (a trigger's hit, an
    /// earlier fire) fires nothing: the next tick's ends take it.
    pub(crate) fn tick_periodic(&mut self, now: Instant) -> Landed {
        let mut landed = Landed::default();
        let due: Vec<EntityId> = self
            .effects
            .iter()
            .filter(|effect| effect.state.next_fire.is_some_and(|at| at <= now))
            .map(|effect| effect.id)
            .collect();
        let content = Arc::clone(&self.content);
        for id in due {
            // An apply before it may have ended it, or killed its holder.
            let Some(holder) = self.effects.get(id).map(|effect| effect.holder) else {
                continue;
            };
            if self.ents.dead(holder) && self.effects.mourned != Some(holder) {
                continue;
            }
            let Some(effect) = self.effects.get_mut(id) else {
                continue;
            };
            let found = content.prefabs.get(&effect.prefab);
            let detail = found.and_then(|found| Some(&found.effect.as_ref()?.detail));
            match detail {
                Some(EffectDetail::Apply(list)) => {
                    effect.state.next_fire = None;
                    let (holder, caster, source) = (effect.holder, effect.caster, effect.source);
                    let ends = !list.held || effect.end.is_some_and(|end| now > end);
                    // With s1.f4 its holder's owner's, none without one (`Sim::list_holder`).
                    if let Some(holder) = self.list_holder(holder, list) {
                        for next in &list.effects {
                            // Not once a child ended it (`Sim::apply_list`).
                            if list.held && self.effects.get(id).is_none() {
                                break;
                            }
                            let parent = list.held.then_some(id);
                            let who = (holder, caster, source);
                            let applied = self.apply_under(who, parent, next, Via::Applier, now);
                            landed.events.extend(applied.events);
                            landed.spawns.extend(applied.spawns);
                        }
                    }
                    if ends {
                        self.end_effect(id, true, &mut landed.events);
                    }
                }
                _ => {
                    let mut out = Application::default();
                    self.fire_timer(id, now, 0, &mut out);
                    landed.events.extend(out.events);
                    landed.spawns.extend(out.spawns);
                }
            }
        }
        // The tier managers these fires put on walk now (`super::tiers`).
        landed.events.extend(self.walk_added(now));
        landed
    }

    /// The fire at `now` of the held timer `id` into `out`, its applies `depth` deep: a 0x13C's,
    /// a 0x108's, a converter's, a drain's or a taunt finder's, each its next a period on (module
    /// docs). The tick and the add both fire through it.
    pub(super) fn fire_timer(
        &mut self,
        id: EntityId,
        now: Instant,
        depth: u8,
        out: &mut Application,
    ) {
        let content = Arc::clone(&self.content);
        let Some(effect) = self.effects.get_mut(id) else {
            return;
        };
        let found = content.prefabs.get(&effect.prefab);
        let periodic = match found.and_then(|found| Some(&found.effect.as_ref()?.detail)) {
            Some(EffectDetail::Periodic(periodic)) => periodic,
            Some(EffectDetail::Pulse(_)) => return self.pulse(id, now, depth, out),
            Some(EffectDetail::Convert(transformer)) => return self.convert(id, transformer, now),
            Some(EffectDetail::Drain(drain)) => {
                return out.events.extend(self.drain(id, drain, now));
            }
            Some(EffectDetail::Taunt(_)) => return self.find_turned(id, now),
            _ => return,
        };
        effect.state.next_fire =
            period(f64::from(periodic.period)).and_then(|step| now.checked_add(step));
        let (holder, source, system) = (effect.holder, effect.source, effect.rpc_refresh);
        let brain = self.ents.brain.contains_key(&holder) || self.ents.minion.contains_key(&holder);
        let gated = found.and_then(|found| found.requirements.as_ref());
        if (!periodic.always && brain && !self.attacking(holder))
            || gated.is_some_and(|gate| !self.meets_all(holder, gate, now))
        {
            return;
        }
        let ask = Ask {
            holder,
            caster: self.cast_by(holder, &periodic.applies),
            source,
            refresh: Refresh::Caster,
            parent: None,
        };
        // One the server put on a player applies as the server's own (module docs).
        let via = if system {
            Via::System
        } else {
            Via::of(&periodic.applies)
        };
        self.apply_step(ask, &periodic.applies.effect, via, now, depth, out);
    }

    /// Whether the brain of `holder` is in its state 2, the attack state (0x76 `meleeattack` or
    /// `shootattack`, a turret's `shootattackimmobile`; FACT the state maps): a mob or a walking
    /// minion chasing, a turret holding a target.
    fn attacking(&self, holder: EntityId) -> bool {
        match self.any_brain(holder) {
            Some(brain) => matches!(brain.shown_state(), Some(MobState::Chase { .. })),
            None => (self.ents.minion.get(&holder)).is_some_and(|minion| minion.target.is_some()),
        }
    }

    /// The act at `now` of the held converter `id` (module docs): queued with its holder's place
    /// and facing, its next a period on.
    pub(super) fn convert(&mut self, id: EntityId, transformer: &BlockTransformer, now: Instant) {
        let Some(effect) = self.effects.get_mut(id) else {
            return;
        };
        let step = period(f64::from(transformer.period));
        effect.state.next_fire = step.and_then(|step| now.checked_add(step));
        let (holder, caster) = (effect.holder, effect.caster);
        // A summon's converts nothing (`Sim::wear_from`).
        let summon = self.ents.summons(caster, holder);
        if let Some(at) = self.at(holder, now).filter(|_| !summon) {
            let (transformer, yaw) = (transformer.clone(), self.yaw(holder).unwrap_or(0.0));
            self.converting.push(Conversion {
                transformer,
                holder,
                at,
                yaw,
            });
        }
    }

    /// The fire at `now` of the held 0x108 `id` into `out`, its applies `depth` deep, its next one
    /// a period on (module docs).
    pub(super) fn pulse(&mut self, id: EntityId, now: Instant, depth: u8, out: &mut Application) {
        let content = Arc::clone(&self.content);
        let Some(effect) = self.effects.get_mut(id) else {
            return;
        };
        let Some(found) = content.prefabs.get(&effect.prefab) else {
            return;
        };
        let Some(EffectDetail::Pulse(pulse)) = found.effect.as_ref().map(|effect| &effect.detail)
        else {
            return;
        };
        effect.state.next_fire = period(pulse.period).and_then(|step| now.checked_add(step));
        let holder = effect.holder;
        let caster = self.cast_by(holder, &pulse.applies);
        let refresh = match found.finder {
            Some(_) if !self.ents.brain.contains_key(&caster) => Refresh::Caster,
            _ => Refresh::Keep,
        };
        let null = crate::geode::behaviours::null_found(self, holder, &pulse.applies, now);
        let found = match (&found.finder, pulse.shape) {
            _ if null.is_some() => null.unwrap_or_default(),
            (Some(finder), _) => {
                let leaves = finder::Leaves::Holder {
                    kept: pulse.keeps_holder,
                };
                finder::find_leaving(self, holder, finder, leaves, now)
            }
            (None, Some(shape)) => {
                let bone = Some(&pulse.bone).filter(|bone| !bone.is_empty());
                let mut anchor = bone.and_then(|bone| self.anchor(holder, bone, [0.0; 3], now));
                // Its offset in world axes, into the holder's frame.
                let yaw = self.yaw(holder).unwrap_or(0.0);
                let offset = cells::turned(pulse.offset, -yaw);
                if let Some(anchor) = &mut anchor {
                    anchor.at = [0, 1, 2].map(|k| anchor.at[k] + offset[k]);
                }
                let found = finder::hostile_in(self, holder, anchor, shape, now);
                found.iter().map(|target| target.entity).collect()
            }
            (None, None) => {
                debug!(prefab = %found.path, "a periodic spawner with no finder or shape finds none");
                Vec::new()
            }
        };
        let targets = match (pulse.at_holder, found.is_empty()) {
            (true, false) => vec![holder],
            (true, true) => Vec::new(),
            (false, _) => found,
        };
        let ask = Ask {
            holder,
            caster,
            source: None,
            refresh,
            parent: Some(id),
        };
        let via = Via::of(&pulse.applies);
        for &target in &targets {
            let ask = Ask {
                holder: target,
                ..ask
            };
            self.apply_step(ask, &pulse.applies.effect, via, now, depth, out);
        }
        if self.spreads_aura(&pulse.applies) {
            self.end_unfound(id, &targets, &mut out.events);
        }
    }
}
