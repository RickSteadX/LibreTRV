//! The store.
//!
//! The store's events travel on the player's component 0xA6 (field 4 = 83) and carry their data as
//! one text parameter holding a binfab object (OBSERVED, docs/research/showcase-store.md): an
//! `MTXMetadataBook` or an `MTXPurchaseUpdate`, built against its class in the component schema
//! (`crate::world::content::ClassPage` and the store's other answers beside it). A built player's
//! own update after a class switch or purchase is its class rebuilt by the builder
//! (`crate::world::game`, framed by `crate::world::host::class_switch_update`); content whose
//! players trvd does not build gets none. The player's wallet is the same component's fields 1
//! and 2, and what it owns of the store field 8 ([`wallet_body`]).

use std::collections::BTreeSet;

use libretrv_codec::RawMessage;
use libretrv_entity::{Body, BuildError, Obj, UpdateBuilder, Val};
use libretrv_store::Wallet;

use super::entities::entity_update;
use super::events::{class_switch_reply, net_event_message};
use crate::world::net_event::{self, Param};

/// Field 4 of the store's events: the account and store component 0xA6 (OBSERVED, every store
/// event of S1).
pub const STORE_COMPONENT_ID: u32 = 83;

/// The account and store component (FACT, the component schema: index 83).
pub const STORE_COMPONENT: u64 = 0xa6;

/// 0xA6 holding `wallet`: field 1 its cubits, field 2 its credits, both owner only, which the
/// store window reads (FACT, `FUN_140382fe0`); field 8 the entitlements `held`
/// ([`entitlements_body`]).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn wallet_body(wallet: &Wallet, held: &BTreeSet<String>) -> Result<Body, BuildError> {
    let mut body = if held.is_empty() {
        Body::new(STORE_COMPONENT)?
    } else {
        entitlements_body(held)?
    };
    body.set(1, Val::Int(wallet.cubits))?
        .set(2, Val::Int(wallet.credits))?;
    Ok(body)
}

/// The key of the product id `id` in 0xA6 field 8's map: its djb2 hash, `h = h * 33 + byte` from
/// 5381 in 32 bits (OBSERVED, the new-account capture of 2026-11-28 on 103-473: the keys of
/// `PLAYERCLASS_CANDYBARBARIAN`, `PLAYERCLASS_BOOMERANGER`, `DEAL_FREE_CLASS_COIN` and
/// `MOUNT_BALL_BUNDT`; the TRV checksum matched none of its keys).
#[must_use]
pub fn entitlement_key(id: &str) -> u64 {
    let hash = (id.bytes()).fold(5381u32, |h, byte| {
        h.wrapping_mul(33).wrapping_add(u32::from(byte))
    });
    u64::from(hash)
}

/// 0xA6 with field 8, the `CommerceEntitlementSet` the client finds an owned product's keys in,
/// holding `held` whole: each by its [`entitlement_key`], with one instance of count 1 and no time
/// window (OBSERVED form).
///
/// # Errors
///
/// As [`wallet_body`].
pub fn entitlements_body(held: &BTreeSet<String>) -> Result<Body, BuildError> {
    let instance = Val::Map(vec![(
        0,
        Val::Obj(Obj::new().with(0, Val::Int(0)).with(1, Val::Int(1))),
    )]);
    let entry = |id: &String| {
        let entry = Obj::new()
            .with(0, Val::Str(id.clone()))
            .with(3, instance.clone());
        (
            entitlement_key(id),
            Val::Obj(entry.with(5, Val::Bool(false))),
        )
    };
    let mut body = Body::new(STORE_COMPONENT)?;
    let set = Obj::new().with(0, Val::Map(held.iter().map(entry).collect()));
    body.set(8, Val::Obj(set))?;
    Ok(body)
}

/// The own entity `entity`'s update to its `wallet`, 0xA6 fields 1 and 2 (the form of S1's
/// update after a spend and at a login whose entry lacked them, OBSERVED).
///
/// # Errors
///
/// As [`wallet_body`].
pub fn wallet_update(entity: u64, wallet: &Wallet) -> Result<RawMessage, BuildError> {
    let mut run = UpdateBuilder::new();
    run.push(&wallet_body(wallet, &BTreeSet::new())?);
    Ok(entity_update(entity, &[run.bytes()]))
}

