//! The NPC stores troved serves (the subclass and star chart design, section 2.4): one model of
//! the NPC store component 0x218, generic over its holders and shared with the fishing run,
//! serving only the merchants data/merchants.yaml names, by prefab
//! ([`WorldHost::merchant_at`]).
//!
//! A world interaction with a named merchant's hub-entry spawn stays unanswered: the client runs
//! the store's interact slot itself, points its own 0x21C at the NPC and opens the window from the
//! NPC's 0x218 (FACT `FUN_1406fe2a0`, `FUN_140700800`). The session remembers that merchant until
//! `NotifyFinished`, the leave or a world change (which is a leave). troved never sends the
//! player's 0x21C: the client makes the missing component itself (FACT `FUN_1408c50c0`). Every
//! other 0x218 holder keeps the cancelled interaction.
//!
//! The catalogs are the spawn's own inline 0x218 f0, read with the component schema
//! ([`Catalog`]); a named merchant whose spawn carries no inline 0x218 sells nothing and is
//! logged. The fields read, as the Celestial's spawn holds them in the hub entry (OBSERVED, a
//! /dev/shm copy, forms only; the offsets FACT, `FUN_1406ff3a0` and `FUN_140700140`):
//!
//! | Field | Read as |
//! |---|---|
//! | `NPCStoreCatalog` f0 | its offers |
//! | `NPCStoreCatalog` f1 | offer key to limit, `{0: int}` (the first catalog's, as the authority reads it) |
//! | `NPCStoreCatalog` f4 | -1 on every catalog troved sells from (a page or class index on the costume merchant's 17, UNKNOWN) |
//! | `NPCStoreOffer` f0, f1 | the item given and how many (+0x68, +0xB0) |
//! | `NPCStoreOffer` f2, f3 | the price's item and amount (+0xE0, +0x128) |
//! | `NPCStoreOffer` f4 | another container than the bag (+0x158); false everywhere |
//! | `NPCStoreOffer` f5 | a collectable granted in place of the item (+0x188); empty on the Celestial's |
//! | `NPCStoreOffer` f10 | the reset kind (INFERRED: 1 on Froleek's daily offer); 0 on the Celestial's |
//! | `NPCStoreOffer` f11 | the key its count and limit go by (INFERRED: Froleek's carries its day's reset); f6 the offer's own, the same on the Celestial's |
//! | `NPCStoreOffer` f16, f17 | collectables, and a requirement (`none` on the Celestial's) |
//!
//! `Purchase (catalog, offer)` is checked as the authority does (`FUN_1406ff3a0`): an open store
//! of that merchant, the offer there, a plain one (f4 false, f5 and f16 empty, f10 0, f17 `none`,
//! its catalog's f4 -1: ours, the others refused and logged), the count of its key below its limit,
//! the price held, the item known and room for it. Then the price goes and the item comes in one
//! change of the bag, its count (+1 a purchase, FACT `FUN_1407bee10`) kept per account
//! ([`NPC_PURCHASES_KEY`]) in the same step; one frame tells the containers, 0xA6 f15 and
//! `OnPurchaseCompleted (offer, true)` (the order ours). A refusal gets `OnPurchaseCompleted
//! (offer, false)` alone, so the window never stays pending.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;
use tracing::{debug, info, trace, warn};
use trove_content::tables::Material;
use trove_entity::{EntityView, Obj, Val};
use trove_store::Store;
use trove_world::{EntityId, ItemStack, SessionId};

use super::{Delivery, WorldHost};
use crate::protocol::{self, messages as wire};

const MERCHANTS_YAML: &str = include_str!("../../../../../data/merchants.yaml");

/// Where `profile_meta`'s `extra` keeps an account's NPC store purchases: offer key to count, as
/// 0xA6 f15 shows them. An account without it has bought nothing.
pub(crate) const NPC_PURCHASES_KEY: &str = "npc_purchases";

/// The NPC store component (FACT, index 268).
const NPC_STORE_COMPONENT: u64 = 0x218;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MerchantsFile {
    served: Vec<Served>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Served {
    prefab: String,
    reason: String,
}

/// The merchants troved serves, from the built-in data/merchants.yaml.
fn merchants() -> &'static [Served] {
    static DATA: LazyLock<MerchantsFile> =
        LazyLock::new(|| serde_norway::from_str(MERCHANTS_YAML).expect("data/merchants.yaml"));
    &DATA.served
}

/// An offer of a catalog (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Offer {
    item: String,
    count: i64,
    price: Material,
    key: String,
    /// Whether it is a plain item for its price, the one kind troved sells.
    plain: bool,
}

