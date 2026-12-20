//! The scale by health (0x2BC; `FUN_14072cfe0`, `FUN_14072cf00`, `FUN_1407372e0`, on the
//! authority only).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{
    EffectDetail, GrowthScale, Prefab, RESIZE_COMPONENT, SCALE_COMPONENT,
};

use super::Effect;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::Sim;

/// The least change of a factor that rescales (`FUN_14072cfe0`).
pub(crate) const RESCALE_STEP: f32 = 0.01;

/// The least change of a factor that rescales, as a share of its span (`FUN_14072cfe0`).
pub(crate) const RESCALE_SHARE: f32 = 0.01;

/// What a rebuilt capsule's height gains over its prefab's before the factor. Official
/// values: wraith_boneblade 2.5 -> 3.5 at its add and 5.25 at * 1.5, bee_taseroid 2.2 ->
/// 3.2, 3.52, 3.872, robowraith 2.0 -> 3.0, 3.3, 3.63.
pub(crate) const REBUILT_HEIGHT: f32 = 1.0;

/// The factor `scale` gives a holder at health share `share`.
fn factor(scale: &GrowthScale, share: f32) -> f32 {
    let [low, high] = scale.share;
    let along = if high == low {
        1.0
    } else {
        ((share - low) / (high - low)).clamp(0.0, 1.0)
    };
    scale.scale[0] + along * (scale.scale[1] - scale.scale[0])
}

/// An entity's drawn size: 0x2E f4, 0x0A f4's f1 and f2 when its prefab's body is a capsule, 0x2A
/// f0 when its prefab has one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drawn {
    scale: f32,
    capsule: Option<[f32; 2]>,
    bounds: Option<[f32; 3]>,
}

impl Drawn {
    /// `prefab`'s at `factor`, its capsule rebuilt, or its prefab's own when not
    /// `rebuilt`.
    fn of(prefab: &Prefab, factor: f32, rebuilt: bool) -> Self {
        let capsule = prefab.rigid_body.as_ref().and_then(|body| body.capsule);
        let grown = if rebuilt { REBUILT_HEIGHT } else { 0.0 };
        Self {
            scale: prefab.scale.unwrap_or(1.0) * factor,
            capsule: capsule.map(|shape| [shape.radius * factor, (shape.height + grown) * factor]),
            bounds: prefab.bounds.map(|bounds| bounds.map(|side| side * factor)),
        }
    }
}

impl Sim {
    /// What the 0x2BC that `holder` holds change of it now, those whose first check
    /// waits for the next tick aside: one update at the product of its scales, when one changed.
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
        let ids: Vec<EntityId> = (self.effects.on(holder))
            .filter(|effect| !self.effects.growing.contains(&effect.id))
            .map(|effect| effect.id)
            .collect();
        let mut moved = false;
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
            moved = true;
        }
        let scaled = moved.then(|| self.scaled(holder, self.size_factor(holder)));
        match scaled.flatten() {
            Some(scaled) => self.to_viewers(holder, &scaled),
            None => Vec::new(),
        }
    }

    /// The first check at `now` of the 0x2BCs added before it.
    pub(super) fn grow_started(&mut self, now: Instant) -> Vec<Outgoing> {
        if self.effects.growing.is_empty() {
            return Vec::new();
        }
        let mut holders = BTreeSet::new();
        let growing = std::mem::take(&mut self.effects.growing);
        for id in growing {
            match self.effects.get(id) {
                Some(effect) if effect.start < now => {
                    holders.insert(effect.holder);
                }
                Some(_) => self.effects.growing.push(id),
                None => {}
            }
        }
        holders
            .into_iter()
            .flat_map(|holder| self.rescale(holder))
            .collect()
    }

    /// The start of `effect`, a 0x2BC just added to another holder than a player. Its first
    /// check is queued for the next tick. The size its start factor rewrote is told after
    /// the apply under way, or at once outside one.
    pub(super) fn scale_started(&mut self, effect: &Effect, events: &mut Vec<Outgoing>) {
        let holder = effect.holder;
        if effect.component != SCALE_COMPONENT || self.ents.session.contains_key(&holder) {
            return;
        }
        let Some(start) = effect.state.scale else {
            return;
        };
        self.effects.growing.push(effect.id);
        let others = (self.effects.on(holder)).filter(|held| held.id != effect.id);
        let others: Vec<f32> = others.filter_map(|held| held.state.scale).collect();
        let before: f32 = others.iter().product();
        let Some(prefab) = self.size_prefab(holder) else {
            return;
        };
        let (was, now) = (
            Drawn::of(prefab, before, !others.is_empty()),
            Drawn::of(prefab, before * start, true),
        );
        let changed = |was: Option<f32>, now: Option<f32>| now.filter(|now| Some(*now) != was);
        let part = |drawn: Drawn, k: usize| drawn.capsule.map(|capsule| capsule[k]);
        let scale = changed(Some(was.scale), Some(now.scale));
        let (radius, height) = (
            changed(part(was, 0), part(now, 0)),
            changed(part(was, 1), part(now, 1)),
        );
        let restated = !others.is_empty();
        let bounds = (now.bounds).filter(|bounds| restated || Some(*bounds) != was.bounds);
        if scale.is_none() && radius.is_none() && height.is_none() && bounds.is_none() {
            return;
        }
        let reshaped = WorldEvent::Reshaped {
            entity: holder,
            scale,
            radius,
            height,
            bounds,
        };
        let told = self.to_viewers(holder, &reshaped);
        if self.effects.applying > 0 {
            self.effects.reshaped.extend(told);
        } else {
            events.extend(told);
        }
    }

    /// Tells those who see `effect`'s holder its size, when `effect` is a 0x156 that just began or
    /// ended.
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

    /// The prefab whose size `entity` is drawn at: its own, an ally's its NPC prefab.
    fn size_prefab(&self, entity: EntityId) -> Option<&Prefab> {
        let npc = self
            .ents
            .ally
            .get(&entity)
            .map(|follow| follow.npc.as_str());
        (self.prefab_of(entity)).or_else(|| self.content.prefabs.get(npc?))
    }

    /// `entity`'s drawn size at the factor `factor`, an ally's of its NPC prefab;
    /// `None` for one born of no prefab.
    pub(crate) fn scaled(&self, entity: EntityId, factor: f32) -> Option<WorldEvent> {
        let drawn = Drawn::of(self.size_prefab(entity)?, factor, true);
        Some(WorldEvent::Scaled {
            entity,
            scale: drawn.scale,
            capsule: drawn.capsule,
            bounds: drawn.bounds,
        })
    }
}
