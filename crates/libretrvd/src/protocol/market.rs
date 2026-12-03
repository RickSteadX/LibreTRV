//! The Marketplace on the wire. The official market ran outside the world server, so the exe
//! holds the client's side only: what it sends on its own 0x290 (f4 328), and what it reads back
//! (FACT, its senders and readers).
//!
//! - A search is answered by `WORLD_MARKET_LISTINGS` ([`market_listings`]), the records written by
//!   hand as the client's reader takes them.
//! - The own 0x290 f0 holds the seller's 36 listing slots ([`own_listings`]); f1 and f3 hold the
//!   saved filters, echoed as they came ([`filter_echo`]).
//! - Every other request is answered by an `On<Request>Success` or `On<Request>Failure` net event
//!   echoing its request id ([`market_success`], [`market_failure`], [`listing_details`]); a seller
//!   is told of a sale by [`listing_purchased`].
//! - A search's filter is read by [`search_filter`].

use libretrv_codec::wire::{put_varint, zigzag_encode};
use libretrv_codec::{Message, RawMessage, Secret};
use libretrv_entity::{BuildError, Delta, Obj, ObjectView, Val};
use libretrv_store::market::{LISTING_SLOTS, Listing, ListingState};

use super::claims::delta_update;
use super::events::net_event_message;
use super::inventory::timepoint;
use super::wire;
use crate::world::net_event::{
    ADD_LISTING, CANCEL_LISTING, CLAIM_EXPIRED_LISTING, CLAIM_LISTING, GET_LISTINGS,
    LISTING_PURCHASED, MARKET_COMPONENT_ID, PURCHASE_LISTING, Param,
};

/// The own entity's Marketplace (FACT, component 0x290, index 328).
const MARKET_COMPONENT: u64 = 0x290;

/// The own 0x290 field of the saved search filter (FACT, `SetDefaultSearchFilters` stores into it).
pub const SEARCH_FILTERS_FIELD: u64 = 1;

/// The own 0x290 field of the saved sell filter (FACT, `SetDefaultSellFilters` stores into it).
pub const SELL_FILTERS_FIELD: u64 = 3;

/// "$Marketplace_GeneralFailure" (FACT, `FUN_1402eb890`: codes 1, 2 and any it does not name).
pub const MARKET_GENERAL_FAILURE: i32 = 1;

/// "$Marketplace_ServerUnavailable" (FACT, codes 5 and 12), trvd's answer to a store error.
pub const MARKET_SERVER_UNAVAILABLE: i32 = 12;

/// The search filter's class, `class_14054a0f0` (FACT, the 0x290 f1 object).
const SEARCH_FILTER_CLASS: &str = "class_14054a0f0";

/// The sell filter's class, `class_14054a580` `{0: string currency}` (FACT, the 0x290 f3 object).
const SELL_FILTER_CLASS: &str = "class_14054a580";

/// The answer to search `request` of the player whose account value is `account` (the value
/// trvd puts in `WORLD_PERMISSION_STATE` f0, which the client checks against its player's +0x530
/// and drops a mismatch on): `records`, and `collected`, the filter's f0, which the client applies
/// itself (FACT, the handler `FUN_140203740`). f0 and f3 are left out when 0, as the official
/// answers left f0 (OBSERVED).
#[must_use]
pub fn market_listings(
    request: i64,
    account: i64,
    records: &[Listing],
    collected: i32,
) -> RawMessage {
    let tallied = crate::telemetry::lists::List::MarketListings;
    crate::telemetry::lists::listed(tallied, records.len(), None);
    // FACT, the reader `FUN_14054a8d0`: a u32 LE count, then per record the quantity and the
    // total price as zigzag varints, and the listing id, the item path and the currency path, each
    // with a varint length. The schema's MarketRecords gives a u8 length, wrong above 127 bytes.
    let mut blob = u32::try_from(records.len())
        .unwrap_or(u32::MAX)
        .to_le_bytes()
        .to_vec();
    for record in records {
        put_varint(&mut blob, zigzag_encode(record.count.into()));
        put_varint(&mut blob, zigzag_encode(record.price));
        for text in [&record.id, &record.prefab, &record.currency] {
            put_varint(&mut blob, text.len() as u64);
            blob.extend_from_slice(text.as_bytes());
        }
    }
    wire::WorldMarketListings {
        unknown_0: (request != 0).then_some(request),
        account_id: Some(account),
        listings: blob.into(),
        unknown_3: (collected != 0).then_some(collected),
        ..wire::WorldMarketListings::default()
    }
    .to_raw()
}

