//! The movement checks, log-only (owner decision 1, ours): each `MovementUpdate` of a client's
//! player is held against a speed budget, the most its stats let it go since its last update. A
//! move past the budget is a strike: counted for the telemetry (`move_strike`), shown in
//! `player.where`, told to the chat admins and moderators online at most once a minute per player,
//! and logged. Nobody is kicked. Only an impossible teleport, [`TELEPORT_PAST`] blocks past the
//! budget, is put back when `world.snap_back` is on: the move is refused and `Correct` puts the
//! client back where it was (`teleport_snapped`); a client that moves on from there anyway is let
//! go the next time, so a correction the client does not take can never hold a player in place.
//!
//! The budget: the player's movement speed, `MovementSpeed` or `Glide` (stats 8 and 26, FACT the
//! stat table; a ride's modifiers count in them, `libretrv_world::stats`), a tenth of the stat in
//! blocks a second (data/tuning.yaml, OBSERVED 40 on foot, 4 blocks a second), times [`SLACK`],
//! over the time since the last update (at least [`MIN_SPAN`]), plus [`ALLOWANCE`] for dashes,
//! leaps and knockback. A fall is never counted, only the horizontal move and the climb. A move
//! within [`EXCUSE_TELEPORT`] of the client's `FinishTeleport` or a respawn, or within
//! [`EXCUSE_INTERACTION`] of an interaction (the client's own teleporters moved it up to 2,221
//! blocks 0.03 to 0.2 s after one, OBSERVED cl), is excused: every move over 20 blocks in the
//! captures had one of them before it (OBSERVED aw, na, cl). A player's first update in a world is
//! where its entry put it. Puppets are not checked.

use std::time::{Duration, Instant};

use libretrv_world::SessionId;
use tracing::{info, warn};

use super::{Delivery, Seat, WorldHost};
use crate::protocol;

/// The movement speed stat (FACT, `libretrv_world::stats::NAMES`).
const MOVEMENT_SPEED: usize = 8;
/// The glide speed stat (FACT, `libretrv_world::stats::NAMES`).
const GLIDE: usize = 26;
/// Blocks a second per point of the speed stats (OBSERVED: 40, 4 blocks a second on foot).
const BLOCKS_PER_POINT: f32 = 0.1;
/// The least speed a budget assumes, in blocks a second: the base on foot (ours).
const MIN_SPEED: f32 = 4.0;
/// How many times its speed a move may go (ours).
pub(super) const SLACK: f32 = 2.5;
/// The blocks a move may go past its speed (ours).
pub(super) const ALLOWANCE: f32 = 10.0;
/// The least time an update's move is held against, so that updates sent together still move
/// (ours; the client sends one about every 0.2 s while it moves, OBSERVED).
pub(super) const MIN_SPAN: Duration = Duration::from_millis(200);
/// The blocks past the budget that make a move an impossible teleport (ours).
pub(super) const TELEPORT_PAST: f32 = 64.0;
/// How long a `FinishTeleport` or a respawn excuses moves (ours; the captures' first far move came
/// 0.8 to 1 s after it, OBSERVED).
pub(crate) const EXCUSE_TELEPORT: Duration = Duration::from_secs(3);
/// How long an interaction excuses moves (ours; OBSERVED at most 0.2 s, cl).
pub(crate) const EXCUSE_INTERACTION: Duration = Duration::from_secs(1);
/// The least time between two admin lines about one player (ours).
const TELL_EVERY: Duration = Duration::from_secs(60);

/// One player's movement checks, kept in its member.
#[derive(Debug, Default)]
pub(super) struct MoveCheck {
    /// Where its last update put it, and when that arrived.
    last: Option<([f32; 3], Instant)>,
    /// Its strikes in this world.
    pub(super) strikes: u32,
    /// Whether its last update was put back.
    snapped: bool,
    /// When the admins were last told of it.
    told: Option<Instant>,
}

/// What a move is found to be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Verdict {
    /// Within its budget, or excused.
    Fine,
    /// Past its budget by `past` blocks.
    Strike { past: f32 },
    /// An impossible teleport: put it back at `back`.
    Snap { past: f32, back: [f32; 3] },
}

impl MoveCheck {
    /// The verdict on a move to `to`, arriving `at`, by a player of `speed` blocks a second,
    /// `excused` or not, with `snap` on or off. The move is the last one kept unless it is
    /// [`Verdict::Snap`].
    pub(super) fn check(
        &mut self,
        to: [f32; 3],
        at: Instant,
        speed: f32,
        excused: bool,
        snap: bool,
    ) -> Verdict {
        let Some((from, then)) = self.last.replace((to, at)) else {
            return Verdict::Fine;
        };
        let span = at.saturating_duration_since(then).max(MIN_SPAN);
        let [dx, dy, dz] = [0, 1, 2].map(|i| to[i] - from[i]);
        let moved = dx.hypot(dz).hypot(dy.max(0.0));
        let budget = speed.max(MIN_SPEED) * SLACK * span.as_secs_f32() + ALLOWANCE;
        let past = moved - budget;
        if excused || !moved.is_finite() || past <= 0.0 {
            self.snapped = false;
            return Verdict::Fine;
        }
        self.strikes = self.strikes.saturating_add(1);
        if snap && past > TELEPORT_PAST && !std::mem::take(&mut self.snapped) {
            self.snapped = true;
            self.last = Some((from, then));
            return Verdict::Snap { past, back: from };
        }
        self.snapped = false;
        Verdict::Strike { past }
    }

