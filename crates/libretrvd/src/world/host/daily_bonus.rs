//! The weekday Daily Bonus: the day's `stats` rows of the install's
//! `prefabs/loot/dailybonus` given to every player as [`Granted::DailyBonus`], labelled
//! [`DAILY_BONUS_LABEL`], twice for a Patron. A player gets the day's at its join; one in a world
//! at 11:00 UTC gets the new day's at the tick, [`TURNS_PER_TICK`] players a tick, since each
//! restat goes to everyone in its world (docs/research/client-crashes.md). The entry's Daily Bonus
//! service shows the day (`EntryContext::weekday`) at each world entry only.

use std::time::Instant;

use libretrv_content::tables::Modifier;
use libretrv_world::SessionId;
use libretrv_world::stats::Granted;
use tracing::debug;

use super::WorldHost;

/// The context name the day's rows go under (FACT, `FUN_140662a30`).
const DAILY_BONUS_LABEL: &str = "dailybonusstats";

/// What a Patron's rows are multiplied by: the service's 0x228 f4 (OBSERVED 2.0 at each Patron
/// level; FACT text "Double your Daily Bonuses with PATRON!").
const PATRON_FACTOR: f32 = 2.0;

/// The most copies a day's claim factor gives (ours; a Patron's Friday, 3, is the most the files
/// make).
const MOST_COPIES: f32 = 10.0;

/// The most players a tick gives a new day's Daily Bonus (ours, outbox safety: 64 players of a
/// world at 11:00 UTC send each of their clients 64 stats updates over eight ticks, not in one).
const TURNS_PER_TICK: usize = 8;

impl WorldHost {
    /// Today's weekday, Monday 0, by the registry's wall clock.
    pub(crate) fn weekday(&self) -> i64 {
        libretrv_world::crafting::weekday(self.registry.wall_ms(Instant::now()))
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

    /// How many times the claim `key` is given today, a Patron's for `patron`: the day's factor `f`
    /// of the key (FACT, Friday's `claim` effects of 2.0), or `1 + (f - 1) × PATRON_FACTOR` for a
    /// Patron (FACT text "2x, 3x for a Patron"), rounded and at least once. Each copy is its own
    /// receipt: the grant is server-only (the client's claims grant slot is a `return 0`).
    pub(super) fn claim_copies(&self, key: &str, patron: bool) -> usize {
        let factor = (self.registry.content().daily_bonus).claim_factor(self.weekday(), key);
        let factor = if patron {
            1.0 + (factor - 1.0) * PATRON_FACTOR
        } else {
            factor
        };
        // NaN and below 1 give once; [`MOST_COPIES`] bounds a file's mistake.
        factor.round().clamp(1.0, MOST_COPIES) as usize
    }

    /// What `session`'s player's casts multiply their bite range by today, a Patron's while it is
    /// one ([`libretrv_world::fishing::FishingData::bite_factor`]).
    pub(super) fn bite_factor(&self, session: SessionId) -> f32 {
        let patron = (self.members.get(&session)).is_some_and(|member| member.patron.is_some());
        let fishing = self.registry.content().data.fishing();
        fishing.bite_factor(self.weekday(), patron)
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
        let weekday = libretrv_world::crafting::weekday(self.registry.wall_ms(now));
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
