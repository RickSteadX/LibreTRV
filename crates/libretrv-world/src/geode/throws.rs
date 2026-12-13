//! Thrown consumables in a cave (G10b), and the Thumper's throw: the engine's thrower path
//! (`SetAimDirectionAndFire` on 57, 0x72), whose throw (its projectile, its cooldown, the end of
//! its 'thrown' row) reaches the engine reveal.yaml's `throw.answer_ms` after the fire, its end
//! behind it (OBSERVED: CooldownComplete 1.09-1.10 s after a consumable's fire, its prefab's 1 s;
//! the Thumper's 30.08-30.12 s, its 30). The begins under `throw.paths` alone wait, so no class's
//! throw changes. A consumable's throw is told as [`super::CaveEvent::ToolUsed`] (the Thumper's
//! use G10a's tools tell at its begin).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::abilities::{AbilityInput, Queued};
use crate::events::{Outgoing, SessionId};
use crate::instance::Instance;
use crate::registry::Registry;

use super::reveal::data;

/// The throws waiting for their answer, and the ends behind them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Waiting {
    /// Each with its due, in arrival order.
    waiting: Vec<(Instant, SessionId, AbilityInput)>,
    /// Whether a waiting input is being run, which nothing holds again.
    replaying: bool,
    /// Each player's last throw told, by its counter.
    told: BTreeMap<SessionId, i64>,
}

/// The path `session`'s player began under `counter`: its live interaction's, else its queued
/// begin's.
fn begun_path(instance: &Instance, session: SessionId, counter: i64) -> Option<String> {
    let interaction = instance.player_state(session)?.interaction();
    if let Some(live) = interaction.live().filter(|live| live.counter == counter) {
        return Some(live.path.clone());
    }
    interaction.queued().find_map(|queued| match queued {
        Queued::Begin {
            counter: begun,
            path,
            ..
        } if *begun == counter => Some(path.clone()),
        _ => None,
    })
}

/// Whether the begin `path` throws on the cave's clock.
fn waits(path: &str) -> bool {
    (data().throw.paths.iter()).any(|prefix| path.starts_with(prefix.as_str()))
}

/// `input` of `session`'s player at `now` in a cave (module docs): `None` when it waits.
pub(crate) fn arrive(
    instance: &mut Instance,
    session: SessionId,
    input: AbilityInput,
    now: Instant,
) -> Option<AbilityInput> {
    let Some(cave) = instance.geode.as_ref() else {
        return Some(input);
    };
    let held = &cave.totems.throws;
    if held.replaying {
        return Some(input);
    }
    let due = match &input {
        AbilityInput::Throw { counter, .. } => begun_path(instance, session, *counter)
            .filter(|path| waits(path))
            .map(|_| now + Duration::from_millis(data().throw.answer_ms)),
        AbilityInput::End { counter, .. } => (held.waiting.iter())
            .filter(|(_, waiter, _)| *waiter == session)
            .find(|(.., waiting)| matches!(waiting, AbilityInput::Throw { counter: thrown, .. } if thrown == counter))
            .map(|(due, ..)| *due),
        _ => None,
    };
    let Some(due) = due else {
        return Some(input);
    };
    if let Some(cave) = instance.geode.as_mut() {
        cave.totems.throws.waiting.push((due, session, input));
    }
    None
}

/// The throws and ends due at `now`, to the engine in their order (module docs).
pub(crate) fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let mut events = Vec::new();
    loop {
        let Some(cave) = instance.geode.as_mut() else {
            return events;
        };
        let held = &mut cave.totems.throws;
        let Some(at) = held.waiting.iter().position(|(due, ..)| *due <= now) else {
            return events;
        };
        let (_, session, input) = held.waiting.remove(at);
        let thrown = match &input {
            AbilityInput::Throw { counter, .. } => begun_path(instance, session, *counter)
                .filter(|path| !super::tools::engine_tool(path))
                .map(|path| (*counter, path)),
            _ => None,
        };
        if let Some(cave) = instance.geode.as_mut() {
            cave.totems.throws.replaying = true;
        }
        events.extend(instance.ability_input(session, input, now));
        let Some(cave) = instance.geode.as_mut() else {
            return events;
        };
        cave.totems.throws.replaying = false;
        if let Some((counter, path)) = thrown
            && cave.totems.throws.told.insert(session, counter) != Some(counter)
        {
            cave.tell(session, super::CaveEvent::ToolUsed { prefab: path });
        }
    }
}

/// The counter `session`'s player began the Thumper `item` under: its live interaction's, else
/// its queued begin's; `None` in no cave or with none (trvd's fire on 57, which names no counter).
#[must_use]
pub fn thumper_counter(registry: &Registry, session: SessionId, item: u64) -> Option<i64> {
    let instance = registry.instance(registry.world_of(session)?)?;
    instance.geode.as_ref()?;
    let interaction = instance.player_state(session)?.interaction();
    let thumper = &data().thumper;
    let live = interaction.live();
    let live = live.filter(|live| live.item == item && live.path == *thumper);
    if let Some(live) = live {
        return Some(live.counter);
    }
    interaction.queued().find_map(|queued| match queued {
        Queued::Begin {
            item: begun,
            counter,
            path,
            ..
        } if *begun == item && path == thumper => Some(*counter),
        _ => None,
    })
}
