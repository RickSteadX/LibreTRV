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
//! shown at all ([`shows_placed`]). A row marked `one` gives each spawn one of its catalogs, by
//! its cell, and sells from that one (OBSERVED aw: each Uplands buff and materials merchant
//! carried one of its prefab's catalogs, the same at its every respawn; ours the pick).
//!
//! A hub merchant standing as a placed object elsewhere, as the club market fixture's blueprints
//! stand the hub's flask, chaos, dragon and other merchants beside its own (FACT, the 475
//! `fixtures/fixture_market_0N` blueprints), carries its hub spawn's catalogs, the hub entry's or
//! the geode hub entry's ([`HubStores`]; INFERRED: the same prefab names the same catalogs), with
//! this period's keys, and sells from them when data/merchants.yaml serves it, as in the hub; one
//! the hub entries hold no catalog for is not shown. A store whose prefab's interaction
//! requirement asks `ClubMember` (FACT: the club merchants', the Travelling Club Merchant's and the
//! Club Merchant Prince's 0x1DE; [`libretrv_content::tables::NpcStores::members_only`]) serves only
//! a member of the club whose world it stands in, as the requirement `clubmember` holds
//! (`libretrv_world::requirements`): another player's interaction is cancelled and its `Purchase`
//! refused.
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
//! | `NPCStoreOffer` f5 | the live event the offer is sold under (+0x188): Freshwater Fran's typed orders name `<liquid>_fishing_dailies`, the day's liquid (OBSERVED `lava_fishing_dailies` live in the October entry's schedule), the turtle trader's `turtle_trader_<stock>_day` its day's stock, Cranny's `cranny_<set>_set` the month's set (OBSERVED in the schedules of the October entry and tf; `live_events`, `calendar`) |
//! | `NPCStoreOffer` f9, f15 | a store product sold for a wallet currency instead (f15 1 credits `TWC`, 2 cubits `TWP`, FACT the names at `0x1410a2a00`): the window buys it with the store's `RequestPurchase` of f9 from its NPC_STORE_* book (FACT `FUN_140353080` code 10, `FUN_14040f390`) |
//! | `NPCStoreOffer` f10 | the reset kind (+0x278), as FACT `FUN_140758d60` numbers them: 1 daily, 2 weekly, 3 monthly, 4 season, 5 never, 6 hourly, 7 three-hourly, 8 six-hourly |
//! | `NPCStoreOffer` f6, f11 | the key its count and limit go by: f6 (+0x4D8) with f10 0, else f11 (+0x520) (FACT `FUN_1406fdb70`), f11 `<f6>-<year>-<month>-<day>-<kind>Reset` of the next reset's date, unpadded ([`reset_key`]) |
//! | `NPCStoreOffer` f16 | collectables `{0: kind, 1: key}` the offer needs held: Cranny's and Granny's last of a set lists the set's other five, its price 0 (INFERRED: the S1 book's f18 on the same products) |
//! | `NPCStoreOffer` f17 | a requirement (`none` on the Celestial's; `personalobjective` of `expertise_mysticism_08` on the deco merchants' Mana Maximizers; the Master's Good Karma crystals: objectives, `Profession` 5 ranks 2 to 4, `setany`) |
//!
//! `Purchase (catalog, offer)` is checked as the authority does (`FUN_1406ff3a0`): an open store
//! of that merchant, the offer there, a plain one (f4 false, f9 empty, f15 0, f17 of the kinds
//! trvd tests and met by the player (`none`, the sets, `personalobjective`, `profession`;
//! `libretrv_world::requirements`), a known f10, its catalog's f4 -1: ours, the others refused
//! and logged),
//! its f5 event live now (the schedule trvd sends, `live_events`: the Radiant merchant's
//! seasonal offers by `seasonal_<season>_empty`, the turtle trader's day, Cranny's month), every
//! collectable of its f16 held, the count of its key below its limit, the
//! price held, the item known, within its carry limit (`libretrv_world::item_limits`) and room
//! for it. An offer with a reset counts under its period's
//! key at the purchase ([`period_key`]), its limit that key's, else its spawn's f11's, else f6's
//! (FACT `FUN_1406fe400`), and the past periods' keys are dropped from the counts at the next
//! purchase. Then the price goes and the item comes in one
//! change of the bag, its count (+1 a purchase, FACT `FUN_1407bee10`) kept per account
//! ([`NPC_PURCHASES_KEY`]) in the same step; one frame tells `OnPurchaseCompleted (offer, true)`,
//! then the containers, then 0xA6 f15 (OBSERVED wg: the answer, then one own update of the bag
//! and the materials alone, for unkeyed offers; f15 last ours). An offer with no key (f6 and f11
//! empty, OBSERVED on the Radiant Sovereign merchant's 8 plain ones and the trader ships') has no
//! limit and is not counted (ours), so its frame carries no f15, and its true is written 2 as the
//! official server's ([`protocol::purchase_completed_official`]); a keyed one's stays 1, as no
//! capture holds the answer to one (the hub goldens hold no purchase). A refusal gets
//! `OnPurchaseCompleted (offer, false)` alone, so the window never stays pending.
//!
//! A currency offer sells through the store ([`WorldHost::npc_sale`]): a product of an
//! NPC_STORE_* book (data/store.yaml) sells only while a merchant trvd serves is open with an
//! offer of it (ours), checked and counted as above in the purchase's commit, its count shown in
//! 0xA6 f15; its `Purchase`, if one follows, is answered `true` with nothing more (ours).
//!
//! The hub entry's spawns hold the capture's keys. Once a player's client has loaded, and at each
//! daily reset, its hub's served stores get `OnDailyReset` and their catalogs with this period's
//! keys ([`store_reset_frame`]); a placed store its reset once a player, with its spawn or at the
//! entry ([`WorldHost::store_shown`]); and when an event an offer names starts or ends, its store
//! gets `OnEventStarted` or `OnEventEnded` ([`WorldHost::follow_store_clock`]).
//!
//! A placed store NPC's spawn is followed in its frame by its activation
//! ([`protocol::store_activation`]). A begin on a wandering one (the `wanderer` brain) holds it
//! still (`libretrv_world::npcs`) and its 0x21A goes to `idleimmobile` on the next tick;
//! `NotifyFinished` or another begin sets `idlewander` again, and the leave lets it turn
//! (OBSERVED wg; only the opener is told, the others UNKNOWN).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use libretrv_content::tables::{Material, Param, RecipeItem, Requirement};
use libretrv_entity::{Delta, Obj, ObjectBuilder, POLYMORPHIC, UpdateBuilder, Val};
use libretrv_store::Store;
use libretrv_world::npcs::WANDERER;
use libretrv_world::{EntityId, ItemStack, ObjectView, SessionId};
use serde::Deserialize;
use tracing::{debug, info, trace, warn};

use libretrv_codec::RawMessage;
use libretrv_store::WorldKind;

use super::{Delivery, WorldHost};
use crate::protocol::{self, messages as wire};
use crate::world::content::{HubEntry, PurchaseRefusal, spawn_components, spawn_prefab};
use crate::world::net_event::{ON_DAILY_RESET, ON_EVENT_ENDED, ON_EVENT_STARTED};

const MERCHANTS_YAML: &str = include_str!("../../../../../data/merchants.yaml");

/// Where `profile_meta`'s `extra` keeps an account's NPC store purchases: offer key to count, as
/// 0xA6 f15 shows them. An account without it has bought nothing.
pub(crate) const NPC_PURCHASES_KEY: &str = "npc_purchases";

/// The prefabs of the club fixtures, which a fixture merchant's offers give the club
/// (`club_fixtures`).
const FIXTURE_PREFABS: &str = "placeable/fixture/";

/// The NPC store component (FACT, index 268).
const NPC_STORE_COMPONENT: u64 = 0x218;

/// f10's never-reset kind (FACT `FUN_140758d60`).
const NEVER: i64 = 5;

/// f15's wallet currencies: credits (`TWC`) and cubits (`TWP`) (FACT, the client's currency
/// names by f15 at `0x1410a2a00`).
const CREDITS: i64 = 1;
const CUBITS: i64 = 2;

