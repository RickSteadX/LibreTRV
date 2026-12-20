//! A zone's player effects: what every living player in an official zone wears, its template's
//! f28 `playereffects` (data/adventure_worlds.yaml `player_effects`). The two Uplands templates'
//! is `effects/giantlands/periodic_glide_reduction`.

use std::time::Instant;

use crate::effects::{Outcome, Via};
use crate::events::{EntityId, Outgoing, SessionId};
use crate::instance::Instance;

/// The zone whose effects a player wears and the effects that put on.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Worn {
    /// The recipe's index of the zone, `None` off the adventure ground or before any.
    zone: Option<usize>,
    /// The effects its effects put on, which end when it leaves.
    effects: Vec<EntityId>,
}

impl Instance {
    /// The zone effects of `session`'s player where it stands at `now`: nothing when
    /// it is in the zone it wears those of, else the old zone's ended and the new one's put on, to
    /// every player present.
    pub(crate) fn follow_zone(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let Some(player) = self.sim.players.get(&session) else {
            return Vec::new();
        };
        let (entity, at, alive) = (player.entity, player.position, player.death.is_none());
        let zone = self.sim.zone_index_at(at.to_array()).filter(|_| alive);
        if zone == player.zone_worn.zone && (zone.is_some() || player.zone_worn.effects.is_empty())
        {
            return Vec::new();
        }
        let Some(player) = self.sim.players.get_mut(&session) else {
            return Vec::new();
        };
        let was = std::mem::take(&mut player.zone_worn);
        let mut events = self.sim.end_effects(was.effects, true);
        let paths: Vec<String> = zone
            .and_then(|zone| self.sim.zone_recipe(zone)?.official)
            .map(|official| official.player_effects.iter())
            .into_iter()
            .flatten()
            .flat_map(|effects| effects.effects.iter().cloned())
            .collect();
        let mut worn = Worn {
            zone,
            effects: Vec::new(),
        };
        for path in paths {
            let applied = (self.sim).apply((entity, entity, None), &path, Via::Applier, now);
            if let Some(&Outcome::Added(id)) = applied.outcome() {
                worn.effects.push(id);
            }
            events.extend(applied.events);
            events.extend(self.run_spawns(applied.spawns, now));
        }
        if let Some(player) = self.sim.players.get_mut(&session) {
            player.zone_worn = worn;
        }
        events
    }

    /// Forgets the zone effects `session`'s player wore, which its death ended, and puts on those
    /// of where it stands at `now`: at its respawn.
    pub(crate) fn rewear_zone(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        if let Some(player) = self.sim.players.get_mut(&session) {
            player.zone_worn = Worn::default();
        }
        self.follow_zone(session, now)
    }
}

impl crate::registry::Registry {
    /// Puts on `session`'s player at `now` the player effects of the zone it stands in (module
    /// docs): at its join.
    pub fn put_on_zone(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        (self.located_mut(session))
            .map(|instance| instance.follow_zone(session, now))
            .unwrap_or_default()
    }
}
