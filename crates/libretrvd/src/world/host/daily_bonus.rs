//! The weekday Daily Bonus: the day's `stats` rows of the install's
//! `prefabs/loot/dailybonus` given to every player as [`Granted::DailyBonus`], labelled
//! [`DAILY_BONUS_LABEL`], twice for a Patron. A player gets the day's at its join; one in a world
//! at 11:00 UTC gets the new day's at the tick, [`TURNS_PER_TICK`] players a tick, since each
//! restat goes to everyone in its world (docs/research/client-crashes.md). The entry's Daily Bonus
//! service shows the day (`EntryContext::weekday`) at each world entry only.
//!
//! The calendar's bonuses ride the same rows (`calendar`): a Bonus Week every day's rows (the
//! most of each stat and operation, ours), every day's claim factor and bite factor, and 0x228 f3
//! true (OBSERVED cl, tf: the rows together under the one label, not doubled); an Extra Jump
//! week +10 Jump (FACT "EXTRA JUMP +10"; its form UNKNOWN, ours a row); a Fast Fishing week the
//! fastest day's bite factor (ours). A Bonus XP week tells no row (OBSERVED tf): the worlds add
//! its +100 % themselves (`libretrv_world::Bonuses::bonus_xp`). A player's bonus day
//! ([`WorldHost::bonus_day`]) is the weekday with a bit for each of the first two, so that a
//! change of them gives the new rows at the tick.

use std::time::Instant;

use libretrv_content::tables::Modifier;
use libretrv_world::SessionId;
use libretrv_world::stats::{Granted, NAMES};
use tracing::debug;

use super::WorldHost;
use crate::world::content::Bonus;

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

/// A bonus day's weekday, and its bits (module docs).
const WEEKDAY: i64 = 7;
const EVERY_DAY: i64 = 1 << 3;
const EXTRA_JUMP: i64 = 1 << 4;

/// The modifiers' Add operation (FACT, `ModData` f1).
const ADD: i64 = 1;

/// A modifier's context flags when the files give none (the class default, FACT).
const CLASS_FLAGS: i64 = 3;

impl WorldHost {
    /// Today's weekday, Monday 0, by the registry's wall clock.
    pub(crate) fn weekday(&self) -> i64 {
        libretrv_world::crafting::weekday(self.registry.wall_ms(Instant::now()))
    }

    /// Today's bonus day: the weekday with the bits of the calendar's bonuses on (module docs).
    pub(crate) fn bonus_day(&self) -> i64 {
        let bits = [
            (Bonus::BonusWeek, EVERY_DAY),
            (Bonus::ExtraJump, EXTRA_JUMP),
        ];
        let on = bits.into_iter().filter(|(bonus, _)| self.bonus_on(*bonus));
        on.fold(self.weekday(), |day, (_, bit)| day | bit)
    }

    /// The day the entry's Daily Bonus service shows: the weekday, plus 7 while every day's
    /// bonus is on (its 0x228 f3 true, `crate::world::content::EntryContext::weekday`).
    pub(crate) fn bonus_shown_day(&self) -> i64 {
        let day = self.bonus_day();
        (day & WEEKDAY) + if day & EVERY_DAY != 0 { 7 } else { 0 }
    }

    /// The weekdays whose rows `day` takes: its own, or all of them in a Bonus Week.
    fn bonus_weekdays(day: i64) -> Vec<i64> {
        if day & EVERY_DAY != 0 {
            (0..7).collect()
        } else {
            vec![day & WEEKDAY]
        }
    }

    /// The Daily Bonus modifiers of the bonus day `day` (module docs), a Patron's for `patron`.
    pub(super) fn daily_bonus_stats(&self, day: i64, patron: bool) -> Vec<Modifier> {
        let factor = if patron { PATRON_FACTOR } else { 1.0 };
        let bonus = &self.registry.content().daily_bonus;
        let mut rows: Vec<Modifier> = Vec::new();
        for row in Self::bonus_weekdays(day)
            .into_iter()
            .flat_map(|day| bonus.on(day))
        {
            let amount = row.amount * factor;
            match rows
                .iter_mut()
                .find(|kept| kept.stat == row.stat && kept.op == row.op)
            {
                Some(kept) => kept.amount = kept.amount.max(amount),
                None => rows.push(Modifier {
                    amount,
                    label: DAILY_BONUS_LABEL.to_owned(),
                    ..row.clone()
                }),
            }
        }
        let jump = NAMES.iter().position(|name| *name == "Jump");
        if let Some(stat) = jump.filter(|_| day & EXTRA_JUMP != 0) {
            rows.push(Modifier {
                stat: i64::try_from(stat).unwrap_or_default(),
                op: ADD,
                amount: 10.0,
                label: DAILY_BONUS_LABEL.to_owned(),
                flags: CLASS_FLAGS,
                depth_factor: 0.0,
                depth_mode: 0,
                added: 0.0,
            });
        }
        rows
    }

    /// How many times the claim `key` is given today, a Patron's for `patron`: the day's factor `f`
    /// of the key (FACT, Friday's `claim` effects of 2.0), or `1 + (f - 1) × PATRON_FACTOR` for a
    /// Patron (FACT text "2x, 3x for a Patron"), rounded and at least once. Each copy is its own
    /// receipt: the grant is server-only (the client's claims grant slot is a `return 0`).
    pub(super) fn claim_copies(&self, key: &str, patron: bool) -> usize {
        let bonus = &self.registry.content().daily_bonus;
        let days = Self::bonus_weekdays(self.bonus_day()).into_iter();
        let factor = days
            .map(|day| bonus.claim_factor(day, key))
            .fold(1.0_f32, f32::max);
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
        let every_day = self.bonus_on(Bonus::BonusWeek) || self.bonus_on(Bonus::FastFishing);
        let days = if every_day {
            (0..7).collect()
        } else {
            vec![self.weekday()]
        };
        let factors = days.into_iter().map(|day| fishing.bite_factor(day, patron));
        factors.fold(f32::INFINITY, f32::min)
    }

    /// Gives `session`'s player the Daily Bonus of the bonus day `weekday`, a Patron's for
    /// `patron`, told to its world as a restat.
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
        let weekday = (self.bonus_day() & !WEEKDAY) | weekday;
        let olds: std::collections::BTreeSet<i64> = (self.members.values())
            .map(|member| member.bonus_day)
            .filter(|day| *day != weekday)
            .collect();
        if olds.is_empty() {
            return;
        }
        let new = self.daily_bonus_stats(weekday, false);
        let same: std::collections::BTreeSet<i64> = (olds.into_iter())
            .filter(|old| self.daily_bonus_stats(*old, false) == new)
            .collect();
        let ended = self
            .members
            .iter_mut()
            .filter(|(_, member)| member.bonus_day != weekday);
        let mut changed = Vec::new();
        for (session, member) in ended {
            if same.contains(&member.bonus_day) {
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
