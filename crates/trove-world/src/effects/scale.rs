//! The scale by health (0x2BC; FACT `FUN_14072cfe0`, `FUN_14072cf00`, `FUN_1407372e0`, on the
//! authority only; target/agents/notes/chloro/map-exe.md section 4). Its holder's health share,
//! mapped from s2.f1 onto s2.f0 (clamped, ours), is the factor of its drawn size, from s1.f3 at its
//! add. The factor changes only when it moved more than [`RESCALE_STEP`] or [`RESCALE_SHARE`] of
//! s2.f0's span, whichever is more (FACT), and troved checks it at each heal of its holder (ours:
//! a minion's health changes by heals alone). Each change goes to those who see it: its
//! prefab's 0x2E f4, 0x2A f0 and 0x0A capsule times the factor, the capsule's height twice that
//! (OBSERVED, golden C: {s, 2s} on the plants' capsule of radius 1 and height 1; which part doubles
//! is UNKNOWN). The body troved sweeps stays the prefab's, as a mob's.

use std::sync::Arc;

use trove_content::tables::{EffectDetail, GrowthScale};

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

    /// `entity`'s drawn size at the factor `factor` (module docs); `None` for one born of no
    /// prefab.
    fn scaled(&self, entity: EntityId, factor: f32) -> Option<WorldEvent> {
        let spawned = self.ents.spawned.get(&entity)?;
        let prefab = self.content.prefabs.get(&spawned.prefab)?;
        let capsule = prefab.rigid_body.and_then(|body| body.capsule);
        Some(WorldEvent::Scaled {
            entity,
            scale: prefab.scale.unwrap_or(1.0) * factor,
            capsule: capsule.map(|shape| [shape.radius * factor, shape.height * 2.0 * factor]),
            bounds: prefab.bounds.map(|bounds| bounds.map(|side| side * factor)),
        })
    }
}
