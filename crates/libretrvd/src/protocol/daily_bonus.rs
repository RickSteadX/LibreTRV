//! The weekday Daily Bonus: the world service
//! `DailyLootBonusService`'s 0x228, whose f0 is the weekday the Welcome screen shows (FACT, the
//! client does not work out the day, `FUN_1403a4230`), and `OnLoginBonus`, which opens it.

use libretrv_codec::RawMessage;
use libretrv_entity::{Body, BuildError, ComponentView, Val};

use super::events::net_event_message;
use crate::world::net_event::{LOGIN_BONUS_COMPONENT_ID, ON_LOGIN_BONUS};

/// The Daily Bonus service's component (FACT, 0x228, index 276).
pub const DAILY_BONUS_SERVICE: u64 = 0x228;

/// `captured`, a service's 0x228, on `weekday` (Monday 0): f0 set, f3 true while `every_day`
/// (FACT: every day's bonus active, a Bonus Week), else f3 and f4 as captured (OBSERVED: f3
/// false, f4 2.0 for each Patron level).
///
/// # Errors
///
/// [`BuildError`] when a captured field does not fit the client's class.
pub fn daily_bonus_body(
    captured: &ComponentView<'_>,
    weekday: i64,
    every_day: bool,
) -> Result<Vec<u8>, BuildError> {
    let mut body = Body::new(DAILY_BONUS_SERVICE)?;
    for num in captured.fields(0) {
        if let Some(value) = captured.get(0, num) {
            body.set(num, value)?;
        }
    }
    body.set(0, Val::Int(weekday))?;
    if every_day {
        body.set(3, Val::Bool(true))?;
    }
    Ok(body.encode())
}

/// `OnLoginBonus ()` on the own 0xDA.
#[must_use]
pub fn login_bonus(own: u64) -> RawMessage {
    net_event_message(own, ON_LOGIN_BONUS, &[], LOGIN_BONUS_COMPONENT_ID)
}
