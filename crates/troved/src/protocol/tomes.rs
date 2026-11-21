//! The tome bars (rewards design section 5.2): the own entity's 0x66, f0 the charge of the tome
//! on the bar, f2 the week its cooling tomes belong to, f3 those tomes and f4 the auto-use item's
//! charge (FACT fields, `FUN_1407af2b0`; OBSERVED form at 14 of 14 entries). The client divides
//! a charge by the tome's own 0x284 f0, so no cap goes with it (FACT).

use serde::{Deserialize, Serialize};
use trove_codec::RawMessage;
use trove_entity::{Body, BuildError, Delta, Val};

use super::events::net_event_message;
use crate::world::net_event::{APPLY_LOOT_EFFECTS, Param, TOME_XP_NAG, TOMES_COMPONENT_ID};

/// The own entity's tome bars (FACT, component 0x66, index 51).
pub const TOMES_COMPONENT: u64 = 0x66;

/// A player's tome bars, as troved keeps and the client shows them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tomes {
    /// f0: the charge of the tome on its bar, which a switch keeps (OBSERVED).
    pub charge: u32,
    /// f4: the auto-use item's charge.
    pub auto: u32,
    /// f2: the start of the week `cooling` belongs to, Unix ms (Monday 11:00 UTC).
    pub week: i64,
    /// f3: the legendary tomes asleep until the week's turn, by path.
    pub cooling: Vec<String>,
}

impl Tomes {
    /// These tomes in the week that began at `start`: none asleep once their own week has gone,
    /// as the client clears its copy (FACT `FUN_1407af1f0`).
    #[must_use]
    pub fn on(mut self, start: i64) -> Self {
        if self.week < start {
            self.cooling.clear();
            self.week = start;
        }
        self
    }

    fn fields(&self) -> [(u64, Val); 4] {
        let cooling = self.cooling.iter().cloned().map(Val::Str).collect();
        [
            (0, Val::Int(self.charge.into())),
            (2, Val::I64(self.week)),
            (3, Val::List(cooling)),
            (4, Val::Int(self.auto.into())),
        ]
    }
}

/// The own entity's 0x66 at its entry.
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn tomes_body(tomes: &Tomes) -> Result<Body, BuildError> {
    let mut body = Body::new(TOMES_COMPONENT)?;
    for (num, value) in tomes.fields() {
        body.set(num, value)?;
    }
    Ok(body)
}

/// The own entity's 0x66 delta from `before` to `after`: the fields that differ; `None` when none
/// do.
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn tomes_delta(before: &Tomes, after: &Tomes) -> Result<Option<Delta>, BuildError> {
    let old = before.fields();
    let changed: Vec<_> = (after.fields().into_iter())
        .filter(|field| !old.contains(field))
        .collect();
    if changed.is_empty() {
        return Ok(None);
    }
    let mut delta = Delta::new(TOMES_COMPONENT)?;
    for (num, value) in changed {
        delta.set(num, value)?;
    }
    Ok(Some(delta))
}

/// A fill's `ApplyLootEffects (bool auto_use)` on the own 0x66: `false` for the tome on the bar,
/// `true` for the auto-use item (FACT; OBSERVED `(uint 0)`).
#[must_use]
pub fn tome_filled(own: u64, auto_use: bool) -> RawMessage {
    let params = [Param::Uint(u64::from(auto_use))];
    net_event_message(own, APPLY_LOOT_EFFECTS, &params, TOMES_COMPONENT_ID)
}

/// `TomeXPNag ()` on the own 0x66, for a chest's charge that the tome asleep did not take.
#[must_use]
pub fn tome_nag(own: u64) -> RawMessage {
    net_event_message(own, TOME_XP_NAG, &[], TOMES_COMPONENT_ID)
}