/// The store tabs whose products only an open merchant's offer sells (the client asks for its
/// NPC_STORE_* book when the window opens, OBSERVED; ours the rule).
const NPC_BOOKS: &str = "NPC_STORE_";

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
    /// A spawn carries one of the catalogs, by its cell ([`placed_store_catalogs`]).
    #[serde(default)]
    one: bool,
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

/// An offer's reset kind (f10), as FACT `FUN_140758d60` numbers them (0 none and 5 never keep
/// the offer's own key).
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Reset {
    Daily = 1,
    Weekly = 2,
    Monthly = 3,
    Season = 4,
    Hourly = 6,
    ThreeHours = 7,
    SixHours = 8,
}

impl Reset {
    const ALL: [Self; 7] = [
        Self::Daily,
        Self::Weekly,
        Self::Monthly,
        Self::Season,
        Self::Hourly,
        Self::ThreeHours,
        Self::SixHours,
    ];

    /// The kind f10 `kind` names, `None` for none, never or another number.
    fn of(kind: i64) -> Option<Self> {
        Self::ALL.into_iter().find(|reset| *reset as i64 == kind)
    }

    /// Its name, the last part of a key of its period (FACT, the exe's `KResetType` strings).
    fn name(self) -> &'static str {
        match self {
            Self::Daily => "DailyReset",
            Self::Weekly => "WeeklyReset",
            Self::Monthly => "MonthlyReset",
            Self::Season => "SeasonReset",
            Self::Hourly => "HourlyReset",
            Self::ThreeHours => "ThreeHoursReset",
            Self::SixHours => "SixHoursReset",
        }
    }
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

/// The `served` row of the merchant `prefab` (ASCII case ignored).
fn served(prefab: &str) -> Option<&'static Served> {
    (merchants().iter()).find(|row| row.prefab.eq_ignore_ascii_case(prefab))
}

/// The key of the offer key `key` in the period of `reset` at `now` (Unix ms):
/// `<key>-<year>-<month>-<day>-<name>`, the date the next reset's in UTC
/// (`libretrv_world::crafting::next_reset`), its numbers unpadded and no hour even for the
/// hourly kinds (FACT: `FUN_1406fe530` formats `{0}-{1}-{2}-{3}-{4}` from the next reset's date;
/// OBSERVED `2026-11-1-MonthlyReset` and `2026-10-22-DailyReset` in the October hub entry, tf's
/// `2026-12-7-WeeklyReset`).
fn reset_key(key: &str, reset: Reset, now: i64) -> String {
    let next = libretrv_world::crafting::next_reset(reset as i64, now).unwrap_or(now);
    let date = time::OffsetDateTime::from_unix_timestamp(next.div_euclid(1000))
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH)
        .date();
    let (year, month, day) = (date.year(), u8::from(date.month()), date.day());
    format!("{key}-{year}-{month}-{day}-{}", reset.name())
}

/// The key the count and limit of an offer of own key `own` (f6) and reset kind `reset` (f10) go
/// by at `now`: `own` for no reset, never or an unknown kind (FACT, `FUN_1406fe530` sets f11 to
/// f6 then, and `FUN_1406fdb70` counts by f6 under f10 0), else its period's key
/// ([`reset_key`]); empty for an offer without a key (ours: OBSERVED on the Radiant Sovereign
/// merchant's 8 plain offers, uncounted).
fn period_key(own: &str, reset: i64, now: i64) -> String {
    match Reset::of(reset) {
        Some(reset) if !own.is_empty() => reset_key(own, reset, now),
        _ => own.to_owned(),
    }
}

/// `counts` without the keys of periods before `now`'s: a key ending in a reset kind's name is
/// kept only while it is that kind's current period's.
fn drop_past_periods(counts: &mut BTreeMap<String, i64>, now: i64) {
    let current: Vec<(String, String)> = (Reset::ALL.iter())
        .map(|reset| (format!("-{}", reset.name()), reset_key("", *reset, now)))
        .collect();
    counts.retain(|key, _| {
        (current.iter()).all(|(name, period)| !key.ends_with(name) || key.ends_with(period))
    });
}

