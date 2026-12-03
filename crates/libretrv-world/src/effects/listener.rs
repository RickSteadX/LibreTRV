//! The consume listener (0x1E0, [`UseTrigger`](libretrv_content::tables::UseTrigger)), the
//! player-event listener (0x2A2, [`PlayerEvent`]) and the random listener effect (0x2A6), every
//! emblem's "on flask use", the Quester's Vial's charge back and the Chaos and Vanguard Vials'
//! random emblem effect. FACT but where marked:
//! - A consume of its holder's item ([`Sim::consume`], Q's and a 0x234's alike) is heard by each
//!   0x1E0 its holder holds whose s2.f3 is set and whose s2.f4 is the item's item type, in the
//!   consume's call (`FUN_1407453e0`'s listener loop, `FUN_1406e7530`): before the drink's own
//!   effects go on.
//! - A listener does nothing while its own cooldown, keyed by its own path, runs, when CanApply
//!   refuses its effect on the holder, or when a draw in [0, 1] passes its chance
//!   (`FUN_1406e7480`); else its s1 goes on, and once that made a new effect its cooldown of
//!   s2.f0 s starts, one charge, no strings, its owner told (`FUN_1406e75a0`); a refresh of a held
//!   copy starts none (`FUN_1406c16c0` returns 0 for it). With s1.f11 what it applied
//!   ends with it, at the emblem's unequip (INFERRED from the 0x108's use of that field). The
//!   listener itself is never told ([`super::SERVER_ONLY`]); its effects are, as any.
//! - A 0x2A2 fires as a 0x1E0 does, by its chance and its own cooldown (`FUN_1407c91f0`,
//!   `FUN_1407c9420`), at a dungeon or lair its player holder clears and is paid for
//!   ([`Sim::hear_dungeon_done`], INFERRED the event), and at each piece its player's Magic Find
//!   raised ([`Sim::hear_magic_find`], [`crate::drops`]; INFERRED, the Conjurer's Crucible
//!   Vial's text "when your magic find triggers"), at once where the exe waits for its tick.
//! - A 0x2A6 draws by weight, as a 0x226 (`FUN_140832690`), and applies the picked entry's 0x1E0
//!   s1 effect once to its holder, as a hit's (`FUN_140797620`, `FUN_140797330`). With s2.f0
//!   (`unique`) an entry whose path the holder holds as an effect, a worn emblem's listener, weighs
//!   nothing (`FUN_1406bf0c0`). A missing entry, the install's `use_flask_beserk`, keeps its
//!   weight and gives nothing when drawn. An entry whose chain the engine does not run weighs
//!   nothing too (ours; none of the install's), so that a draw gives a
//!   working effect.

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{Applies, EffectDetail, PlayerEvent, RandomEffect, Readiness};

use super::{Application, Ask, Outcome, Refresh, Via, pick_entry};
use crate::events::EntityId;
use crate::instance::{Landed, Sim};

/// What a listener does when its event comes (module docs).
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
    /// `holder`'s consume of its item at `path` at `now`, heard by its listeners (module docs):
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
    /// s2.f1 (module docs): what they tell and the spawns they ask for.
    pub(crate) fn hear_dungeon_done(&mut self, holder: EntityId, now: Instant) -> Landed {
        self.hear_player_event(holder, now, |event| event.on_dungeon_done)
    }

    /// A piece `holder`, a player, was given that its Magic Find raised, at `now`, heard by its
    /// 0x2A2s of s2.f0 (module docs): what they tell and the spawns they ask for.
    pub(crate) fn hear_magic_find(&mut self, holder: EntityId, now: Instant) -> Landed {
        self.hear_player_event(holder, now, |event| event.on_magic_find)
    }

    /// An event of `holder`, a player, at `now`, heard by its 0x2A2s that `hears` (module docs).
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

    /// `listener` of `holder` heard at `now` (module docs): its s1 on the holder, `depth` deep, in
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
                // A refresh starts none (FACT `FUN_1406c16c0` returns 0 for it; module docs).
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
    /// `None` when nothing weighs, or for a drawn entry that is missing or no 0x1E0 (module docs).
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
