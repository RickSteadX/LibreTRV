//! The NPC stores on the wire: the player's
//! purchase counts, 0xA6 f15, and the answer to a buy, `OnPurchaseCompleted`.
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
use libretrv_entity::{BuildError, Delta, Obj, Val};

use super::claims::delta_update;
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
/// offer's pending state (FACT, `FUN_140700140`; module docs).
#[must_use]
pub fn purchase_completed(own: u64, offer: u64, ok: bool) -> RawMessage {
    action_event(
        own,
        ON_PURCHASE_COMPLETED,
        &[Param::Uint(offer), Param::Uint(u64::from(ok))],
        MERCHANT_COMPONENT_ID,
    )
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
