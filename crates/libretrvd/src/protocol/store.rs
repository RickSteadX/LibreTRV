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

/// The key of the product id `id` in 0xA6 field 8's map: the TRV checksum of its bytes, which the
/// client looks an owned product up by (FACT: the store's ownership test `FUN_1407be770` finds each
/// of a product's f8 and f14 keys through `FUN_1407d2cf0`, which hashes the id with
/// `FUN_140533ae0` and finds that key in the map as read; the 103-473 exe's lookup calls the same
/// hash). The official server keyed the map by the id's djb2 (OBSERVED, the new-account capture of
/// 2026-11-28: 4 of 4 keys), which that lookup never finds. On the rig (2026-12-03), under djb2 a
/// class bought showed Owned in its session alone (the client's own record of the purchase) and
/// its price again after a relog; under this checksum the owned Knight, a bought class and a
/// pack's buy-once key showed Owned after a relog.
#[must_use]
pub fn entitlement_key(id: &str) -> u64 {
    u64::from(libretrv_content::trv_hash(id.as_bytes()))
}

/// 0xA6 with field 8, the `CommerceEntitlementSet` the client finds an owned product's keys in,
/// holding `held` whole: each by its [`entitlement_key`], with one instance of count 1 and no time
/// window (OBSERVED form).
///
/// # Errors
///
/// As [`wallet_body`].
pub fn entitlements_body(held: &BTreeSet<String>) -> Result<Body, BuildError> {
    let mut body = Body::new(STORE_COMPONENT)?;
    body.set(8, entitlement_set(held))?;
    Ok(body)
}

/// 0xA6 field 12, the client's second `CommerceEntitlementSet`, whose keys its ownership test finds
/// as f8's (FACT `FUN_1407be770`): the entitlements a purchase gave that are not yet in f8. The
/// official server put a deal's key there in the frame of its `HandlePurchaseUpdate`, then in f8 a
/// second or three later with f12 emptied (OBSERVED, na: the free class coin and Ball Bundt deals).
pub const PENDING_ENTITLEMENTS_FIELD: u64 = 12;

/// A `CommerceEntitlementSet` holding `held` whole: each by its [`entitlement_key`], with one
/// instance of count 1 and no time window (OBSERVED form).
fn entitlement_set(held: &BTreeSet<String>) -> Val {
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
    Val::Obj(Obj::new().with(0, Val::Map(held.iter().map(entry).collect())))
}

/// Sets 0xA6 `body`'s pending entitlements, field 12, to `pending` whole
/// ([`PENDING_ENTITLEMENTS_FIELD`]).
///
/// # Errors
///
/// As [`wallet_body`].
pub fn set_pending(body: &mut Body, pending: &BTreeSet<String>) -> Result<(), BuildError> {
    body.set(PENDING_ENTITLEMENTS_FIELD, entitlement_set(pending))?;
    Ok(())
}

