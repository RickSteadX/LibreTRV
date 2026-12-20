//! The consume listener (0x1E0, [`UseTrigger`](libretrv_content::tables::UseTrigger)), the
//! player-event listener (0x2A2, [`PlayerEvent`]) and the random listener effect (0x2A6), every
//! emblem's "on flask use", the Quester's Vial's charge back and the Chaos and Vanguard Vials'
//! random emblem effect. but where marked.

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{Applies, EffectDetail, PlayerEvent, RandomEffect, Readiness};

use super::{Application, Ask, Outcome, Refresh, Via, pick_entry};
use crate::events::EntityId;
use crate::instance::{Landed, Sim};

/// What a listener does when its event comes.
struct Listener<'a> {
    /// The listener, held.
    id: EntityId,
    /// Its own path, its cooldown's key.
    own: &'a str,
    applies: &'a Applies,
    cooldown: f64,
    chance: f32,
}

impl Sim {
    /// `holder`'s consume of its item at `path` at `now`, heard by its listeners:
    /// what they apply goes in `out`, `depth` deep in the apply that consumed, 0 for Q's.
    pub(crate) fn hear_consume(
        &mut self,
        holder: EntityId,
        path: &str,
        now: Instant,
        depth: u8,
        out: &mut Application,
    ) {
        let content = Arc::clone(&self.content);
        let Some(item_type) = content.abilities.get(path).and_then(|item| item.slot_type) else {
            return;
        };
        let listeners: Vec<Listener> = (self.effects.on(holder))
            .filter_map(|held| {
                let found = content.prefabs.get(&held.prefab)?;
                match &found.effect.as_ref()?.detail {
                    EffectDetail::UseTrigger(listener)
                        if listener.on_consume && listener.item_type == item_type =>
                    {
                        Some(Listener {
                            id: held.id,
                            own: found.path.as_str(),
                            applies: &listener.applies,
                            cooldown: listener.cooldown,
                            chance: listener.chance,
                        })
                    }
                    _ => None,
                }
            })
            .collect();
        for listener in listeners {
            self.fire_listener(holder, &listener, now, depth, out);
        }
    }

    /// The dungeon or lair clear `holder`, a player, is paid for at `now`, heard by its 0x2A2s of
    /// s2.f1: what they tell and the spawns they ask for.
    pub(crate) fn hear_dungeon_done(&mut self, holder: EntityId, now: Instant) -> Landed {
        self.hear_player_event(holder, now, |event| event.on_dungeon_done)
    }

    /// A piece `holder`, a player, was given that its Magic Find raised, at `now`, heard by its
    /// 0x2A2s of s2.f0: what they tell and the spawns they ask for.
    pub(crate) fn hear_magic_find(&mut self, holder: EntityId, now: Instant) -> Landed {
        self.hear_player_event(holder, now, |event| event.on_magic_find)
    }

    /// An event of `holder`, a player, at `now`, heard by its 0x2A2s that `hears`.
    fn hear_player_event(
        &mut self,
        holder: EntityId,
        now: Instant,
        hears: impl Fn(&PlayerEvent) -> bool,
    ) -> Landed {
        let content = Arc::clone(&self.content);
        let listeners: Vec<Listener> = (self.effects.on(holder))
            .filter_map(|held| {
                let found = content.prefabs.get(&held.prefab)?;
                match &found.effect.as_ref()?.detail {
                    EffectDetail::PlayerEvent(event) if hears(event) => Some(Listener {
                        id: held.id,
                        own: found.path.as_str(),
                        applies: &event.applies,
                        cooldown: event.cooldown,
                        chance: event.chance,
                    }),
                    _ => None,
                }
            })
            .collect();
        let mut out = Application::default();
        for listener in listeners {
            self.fire_listener(holder, &listener, now, 0, &mut out);
        }
        let mut landed = Landed {
            events: out.events,
            spawns: out.spawns,
        };
        landed.extend(self.land_effect_hits(now));
        landed
    }

    /// `listener` of `holder` heard at `now`: its s1 on the holder, `depth` deep, in
    /// `out`, and its own cooldown once that made an effect.
    fn fire_listener(
        &mut self,
        holder: EntityId,
        listener: &Listener<'_>,
        now: Instant,
        depth: u8,
        out: &mut Application,
    ) {
        let content = Arc::clone(&self.content);
        let effect_path = listener.applies.effect.as_str();
        let Some(effect) = content.prefabs.get(effect_path) else {
            return;
        };
        let cooling = (self.player_of(holder))
            .is_some_and(|(_, player)| player.cooldowns().remaining(listener.own) > 0.0);
        if cooling
            || self.check(holder, effect_path, effect, now).is_err()
            || (listener.chance < 1.0 && self.dice.unit() > listener.chance)
        {
            return;
        }
        let ask = Ask {
            holder,
            caster: self.cast_by(holder, listener.applies),
            source: None,
            refresh: Refresh::Caster,
            parent: listener.applies.removed_at_end.then_some(listener.id),
        };
        let from = out.steps.len();
        let via = Via::of(listener.applies);
        self.apply_step(ask, effect_path, via, now, depth + 1, out);
        let made = (out.steps[from..].iter().rev())
            .find(|step| step.depth == depth + 1)
            .is_some_and(|step| {
                // A refresh starts none (`FUN_1406c16c0` returns 0 for it).
                matches!(
                    step.outcome,
                    Outcome::Added(_) | Outcome::Ran | Outcome::Spawn
                )
            });
        if made {
            out.events
                .extend(self.cool_down(holder, listener.own, listener.cooldown));
        }
    }

    /// The effect a 0x2A6 of `random` on `holder` applies, the s1 of the listener its draw picks;
    /// `None` when nothing weighs, or for a drawn entry that is missing or no 0x1E0.
    pub(super) fn draw_listener(
        &mut self,
        holder: EntityId,
        random: &RandomEffect,
    ) -> Option<String> {
        let content = Arc::clone(&self.content);
        let prefabs = &content.prefabs;
        let weighs = |path: &str| {
            let held = random.unique && self.effects.on(holder).any(|held| held.prefab == path);
            let unrun =
                prefabs.get(path).is_some() && !Readiness::of_chain(path, prefabs).chain_ready();
            !held && !unrun
        };
        let entries = (random.entries.iter())
            .filter(|(path, weight)| *weight > 0.0 && weighs(path))
            .cloned()
            .collect();
        let pool = RandomEffect {
            entries,
            ..random.clone()
        };
        let picked = pick_entry(&pool, self.dice.unit())?;
        match &prefabs.get(picked)?.effect.as_ref()?.detail {
            EffectDetail::UseTrigger(listener) => Some(listener.applies.effect.clone()),
            _ => None,
        }
    }
}