/// The own 0x290 f0 of a seller holding `listings` at Unix ms `now`: 36 elements of
/// `class_1405fe180` (FACT, the ctor sizes it so), the first `open_slots` unlocked (f7 false),
/// the rest at the client's defaults, locked.
///
/// A listing sits in its slot so: f0 its id, f1 the item, f2 the count, f3 the
/// currency, f4 the price, f5 open and not expired (the client sends a cancel only then), f6 sold,
/// f8 its end as a `timepoint` in Unix seconds, f9 expired or revoked (the client claims it
/// back only then), f11 what a sale owes (the price less the cut plus the fee), −1 otherwise.
/// A slot holding a listing is always unlocked, past `open_slots` too, so that a seller whose
/// slots were cut keeps its listings in reach (ours).
#[must_use]
pub fn own_listings(open_slots: u32, listings: &[Listing], now: i64) -> Val {
    let mut slots: Vec<Obj> = (0..LISTING_SLOTS)
        .map(|slot| {
            let unlocked = Obj::new().with(7, Val::Bool(false));
            if slot < open_slots {
                unlocked
            } else {
                Obj::new()
            }
        })
        .collect();
    for listing in listings {
        let Some(slot) = slots.get_mut(listing.slot as usize) else {
            continue;
        };
        let expired = listing.expired(now);
        let sold = listing.state == ListingState::Sold;
        let open = listing.state == ListingState::Open;
        let mut element = Obj::new()
            .with(0, Val::Str(listing.id.clone()))
            .with(1, Val::Str(listing.prefab.clone()))
            .with(2, Val::Int(listing.count.into()))
            .with(3, Val::Str(listing.currency.clone()))
            .with(4, Val::Int(listing.price))
            .with(5, Val::Bool(open && !expired))
            .with(6, Val::Bool(sold))
            .with(7, Val::Bool(false))
            .with(8, timepoint(listing.ends_at.div_euclid(1000).max(0) as u64))
            .with(
                9,
                Val::Bool(expired || listing.state == ListingState::Revoked),
            );
        if sold {
            element = element.with(11, Val::Int(listing.owed));
        }
        *slot = element;
    }
    Val::List(slots.into_iter().map(Val::Obj).collect())
}

/// The own entity `own`'s update of its 0x290 field `field` to `value` whole: f0 the listings
/// ([`own_listings`]), f1 or f3 a filter ([`filter_echo`]).
///
/// # Errors
///
/// [`BuildError`] when the value does not fit the field, a bug here.
pub fn market_update(own: u64, field: u64, value: Val) -> Result<RawMessage, BuildError> {
    let mut delta = Delta::new(MARKET_COMPONENT)?;
    delta.set(field, value)?;
    Ok(delta_update(own, &delta))
}

/// The own entity `own`'s 0x290 at its entry: `slots` in f0 ([`own_listings`]) and f2 true. The
/// official server sent `{f2: true}` at every entry (OBSERVED: 5 of 5 na and 6 aw entries, the own
/// entity's first update after `WORLD_LOCAL_PLAYER_LOADED`). Its only reader is the component's
/// after-read slot (FACT `FUN_140206fd0`): with f2 true it tells `$Marketplace_ItemSoldLogin`
/// once, when a slot holds a sale (`FUN_1402064e0`); the window's opening reads it not. Sent with
/// f0, the slots are there when it reads them.
///
/// # Errors
///
/// [`BuildError`] when the slots do not fit f0, a bug here.
pub fn market_at_entry(own: u64, slots: Val) -> Result<RawMessage, BuildError> {
    let mut delta = Delta::new(MARKET_COMPONENT)?;
    delta.set(0, slots)?;
    delta.set(2, Val::Bool(true))?;
    Ok(delta_update(own, &delta))
}