/// A catalog of a merchant's 0x218 (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Catalog {
    offers: Vec<Offer>,
    limits: BTreeMap<String, i64>,
    /// Its f4 is -1.
    any: bool,
}

/// The catalogs of `spawn`'s inline 0x218, with its prefab; `None` for a spawn with none.
fn catalogs_of(spawn: &wire::WorldSpawnEntity) -> Option<(String, Vec<Catalog>)> {
    // A spawn over a prefab (the entry's form A) names it and carries only its overrides.
    if spawn.asset_path.is_some() {
        return None;
    }
    let entity = EntityView::parse_lenient(&spawn.entity).ok()?;
    let Some(Val::Str(prefab)) = entity.component(0)?.get(0, 0) else {
        return None;
    };
    let store = entity.component(NPC_STORE_COMPONENT)?;
    let Some(Val::List(catalogs)) = store.get(1, 0) else {
        return Some((prefab, Vec::new()));
    };
    let catalogs = catalogs.iter().filter_map(|catalog| match catalog {
        Val::Obj(catalog) => Some(catalog_of(catalog)),
        _ => None,
    });
    Some((prefab, catalogs.collect()))
}

fn catalog_of(catalog: &Obj) -> Catalog {
    let offers = match catalog.get(0, 0) {
        Some(Val::List(offers)) => offers.iter().filter_map(offer_of).collect(),
        _ => Vec::new(),
    };
    let limit = |element: &Val| match element {
        Val::Obj(element) => int(element, 0),
        _ => None,
    };
    let limits = match catalog.get(0, 1) {
        Some(Val::StrMap(limits)) => (limits.iter())
            .filter_map(|(key, element)| Some((key.clone(), limit(element)?)))
            .collect(),
        _ => BTreeMap::new(),
    };
    Catalog {
        offers,
        limits,
        any: int(catalog, 4).unwrap_or(-1) == -1,
    }
}

fn offer_of(offer: &Val) -> Option<Offer> {
    let Val::Obj(offer) = offer else {
        return None;
    };
    let text = |num| match offer.get(0, num) {
        Some(Val::Str(text)) => text.as_str(),
        _ => "",
    };
    let empty = |num| match offer.get(0, num) {
        None | Some(Val::Null) => true,
        Some(Val::List(items)) => items.is_empty(),
        Some(Val::Str(text)) => text.is_empty(),
        Some(_) => false,
    };
    let requirement = match offer.get(0, 17) {
        Some(Val::Obj(requirement)) => match requirement.get(0, 0) {
            Some(Val::Str(kind)) => kind.as_str(),
            _ => "",
        },
        None => "none",
        Some(_) => "",
    };
    let plain = !matches!(offer.get(0, 4), Some(Val::Bool(true) | Val::Int(1)))
        && empty(5)
        && empty(16)
        && int(offer, 10).unwrap_or(0) == 0
        && requirement == "none";
    let key = if empty(11) { text(6) } else { text(11) };
    Some(Offer {
        item: text(0).to_owned(),
        count: int(offer, 1).unwrap_or(1),
        price: Material {
            prefab: text(2).to_owned(),
            count: int(offer, 3).unwrap_or(0),
        },
        key: key.to_owned(),
        plain,
    })
}

fn int(obj: &Obj, num: u64) -> Option<i64> {
    match obj.get(0, num) {
        Some(Val::Int(value)) => Some(*value),
        _ => None,
    }
}

/// Why a purchase changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    /// No store of a merchant troved serves is open.
    NoStore,
    /// The merchant has no such catalog or offer.
    NoOffer,
    /// An offer of a kind troved does not sell (module docs).
    NotPlain,
    /// Its key's count is at its limit.
    Limit,
    /// The price not held, the item unknown or no room for it.
    Items,
}

impl WorldHost {
    /// The served merchant `subject` names among the hub entry's spawns in `session`'s player's
    /// world, by its entity id; `None` for anything else (an adventure world has no hub spawns).
    pub(super) fn merchant_at(&self, session: SessionId, subject: i64) -> Option<u64> {
        let instance = self.registry.instance(self.registry.world_of(session)?)?;
        if instance.adventure_ground().is_some() {
            return None;
        }
        let subject = u64::try_from(subject).ok()?;
        let spawn = self
            .entry
            .spawn_burst()
            .find(|spawn| spawn.entity_id == Some(subject))?;
        let (prefab, catalogs) = catalogs_of(spawn)?;
        let served = merchants().iter().find(|served| served.prefab == prefab)?;
        if catalogs.is_empty() {
            warn!(
                prefab,
                "a merchant troved serves holds no inline catalog; it sells nothing"
            );
        }
        trace!(prefab, reason = served.reason, "a merchant's store opened");
        Some(subject)
    }

