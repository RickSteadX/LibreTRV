//! Delve chest and drop forms (D6a).
//!
//! D0b declares its encoders, which `forms` calls for the group's parts. The chests, the key loot
//! and the drops are the common parts' and the world's loot events'; the vault's 0x172 is the
//! Shadow Tower vault's lock body whole, its keys among it (`entities::lock_body`): no member is
//! ever shown opening a delve vault, so no begin clock goes with it.

use libretrv_codec::RawMessage;
use libretrv_world::EntityId;
use libretrv_world::delves::chests::LootPart;

/// The component `part` writes, its wire and body; `None` for a net event alone.
#[must_use]
pub fn component(part: &LootPart) -> Option<(u64, Vec<u8>)> {
    match part {
        LootPart::Lock(lock) => {
            let begun = vec![0.0; lock.opening.len()];
            let body = crate::protocol::entities::lock_body(lock, &begun, true);
            Some((crate::protocol::entities::LOCK, body))
        }
    }
}

/// The net event `part` on `entity`; `None` for a component alone.
#[must_use]
pub fn net(entity: EntityId, part: &LootPart) -> Option<RawMessage> {
    let _ = entity;
    match part {
        LootPart::Lock(_) => None,
    }
}
