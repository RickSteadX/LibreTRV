//! The ready station's 0x3BE, portalservice's 0xAC and the own 0x37C (D4).
//!
//! D0b declares its encoders, which `forms` calls for the group's parts; D4 fills them.

use libretrv_codec::RawMessage;
use libretrv_world::EntityId;
use libretrv_world::delves::station::StationPart;

/// The component `part` writes, its wire and body; `None` for a net event alone.
#[must_use]
pub fn component(part: &StationPart) -> Option<(u64, Vec<u8>)> {
    match *part {}
}

/// The net event `part` on `entity`; `None` for a component alone.
#[must_use]
pub fn net(entity: EntityId, part: &StationPart) -> Option<RawMessage> {
    let _ = entity;
    match *part {}
}