    /// Remembers `merchant` as the store `session`'s player has open (module docs).
    pub(super) fn open_merchant(&mut self, session: SessionId, merchant: u64) {
        if let Some(member) = self.members.get_mut(&session) {
            member.merchant = Some(EntityId(merchant));
        }
    }

    /// `session`'s player's `NotifyFinished ()`: its store closes.
    pub(crate) fn close_merchant(&mut self, session: SessionId) {
        if let Some(member) = self.members.get_mut(&session) {
            member.merchant = None;
        }
    }

    /// `session`'s player's `Purchase (catalog, offer)` (module docs).
    pub(crate) fn purchase(
        &mut self,
        store: &mut Store,
        session: SessionId,
        catalog: u64,
        at: u64,
    ) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, own) = (member.account, member.entity.0);
        let refuse = |host: &mut Self, refusal: Refusal| {
            debug!(?refusal, catalog, offer = at, "a purchase refused");
            host.count_refused(&refusal);
            let refused = protocol::purchase_completed(own, at, false);
            host.deliver_frame(session, vec![refused], Delivery::Reliable);
        };
        let offer = match self.offer(session, catalog, at) {
            Ok(offer) => offer,
            Err(refusal) => return refuse(self, refusal),
        };
        let mut counts = member.npc_purchases.clone();
        let count = counts.entry(offer.key.clone()).or_default();
        *count += 1;
        let kept = serde_json::to_value(&counts).unwrap_or_default();
        let count = u32::try_from(offer.count).unwrap_or(0);
        let give = [ItemStack::new(&offer.item, count)];
        let starter = self.entry.starter_items();
        let commit = |store: &mut Store| {
            let stored = (store.profile()).set_extras(account, &[(NPC_PURCHASES_KEY, &kept)]);
            stored.map_err(|error| trove_world::GrantError::World(error.into()))
        };
        let take = [offer.price.clone()];
        let exchanged =
            (self.registry).exchange_items(store, account, (&take, &give), &starter, commit);
        let held = match exchanged {
            Ok((held, ())) => held,
            Err(error) => {
                debug!(%error, catalog, offer = at, "a purchase's items did not go");
                return refuse(self, Refusal::Items);
            }
        };
        if let Some(member) = self.members.get_mut(&session) {
            member.npc_purchases.clone_from(&counts);
        }
        info!(account = %account, key = offer.key, "an NPC store purchase");
        // One frame: the containers, 0xA6 f15, the answer.
        self.end_pass();
        self.pass = Some(BTreeMap::new());
        self.route(held.events, None);
        let mut frame = Vec::new();
        match protocol::npc_purchases_update(own, &counts) {
            Ok(update) => frame.push(update),
            Err(error) => warn!(%error, "the purchase counts' update could not be built"),
        }
        frame.push(protocol::purchase_completed(own, at, true));
        self.deliver_frame(session, frame, Delivery::Reliable);
        self.end_pass();
    }

    /// The offer `at` of catalog `catalog` that `session`'s player may buy now.
    fn offer(&self, session: SessionId, catalog: u64, at: u64) -> Result<Offer, Refusal> {
        let member = self.members.get(&session).ok_or(Refusal::NoStore)?;
        let merchant = member.merchant.ok_or(Refusal::NoStore)?;
        let spawn = self
            .entry
            .spawn_burst()
            .find(|spawn| spawn.entity_id == Some(merchant.0))
            .ok_or(Refusal::NoStore)?;
        let (_, catalogs) = catalogs_of(spawn).ok_or(Refusal::NoStore)?;
        let index = |i: u64| usize::try_from(i).unwrap_or(usize::MAX);
        let of = catalogs.get(index(catalog)).ok_or(Refusal::NoOffer)?;
        let offer = of.offers.get(index(at)).ok_or(Refusal::NoOffer)?;
        if !offer.plain || !of.any {
            return Err(Refusal::NotPlain);
        }
        // The authority reads the limit from the first catalog's map (FACT `FUN_1406ff3a0`).
        let limit = catalogs
            .first()
            .and_then(|first| first.limits.get(&offer.key));
        let count = member.npc_purchases.get(&offer.key).copied().unwrap_or(0);
        if limit.is_some_and(|limit| count >= *limit) {
            return Err(Refusal::Limit);
        }
        Ok(offer.clone())
    }
}
