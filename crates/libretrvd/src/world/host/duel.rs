//! The private PvP queues ("PvP match"): a placed matchmaker whose object data/minigames.yaml's
//! `pvp.private` lists. One is the Private 1v1 Deathmatch Queue, whose text reads "Gather your
//! friends in an adventure world, and then use this device to create a private PvP Arena".

use std::collections::HashMap;

use libretrv_store::{AccountId, WorldId};
use tracing::debug;

use super::{Delivery, SessionId, WorldHost};
use crate::protocol;
use crate::travel::Destination;

/// The players queued at each placed matchmaker, by its world and entity.
pub(super) type Queues = HashMap<(WorldId, u64), Vec<SessionId>>;

impl WorldHost {
    /// `session`'s player's use of `subject`: whether it was a private queue's matchmaker, used.
    pub(super) fn private_queue_use(&mut self, session: SessionId, subject: i64) -> bool {
        let Some(prefab) = self.subject_prefab(session, subject) else {
            return false;
        };
        let Some(data) = self.pvp_data() else {
            return false;
        };
        let path = prefab.trim_start_matches("prefabs/");
        let Some(mode) = data.private.get(path) else {
            return false;
        };
        let (Some(world), Ok(device)) = (self.registry.world_of(session), u64::try_from(subject))
        else {
            return true;
        };
        let Some(index) = data.modes.keys().position(|key| key == mode) else {
            return true;
        };
        if self.delve_queued_refuses_pvp(session) {
            return true;
        }
        let size = data.modes[mode].capacity;
        let queue = self.private_queues.entry((world, device)).or_default();
        if let Some(at) = queue.iter().position(|queued| *queued == session) {
            queue.remove(at);
            self.queue_line(session, "You left the private match queue.");
            return true;
        }
        for others in self.private_queues.values_mut() {
            others.retain(|queued| *queued != session);
        }
        let queue = self.private_queues.entry((world, device)).or_default();
        queue.push(session);
        let line = format!("Queued for a private match: {}/{size}.", queue.len());
        if queue.len() < size {
            self.queue_line(session, &line);
            return true;
        }
        let players = std::mem::take(queue);
        let accounts: Vec<AccountId> = (players.iter())
            .filter_map(|player| self.members.get(player).map(|member| member.account))
            .collect();
        let Some(mode) = u8::try_from(index).ok() else {
            return true;
        };
        debug!(session = %session, players = accounts.len(), "a private match's queue full");
        // The last to queue opens it, the other follows (`crate::travel::serve_trips`).
        let own = self.members.get(&session).map(|member| member.account);
        if let Some(&with) = accounts.iter().find(|&&account| Some(account) != own) {
            self.take_trip(session, Destination::Private { mode, with });
        }
        true
    }

    /// `session` gone from the world: out of every queue.
    pub(super) fn private_queue_left(&mut self, session: SessionId) {
        for queue in self.private_queues.values_mut() {
            queue.retain(|queued| *queued != session);
        }
        self.private_queues.retain(|_, queue| !queue.is_empty());
    }

    fn queue_line(&mut self, session: SessionId, line: &str) {
        let line = protocol::clubs::club_notice(line, &[]);
        self.deliver_frame(session, vec![line], Delivery::Reliable);
    }
}
