//! The weekday Daily Bonus (rewards design section 4.4): the day's `stats` rows of the install's
//! `prefabs/loot/dailybonus` given to every player as [`Granted::DailyBonus`], labelled
//! [`DAILY_BONUS_LABEL`], twice for a Patron. A player gets the day's at its join; one in a world
//! at 11:00 UTC gets the new day's at the tick, [`TURNS_PER_TICK`] players a tick, since each
//! restat goes to everyone in its world (docs/research/client-crashes.md). The entry's Daily Bonus
//! service shows the day (`EntryContext::weekday`) at each world entry only (D22).

use std::time::Instant;

use tracing::debug;
use trove_content::tables::Modifier;
use trove_world::SessionId;
use trove_world::stats::Granted;

use super::WorldHost;

/// The context name the day's rows go under (FACT, `FUN_140662a30`).
const DAILY_BONUS_LABEL: &str = "dailybonusstats";

/// What a Patron's rows are multiplied by: the service's 0x228 f4 (OBSERVED 2.0 at each Patron
/// level; FACT text "Double your Daily Bonuses with PATRON!").
const PATRON_FACTOR: f32 = 2.0;

/// The most players a tick gives a new day's Daily Bonus (ours, outbox safety: 64 players of a
/// world at 11:00 UTC send each of their clients 64 stats updates over eight ticks, not in one).
const TURNS_PER_TICK: usize = 8;

impl WorldHost {
    /// Today's weekday, Monday 0, by the registry's wall clock.
    pub(crate) fn weekday(&self) -> i64 {
        trove_world::crafting::weekday(self.registry.wall_ms(Instant::now()))
    }

    /// The day's Daily Bonus modifiers of `weekday`, a Patron's for `patron`.
    pub(super) fn daily_bonus_stats(&self, weekday: i64, patron: bool) -> Vec<Modifier> {
        let factor = if patron { PATRON_FACTOR } else { 1.0 };
        let rows = self.registry.content().daily_bonus.on(weekday).iter();
        rows.map(|row| Modifier {
            amount: row.amount * factor,
            label: DAILY_BONUS_LABEL.to_owned(),
            ..row.clone()
        })
        .collect()
    }

    /// Gives `session`'s player the Daily Bonus of `weekday`, a Patron's for `patron`, told to its
    /// world as a restat.
    pub(super) fn give_daily_bonus(&mut self, session: SessionId, weekday: i64, patron: bool) {
        let stats = self.daily_bonus_stats(weekday, patron);
        match self
            .registry
            .set_granted(session, Granted::DailyBonus, stats)
        {
            Ok(events) => {
                self.route(events, None);
            }
            Err(error) => debug!(session = %session, %error, "no Daily Bonus to set"),
        }
        if let Some(member) = self.members.get_mut(&session) {
            member.bonus_day = weekday;
        }
    }

    /// The players in a world whose Daily Bonus is of a day gone, each given the new day's
    /// (module docs).
    pub(super) fn new_bonus_days(&mut self, now: Instant) {
        let weekday = trove_world::crafting::weekday(self.registry.wall_ms(now));
        let bonuses = &self.registry.content().daily_bonus;
        let ended = self
            .members
            .iter_mut()
            .filter(|(_, member)| member.bonus_day != weekday);
        let mut changed = Vec::new();
        for (session, member) in ended {
            if bonuses.on(member.bonus_day) == bonuses.on(weekday) {
                member.bonus_day = weekday;
            } else {
                changed.push((*session, member.patron.is_some()));
            }
        }
        for (session, patron) in changed.into_iter().take(TURNS_PER_TICK) {
            self.give_daily_bonus(session, weekday, patron);
        }
    }
}
