//! The scale by health (0x2BC; FACT `FUN_14072cfe0`, `FUN_14072cf00`, `FUN_1407372e0`, on the
//! authority only). Its holder's health share,
//! mapped from s2.f1 onto s2.f0 (clamped, ours), is the factor of its drawn size, from s1.f3 at its
//! add. The factor changes only when it moved more than [`RESCALE_STEP`] or [`RESCALE_SHARE`] of
//! s2.f0's span, whichever is more (FACT). The exe checks it at its tick (FACT, slot 10); trvd
//! checks it at the first tick after its add, so its growth goes out a frame after its add frame
//! (OBSERVED gap-2-10 §2.3, the delve berserkers: 90 of 90 growth frames the frame after their
//! add's), and after that at each heal of its holder (ours: a minion's health changes by heals
//! alone, and the berserkers' factors are the same at every share). Each change goes to those who
//! see it in one update: its prefab's 0x2E f4, 0x2A f0 and 0x0A capsule at the product of the
//! factors its holder's scales hold, the capsule rebuilt as radius r·F and height (h +
//! [`REBUILT_HEIGHT`])·F (OBSERVED gap-2-10 §2.3; golden C's plants, radius 1 and height 1, gave
//! {s, 2s}, which agrees). A box or compound body keeps its shape untold: how one grows is
//! UNKNOWN (no box-shaped holder fired). The body trvd sweeps stays the prefab's, as a mob's.
//!
//! Its add rewrites its holder's size at the start factor (FACT `FUN_140737420` → `FUN_140736f10`),
//! told after that apply's adds and mods ([`WorldEvent::Reshaped`]; OBSERVED one update 0x102,
//! 0x0E, 0x0A): of a holder whose size no other scale holds, its capsule's rebuild, the height h
//! → h + 1 alone at a start factor of 1 (OBSERVED 0x0A {f4 {f2}} on 82 of 82 first stacks); of a
//! holder another scale already resized, its box restated (OBSERVED 0x2A alone on 28 of 28 later
//! stacks of run 4, floats the official's restatement moved by float noise, INFERRED). A holder
//! born with one is told its prefab's shape in its spawn ([`crate::ability_entities`]'s birth
//! effects; ours).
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

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{
    EffectDetail, GrowthScale, Prefab, RESIZE_COMPONENT, SCALE_COMPONENT,
};

use super::Effect;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::Sim;

/// The least change of a factor that rescales (FACT `FUN_14072cfe0`).
pub(crate) const RESCALE_STEP: f32 = 0.01;

/// The least change of a factor that rescales, as a share of its span (FACT `FUN_14072cfe0`).
pub(crate) const RESCALE_SHARE: f32 = 0.01;

/// What a rebuilt capsule's height gains over its prefab's before the factor (OBSERVED gap-2-10
/// §2.3: wraith_boneblade 2.5 → 3.5 at its add and 5.25 at ×1.5, bee_taseroid 2.2 → 3.2, 3.52,
/// 3.872, robowraith 2.0 → 3.0, 3.3, 3.63). Whether it is 1.0 or twice the shape's f7, 0.5 in
/// every prefab, is UNKNOWN.
pub(crate) const REBUILT_HEIGHT: f32 = 1.0;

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

/// An entity's drawn size: 0x2E f4, 0x0A f4's f1 and f2 when its prefab's body is a capsule, 0x2A
/// f0 when its prefab has one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drawn {
    scale: f32,
    capsule: Option<[f32; 2]>,
    bounds: Option<[f32; 3]>,
}

impl Drawn {
    /// `prefab`'s at `factor`, its capsule rebuilt (module docs), or its prefab's own when not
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
    /// What the 0x2BC that `holder` holds change of it now (module docs), those whose first check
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

    /// The first check at `now` of the 0x2BCs added before it (module docs).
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

    /// The start of `effect`, a 0x2BC just added to another holder than a player (module docs):
    /// its first check queued for the next tick, and the size its start factor rewrote, told
    /// after the apply under way, or at once outside one.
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

    /// The prefab whose size `entity` is drawn at: its own, an ally's its NPC prefab.
    fn size_prefab(&self, entity: EntityId) -> Option<&Prefab> {
        let npc = self
            .ents
            .ally
            .get(&entity)
            .map(|follow| follow.npc.as_str());
        (self.prefab_of(entity)).or_else(|| self.content.prefabs.get(npc?))
    }

    /// `entity`'s drawn size at the factor `factor` (module docs), an ally's of its NPC prefab;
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
