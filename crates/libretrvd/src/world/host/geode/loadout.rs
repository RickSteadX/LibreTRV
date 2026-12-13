//! The suit loadout's calls (G8a; `libretrv_world::geode::loadout`): `SelectModuleForSlot (int
//! global slot, int slot type)` in any world, `UnlockNextSlot (int global slot)` on 0x35C, and the
//! loadout's own updates. A refusal tells nothing and is counted.
use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_content::tables::ItemCatalog;
use libretrv_entity::{BuildError, Delta, Obj, Val, wires};
use libretrv_store::Store;
use libretrv_world::SessionId;
use libretrv_world::geode::loadout::{self as world_loadout, LoadoutEvent, ModulePatch};
use libretrv_world::inventory::ContainerKind;
use tracing::{debug, error};

use super::super::WorldHost;
use super::{Call, Route};
use crate::protocol;
use crate::world::host::{Delivery, Via};
use crate::world::net_event::Param;

/// The item component holding a module's slot type, wire 0x82 (FACT).
const EQUIP_WIRE: u64 = 0x82;
/// The upgradable values component, wire 0x382 (FACT, index 449).
const VALUES_WIRE: u64 = 0x382;
/// The loadout component, wire 0x35C (FACT, index 430).
const LOADOUT_WIRE: u64 = 0x35C;
/// 0x84 field 0's count, one global slot per equipment slot (OBSERVED, as `protocol`'s hide masks).
const EQUIPMENT_SLOTS: u64 = 53;

/// The two ints of a call, `None` for another form.
fn ints(params: &[Param]) -> Option<(i64, Option<i64>)> {
    match params {
        [Param::Int(a)] => Some((*a, None)),
        [Param::Int(a), Param::Int(b), ..] => Some((*a, Some(*b))),
        _ => None,
    }
}

/// `SelectModuleForSlot (int global slot, int slot type)` of `session` (module docs).
pub(crate) fn select(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    call: &Call,
    now: Instant,
) -> Route<()> {
    let Some((global, Some(asked))) = ints(&call.params) else {
        return Route::NotHandled;
    };
    match world_loadout::choose(&mut world.registry, store, session, (global, asked), now) {
        Ok(events) => {
            world.route(events, None);
        }
        Err(refusal) => {
            debug!(session = %session, %refusal, global, asked, "a module choice refused");
            world.count_refused(&refusal);
        }
    }
    Route::Handled(())
}

/// `UnlockNextSlot (int global slot)` on 0x35C (430): a Space Expander's use.
pub(crate) fn unlock_next_slot(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    call: &Call,
    now: Instant,
) -> Route<()> {
    let _ = now;
    let Some((global, _)) = ints(&call.params) else {
        return Route::NotHandled;
    };
    match world_loadout::unlock_next_slot(&mut world.registry, store, session, global) {
        Ok(events) => {
            world.route(events, None);
        }
        Err(refusal) => {
            debug!(session = %session, %refusal, global, "a slot unlock refused");
            world.count_refused(&refusal);
        }
    }
    Route::Handled(())
}

/// The frames of `event`: one own update to its player.
pub(in crate::world::host) fn frames(
    event: &LoadoutEvent,
    items: &ItemCatalog,
) -> Vec<(Vec<RawMessage>, Via)> {
    match own_update(event, items) {
        Ok(Some(message)) => vec![(vec![message], Via::World(Delivery::Reliable))],
        Ok(None) => Vec::new(),
        Err(error) => {
            // The event's types rule this out; a bug.
            error!(%error, "a loadout's own update could not be built");
            Vec::new()
        }
    }
}

/// `event`'s own update: the bags' deltas, 0x374's modules, 0x84 f0, 0x0E; or the bag and 0x35C.
fn own_update(event: &LoadoutEvent, items: &ItemCatalog) -> Result<Option<RawMessage>, BuildError> {
    match event {
        LoadoutEvent::Bound {
            player,
            update,
            modules_size,
            modules,
            bindings,
            stats,
        } => {
            let mut more = Vec::new();
            if !modules.is_empty() {
                more.push(modules_delta(*modules_size, modules)?);
            }
            if !bindings.is_empty() {
                let mut equipment = Delta::new(wires::EQUIPMENT)?;
                for &(slot_type, global) in bindings {
                    let index = u64::try_from(slot_type).unwrap_or(0);
                    equipment.set_index(0, EQUIPMENT_SLOTS, index, Val::Int(global))?;
                }
                more.push(equipment);
            }
            more.extend(protocol::stats_delta(stats)?);
            protocol::inventory_update_with(player.0, update, items, &more)
        }
        LoadoutEvent::Slots {
            player,
            update,
            slots,
        } => {
            let mut loadout = Delta::new(LOADOUT_WIRE)?;
            loadout.set(5, Val::Int(*slots))?;
            protocol::inventory_update_with(player.0, update, items, &[loadout])
        }
    }
}

/// The DiscoveryInventory's delta patching `modules`' 0x82 and 0x382 in place (OBSERVED, gap-2-11
/// §5: slot 8's 0x82 = 42, slot 1's 0x382 keys deleted).
fn modules_delta(size: usize, modules: &[ModulePatch]) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(protocol::container_wire(ContainerKind::Discovery))?;
    let count = u64::try_from(size).unwrap_or(0);
    for patch in modules {
        let changes = module_changes(patch)?;
        let at = u64::try_from(patch.slot).unwrap_or(0);
        let value = Val::Obj(Obj::new().with(0, Val::Patch { changes }));
        delta.set_index_in(0, 0, count, at, value)?;
    }
    Ok(delta)
}

/// `patch`'s components of its item: 0x82 f0 when it changed, then its 0x382 keys removed and
/// entries set, each entry's f3 the item; in place, or over its prefab at the entry
/// (`super::explorer::dress_items`).
///
/// # Errors
///
/// [`BuildError`] when a body does not fit its component, a bug here.
pub(in crate::world::host) fn module_changes(
    patch: &ModulePatch,
) -> Result<Vec<(u64, Vec<u8>)>, BuildError> {
    let mut changes = Vec::new();
    if let Some(slot_type) = patch.slot_type {
        let mut equip = Delta::new(EQUIP_WIRE)?;
        equip.set(0, Val::Int(slot_type))?;
        changes.push((EQUIP_WIRE, equip.encode()));
    }
    if !patch.removed.is_empty() || !patch.values.is_empty() {
        let mut values = Delta::new(VALUES_WIRE)?;
        for &key in &patch.removed {
            values.remove_entry(0, key)?;
        }
        for (key, value) in &patch.values {
            let entry = Obj::new()
                .with(0, Val::Str(value.name.clone()))
                .with(1, Val::Int(value.op))
                .with(2, Val::F32(value.amount))
                // The item's id's eight bytes as they are.
                .with(3, Val::I64(patch.item.0 as i64));
            values.insert_entry(0, *key, Val::Obj(entry))?;
        }
        values.map_count(0, u64::try_from(patch.values.len()).unwrap_or(0))?;
        changes.push((VALUES_WIRE, values.encode()));
    }
    Ok(changes)
}
