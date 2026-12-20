//! Runs the world's shutdown at 0x3AC f13. Where the official behaviour is unknown, the
//! rules are trvd's own.

use serde::Deserialize;

use super::DelveData;
use super::events::DelveEvent;
use super::path;
use crate::events::{Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;

/// run.yaml `shutdown` (its comments give each value's source).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShutdownData {
    /// The seconds before f13 that each tell a line, from the first.
    pub points: Vec<u32>,
    /// The keys while the boss can still be beaten.
    pub plain: Keys,
    /// The keys once it cannot.
    pub unstoppable: Keys,
}

/// A variant's three keys.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keys {
    /// Args `m`, a whole number of minutes.
    pub minutes: String,
    /// Args `m`, `s`.
    pub minutes_seconds: String,
    /// Args `s`, under a minute.
    pub seconds: String,
}

/// What the shutdown keeps: the f13 its lines count to, and how many of its points they sent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShutdownState {
    /// The f13 of the points sent.
    at: f64,
    /// How many of the points were sent.
    told: usize,
}

fn data() -> &'static ShutdownData {
    &DelveData::builtin().run.shutdown
}

/// The line of `left` whole seconds: its key, plain or `unstoppable`, and its args.
#[must_use]
pub fn line(left: u32, unstoppable: bool) -> (String, Vec<String>) {
    let data = data();
    let keys = if unstoppable {
        &data.unstoppable
    } else {
        &data.plain
    };
    let (minutes, seconds) = (left / 60, left % 60);
    if minutes == 0 {
        (keys.seconds.clone(), vec![seconds.to_string()])
    } else if seconds == 0 {
        (keys.minutes.clone(), vec![minutes.to_string()])
    } else {
        let args = vec![minutes.to_string(), seconds.to_string()];
        (keys.minutes_seconds.clone(), args)
    }
}

/// The seconds left to f13 at `now` and whether the boss can no longer be beaten; `None` outside
/// a delve or before f13 is set.
fn left(instance: &Instance, now: std::time::Instant) -> Option<(f64, f64, bool)> {
    let delve = instance.delve()?;
    let scalars = &delve.service().state().scalars;
    let at = scalars.shutdown;
    if !at.is_finite() || at >= f64::MAX / 2.0 {
        return None;
    }
    let unstoppable = !(scalars.boss_phase || scalars.path_phase);
    Some((at, at - path::world_s(delve, now), unstoppable))
}

/// The shutdown's part of a heartbeat at `now`: the line of the last point passed
/// when it was not sent, or at f13 the close and the players' transfers.
pub(crate) fn beat(instance: &mut Instance, now: std::time::Instant) -> Vec<Outgoing> {
    let Some((at, left, unstoppable)) = left(instance, now) else {
        return Vec::new();
    };
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    if left <= 0.0 {
        if delve.closed() {
            return Vec::new();
        }
        delve.close();
        let players: Vec<SessionId> = instance.sim.players.keys().copied().collect();
        let transfer = WorldEvent::Delve(DelveEvent::Transfer { to: None });
        return Outgoing::each(players, &transfer).collect();
    }
    let state = &mut delve.shutdown;
    if state.at.to_bits() != at.to_bits() {
        *state = ShutdownState { at, told: 0 };
    }
    let points = &data().points;
    let passed = points
        .iter()
        .filter(|&&point| left <= f64::from(point))
        .count();
    if passed <= state.told {
        return Vec::new();
    }
    state.told = passed;
    let (key, args) = line(points[passed - 1], unstoppable);
    instance.to_all(&WorldEvent::Delve(DelveEvent::Info { key, args }))
}

/// `session`'s player joined at `now`: inside the window, one line to it of the exact remainder.
pub(crate) fn joined(
    instance: &mut Instance,
    session: SessionId,
    now: std::time::Instant,
) -> Vec<Outgoing> {
    let Some((_, left, unstoppable)) = left(instance, now) else {
        return Vec::new();
    };
    let first = data().points.first().copied().map_or(0.0, f64::from);
    if left <= 0.0 || left > first {
        return Vec::new();
    }
    let (key, args) = line(left.round() as u32, unstoppable);
    vec![Outgoing::new(
        session,
        WorldEvent::Delve(DelveEvent::Info { key, args }),
    )]
}
