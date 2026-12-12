//! Timed loot's calls (G9b): the Egg Incubator 0x366 (435) and the Reliquary Revealer 0x38C
//! (454), the player's own components. A call naming another component is not handled.
//!
//! libretrv-world checks each call ([`timed_loot`]); what it takes from the bags is stored with
//! the stations' new state in one commit (`profile_meta.extra`, timed_loot.yaml's `store_key`),
//! so a logout keeps both, and the player is then sent, in one frame, its bags' change and its
//! station's own update `{f0: three slots {0 the item, 1 influenced, 2 {0 the start, Unix ms}},
//! f1: the open slots}`. A refusal is counted and answers nothing. `GenerateLoot` gives what the
//! slot rolled to the bags, a hatched companion joining the collection as any companion that
//! reaches them does (`collections`), and then `OnLootOpened ()` (FACT, the client's handler
//! `FUN_1407ad390`). A full bag keeps the slot (ours, nothing counted).
//!
//! [`follow`], each tick, reads a player's stations at its first tick in this host (its own
//! entity was built with the client's defaults, so a state of its own goes out then), and sends
//! `NotifyClientLootReady (count)` on the station when more of its slots are ready than it was
//! last told (`$EggLootReady`, "You have {0} egg(s) ready to be hatched!").

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_content::tables::ItemCatalog;
use libretrv_entity::{Delta, Obj, UpdateBuilder, Val};
use libretrv_store::{ItemRow, Store};
use libretrv_world::geode::timed_loot::{
    self, Change, Held, Station, TimedLoot, TimerSlot, Timers, data,
};
use libretrv_world::inventory::Item;
use libretrv_world::{EntityId, GrantError, SessionId};
use tracing::{debug, warn};

use super::geode::{Call, INCUBATOR_COMPONENT, REVEALER_COMPONENT, Route};
use super::{Delivery, WorldHost};
use crate::protocol;
use crate::protocol::net_event_message;
use crate::world::net_event::Param;

/// The Egg Incubator's wire number.
const INCUBATOR_WIRE: u64 = 0x366;
/// The Reliquary Revealer's.
const REVEALER_WIRE: u64 = 0x38C;
/// The server's word that slots are ready (FACT, the client's handler).
const LOOT_READY: &str = "NotifyClientLootReady";
/// The server's word that a slot's loot was given (FACT).
const LOOT_OPENED: &str = "OnLootOpened";

/// Each player's stations in this host (module docs).
#[derive(Debug, Default)]
pub(crate) struct TimedLootHost {
    held: BTreeMap<SessionId, Kept>,
}

/// One player's stations, the entity ids of their filled slots' items and how many ready slots
/// each station was told of.
#[derive(Debug)]
struct Kept {
    /// When its player joined: a rejoin reads the stations again.
    joined: Instant,
    loot: TimedLoot,
    ids: BTreeMap<(Station, usize), u64>,
    told: BTreeMap<Station, usize>,
}

/// The station of `call`'s component; `None` for another.
fn station_of(call: &Call) -> Option<Station> {
    match call.component? {
        INCUBATOR_COMPONENT => Some(Station::Incubator),
        REVEALER_COMPONENT => Some(Station::Revealer),
        _ => None,
    }
}

/// The component index and wire number of `station`.
fn component(station: Station) -> (u32, u64) {
    match station {
        Station::Incubator => (INCUBATOR_COMPONENT, INCUBATOR_WIRE),
        Station::Revealer => (REVEALER_COMPONENT, REVEALER_WIRE),
    }
}

/// `call`'s parameter `n`, an integer.
fn int(call: &Call, n: usize) -> Option<i64> {
    call.params.get(n)?.as_i64()
}

/// `SetSlot (int slot, int global slot, i64 item)`.
pub(crate) fn set_slot(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    call: &Call,
    now: Instant,
) -> Route<()> {
    let Some(station) = station_of(call) else {
        return Route::NotHandled;
    };
    if let (Some(slot), Some(global), Some(item)) = (int(call, 0), int(call, 1), int(call, 2)) {
        let check = |held: Held<'_>, timers: &Timers| {
            timed_loot::set_slot(held, station, timers, (slot, global, item))
        };
        take(world, store, (session, station, now), check);
    }
    Route::Handled(())
}

