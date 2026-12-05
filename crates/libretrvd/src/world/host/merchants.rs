//! The NPC stores trvd serves: one model of
//! the NPC store component 0x218, generic over its holders and shared with the fishing run,
//! serving only the merchants data/merchants.yaml names, by prefab
//! ([`WorldHost::merchant_at`]).
//!
//! A world interaction with a named merchant's hub-entry spawn stays unanswered: the client runs
//! the store's interact slot itself, points its own 0x21C at the NPC and opens the window from the
//! NPC's 0x218 (FACT `FUN_1406fe2a0`, `FUN_140700800`). The session remembers that merchant until
//! `NotifyFinished`, the leave or a world change (which is a leave). trvd never sends the
//! player's 0x21C: the client makes the missing component itself (FACT `FUN_1408c50c0`). Every
//! other 0x218 holder of the hub entry keeps the cancelled interaction.
//!
//! A placed store (the adventure worlds' spawn shrines' Outpost Merchant, catastrophe pentapod
//! and armor forge) is served the same way from data/merchants.yaml's `placed` catalogs: its
//! prefab names a catalog and holds no offer (FACT), the client reads its first catalog
//! unchecked when the window opens (FACT `FUN_1403537b0`), and the official server sent the
//! catalogs in the spawn (OBSERVED, c1 and the hub-world golden). Its form-A spawn therefore
//! carries them in 0x218 s1 f0 ([`placed_store_component`]), built as the official bytes are
//! (checked offline against both goldens), and a placed store trvd has no catalog for is not
//! shown at all ([`shows_placed`]).
//!
//! The catalogs are the spawn's own inline 0x218 f0, read with the component schema
//! ([`Catalog`]): a whole entity's, or a spawn over its prefab's override, which the entry cut
//! takes by prefab from an earlier entry where a contributor's capture kit blanked it (the
//! November hub's; `trvcap world-entry --services-from`), with its behaviour host, without which
//! the window ends the client's game ([`runs_behaviour`]). A merchant's prefab names its catalogs
//! and holds no offer (FACT, 103-457), so a named merchant whose spawn carries no inline 0x218
//! sells nothing and is logged. The fields read, as the Celestial's spawn holds them in the hub entry (OBSERVED,
//! forms only; the offsets FACT, `FUN_1406ff3a0` and `FUN_140700140`):
//!
//! | Field | Read as |
//! |---|---|
//! | `NPCStoreCatalog` f0 | its offers |
//! | `NPCStoreCatalog` f1 | offer key to limit, `{0: int}` (the first catalog's, as the authority reads it) |
//! | `NPCStoreCatalog` f4 | -1 on every catalog trvd sells from (a page or class index on the costume merchant's 17, UNKNOWN) |
//! | `NPCStoreOffer` f0, f1 | the item given and how many (+0x68, +0xB0) |
//! | `NPCStoreOffer` f2, f3 | the price's item and amount (+0xE0, +0x128) |
//! | `NPCStoreOffer` f4 | another container than the bag (+0x158); false everywhere but on the club fixture merchants' (OBSERVED), whose fixtures go to the club ([`WorldHost::purchase_fixture`]) |
//! | `NPCStoreOffer` f5 | a collectable granted in place of the item (+0x188); empty on the Celestial's |
//! | `NPCStoreOffer` f9, f15 | a wallet currency paid instead of an item (the armor forge's refills) |
//! | `NPCStoreOffer` f10 | the reset kind (+0x278), as FACT `FUN_140758d60` numbers them: 2 weekly on the pentapod's banner |
//! | `NPCStoreOffer` f6, f11 | the key its count and limit go by: f6 (+0x4D8) with f10 0, else f11 (+0x520) (FACT `FUN_1406fdb70`); the pentapod's weekly f11 `<f6>-<date>-WeeklyReset`, the next Monday 11:00 UTC reset's date (OBSERVED once, INFERRED the rule) |
//! | `NPCStoreOffer` f16, f17 | collectables, and a requirement (`none` on the Celestial's) |
//!
//! `Purchase (catalog, offer)` is checked as the authority does (`FUN_1406ff3a0`): an open store
//! of that merchant, the offer there, a plain one (f4 false, f5, f9 and f16 empty, f15 0, f17
//! `none`, f10 0 or weekly with this week's f11 ([`weekly_key`]), its catalog's f4 -1: ours, the
//! others refused and logged), the count of its key below its limit, the price held, the item
//! known and room for it. Then the price goes and the item comes in one
//! change of the bag, its count (+1 a purchase, FACT `FUN_1407bee10`) kept per account
//! ([`NPC_PURCHASES_KEY`]) in the same step; one frame tells the containers, 0xA6 f15 and
//! `OnPurchaseCompleted (offer, true)` (the order ours). An offer with no key (f6 and f11 empty,
//! OBSERVED on the Radiant Sovereign merchant's 8 plain ones) has no limit and is not counted
//! (ours), so its frame carries no f15. A refusal gets `OnPurchaseCompleted
//! (offer, false)` alone, so the window never stays pending.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use libretrv_content::tables::Material;
use libretrv_entity::{Delta, Obj, ObjectBuilder, POLYMORPHIC, UpdateBuilder, Val};
use libretrv_store::Store;
use libretrv_world::{EntityId, ItemStack, SessionId};
use serde::Deserialize;
use tracing::{debug, info, trace, warn};

