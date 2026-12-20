//! Who sees a gated NPC or object on the wire: its per-player flag component 0x316. f0 is a map
//! of player entity id to an entry whose f0 is the flag. f1 is the flag of a player with no
//! entry (`libretrv_content::tables::VisibilityGates`).

use libretrv_codec::RawMessage;
use libretrv_content::tables::VISIBILITY_FLAG_COMPONENT;
use libretrv_entity::{Delta, Obj, UpdateBuilder, Val};

use super::entities::entity_update;

const IN_SCHEMA: &str = "0x316's f0 is an int-keyed map of objects";

/// `WORLD_ENTITY_UPDATE` of `entity`'s 0x316 with `viewer`'s entry, `sees` in its f0: a new entry
/// (op 1) when `first`, which the official server wrote only for false, else the entry its client
/// holds changed in place (op 2; seen).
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
