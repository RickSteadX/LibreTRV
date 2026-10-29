//! A player's ability inbox: the ability inputs of its game connection, in the order they came,
//! for the world host to hand trove-world (docs/abilities-plan.md, "Ability input is lossless and
//! ordered", and step 8).
//!
//! The connection pushes each input with its arrival ([`Inbox::push`]) and posts a drain under
//! its relay bound (`crate::world::actions`); the world host drains every inbox again at each
//! world tick ([`super::host::WorldHost::think`]). A post the bound drops loses nothing: its inputs
//! wait for the next drain. Past [`INBOX_CAPACITY`] waiting inputs an input is dropped and
//! counted.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use trove_world::abilities::AbilityInput;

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
}

impl Inbox {
    /// Keeps `input`, arrived at `at`, behind the others; `false`, the input dropped and
    /// counted, when [`INBOX_CAPACITY`] are waiting.
    pub(crate) fn push(&self, input: AbilityInput, at: Instant) -> bool {
        let mut waiting = lock(&self.0);
        if waiting.inputs.len() >= INBOX_CAPACITY {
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
        let inputs = (0..INBOX_CAPACITY as i64).map(|counter| AbilityInput::Other { counter });
        for input in inputs.clone() {
            assert!(inbox.push(input, now));
        }
        assert!(!inbox.push(AbilityInput::Other { counter: -1 }, now));
        assert_eq!(inbox.dropped(), 1);
        let taken: Vec<AbilityInput> = inbox.take().into_iter().map(|(input, _)| input).collect();
        assert_eq!(taken, inputs.collect::<Vec<_>>());
    }
}
