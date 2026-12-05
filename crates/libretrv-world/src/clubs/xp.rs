//! Club experience and levels: the record's f15 (the experience within the level, INFERRED from a
//! mature club's 119,618 at level 11), f16 (the level, 0 for a new club, OBSERVED), f21 (the day's
//! experience) and f25 (the daily cap applies, OBSERVED 1 in four clubs).
//!
//! The one source is a club adventure (FACT the install, its activity's field 11 is 300; WIKI): its
//! claimer's completion gives its experience, raised by the claimer's ClubExperienceBoost, to the
//! club whose world it was taken in, member's or guest's alike (WIKI). The day's experience stops
//! at `experience.daily_cap` and starts anew at 11:00 UTC (WIKI). Each level takes the experience
//! of the next row of `prefabs/club/levels` ([`ClubLevels::to_next`]); a level reached is logged as
//! 32 ClubLevelChanged, its level in the detail (INFERRED), and the experience past it carries into
//! the next (ours). At the highest level the experience still counts within it (OBSERVED, the
//! mature club's 119,618 at level 11).

use libretrv_content::tables::ClubLevels;
use libretrv_store::{AccountId, ClubChange, ClubRow, ProgressRow};
use serde::Deserialize;

use super::{Book, ClubId, ClubRefusal, LogKind, Plan};

/// data/clubs.yaml `experience`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClubExperience {
    /// The most experience a club gains in a day (f25's cap).
    pub daily_cap: i64,
    /// Whether the cap applies, f25.
    pub capped: bool,
    /// The boost's base: an adventure gives its experience × (base + ClubExperienceBoost) / base.
    pub boost_base: i64,
}

impl ClubExperience {
    /// The experience an adventure's `experience` gives with the claimer's ClubExperienceBoost
    /// `boost`, rounded down.
    #[must_use]
    pub fn boosted(&self, experience: i64, boost: f32) -> i64 {
        let base = self.boost_base as f64;
        let factor = (base + f64::from(boost)).max(0.0) / base;
        (experience as f64 * factor).floor() as i64
    }
}

/// A club's experience and level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// Its experience within its level (f15).
    pub experience: i64,
    /// Its level (f16).
    pub level: u32,
    /// Its experience of the day ending at `day_ends` (f21).
    pub today: i64,
    /// When that day ends, Unix ms.
    pub day_ends: i64,
}

impl Progress {
    /// The progress a stored club row holds.
    pub(crate) fn of_row(row: &ClubRow) -> Self {
        Self {
            experience: row.experience,
            level: u32::try_from(row.level).unwrap_or(0),
            today: row.experience_today,
            day_ends: row.day_ends,
        }
    }

    /// The progress a stored change sets.
    pub(crate) fn of_change(row: &ProgressRow) -> Self {
        Self {
            experience: row.experience,
            level: u32::try_from(row.level).unwrap_or(0),
            today: row.experience_today,
            day_ends: row.day_ends,
        }
    }

    /// The day's experience at `now_ms`: none once its day ended.
    #[must_use]
    pub fn today_at(&self, now_ms: i64) -> i64 {
        if now_ms >= self.day_ends {
            0
        } else {
            self.today
        }
    }
}

impl Book {
    /// The club levels (`prefabs/club/levels`), which [`Book::plan_experience`] climbs.
    pub fn set_levels(&mut self, levels: ClubLevels) {
        self.levels = levels;
    }

    /// The club levels.
    #[must_use]
    pub fn levels(&self) -> &ClubLevels {
        &self.levels
    }

    /// What `amount` experience that `by` earned for `club` at `now_ms` (Unix ms) changes (module
    /// docs), and how much the club gained within its day's cap.
    ///
    /// # Errors
    ///
    /// [`ClubRefusal::NoSuchClub`] for no live club.
    pub fn plan_experience(
        &self,
        club: ClubId,
        by: Option<AccountId>,
        amount: i64,
        now_ms: i64,
    ) -> Result<(Plan, i64), ClubRefusal> {
        let found = self.live(club)?;
        let mut plan = Plan {
            by,
            at: now_ms.div_euclid(1_000),
            ..Plan::default()
        };
        let mut progress = found.progress;
        if now_ms >= progress.day_ends {
            progress.today = 0;
            progress.day_ends = crate::crafting::next_reset(1, now_ms).unwrap_or(now_ms);
        }
        let room = if self.data.experience.capped {
            (self.data.experience.daily_cap - progress.today).max(0)
        } else {
            i64::MAX
        };
        let gained = amount.clamp(0, room);
        if gained == 0 {
            return Ok((plan, 0));
        }
        progress.today += gained;
        progress.experience = progress.experience.saturating_add(gained);
        while let Some(needed) = self.levels.to_next(progress.level)
            && progress.experience >= needed
        {
            progress.experience -= needed;
            progress.level += 1;
            let reached = LogKind::ClubLevelChanged.at(now_ms);
            self.log(&mut plan, club, reached.detail(i64::from(progress.level)));
        }
        // f15 is an int (FACT): the highest level's count stops at its top.
        progress.experience = progress.experience.min(i64::from(i32::MAX));
        plan.changes.push(ClubChange::Progress(ProgressRow {
            club,
            experience: progress.experience,
            level: i64::from(progress.level),
            experience_today: progress.today,
            day_ends: progress.day_ends,
        }));
        plan.touched.insert(club);
        Ok((plan, gained))
    }
}
