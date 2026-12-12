//! N-Charge on the wire (G2c): a cave's jumps start and end the Rocket Boots' thrust
//! (`libretrv_world::geode::ncharge::thrust`, through [`Ask::Jump`]), and an explorer's energy in
//! hotbar mode 3 goes out as `SetNChargeLocal` (FACT exe.md §3.1).

use libretrv_codec::RawMessage;
use libretrv_world::{Registry, SessionId, geode};

use super::{Ask, Route};
use crate::protocol;
use crate::world::actions::{Answer, Context};
use crate::world::net_event::Param;

/// `BeginJumpWithId (int jump)` in a cave: the thrust's start, beside the relay.
pub(in crate::world) fn jump_begin(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    let _ = (context, params);
    Route::Handled(Answer {
        geode: vec![Ask::Jump { began: true }],
        ..Answer::default()
    })
}

/// `EndJumpWithId (int jump)` in a cave: the thrust's end, beside the relay.
pub(in crate::world) fn jump_end(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    let _ = (context, params);
    Route::Handled(Answer {
        geode: vec![Ask::Jump { began: false }],
        ..Answer::default()
    })
}

/// The frame of `energy`, the whole number of `own`'s energy set, to `to`, its owner:
/// `SetNChargeLocal` while its energy is N-Charge, `SetCombatEnergyLocal` otherwise.
pub(in crate::world) fn energy_set(
    registry: &Registry,
    to: SessionId,
    own: u64,
    energy: i32,
) -> RawMessage {
    if geode::ncharge::routed(registry, to) {
        protocol::set_ncharge_local(own, i64::from(energy))
    } else {
        protocol::set_combat_energy_local(own, i64::from(energy))
    }
}