/// The own entity `entity`'s update to whether a flash deal is `live`, 0xA6 field 14, which plays
/// the store button's deal animation (FACT, `FUN_140351210`).
///
/// # Errors
///
/// As [`wallet_body`].
pub fn deal_update(entity: u64, live: bool) -> Result<RawMessage, BuildError> {
    let mut body = Body::new(STORE_COMPONENT)?;
    body.set(14, Val::Bool(live))?;
    let mut run = UpdateBuilder::new();
    run.push(&body);
    Ok(entity_update(entity, &[run.bytes()]))
}

/// `HandleMTXScheduledEvent ()`, on which an open store asks for its page again (FACT,
/// `LAB_1402a2e10`).
#[must_use]
pub fn scheduled_event(own: u64) -> RawMessage {
    let name = crate::world::shop::HANDLE_MTX_SCHEDULED_EVENT;
    net_event_message(own, name, &[], STORE_COMPONENT_ID)
}

/// Field 4 of the events of the own entity's 0xDA, its account bonuses (FACT, the component schema:
/// index 109).
pub const BONUS_COMPONENT_ID: u32 = 109;

/// `HandlePatronLevelChange (int level)` on the own entity's 0xDA (FACT, `FUN_14026e880`; that it
/// goes on the own entity INFERRED, 0xDA being one of its components): the player's Patron level
/// is now `level`.
#[must_use]
pub fn patron_level_change(own: u64, level: i64) -> RawMessage {
    let name = crate::world::shop::HANDLE_PATRON_LEVEL_CHANGE;
    net_event_message(own, name, &[Param::Int(level)], BONUS_COMPONENT_ID)
}

/// The ability bar component (s1-gameplay-messages section 12.3).
pub use libretrv_entity::wires::ABILITY_BAR as ABILITY_BAR_COMPONENT;

/// Field 4 of `OnGrantComplete`: the container of the granting item, the inventory 0x196
/// (OBSERVED for the class coin's grant; the reply repeats the request's field 4).
pub const GRANT_CONTAINER_ID: u32 = 203;

/// The one parameter of `OnGrantComplete`'s payload, a kind-1 value (OBSERVED: 2 for the class
/// coin's grant; its meaning UNKNOWN, INFERRED success). 0 shows `$UnlockFailed` (FACT,
/// `FUN_14023ed00`, `FUN_14028df30`).
pub const GRANT_COMPLETE_STATUS: u64 = 2;

/// A store event of the server, `{0: own, 1: (string blob), 2: name, 4: 83}` (OBSERVED form of
/// `HandleProductBookResponse`, `HandlePaymentMethods` and `HandlePurchaseUpdate`).
#[must_use]
pub fn store_event(own: u64, name: &str, blob: Vec<u8>) -> RawMessage {
    net_event_message(own, name, &[Param::text(blob)], STORE_COMPONENT_ID)
}

/// `HandleProductBookResponse(book)`, the answer to `RequestProductList` (OBSERVED: 57 of 57
/// requests of S1 answered, a median of 111 ms later).
#[must_use]
pub fn product_book_response(own: u64, book: Vec<u8>) -> RawMessage {
    store_event(own, crate::world::shop::HANDLE_PRODUCT_BOOK_RESPONSE, book)
}

/// `HandleDealsExpirations(expirations)`, which comes before the Deals tab's book in its frame
/// (OBSERVED, 12 of 12).
#[must_use]
pub fn deals_expirations(own: u64, expirations: Vec<u8>) -> RawMessage {
    store_event(
        own,
        crate::world::shop::HANDLE_DEALS_EXPIRATIONS,
        expirations,
    )
}

/// `HandlePaymentMethods(3e 2e 00 08 1e)`, the answer to `RequestPaymentMethods` (OBSERVED: all
/// six answers of S1 carried these five bytes).
#[must_use]
pub fn payment_methods(own: u64) -> RawMessage {
    store_event(
        own,
        crate::world::shop::HANDLE_PAYMENT_METHODS,
        crate::world::content::PAYMENT_METHODS.to_vec(),
    )
}

