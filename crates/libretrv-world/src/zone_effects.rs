//! A zone's player effects: what every living player in an official zone wears, its template's
//! f28 `playereffects` (data/adventure_worlds.yaml `player_effects`; OBSERVED aw, the two Uplands
//! templates' `effects/giantlands/periodic_glide_reduction`).
//!
//! A player wears its zone's effects from its join and its respawn, and at each move into another
//! zone the effects of the one it left end and those of the one it entered go on, cast by itself
//! as an applier's, in the same frame, even between two zones holding the same effect (OBSERVED
//! aw, conn 32: the periodic ended and put on again in one frame twice, 00:58:38 and 00:58:43, and
//! ended at 00:58:26 and put on again 4.7 s later, INFERRED out of the Uplands and back). A dead
//! player wears none; its respawn puts them on again.
//!
//! The Uplands' periodic applies `glide_reduction_chooser` every 1.5 s, which applies
//! `glide_reduction_low`, `_med` or `_high` by the zone's level (0 to 10, 11 to 13, 14 and up) to a
//! player without the tag `gl_glide_reduction_immunity`: Glide (stat 26) set to 15, 10 or 5 for 5 s,
//! refreshed at each tick (FACT, the install; OBSERVED aw: the chooser every 1.50 to 1.54 s, low in
//! a level-10 world and the middle one in a level-13 world). The effect engine runs that chain
//! whole. A mount's or wings' riding abilities (0xA0 f3) hold the tag and end the reduction while
//! ridden (FACT, the install: 8 mounts, 4 wings and a boat; OBSERVED aw: low ended in the frame of
//! the ride and back at the next tick after the dismount), and the Freedom of Flight scrolls for
//! their time ([`crate::boosts`]).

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
    /// The zone effects of `session`'s player where it stands at `now` (module docs): nothing when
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
