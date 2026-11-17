//! The drain (0x25E; FACT `FUN_140674200`, census exe section 11; the Dracolyte's step DR10): held
//! on a minion, it ticks one period after its add and each period after, at the first tick at or
//! past each, and takes f2 + f7 × its most health of its holder unless the holder is tagged
//! [`NO_DRAIN`], which at under 1 dies of it ([`Sim::drain_minion`]). On any other holder it does
//! nothing: readiness lets one on a minion's own 0x140 alone ([`trove_content::tables::Drain`]).

use std::time::{Duration, Instant};

use trove_content::tables::{Drain, NO_DRAIN};

use crate::events::{EntityId, Outgoing};
use crate::instance::Sim;

/// The first tick of `drain` added at `start`; `None` for a period that is not finite and above 0.
pub(super) fn first_tick(drain: &Drain, start: Instant) -> Option<Instant> {
    period(drain).and_then(|step| start.checked_add(step))
}

fn period(drain: &Drain) -> Option<Duration> {
    Duration::try_from_secs_f32(drain.period)
        .ok()
        .filter(|step| !step.is_zero())
}

impl Sim {
    /// The tick at `now` of the held drain `id` (module docs): what its holder's loss tells, its
    /// next a period on.
    pub(super) fn drain(&mut self, id: EntityId, drain: &Drain, now: Instant) -> Vec<Outgoing> {
        let Some(effect) = self.effects.get_mut(id) else {
            return Vec::new();
        };
        effect.state.next_fire = period(drain).and_then(|step| now.checked_add(step));
        let holder = effect.holder;
        let most = self.ents.vitals.get(&holder).map(|vitals| vitals.max);
        let Some(most) = most.filter(|_| self.ents.minion.contains_key(&holder)) else {
            return Vec::new();
        };
        if self.holds_tag(holder, NO_DRAIN) {
            return Vec::new();
        }
        self.drain_minion(holder, drain.taken(most), now)
    }
}