/// `HandlePurchaseUpdate(update)`, the answer to `RequestPurchase` (OBSERVED, 5 of 5 in S1).
#[must_use]
pub fn purchase_update(own: u64, update: Vec<u8>) -> RawMessage {
    store_event(own, crate::world::shop::HANDLE_PURCHASE_UPDATE, update)
}

/// `ReceiveItemRPC {0: own, 1: (i64 item, string rpc, int component, string payload·00), 4:
/// container}` with the payload `params`: the answer to an RPC of an item in `container`, named
/// with the request's item and component (OBSERVED: the class coin's `OnGrantComplete` and the
/// dragon souls' `OnConsumed`, each with the request's field 4).
#[must_use]
pub fn item_rpc_reply(
    own: u64,
    container: u32,
    item: i64,
    rpc: &str,
    component: i64,
    params: &[Param],
) -> RawMessage {
    let mut payload = net_event::encode_params(params);
    payload.push(0x00);
    net_event_message(
        own,
        crate::world::shop::RECEIVE_ITEM_RPC,
        &[
            Param::Int64(item),
            Param::text(rpc),
            Param::Int(component),
            Param::text(payload),
        ],
        container,
    )
}

/// `OnGrantComplete (uint 2)` ([`item_rpc_reply`]): what the class coin's grant got (OBSERVED, S1
/// 15:56:00), `(uint 0)` when not `done`. A store purchase has no item: trvd names item 0 and
/// component 0 (INFERRED, capture shot D14).
#[must_use]
pub fn grant_complete(own: u64, item: i64, component: i64, done: bool) -> RawMessage {
    item_rpc_reply(
        own,
        GRANT_CONTAINER_ID,
        item,
        crate::world::shop::ON_GRANT_COMPLETE,
        component,
        &[Param::Uint(if done { GRANT_COMPLETE_STATUS } else { 0 })],
    )
}

/// `OnProductLoaded (product)` on the unlocker `item`'s component 310 ([`item_rpc_reply`]), the
/// `MTXProduct` its window shows (OBSERVED, the mana unlocker's, 0.1 s after its use).
#[must_use]
pub fn product_loaded(own: u64, item: i64, product: Vec<u8>) -> RawMessage {
    item_rpc_reply(
        own,
        GRANT_CONTAINER_ID,
        item,
        crate::world::shop::ON_PRODUCT_LOADED,
        net_event::UNLOCKER_COMPONENT_ID.into(),
        &[Param::text(product)],
    )
}

/// The class events of a grant, to the player only, on its own entity with field 4 = 10:
/// `PlayInitSound(int class)`, `OnClassChangeComplete()`, `OnSubclassChangeComplete(int
/// subclass)`, the class's subclass, -1 for a class just owned (OBSERVED -1 for the class coin's
/// grant, S1 15:56:00; [`class_switch_reply`]).
#[must_use]
pub fn class_grant_reply(entity: u64, class: i64, subclass: i64) -> Vec<RawMessage> {
    class_switch_reply(entity, class, subclass)
}

#[cfg(test)]
mod tests {
    use libretrv_entity::{Body, Val};

    use super::*;

    /// The keys of 0xA6 field 8's map in `body`.
    fn keys(body: &Body) -> Vec<u64> {
        let Some(Val::Obj(set)) = body.get(0, 8) else {
            panic!("field 8");
        };
        let Some(Val::Map(held)) = set.get(0, 0) else {
            panic!("the entitlement map");
        };
        held.iter().map(|(key, _)| *key).collect()
    }

    #[test]
    fn entitlements_are_keyed_by_the_djb2_of_their_product_id() {
        let held = ["PLAYERCLASS_CANDYBARBARIAN", "DEAL_FREE_CLASS_COIN"];
        let held = held.map(str::to_owned).into_iter().collect();
        let body = entitlements_body(&held).unwrap();
        // The na capture's keys (OBSERVED).
        assert_eq!(keys(&body), [819_545_401, 1_677_962_936]);
        assert_eq!(entitlement_key("MOUNT_BALL_BUNDT"), 3_019_398_894);
    }
}
