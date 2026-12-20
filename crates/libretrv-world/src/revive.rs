//! The ally revive (`ability_reviver`, the 0x182 in bar slot 21; `FUN_140736a20`, `FUN_140736c70`,
//! `FUN_140736710`). A player holds Loot on a dead player's tombstone, and its client sends the
//! tombstone as its use's `SetTarget (int64)`. A channel held its whole length (its 0x182's s1 f0,
//! 4 s in the install) raises the tombstone's player.

use std::time::Instant;

use libretrv_content::tables::player_metric;
use tracing::debug;

use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;
use crate::registry::Registry;

/// The reviver's prefab, whose 0x182 times its channel
/// ([`libretrv_content::tables::Prefab::revive_channel`]; the world's prefabs hold it).
pub const REVIVER: &str = "ability_reviver";

impl Registry {
    /// `session`'s player's reviver channel on `target`, a tombstone, ran its whole length at
    /// `now`: what its world is told; nothing when the raise does not hold.
    pub fn revive(&mut self, session: SessionId, target: EntityId, now: Instant) -> Vec<Outgoing> {
        let reach = self.content().data.tuning().dungeons.interact_reach;
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        instance.revive(session, target, reach, now)
    }
}

impl Instance {
    /// [`Registry::revive`] in this world, with the reach `reach`.
    fn revive(
        &mut self,
        session: SessionId,
        target: EntityId,
        reach: f32,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(reviver) = self.sim.players.get(&session).filter(|p| p.death.is_none()) else {
            return Vec::new();
        };
        let (from, entity) = (reviver.position.to_array(), reviver.entity);
        let dead = self.sim.players.iter().find_map(|(&dead, player)| {
            let death = player.death.as_ref().filter(|death| death.ended)?;
            let (stone, _) = death.tombstone.as_ref()?;
            (stone.entity == target).then_some((dead, player.entity, stone.position))
        });
        let Some((dead, raised, [x, y, z])) = dead.filter(|&(dead, ..)| dead != session) else {
            debug!(reviver = %entity, target = %target, "a revive of no tombstone");
            return Vec::new();
        };
        let away = (from[0] - x).hypot(from[2] - z).hypot(from[1] - y);
        if away > reach {
            debug!(reviver = %entity, away, "a revive out of reach");
            return Vec::new();
        }
        let mut events = self.live_again(dead, None, now);
        let count = |to: SessionId, player: EntityId, name: &str| {
            let metric = usize::try_from(player_metric(name)?).ok()?;
            let added = WorldEvent::MetricAdded {
                player,
                metric,
                amount: 1,
            };
            Some(Outgoing::new(to, added))
        };
        events.extend(count(session, entity, "Revives"));
        events.extend(count(dead, raised, "Revived"));
        debug!(reviver = %entity, raised = %raised, "a dead player revived");
        events
    }
}