use super::{Delivery, WorldHost};
use crate::protocol::{self, messages as wire};
use crate::world::content::{spawn_components, spawn_prefab};

const MERCHANTS_YAML: &str = include_str!("../../../../../data/merchants.yaml");

/// Where `profile_meta`'s `extra` keeps an account's NPC store purchases: offer key to count, as
/// 0xA6 f15 shows them. An account without it has bought nothing.
pub(crate) const NPC_PURCHASES_KEY: &str = "npc_purchases";

/// The prefabs of the club fixtures, which a fixture merchant's offers give the club
/// (`club_fixtures`).
const FIXTURE_PREFABS: &str = "placeable/fixture/";

/// The NPC store component (FACT, index 268).
const NPC_STORE_COMPONENT: u64 = 0x218;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MerchantsFile {
    served: Vec<Served>,
    placed: Vec<Placed>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Served {
    prefab: String,
    reason: String,
}

/// A store standing as a placed object, with the catalogs its spawn carries (data/merchants.yaml).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Placed {
    prefab: String,
    #[expect(dead_code, reason = "the data's why, read by people")]
    reason: String,
    catalogs: Vec<PlacedCatalog>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlacedCatalog {
    /// Its f3 (UNKNOWN).
    #[serde(default)]
    shown: bool,
    offers: Vec<PlacedOffer>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlacedOffer {
    item: String,
    #[serde(default = "one")]
    count: i64,
    #[serde(default)]
    price: String,
    cost: i64,
    #[serde(default)]
    key: String,
    #[serde(default)]
    reset: Option<Reset>,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    currency: String,
    #[serde(default)]
    currency_kind: i64,
    #[serde(default)]
    requires: Option<StatRequirement>,
    /// Its f4: the item goes elsewhere than the bag (a club fixture into the club's
    /// `clubfixtures`).
    #[serde(default)]
    elsewhere: bool,
}

fn one() -> i64 {
    1
}

/// An offer's reset kind (f10), as FACT `FUN_140758d60` numbers them.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Reset {
    Weekly = 2,
}

/// A `Stat` requirement (f17): the stat at `min` or over, else the refusal `text`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatRequirement {
    stat: i64,
    min: f32,
    text: String,
}

fn data() -> &'static MerchantsFile {
    static DATA: LazyLock<MerchantsFile> =
        LazyLock::new(|| serde_norway::from_str(MERCHANTS_YAML).expect("data/merchants.yaml"));
    &DATA
}

fn merchants() -> &'static [Served] {
    &data().served
}

/// The placed store `prefab` names (ASCII case ignored), if data/merchants.yaml has its catalogs.
fn placed(prefab: &str) -> Option<&'static Placed> {
    (data().placed.iter()).find(|placed| placed.prefab.eq_ignore_ascii_case(prefab))
}

