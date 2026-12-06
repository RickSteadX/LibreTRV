//! The scale by health (0x2BC; FACT `FUN_14072cfe0`, `FUN_14072cf00`, `FUN_1407372e0`, on the
//! authority only). Its holder's health share,
//! mapped from s2.f1 onto s2.f0 (clamped, ours), is the factor of its drawn size, from s1.f3 at its
//! add. The factor changes only when it moved more than [`RESCALE_STEP`] or [`RESCALE_SHARE`] of
//! s2.f0's span, whichever is more (FACT), and trvd checks it at each heal of its holder (ours:
//! a minion's health changes by heals alone). Each change goes to those who see it: its
//! prefab's 0x2E f4, 0x2A f0 and 0x0A capsule times the factor, the capsule's height twice that
//! (OBSERVED, golden C: {s, 2s} on the plants' capsule of radius 1 and height 1; which part doubles
//! is UNKNOWN). The body trvd sweeps stays the prefab's, as a mob's.
//!
//! The scale 0x156, the class 0x2BC derives from: its s1.f3 times its holder's 0x2E f4, 0x2A f0 and
//! shape from its start to its end (FACT `FUN_140736f10`, `FUN_140737100`). No capture has one, so
//! a player's size and box go to those who see it as a growth's do. One with s1 f6 (the Ego
//! Potion's `effects/effect_head_big`, 3 for 60 s) leaves the body be and scales the float at
//! +0x178 of its holder's attachments 0x178 instead, then redoes its head 0xDC (FACT, the same
//! functions); trvd takes that float for 0x178 f2, the head's scale its skin gives (INFERRED, the
//! costume's reading), and tells a player's to those who see it, a non-player's not (ours). Its capsule, which the client
//! takes from its class (FACT `FUN_1406485e0`), stays (ours). The engine runs one on any holder
//! (ours): on another than a player, a minion from its 0x20E's upgrade among them, its drawn size
//! goes to those told of it as a 0x2BC's does, its add untold as every 0x156's; a minion's swings
//! reach by its scale ([`Sim::scale_of`]) and its body stays its prefab's (ours).

use std::sync::Arc;

use libretrv_content::tables::{EffectDetail, GrowthScale, RESIZE_COMPONENT};

use super::Effect;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::Sim;

/// The least change of a factor that rescales (FACT `FUN_14072cfe0`).
pub(crate) const RESCALE_STEP: f32 = 0.01;

/// The least change of a factor that rescales, as a share of its span (FACT `FUN_14072cfe0`).
pub(crate) const RESCALE_SHARE: f32 = 0.01;

/// The factor `scale` gives a holder at health share `share` (module docs).
fn factor(scale: &GrowthScale, share: f32) -> f32 {
    let [low, high] = scale.share;
    let along = if high == low {
        1.0
    } else {
        ((share - low) / (high - low)).clamp(0.0, 1.0)
    };
    scale.scale[0] + along * (scale.scale[1] - scale.scale[0])
}

impl Sim {
    /// What the 0x2BC that `holder` holds change of it now (module docs), each change told.
    pub(crate) fn rescale(&mut self, holder: EntityId) -> Vec<Outgoing> {
        let Some(share) = self
            .ents
            .vitals
            .get(&holder)
            .map(|vitals| (vitals.now() / vitals.max) as f32)
        else {
            return Vec::new();
        };
        let content = Arc::clone(&self.content);
        let ids: Vec<EntityId> = self.effects.on(holder).map(|effect| effect.id).collect();
        let mut events = Vec::new();
        for id in ids {
            let Some(effect) = self.effects.get_mut(id) else {
                continue;
            };
            let Some(EffectDetail::Scale(scale)) = content
                .prefabs
                .get(&effect.prefab)
                .and_then(|prefab| Some(&prefab.effect.as_ref()?.detail))
            else {
                continue;
            };
            let Some(now) = effect.state.scale else {
                continue;
            };
            let to = factor(scale, share);
            let span = (scale.scale[1] - scale.scale[0]).abs();
            if (to - now).abs() <= RESCALE_STEP.max(RESCALE_SHARE * span) {
                continue;
            }
            effect.state.scale = Some(to);
            if let Some(scaled) = self.scaled(holder, to) {
                events.extend(self.to_viewers(holder, &scaled));
            }
        }
        events
    }

    /// Tells those who see `effect`'s holder its size, when `effect` is a 0x156 that just began or
    /// ended (module docs).
    pub(super) fn tell_resized(&self, effect: &Effect, events: &mut Vec<Outgoing>) {
        if effect.component != RESIZE_COMPONENT {
            return;
        }
        let holder = effect.holder;
        if effect.state.head_scale.is_some() {
            if self.ents.session.contains_key(&holder) {
                let factor = self.effects.on(holder);
                let factor = factor.filter_map(|held| held.state.head_scale).product();
                let told = WorldEvent::PlayerHeadResized {
                    player: holder,
                    factor,
                };
                events.extend(self.to_viewers(holder, &told));
            }
            return;
        }
        let factor = self.size_factor(holder);
        let told = if self.ents.session.contains_key(&holder) {
            WorldEvent::PlayerResized {
                player: holder,
                factor,
            }
        } else {
            let Some(scaled) = self.scaled(holder, factor) else {
                return;
            };
            scaled
        };
        events.extend(self.to_viewers(holder, &told));
    }

    /// What the scales `holder` holds make of its size.
    pub(crate) fn size_factor(&self, holder: EntityId) -> f32 {
        let factors = self.effects.on(holder).filter_map(|held| held.state.scale);
        factors.product()
    }

    /// `entity`'s drawn size at the factor `factor` (module docs), an ally's of its NPC prefab;
    /// `None` for one born of no prefab.
    pub(crate) fn scaled(&self, entity: EntityId, factor: f32) -> Option<WorldEvent> {
        let npc = self
            .ents
            .ally
            .get(&entity)
            .map(|follow| follow.npc.as_str());
        let prefab = (self.prefab_of(entity)).or_else(|| self.content.prefabs.get(npc?))?;
        let capsule = prefab.rigid_body.as_ref().and_then(|body| body.capsule);
        Some(WorldEvent::Scaled {
            entity,
            scale: prefab.scale.unwrap_or(1.0) * factor,
            capsule: capsule.map(|shape| [shape.radius * factor, shape.height * 2.0 * factor]),
            bounds: prefab.bounds.map(|bounds| bounds.map(|side| side * factor)),
        })
    }
}
