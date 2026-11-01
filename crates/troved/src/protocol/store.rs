//! The store (docs/showcase.md P6).
//!
//! The store's events travel on the player's component 0xA6 (field 4 = 83) and carry their data as
//! one text parameter holding a binfab object (OBSERVED, docs/research/showcase-store.md): an
//! `MTXMetadataBook` or an `MTXPurchaseUpdate`, built against its class in the component schema
//! (`crate::world::content::ClassPage` and the store's other answers beside it). A built player's
//! own update after a class switch or purchase is its class rebuilt by the builder
//! (`crate::world::game`, framed by `crate::world::host::class_switch_update`); content whose
//! players troved does not build gets none.

use trove_codec::RawMessage;

use super::events::{class_switch_reply, net_event_message};
use crate::world::net_event::{self, Param};

/// Field 4 of the store's events: the account and store component 0xA6 (OBSERVED, every store
/// event of S1).
pub const STORE_COMPONENT_ID: u32 = 83;

/// The ability bar component (s1-gameplay-messages section 12.3).
pub use trove_entity::wires::ABILITY_BAR as ABILITY_BAR_COMPONENT;

/// Field 4 of `OnGrantComplete`: the container of the granting item, the inventory 0x196
/// (OBSERVED for the class coin's grant; the reply repeats the request's field 4).
pub const GRANT_CONTAINER_ID: u32 = 203;

/// The one parameter of `OnGrantComplete`'s payload, a kind-1 value (OBSERVED: 2 for the class
/// coin's grant; its meaning UNKNOWN, INFERRED success).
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
/// 15:56:00). A store purchase has no item: troved names item 0 and component 0 (INFERRED,
/// capture shot D14).
#[must_use]
pub fn grant_complete(own: u64, item: i64, component: i64) -> RawMessage {
    item_rpc_reply(
        own,
        GRANT_CONTAINER_ID,
        item,
        crate::world::shop::ON_GRANT_COMPLETE,
        component,
        &[Param::Uint(GRANT_COMPLETE_STATUS)],
    )
}

/// The class events of a grant, to the player only, on its own entity with field 4 = 10:
/// `PlayInitSound(int class)`, `OnClassChangeComplete()`, `OnSubclassChangeComplete(int -1)`
/// (OBSERVED for the class coin's grant, S1 15:56:00; a switch's last is 0,
/// [`class_switch_reply`]).
#[must_use]
pub fn class_grant_reply(entity: u64, class: i64) -> Vec<RawMessage> {
    let mut reply = class_switch_reply(entity, class);
    if let Some(last) = reply.last_mut() {
        *last = net_event_message(
            entity,
            net_event::ON_SUBCLASS_CHANGE_COMPLETE,
            &[Param::Int(-1)],
            net_event::SET_CLASS_CONSTANT,
        );
    }
    reply
}
