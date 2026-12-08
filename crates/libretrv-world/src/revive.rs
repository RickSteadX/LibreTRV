//! The ally revive (`ability_reviver`, the 0x182 in bar slot 21; FACT `FUN_140736a20`,
//! `FUN_140736c70`, `FUN_140736710`): a player holds Loot on a dead player's tombstone, its client
//! sends the tombstone as its use's `SetTarget (int64)`, and a channel held its whole length (its
//! 0x182's s1 f0, 4 s in the install) raises the tombstone's player. The client's completion only
//! asks the tombstone's 0x186, whose arm does nothing in the client, so the raise is the server's
//! (ours): the dead player lives again where it fell, with its most health, its tombstone gone, as
//! a Pinnacle's raise ([`crate::instance::Instance::live_again`]), when the reviver lives in the
//! same world within tuning.yaml's `dungeons.interact_reach` of the tombstone (ours, the Loot key's
//! reach). The reviver's `Revives` and the raised player's `Revived` count one each
//! ([`WorldEvent::MetricAdded`]; FACT the metric names).
//!
//! Only a tombstone is revived: where the server raises its dead itself and leaves none (a
//! Pinnacle, a coin game or a PvP match, `Sim::fell`), there is nothing to revive. A wave's hold on
//! a dead player's respawn (`Instance::respawn`) does not hold a revive (ours: the hold keeps the
//! dead from coming back at the room's arrival by their own respawn; an ally's raise where they
//! fell is part of the fight).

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
    /// `now` (module docs): what its world is told; nothing when the raise does not hold.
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
