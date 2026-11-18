//! The drain (0x25E; FACT `FUN_1406745d0`, `FUN_140674020`, `FUN_140674200`, census exe section
//! 11; the Dracolyte's step DR10, the Tomb Raiser's TR4): held, it takes at its add and at the
//! first tick at or past each period on from it. Each take first ends it, taking nothing, with f5
//! when its holder's whole energy is under 1 (a holder not a player's has none, INFERRED); else,
//! unless its holder is tagged [`NO_DRAIN`], a minion or a body (the bard's step BD4) loses f2 +
//! f7 × its most health, at under 1 dying of it ([`Sim::drain_minion`]), and a player f3 + f8 ×
//! its whole most energy, set into debt and told to it ([`crate::energy`]). Readiness keeps a
//! health drain off any other holder ([`trove_content::tables::Drain::takes_health`]).

use std::time::{Duration, Instant};

use trove_content::tables::{Drain, NO_DRAIN};

use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::Sim;

fn period(drain: &Drain) -> Option<Duration> {
    Duration::try_from_secs_f32(drain.period)
        .ok()
        .filter(|step| !step.is_zero())
}

impl Sim {
    /// The take at `now` of the held drain `id` (module docs): what its holder's loss tells, its
    /// next a period after it was due, none for a period that is not finite and above 0.
    pub(super) fn drain(&mut self, id: EntityId, drain: &Drain, now: Instant) -> Vec<Outgoing> {
        let Some(effect) = self.effects.get_mut(id) else {
            return Vec::new();
        };
        let due = effect.state.next_fire.unwrap_or(now);
        effect.state.next_fire = period(drain).and_then(|step| due.checked_add(step));
        let holder = effect.holder;
        let session = self.ents.session.get(&holder).copied();
        let whole = (session.and_then(|session| self.players.get_mut(&session)))
            .map(|player| player.energy(now).integer());
        let ends = drain.energy.2 && whole.is_none_or(|whole| whole < 1);
        let mut events = Vec::new();
        if ends {
            self.end_effect(id, true, &mut events);
        }
        if ends || self.holds_tag(holder, NO_DRAIN) {
            return events;
        }
        // A holder with vitals that is no player and no mob: a minion or a body.
        let most = self.ents.vitals.get(&holder).map(|vitals| vitals.max);
        let body = session.is_none() && !self.ents.brain.contains_key(&holder);
        if let Some(most) = most.filter(|_| body) {
            events.extend(self.drain_minion(holder, drain.taken(most), now));
        }
        if let (Some(session), Some(whole)) = (session, whole)
            && let Some(player) = self
                .players
                .get_mut(&session)
                .filter(|_| drain.takes_energy())
        {
            let stats = player.energy_stats();
            let most = stats.max_integer();
            let left = whole - drain.taken_energy(most);
            if let Some(energy) = player.energy(now).set(left, stats) {
                let set = WorldEvent::EnergySet {
                    player: holder,
                    energy,
                };
                events.push(Outgoing::new(session, set));
                self.hear_energy(holder, energy, most);
            }
        }
        events
    }
}
