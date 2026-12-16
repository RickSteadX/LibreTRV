//! The NPC stores on the wire: the player's
//! purchase counts, 0xA6 f15, the answer to a buy, `OnPurchaseCompleted`, and a store NPC's
//! activation and state.
//!
//! 0xA6 f15 is a string map of offer key to count, owner only (FACT, `FUN_1407be9d0`,
//! `FUN_1407bee10` and the 0xA6 visitor `FUN_1407bf840`), whose element is the unnamed class of
//! vtable `0x14110d880` that a store catalog's limits map (`NPCStoreCatalog` f1) holds too (FACT,
//! the schema). The hub entry shows that class's form in the Celestial's limits map: `{0: int}`,
//! the authority reading its int at +0x68 (OBSERVED form; FACT
//! `FUN_1406ff3a0`). trvd writes it only for an account with a count, so no other player's own
//! entity changes.

use std::collections::BTreeMap;

use libretrv_codec::RawMessage;
use libretrv_entity::{Body, BuildError, Delta, Obj, UpdateBuilder, Val, wires};

use super::claims::delta_update;
use super::entities::{object_activation, walk_slow};
use super::events::action_event;
use super::store::STORE_COMPONENT;
use crate::world::net_event::{
    MERCHANT_COMPONENT_ID, NPC_STORE_COMPONENT_ID, ON_PURCHASE_COMPLETED, Param,
};

/// 0xA6's field of the player's purchase counts (module docs).
pub const NPC_PURCHASES_FIELD: u64 = 15;

/// f15's map of `counts`, each by its offer key as `{0: count}` (module docs).
#[must_use]
pub fn npc_purchase_counts(counts: &BTreeMap<String, i64>) -> Val {
    let element = |count: i64| Val::Obj(Obj::new().with(0, Val::Int(count)));
    let entries = counts
        .iter()
        .map(|(key, count)| (key.clone(), element(*count)));
    Val::StrMap(entries.collect())
}

/// The own entity `own`'s update to its purchase counts `counts`: 0xA6 f15 whole.
///
/// # Errors
///
/// [`BuildError`] when the field does not fit the client's class, a bug here.
pub fn npc_purchases_update(
    own: u64,
    counts: &BTreeMap<String, i64>,
) -> Result<RawMessage, BuildError> {
    let mut delta = Delta::new(STORE_COMPONENT)?;
    delta.set(NPC_PURCHASES_FIELD, npc_purchase_counts(counts))?;
    Ok(delta_update(own, &delta))
}

/// `OnPurchaseCompleted {0: own, 1: (uint offer, bool ok), 4: 270}`: the store window ends the
/// offer's pending state (FACT, `FUN_140700140`; module docs), true written 1.
#[must_use]
pub fn purchase_completed(own: u64, offer: u64, ok: bool) -> RawMessage {
    purchase_answer(own, offer, u64::from(ok))
}

/// [`purchase_completed`] true as the official server wrote it, `02 02` (OBSERVED wg: 5 of 5
/// purchases of the trader ships' unkeyed offers, as every bool of that capture's net events).
#[must_use]
pub fn purchase_completed_official(own: u64, offer: u64) -> RawMessage {
    purchase_answer(own, offer, 2)
}

fn purchase_answer(own: u64, offer: u64, answer: u64) -> RawMessage {
    action_event(
        own,
        ON_PURCHASE_COMPLETED,
        &[Param::Uint(offer), Param::Uint(answer)],
        MERCHANT_COMPONENT_ID,
    )
}

/// A store NPC's brain states (FACT, `FUN_14074f530` and `FUN_14074de00`): 1 `idlewander` (an
/// `immobile`'s `idleimmobile`), and 7 `idleimmobile`, a wandering one's while its store is open.
pub const STORE_IDLE: i64 = 1;
/// See [`STORE_IDLE`].
pub const STORE_OPEN: i64 = 7;

/// `WORLD_ENTITY_UPDATE` of a store NPC's activation, in its spawn's frame: 0x58 f0 8, 0x26 f1 5,
/// for one that `walks` (the `wanderer` brain) the `npcmovement` slow at `slow` in 0x0E, then its
/// state [`STORE_IDLE`] on 0x21A, else on 0x76 (OBSERVED wg: the outpost and ship merchants' and the
/// Pinzo store's, the same for each brain, after the spawn in its frame; these bytes checked
/// offline against them, as [`store_state`]'s and the official `OnPurchaseCompleted`'s).
#[must_use]
pub fn store_activation(entity: u64, walks: bool, slow: f32) -> RawMessage {
    const FORMS: &str = "a store's activation is of the component schema";
    let mut locomotion = Delta::new(wires::LOCOMOTION).expect(FORMS);
    locomotion.set_observed(0, 0, Val::Int(8)).expect(FORMS);
    let mut ground = Body::new(wires::GROUND).expect(FORMS);
    ground.set(1, Val::Int(5)).expect(FORMS);
    let states = if walks {
        wires::WANDER_BEHAVIOUR
    } else {
        wires::BEHAVIOUR
    };
    let mut state = Delta::new(states).expect(FORMS);
    state.set_observed(0, 0, Val::Int(STORE_IDLE)).expect(FORMS);
    let mut run = UpdateBuilder::new();
    run.push_delta(&locomotion).push(&ground);
    if walks {
        run.push_delta(&walk_slow(Some(slow)));
    }
    run.push_delta(&state);
    object_activation(entity, run.bytes())
}

/// `WORLD_ENTITY_UPDATE` of a wandering store NPC's 0x21A state alone: [`STORE_OPEN`] after a
/// player's begin, [`STORE_IDLE`] after its `NotifyFinished` (OBSERVED gap-2-8 section 7.2, 9 of 9 store
/// sessions, 0.06 to 0.13 s after them).
#[must_use]
pub fn store_state(entity: u64, state: i64) -> RawMessage {
    let mut states = Delta::new(wires::WANDER_BEHAVIOUR).expect("0x21A is of the schema");
    (states.set_observed(0, 0, Val::Int(state))).expect("0x21A s0 f0 is observed");
    delta_update(entity, &states)
}

/// The NPC store component (FACT, index 268).
const NPC_STORE_COMPONENT: u64 = 0x218;

/// The store `store`'s event `name` on its 0x218: `OnDailyReset ()`, or `OnEventStarted` and
/// `OnEventEnded` with the event's name `event` (FACT, the authority's senders `FUN_1406fe100`
/// and `FUN_1406fded0`; OBSERVED `{0: store, 2: "OnDailyReset", 4: 268}`), no parameter when
/// `event` is empty.
#[must_use]
pub fn npc_store_event(store: u64, name: &str, event: &str) -> RawMessage {
    let params = [Param::Text(libretrv_codec::Secret::new(
        event.as_bytes().to_vec(),
    ))];
    let params: &[Param] = if event.is_empty() { &[] } else { &params };
    action_event(store, name, params, NPC_STORE_COMPONENT_ID)
}

/// The store `store`'s update to its catalogs `catalogs`: 0x218 s1 f0 whole, a list the client
/// reads afresh (FACT, the vector reader's whole form, encoding.md section 3.1).
///
/// # Errors
///
/// [`BuildError`] when the catalogs do not fit the client's class.
pub fn npc_store_catalogs_update(store: u64, catalogs: Vec<Val>) -> Result<RawMessage, BuildError> {
    let mut delta = Delta::new(NPC_STORE_COMPONENT)?;
    delta.set_in(1, 0, Val::List(catalogs))?;
    Ok(delta_update(store, &delta))
}