/// The own entity `entity`'s update that settles a purchase's pending entitlements: 0xA6 f8 whole
/// as `held`, f12 emptied ([`PENDING_ENTITLEMENTS_FIELD`]).
///
/// # Errors
///
/// As [`wallet_body`].
pub fn entitlements_settled(
    entity: u64,
    held: &BTreeSet<String>,
) -> Result<RawMessage, BuildError> {
    let mut body = entitlements_body(held)?;
    set_pending(&mut body, &BTreeSet::new())?;
    let mut run = UpdateBuilder::new();
    run.push(&body);
    Ok(entity_update(entity, &[run.bytes()]))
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

/// 0xA6 field 11, the player's referrals counted, which the Refer-A-Friend badge's check reads
/// (FACT, "{0}/{1} referrals", `FUN_14060e670`, `FUN_14060a130`).
pub const REFERRALS_FIELD: u64 = 11;

/// The own entity `entity`'s update to its referrals counted, 0xA6 field 11
/// ([`REFERRALS_FIELD`]).
///
/// # Errors
///
/// As [`wallet_body`].
pub fn referrals_update(entity: u64, count: u32) -> Result<RawMessage, BuildError> {
    let mut body = Body::new(STORE_COMPONENT)?;
    body.set(REFERRALS_FIELD, Val::Int(i64::from(count)))?;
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

/// The Chaos Factor and account bonuses component (FACT, the component schema: index 109,
/// [`BONUS_COMPONENT_ID`]).
pub const CHAOS_FACTOR_COMPONENT: u64 = 0xda;

/// The Chaos Factor's notice after a reward with more left today, `{0}` the rewards left (FACT
/// key, "Chaos Factor reward granted!\nYou have {0} rewards remaining today.").
pub const CHAOS_FACTOR_NAG: &str = "$ChaosFactorGrantNag";
/// The Chaos Factor's notice after the day's last reward (FACT key; OBSERVED aw 1, at a lair's
/// clear).
pub const CHAOS_FACTOR_FINAL: &str = "$ChaosFactorGrantFinal";

/// 0xDA's fields 1 and 4 of `shown`: the own entity's Chaos Factor base and its bonus, both owner
/// only (FACT `FUN_140665dc0`, flags 0x102 and 0x82).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn chaos_factor_body(
    shown: crate::world::content::ChaosFactorShown,
) -> Result<Body, BuildError> {
    let mut body = Body::new(CHAOS_FACTOR_COMPONENT)?;
    body.set(1, Val::Int(shown.base))?
        .set(4, Val::Int(shown.bonus))?;
    Ok(body)
}

/// `$ChaosCoinUsedFormat`, "Your Chaos Factor has increased to {0}!" (FACT key, ui.binfab).
pub const CHAOS_COIN_USED: &str = "$ChaosCoinUsedFormat";

/// `OnConsumed ()` on the Chaos Coin component of `item`, a coin in `container` used up by the own
/// entity `own` ([`item_rpc_reply`]; INFERRED: the dragon soul's answer on the coin's component,
/// whose `OnConsumed` takes nothing, docs/research/protocol-map/net-events.md).
#[must_use]
pub fn chaos_coin_consumed(own: u64, container: u32, item: i64) -> RawMessage {
    let component = net_event::CHAOS_COIN_COMPONENT_ID.into();
    item_rpc_reply(own, container, item, net_event::ON_CONSUMED, component, &[])
}

/// The Chaos Factor's notice after a reward with `left` more today: `WORLD_LOC_NOTIFICATION
/// {1: key, 3: -65536}`, the nag's with `{4: [left]}` (OBSERVED the final's form, aw 1; INFERRED
/// the nag's argument in field 4, as the club notices carry theirs).
#[must_use]
pub fn chaos_factor_notice(left: u32) -> RawMessage {
    use libretrv_codec::Message;
    use libretrv_codec::generated::exe_103_457 as wire;
    let (key, args) = match left {
        0 => (CHAOS_FACTOR_FINAL, None),
        left => (CHAOS_FACTOR_NAG, Some(vec![left.to_string()])),
    };
    wire::WorldLocNotification {
        key: key.to_owned(),
        unknown_3: Some(super::SYSTEM_LINE_KIND),
        unknown_4: args,
        ..wire::WorldLocNotification::default()
    }
    .to_raw()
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

    /// The keys are the ids' TRV checksums, which the client finds an owned product by, not
    /// the djb2 the official server sent.
    #[test]
    fn entitlements_are_keyed_by_the_checksum_the_client_looks_up() {
        let held = ["PLAYERCLASS_CANDYBARBARIAN", "PLAYERCLASS_KNIGHT"];
        let held = held.map(str::to_owned).into_iter().collect();
        let body = entitlements_body(&held).unwrap();
        assert_eq!(keys(&body), [2_128_946_189, 880_211_250]);
        // The na capture's key of the free class coin deal (OBSERVED), djb2.
        assert_ne!(entitlement_key("DEAL_FREE_CLASS_COIN"), 819_545_401);
    }
}
