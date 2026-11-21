//! The Star Bar (rewards design section 4.1): the own entity's 0x148, f0 the stars now, f2 the
//! stars a fill takes, f4 the shown amount's factor, f5 the claim the next fill pays and f6 the
//! fills done today (FACT fields; OBSERVED form at 14 of 14 entries; f7 left out, UNKNOWN).

use trove_codec::RawMessage;
use trove_entity::{Body, BuildError, Delta, UpdateBuilder, Val};

use super::entities::entity_update;
use super::events::net_event_message;
use crate::world::net_event::{GRANT_STAR_BAR_REWARDS, STAR_BAR_COMPONENT_ID};

/// The own entity's Star Bar (FACT, component 0x148, index 164).
pub const STAR_BAR_COMPONENT: u64 = 0x148;

/// The stars a fill takes, 0x148 f2's default (FACT).
pub const STAR_BAR_GOAL: u32 = 50;

/// The fills of a day: the client hides the bar once f6 holds as many (FACT, the five tiers of
/// `questhistory`).
pub const STAR_BAR_FILLS: u32 = 5;

/// What 0x148 shows: f0 the stars, f5 the next fill's claim, f6 the fills done.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StarBarShown {
    /// f0.
    pub stars: u32,
    /// f5; none when the install holds no tiers.
    pub next: Option<String>,
    /// f6.
    pub fills: u32,
}

impl StarBarShown {
    /// Its fields, f0, f5 and f6.
    fn fields(&self) -> Vec<(u64, Val)> {
        let mut fields = vec![(0, Val::Int(self.stars.into()))];
        fields.extend(self.next.clone().map(|next| (5, Val::Str(next))));
        fields.push((6, Val::Int(self.fills.into())));
        fields
    }
}

/// The own entity's 0x148 at its entry: `shown`, f2 the goal and f4 1.0 (OBSERVED form).
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn star_bar_body(shown: &StarBarShown) -> Result<Body, BuildError> {
    let mut body = Body::new(STAR_BAR_COMPONENT)?;
    body.set(2, Val::Int(STAR_BAR_GOAL.into()))?;
    body.set(4, Val::F32(1.0))?;
    for (num, value) in shown.fields() {
        body.set(num, value)?;
    }
    Ok(body)
}

/// The own entity's update of 0x148 from `before` to `after`, then the deltas `more` (0x66's,
/// then a fill's 0x2E8, design section 2.6): the fields that differ, all three without `before`
/// (a new day's, which brings back a bar the client hid); `None` when none do and there is no
/// more.
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn star_bar_update(
    own: u64,
    before: Option<&StarBarShown>,
    after: &StarBarShown,
    more: &[Delta],
) -> Result<Option<RawMessage>, BuildError> {
    let old = before.map(StarBarShown::fields).unwrap_or_default();
    let changed = after.fields().into_iter();
    let changed: Vec<_> = changed.filter(|field| !old.contains(field)).collect();
    if changed.is_empty() && more.is_empty() {
        return Ok(None);
    }
    let mut run = UpdateBuilder::new();
    if !changed.is_empty() {
        let mut delta = Delta::new(STAR_BAR_COMPONENT)?;
        for (num, value) in changed {
            delta.set(num, value)?;
        }
        run.push_delta(&delta);
    }
    for delta in more {
        run.push_delta(delta);
    }
    Ok(Some(entity_update(own, &[run.bytes()])))
}

/// A fill's `GrantStarBarRewards ()` on the own 0x148.
#[must_use]
pub fn star_bar_filled(own: u64) -> RawMessage {
    net_event_message(own, GRANT_STAR_BAR_REWARDS, &[], STAR_BAR_COMPONENT_ID)
}