/// `ApplyInfluencer (int slot)`.
pub(crate) fn apply_influencer(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    call: &Call,
    now: Instant,
) -> Route<()> {
    let Some(station) = station_of(call) else {
        return Route::NotHandled;
    };
    if let Some(slot) = int(call, 0) {
        let check =
            |held: Held<'_>, timers: &Timers| timed_loot::influence(held, timers, slot).map(Some);
        take(world, store, (session, station, now), check);
    }
    Route::Handled(())
}

/// `ConsumeTimeReductionItem (int slot, i64 item)`.
pub(crate) fn consume_time_reduction(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    call: &Call,
    now: Instant,
) -> Route<()> {
    let Some(station) = station_of(call) else {
        return Route::NotHandled;
    };
    if let (Some(slot), Some(item)) = (int(call, 0), int(call, 1)) {
        let check = |held: Held<'_>, timers: &Timers| {
            timed_loot::hasten(held, timers, (slot, item)).map(Some)
        };
        take(world, store, (session, station, now), check);
    }
    Route::Handled(())
}

/// `UnlockNextSlot (int global slot)` on 435 or 454.
pub(crate) fn unlock_next_slot(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    call: &Call,
    now: Instant,
) -> Route<()> {
    let Some(station) = station_of(call) else {
        return Route::NotHandled;
    };
    if let Some(global) = int(call, 0) {
        let check = |held: Held<'_>, timers: &Timers| {
            timed_loot::unlock(held, station, timers, global).map(Some)
        };
        take(world, store, (session, station, now), check);
    }
    Route::Handled(())
}

/// `GenerateLoot (int slot)` (module docs).
pub(crate) fn generate_loot(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    call: &Call,
    now: Instant,
) -> Route<()> {
    let Some(station) = station_of(call) else {
        return Route::NotHandled;
    };
    let Some(slot) = int(call, 0) else {
        return Route::Handled(());
    };
    let Some(loot) = load(world, store, session) else {
        return Route::Handled(());
    };
    let content = Arc::clone(world.registry.content());
    let opened = {
        let Some(inventory) = world.registry.inventory(session) else {
            return Route::Handled(());
        };
        let held = Held {
            content: &content,
            inventory,
            now_ms: world.registry.wall_ms(now),
        };
        timed_loot::open(held, loot.of(station), slot, crate::admin::roll_seed())
    };
    let (stacks, after) = match opened {
        Ok(opened) => opened,
        Err(refusal) => {
            debug!(session = %session, %refusal, "a timed loot opening refused");
            world.count_refused(&refusal);
            return Route::Handled(());
        }
    };
    let after = loot.with(station, after);
    let Some(account) = world.members.get(&session).map(|member| member.account) else {
        return Route::Handled(());
    };
    let starter = world.entry.starter_items();
    let kept = serde_json::to_value(&after).unwrap_or_default();
    let commit = |store: &mut Store, filled: &[ItemRow], emptied: &[(u32, u32)]| {
        let extras = [(data().store_key.as_str(), &kept)];
        let stored = (store.profile()).set_extras_with_items(account, &extras, (filled, emptied));
        stored.map_err(|error| GrantError::World(error.into()))
    };
    let given = (None, &stacks[..], &[][..], None);
    let change = match (world.registry).grant_items_with(store, account, given, &starter, commit) {
        Ok((change, ())) => change,
        Err(error) => {
            debug!(session = %session, %error, "a timed loot opening not given");
            return Route::Handled(());
        }
    };
    keep(world, session, after);
    let (index, _) = component(station);
    let mut frame: Vec<RawMessage> = own_update(world, session, station).into_iter().collect();
    if let Some(entity) = world.members.get(&session).map(|member| member.entity.0) {
        frame.push(net_event_message(entity, LOOT_OPENED, &[], index));
    }
    send(world, session, change.events, frame);
    Route::Handled(())
}

