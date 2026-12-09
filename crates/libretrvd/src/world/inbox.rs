//! A player's ability inbox: the ability inputs of its game connection, in the order they came,
//! for the world host to hand libretrv-world.
//!
//! The connection pushes each input with its arrival ([`Inbox::push`]) and posts a drain under
//! its relay bound (`crate::world::actions`); the world host drains every inbox again at each
//! world tick ([`super::host::WorldHost::think`]). A post the bound drops loses nothing: its inputs
//! wait for the next drain. Past [`INBOX_CAPACITY`] waiting inputs an input is dropped and
//! counted, but a quick-slot mode, the world's state, not an act: the latest waits in the place of
//! any older one (ours).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use libretrv_world::abilities::AbilityInput;

use crate::net::lock;

/// Most inputs one inbox holds waiting; ours. A client has at most the official queue's 10
/// begins, ends and RPCs and a few more in flight (FACT, the queue's cap of
/// docs/research/abilities-icemage.md section 3.2).
pub(crate) const INBOX_CAPACITY: usize = 64;

/// One player's inbox, shared by its game connection and the world host (module docs).
#[derive(Debug, Clone, Default)]
pub(crate) struct Inbox(Arc<Mutex<Waiting>>);

#[derive(Debug, Default)]
struct Waiting {
    /// The inputs, oldest first, each with its arrival.
    inputs: VecDeque<(AbilityInput, Instant)>,
    /// Inputs dropped because [`INBOX_CAPACITY`] were waiting.
    dropped: u64,
    /// The swings the world host took back, by counter, for the connection that runs them.
    stopped: Vec<i64>,
    /// Whether a held no-ride blocks the player's rides, for the connection that answers them
    /// (`libretrv_world`'s `RideBlocked`).
    rides_blocked: bool,
    /// The conveyance kinds the player's world bars, a bit each (a PvP match's map rules,
    /// `libretrv_world::minigame::barred_rides`).
    rides_barred: u8,
}

impl Inbox {
    /// Keeps `input`, arrived at `at`, behind the others; `false`, the input dropped and
    /// counted, when [`INBOX_CAPACITY`] are waiting, but a mode, kept in the place of any waiting
    /// mode (module docs).
    pub(crate) fn push(&self, input: AbilityInput, at: Instant) -> bool {
        let mut waiting = lock(&self.0);
        let full = waiting.inputs.len() >= INBOX_CAPACITY;
        if full && matches!(input, AbilityInput::Mode(_)) {
            (waiting.inputs).retain(|(held, _)| !matches!(held, AbilityInput::Mode(_)));
        } else if full {
            waiting.dropped += 1;
            return false;
        }
        waiting.inputs.push_back((input, at));
        true
    }

    /// Every input waiting, oldest first; the inbox is empty after.
    pub(crate) fn take(&self) -> Vec<(AbilityInput, Instant)> {
        lock(&self.0).inputs.drain(..).collect()
    }

    /// The world host took back the swings of the interaction `counter`, once while it waits; past
    /// [`INBOX_CAPACITY`] waiting the oldest goes, as a puppet's inbox has no connection to read it.
    pub(crate) fn stop_swings(&self, counter: i64) {
        let mut waiting = lock(&self.0);
        if waiting.stopped.contains(&counter) {
            return;
        }
        if waiting.stopped.len() >= INBOX_CAPACITY {
            waiting.stopped.remove(0);
        }
        waiting.stopped.push(counter);
    }

    /// The swings taken back since the last call.
    pub(crate) fn take_stopped(&self) -> Vec<i64> {
        std::mem::take(&mut lock(&self.0).stopped)
    }

    /// The world host's word that a held no-ride blocks the player's rides, or no longer does.
    pub(crate) fn block_rides(&self, on: bool) {
        lock(&self.0).rides_blocked = on;
    }

    /// The world host's word of the conveyance kinds the player's world bars, a bit each.
    pub(crate) fn bar_rides(&self, barred: u8) {
        lock(&self.0).rides_barred = barred;
    }

    /// The conveyance kinds the player may not ride, a bit each: every one while a held no-ride
    /// blocks its rides, else those its world bars.
    pub(crate) fn barred_rides(&self) -> u8 {
        let waiting = lock(&self.0);
        if waiting.rides_blocked {
            libretrv_world::minigame::ALL_RIDES
        } else {
            waiting.rides_barred
        }
    }

    /// The conveyance kinds the player's world bars, a bit each, whatever a no-ride holds.
    pub(crate) fn world_barred(&self) -> u8 {
        lock(&self.0).rides_barred
    }

    /// How many inputs were dropped since the inbox was made.
    pub(crate) fn dropped(&self) -> u64 {
        lock(&self.0).dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn past_the_capacity_an_input_is_dropped_and_counted() {
        let inbox = Inbox::default();
        let now = Instant::now();
        let other = |counter| AbilityInput::Other {
            counter,
            path: String::new(),
            slot_type: None,
        };
        let inputs = (0..INBOX_CAPACITY as i64).map(other);
        for input in inputs.clone() {
            assert!(inbox.push(input, now));
        }
        assert!(!inbox.push(other(-1), now));
        assert_eq!(inbox.dropped(), 1);
        // A mode is kept all the same, the latest in the place of the one before.
        assert!(inbox.push(AbilityInput::Mode(1), now) && inbox.push(AbilityInput::Mode(0), now));
        assert_eq!(inbox.dropped(), 1);
        let taken: Vec<AbilityInput> = inbox.take().into_iter().map(|(input, _)| input).collect();
        let want = inputs.chain([AbilityInput::Mode(0)]);
        assert_eq!(taken, want.collect::<Vec<_>>());
    }
}
