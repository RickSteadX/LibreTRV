//! The damage over time (0x138): its start hit, its ticks on their grid and its end hit, which
//! wait in the store as [`EffectHit`]s until the instance lands them (docs/abilities-plan.md step
//! 5; the landing is `crate::instance`'s hit application).

use std::time::{Duration, Instant};

use tracing::debug;
use trove_content::tables::{
    DAMAGE_OVER_TIME_COMPONENT, DamageOverTime, DamageParameters, EffectDetail, Prefab,
};

use super::{Application, Ask, Effect, EffectStore, Parts, Via, live};
use crate::content::WorldContent;
use crate::events::EntityId;
use crate::instance::{Landed, Sim};

/// The damage over time's wire id (FACT, the schema; trove-content's).
pub(crate) const DAMAGE_OVER_TIME: u64 = DAMAGE_OVER_TIME_COMPONENT;

/// The bit the effect path ors into a hit's flags, `DamageParameters` f18 (FACT
/// `FUN_1406699a0`; OBSERVED the 4th parameter 1 in 61 of 61 effect hits, the note's section 3.8).
pub(crate) const EFFECT_HIT_FLAG: i64 = 1;

/// The most effect hits one landing lands, and the most ticks one effect gives at one tick (ours,
/// against content that loops and against a tick after a long stall).
pub(crate) const MAX_EFFECT_HITS: usize = 256;

/// Which of a damage over time's three hits (FACT, the note's section 4.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DotPart {
    /// s1.f1, at its start (`FUN_14066a110`).
    Start,
    /// s1.f3, at each point of its grid (`FUN_140669e20`).
    Tick,
    /// s1.f2, at its end (`FUN_14066a210`).
    End,
}

/// One hit of a damage over time waiting to land: whose, which, on whom, by whom.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EffectHit {
    /// The effect, which may have ended by the landing (an end hit's has).
    pub(crate) effect: EntityId,
    /// Its prefab ([`trove_content::tables::prefab_key`]).
    pub(crate) prefab: String,
    /// Which hit.
    pub(crate) part: DotPart,
    /// The holder, the hit's target.
    pub(crate) holder: EntityId,
    /// The caster, the hit's attacker.
    pub(crate) caster: EntityId,
}

impl EffectHit {
    /// The `DamageParameters` of this hit in `content`; `None` for a prefab that is no damage over
    /// time there.
    pub(crate) fn params<'c>(&self, content: &'c WorldContent) -> Option<&'c DamageParameters> {
        let damage = of(content.prefabs.get(&self.prefab)?)?;
        Some(match self.part {
            DotPart::Start => &damage.start,
            DotPart::Tick => &damage.tick,
            DotPart::End => &damage.end,
        })
    }
}

/// The damage over time of `prefab`, if it is one.
fn of(prefab: &Prefab) -> Option<&DamageOverTime> {
    match &prefab.effect.as_ref()?.detail {
        EffectDetail::Damage(damage) => Some(damage),
        _ => None,
    }
}

/// The grid's step, s1.f5 in seconds; `None` for one that is not finite and above 0, which ticks
/// never (ours).
fn interval(damage: &DamageOverTime) -> Option<Duration> {
    (damage.interval.is_finite() && damage.interval > 0.0)
        .then(|| Duration::try_from_secs_f64(damage.interval).ok())
        .flatten()
}

/// The first tick of `damage` started at `start`: the start + s1.f5 (FACT `FUN_14066a110`;
/// OBSERVED s1.f7 the start + 0.5 in freezeblast's adds, the note's section 4.3).
pub(crate) fn first_tick(damage: &DamageOverTime, start: Instant) -> Option<Instant> {
    interval(damage).and_then(|step| start.checked_add(step))
}

impl EffectStore {
    /// The effect hits waiting to land, taken out of the store.
    pub(crate) fn take_hits(&mut self) -> Vec<EffectHit> {
        std::mem::take(&mut self.hits)
    }
}