/// The weekly reset key of the offer key `key` at `now` (Unix ms): `<key>-<date>-WeeklyReset`,
/// the date the next Monday 11:00 UTC reset's (OBSERVED once: `2026-10-26` on the Friday
/// before; INFERRED the rule).
fn weekly_key(key: &str, now: i64) -> String {
    let next = libretrv_world::crafting::next_reset(Reset::Weekly as i64, now).unwrap_or(now);
    let date = time::OffsetDateTime::from_unix_timestamp(next.div_euclid(1000))
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH)
        .date();
    let (year, month, day) = (date.year(), u8::from(date.month()), date.day());
    format!("{key}-{year:04}-{month:02}-{day:02}-WeeklyReset")
}

/// The catalogs of `placed` at `now` as its spawn's 0x218 s1 f0 holds them, field for field as
/// the official spawn's (data/merchants.yaml).
fn placed_catalogs(placed: &Placed, now: i64) -> Vec<Obj> {
    let text = |text: &str| Val::Str(text.to_owned());
    let catalog = |catalog: &PlacedCatalog| {
        let mut limits = BTreeMap::new();
        let mut offers = Vec::new();
        for offer in &catalog.offers {
            let reset_key = offer.reset.map(|_| weekly_key(&offer.key, now));
            if let Some(limit) = offer.limit {
                let entry = Val::Obj(Obj::new().with(0, Val::Int(limit)));
                limits.insert(offer.key.clone(), entry.clone());
                if let Some(reset_key) = &reset_key {
                    limits.insert(reset_key.clone(), entry);
                }
            }
            let reset = offer.reset.map_or(0, |reset| reset as i64);
            let counted = reset_key.unwrap_or_else(|| offer.key.clone());
            let empty = Val::Str(String::new());
            let fields = Obj::new()
                .with(0, text(&offer.item))
                .with(1, Val::Int(offer.count))
                .with(2, text(&offer.price))
                .with(3, Val::Int(offer.cost))
                .with(4, Val::Bool(offer.elsewhere))
                .with(5, empty.clone())
                .with(6, text(&offer.key))
                .with(7, Val::Int(-1))
                .with(9, text(&offer.currency))
                .with(10, Val::Int(reset))
                .with(11, Val::Str(counted))
                .with(12, empty.clone())
                .with(13, empty.clone())
                .with(14, empty)
                .with(15, Val::Int(offer.currency_kind))
                .with(16, Val::List(Vec::new()))
                .with(17, requirement(offer.requires.as_ref()));
            offers.push(Val::Obj(fields));
        }
        Obj::new()
            .with(0, Val::List(offers))
            .with(1, Val::StrMap(limits.into_iter().collect()))
            .with(2, text("$NPCStore_WinTitle"))
            .with(3, Val::Bool(catalog.shown))
            .with(4, Val::Int(-1))
    };
    placed.catalogs.iter().map(catalog).collect()
}

/// An offer's f17: `none`, or a `Stat` requirement with its base's text, the stat and its least
/// value (comparison 0, Min: FACT, the enum table at 0x141362240), as the armor forge's.
fn requirement(requires: Option<&StatRequirement>) -> Val {
    const IN_SCHEMA: &str = "a Stat requirement is of the component schema";
    let Some(requires) = requires else {
        let none = Obj::new().with(0, Val::Str("none".into()));
        return Val::Obj(none.with(1, Val::Obj(Obj::new())));
    };
    let mut stat = ObjectBuilder::new("Stat").expect(IN_SCHEMA);
    (stat.set_in(0, 0, Val::Str(requires.text.clone())))
        .and_then(|stat| stat.set_in(1, 0, Val::Int(requires.stat)))
        .and_then(|stat| stat.set_in(1, 1, Val::F32(requires.min)))
        .and_then(|stat| stat.set_in(1, 2, Val::F32(0.0)))
        .and_then(|stat| stat.set_in(1, 3, Val::Int(0)))
        .expect(IN_SCHEMA);
    let mut holder = ObjectBuilder::new(POLYMORPHIC).expect(IN_SCHEMA);
    (holder.set(0, Val::Str("Stat".into())))
        .and_then(|holder| holder.set(1, stat.into_val()))
        .expect(IN_SCHEMA);
    holder.into_val()
}

