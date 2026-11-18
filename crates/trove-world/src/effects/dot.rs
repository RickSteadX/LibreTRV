//! The damage over time (0x138): its start hit, its ticks on their grid and its end hit, which
//! wait in the store as [`EffectHit`]s until the instance lands them (docs/abilities-plan.md step
//! 5; the landing is `crate::instance`'s hit application).

use std::borrow::Cow;
use std::time::{Duration, Instant};

use tracing::debug;
use trove_content::tables::{
    DAMAGE_OVER_TIME_COMPONENT, DamageInfo, DamageOverTime, DamageParameters, EffectDetail, Prefab,
};

use super::{Application, Ask, Effect, EffectStore, KindState, NO_CASTER, Refresh, Via};
use crate::ability_entities::root_of;
use crate::content::WorldContent;
use crate::events::{EntityId, GrownHit};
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

impl DotPart {
    /// Its place in [`KindState::grown`], its s1 field − 1.
    fn index(self) -> usize {
        match self {
            Self::Start => 0,
            Self::End => 1,
            Self::Tick => 2,
        }
    }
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
    /// Its hit as its effect's refreshes grew it ([`KindState::grown`]); `None` for one they did
    /// not.
    pub(crate) grown: Option<DamageInfo>,
}

impl EffectHit {
    /// The `DamageParameters` of this hit in `content`, grown by its refreshes; `None` for a
    /// prefab that is no damage over time there.
    pub(crate) fn params<'c>(
        &self,
        content: &'c WorldContent,
    ) -> Option<Cow<'c, DamageParameters>> {
        let damage = of(content.prefabs.get(&self.prefab)?)?;
        let params = match self.part {
            DotPart::Start => &damage.start,
            DotPart::Tick => &damage.tick,
            DotPart::End => &damage.end,
        };
        Some(match self.grown {
            Some(hit) => Cow::Owned(DamageParameters {
                hit,
                ..params.clone()
            }),
            None => Cow::Borrowed(params),
        })
    }
}

/// `effect`'s hit `part` as its refreshes grew it, when they did (`crate::effects`).
fn grown(effect: &Effect, part: DotPart) -> Option<DamageInfo> {
    let grown = effect.state.grown.as_deref()?;
    Some(grown[part.index()])
}

/// One refresh of `damage` on the hits `state` holds grown, under its own rules: the hits it
/// changed, each with only what changed (FACT `FUN_140669c90`: each written alone, and only when
/// it changes; exe reads row 7).
pub(crate) fn grow(damage: &DamageOverTime, state: &mut KindState) -> Vec<GrownHit> {
    if damage.growth == 0.0 {
        return Vec::new();
    }
    let starts = [&damage.start.hit, &damage.end.hit, &damage.tick.hit];
    let grown = state
        .grown
        .get_or_insert_with(|| Box::new(starts.map(|hit| *hit)));
    let mut changed = Vec::new();
    for ((field, hit), grown) in (1..).zip(starts).zip(grown.iter_mut()) {
        let after = damage.grow(hit, grown);
        let factor = (after.factor != grown.factor).then_some(after.factor);
        let flat = (after.flat != grown.flat).then_some(after.flat);
        *grown = after;
        if factor.is_some() || flat.is_some() {
            changed.push(GrownHit {
                hit: field,
                factor,
                flat,
            });
        }
    }
    changed
}