/// What trvd reads of a search's filter, `class_14054a0f0` (FACT, its ctor `FUN_14054a0f0`; the
/// price sorting f5 and the unknown f4 and f6 are not read).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchFilter {
    /// f0, the collected-state filter: 0 any, 1 not collected, 2 collected, which the answer
    /// echoes for the client to apply.
    pub collected: i32,
    /// f1, the Item Type chosen, a value of `prefabs/auction/category`; empty for any.
    pub category: String,
    /// f2, the currency's item path; empty for any.
    pub currency: String,
    /// f3, the Item Name typed; empty for none.
    pub text: String,
    /// f8, the item paths the client found for the typed text; empty for any when no text was
    /// typed, and for none when the text matched no item.
    pub items: Vec<String>,
}

/// The filter of a `GetListingsInternal`, `filter` the binfab its text parameter holds; `None`
/// when its grammar does not read (a field of another type reads as its default).
#[must_use]
pub fn search_filter(filter: &[u8]) -> Option<SearchFilter> {
    let view = ObjectView::parse(SEARCH_FILTER_CLASS, filter).ok()?;
    let text = |num| match view.get(0, num) {
        Some(Val::Str(text)) => text,
        _ => String::new(),
    };
    let collected = match view.get(0, 0) {
        Some(Val::Int(state)) => i32::try_from(state).unwrap_or_default(),
        _ => 0,
    };
    let items = match view.get(0, 8) {
        Some(Val::List(items)) => items
            .into_iter()
            .filter_map(|item| match item {
                Val::Str(item) => Some(item),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    Some(SearchFilter {
        collected,
        category: text(1),
        currency: text(2),
        text: text(3),
        items,
    })
}

/// The 0x290 value of a `SetDefaultSearchFilters` (`field` [`SEARCH_FILTERS_FIELD`]) or a
/// `SetDefaultSellFilters` ([`SELL_FILTERS_FIELD`]) whose text parameter holds `filter`: the object
/// as it came, for [`market_update`] (OBSERVED, the official server answered every search
/// filter with an f1 delta); `None` for another field, or an object that does not read whole.
#[must_use]
pub fn filter_echo(field: u64, filter: &[u8]) -> Option<Val> {
    let class = match field {
        SEARCH_FILTERS_FIELD => SEARCH_FILTER_CLASS,
        SELL_FILTERS_FIELD => SELL_FILTER_CLASS,
        _ => return None,
    };
    let view = ObjectView::parse(class, filter).ok()?;
    if !view.notes().is_empty() {
        return None;
    }
    view.to_obj().map(Val::Obj)
}

/// A Marketplace request that is answered by a net event of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarketRequest {
    /// `AddListingInternal`.
    AddListing,
    /// `PurchaseListingInternal`.
    Purchase,
    /// `CancelListingInternal`.
    Cancel,
    /// `ClaimListingInternal`.
    Claim,
    /// `ClaimExpiredListingInternal`.
    ClaimExpired,
    /// `GetListingsInternal`, which only a failure answers by event.
    GetListings,
}

impl MarketRequest {
    /// The request an event named `name` makes, if it is one.
    #[must_use]
    pub fn of(name: &str) -> Option<Self> {
        Some(match name {
            ADD_LISTING => Self::AddListing,
            PURCHASE_LISTING => Self::Purchase,
            CANCEL_LISTING => Self::Cancel,
            CLAIM_LISTING => Self::Claim,
            CLAIM_EXPIRED_LISTING => Self::ClaimExpired,
            GET_LISTINGS => Self::GetListings,
            _ => return None,
        })
    }

    /// The name of its failure's event.
    #[must_use]
    pub const fn failure(self) -> &'static str {
        match self {
            Self::AddListing => "OnAddListingFailure",
            Self::Purchase => "OnPurchaseListingFailure",
            Self::Cancel => "OnCancelListingFailure",
            Self::Claim => "OnClaimListingFailure",
            Self::ClaimExpired => "OnClaimExpiredListingFailure",
            Self::GetListings => "OnGetListingsFailure",
        }
    }
}

/// A Marketplace request done, with what its success echoes (the client's callbacks read the
/// request id, and the amount of a claim; the strings are trvd's reading of the readers' kinds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarketAnswer<'a> {
    /// `OnAddListingSuccess (req, string listing id, string item)`.
    Listed {
        /// The new listing's id.
        id: &'a str,
        /// The item listed.
        item: &'a str,
    },
    /// `OnPurchaseListingSuccess (req, string id, string currency, int price, string item, int
    /// quantity)`: the purchase's own parameters.
    Bought {
        /// The listing's id.
        id: &'a str,
        /// The currency paid.
        currency: &'a str,
        /// The price paid.
        price: i64,
        /// The item bought.
        item: &'a str,
        /// How many.
        count: u32,
    },
    /// `OnCancelListingSuccess (req, string id)`.
    Cancelled {
        /// The listing's id.
        id: &'a str,
    },
    /// `OnClaimListingSuccess (req, string id, int amount)`.
    Claimed {
        /// The listing's id.
        id: &'a str,
        /// The amount paid out, which the client takes off the slot's f11.
        amount: i64,
    },
    /// `OnClaimExpiredListingSuccess (req, string id)`.
    Reclaimed {
        /// The listing's id.
        id: &'a str,
    },
}

