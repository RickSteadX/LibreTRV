//! Who sees a gated NPC or object on the wire: its per-player flag component 0x316, f0 a map of
//! player entity id to an entry whose f0 is the flag, f1 the flag of a player with no entry (FACT,
//! `libretrv_content::tables::VisibilityGates`).
//!
//! The official server wrote an entry for each player who fails the gate, false, and none for
//! those who pass, then flipped an entry in place when its player's answer changed (OBSERVED: cl
//! 66,295 false and 9,168 true entries in spawns, 172 inserts in updates; na 719 inserts and 12
//! in-place changes, 6 to true and 6 to false; no removal in either).

use libretrv_codec::RawMessage;
use libretrv_content::tables::VISIBILITY_FLAG_COMPONENT;
use libretrv_entity::{Delta, Obj, UpdateBuilder, Val};

use super::entities::entity_update;

const IN_SCHEMA: &str = "0x316's f0 is an int-keyed map of objects";

/// `WORLD_ENTITY_UPDATE` of `entity`'s 0x316 with `viewer`'s entry, `sees` in its f0: a new entry
/// (op 1) when `first`, which the official server wrote only for false, else the entry its client
/// holds changed in place (op 2; OBSERVED, module docs).
#[must_use]
pub fn visibility_update(entity: u64, viewer: u64, sees: bool, first: bool) -> RawMessage {
    let mut flags = Delta::new(VISIBILITY_FLAG_COMPONENT).expect(IN_SCHEMA);
    let entry = Val::Obj(Obj::new().with(0, Val::Bool(sees)));
    if first {
        flags.insert_entry(0, viewer, entry).expect(IN_SCHEMA);
    } else {
        flags.patch_entry(0, viewer, entry).expect(IN_SCHEMA);
    }
    let mut run = UpdateBuilder::new();
    run.push_delta(&flags);
    entity_update(entity, &[run.bytes()])
}