/// The damage over time of `prefab`, if it is one.
pub(super) fn of(prefab: &Prefab) -> Option<&DamageOverTime> {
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

impl Sim {
    /// The start of the damage over time `effect`, just added: its start hit waits to land.
    pub(super) fn start_damage(&mut self, effect: &Effect) {
        self.effects.hits.push(EffectHit {
            effect: effect.id,
            prefab: effect.prefab.clone(),
            part: DotPart::Start,
            holder: effect.holder,
            caster: effect.caster,
            grown: None,
        });
    }

    /// The end of the damage over time `effect`, already out of the store: its end hit waits to
    /// land at a told end of a live holder; a dead holder's (FACT `FUN_14066a210`: skipped when
    /// its +0x58 is set) and a silent end give none.
    pub(super) fn end_damage(&mut self, effect: &Effect, told: bool) {
        if !told || !self.live(effect.holder) {
            return;
        }
        self.effects.hits.push(EffectHit {
            effect: effect.id,
            prefab: effect.prefab.clone(),
            part: DotPart::End,
            holder: effect.holder,
            caster: effect.caster,
            grown: grown(effect, DotPart::End),
        });
    }

    /// [`Sim::apply`] without landing what it queued: a hit's f16 during a landing, which lands
    /// the hits its effects queue itself, after the hit (`crate::instance`'s hit application).
    pub(crate) fn apply_queued(
        &mut self,
        who: (EntityId, EntityId, Option<i64>),
        prefab: &str,
        via: Via,
        now: Instant,
    ) -> Application {
        self.apply_under(who, None, prefab, via, now)
    }

    /// [`Sim::apply_queued`], what it adds the child of the held effect `parent`.
    pub(crate) fn apply_under(
        &mut self,
        (holder, caster, source): (EntityId, EntityId, Option<i64>),
        parent: Option<EntityId>,
        prefab: &str,
        via: Via,
        now: Instant,
    ) -> Application {
        let mut application = Application::default();
        let ask = Ask {
            holder,
            caster,
            source,
            refresh: Refresh::Caster,
            parent,
        };
        self.apply_step(ask, prefab, via, now, 0, &mut application);
        application
    }

    /// Queues the ticks each damage over time among `ids` owes at `now`: one for each point of its
    /// grid that `now` reached before its end, a live holder's, its grid moved on; one whose
    /// caster is missing, but no one's on a player, ticks no more. A minion of a player's chain is
    /// a caster too, as its hits are its owner's (the Solarion's step SO9).
    pub(super) fn owe_ticks(&mut self, ids: &[EntityId], now: Instant) {
        let mut due = Vec::new();
        let mut moved = Vec::new();
        let mut stopped = Vec::new();
        for &id in ids {
            let Some(effect) = self.effects.get(id) else {
                continue;
            };
            let Some(mut next) = effect.state.next_tick else {
                continue;
            };
            if next > now || !self.live(effect.holder) {
                continue;
            }
            // Its caster is a player, a mob or a player's minion of the instance, or no one on a
            // player (a trap's). A mob's minion's stops, as it did.
            let players = self.ents.minion.contains_key(&effect.caster)
                && self.player_of(root_of(&self.ents, effect.caster)).is_some();
            let present = self.ents.session.contains_key(&effect.caster)
                || self.ents.brain.contains_key(&effect.caster)
                || players
                || (effect.caster == NO_CASTER && self.ents.session.contains_key(&effect.holder));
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
                    grown: grown(effect, DotPart::Tick),
                });
                next += step;
                ticks += 1;
            }
            moved.push((id, next));
        }
        for (id, next) in moved {
            if let Some(effect) = self.effects.get_mut(id) {
                effect.state.next_tick = Some(next);
            }
        }
        for id in stopped {
            if let Some(effect) = self.effects.get_mut(id) {
                debug!(holder = %effect.holder, effect = %id, prefab = %effect.prefab, "a damage over time's caster is missing: its ticks stop");
                effect.state.next_tick = None;
            }
        }
        self.effects.hits.extend(due);
    }

    /// The damage over time's part of the tick at `now`, after the effects' ends: the ticks each
    /// held 0x138 owes ([`Sim::owe_ticks`]), then every hit waiting lands, in order, the ends'
    /// among them after the ticks their effects owed.
    pub(crate) fn tick_damage(&mut self, now: Instant) -> Landed {
        if self.effects.is_empty() && self.effects.hits.is_empty() {
            return Landed::default();
        }
        let held: Vec<EntityId> = self.effects.iter().map(|effect| effect.id).collect();
        self.owe_ticks(&held, now);
        self.land_effect_hits(now)
    }
}