/// The catalogs of `placed` at `now` as its spawn's 0x218 s1 f0 holds them, field for field as
/// the official spawn's (data/merchants.yaml): after its reset, each keyed offer's f11 its key and
/// the limits under the reset keys too; `fresh`, before it, every f11 empty and the limits under
/// the offers' own keys alone (OBSERVED wg, the Pinzo store's spawn; the hub-world golden's
/// pentapod).
fn placed_catalogs(placed: &Placed, now: i64, fresh: bool) -> Vec<Obj> {
    let text = |text: &str| Val::Str(text.to_owned());
    let catalog = |catalog: &PlacedCatalog| {
        let mut limits = BTreeMap::new();
        let mut offers = Vec::new();
        for offer in &catalog.offers {
            let reset_key = offer.reset.map(|reset| reset_key(&offer.key, reset, now));
            let reset_key = reset_key.filter(|_| !fresh);
            if let Some(limit) = offer.limit {
                let entry = Val::Obj(Obj::new().with(0, Val::Int(limit)));
                limits.insert(offer.key.clone(), entry.clone());
                if let Some(reset_key) = &reset_key {
                    limits.insert(reset_key.clone(), entry);
                }
            }
            let reset = offer.reset.map_or(0, |reset| reset as i64);
            let counted = reset_key.unwrap_or_else(|| offer.key.clone());
            let counted = if fresh { String::new() } else { counted };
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

/// The catalogs of the placed store `prefab` standing in `cell` at `now` (Unix ms) as its spawn's
/// 0x218 s1 f0 holds them: its data/merchants.yaml row's ([`placed_catalogs`], `fresh` before its
/// reset), one of them by the cell for a row marked `one` (ours: an FNV digest of the cell), else
/// its hub spawn's in `hub` with this period's keys ([`renew_keys`]); `None` for neither.
fn placed_store_catalogs(
    prefab: &str,
    cell: [i32; 3],
    hub: &HubStores,
    (now, fresh): (i64, bool),
) -> Option<Vec<Val>> {
    if let Some(row) = placed(prefab) {
        let mut catalogs = placed_catalogs(row, now, fresh);
        if row.one && !catalogs.is_empty() {
            let bytes = cell.into_iter().flat_map(i32::to_le_bytes);
            let digest = bytes.fold(0xCBF2_9CE4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
            });
            let pick = usize::try_from(digest % catalogs.len() as u64).unwrap_or(0);
            catalogs = vec![catalogs.swap_remove(pick)];
        }
        return Some(catalogs.into_iter().map(Val::Obj).collect());
    }
    let (catalogs, _) = renew_keys(hub.get(prefab)?.to_vec(), now);
    Some(catalogs)
}

/// The 0x218 of the placed store `prefab` standing in `cell` over its prefab's, its catalogs at
/// `now` (Unix ms) in s1 f0 ([`placed_store_catalogs`], `hub` the hub entries', `fresh` before its
/// reset to the player), framed as an update's component for its form-A spawn; `None` for a
/// prefab trvd has no catalogs for.
pub(super) fn placed_store_component(
    prefab: &str,
    cell: [i32; 3],
    hub: &HubStores,
    (now, fresh): (i64, bool),
) -> Option<Vec<u8>> {
    let catalogs = Val::List(placed_store_catalogs(prefab, cell, hub, (now, fresh))?);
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
/// its own and has none in data/merchants.yaml or in a hub entry (`hub`), whose window would end
/// the client's game (FACT `FUN_1403537b0`). `stores` is the install's
/// ([`libretrv_content::tables::NpcStores`]).
pub(super) fn shows_placed(
    stores: &libretrv_content::tables::NpcStores,
    hub: &HubStores,
    prefab: &str,
) -> bool {
    stores.catalogs(prefab) != Some(0) || placed(prefab).is_some() || hub.get(prefab).is_some()
}

/// The catalogs of the hub's and the geode hub's stores by prefab, ASCII lower case, as their
/// entries' spawns carry them inline ([`raw_catalogs_of`]), each prefab's first: what the same
/// merchant carries and sells from where it stands as a placed object (module docs).
#[derive(Debug, Default)]
pub(crate) struct HubStores(BTreeMap<String, Vec<Val>>);

impl HubStores {
    /// The stores of `entries`' spawns.
    pub(crate) fn of<'a>(entries: impl IntoIterator<Item = &'a HubEntry>) -> Self {
        let mut stores = BTreeMap::new();
        let spawns = entries.into_iter().flat_map(HubEntry::spawn_burst);
        for (prefab, catalogs) in spawns.filter_map(raw_catalogs_of) {
            if !catalogs.is_empty() {
                let prefab = prefab.trim_start_matches('!').to_ascii_lowercase();
                stores.entry(prefab).or_insert(catalogs);
            }
        }
        Self(stores)
    }

    /// The catalogs of the store `prefab` (ASCII case ignored), if a hub entry holds them.
    fn get(&self, prefab: &str) -> Option<&[Val]> {
        self.0.get(&prefab.to_ascii_lowercase()).map(Vec::as_slice)
    }
}

/// An offer of a catalog (module docs).
#[derive(Debug, Clone, PartialEq)]
struct Offer {
    item: String,
    count: i64,
    price: Material,
    key: String,
    /// Its own key (f6), which a weekly key is made of.
    own: String,
    /// Its reset kind (f10).
    reset: i64,
    /// The live event it is sold under (f5); none when empty.
    event: String,
    /// Whether it is a plain item for its price: f4 false, f9 empty, f15 0, a known reset kind
    /// and a requirement trvd tests ([`Offer::requires`]).
    plain: bool,
    /// Its f17 requirement, which the player must meet (`libretrv_world::requirements`), when it
    /// is one of [`TESTED`]'s kinds: the deco merchants' Mana Maximizers' `personalobjective` of
    /// `expertise_mysticism_08`, the Master's Good Karma crystals' objectives, `Profession` ranks
    /// and `setany` (FACT the hub entry); `None` for `none`.
    requires: Option<Requirement>,
    /// The collectables a player must hold for it to sell (f16, `{0: KCollectionType, 1: key}`):
    /// Cranny's and Granny's last of a set, free once the set's other five are held (INFERRED).
    needs: Vec<(i64, String)>,
    /// The store product it sells for a wallet currency instead (f9, with f15 1 credits or 2
    /// cubits, otherwise plain), which the window buys through the store's `RequestPurchase` of
    /// its book's product ([`WorldHost::npc_sale`]).
    product: Option<String>,
    /// Whether it is a club fixture for its price, plain but for f4, which the club's vault pays
    /// for and its `clubfixtures` gets (`club_fixtures`).
    fixture: bool,
}

/// A catalog of a merchant's 0x218 (module docs).
#[derive(Debug, Clone, PartialEq)]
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
    let (prefab, catalogs) = raw_catalogs_of(spawn)?;
    Some((prefab, parsed(&catalogs)))
}

/// [`catalogs_of`]'s catalogs as the spawn holds them, its 0x218 s1 f0.
fn raw_catalogs_of(spawn: &wire::WorldSpawnEntity) -> Option<(String, Vec<Val>)> {
    let prefab = spawn_prefab(spawn)?;
    let components = spawn_components(spawn);
    if spawn.asset_path.is_some() && !runs_behaviour(&components) {
        return None;
    }
    let store = (components.iter()).find(|view| view.wire() == NPC_STORE_COMPONENT)?;
    let catalogs = match store.get(1, 0) {
        Some(Val::List(catalogs)) => catalogs,
        _ => Vec::new(),
    };
    Some((prefab, catalogs))
}

/// The catalogs of a 0x218 s1 f0 (module docs).
fn parsed(catalogs: &[Val]) -> Vec<Catalog> {
    let catalogs = catalogs.iter().filter_map(|catalog| match catalog {
        Val::Obj(catalog) => Some(catalog_of(catalog)),
        _ => None,
    });
    catalogs.collect()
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
    let requires = match offer.get(0, 17) {
        None => Some(None),
        Some(Val::Obj(held)) => {
            requirement_of(held).map(|node| (node.kind != "none").then_some(node))
        }
        Some(_) => None,
    };
    let tested = requires
        .as_ref()
        .is_some_and(|node| node.as_ref().is_none_or(tests));
    let requires = requires.flatten();
    let reset = int(offer, 10).unwrap_or(0);
    let elsewhere = matches!(offer.get(0, 4), Some(Val::Bool(true) | Val::Int(1)));
    let known = reset == 0 || reset == NEVER || Reset::of(reset).is_some();
    let sold = known && tested;
    let needs = match offer.get(0, 16) {
        Some(Val::List(needs)) => needs.iter().filter_map(collectable_of).collect(),
        _ => Vec::new(),
    };
    let currency = int(offer, 15).unwrap_or(0);
    let rest_plain = sold && empty(9) && currency == 0;
    let fixture = elsewhere && rest_plain && text(0).starts_with(FIXTURE_PREFABS);
    let product = (sold && !elsewhere && !empty(9) && matches!(currency, CREDITS | CUBITS))
        .then(|| text(9).to_owned());
    // The key the counts go by (FACT `FUN_1406fdb70`).
    let key = if reset == 0 { text(6) } else { text(11) };
    Some(Offer {
        own: text(6).to_owned(),
        reset,
        event: text(5).to_owned(),
        item: text(0).to_owned(),
        count: int(offer, 1).unwrap_or(1),
        price: Material {
            prefab: text(2).to_owned(),
            count: int(offer, 3).unwrap_or(0),
        },
        key: key.to_owned(),
        plain: rest_plain && !elsewhere,
        requires,
        needs,
        product,
        fixture,
    })
}

/// The requirement kinds an offer may ask and still sell, which trvd tests as the client does
/// (`libretrv_world::requirements`): `setnone` holds with no children (OBSERVED on Granny's offers;
/// INFERRED none); any other kind (the stance recipes' `HasCollection`) is refused (ours).
const TESTED: [&str; 6] = [
    "none",
    "setnone",
    "setany",
    "setall",
    "personalobjective",
    "profession",
];

/// Whether every node of `node` is of a [`TESTED`] kind.
fn tests(node: &Requirement) -> bool {
    TESTED.contains(&node.kind.as_str()) && node.children.iter().all(tests)
}

/// The requirement a polymorphic f17 `held` holds, its kind lower-cased (`None` for one with no
/// kind). The holder reads as one section: the type's name (f0), its base object (f1, the failure
/// text), then its own fields; a set's f0 lists its children, each held the same way (OBSERVED, the
/// hub entry: the deco offers' `{0: "expertise_mysticism_08", 1: "", 2: 0, 3: 0}`, the Master's
/// `Profession {0: 5, 1: 2.0, 2: 0.0, 3: 0}` and `setany [PersonalObjective ...]`).
fn requirement_of(held: &Obj) -> Option<Requirement> {
    let fields = held.fields(0);
    let kind = match fields.first() {
        Some((0, Val::Str(kind))) => kind.to_ascii_lowercase(),
        _ => return None,
    };
    let base = fields
        .iter()
        .position(|(num, value)| *num == 1 && matches!(value, Val::Obj(_)))
        .map_or(fields.len(), |base| base + 1);
    let mut node = Requirement {
        kind,
        ..Requirement::default()
    };
    for (num, value) in &fields[base..] {
        let param = match value {
            Val::Int(value) => Param::Int(*value),
            Val::F32(value) => Param::Float(*value),
            Val::Str(text) => Param::Text(text.clone()),
            Val::List(children) if node.kind.starts_with("set") => {
                let children = children.iter().filter_map(|child| match child {
                    Val::Obj(child) => requirement_of(child),
                    _ => None,
                });
                node.children.extend(children);
                continue;
            }
            _ => continue,
        };
        node.fields.push((*num, param));
    }
    Some(node)
}

/// A collectable of an offer's f16, `{0: kind, 1: key, ..}`.
fn collectable_of(element: &Val) -> Option<(i64, String)> {
    let Val::Obj(element) = element else {
        return None;
    };
    match element.get(0, 1) {
        Some(Val::Str(key)) if !key.is_empty() => Some((int(element, 0)?, key.clone())),
        _ => None,
    }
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
    /// The live event it is sold under is not on.
    NotOn,
    /// The player lacks a collectable it needs (f16).
    Lacks,
    /// The player does not meet its requirement (f17).
    NotDone,
    /// The item would take the player past its carry limit
    /// (`libretrv_world::item_limits`).
    OverLimit,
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
            // Its row's, or a hub merchant's that trvd serves (module docs).
            let prefab = object.path.as_str();
            let sold = placed(prefab).is_some() || served(prefab).is_some();
            if !sold || !self.may_use(session, prefab) {
                return None;
            }
            let cell = object.cell.to_array();
            let catalogs = placed_store_catalogs(prefab, cell, self.hub_stores(), (now, false))?;
            return Some(parsed(&catalogs));
        }
        // A delve's armor forge, as a placed one (`delves`).
        let device = i64::try_from(merchant).ok();
        if let Some((prefab, cell)) = device.and_then(|id| self.hosted_device(session, id)) {
            placed(&prefab)?;
            let catalogs = placed_store_catalogs(&prefab, cell, self.hub_stores(), (now, false))?;
            return Some(parsed(&catalogs));
        }
        let spawn = self.entry_spawn(session, merchant)?;
        let (prefab, catalogs) = catalogs_of(spawn)?;
        let prefab = prefab.trim_start_matches('!');
        let served = served(prefab)?;
        if !self.may_use(session, prefab) {
            return None;
        }
        trace!(
            prefab,
            reason = served.reason,
            "a served merchant's catalogs"
        );
        Some(catalogs)
    }

    /// The 0x218 catalogs update of the store `prefab` standing in `cell` as `entity` that goes
    /// after its spawn where the store is not a placed object (a delve's armor forge, its
    /// data/merchants.yaml row's catalogs now); `None` for anything else.
    pub(super) fn placed_store_update(
        &self,
        prefab: &str,
        cell: [i32; 3],
        entity: u64,
    ) -> Option<RawMessage> {
        placed(prefab)?;
        let now = self.registry.wall_ms(std::time::Instant::now());
        let catalogs = placed_store_catalogs(prefab, cell, self.hub_stores(), (now, false))?;
        protocol::npc_store_catalogs_update(entity, catalogs)
            .inspect_err(|error| warn!(%error, entity, "a store's catalogs update did not build"))
            .ok()
    }

    /// The hub entries' store catalogs by prefab ([`HubStores`]), read at the first use.
    pub(super) fn hub_stores(&self) -> &HubStores {
        self.hub_stores.get_or_init(|| {
            let geode = self.geode.as_ref().map(|geode| geode.entry.as_ref());
            HubStores::of(std::iter::once(self.entry.as_ref()).chain(geode))
        })
    }

    /// Whether `session`'s player may use the store `prefab`: one asking `ClubMember`
    /// ([`libretrv_content::tables::NpcStores::members_only`]) only a member of the club whose
    /// world it stands in, as the requirement `clubmember` holds (module docs).
    fn may_use(&self, session: SessionId, prefab: &str) -> bool {
        if !self.registry.content().npc_stores.members_only(prefab) {
            return true;
        }
        let member = Requirement {
            kind: "clubmember".into(),
            ..Requirement::default()
        };
        let (lacks, never) = (|_: &RecipeItem| None::<bool>, |_: &str| false);
        let tests = (&lacks as _, &never as _, &never as _);
        let meets = (self.registry).meets(session, std::slice::from_ref(&member), tests, 0);
        if !meets {
            debug!(
                prefab,
                "a club member's store, used by a player of no rank there"
            );
        }
        meets
    }

    /// Whether `session`'s player meets an offer's requirement `node` at `wall`, Unix ms, as every
    /// gate tests it (`golden_thread::player_tests`); false out of a world.
    fn meets_offer(&self, session: SessionId, node: &Requirement, wall: i64) -> bool {
        let Some(member) = self.members.get(&session) else {
            return false;
        };
        let content = std::sync::Arc::clone(self.registry.content());
        let (completed, tagged, host) = super::golden_thread::player_tests(member, &content, wall);
        let lacks = |_: &RecipeItem| None::<bool>;
        let tests = (&lacks as _, &completed as _, &tagged as _);
        let node = std::slice::from_ref(node);
        (self.registry).meets_with(session, node, tests, (member.mastery.level, &host))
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

    /// Remembers `merchant` as the store `session`'s player has open, closing the one it had
    /// open before; a wandering store stands still for it (module docs).
    pub(super) fn open_merchant(&mut self, session: SessionId, merchant: u64) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let before = member.merchant.replace(EntityId(merchant));
        if let Some(before) = before.filter(|before| before.0 != merchant) {
            self.merchant_closed(session, before);
        }
        self.merchant_state(session, EntityId(merchant), true);
    }

    /// `session`'s player's `NotifyFinished ()`: its store closes, a wandering one wanders again.
    pub(crate) fn close_merchant(&mut self, session: SessionId) {
        let member = self.members.get_mut(&session);
        if let Some(merchant) = member.and_then(|member| member.merchant.take()) {
            self.merchant_closed(session, merchant);
        }
    }

    fn merchant_closed(&mut self, session: SessionId, merchant: EntityId) {
        self.merchant_state(session, merchant, false);
    }

    /// A wandering store `merchant` of `session`'s player's world opened (`open`) or closed: held
    /// still or let turn (`libretrv_world::npcs`), and its state told the player on the next tick
    /// ([`WorldHost::follow_store_clock`]); nothing for another store.
    fn merchant_state(&mut self, session: SessionId, merchant: EntityId, open: bool) {
        let world = self.registry.world_of(session);
        let instance = world.and_then(|world| self.registry.instance(world));
        let walks = instance.is_some_and(|instance| {
            let mut objects = instance.objects();
            let object = objects.find(|object| object.entity == Some(merchant));
            let brains = &self.registry.content().npc_brains;
            object.and_then(|object| brains.brain(&object.path)) == Some(WANDERER)
        });
        if !walks {
            return;
        }
        self.registry.hold_merchant(session, merchant, open);
        let state = if open {
            protocol::STORE_OPEN
        } else {
            protocol::STORE_IDLE
        };
        self.store_clock.due.push((session, merchant.0, state));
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
        // A currency offer was paid and counted at the store's purchase of its product
        // (`WorldHost::npc_sale`); its `Purchase`, which the authority answers without charging
        // (FACT `FUN_140700140`, f15 non-zero), changes nothing more (ours).
        let keyed = !offer.key.is_empty();
        let done = if keyed {
            protocol::purchase_completed(own, at, true)
        } else {
            protocol::purchase_completed_official(own, at)
        };
        if offer.product.is_some() {
            return self.deliver_frame(session, vec![done], Delivery::Reliable);
        }
        let mut counts = member.npc_purchases.clone();
        drop_past_periods(
            &mut counts,
            self.registry.wall_ms(std::time::Instant::now()),
        );
        if keyed {
            *counts.entry(offer.key.clone()).or_default() += 1;
        }
        let kept = serde_json::to_value(&counts).unwrap_or_default();
        let count = u32::try_from(offer.count).unwrap_or(0);
        // The item's carry limit: the daily wild mana stops at it (`libretrv_world::item_limits`).
        match self.registry.carry_room(store, session, &offer.item) {
            Ok(Some(room)) if room < u64::from(count) => return refuse(self, Refusal::OverLimit),
            Ok(_) => {}
            Err(error) => {
                warn!(%error, "a purchase's carry limit did not read");
                return refuse(self, Refusal::Items);
            }
        }
        let give = [ItemStack::new(&offer.item, count)];
        let starter = self.entry.starter_items();
        let commit = |store: &mut Store, filled: &[_], emptied: &[_]| {
            let extras = [(NPC_PURCHASES_KEY, &kept)];
            let stored =
                (store.profile()).set_extras_with_items(account, &extras, (filled, emptied));
            stored.map_err(|error| libretrv_world::GrantError::World(error.into()))
        };
        let take = [offer.price.clone()];
        // The goods are gained, their price no use (`bag`).
        let exchanged = self.moved_by(super::BagCause::Exchanged, |host| {
            (host.registry).exchange_items(store, account, (&take, &give), &starter, commit)
        });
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
        // One frame: the answer, the containers, then 0xA6 f15 for a keyed offer.
        self.end_pass();
        self.pass = Some(BTreeMap::new());
        self.deliver_frame(session, vec![done], Delivery::Reliable);
        self.route(held.events, None);
        match keyed.then(|| protocol::npc_purchases_update(own, &counts)) {
            Some(Ok(update)) => self.deliver_frame(session, vec![update], Delivery::Reliable),
            Some(Err(error)) => warn!(%error, "the purchase counts' update could not be built"),
            None => {}
        }
        self.end_pass();
    }

    /// The offer `at` of catalog `catalog` that `session`'s player may buy now, its key its
    /// period's.
    fn offer(&self, session: SessionId, catalog: u64, at: u64) -> Result<Offer, Refusal> {
        let member = self.members.get(&session).ok_or(Refusal::NoStore)?;
        let merchant = member.merchant.ok_or(Refusal::NoStore)?;
        let now = self.registry.wall_ms(std::time::Instant::now());
        let catalogs = (self.store_catalogs(session, merchant.0, now)).ok_or(Refusal::NoStore)?;
        let index = |i: u64| usize::try_from(i).unwrap_or(usize::MAX);
        let of = catalogs.get(index(catalog)).ok_or(Refusal::NoOffer)?;
        let offer = of.offers.get(index(at)).ok_or(Refusal::NoOffer)?;
        if !(offer.plain || offer.fixture || offer.product.is_some()) || !of.any {
            return Err(Refusal::NotPlain);
        }
        self.sellable(session, &catalogs, offer, &member.npc_purchases, now)
    }

    /// `offer` of `catalogs` with its key its period's at `now`, if it is on sale to `session`'s
    /// player and the count `counts` hold for that key is below its limit: its f5 event live now
    /// (the schedule trvd sends, `live_events`), every collectable of its f16 held, the limit the
    /// first catalog's map gives the key (the authority reads the first's, FACT `FUN_1406ff3a0`),
    /// else the spawn's own f11's, else f6's (FACT `FUN_1406fe400` copies f6's limit to a new
    /// period's key).
    fn sellable(
        &self,
        session: SessionId,
        catalogs: &[Catalog],
        offer: &Offer,
        counts: &BTreeMap<String, i64>,
        now: i64,
    ) -> Result<Offer, Refusal> {
        let live = self.live_events.as_deref().map(|events| events.at(now));
        let on =
            offer.event.is_empty() || live.is_some_and(|events| events.holds(&offer.event, true));
        if !on {
            return Err(Refusal::NotOn);
        }
        if !self.holds_all(session, &offer.needs) {
            return Err(Refusal::Lacks);
        }
        if let Some(node) = &offer.requires
            && !self.meets_offer(session, node, now)
        {
            return Err(Refusal::NotDone);
        }
        let key = period_key(&offer.own, offer.reset, now);
        let limits = catalogs.first().map(|first| &first.limits);
        let limit = limits.and_then(|limits| {
            (limits.get(&key))
                .or_else(|| limits.get(&offer.key))
                .or_else(|| limits.get(&offer.own))
        });
        let count = counts.get(&key).copied().unwrap_or(0);
        if !key.is_empty() && limit.is_some_and(|limit| count >= *limit) {
            return Err(Refusal::Limit);
        }
        Ok(Offer {
            key,
            ..offer.clone()
        })
    }

    /// The counts of `session`'s player after it buys the store product `product` of the tab
    /// `tab` at `now` (Unix ms), for [`WorldHost::buy`] to write with the purchase: `None` for a
    /// product of no NPC store's book, or one whose offer has no key. A book's product sells only
    /// while a merchant trvd serves is open and has an offer of it for a wallet currency (ours),
    /// on sale and below its limit as a `Purchase` is ([`WorldHost::sellable`]), whose key's count
    /// goes up by one, the past periods' keys dropped.
    ///
    /// # Errors
    ///
    /// [`PurchaseRefusal::ProductNotFound`] for a book's product no open merchant sells,
    /// [`PurchaseRefusal::NotAllowed`] for one off sale or at its limit.
    pub(super) fn npc_sale(
        &mut self,
        session: SessionId,
        (product, tab): (&str, &str),
        now: i64,
    ) -> Result<Option<BTreeMap<String, i64>>, PurchaseRefusal> {
        if !tab.starts_with(NPC_BOOKS) {
            return Ok(None);
        }
        let member = self.members.get(&session);
        let merchant = member.and_then(|member| Some((member, member.merchant?)));
        let catalogs = merchant.and_then(|(member, merchant)| {
            Some((member, self.store_catalogs(session, merchant.0, now)?))
        });
        let Some((member, catalogs)) = catalogs else {
            debug!(product, "an NPC store's product with no store open");
            return Err(PurchaseRefusal::ProductNotFound);
        };
        let offers = (catalogs.iter()).flat_map(|catalog| &catalog.offers);
        let mut sold = offers.filter(|offer| {
            (offer.product.as_deref()).is_some_and(|sold| sold.eq_ignore_ascii_case(product))
        });
        let Some(offer) = sold.next() else {
            debug!(
                product,
                "an NPC store's product its open merchant does not sell"
            );
            return Err(PurchaseRefusal::ProductNotFound);
        };
        let mut counts = member.npc_purchases.clone();
        let offer = match self.sellable(session, &catalogs, offer, &counts, now) {
            Ok(offer) => offer,
            Err(refusal) => {
                debug!(?refusal, product, "an NPC store's product refused");
                self.count_refused(&refusal);
                return Err(PurchaseRefusal::NotAllowed);
            }
        };
        if offer.key.is_empty() {
            return Ok(None);
        }
        drop_past_periods(&mut counts, now);
        *counts.entry(offer.key).or_default() += 1;
        Ok(Some(counts))
    }

    /// Whether `session`'s player holds every collectable of `needs`, as its collections window
    /// shows them (`PlayerBuilder::earned_of`, the all-collections switch holding all).
    fn holds_all(&self, session: SessionId, needs: &[(i64, String)]) -> bool {
        let Some(member) = self.members.get(&session) else {
            return needs.is_empty();
        };
        let (players, collected) = (self.entry.players(), &member.collected);
        needs.iter().all(|(kind, key)| {
            let key = players.collectable_key(*kind, key).unwrap_or(key);
            collected.all || players.earned_of(collected, *kind, key)
        })
    }

    /// `session`'s player bought an NPC store's product: its counts are now `counts`
    /// ([`WorldHost::npc_sale`]), kept and shown in 0xA6 f15.
    pub(super) fn npc_sold(&mut self, session: SessionId, counts: BTreeMap<String, i64>) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let own = member.entity.0;
        match protocol::npc_purchases_update(own, &counts) {
            Ok(update) => self.deliver_frame(session, vec![update], Delivery::Reliable),
            Err(error) => warn!(%error, "the purchase counts' update could not be built"),
        }
        if let Some(member) = self.members.get_mut(&session) {
            member.npc_purchases = counts;
        }
    }

    /// The spawns of the merchants trvd serves that `session`'s player's world shows: the hub
    /// entry's in the hub, the geode hub entry's in the geode hub, none elsewhere (ours).
    fn shown_merchants(&self, session: SessionId) -> Vec<&wire::WorldSpawnEntity> {
        let world = self.registry.world_of(session);
        let Some(instance) = world.and_then(|world| self.registry.instance(world)) else {
            return Vec::new();
        };
        let entry = match (instance.kind(), &self.geode) {
            (WorldKind::GeodeHub, Some(geode)) => &geode.entry,
            (WorldKind::Hub, _) => &self.entry,
            _ => return Vec::new(),
        };
        let served = |spawn: &&wire::WorldSpawnEntity| {
            let Some((prefab, _)) = catalogs_of(spawn) else {
                return false;
            };
            let prefab = prefab.trim_start_matches('!');
            merchants()
                .iter()
                .any(|row| row.prefab.eq_ignore_ascii_case(prefab))
        };
        entry.spawn_burst().filter(served).collect()
    }

    /// Tells `session`'s player's served merchants' stores their reset once it is in play:
    /// `OnDailyReset`, then each one's catalogs with this period's keys where its spawn holds
    /// others ([`store_reset_frame`]); and the placed stores' held for its entry
    /// ([`WorldHost::store_shown`]).
    pub(super) fn tell_stores(&mut self, session: SessionId) {
        let now = self.registry.wall_ms(std::time::Instant::now());
        let shown = self.shown_merchants(session).into_iter();
        let mut frame: Vec<RawMessage> = shown
            .flat_map(|spawn| store_reset_frame(spawn, now))
            .collect();
        self.store_clock.entered.insert(session);
        let held = self.store_clock.held.remove(&session).unwrap_or_default();
        for (entity, prefab, cell) in held {
            frame.extend(placed_reset_frame(entity, &prefab, cell, now));
        }
        if !frame.is_empty() {
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
    }

    /// Whether `to` was told the reset of the placed store `entity` ([`WorldHost::store_shown`]):
    /// its spawn then carries this period's keys, before it the pre-reset form.
    pub(super) fn store_reset_told(&self, to: SessionId, entity: Option<EntityId>) -> bool {
        let told = self.store_clock.told.get(&to);
        entity.is_some_and(|entity| told.is_some_and(|told| told.contains(&entity.0)))
    }

    /// What follows the spawn of the placed object `object` to `to` in its frame where it is a
    /// store: a store NPC's activation ([`protocol::store_activation`]), then, the first time `to`
    /// is shown it, `OnDailyReset` and the update of the keys its reset renews
    /// ([`placed_reset_frame`]). A placeable store shown before `to`'s entry (its client's load)
    /// is told its reset with the entry instead ([`WorldHost::tell_stores`]); a re-sent spawn gets
    /// none (OBSERVED wg: one reset a store and player, 0 to 1.18 s after the spawn, the Pinzo's
    /// event before its update; the start pad's forge with the entry, its merchant before it).
    pub(super) fn store_shown(&mut self, to: SessionId, object: &ObjectView) -> Vec<RawMessage> {
        let (Some(entity), prefab) = (object.entity, object.path.as_str()) else {
            return Vec::new();
        };
        if placed(prefab).is_none() && self.hub_stores().get(prefab).is_none() {
            return Vec::new();
        }
        let content = std::sync::Arc::clone(self.registry.content());
        let brain = content.npc_brains.brain(prefab);
        let slow = content.data.tuning().ai.walk_slow;
        let activation = match brain {
            Some(WANDERER) => Some(protocol::store_activation(entity.0, true, slow)),
            Some("immobile") => Some(protocol::store_activation(entity.0, false, slow)),
            _ => None,
        };
        let mut after: Vec<RawMessage> = activation.into_iter().collect();
        let clock = &mut self.store_clock;
        if !clock.told.entry(to).or_default().insert(entity.0) {
            return after;
        }
        let cell = object.cell.to_array();
        if clock.entered.contains(&to) || brain.is_some() {
            let now = self.registry.wall_ms(std::time::Instant::now());
            after.extend(placed_reset_frame(entity.0, prefab, cell, now));
        } else {
            let held = clock.held.entry(to).or_default();
            held.push((entity.0, prefab.to_owned(), cell));
        }
        after
    }

    /// Follows the stores' clock at `now`, every [`STORE_LOOK`] at most: at each daily reset
    /// every player of a world with served merchants is told their stores' reset (as
    /// [`WorldHost::tell_stores`]; FACT, the authority's `FUN_1406fe100` sends `OnDailyReset`
    /// and renews every offer's key at the daily reset), and when an event an offer of a store
    /// names starts or ends, `OnEventStarted (name)` or `OnEventEnded (name)` on that store (FACT,
    /// `FUN_1406fded0`: once a store, for the first offer naming it). The first look only reads.
    pub(super) fn follow_store_clock(&mut self, now: std::time::Instant) {
        // The wandering stores' states, a tick after their begins and ends (`merchant_state`).
        for (session, store, state) in std::mem::take(&mut self.store_clock.due) {
            if self.members.contains_key(&session) {
                let told = protocol::store_state(store, state);
                self.deliver_frame(session, vec![told], Delivery::Reliable);
            }
        }
        let wall = self.registry.wall_ms(now);
        let members = &self.members;
        let clock = &mut self.store_clock;
        if clock.next_look.is_some_and(|next| wall < next) {
            return;
        }
        clock.next_look = Some(wall + STORE_LOOK);
        let here = |session: &SessionId| members.contains_key(session);
        clock.told.retain(|session, _| here(session));
        clock.held.retain(|session, _| here(session));
        clock.entered.retain(here);
        let next = libretrv_world::crafting::next_reset(Reset::Daily as i64, wall);
        let reset = clock.next_reset.is_some_and(|due| wall >= due);
        if reset || clock.next_reset.is_none() {
            clock.next_reset = next;
        }
        let named = self.offer_events();
        let live = self.live_events.as_deref().map(|events| events.at(wall));
        let on: BTreeSet<String> = (named.iter())
            .filter(|event| live.as_ref().is_some_and(|live| live.holds(event, true)))
            .cloned()
            .collect();
        let before = self
            .store_clock
            .live
            .replace(on.clone())
            .unwrap_or_else(|| on.clone());
        let started: Vec<&String> = on.difference(&before).collect();
        let ended: Vec<&String> = before.difference(&on).collect();
        if !reset && started.is_empty() && ended.is_empty() {
            return;
        }
        let sessions: Vec<SessionId> = self.members.keys().copied().collect();
        for session in sessions {
            let mut frame = Vec::new();
            for spawn in self.shown_merchants(session) {
                let Some(entity) = spawn.entity_id else {
                    continue;
                };
                if reset {
                    frame.extend(store_reset_frame(spawn, wall));
                }
                let names = offer_events_of(spawn);
                let changes = [(ON_EVENT_STARTED, &started), (ON_EVENT_ENDED, &ended)];
                for (told, events) in changes {
                    let events = events.iter().filter(|event| names.contains(event.as_str()));
                    let events = events.map(|event| protocol::npc_store_event(entity, told, event));
                    frame.extend(events);
                }
            }
            if !frame.is_empty() {
                self.deliver_frame(session, frame, Delivery::Reliable);
            }
        }
    }

    /// The events the offers of the served merchants of the hub's and geode hub's entries name
    /// (f5).
    fn offer_events(&self) -> BTreeSet<String> {
        let geode = self.geode.as_ref().map(|geode| &geode.entry);
        let entries = std::iter::once(&self.entry).chain(geode);
        let spawns = entries.flat_map(|entry| entry.spawn_burst());
        let served = spawns.filter(|spawn| {
            catalogs_of(spawn).is_some_and(|(prefab, _)| {
                let prefab = prefab.trim_start_matches('!');
                merchants()
                    .iter()
                    .any(|row| row.prefab.eq_ignore_ascii_case(prefab))
            })
        });
        served.flat_map(offer_events_of).collect()
    }
}

