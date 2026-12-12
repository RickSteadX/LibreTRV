//! Falls in a cave (G2c, plan §2; FACT exe.md §4, `FUN_1408d8870`): an explorer whose own
//! entity's 0x22 f2 is 0 (explorer.yaml `parts.fall_check`) loses G.A.S. when it lands from high
//! enough.
//!
//! - **The start** is the highest y it reported since its last grounded report, or where it
//!   arrived (a teleport's end; a join's first report: a cave has no respawn, its death sends it
//!   home). A report is grounded when its y less `stand` is a whole number and the cell below
//!   collides.
//! - **The landing**, its first grounded report after one in the air: `drop = ceil(start − y)`,
//!   and from `floor` on it loses its max G.A.S. × clamp((drop − floor) / span × max_frac,
//!   min_frac, max_frac), truncated, at least 1, in f32 as the client counts (OBSERVED: all 10 cave
//!   hits at 1200; the f64 product gives 167 for 168 and 83 for 84). The frame is
//!   `explorer::gas_damage` of `kind`: SetHealthLocal, DamageReceived (0, 0, self, 0),
//!   CancelFishing; LandedJumpWithId, after a jump, is the actions layer's.
//! - **Nothing** in a liquid (its 0x26 cell's kind, `player.liquid`: the start follows it there),
//!   nor while it holds `immune_effect`.
//! - The landing hook (`on_landed`) comes before the move that lands (`Actions::landed` asks on
//!   the update in the air before), so the moves decide and [`landed`] does nothing.
use std::time::Instant;

use crate::block_kinds;
use crate::events::{Outgoing, SessionId};
use crate::geom::BlockPos;
use crate::instance::Instance;

/// ncharge.yaml `fall` (module docs; each value's mark is the file's).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FallData {
    /// The least drop that costs.
    pub floor: f32,
    /// The drop over the floor at which the cost is `max_frac`.
    pub span: f32,
    /// The most a fall costs, of the max G.A.S.
    pub max_frac: f32,
    /// The least a costing fall costs, of the max G.A.S.
    pub min_frac: f32,
    /// The hit's kind.
    pub kind: i64,
    /// A standing report's y over a whole number.
    pub stand: f32,
    /// The effect prefab whose holder falls for nothing.
    pub immune_effect: String,
}

/// A player's fall: its start and its footing at its last report.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fall {
    /// The fall's start, `None` before the first report.
    start: Option<f32>,
    /// Whether its last report was grounded.
    grounded: bool,
}

impl Fall {
    /// Whether its last report was grounded (a thrust's "from the ground", `super::ncharge`).
    pub(crate) fn grounded(&self) -> bool {
        self.grounded
    }
}

fn data() -> &'static FallData {
    &super::GeodeData::builtin().ncharge.fall
}

/// The G.A.S. a fall of `drop` blocks costs at `max` G.A.S. (module docs), `None` under the floor.
#[must_use]
pub fn loss(data: &FallData, drop: f32, max: f32) -> Option<f32> {
    if drop < data.floor {
        return None;
    }
    let frac = (drop - data.floor) / data.span * data.max_frac;
    let frac = frac.clamp(data.min_frac, data.max_frac);
    Some((max * frac).trunc().max(1.0))
}

/// Whether a report at `at` is grounded (module docs).
fn grounded(instance: &Instance, at: [f32; 3], stand: f32) -> bool {
    let y = f64::from(at[1]) - f64::from(stand);
    if (y - y.round()).abs() > 1e-4 {
        return false;
    }
    let below = BlockPos::new(
        at[0].floor() as i32,
        y.round() as i32 - 1,
        at[2].floor() as i32,
    );
    (instance.cell_at(below, instance.is_open()))
        .is_some_and(|cell| block_kinds::collides(cell.kind))
}

/// `session`'s player moved from `from` to `to` at `now`: its fall's start, or its landing.
pub fn moved(
    instance: &mut Instance,
    session: SessionId,
    from: [f32; 3],
    to: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    let _ = from;
    let data = data();
    let checked = super::GeodeData::builtin().explorer.parts.fall_check == 0;
    let footing = grounded(instance, to, data.stand);
    let Some(player) = instance.sim.players.get_mut(&session) else {
        return Vec::new();
    };
    let (entity, max) = (player.entity, player.stats.max_health() as f32);
    let wet = block_kinds::liquid(player.liquid.kind);
    let Some(explorer) = player.explorer.as_mut() else {
        return Vec::new();
    };
    let fall = &mut explorer.fall;
    let y = to[1];
    let start = fall.start.map_or(y, |start| start.max(y));
    let landed = footing && !fall.grounded;
    fall.grounded = footing;
    fall.start = Some(if footing || wet { y } else { start });
    if !landed || wet || !checked {
        return Vec::new();
    }
    let Some(lost) = loss(data, (start - y).ceil(), max) else {
        return Vec::new();
    };
    let immune = (instance.sim.effects.on(entity)).any(|held| held.prefab == data.immune_effect);
    if immune {
        return Vec::new();
    }
    super::explorer::gas_damage(instance, session, f64::from(lost), data.kind, now)
}

/// `session`'s player arrived at `at` at `now`: the fall's start there.
pub fn teleported(
    instance: &mut Instance,
    session: SessionId,
    at: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    let _ = now;
    let explorer = (instance.sim.players.get_mut(&session)).and_then(|p| p.explorer.as_mut());
    if let Some(explorer) = explorer {
        explorer.fall.start = Some(at[1]);
    }
    Vec::new()
}

/// `session`'s player landed at `now`: nothing, the moves decide (module docs).
pub fn landed(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let _ = (instance, session, now);
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loss_is_the_clients_f32_count_of_every_observed_hit() {
        let data = data();
        // OBSERVED exe.md §4: (drop, loss) at a max of 1200.
        let hits = [
            (20, 12),
            (23, 50),
            (25, 84),
            (29, 151),
            (30, 168),
            (31, 184),
            (43, 386),
        ];
        for (drop, lost) in hits {
            assert_eq!(loss(data, drop as f32, 1200.0), Some(lost as f32), "{drop}");
        }
        assert_eq!(loss(data, 19.0, 1200.0), None);
        assert_eq!(loss(data, 90.0, 1200.0), Some(420.0), "at most 35 %");
        assert_eq!(loss(data, 20.0, 50.0), Some(1.0), "at least 1");
    }
}
