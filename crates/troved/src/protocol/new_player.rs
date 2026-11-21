//! New Player Rewards (rewards design section 4.5): the own entity's 0x350, f0 one
//! `PlayerLoginRewardsState` per login schedule and f1 true (FACT fields, the entry's visitor
//! `FUN_140813170`; OBSERVED form at 14 of 14 entries). The client opens its window at its second
//! `OnLoginBonus` of a run while a day unlocked waits, and sends `NotifyOpenedUI` once it shows.

use serde::{Deserialize, Serialize};
use trove_entity::{Body, BuildError, Delta, Obj, Val};

/// The own entity's login rewards (FACT, component 0x350, index 424).
pub const LOGIN_REWARDS_COMPONENT: u64 = 0x350;

/// A player's days of one schedule, as troved keeps them and 0x350 shows them: each a day's index,
/// -1 for none (FACT, the shared code's rules, which [`LoginDays::refresh`] and
/// [`LoginDays::open`] copy).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginDays {
    /// f0: the last day unlocked.
    pub unlocked: i64,
    /// f2: the last day claimed.
    pub claimed: i64,
    /// f4: the last day whose Patron claim was given.
    pub patron_claimed: i64,
    /// f6: bit n set once day n's Patron claim was given.
    pub mask: i64,
    /// f1: the last day seen.
    pub seen: i64,
    /// f5: the last unlock or claim, Unix ms.
    pub stamp: i64,
}

impl Default for LoginDays {
    fn default() -> Self {
        Self {
            unlocked: -1,
            claimed: -1,
            patron_claimed: -1,
            mask: 0,
            seen: -1,
            stamp: 0,
        }
    }
}

impl LoginDays {
    /// The next of `days` days unlocked, stamped `now`, when the last game day began at `day`
    /// after the stamp and every day unlocked was claimed (FACT `FUN_140812d70`,
    /// `FUN_140812620`); whether it was.
    pub fn refresh(&mut self, days: usize, day: i64, now: i64) -> bool {
        let fits = self.unlocked + 1 < i64::try_from(days).unwrap_or(i64::MAX);
        let due = self.stamp < day && self.unlocked <= self.claimed && fits;
        if due {
            (self.unlocked, self.stamp) = (self.unlocked + 1, now);
        }
        due
    }

    /// The window opened at `now` (FACT `FUN_140812370`, `FUN_140812e10`): every day unlocked
    /// claimed, then for a `patron` the last one's Patron claim, every day seen. Returns the
    /// indices of the days claimed and of the Patron claim.
    pub fn open(&mut self, patron: bool, now: i64) -> (Vec<usize>, Option<usize>) {
        let mut claimed = Vec::new();
        while self.claimed < self.unlocked {
            (self.claimed, self.stamp) = (self.claimed + 1, now);
            claimed.extend(usize::try_from(self.claimed).ok());
        }
        let mut extra = None;
        if patron && self.patron_claimed != self.claimed {
            self.patron_claimed = self.claimed;
            extra = usize::try_from(self.claimed).ok();
            if let Some(day) = extra.filter(|day| *day < 32) {
                self.mask |= 1 << day;
            }
        }
        self.seen = self.unlocked;
        (claimed, extra)
    }

    fn entry(&self, schedule: i64) -> Val {
        let entry = Obj::new()
            .with(0, Val::Int(self.unlocked))
            .with(1, Val::Int(self.seen))
            .with(2, Val::Int(self.claimed))
            .with(3, Val::Int(schedule))
            .with(4, Val::Int(self.patron_claimed))
            .with(5, Val::Obj(Obj::new().with(0, Val::I64(self.stamp))))
            .with(6, Val::Int(self.mask));
        Val::List(vec![Val::Obj(entry)])
    }
}

/// The own entity's 0x350 at its entry: `days` of `schedule` and f1 true (OBSERVED form).
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn login_rewards_body(days: &LoginDays, schedule: i64) -> Result<Body, BuildError> {
    let mut body = Body::new(LOGIN_REWARDS_COMPONENT)?;
    body.set(0, days.entry(schedule))?;
    body.set(1, Val::Bool(true))?;
    Ok(body)
}

/// The own entity's 0x350 delta to `days` of `schedule`: its one entry whole.
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn login_rewards_delta(days: &LoginDays, schedule: i64) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(LOGIN_REWARDS_COMPONENT)?;
    delta.set(0, days.entry(schedule))?;
    Ok(delta)
}