/// The 0x218 of the placed store `prefab` over its prefab's, its catalogs at `now` (Unix ms) in
/// s1 f0, framed as an update's component for its form-A spawn; `None` for a prefab
/// data/merchants.yaml has no catalogs for.
pub(super) fn placed_store_component(prefab: &str, now: i64) -> Option<Vec<u8>> {
    let catalogs = placed_catalogs(placed(prefab)?, now);
    let catalogs = Val::List(catalogs.into_iter().map(Val::Obj).collect());
    let mut store = Delta::new(NPC_STORE_COMPONENT).ok()?;
    if let Err(error) = store.set_in(1, 0, catalogs) {
        warn!(prefab, %error, "a placed store's catalogs do not fit its component");
        return None;
    }
    let mut run = UpdateBuilder::new();
    run.push_delta(&store);
    Some(run.bytes())
}

/// Whether the placed object `prefab` may be shown: anything but a store that holds no catalog of
/// its own and has none in data/merchants.yaml, whose window would end the client's game (FACT
/// `FUN_1403537b0`). `stores` is the install's ([`libretrv_content::tables::NpcStores`]).
pub(super) fn shows_placed(stores: &libretrv_content::tables::NpcStores, prefab: &str) -> bool {
    stores.catalogs(prefab) != Some(0) || placed(prefab).is_some()
}

/// An offer of a catalog (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Offer {
    item: String,
    count: i64,
    price: Material,
    key: String,
    /// Its own key (f6), which a weekly key is made of.
    own: String,
    /// Its reset kind (f10).
    reset: i64,
    /// Whether it is a plain item for its price, the one kind trvd sells (a weekly one while its
    /// key is this week's).
    plain: bool,
    /// Whether it is a club fixture for its price, plain but for f4, which the club's vault pays
    /// for and its `clubfixtures` gets (`club_fixtures`).
    fixture: bool,
}

/// A catalog of a merchant's 0x218 (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Catalog {
    offers: Vec<Offer>,
    limits: BTreeMap<String, i64>,
    /// Its f4 is -1.
    any: bool,
}

/// The catalogs of `spawn`'s inline 0x218, with its prefab; `None` for a spawn with none. A spawn
/// over a prefab (the entry's form A) carries them as its override, and is served only when it
/// carries its behaviour host too, naming its running behaviour ([`runs_behaviour`]).
fn catalogs_of(spawn: &wire::WorldSpawnEntity) -> Option<(String, Vec<Catalog>)> {
    let prefab = spawn_prefab(spawn)?;
    let components = spawn_components(spawn);
    if spawn.asset_path.is_some() && !runs_behaviour(&components) {
        return None;
    }
    let store = (components.iter()).find(|view| view.wire() == NPC_STORE_COMPONENT)?;
    let Some(Val::List(catalogs)) = store.get(1, 0) else {
        return Some((prefab, Vec::new()));
    };
    let catalogs = catalogs.iter().filter_map(|catalog| match catalog {
        Val::Obj(catalog) => Some(catalog_of(catalog)),
        _ => None,
    });
    Some((prefab, catalogs.collect()))
}

/// The behaviour host component (FACT, index 111), whose f1 names the component that runs the
/// NPC's behaviour.
const BEHAVIOUR_HOST: u64 = 0xde;