/// How often the stores' clock is looked at, in ms ([`WorldHost::follow_store_clock`]; ours).
const STORE_LOOK: i64 = 10_000;

/// What the stores' clock last saw ([`WorldHost::follow_store_clock`]), and what each player was
/// told of the placed stores ([`WorldHost::store_shown`]).
#[derive(Debug, Default)]
pub(crate) struct StoreClock {
    /// When it is looked at next (Unix ms); `None` before the first look.
    next_look: Option<i64>,
    /// The next daily reset (Unix ms).
    next_reset: Option<i64>,
    /// The events the stores' offers name that were live; `None` before the first look.
    live: Option<BTreeSet<String>>,
    /// The placed stores each player was told the reset of, or will be at its entry, by entity.
    told: BTreeMap<SessionId, BTreeSet<u64>>,
    /// The resets held for each player's entry: each store's entity, prefab and cell.
    held: BTreeMap<SessionId, Vec<(u64, String, [i32; 3])>>,
    /// The players whose client has loaded its world.
    entered: BTreeSet<SessionId>,
    /// The wandering stores' states the next tick tells: the player, the store and its state.
    due: Vec<(SessionId, u64, i64)>,
}

/// The events the offers of `spawn`'s inline 0x218 name (f5).
fn offer_events_of(spawn: &wire::WorldSpawnEntity) -> BTreeSet<String> {
    let catalogs = catalogs_of(spawn)
        .map(|(_, catalogs)| catalogs)
        .unwrap_or_default();
    let offers = catalogs.into_iter().flat_map(|catalog| catalog.offers);
    offers
        .map(|offer| offer.event)
        .filter(|event| !event.is_empty())
        .collect()
}