impl Parts<'_> {
    /// The start of the damage over time `effect`, just added: its start hit waits to land.
    pub(super) fn start_damage(&mut self, effect: &Effect) {
        self.store.hits.push(EffectHit {
            effect: effect.id,
            prefab: effect.prefab.clone(),
            part: DotPart::Start,
            holder: effect.holder,
            caster: effect.caster,
        });
    }

    /// The end of the damage over time `effect`, already out of the store: its end hit waits to
    /// land at a told end of a live holder; a dead holder's (FACT `FUN_14066a210`: skipped when
    /// its +0x58 is set) and a silent end give none.
    pub(super) fn end_damage(&mut self, effect: &Effect, told: bool) {
        if !told || live(self.ents, self.players, self.mobs, effect.holder).is_none() {
            return;
        }
        self.store.hits.push(EffectHit {
            effect: effect.id,
            prefab: effect.prefab.clone(),
            part: DotPart::End,
            holder: effect.holder,
            caster: effect.caster,
        });
    }
}

impl Sim {
    /// [`Sim::apply`] without landing what it queued: a hit's f16 during a landing, which lands
    /// the hits its effects queue itself, after the hit (`crate::instance`'s hit application).
    pub(crate) fn apply_queued(
        &mut self,
        (holder, caster, source): (EntityId, EntityId, Option<i64>),
        prefab: &str,
        via: Via,
        now: Instant,
    ) -> Application {
        let mut application = Application::default();
        let ask = Ask {
            holder,
            caster,
            source,
            item_cast: false,
        };
        self.effect_parts()
            .apply(ask, prefab, via, now, 0, &mut application);
        application
    }
}

impl Parts<'_> {
    /// Queues the ticks each damage over time among `ids` owes at `now`: one for each point of its
    /// grid that `now` reached before its end, a live holder's, its grid moved on; one whose
    /// caster is missing ticks no more.
    pub(super) fn owe_ticks(&mut self, ids: &[EntityId], now: Instant) {
        let mut due = Vec::new();
        let mut moved = Vec::new();
        let mut stopped = Vec::new();
        for &id in ids {
            let Some(effect) = self.store.get(id) else {
                continue;
            };
            let Some(mut next) = effect.state.next_tick else {
                continue;
            };
            if next > now || live(self.ents, self.players, self.mobs, effect.holder).is_none() {
                continue;
            }
            let present = self
                .players
                .values()
                .any(|player| player.entity == effect.caster)
                || self.mobs.iter().any(|mob| mob.view.entity == effect.caster);
            let step = self
                .content
                .prefabs
                .get(&effect.prefab)
                .and_then(of)
                .and_then(interval);
            let (true, Some(step)) = (present, step) else {
                stopped.push(id);
                continue;
            };
            let mut ticks = 0;
            while next <= now && effect.end.is_none_or(|end| next < end) && ticks < MAX_EFFECT_HITS
            {
                due.push(EffectHit {
                    effect: id,
                    prefab: effect.prefab.clone(),
                    part: DotPart::Tick,
                    holder: effect.holder,
                    caster: effect.caster,
                });
                next += step;
                ticks += 1;
            }
            moved.push((id, next));
        }
        for (id, next) in moved {
            if let Some(effect) = self.store.effects.get_mut(&id) {
                effect.state.next_tick = Some(next);
            }
        }
        for id in stopped {
            if let Some(effect) = self.store.effects.get_mut(&id) {
                debug!(holder = %effect.holder, effect = %id, prefab = %effect.prefab, "a damage over time's caster is missing: its ticks stop");
                effect.state.next_tick = None;
            }
        }
        self.store.hits.extend(due);
    }
}

impl Sim {
    /// The damage over time's part of the tick at `now`, after the effects' ends: the ticks each
    /// held 0x138 owes ([`Parts::owe_ticks`]), then every hit waiting lands, in order, the ends'
    /// among them after the ticks their effects owed.
    pub(crate) fn tick_damage(&mut self, now: Instant) -> Landed {
        let mut parts = self.effect_parts();
        if parts.store.is_empty() && parts.store.hits.is_empty() {
            return Landed::default();
        }
        let held: Vec<EntityId> = parts.store.iter().map(|effect| effect.id).collect();
        parts.owe_ticks(&held, now);
        self.land_effect_hits(now)
    }
}