/// A call that takes from the bags (module docs): `check` on `session`'s `station` at `now`,
/// then the take and the stations' state in one commit, and the frame.
fn take(
    world: &mut WorldHost,
    store: &mut Store,
    (session, station, now): (SessionId, Station, Instant),
    check: impl FnOnce(Held<'_>, &Timers) -> Result<Option<Change>, libretrv_world::geode::Refusal>,
) {
    let Some(loot) = load(world, store, session) else {
        return;
    };
    let content = Arc::clone(world.registry.content());
    let checked = {
        let Some(inventory) = world.registry.inventory(session) else {
            return;
        };
        let held = Held {
            content: &content,
            inventory,
            now_ms: world.registry.wall_ms(now),
        };
        check(held, loot.of(station))
    };
    let change = match checked {
        Ok(Some(change)) => change,
        Ok(None) => {
            debug!(session = %session, ?station, "a timed loot call of another item; ignored");
            return;
        }
        Err(refusal) => {
            debug!(session = %session, %refusal, "a timed loot call refused");
            world.count_refused(&refusal);
            return;
        }
    };
    let Change {
        kind,
        at,
        count,
        after,
    } = change;
    let after = loot.with(station, after);
    let Some(account) = world.members.get(&session).map(|member| member.account) else {
        return;
    };
    let starter = world.entry.starter_items();
    let kept = serde_json::to_value(&after).unwrap_or_default();
    let commit = |store: &mut Store, filled: &[ItemRow], emptied: &[(u32, u32)]| {
        let extras = [(data().store_key.as_str(), &kept)];
        let stored = (store.profile()).set_extras_with_items(account, &extras, (filled, emptied));
        stored.map_err(|error| GrantError::World(error.into()))
    };
    let taken =
        (world.registry).take_items_with(store, account, (kind, at, count), &starter, commit);
    let change = match taken {
        Ok((change, ())) => change,
        Err(error) => {
            warn!(session = %session, %error, "a timed loot call's take not stored");
            return;
        }
    };
    keep(world, session, after);
    let frame = own_update(world, session, station).into_iter().collect();
    send(world, session, change.events, frame);
}

/// `events` routed and `frame` after them, to `session`'s player in one frame.
fn send(
    world: &mut WorldHost,
    session: SessionId,
    events: Vec<libretrv_world::Outgoing>,
    frame: Vec<RawMessage>,
) {
    world.end_pass();
    world.pass = Some(BTreeMap::new());
    world.route(events, None);
    world.deliver_frame(session, frame, Delivery::Reliable);
    world.end_pass();
}

/// `session`'s stations, read from the store at its first call or tick here (module docs);
/// `None` when it is in no world.
fn load(world: &mut WorldHost, store: &mut Store, session: SessionId) -> Option<TimedLoot> {
    let member = world.members.get(&session)?;
    let (account, joined) = (member.account, member.joined);
    let kept = world.timed_loot.held.get(&session);
    if let Some(kept) = kept.filter(|kept| kept.joined == joined) {
        return Some(kept.loot.clone());
    }
    let stored: TimedLoot = world.stored_extra(store, account, &data().store_key);
    let loot = stored.fitted();
    let kept = Kept {
        joined,
        loot: TimedLoot::default(),
        ids: BTreeMap::new(),
        told: BTreeMap::new(),
    };
    world.timed_loot.held.insert(session, kept);
    keep(world, session, loot.clone());
    // Its own entity shows the client's defaults: a state of its own goes now.
    let fresh = TimedLoot::default().fitted();
    let stations = [Station::Incubator, Station::Revealer];
    let changed = stations
        .into_iter()
        .filter(|&station| loot.of(station) != fresh.of(station));
    let frame: Vec<RawMessage> = changed
        .filter_map(|station| own_update(world, session, station))
        .collect();
    if !frame.is_empty() {
        world.deliver_frame(session, frame, Delivery::Reliable);
    }
    Some(loot)
}

/// `session`'s stations are now `loot`: a fresh entity id for each slot's item that is new
/// there; an influence or an Accelerite keeps it.
fn keep(world: &mut WorldHost, session: SessionId, loot: TimedLoot) {
    let ids = world.registry.entity_ids().clone();
    let Some(kept) = world.timed_loot.held.get_mut(&session) else {
        return;
    };
    for station in [Station::Incubator, Station::Revealer] {
        let (was, now) = (kept.loot.of(station), loot.of(station));
        for (at, slot) in now.slots.iter().enumerate() {
            let before = was.slots.get(at).and_then(Option::as_ref);
            let same = |slot: &TimerSlot| {
                before.is_some_and(|before| before.item == slot.item && before.data == slot.data)
            };
            match slot {
                Some(slot) if !same(slot) || !kept.ids.contains_key(&(station, at)) => {
                    kept.ids.insert((station, at), ids.next().0);
                }
                Some(_) => {}
                None => {
                    kept.ids.remove(&(station, at));
                }
            }
        }
    }
    kept.loot = loot;
}

/// The own update of `session`'s player's `station`: its 0x366 or 0x38C whole.
fn own_update(world: &WorldHost, session: SessionId, station: Station) -> Option<RawMessage> {
    let kept = world.timed_loot.held.get(&session)?;
    let entity = world.members.get(&session)?.entity.0;
    let items = &world.registry.content().items;
    let timers = kept.loot.of(station);
    let slots = timers.slots.iter().enumerate().map(|(at, slot)| {
        let id = kept.ids.get(&(station, at)).copied();
        slot_value(items, slot.as_ref().zip(id))
    });
    let slots = slots.collect::<Option<Vec<Val>>>()?;
    let (_, wire) = component(station);
    let mut delta = Delta::new(wire).ok()?;
    delta.set(0, Val::List(slots)).ok()?;
    delta.set(1, Val::Int(i64::from(timers.unlocked))).ok()?;
    let mut run = UpdateBuilder::new();
    run.push_delta(&delta);
    Some(protocol::entity_update(entity, &[run.bytes()]))
}

/// One slot's value: `{0: the item or null, 1: influenced, 2: {0: its start}}`.
fn slot_value(items: &ItemCatalog, filled: Option<(&TimerSlot, u64)>) -> Option<Val> {
    let start = |at: i64| Val::Obj(Obj::new().with(0, Val::I64(at)));
    let Some((slot, id)) = filled else {
        let empty = Obj::new().with(0, Val::Null).with(1, Val::Int(0));
        return Some(Val::Obj(empty.with(2, start(0))));
    };
    let item = Item {
        id: EntityId(id),
        prefab: slot.item.clone(),
        data: slot.data.clone(),
        locked: None,
        decay: Vec::new(),
    };
    let pointer = protocol::item_pointer(&item, None, items).ok()?;
    let filled = Obj::new()
        .with(0, pointer)
        .with(1, Val::Int(i64::from(slot.influenced)));
    Some(Val::Obj(filled.with(2, start(slot.start))))
}

/// Each tick at `now` (module docs): the stations of the players new here read, and each
/// station whose ready slots grew told so.
pub(crate) fn follow(world: &mut WorldHost, store: &mut Store, now: Instant) {
    let members = &world.members;
    let joined = |session: &SessionId| members.get(session).map(|member| member.joined);
    let held = &mut world.timed_loot.held;
    held.retain(|session, kept| joined(session) == Some(kept.joined));
    let new: Vec<SessionId> = (world.members.keys())
        .filter(|session| !held.contains_key(session))
        .copied()
        .collect();
    for session in new {
        load(world, store, session);
    }
    let now_ms = world.registry.wall_ms(now);
    let content = Arc::clone(world.registry.content());
    let mut told = Vec::new();
    for (session, kept) in &mut world.timed_loot.held {
        for station in [Station::Incubator, Station::Revealer] {
            let ready = kept.loot.of(station).ready_count(&content.items, now_ms);
            let was = kept.told.insert(station, ready).unwrap_or(0);
            if ready > was {
                told.push((*session, station, ready));
            }
        }
    }
    for (session, station, ready) in told {
        let Some(entity) = world.members.get(&session).map(|member| member.entity.0) else {
            continue;
        };
        let (index, _) = component(station);
        let count = Param::Int(i64::try_from(ready).unwrap_or(i64::MAX));
        let notice = net_event_message(entity, LOOT_READY, &[count], index);
        world.deliver_frame(session, vec![notice], Delivery::Reliable);
    }
}