/// What tells the store of `spawn` its reset at `now`: `OnDailyReset ()`, then an update of its
/// 0x218 s1 f0, its catalogs with each keyed offer's f11 this period's key and the first catalog's
/// limits holding it ([`refreshed_catalogs`]), when its spawn holds another (OBSERVED tf: on every
/// hub store 0 to 1.4 s after its spawn; wg: the event before the update).
fn store_reset_frame(spawn: &wire::WorldSpawnEntity, now: i64) -> Vec<RawMessage> {
    let Some(entity) = spawn.entity_id else {
        return Vec::new();
    };
    let update = refreshed_catalogs(spawn, now).and_then(|catalogs| {
        protocol::npc_store_catalogs_update(entity, catalogs)
            .inspect_err(|error| warn!(%error, entity, "a store's catalogs update did not build"))
            .ok()
    });
    let reset = protocol::npc_store_event(entity, ON_DAILY_RESET, "");
    std::iter::once(reset).chain(update).collect()
}

/// The 0x218 s1 f0 of `spawn` with its keys renewed at `now` ([`renew_keys`]); `None` when no key
/// changed.
fn refreshed_catalogs(spawn: &wire::WorldSpawnEntity, now: i64) -> Option<Vec<Val>> {
    let components = spawn_components(spawn);
    let store = (components.iter()).find(|view| view.wire() == NPC_STORE_COMPONENT)?;
    let Some(Val::List(catalogs)) = store.get(1, 0) else {
        return None;
    };
    let (catalogs, changed) = renew_keys(catalogs, now);
    changed.then_some(catalogs)
}