/// The own entity `own`'s answer to request `request` done (FACT, the readers `FUN_1407bd6e0`,
/// `FUN_1402043d0`, `FUN_140203f20` and `FUN_140204040`).
#[must_use]
pub fn market_success(own: u64, request: i64, answer: &MarketAnswer<'_>) -> RawMessage {
    let mut params = vec![Param::Int64(request)];
    let name = match *answer {
        MarketAnswer::Listed { id, item } => {
            params.extend([text(id), text(item)]);
            "OnAddListingSuccess"
        }
        MarketAnswer::Bought {
            id,
            currency,
            price,
            item,
            count,
        } => {
            params.extend([text(id), text(currency), Param::Int(price), text(item)]);
            params.push(Param::Int(count.into()));
            "OnPurchaseListingSuccess"
        }
        MarketAnswer::Cancelled { id } => {
            params.push(text(id));
            "OnCancelListingSuccess"
        }
        MarketAnswer::Claimed { id, amount } => {
            params.extend([text(id), Param::Int(amount)]);
            "OnClaimListingSuccess"
        }
        MarketAnswer::Reclaimed { id } => {
            params.push(text(id));
            "OnClaimExpiredListingSuccess"
        }
    };
    net_event_message(own, name, &params, MARKET_COMPONENT_ID)
}

/// The own entity `own`'s answer to `kind`'s request `request` refused with `code`,
/// in the reader's layout (FACT): `(req, int code)` for a search, `(req, int code, string, string,
/// int)` for a purchase (`FUN_140204710`), `(req, int code, string)` for the rest
/// (`FUN_140204620`), the texts empty (the client shows the code's own text).
#[must_use]
pub fn market_failure(own: u64, kind: MarketRequest, request: i64, code: i32) -> RawMessage {
    let mut params = vec![Param::Int64(request), Param::Int(code.into())];
    match kind {
        MarketRequest::GetListings => {}
        MarketRequest::Purchase => params.extend([text(""), text(""), Param::Int(0)]),
        _ => params.push(text("")),
    }
    net_event_message(own, kind.failure(), &params, MARKET_COMPONENT_ID)
}

