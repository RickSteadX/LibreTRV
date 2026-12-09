//! What a Delve Gateway (a private depth stepper, plan §D7) needs of the world: trvd's hub host
//! keeps its state and its timing (`world::host::delves::gateway`), the world only its object.
//!
//! - A gateway stands as a fixture of its owner's Cornerstone lot that is never saved
//!   ([`Registry::live_fixture`]): the lot's next load leaves it out (OBSERVED, gap-1-9 §3.2, the
//!   used gateway's cell set to air at the next lot load). Taken away by its owner before its rush
//!   it gives its item back, as any fixture; after, nothing.
//! - At its rush its cell gets the used bit (`objects::ANCHOR_USED`) ([`Registry::mark_used`]): data 0x28000000.
//! - Its members wear `abilities/delve/player_queued` while queued ([`Registry::put_system_effect`],
//!   [`Registry::end_system_effect`]); its placement puts tuning.yaml's place effects on the placer
//!   (`stopenergyregen`, [`Registry::placed_object_effects`]), as a placed block does.

use std::time::Instant;

use libretrv_store::{ObjectId, WorldId};

use crate::effects::{Outcome, Via};
use crate::events::{EntityId, Outgoing, SessionId};
use crate::geom::BlockPos;
use crate::objects::ANCHOR_USED;
use crate::registry::Registry;

impl Registry {
    /// Keeps the fixture `id` of `world` out of its cornerstone's saves and moves; with
    /// `keep_item` false its item goes too. Whether such a fixture stands there.
    pub fn live_fixture(&mut self, world: WorldId, id: ObjectId, keep_item: bool) -> bool {
        let Some(instance) = self.instance_mut(world) else {
            return false;
        };
        let Some(owner) = instance.object(id).and_then(|object| object.owner) else {
            return false;
        };
        (instance.cornerstone_mut(owner)).is_some_and(|stone| stone.set_live(id, keep_item))
    }

    /// Sets the used bit (`objects::ANCHOR_USED`) in the cell of the object on `cell` in `world`, shown to every player
    /// present that holds its column.
    pub fn mark_used(&mut self, world: WorldId, cell: BlockPos) -> Vec<Outgoing> {
        (self.instance_mut(world))
            .map(|instance| instance.mark_anchor(cell, ANCHOR_USED))
            .unwrap_or_default()
    }

    /// Puts the effect prefab `path` on `session`'s player at `now`, through the server's own
    /// effects ([`Via::System`]), cast by itself: its id when it is held, and what the players are
    /// told. Nothing for a player not here, or an effect the content does not hold.
    pub fn put_system_effect(
        &mut self,
        session: SessionId,
        path: &str,
        now: Instant,
    ) -> (Option<EntityId>, Vec<Outgoing>) {
        let Ok(instance) = self.located_mut(session) else {
            return (None, Vec::new());
        };
        let Some(holder) = instance.player_state(session).map(|player| player.entity) else {
            return (None, Vec::new());
        };
        let applied = (instance.sim).apply((holder, holder, None), path, Via::System, now);
        let id = match applied.outcome() {
            Some(&Outcome::Added(id) | &Outcome::Refreshed(id)) => Some(id),
            _ => None,
        };
        let mut events = applied.events;
        events.extend(instance.run_spawns(applied.spawns, now));
        (id, events)
    }

    /// Ends the effect `id` on `session`'s player, told.
    pub fn end_system_effect(&mut self, session: SessionId, id: EntityId) -> Vec<Outgoing> {
        (self.located_mut(session))
            .map(|instance| instance.sim.end_effects(vec![id], true))
            .unwrap_or_default()
    }

    /// What placing an object puts on `session`'s player at `now`: tuning.yaml's
    /// `player.place_effects`, as a placed block does (OBSERVED `stopenergyregen` in each gateway's
    /// placement frame).
    pub fn placed_object_effects(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        (self.located_mut(session))
            .map(|instance| instance.placed_block(session, now))
            .unwrap_or_default()
    }
}