    /// Whether the admins are due a line about it at `now`, noted as told when they are.
    fn tell(&mut self, now: Instant) -> bool {
        let due = self
            .told
            .is_none_or(|told| now.saturating_duration_since(told) >= TELL_EVERY);
        if due {
            self.told = Some(now);
        }
        due
    }
}

impl WorldHost {
    /// Checks `session`'s move to `to` at `arrived` (its client's clock `time`), `excused` or
    /// not (module docs); whether the move stands.
    pub(super) fn check_move(
        &mut self,
        session: SessionId,
        to: [f32; 3],
        time: f64,
        arrived: Instant,
        excused: bool,
    ) -> bool {
        let speed = self.registry.stats(session).map_or(0.0, |stats| {
            stats.value(MOVEMENT_SPEED).max(stats.value(GLIDE)) * BLOCKS_PER_POINT
        });
        let snap = self.snap_back;
        let Some(member) = self.members.get_mut(&session) else {
            return true;
        };
        if member.seat != Seat::Client {
            return true;
        }
        let verdict = member.moves.check(to, arrived, speed, excused, snap);
        let (past, back) = match verdict {
            Verdict::Fine => return true,
            Verdict::Strike { past } => (past, None),
            Verdict::Snap { past, back } => (past, Some(back)),
        };
        let (strikes, account, entity) = (member.moves.strikes, member.account, member.entity);
        let tell = member.moves.tell(arrived);
        self.count_desync("move_strike");
        if tell {
            warn!(%account, strikes, past, "a move past the player's speed");
            let what = if back.is_some() { "put back" } else { "logged" };
            self.tell_admins(format!(
                "Movement check: account {} moved {past:.0} blocks past its speed ({what}; {strikes} strikes in this world).",
                account.0
            ));
        } else {
            info!(%account, strikes, past, "a move past the player's speed");
        }
        let Some(back) = back else {
            return true;
        };
        self.count_desync("teleport_snapped");
        let correct = protocol::correct(entity.0, time, back, [0.0; 3]);
        self.deliver_frame(session, vec![correct], Delivery::Reliable);
        false
    }

    /// `session`'s strikes in its world (`player.where`).
    pub(crate) fn move_strikes(&self, session: SessionId) -> u32 {
        self.members
            .get(&session)
            .map_or(0, |member| member.moves.strikes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_past_the_budget_strikes_and_a_teleport_is_put_back_once() {
        assert_eq!(
            libretrv_world::stats::NAMES[MOVEMENT_SPEED],
            "MovementSpeed"
        );
        assert_eq!(libretrv_world::stats::NAMES[GLIDE], "Glide");
        let mut check = MoveCheck::default();
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        assert_eq!(
            check.check([0.0; 3], at(0), 4.0, false, true),
            Verdict::Fine
        );
        // 4 blocks a second for 0.2 s: 2 + 10 blocks of budget; a fall is free.
        assert_eq!(
            check.check([10.0, -50.0, 0.0], at(200), 4.0, false, true),
            Verdict::Fine
        );
        let Verdict::Strike { past } = check.check([30.0, -50.0, 0.0], at(400), 4.0, false, true)
        else {
            panic!("a strike");
        };
        assert!((past - 8.0).abs() < 0.01, "{past}");
        // Far, unexcused: put back to where it was, then let go if it stays there.
        let far = [500.0, -50.0, 0.0];
        let Verdict::Snap { past, back } = check.check(far, at(600), 4.0, false, true) else {
            panic!("put back");
        };
        assert!((past - 458.0).abs() < 0.01, "{past}");
        assert_eq!(back, [30.0, -50.0, 0.0]);
        assert!(matches!(
            check.check(far, at(800), 4.0, false, true),
            Verdict::Strike { .. }
        ));
        assert_eq!(check.strikes, 3);
        // Excused, or with the snap off, nothing is put back.
        assert_eq!(
            check.check([0.0, -50.0, 0.0], at(1000), 4.0, true, true),
            Verdict::Fine
        );
        let off = check.check([900.0, -50.0, 0.0], at(1200), 4.0, false, false);
        assert!(matches!(off, Verdict::Strike { .. }));
    }

    /// D13b test 3: a sailed boat's moves stand (OBSERVED, notes/water/plan.md D13b: the boat
    /// rests at y 100.4, cruises at 11.5 blocks a second, a clipper's MovementSpeed 115, and
    /// peaks at 14.05), at the boat's speed and at a foot's before the ride's stats land, at
    /// updates up to 2 s apart.
    #[test]
    fn a_sailed_boats_moves_at_its_speed_are_no_strike() {
        let cruise = 115.0 * BLOCKS_PER_POINT;
        let t0 = Instant::now();
        for speed in [cruise, 4.0] {
            for sailed in [11.5, 14.05] {
                for every in [100, 200, 500, 1000, 2000] {
                    let mut check = MoveCheck::default();
                    let mut x = 0.0;
                    for n in 0..=10 {
                        let at = t0 + Duration::from_millis(every * n);
                        let verdict = check.check([x, 100.4, 0.0], at, speed, false, true);
                        assert_eq!(verdict, Verdict::Fine, "{speed} {sailed} every {every} ms");
                        x += sailed * every as f32 / 1000.0;
                    }
                }
            }
        }
        assert_eq!(protocol::conveyance_kind(14), Some(protocol::BOAT_KIND));
    }
}