/// The sell tab's price comparison for `item` in `currency`, answering request `request`: the
/// lowest, mean and highest unit price of `prices` and the listings they come from, `count`, all 0
/// when none (FACT, the reader `FUN_1402044d0`: `(req, string, string, float, float, float,
/// int, bool)`, the bool false).
#[must_use]
pub fn listing_details(
    own: u64,
    request: i64,
    (item, currency): (&str, &str),
    [low, mean, high]: [f32; 3],
    count: u32,
) -> RawMessage {
    let params = [
        Param::Int64(request),
        text(item),
        text(currency),
        Param::F32(low),
        Param::F32(mean),
        Param::F32(high),
        Param::Int(count.into()),
        Param::Uint(0),
    ];
    let name = "OnGetSpecificListingDetailsSuccess";
    net_event_message(own, name, &params, MARKET_COMPONENT_ID)
}

/// `OnListingPurchased (id)` to the seller `own`: its client marks the slot sold, works out f11
/// itself and shows "$Marketplace_ItemSold" (FACT, `FUN_140206340`).
#[must_use]
pub fn listing_purchased(own: u64, id: &str) -> RawMessage {
    net_event_message(own, LISTING_PURCHASED, &[text(id)], MARKET_COMPONENT_ID)
}

fn text(text: &str) -> Param {
    Param::Text(Secret::new(text.as_bytes().to_vec()))
}

#[cfg(test)]
mod tests {
    use libretrv_codec::wire::Reader;
    use libretrv_entity::{Body, ComponentView, ObjectBuilder};
    use libretrv_store::AccountId;

    use super::*;
    use crate::world::net_event::parse_params;

    fn listing(slot: u32, prefab: &str, state: ListingState) -> Listing {
        Listing {
            id: format!("0000000{slot}-0000-1000-8000-000000000000"),
            seller: AccountId(7),
            slot,
            prefab: prefab.to_owned(),
            count: slot + 1,
            data: None,
            currency: "item/crafting/flux".to_owned(),
            price: 1_000 * i64::from(slot + 1),
            fee: 25,
            listed_at: 0,
            ends_at: 604_800_000,
            state,
            buyer: None,
            sold_at: None,
            owed: if state == ListingState::Sold { 925 } else { 0 },
        }
    }

    /// The client's reader `FUN_14054a8d0`: a u32 LE count, then each record's zigzag quantity
    /// and price and three strings with varint lengths, to the blob's end.
    fn client_records(blob: &[u8]) -> Vec<(i64, i64, [String; 3])> {
        let mut reader = Reader::new(blob);
        let count = reader.read_u32_le().unwrap();
        let mut records = Vec::new();
        for _ in 0..count {
            let qty = reader.read_zigzag().unwrap();
            let price = reader.read_zigzag().unwrap();
            let mut text = || {
                let len = usize::try_from(reader.read_varint().unwrap()).unwrap();
                String::from_utf8(reader.read_slice(len).unwrap().to_vec()).unwrap()
            };
            records.push((qty, price, [text(), text(), text()]));
        }
        assert!(reader.is_empty(), "the blob ends with its records");
        records
    }

