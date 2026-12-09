//! Player presence stamps, DelvePlayerData f1 and f2 of the current tier's record (D3a;
//! gap-1-10 §4, gap-2-4 §5).
//!
//! - A player's record comes at its join (`joined`); a later tier's copies it without f2
//!   (`path::begin`).
//! - f2 is stamped (Unix ms) only on a heartbeat (`stamp_due`): the first after the player
//!   moved a block from where it joined or died (`moved`), the first after a FinishTeleport
//!   (`teleported`); and at postpath, T.f1 + 16 ms ([`at_postpath`], `hooks::on_postpath`); never at
//!   bossphase. A stamp lands only where f2 is 0, so a teleport within the tier keeps it.
//! - A leave or a death (`left`, `died`) adds its time to f1 and sets f2 to 0 (ours: the
//!   capture never shows either within a tier).
//! - A share ([`share`]) is the client's FUN_1405b4510: (f1 + (f2 ≠ 0 ? now − f2 : 0)) / span,
//!   clamped to 0..1, 1 for a span ≤ 0; the span now − T.f0 on the path, now − T.f2 in the boss,
//!   else T.f3 − T.f2, else T.f1 − T.f0 (FACT FUN_1405b4af0).

use std::time::Instant;

use super::DelveData;
use super::path;
use super::service::{PlayerData, TierRecord};
use crate::events::{EntityId, SessionId};
use crate::instance::Instance;

/// What the presence keeps of a player.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tracker {
    /// Where its next stamp waits for it to move a block from.
    pub(crate) anchor: Option<[f32; 3]>,
    /// Whether the next heartbeat stamps it.
    pub(crate) due: bool,
}

/// `pd`'s share of `record` at Unix ms `now` (module docs).
#[must_use]
pub fn share(record: &TierRecord, pd: &PlayerData, now: i64) -> f64 {
    let span = if record.path_start_ms != 0 && record.path_end_ms == 0 {
        now - record.path_start_ms
    } else if record.boss_start_ms != 0 && record.boss_end_ms == 0 {
        now - record.boss_start_ms
    } else if record.boss_end_ms != 0 {
        record.boss_end_ms - record.boss_start_ms
    } else {
        record.path_end_ms - record.path_start_ms
    };
    if span <= 0 {
        return 1.0;
    }
    let here = if pd.entered_ms != 0 {
        now - pd.entered_ms
    } else {
        0
    };
    ((pd.presence_ms + here) as f64 / span as f64).clamp(0.0, 1.0)
}

/// The current tier's index and `session`'s player entity.
fn current(instance: &Instance, session: SessionId) -> Option<(usize, EntityId)> {
    let index = instance.delve()?.service().state().scalars.index;
    let entity = instance.sim.players.get(&session)?.entity;
    Some((usize::try_from(index).ok()?, entity))
}

/// `session`'s player's record of the current tier, to change.
fn record_mut(instance: &mut Instance, session: SessionId) -> Option<&mut PlayerData> {
    let (index, entity) = current(instance, session)?;
    let delve = instance.delve.as_mut()?;
    let record = delve.service_mut().state_mut().tiers.get_mut(index)?;
    Some(record.player_mut(entity))
}

/// `session`'s player joined: its record of the current tier, its stamp waiting for a move.
pub(crate) fn joined(instance: &mut Instance, session: SessionId) {
    let at = (instance.sim.players.get(&session)).map(|player| player.position.to_array());
    let _ = record_mut(instance, session);
    if let Some(delve) = instance.delve.as_mut() {
        let tracker = Tracker {
            anchor: at,
            due: false,
        };
        delve.path.presence.insert(session, tracker);
    }
}

/// `session`'s player moved to `to`: a block from its anchor, its stamp is due.
pub(crate) fn moved(instance: &mut Instance, session: SessionId, to: [f32; 3]) {
    let reach = DelveData::builtin().path.presence.move_block;
    let Some(delve) = instance.delve.as_mut() else {
        return;
    };
    let Some(tracker) = delve.path.presence.get_mut(&session) else {
        return;
    };
    let Some(anchor) = tracker.anchor else {
        return;
    };
    let d2: f32 = (0..3).map(|i| (to[i] - anchor[i]).powi(2)).sum();
    if d2 >= reach * reach {
        (tracker.anchor, tracker.due) = (None, true);
    }
}

/// `session`'s client finished a teleport: its stamp is due.
pub(crate) fn teleported(instance: &mut Instance, session: SessionId) {
    if let Some(delve) = instance.delve.as_mut() {
        let tracker = delve.path.presence.entry(session).or_default();
        (tracker.anchor, tracker.due) = (None, true);
    }
}

/// The heartbeat at `now`: each due player's f2 stamped where it is 0.
pub(crate) fn stamp_due(instance: &mut Instance, now: Instant) {
    let Some(delve) = instance.delve.as_mut() else {
        return;
    };
    let now_ms = path::unix_ms(delve, now);
    let due: Vec<SessionId> = (delve.path.presence.iter_mut())
        .filter(|(_, tracker)| tracker.due)
        .map(|(&session, tracker)| {
            tracker.due = false;
            session
        })
        .collect();
    for session in due {
        if let Some(pd) = record_mut(instance, session).filter(|pd| pd.entered_ms == 0) {
            pd.entered_ms = now_ms;
        }
    }
}

/// `session`'s player leaves or dies at `now`: its time so far into f1, f2 to 0.
fn absent(instance: &mut Instance, session: SessionId, now: Instant) {
    let Some(now_ms) = instance.delve().map(|delve| path::unix_ms(delve, now)) else {
        return;
    };
    if let Some(pd) = record_mut(instance, session).filter(|pd| pd.entered_ms != 0) {
        pd.presence_ms += (now_ms - pd.entered_ms).max(0);
        pd.entered_ms = 0;
    }
}

/// `session`'s player leaves at `now` (module docs).
pub(crate) fn left(instance: &mut Instance, session: SessionId, now: Instant) {
    absent(instance, session, now);
    if let Some(delve) = instance.delve.as_mut() {
        delve.path.presence.remove(&session);
    }
}

/// `session`'s player died at `at`, noticed at `now`: absent until it moves a block from there.
pub(crate) fn died(instance: &mut Instance, session: SessionId, at: [f32; 3], now: Instant) {
    absent(instance, session, now);
    if let Some(delve) = instance.delve.as_mut() {
        let tracker = delve.path.presence.entry(session).or_default();
        (tracker.anchor, tracker.due) = (Some(at), false);
    }
}

/// Tier `n`'s postpath (`hooks::on_postpath`, T.f1 set): each present player's f2 at T.f1 + 16
/// ms and its f1 0 (ours, gap-1-10 §4: f1 0 in every run).
pub fn at_postpath(instance: &mut Instance, n: u32) {
    let offset = DelveData::builtin().path.presence.postpath_ms;
    let present: Vec<i64> = (instance.sim.players.values())
        .map(|player| player.entity.0.cast_signed())
        .collect();
    let Some(delve) = instance.delve.as_mut() else {
        return;
    };
    let Some(record) = delve.service_mut().state_mut().tiers.get_mut(n as usize) else {
        return;
    };
    let stamp = record.path_end_ms + offset;
    for pd in &mut record.players {
        if present.contains(&pd.player) {
            (pd.entered_ms, pd.presence_ms) = (stamp, 0);
        }
    }
}