/// `catalogs`, a store's 0x218 s1 f0, with each offer of a key and a reset kind keyed by its
/// period's at `now` ([`period_key`]), the first catalog's limits holding that key at the limit of
/// its f6 (else its old f11's) where they hold none (FACT, `FUN_1406fe400`); and whether a key
/// changed.
fn renew_keys(mut catalogs: Vec<Val>, now: i64) -> (Vec<Val>, bool) {
    let mut changed = false;
    let mut renewed: Vec<(String, String, String)> = Vec::new();
    for catalog in &mut catalogs {
        let Val::Obj(catalog) = catalog else {
            continue;
        };
        let Some(Val::List(offers)) = catalog.get(0, 0).cloned() else {
            continue;
        };
        let offers = offers.into_iter().map(|offer| {
            let Val::Obj(mut fields) = offer else {
                return offer;
            };
            let text = |num| match fields.get(0, num) {
                Some(Val::Str(text)) => text.clone(),
                _ => String::new(),
            };
            let (own, old) = (text(6), text(11));
            let reset = int(&fields, 10).unwrap_or(0);
            let key = period_key(&own, reset, now);
            if Reset::of(reset).is_some() && !own.is_empty() && key != old {
                fields.put(0, 11, Val::Str(key.clone()));
                renewed.push((key, own, old));
                changed = true;
            }
            Val::Obj(fields)
        });
        catalog.put(0, 0, Val::List(offers.collect()));
    }
    // The limits are the first catalog's.
    if let Some(Val::Obj(first)) = catalogs.first_mut()
        && let Some(Val::StrMap(mut limits)) = first.get(0, 1).cloned()
    {
        for (key, own, old) in renewed {
            let held = |name: &str| limits.iter().find(|(held, _)| held == name);
            if held(&key).is_some() {
                continue;
            }
            if let Some((_, limit)) = held(&own).or_else(|| held(&old)).cloned() {
                limits.push((key, limit));
            }
        }
        first.put(0, 1, Val::StrMap(limits));
    }
    (catalogs, changed)
}