    #[test]
    fn the_market_answer_parses_as_the_client_reads_it() {
        // A search's answer: three records, one with an item path past 127 bytes.
        let long = format!("item/{}", "a".repeat(140));
        let records = [
            listing(0, "item/crafting/goldenkey", ListingState::Open),
            listing(1, &long, ListingState::Open),
            listing(2, "item/consumable/credits250", ListingState::Open),
        ];
        let raw = market_listings(4, 12_345_678_901, &records, 2);
        let answer = wire::WorldMarketListings::from_raw(&raw).unwrap();
        assert_eq!(
            (answer.unknown_0, answer.account_id, answer.unknown_3),
            (Some(4), Some(12_345_678_901), Some(2))
        );
        assert_eq!(answer.unknown_4, None);
        let read = client_records(&answer.listings);
        let want: Vec<_> = records
            .iter()
            .map(|r| {
                let texts = [r.id.clone(), r.prefab.clone(), r.currency.clone()];
                (i64::from(r.count), r.price, texts)
            })
            .collect();
        assert_eq!(read, want);
        let empty = market_listings(0, 1, &[], 0);
        let empty = wire::WorldMarketListings::from_raw(&empty).unwrap();
        assert_eq!((empty.unknown_0, empty.unknown_3), (None, None));
        assert_eq!(empty.listings, [0_u8; 4].as_slice());

        // The own slots: 36, the first 12 unlocked; a sold listing owes, an expired one is
        // claimable and not cancellable.
        let mine = [
            listing(0, "item/crafting/goldenkey", ListingState::Open),
            listing(3, "item/crafting/goldenkey", ListingState::Sold),
        ];
        for (now, expired) in [(1_000, false), (604_800_000, true)] {
            let mut body = Body::new(MARKET_COMPONENT).unwrap();
            body.set(0, own_listings(12, &mine, now)).unwrap();
            let body = body.encode();
            let view = ComponentView::parse(MARKET_COMPONENT, &body).unwrap();
            assert!(view.notes().is_empty(), "{:?}", view.notes());
            let Some(Val::List(slots)) = view.get(0, 0) else {
                panic!("f0 a list");
            };
            assert_eq!(slots.len(), 36);
            let field = |slot: usize, num| match &slots[slot] {
                Val::Obj(obj) => obj.get(0, num).cloned(),
                other => panic!("an object: {other:?}"),
            };
            let locked: Vec<bool> = (0..36)
                .map(|slot| field(slot, 7) != Some(Val::Bool(false)))
                .collect();
            assert_eq!(locked, [[false; 12].as_slice(), &[true; 24]].concat());
            assert_eq!(field(0, 0), Some(Val::Str(mine[0].id.clone())));
            assert_eq!(field(0, 5), Some(Val::Bool(!expired)));
            assert_eq!(field(0, 9), Some(Val::Bool(expired)));
            let end = Val::Obj(Obj::new().with(0, Val::I64(604_800)));
            assert_eq!(field(0, 8), Some(end));
            assert_eq!(field(0, 11), None, "-1, the default");
            assert_eq!(
                (field(3, 6), field(3, 11)),
                (Some(Val::Bool(true)), Some(Val::Int(925)))
            );
            assert_eq!(field(1, 0), None, "an empty slot");
        }

        // The filter: f0, f1, f2, f3 and f8 read, the rest ignored; bytes that do not read refused.
        let mut filter = ObjectBuilder::new(SEARCH_FILTER_CLASS).unwrap();
        filter
            .set(0, Val::Int(1))
            .unwrap()
            .set(1, Val::Str("Mount".to_owned()))
            .unwrap()
            .set(2, Val::Str("item/crafting/flux".to_owned()))
            .unwrap()
            .set(3, Val::Str("key".to_owned()))
            .unwrap()
            .set(6, Val::Int(302_400_000))
            .unwrap();
        let keys = ["item/crafting/goldenkey", "item/crafting/goldenkey_notrade"];
        let keys_val = keys.iter().map(|k| Val::Str((*k).to_owned())).collect();
        filter.set(8, Val::List(keys_val)).unwrap();
        let bytes = filter.encode();
        let read = search_filter(&bytes).unwrap();
        assert_eq!(
            read,
            SearchFilter {
                collected: 1,
                category: "Mount".to_owned(),
                currency: "item/crafting/flux".to_owned(),
                text: "key".to_owned(),
                items: keys.map(str::to_owned).to_vec(),
            }
        );
        assert_eq!(search_filter(&[0x38, 0x7f]), None);
        let echo = filter_echo(SEARCH_FILTERS_FIELD, &bytes).unwrap();
        market_update(1, SEARCH_FILTERS_FIELD, echo).unwrap();

        // A purchase's failure carries the reader's five parameters.
        let failed = market_failure(1, MarketRequest::Purchase, 9, 8);
        let event = wire::WorldNetEvent::from_raw(&failed).unwrap();
        assert_eq!(event.event_name, "OnPurchaseListingFailure");
        assert_eq!(event.event_constant, Some(MARKET_COMPONENT_ID));
        let params = parse_params(&event.params.bytes).unwrap();
        assert!(matches!(
            params[..],
            [
                Param::Int64(9),
                Param::Int(8),
                Param::Text(_),
                Param::Text(_),
                Param::Int(0)
            ]
        ));
    }
}