/// Whether `components` hold a behaviour host whose f1 names a component: the store's window sets
/// its NPC's behaviour through it the first time it opens, and ends the game where f1 is the
/// prefab's -1 (FACT `FUN_1406fe2a0`, `FUN_14074d310`; rig 2026-12-03, a spawn over its prefab
/// whose behaviour a capture kit had blanked).
fn runs_behaviour(components: &[libretrv_entity::ComponentView<'_>]) -> bool {
    let host = components.iter().find(|view| view.wire() == BEHAVIOUR_HOST);
    matches!(host.and_then(|host| host.get(0, 1)), Some(Val::Int(index)) if index >= 0)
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
    let reset = int(offer, 10).unwrap_or(0);
    let elsewhere = matches!(offer.get(0, 4), Some(Val::Bool(true) | Val::Int(1)));
    let rest_plain = empty(5)
        && empty(9)
        && empty(16)
        && int(offer, 15).unwrap_or(0) == 0
        && [0, Reset::Weekly as i64].contains(&reset)
        && requirement == "none";
    let fixture = elsewhere && rest_plain && text(0).starts_with(FIXTURE_PREFABS);
    // The key the counts go by (FACT `FUN_1406fdb70`).
    let key = if reset == 0 { text(6) } else { text(11) };
    Some(Offer {
        own: text(6).to_owned(),
        reset,
        item: text(0).to_owned(),
        count: int(offer, 1).unwrap_or(1),
        price: Material {
            prefab: text(2).to_owned(),
            count: int(offer, 3).unwrap_or(0),
        },
        key: key.to_owned(),
        plain: rest_plain && !elsewhere,
        fixture,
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
    /// No store of a merchant trvd serves is open.
    NoStore,
    /// The merchant has no such catalog or offer.
    NoOffer,
    /// An offer of a kind trvd does not sell (module docs).
    NotPlain,
    /// Its key's count is at its limit.
    Limit,
    /// The price not held, the item unknown or no room for it.
    Items,
}

impl WorldHost {
    /// The catalogs of the store `merchant` in `session`'s player's world at `now` (Unix ms): a
    /// placed store's from data/merchants.yaml, else a served merchant's own among its world's
    /// entry's spawns ([`WorldHost::entry_spawn`]); `None` for anything else.
    fn store_catalogs(&self, session: SessionId, merchant: u64, now: i64) -> Option<Vec<Catalog>> {
        let instance = self.registry.instance(self.registry.world_of(session)?)?;
        let entity = Some(EntityId(merchant));
        if let Some(object) = instance.objects().find(|object| object.entity == entity) {
            let catalogs = placed_catalogs(placed(&object.path)?, now);
            return Some(catalogs.iter().map(catalog_of).collect());
        }
        let spawn = self.entry_spawn(session, merchant)?;
        let (prefab, catalogs) = catalogs_of(spawn)?;
        let prefab = prefab.trim_start_matches('!');
        let served = merchants()
            .iter()
            .find(|s| s.prefab.eq_ignore_ascii_case(prefab))?;
        trace!(
            prefab,
            reason = served.reason,
            "a served merchant's catalogs"
        );
        Some(catalogs)
    }

    /// The store `subject` names in `session`'s player's world, by its entity id, when trvd
    /// serves it ([`WorldHost::store_catalogs`]); `None` for anything else.
    pub(super) fn merchant_at(&self, session: SessionId, subject: i64) -> Option<u64> {
        let subject = u64::try_from(subject).ok()?;
        let now = self.registry.wall_ms(std::time::Instant::now());
        let catalogs = self.store_catalogs(session, subject, now)?;
        if catalogs.is_empty() {
            warn!(
                subject,
                "a merchant trvd serves holds no catalog; it sells nothing"
            );
        }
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
        if offer.fixture {
            return self.purchase_fixture(store, session, (own, at), &offer.item);
        }
        let keyed = !offer.key.is_empty();
        let mut counts = member.npc_purchases.clone();
        if keyed {
            *counts.entry(offer.key.clone()).or_default() += 1;
        }
        let kept = serde_json::to_value(&counts).unwrap_or_default();
        let count = u32::try_from(offer.count).unwrap_or(0);
        let give = [ItemStack::new(&offer.item, count)];
        let starter = self.entry.starter_items();
        let commit = |store: &mut Store, filled: &[_], emptied: &[_]| {
            let extras = [(NPC_PURCHASES_KEY, &kept)];
            let stored =
                (store.profile()).set_extras_with_items(account, &extras, (filled, emptied));
            stored.map_err(|error| libretrv_world::GrantError::World(error.into()))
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
        let (item, paid) = (&offer.item, &offer.price);
        info!(account = %account, item, price = paid.prefab, cost = paid.count, key = offer.key, "an NPC store purchase");
        // One frame: the containers, 0xA6 f15 (for a keyed offer), the answer.
        self.end_pass();
        self.pass = Some(BTreeMap::new());
        self.route(held.events, None);
        let mut frame = Vec::new();
        match keyed.then(|| protocol::npc_purchases_update(own, &counts)) {
            Some(Ok(update)) => frame.push(update),
            Some(Err(error)) => warn!(%error, "the purchase counts' update could not be built"),
            None => {}
        }
        frame.push(protocol::purchase_completed(own, at, true));
        self.deliver_frame(session, frame, Delivery::Reliable);
        self.end_pass();
    }

    /// The offer `at` of catalog `catalog` that `session`'s player may buy now.
    fn offer(&self, session: SessionId, catalog: u64, at: u64) -> Result<Offer, Refusal> {
        let member = self.members.get(&session).ok_or(Refusal::NoStore)?;
        let merchant = member.merchant.ok_or(Refusal::NoStore)?;
        let now = self.registry.wall_ms(std::time::Instant::now());
        let catalogs = (self.store_catalogs(session, merchant.0, now)).ok_or(Refusal::NoStore)?;
        let index = |i: u64| usize::try_from(i).unwrap_or(usize::MAX);
        let of = catalogs.get(index(catalog)).ok_or(Refusal::NoOffer)?;
        let offer = of.offers.get(index(at)).ok_or(Refusal::NoOffer)?;
        let this_week = offer.reset == 0 || offer.key == weekly_key(&offer.own, now);
        if !(offer.plain || offer.fixture) || !of.any || !this_week {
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

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use super::*;
    use crate::world::content::{CapturedEntryContent, HubEntry, PlayerBuilder};

    /// The 103-457 install `TRV_INSTALL` names and the hub entry `TRV_PRIVATE_ENTRY` names (the
    /// October hub's, whose merchants carry their catalogs inline), if both are set and there.
    fn install_and_entry() -> Option<(PathBuf, HubEntry)> {
        let (Some(root), Some(entry)) = (
            std::env::var_os("TRV_INSTALL"),
            std::env::var_os("TRV_PRIVATE_ENTRY"),
        ) else {
            eprintln!("TRV_INSTALL or TRV_PRIVATE_ENTRY is not set: skipped");
            return None;
        };
        let root = PathBuf::from(root);
        if !root.join("manifest.txt").is_file() {
            eprintln!("no TRV install at {}: skipped", root.display());
            return None;
        }
        let file = CapturedEntryContent::load(Path::new(&entry)).expect("the entry loads");
        let players = Arc::new(PlayerBuilder::synthetic());
        let entry = HubEntry::new(&file, players, Some(0)).expect("the entry builds");
        Some((root, entry))
    }

    /// Every merchant data/merchants.yaml serves stands in the hub entry with a catalog whose first
    /// offer trvd sells (a plain one in a catalog of f4 -1, with no reset) gives an item the
    /// install holds for an item it holds.
    #[test]
    fn every_served_row_sells_its_first_offer() {
        // The rows read without the install.
        assert!(merchants().iter().all(|row| !row.reason.is_empty()));
        let Some((root, entry)) = install_and_entry() else {
            return;
        };
        let content = crate::world::tables::from_install(&root).expect("the content loads");
        for row in merchants() {
            let spawn = entry.spawn_burst().find_map(|spawn| {
                let (prefab, catalogs) = catalogs_of(spawn)?;
                prefab.eq_ignore_ascii_case(&row.prefab).then_some(catalogs)
            });
            let catalogs =
                spawn.unwrap_or_else(|| panic!("{}: no spawn with a catalog", row.prefab));
            let sold = (catalogs.iter().filter(|catalog| catalog.any))
                .flat_map(|catalog| &catalog.offers)
                .find(|offer| offer.plain && offer.reset == 0);
            let offer = sold.unwrap_or_else(|| panic!("{}: no offer trvd sells", row.prefab));
            assert!(
                content.items.get(&offer.price.prefab).is_some(),
                "{}: {offer:?}",
                row.prefab
            );
            assert!(
                content.items.get(&offer.item).is_some(),
                "{}: {offer:?}",
                row.prefab
            );
        }
    }
}