/// What tells the placed store `prefab` of `entity` standing in `cell` its reset at `now`:
/// `OnDailyReset ()`, then the update of its 0x218 s1 f0 after the reset where its keys differ
/// from its spawn's pre-reset ones ([`placed_catalogs`]; OBSERVED wg: the Pinzo store's f11 and
/// monthly limits; none for the merchants and the forge, whose keys were current).
fn placed_reset_frame(entity: u64, prefab: &str, cell: [i32; 3], now: i64) -> Vec<RawMessage> {
    let reset = protocol::npc_store_event(entity, ON_DAILY_RESET, "");
    let hub = HubStores::default();
    let fresh = placed_store_catalogs(prefab, cell, &hub, (now, true));
    let renewed = placed_store_catalogs(prefab, cell, &hub, (now, false));
    let update = renewed.filter(|renewed| Some(renewed) != fresh.as_ref());
    let update = update.and_then(|catalogs| {
        protocol::npc_store_catalogs_update(entity, catalogs)
            .inspect_err(|error| warn!(%error, entity, "a store's catalogs update did not build"))
            .ok()
    });
    std::iter::once(reset).chain(update).collect()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use super::*;
    use crate::world::content::{CapturedEntryContent, HubEntry, PlayerBuilder};

    /// The install `TRV_INSTALL` names and the hub entry `TRV_PRIVATE_ENTRY` names, if both are
    /// set and there: the October hub's `.built.` entry, whose merchants are whole entities, or the
    /// December one (2026-12-05), whose merchants are spawns over their prefabs carrying their
    /// catalogs and behaviour host as overrides. Both stand the same merchants.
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
        let install = libretrv_content::Install::open(&root).expect("the install opens");
        let stats = crate::world::content::BaseStats::of(libretrv_world::data::Data::builtin());
        let players = Arc::new(PlayerBuilder::load(&install, stats).expect("the players load"));
        let entry = HubEntry::new(&file, players, Some(0)).expect("the entry builds");
        Some((root, entry))
    }

    /// The f15 currency of each offer of `catalogs` (a 0x218 s1 f0) by its f9 product.
    fn currencies(catalogs: &[Val]) -> BTreeMap<String, i64> {
        let offers = catalogs.iter().flat_map(|catalog| match catalog {
            Val::Obj(catalog) => match catalog.get(0, 0) {
                Some(Val::List(offers)) => offers.clone(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        });
        let currency = |offer: Val| {
            let Val::Obj(offer) = offer else {
                return None;
            };
            match offer.get(0, 9) {
                Some(Val::Str(product)) if !product.is_empty() => {
                    Some((product.clone(), int(&offer, 15)?))
                }
                _ => None,
            }
        };
        offers.filter_map(currency).collect()
    }

    /// An Uplands buff merchant carries one of its five scroll catalogs, by its cell: the same at
    /// every spawn there, each of the five somewhere.
    #[test]
    fn a_one_catalog_merchant_carries_its_cells_catalog() {
        let hub = HubStores::default();
        let prefab = "npc/giantlands/merchant_lower_buffs";
        let first_item = |cell: [i32; 3]| {
            let catalogs = placed_store_catalogs(prefab, cell, &hub, (0, false)).unwrap();
            assert_eq!(catalogs.len(), 1);
            let catalog = parsed(&catalogs).remove(0);
            catalog.offers[0].item.clone()
        };
        let at = [-1439, 60, 357];
        assert_eq!(first_item(at), first_item(at));
        let kinds: BTreeSet<String> = (0..40).map(|n| first_item([n * 37, 60, -n * 11])).collect();
        assert_eq!(kinds.len(), 5, "{kinds:?}");
    }

    /// Every fishing and Good Karma adventure crystal of the install (an item with an adventure
    /// under `item/consumable/fishingdailies/` or `item/consumable/martialarts/dailies/`: the
    /// census's 15 fishing dailies and 12 Good Karma crystals) is a plain offer of a merchant
    /// trvd serves in the hub entry: Freshwater Fran's and the Master's, the official sources.
    #[test]
    fn every_daily_crystal_is_sold_by_a_served_merchant() {
        const CRYSTALS: [&str; 2] = [
            "item/consumable/fishingdailies/",
            "item/consumable/martialarts/dailies/",
        ];
        let Some((root, entry)) = install_and_entry() else {
            return;
        };
        let content = crate::world::tables::from_install(&root).expect("the content loads");
        let crystals: BTreeSet<String> = (content.items.items.iter())
            .filter(|item| item.adventure.is_some())
            .map(|item| item.path.to_ascii_lowercase())
            .filter(|path| CRYSTALS.iter().any(|prefix| path.starts_with(prefix)))
            .collect();
        assert_eq!(crystals.len(), 27, "{crystals:?}");
        let sold: BTreeSet<String> = (entry.spawn_burst())
            .filter_map(catalogs_of)
            .filter(|(prefab, _)| served(prefab.trim_start_matches('!')).is_some())
            .flat_map(|(_, catalogs)| catalogs)
            .flat_map(|catalog| catalog.offers)
            .filter(|offer| offer.plain)
            .map(|offer| offer.item.to_ascii_lowercase())
            .collect();
        let unsold: Vec<&String> = crystals.difference(&sold).collect();
        assert!(unsold.is_empty(), "no served merchant sells {unsold:?}");
    }

    /// Every merchant data/merchants.yaml serves stands in the hub entry with a catalog of f4 -1
    /// whose first offer trvd sells gives an item the install holds or a collectable trvd grants:
    /// a plain one for an item it holds, or one for a wallet currency whose product
    /// data/store.yaml's NPC_STORE_* books hold; every currency offer of a served merchant is in
    /// those books at its price in its own currency (f15 1 credits, 2 cubits), so the store's
    /// purchase in the currency the window sends takes the price the window showed; and every
    /// book product gives items the install holds and collectables trvd grants. Every problem
    /// is listed, so a new hub entry shows all its gaps in one run.
    #[test]
    fn every_served_row_sells_its_first_offer() {
        use libretrv_content::tables::collection_type::{MOUNT, PET, SKIN, WINGS};
        // The rows read without the install.
        assert!(merchants().iter().all(|row| !row.reason.is_empty()));
        let store: serde_norway::Value =
            serde_norway::from_str(include_str!("../../../../../data/store.yaml")).unwrap();
        let rows = (store["products"].as_sequence().unwrap())
            .iter()
            .filter(|row| {
                row["tab"]
                    .as_str()
                    .is_some_and(|tab| tab.starts_with(NPC_BOOKS))
            });
        let books: BTreeMap<String, (i64, i64)> = rows
            .clone()
            .map(|row| {
                let price = |currency: &str| row[currency].as_i64().unwrap_or(0);
                let id = row["id"].as_str().unwrap().to_owned();
                (id, (price("credits"), price("cubits")))
            })
            .collect();
        let Some((root, entry)) = install_and_entry() else {
            return;
        };
        let content = crate::world::tables::from_install(&root).expect("the content loads");
        // Granny's Knitting Kit unlocks one of the Cranny collectables when used (`unlocks`).
        let kit = content
            .items
            .get("item/unlocker/granny")
            .expect("the Knitting Kit");
        assert!(kit.unlock_one && !kit.unlocks.is_empty());
        let players = entry.players();
        let granted = |kind: i64, key: &str| players.collectable_key(kind, key).is_some();
        let known = |prefab: &str| {
            let skin = prefab.strip_prefix("skins/");
            content.items.get(prefab).is_some() || skin.is_some_and(|skin| granted(SKIN, skin))
        };
        let mut problems = Vec::new();
        for row in rows {
            let id = row["id"].as_str().unwrap_or_default();
            for (prefab, _) in row["items"].as_mapping().into_iter().flatten() {
                if !known(prefab.as_str().unwrap()) {
                    problems.push(format!("{id}: {prefab:?} unknown"));
                }
            }
            for (grant, targets) in row["grants"].as_mapping().into_iter().flatten() {
                let kind = match grant.as_i64() {
                    Some(2) => PET,
                    Some(3) => MOUNT,
                    Some(8) => SKIN,
                    Some(12) => WINGS,
                    _ => continue,
                };
                let one = targets.as_str().into_iter();
                let many = targets.as_sequence().into_iter().flatten();
                for target in one.chain(many.filter_map(|target| target.as_str())) {
                    if !granted(kind, target) {
                        problems.push(format!("{id}: {target} not granted"));
                    }
                }
            }
        }
        for row in merchants() {
            let spawn = entry.spawn_burst().find_map(|spawn| {
                let (prefab, catalogs) = raw_catalogs_of(spawn)?;
                prefab
                    .trim_start_matches('!')
                    .eq_ignore_ascii_case(&row.prefab)
                    .then_some(catalogs)
            });
            let Some(raw) = spawn else {
                problems.push(format!("{}: no spawn with a catalog", row.prefab));
                continue;
            };
            let (catalogs, currencies) = (parsed(&raw), currencies(&raw));
            let offers =
                (catalogs.iter().filter(|catalog| catalog.any)).flat_map(|catalog| &catalog.offers);
            let mut sold = offers
                .clone()
                .filter(|offer| offer.plain || offer.product.is_some());
            match sold.next() {
                None => problems.push(format!("{}: no offer trvd sells", row.prefab)),
                Some(offer) => {
                    let paid = offer.product.is_some() || known(&offer.price.prefab);
                    if !known(&offer.item) || !paid {
                        problems.push(format!("{}: {offer:?}", row.prefab));
                    }
                }
            }
            for offer in offers.filter(|offer| offer.product.is_some()) {
                let product = offer.product.as_deref().unwrap_or_default();
                let Some((credits, cubits)) = books.get(product).copied() else {
                    problems.push(format!("{}: {product}: no book", row.prefab));
                    continue;
                };
                let currency = currencies.get(product).copied().unwrap_or(0);
                let booked = if currency == CREDITS { credits } else { cubits };
                if booked != offer.price.count {
                    let price = offer.price.count;
                    let what = format!("{price} in currency {currency}, the book {booked}");
                    problems.push(format!("{}: {product}: {what}", row.prefab));
                }
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// The deco merchants' Mana Maximizer sells once the MYSTICISM questline's step 08 is done:
    /// its f17 `personalobjective` reads as that objective (FACT, the entry).
    #[test]
    fn the_deco_mana_maximizers_need_the_mysticism_questline() {
        let Some((_, entry)) = install_and_entry() else {
            return;
        };
        for deco in 1..=3 {
            let prefab = format!("npc/hub/merchant_mysticism_deco_{deco}");
            let catalogs = entry.spawn_burst().find_map(|spawn| {
                let (path, catalogs) = catalogs_of(spawn)?;
                path.trim_start_matches('!')
                    .eq_ignore_ascii_case(&prefab)
                    .then_some(catalogs)
            });
            let offers = catalogs
                .iter()
                .flatten()
                .flat_map(|catalog| &catalog.offers);
            let mut maximizers = offers.filter(|offer| offer.item.contains("mana_expansion"));
            let gated = maximizers.next().filter(|offer| offer.plain);
            let node = gated.and_then(|offer| offer.requires.as_ref());
            let objective = node.and_then(|node| match node.param(0) {
                Some(Param::Text(id)) if node.kind == "personalobjective" => Some(id.as_str()),
                _ => None,
            });
            assert_eq!(objective, Some("expertise_mysticism_08"), "{prefab}");
        }
    }
}
