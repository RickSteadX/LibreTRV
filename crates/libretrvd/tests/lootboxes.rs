//! Lockboxes end to end: libretrv-client sends what the real client sends for a box in its bag, its
//! use (`BeginOrQueueInteraction`) and the LOOT BOX window's OPEN (`Upgrade (0)` on the box's
//! 0x1E2). The boxes and their tags are made up, and so are the tables ([`TABLES`]) but in the
//! first test, whose are data/lootboxes.yaml's, and the two install-gated ones, which open and
//! use the install's own boxes. A recipe stash's and a dragon soul's `Consume` are sent too.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use libretrv_client::{NetEvent, NetParam, Session};
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::typed::Message;
use libretrv_content::tables::{
    BadgeGroup, BadgeTable, BadgeTier, Claim, Claims, Collectable, CollectionBonus, Gem, GemTier,
    GemTiers, Goal, ItemCatalog, ItemDef, Lockbox, Material, Modifier, PowerRankTable,
    RandomUnlock, Recipe, RecipeBook, UnlockRule, collection_type, item_rarity, item_type,
    lockbox_rule,
};
use libretrv_entity::{Change, ComponentView, EntityView, Obj, ObjectBuilder, UpdateView, Val};
use libretrv_store::ItemRow;
use libretrv_world::WorldContent;
use libretrv_world::inventory::ContainerKind;
use libretrv_world::lootbox::{LootboxBook, LootboxData};
use libretrvd::world::content::{BaseStats, PlayerBuilder};
use libretrvd::world::net_event::encode_params;
use serde_json::json;

use support::e2e::*;
use support::*;

const GLYPH: u64 = 900_000_000_000_791;
const CHEST: &str = "item/lootbox/zq_chest";
const ORE: &str = "item/crafting/zq_ore";
/// The made-up gems' tier, whose record holds one level.
const GEM_TIER: i64 = 109;
/// The made-up plain gems' tier, whose record holds one level.
const PLAIN_TIER: i64 = 10;

/// Tables of the chest's tags, each tier's one row the ore, 2 common, 3 uncommon and 4 rare.
const TABLES: &str = "
split: {src: ours, common: 86, uncommon: 13, rare: 1}
amounts: {src: ours, material: {common: [1, 1], uncommon: [1, 1], rare: [1, 1]}, other: [1, 1]}
tables:
  zq_common: {src: ours, rows: [{p: 1, item: item/crafting/zq_ore, n: [2, 2]}]}
  zq_uncommon: {src: ours, rows: [{p: 1, item: item/crafting/zq_ore, n: [3, 3]}]}
  zq_rare: {src: ours, rows: [{p: 1, item: item/crafting/zq_ore, n: [4, 4]}]}
";

/// An item RPC's `payload·00` of `values`.
fn payload(values: &[NetParam]) -> NetParam {
    let mut payload = encode_params(values);
    payload.push(0x00);
    NetParam::text(payload)
}

/// A made-up chest in the bag's category that opens free over every tier, its tags
/// `zq_common`, `zq_uncommon` and `zq_rare`, its components the Chaos Chest's (0x62 and 0x68, so
/// that the adventure mode's quick slots take it).
fn chest() -> ItemDef {
    let free = UnlockRule {
        kind: lockbox_rule::FREE,
        tiers: (0, 2),
        costs: Vec::new(),
        step: 0,
        patron: 0,
    };
    let lockbox = Lockbox {
        rules: vec![free],
        tiers: ["zq_common", "zq_uncommon", "zq_rare"].map(str::to_owned),
    };
    ItemDef {
        category: "Items".into(),
        lockbox: Some(lockbox),
        components: vec![0x00, 0x62, 0x68, 0x1E2, 0x4A],
        ..ItemDef::new(CHEST)
    }
}

/// A made-up material at `path`.
fn crafting(path: &str, stackable: bool) -> ItemDef {
    ItemDef {
        category: "Crafting".into(),
        stackable,
        ..ItemDef::new(path)
    }
}

/// A made-up gem at `path` of rarity `rarity`, its 0x2D2 tier its name's `_t<n>`.
fn gem(path: &str, rarity: i64) -> ItemDef {
    let tier = path.rsplit_once("_t").and_then(|(_, n)| n.parse().ok());
    let gem = Gem {
        tier: tier.unwrap(),
        colours: Vec::new(),
        class: -1,
        level: -1,
        pool: Vec::new(),
        more: Vec::new(),
        augments: Vec::new(),
    };
    ItemDef {
        category: "Gems".into(),
        rarity,
        gem: Some(gem),
        ..ItemDef::new(path)
    }
}

/// A stored row of `count` of `prefab` in slot `slot` of `kind`.
fn row(kind: ContainerKind, slot: u32, prefab: &str, count: u32) -> ItemRow {
    let (container, prefab, data) = (kind.index(), prefab.to_owned(), None);
    ItemRow {
        container,
        slot,
        prefab,
        count,
        data,
    }
}

/// A libretrv-client of a player holding `rows` and its profile's `extra`, logged in through a tap to
/// a trvd whose items are `items`, whose gem tiers are [`GEM_TIER`] and [`PLAIN_TIER`] and whose
/// lockbox tables are `data`'s; its own entity id.
async fn start(
    items: Vec<ItemDef>,
    data: &LootboxData,
    rows: Vec<ItemRow>,
    extra: serde_json::Value,
) -> (Harness, Tap, Session, u64) {
    let catalog = ItemCatalog::from_items(items);
    let one_level = GemTier {
        highest_level: 1,
        ..GemTier::default()
    };
    let tiers = BTreeMap::from([GEM_TIER, PLAIN_TIER].map(|tier| (tier, one_level.clone())));
    let tiers = GemTiers { tiers };
    let book = LootboxBook::load(&catalog, &tiers, data);
    let placeholder = Arc::unwrap_or_clone(libretrvd::world::tables::placeholder());
    let content = placeholder
        .with_items(catalog)
        .with_gem_tiers(tiers)
        .with_lootboxes(book);
    start_in(Arc::new(content), rows, extra, &[]).await
}

/// [`start`] with the content `content`, the player having learnt the recipes `learnt`.
async fn start_in(
    content: Arc<WorldContent>,
    rows: Vec<ItemRow>,
    extra: serde_json::Value,
    learnt: &'static [&'static str],
) -> (Harness, Tap, Session, u64) {
    start_with_hub(content, rows, (extra, learnt), None).await
}

/// [`start_in`], the hub entry `hub` (else the harness's).
async fn start_with_hub(
    content: Arc<WorldContent>,
    rows: Vec<ItemRow>,
    (extra, learnt): (serde_json::Value, &'static [&'static str]),
    hub: Option<Arc<libretrvd::HubEntry>>,
) -> (Harness, Tap, Session, u64) {
    let prepare = move |store: &mut libretrv_store::Store| {
        let admin = libretrv_store::Actor::Admin { uid: 0, pid: 1 };
        let account = store
            .accounts()
            .allow(admin, &GLYPH.to_string(), Some("Zq Box"));
        let account = account.unwrap().id;
        store.import().skip(admin, account).unwrap();
        store.items().write(account, &rows, &[]).unwrap();
        for recipe in learnt {
            let recipes = libretrv_store::RECIPE_COLLECTION;
            let learnt = store
                .profile()
                .grant_collection_local(account, recipes, recipe);
            learnt.unwrap();
        }
        let meta = libretrv_store::ProfileMeta {
            active_class_id: None,
            extra: Some(extra),
        };
        store
            .profile()
            .upsert_profile_meta_local(account, &meta)
            .unwrap();
    };
    let harness = Harness::start_with(Options {
        world_content: Some(content),
        content: hub,
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    let tap = Tap::start(&harness, untouched()).await;
    let session = login_with(tap.as_addr(), client_config(GLYPH)).await;
    let own = session.own_entity_id().unwrap();
    (harness, tap, session, own)
}

/// Field 0 of the own entity's component `component` at the login.
fn at_login(tap: &Tap, component: u64) -> Option<Val> {
    let loaded = tap.first(
        Leg::World,
        Dir::ToClient,
        wire::WorldLocalPlayerLoaded::TYPE_ID,
    );
    let entity = loaded
        .unwrap()
        .field(2)
        .unwrap()
        .value
        .as_bytes()
        .unwrap()
        .clone();
    let entity = EntityView::parse(&entity).unwrap();
    entity.component(component)?.get(0, 0)
}

/// The id of the item in the bag's first slot at the login.
fn first_in_bag(tap: &Tap) -> i64 {
    let Some(Val::List(slots)) = at_login(tap, 0x196) else {
        panic!("no bag");
    };
    let Val::Obj(slot) = &slots[0] else {
        panic!("not a slot");
    };
    let Some(Val::Prefab { id, .. }) = slot.get(0, 0) else {
        panic!("not a prefab pointer");
    };
    *id
}

/// `ReceiveItemRPCFromClient (box, "Upgrade", 241, 0, (int 0))` in the bag: the window's OPEN.
fn open(chest: i64) -> NetEvent {
    unlock(chest, lockbox_rule::FREE)
}

/// `ReceiveItemRPCFromClient (box, "Upgrade", 241, 0, (int kind))` in the bag: OPEN (Free) or Use
/// Key (Key).
fn unlock(chest: i64, kind: i64) -> NetEvent {
    let (upgrade, open) = (NetParam::text("Upgrade"), payload(&[NetParam::Int(kind)]));
    let params = vec![
        NetParam::Int64(chest),
        upgrade,
        NetParam::Int(241),
        NetParam::Int64(0),
        open,
    ];
    let name = "ReceiveItemRPCFromClient".into();
    let constant = Some(ContainerKind::Adventure.index());
    NetEvent {
        name,
        params,
        constant,
    }
}

/// `OnUpgradeFinished (values)` on 241 of `chest` in the bag, to the own entity `own`.
fn finished(own: u64, chest: i64, values: &[NetParam]) -> Told {
    let named = NetParam::text("OnUpgradeFinished");
    let params = vec![
        NetParam::Int64(chest),
        named,
        NetParam::Int(241),
        payload(values),
    ];
    let bag = ContainerKind::Adventure.index();
    Told::Event(Some(bag), (own, "ReceiveItemRPC".to_owned(), params))
}

/// The refusal of an open of `chest`, `(uint 0, "", 0, 0, 0, 0)`.
fn refused(own: u64, chest: i64) -> Told {
    let zeros = [0; 4].map(NetParam::Int);
    let refused = [&[NetParam::Uint(0), NetParam::text("")], &zeros[..]].concat();
    finished(own, chest, &refused)
}

/// What the own client is told: a net event to the own entity but a ping, field 4 and the event,
/// or an update of its containers, quick slots or karma (0x196, 0x120, 0x368, 0x5E, 0x2A4), its
/// run.
#[derive(Debug, PartialEq)]
enum Told {
    Event(Option<u32>, (u64, String, Vec<NetParam>)),
    Update(Vec<u8>),
}

/// What the own client `own` was told since the world's message `before`, in order.
fn told(tap: &Tap, own: u64, before: usize) -> Vec<Told> {
    let mut since = tap.messages(Leg::World, Dir::ToClient);
    let told = since.split_off(before).into_iter().filter_map(|message| {
        if let Ok(event) = wire::WorldNetEvent::from_raw(&message) {
            return Some(Told::Event(event.event_constant, server_event(&message)));
        }
        if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
            return None;
        }
        let run = message.field(1)?.value.as_bytes()?.to_vec();
        let update = UpdateView::parse(&run).ok()?;
        let carries = |wire| update.component(wire).is_some();
        let carries = [0x196, 0x120, 0x368, 0x5e, 0x2a4].into_iter().any(carries);
        carries.then(|| Told::Update(run.clone()))
    });
    let mine = |told: &Told| match told {
        Told::Event(_, (to, name, _)) => *to == own && name != "Ping",
        Told::Update(_) => true,
    };
    told.filter(mine).collect()
}

/// A lockbox opens its window, and each open no table names is refused with nothing changed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lockbox_opens_its_window_and_each_open_is_refused_with_nothing_changed() {
    let rows = vec![row(ContainerKind::Adventure, 0, CHEST, 1)];
    let (mut harness, tap, mut session, own) =
        start(vec![chest()], LootboxData::builtin(), rows, json!({})).await;
    let chest = first_in_bag(&tap);

    let before = tap.messages(Leg::World, Dir::ToClient).len();
    let path = NetParam::text(CHEST);
    let params = vec![NetParam::Int64(chest), NetParam::Int64(7), path];
    let (name, constant) = ("BeginOrQueueInteraction".into(), None);
    session
        .send_net_event(&NetEvent {
            name,
            params,
            constant,
        })
        .await
        .unwrap();
    session.send_net_event(&open(chest)).await.unwrap();
    wait_for_record(&tap, "the answer", |_| !told(&tap, own, before).is_empty()).await;
    let answer = told(&tap, own, before);
    assert_eq!(answer, [refused(own, chest)], "not the refusal alone");
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// The Trove of Wonders (FACT, the install's 0x1E2: Normal Unlock, Free over every tier, and Karma
/// Unlock the rare) opens to a row of data/lootboxes.yaml's tables of its tags, the 20 opens of
/// the Drowned World capture: 4 to 10 Wonder Shards common, 50 Wonder Shards or 5 more boxes
/// uncommon, the rare the uncommon's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_trove_of_wonders_opens_to_a_row_of_its_tables() {
    const WONDER: &str = "item/lootbox/wonder";
    const SHARD: &str = "item/wondershard";
    let rule = |kind, tiers, step| UnlockRule {
        kind,
        tiers,
        costs: Vec::new(),
        step,
        patron: 0,
    };
    let tags = ["common", "uncommon", "rare"].map(|tier| format!("lockbox_wonder_{tier}"));
    let lockbox = Lockbox {
        rules: vec![
            rule(lockbox_rule::FREE, (0, 2), 0),
            rule(lockbox_rule::KARMA, (2, 2), 1),
        ],
        tiers: tags,
    };
    let wonder = ItemDef {
        category: "Items".into(),
        stackable: true,
        lockbox: Some(lockbox),
        components: vec![0x00, 0x62, 0x68, 0x1E2, 0x4A],
        ..ItemDef::new(WONDER)
    };
    let rows = vec![row(ContainerKind::Adventure, 0, WONDER, 1)];
    let items = vec![wonder, crafting(SHARD, true)];
    let (mut harness, tap, mut session, own) =
        start(items, LootboxData::builtin(), rows, json!({})).await;
    let chest = first_in_bag(&tap);

    let before = tap.messages(Leg::World, Dir::ToClient).len();
    session.send_net_event(&open(chest)).await.unwrap();
    wait_for_record(&tap, "the open", |_| told(&tap, own, before).len() == 2).await;
    let told = told(&tap, own, before);
    let rows = |tier: i64| match tier {
        0 => (4..=10).map(|n| (SHARD, n)).collect::<Vec<_>>(),
        _ => vec![(SHARD, 50), (WONDER, 5)],
    };
    let answers = (0..3).flat_map(|tier| {
        rows(tier).into_iter().map(move |(prefab, count)| {
            let rest = [count, tier, 0, 0].map(NetParam::Int);
            let values = [&[NetParam::Uint(2), NetParam::text(prefab)][..], &rest].concat();
            finished(own, chest, &values)
        })
    });
    let answers: Vec<Told> = answers.collect();
    assert!(
        answers.contains(&told[0]),
        "not a row of the tables: {told:?}"
    );
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A chest gives a row of its drawn tier and is refused without room.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chest_gives_a_row_of_its_drawn_tier_and_is_refused_without_room() {
    const JUNK: &str = "item/crafting/zq_junk";
    let items = vec![chest(), crafting(ORE, true), crafting(JUNK, false)];
    let mut rows = vec![row(ContainerKind::Adventure, 0, CHEST, 2)];
    rows.extend((0..500).map(|slot| row(ContainerKind::Currency, slot, JUNK, 1)));
    let data = LootboxData::parse(TABLES).unwrap();
    let (mut harness, tap, mut session, own) = start(items, &data, rows, json!({})).await;
    let chest = first_in_bag(&tap);
    let sent = || tap.messages(Leg::World, Dir::ToClient).len();
    // An open's answer first, of the tier whose amount it gives, then its update: the amount, and
    // the bag's and the currency bag's slots.
    let opened = |before| {
        let told = told(&tap, own, before);
        let answer = |tier: i64| {
            let (ore, count) = (NetParam::text(ORE), NetParam::Int(tier + 2));
            let rest = [tier, 0, 0].map(NetParam::Int); // the tier, rarity and quality
            let values = [&[NetParam::Uint(2), ore, count][..], &rest].concat();
            finished(own, chest, &values)
        };
        let tier = (0..3).find(|tier| told.first() == Some(&answer(*tier)));
        let Some(tier) = tier else {
            panic!("not an open's answer first: {told:?}");
        };
        let [_, Told::Update(run)] = &told[..] else {
            panic!("not one update after it: {told:?}");
        };
        let update = UpdateView::parse(run).unwrap();
        let patched = |wire| update.component(wire).unwrap().patch(0, 0).unwrap().entries;
        let quick = update
            .component(0x5e)
            .map(|q| q.patch(0, 2).unwrap().entries);
        (tier + 2, patched(0x196), patched(0x120), quick)
    };

    // The currency bag full: refused, nothing taken.
    let before = sent();
    session.send_net_event(&open(chest)).await.unwrap();
    wait_for_record(&tap, "the refusal", |_| !told(&tap, own, before).is_empty()).await;
    assert_eq!(told(&tap, own, before), [refused(own, chest)]);

    // Two currency slots trashed: the ore goes into the first.
    let before = sent();
    for slot in 0..2 {
        let params = vec![NetParam::Int(slot), NetParam::Int(1)];
        let (name, constant) = ("TrashItem".into(), Some(ContainerKind::Currency.index()));
        let trash = NetEvent {
            name,
            params,
            constant,
        };
        session.send_net_event(&trash).await.unwrap();
    }
    wait_for_record(&tap, "the trashes", |_| told(&tap, own, before).len() == 2).await;
    let before = sent();
    session.send_net_event(&open(chest)).await.unwrap();
    wait_for_record(&tap, "the open", |_| told(&tap, own, before).len() == 2).await;
    let (first, bag, currency, quick) = opened(before);
    let left = |count| Change::Update(Val::Obj(Obj::new().with(1, Val::Int(count))));
    assert_eq!((bag, quick), (vec![(0, left(1))], None));
    let [(0, Change::Update(Val::Obj(stack)))] = &currency[..] else {
        panic!("not a stack in the first slot: {currency:?}");
    };
    let Some(Val::Prefab { path, .. }) = stack.get(0, 0) else {
        panic!("not an item: {stack:?}");
    };
    assert_eq!(
        (path.as_str(), stack.get(0, 1)),
        (ORE, Some(&Val::Int(first)))
    );

    // The box quick-slotted, adventure mode's first naming global slot 0: the second open empties
    // the box's slot, adds to the stack and clears the quick slot, 0x5E f2 [0] = −1.
    let before = sent();
    let params = [0, 0, 0].map(NetParam::Int).to_vec();
    let (name, constant) = ("SetQuickSlot".into(), Some(47));
    let quick_slot = NetEvent {
        name,
        params,
        constant,
    };
    session.send_net_event(&quick_slot).await.unwrap();
    wait_for_record(&tap, "the quick slot", |_| {
        told(&tap, own, before).len() == 1
    })
    .await;
    let before = sent();
    session.send_net_event(&open(chest)).await.unwrap();
    wait_for_record(&tap, "the second open", |_| {
        told(&tap, own, before).len() == 2
    })
    .await;
    let (second, bag, currency, quick) = opened(before);
    let emptied = Change::Update(libretrvd::protocol::empty_slot());
    assert_eq!(bag, [(0, emptied)]);
    assert_eq!(currency, [(0, left(first + second))]);
    assert_eq!(quick, Some(vec![(0, Change::Update(Val::Int(-1)))]));
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A free open that fills the karma bar gives a rare and empties the bar.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_free_open_that_fills_the_karma_bar_gives_a_rare_and_empties_the_bar() {
    let mut pity = chest();
    let karma = UnlockRule {
        kind: lockbox_rule::KARMA,
        tiers: (2, 2),
        costs: Vec::new(),
        step: 1,
        patron: 0,
    };
    pity.lockbox.as_mut().unwrap().rules.push(karma);
    let rows = vec![row(ContainerKind::Adventure, 0, CHEST, 1)];
    let data = LootboxData::parse(TABLES).unwrap();
    let extra = json!({ "lootbox_karma": { CHEST: 69 } });
    let items = vec![pity, crafting(ORE, true)];
    let (mut harness, tap, mut session, own) = start(items, &data, rows, extra).await;
    let karma = |count| {
        let entry = Obj::new().with(0, Val::Str(CHEST.into()));
        Val::List(vec![Val::Obj(entry.with(1, Val::Int(count)))])
    };
    assert_eq!(at_login(&tap, 0x2a4), Some(karma(69)));

    let chest = first_in_bag(&tap);
    let before = tap.messages(Leg::World, Dir::ToClient).len();
    session.send_net_event(&open(chest)).await.unwrap();
    wait_for_record(&tap, "the open", |_| told(&tap, own, before).len() == 2).await;
    let told = told(&tap, own, before);
    let [answer, Told::Update(run)] = &told[..] else {
        panic!("not an answer and one update: {told:?}");
    };
    let (ore, rest) = (NetParam::text(ORE), [4, 2, 0, 0].map(NetParam::Int));
    let rare = [&[NetParam::Uint(2), ore][..], &rest].concat();
    assert_eq!(answer, &finished(own, chest, &rare));
    let update = UpdateView::parse(run).unwrap();
    assert_eq!(update.wires().last(), Some(0x2a4));
    assert_eq!(update.component(0x2a4).unwrap().get(0, 0), Some(karma(0)));
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// An empowered gem reward arrives whole in the lowest free bag slot.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_empowered_gem_reward_arrives_whole_in_the_lowest_free_bag_slot() {
    const RADIANT: &str = "item/gem/large/red_zq_t109";
    const JUNK: &str = "item/zq_junk";
    const GEMS: &str = "
split: {src: ours, common: 86, uncommon: 13, rare: 1}
amounts: {src: ours, material: {common: [1, 1], uncommon: [1, 1], rare: [1, 1]}, other: [1, 1]}
tables:
  zq_common: {src: ours, rows: [{p: 1, gem: {element: fire, empowered: true, rarity: Radiant}}]}
  zq_uncommon: {src: ours, rows: [{p: 1, gem: {element: fire, empowered: true, rarity: Radiant}}]}
  zq_rare: {src: ours, rows: [{p: 1, gem: {element: fire, empowered: true, rarity: Radiant}}]}
";
    let items = vec![
        chest(),
        gem(RADIANT, item_rarity::RADIANT1),
        gem("item/gem/large/red_zq_t110", item_rarity::STELLAR1),
        gem("item/gem/large/blue_zq_t109", item_rarity::RADIANT1),
        ItemDef {
            category: "Items".into(),
            ..ItemDef::new(JUNK)
        },
    ];
    let rows = vec![
        row(ContainerKind::Adventure, 0, CHEST, 2),
        row(ContainerKind::Adventure, 1, JUNK, 1),
    ];
    let data = LootboxData::parse(GEMS).unwrap();
    let (mut harness, tap, mut session, own) = start(items, &data, rows, json!({})).await;
    let chest = first_in_bag(&tap);

    let before = tap.messages(Leg::World, Dir::ToClient).len();
    session.send_net_event(&open(chest)).await.unwrap();
    wait_for_record(&tap, "the open", |_| told(&tap, own, before).len() == 2).await;
    let told = told(&tap, own, before);
    let [answer, Told::Update(run)] = &told[..] else {
        panic!("not an answer and one update: {told:?}");
    };
    let answered = |tier: i64| {
        let (gem, rest) = (NetParam::text(RADIANT), [1, tier, item_rarity::RADIANT1, 2]);
        let values = [&[NetParam::Uint(2), gem][..], &rest.map(NetParam::Int)].concat();
        finished(own, chest, &values)
    };
    assert!((0..3).any(|tier| answer == &answered(tier)), "{answer:?}");
    let update = UpdateView::parse(run).unwrap();
    let bag = update
        .component(0x196)
        .unwrap()
        .patch(0, 0)
        .unwrap()
        .entries;
    let left = Change::Update(Val::Obj(Obj::new().with(1, Val::Int(1))));
    let [(0, chests), (2, Change::Update(Val::Obj(slot)))] = &bag[..] else {
        panic!("not a chest taken and a slot filled third: {bag:?}");
    };
    assert_eq!(chests, &left);
    let Some(Val::Prefab {
        path, overrides, ..
    }) = slot.get(0, 0)
    else {
        panic!("not an item: {slot:?}");
    };
    assert_eq!(
        (path.as_str(), slot.get(0, 1)),
        (RADIANT, Some(&Val::Int(1)))
    );
    let (_, made) = overrides.iter().find(|(wire, _)| *wire == 0x2d2).unwrap();
    let made = ComponentView::parse_delta(0x2d2, made).unwrap();
    let tier_and_level = (made.get(0, 0), made.get(0, 4));
    assert_eq!(
        tier_and_level,
        (Some(Val::Int(GEM_TIER)), Some(Val::Int(1)))
    );
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A key open of a gem box gives its rare tier's gem and takes the key.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_open_of_a_gem_box_gives_its_rare_tier_gem_and_takes_the_key() {
    const KEY: &str = "item/crafting/zq_gemkey";
    const GEM: &str = "item/gem/small/blue_t10";
    const RULE: &str = "
split: {src: ours, common: 86, uncommon: 13, rare: 1}
amounts: {src: ours, material: {common: [1, 1], uncommon: [1, 1], rare: [1, 1]}, other: [1, 1]}
tables: {}
gem_tiers:
  src: ours
  split: {gem: 80, dust: 20}
  dust: {}
  elements: {water: {dust: item/crafting/zq_dust, sparks: item/crafting/zq_sparks}}
  colours: {blue: {elements: [water], sparks: 10}}
";
    let (prefab, count) = (KEY.to_owned(), 1);
    let key = UnlockRule {
        kind: lockbox_rule::KEY,
        tiers: (2, 2),
        costs: vec![Material { prefab, count }],
        step: 0,
        patron: 0,
    };
    let mut gem_box = chest();
    let lockbox = gem_box.lockbox.as_mut().unwrap();
    lockbox.rules.push(key);
    lockbox.tiers =
        ["tier8", "tier9_10_Mix", "tier10_nodust"].map(|t| format!("lockbox_gems_blue_{t}"));
    let items = vec![
        gem_box,
        crafting(KEY, true),
        gem(GEM, item_rarity::STELLAR1),
        gem("item/gem/small/blue_t9", item_rarity::RADIANT1),
        gem("item/gem/small/red_t10", item_rarity::STELLAR1),
    ];
    let rows = vec![
        row(ContainerKind::Adventure, 0, CHEST, 2),
        row(ContainerKind::Currency, 0, KEY, 1),
    ];
    let data = LootboxData::parse(RULE).unwrap();
    let (mut harness, tap, mut session, own) = start(items, &data, rows, json!({})).await;
    let chest = first_in_bag(&tap);

    let before = tap.messages(Leg::World, Dir::ToClient).len();
    let use_key = unlock(chest, lockbox_rule::KEY);
    session.send_net_event(&use_key).await.unwrap();
    wait_for_record(&tap, "the open", |_| told(&tap, own, before).len() == 2).await;
    let told_now = told(&tap, own, before);
    let [answer, Told::Update(run)] = &told_now[..] else {
        panic!("not an answer and one update: {told_now:?}");
    };
    let rest = [1, 2, item_rarity::STELLAR1, 2].map(NetParam::Int);
    let values = [&[NetParam::Uint(2), NetParam::text(GEM)][..], &rest].concat();
    assert_eq!(answer, &finished(own, chest, &values));
    let update = UpdateView::parse(run).unwrap();
    let patched = |wire| update.component(wire).unwrap().patch(0, 0).unwrap().entries;
    let left = Change::Update(Val::Obj(Obj::new().with(1, Val::Int(1))));
    let [(0, boxes), (1, Change::Update(Val::Obj(slot)))] = &patched(0x196)[..] else {
        panic!("not a box taken and a slot filled second");
    };
    assert_eq!(boxes, &left);
    let Some(Val::Prefab { path, .. }) = slot.get(0, 0) else {
        panic!("not an item: {slot:?}");
    };
    assert_eq!((path.as_str(), slot.get(0, 1)), (GEM, Some(&Val::Int(1))));
    let emptied = Change::Update(libretrvd::protocol::empty_slot());
    assert_eq!(patched(0x120), [(0, emptied)]);

    // The key gone: refused, nothing changed.
    let before = tap.messages(Leg::World, Dir::ToClient).len();
    session.send_net_event(&use_key).await.unwrap();
    wait_for_record(&tap, "the refusal", |_| !told(&tap, own, before).is_empty()).await;
    assert_eq!(told(&tap, own, before), [refused(own, chest)]);
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A Golden Key opens the install's Cookiephant chest for one of its two mounts, whose item,
/// used, makes the mount the player's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_golden_key_opens_the_installs_cookiephant_chest_for_one_of_its_two_mounts() {
    const COOKIEPHANT: &str = "item/lootbox/adventure/cookiephant";
    const KEY: &str = "item/crafting/goldenkey_notrade";
    use libretrv_content::fingerprint::{MANIFEST_FILE_NAME, read_manifest_version};

    let Some(root) = std::env::var_os("TRV_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TRV_INSTALL is not set; skipped");
        return;
    };
    let version = read_manifest_version(&root.join(MANIFEST_FILE_NAME)).unwrap();
    if version != "STABLE-103-457-A-339204" {
        eprintln!("not the 103-457 install; skipped");
        return;
    }
    let content = libretrvd::world::tables::from_install(&root).expect("the content loads");
    let install = libretrv_content::Install::open(&root).unwrap();
    let base = BaseStats::of(libretrv_world::data::Data::builtin());
    let players = PlayerBuilder::load(&install, base)
        .unwrap()
        .with_world(&content);
    let hub = Some(Arc::new(
        libretrvd::HubEntry::synthetic_with(players, None).unwrap(),
    ));
    let rows = vec![
        row(ContainerKind::Adventure, 0, COOKIEPHANT, 1),
        row(ContainerKind::Adventure, 1, KEY, 1),
    ];
    let (mut harness, tap, mut session, own) =
        start_with_hub(Arc::clone(&content), rows, (json!({}), &[]), hub).await;
    let chest = first_in_bag(&tap);

    let before = tap.messages(Leg::World, Dir::ToClient).len();
    let use_key = unlock(chest, lockbox_rule::KEY);
    session.send_net_event(&use_key).await.unwrap();
    wait_for_record(&tap, "the open", |_| told(&tap, own, before).len() == 2).await;
    let told = told(&tap, own, before);
    let [answer, Told::Update(run)] = &told[..] else {
        panic!("not an answer and one update: {told:?}");
    };
    let answered = |mount: &str| {
        let rarity = content.items.get(mount).unwrap().effective_rarity();
        let rest = [1, 2, rarity, 0].map(NetParam::Int);
        let values = [&[NetParam::Uint(2), NetParam::text(mount)][..], &rest].concat();
        finished(own, chest, &values)
    };
    let mounts = ["pink", "blue"].map(|colour| format!("item/mount/horse_cookiephant_{colour}"));
    let Some(mount) = mounts.iter().find(|mount| answer == &answered(mount)) else {
        panic!("not a Cookiephant mount's answer: {answer:?}");
    };
    let update = UpdateView::parse(run).unwrap();
    let bag = update.component(0x196).unwrap().patch(0, 0);
    let bag = bag.unwrap().entries;
    let [(0, Change::Update(Val::Obj(slot))), (1, key)] = &bag[..] else {
        panic!("not the mount in the first slot and the key's emptied: {bag:?}");
    };
    let Some(Val::Prefab { path, id, .. }) = slot.get(0, 0) else {
        panic!("not an item: {slot:?}");
    };
    assert_eq!((path, slot.get(0, 1)), (mount, Some(&Val::Int(1))));
    assert_eq!(key, &Change::Update(libretrvd::protocol::empty_slot()));

    // The mount's item used: the mount in 0x1BC's mounts, the item gone.
    let unlocks = &content.items.get(mount).unwrap().unlocks;
    let [found] = &unlocks[..] else {
        panic!("not one collectable: {unlocks:?}");
    };
    assert_eq!(found.kind, collection_type::MOUNT);
    let collected = found.key.clone();
    let mounts = || {
        let messages = tap.messages(Leg::World, Dir::ToClient);
        messages.iter().any(|message| {
            let run = message.field(1).and_then(|field| field.value.as_bytes());
            let update = run.and_then(|run| UpdateView::parse(run).ok());
            let mounts = update.and_then(|u| u.component(0x1bc)?.get(0, 2));
            let Some(Val::Obj(mounts)) = mounts else {
                return false;
            };
            matches!(mounts.get(0, 0), Some(Val::List(keys)) if keys.contains(&Val::Str(collected.clone())))
        })
    };
    assert!(!mounts());
    session.send_net_event(&consume(*id)).await.unwrap();
    wait_for_record(&tap, "the mount collected", |_| mounts()).await;
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A `Consume` of the bag item `item`, as the client sends it.
fn consume(item: i64) -> NetEvent {
    let params = vec![
        NetParam::Int64(item),
        NetParam::text("Consume"),
        NetParam::Int(223),
        NetParam::Int64(0),
        payload(&[NetParam::Int64(0), NetParam::Int64(0)]),
    ];
    NetEvent {
        name: "ReceiveItemRPCFromClient".into(),
        params,
        constant: Some(203),
    }
}

/// A Stellar ring box is used up for a Stellar ring as the official server answered (S1, 5 of 5).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stellar_ring_box_is_used_up_for_a_stellar_ring_as_officially() {
    const RING_BOX: &str = "item/lootbox/newrings/stellar_magic";
    use libretrv_content::fingerprint::{MANIFEST_FILE_NAME, read_manifest_version};

    let Some(root) = std::env::var_os("TRV_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TRV_INSTALL is not set; skipped");
        return;
    };
    let version = read_manifest_version(&root.join(MANIFEST_FILE_NAME)).unwrap();
    if version != "STABLE-103-457-A-339204" {
        eprintln!("not the 103-457 install; skipped");
        return;
    }
    let content = libretrvd::world::tables::from_install(&root).expect("the content loads");
    let rows = vec![row(ContainerKind::Adventure, 0, RING_BOX, 2)];
    let (mut harness, tap, mut session, own) =
        start_in(Arc::clone(&content), rows, json!({}), &[]).await;
    let boxed = first_in_bag(&tap);

    let before = tap.messages(Leg::World, Dir::ToClient).len();
    let params = vec![
        NetParam::Int64(boxed),
        NetParam::Int64(7),
        NetParam::text(RING_BOX),
    ];
    let name = "BeginOrQueueInteraction".into();
    let begin = NetEvent {
        name,
        params,
        constant: None,
    };
    session.send_net_event(&begin).await.unwrap();
    wait_for_record(&tap, "the use", |_| told(&tap, own, before).len() == 4).await;
    let told_now = told(&tap, own, before);
    let [consumed, noticed, Told::Update(run), cooled] = &told_now[..] else {
        panic!("not OnConsumed, a notice, one update and the cooldown: {told_now:?}");
    };
    let bag = Some(ContainerKind::Adventure.index());
    let params = vec![
        NetParam::Int64(boxed),
        NetParam::text("OnConsumed"),
        NetParam::Int(398),
        payload(&[]),
    ];
    assert_eq!(
        consumed,
        &Told::Event(bag, (own, "ReceiveItemRPC".into(), params))
    );
    let update = UpdateView::parse(run).unwrap();
    let slots = update
        .component(0x196)
        .unwrap()
        .patch(0, 0)
        .unwrap()
        .entries;
    let [(0, left), (1, Change::Update(Val::Obj(slot)))] = &slots[..] else {
        panic!("not the box taken and the ring in the second slot: {slots:?}");
    };
    assert_eq!(
        left,
        &Change::Update(Val::Obj(Obj::new().with(1, Val::Int(1))))
    );
    let Some(Val::Entity(ring)) = slot.get(0, 0) else {
        panic!("not a whole item: {slot:?}");
    };
    let body = |wire| {
        &ring
            .components
            .iter()
            .find(|(at, _)| *at == wire)
            .unwrap()
            .1
    };
    let core = libretrv_content::binfab::parse_sections(body(0x00));
    assert_eq!(
        core.sections[0].get(0).and_then(|v| v.as_str()),
        Some(""),
        "an empty path"
    );
    let identity = ComponentView::parse(0x62, body(0x62)).unwrap();
    let Some(Val::Str(key)) = identity.get(0, 1) else {
        panic!("no name");
    };
    let named = ["default", "good", "great"]
        .map(|quality| format!("$prefabs_loot_Ring_MagicDamage_17_{quality}_name"));
    assert!(named.contains(&key), "{key}");
    let stellar2 = Some(Val::Int(item_rarity::STELLAR2));
    let magic = Some(Val::Int(item_type::RING_MAGIC_DAMAGE));
    let read = |n| identity.get(0, n);
    assert_eq!(
        (read(9), read(17), read(10)),
        (stellar2.clone(), stellar2, magic)
    );
    let level = ComponentView::parse(0x100, body(0x100)).unwrap().get(0, 7);
    assert_eq!(level, Some(Val::Int(5)));
    let text = libretrvd::protocol::queued_text(own, &[(key, 1, false)]);
    assert_eq!(noticed, &Told::Event(Some(84), server_event(&text)));
    let sounds = ["", "$SFX_COOLDOWN"].map(NetParam::text);
    let params = [&[NetParam::text(RING_BOX)][..], &sounds].concat();
    assert_eq!(
        cooled,
        &Told::Event(Some(137), (own, "CooldownComplete".into(), params))
    );
    // The cube, before the answer, holding the ring whole.
    let since = tap.messages(Leg::World, Dir::ToClient).split_off(before);
    let at = |found: &dyn Fn(&libretrv_codec::RawMessage) -> bool| since.iter().position(found);
    let spawned = at(&|message| message.type_id == wire::WorldSpawnEntity::TYPE_ID).unwrap();
    let answered = at(&|message| {
        wire::WorldNetEvent::from_raw(message).is_ok_and(|e| e.event_name == "ReceiveItemRPC")
    });
    assert!(Some(spawned) < answered, "the cube came after the answer");
    let blob = since[spawned].field(1).unwrap().value.as_bytes().unwrap();
    let cube = EntityView::parse_lenient(blob).unwrap();
    let held = cube.component(0x00).unwrap();
    let owner = i64::try_from(own).unwrap();
    assert_eq!(
        (held.get(1, 2), held.get(1, 7)),
        (Some(Val::I64(owner)), Some(Val::Int(1)))
    );
    let Some(Val::Entity(inside)) = held.get(1, 6) else {
        panic!("not a cube of a whole item");
    };
    assert_eq!(inside.components, ring.components);
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A recipe stash teaches the one recipe of its group the player lacks.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recipe_stash_teaches_the_one_recipe_of_its_groups_the_player_lacks() {
    const STASH: &str = "item/unlocker/zq_stash";
    const GROUP: &str = "Zq Biome";
    let ids = ["recipe_zq_a", "recipe_zq_b", "recipe_zq_c"];
    let locked = |id: &str| Recipe {
        id: id.to_owned(),
        needs_unlock: true,
        ..Recipe::default()
    };
    let book = RecipeBook::from_recipes(ids.map(locked));
    let draw = RandomUnlock {
        groups: vec![GROUP.to_owned()],
        kinds: vec![collection_type::RECIPE],
    };
    let stash = ItemDef {
        category: "Items".into(),
        random_unlock: Some(draw),
        ..ItemDef::new(STASH)
    };
    let placeholder = Arc::unwrap_or_clone(libretrvd::world::tables::placeholder());
    let mut content = placeholder.with_items(ItemCatalog::from_items(vec![stash]));
    content.recipes = book.with_group(GROUP, ids.map(str::to_owned));
    let rows = vec![row(ContainerKind::Adventure, 0, STASH, 1)];
    let learnt = &["recipe_zq_a", "recipe_zq_c"];
    let (mut harness, tap, mut session, own) =
        start_in(Arc::new(content), rows, json!({}), learnt).await;
    let stash = first_in_bag(&tap);

    let before = tap.messages(Leg::World, Dir::ToClient).len();
    session.send_net_event(&consume(stash)).await.unwrap();
    let known = || {
        let since = tap.messages(Leg::World, Dir::ToClient).split_off(before);
        since.iter().find_map(|message| {
            let run = message.field(1)?.value.as_bytes()?;
            let update = UpdateView::parse(run).ok()?;
            let Some(Val::Obj(recipes)) = update.component(0x1bc)?.get(0, 1) else {
                return None;
            };
            recipes.get(0, 0).cloned()
        })
    };
    wait_for_record(&tap, "the recipe learnt", |_| known().is_some()).await;
    let told = told(&tap, own, before);
    let [picked, consumed, Told::Update(run), ..] = &told[..] else {
        panic!("not the pick, OnConsumed and one update: {told:?}");
    };
    let answer = |rpc: &str, values: &[NetParam]| {
        let params = vec![
            NetParam::Int64(stash),
            NetParam::text(rpc),
            NetParam::Int(223),
            payload(values),
        ];
        Told::Event(Some(203), (own, "ReceiveItemRPC".into(), params))
    };
    let named = [NetParam::text("recipe_zq_b"), NetParam::Int(1)];
    assert_eq!(picked, &answer("SetRandomCollectableName", &named));
    let learnt = [NetParam::Int64(0), NetParam::Uint(0)];
    assert_eq!(consumed, &answer("OnConsumed", &learnt));
    let update = UpdateView::parse(run).unwrap();
    let bag = update
        .component(0x196)
        .unwrap()
        .patch(0, 0)
        .unwrap()
        .entries;
    let emptied = Change::Update(libretrvd::protocol::empty_slot());
    assert_eq!(bag, [(0, emptied)]);
    let ids = ids.map(|id| Val::Str(id.into()));
    assert_eq!(known(), Some(Val::List(ids.to_vec())));
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A dragon soul used from the bag as the client uses it (OBSERVED 4 of 4, the hub golden): its
/// `BeginOrQueueInteraction` goes unanswered; its `Consume` on 0x25A uses it up for its souls,
/// answered `OnConsumed (i64 own)` on 0x25A, the own 0x258 then holding the dragon's souls; its
/// badge tier pays at a think, and the tier's bonus adds its modifiers and the `Dragon` power rank
/// to the stats, with no owned-class flag (FACT `FUN_14064ded0`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dragon_soul_used_from_the_bag_counts_its_souls_and_its_tier_adds_its_stats() {
    const SOUL: &str = "item/dragon/soul_zq";
    const TOP: &str = "collections/badge/dragon_zq_trovium";
    const GROUP: &str = "dragon_zq_badge";
    const REWARD: &str = "dragon_zq_trovium";
    const CLAIM: &str = "badge_dragon_zq_trovium";
    const COUNTER: i64 = 26;
    // Magic find, as the install's tops add it.
    let magic_find = Modifier {
        stat: 13,
        op: 1,
        amount: 50.0,
        label: "zq_mf".into(),
        flags: 1,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let soul = ItemDef {
        category: "Items".into(),
        stackable: true,
        dragon_soul: Some((4, 1)),
        ..ItemDef::new(SOUL)
    };
    let top = ItemDef {
        badge: Some((GROUP.into(), 0)),
        badge_bonus: Some(CollectionBonus {
            modifiers: vec![magic_find.clone()],
            power_rank_key: 500,
            power_rank_label: String::new(),
        }),
        ..ItemDef::new(TOP)
    };
    let placeholder = Arc::unwrap_or_clone(libretrvd::world::tables::placeholder());
    let mut content = placeholder
        .with_items(ItemCatalog::from_items(vec![soul, top]))
        .with_power_ranks(PowerRankTable {
            rows: BTreeMap::from([(500, 30)]),
        });
    let tier = BadgeTier {
        rank: 0,
        rewards: vec![REWARD.into()],
        class: "dragonsouls".into(),
        goal: Goal::DragonSouls {
            dragon: 4,
            souls: 1,
        },
    };
    let group = BadgeGroup {
        id: GROUP.into(),
        tiers: vec![tier],
    };
    let prefabs = [((GROUP.to_owned(), 0), TOP.to_owned())];
    let rewards = [(REWARD.to_owned(), CLAIM.to_owned())];
    content.badges = BadgeTable::from_parts(vec![group], rewards, prefabs);
    let mut object = ObjectBuilder::new("claimcollectable").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let claim = Claim {
        kind: "claimcollectable".into(),
        object: object.encode(),
        auto: true,
        collectables: vec![Collectable {
            kind: 14,
            key: TOP.into(),
        }],
        ..Claim::default()
    };
    content.claims = Claims::from_claims([(CLAIM.to_owned(), claim)]);
    let players = PlayerBuilder::synthetic().with_owned_only(14, vec![TOP.into()]);
    let hub = Some(Arc::new(
        libretrvd::HubEntry::synthetic_with(players, None).unwrap(),
    ));
    let rows = vec![row(ContainerKind::Adventure, 0, SOUL, 1)];
    let (mut harness, tap, mut session, own) =
        start_with_hub(Arc::new(content), rows, (json!({}), &[]), hub).await;
    let soul = first_in_bag(&tap);

    // The begin and the `Consume (i64, i64 own)` on 0x25A, as one use sends them.
    let before = tap.messages(Leg::World, Dir::ToClient).len();
    let begin = NetEvent {
        name: "BeginOrQueueInteraction".into(),
        params: vec![
            NetParam::Int64(soul),
            NetParam::Int64(COUNTER),
            NetParam::text(SOUL),
        ],
        constant: None,
    };
    let own_id = i64::try_from(own).unwrap();
    let consume = NetEvent {
        name: "ReceiveItemRPCFromClient".into(),
        params: vec![
            NetParam::Int64(soul),
            NetParam::text("Consume"),
            NetParam::Int(301),
            NetParam::Int64(COUNTER),
            payload(&[NetParam::Int64(-14_728), NetParam::Int64(own_id)]),
        ],
        constant: Some(ContainerKind::Adventure.index()),
    };
    session.send_net_event(&begin).await.unwrap();
    session.send_net_event(&consume).await.unwrap();
    // The own entity's component `wire` in each update since `before`.
    let bodies = |wire: u64| -> Vec<Vec<u8>> {
        let since = tap.messages(Leg::World, Dir::ToClient).split_off(before);
        let to_own = since.into_iter().filter(|message| {
            message.type_id == wire::WorldEntityUpdate::TYPE_ID
                && message.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(own))
        });
        let bodies = to_own.filter_map(|message| {
            let run = message.field(1)?.value.as_bytes()?.to_vec();
            let update = UpdateView::parse(&run).ok()?;
            Some(update.component(wire)?.body().to_vec())
        });
        bodies.collect()
    };
    // The modifiers the stats' deltas add.
    let added = || -> Vec<Modifier> {
        let deltas = bodies(0x0e).into_iter();
        let deltas = deltas.filter_map(|body| {
            let delta = ComponentView::parse_delta(0x0e, &body).ok()?;
            Some(delta.patch(0, 1)?.entries)
        });
        let entries = deltas.flatten().filter_map(|(_, change)| match change {
            Change::Replace(Val::Obj(obj)) | Change::Update(Val::Obj(obj)) => Some(obj),
            _ => None,
        });
        entries.map(|obj| modifier_of(&obj)).collect()
    };
    let badge =
        |told: &Told| matches!(told, Told::Event(_, (_, name, _)) if name == "OnCompletedBadge");
    wait_for_record(&tap, "the tier's stats", |_| {
        told(&tap, own, before).iter().any(badge) && added().len() >= 2
    })
    .await;

    let told = told(&tap, own, before);
    let named =
        |told: &Told, wanted: &str| matches!(told, Told::Event(_, (_, name, _)) if name == wanted);
    assert!(
        !told.iter().any(|t| named(t, "CancelInteraction")),
        "{told:?}"
    );
    let [consumed, Told::Update(run), ..] = &told[..] else {
        panic!("not OnConsumed then the bag: {told:?}");
    };
    let answer = vec![
        NetParam::Int64(soul),
        NetParam::text("OnConsumed"),
        NetParam::Int(301),
        payload(&[NetParam::Int64(own_id)]),
    ];
    let bag = Some(ContainerKind::Adventure.index());
    assert_eq!(
        consumed,
        &Told::Event(bag, (own, "ReceiveItemRPC".into(), answer))
    );
    let update = UpdateView::parse(run).unwrap();
    let slots = update
        .component(0x196)
        .unwrap()
        .patch(0, 0)
        .unwrap()
        .entries;
    let emptied = Change::Update(libretrvd::protocol::empty_slot());
    assert_eq!(slots, [(0, emptied)]);
    // The dragon's souls in 0x258, `{4: {0: 1}}`.
    let souls = bodies(0x258);
    let delta = ComponentView::parse_delta(0x258, souls.first().expect("0x258")).unwrap();
    let entries = delta.patch(0, 0).unwrap().entries;
    let [(4, Change::Replace(Val::Obj(count)) | Change::Update(Val::Obj(count)))] = &entries[..]
    else {
        panic!("not the dragon's souls: {entries:?}");
    };
    assert_eq!(count.get(0, 0), Some(&Val::Int(1)));
    let paid = told.iter().find(|t| named(t, "OnCompletedBadge"));
    let Some(Told::Event(_, (_, _, params))) = paid else {
        panic!("no tier paid: {told:?}");
    };
    assert_eq!(params, &[NetParam::text(GROUP), NetParam::Int(0)]);
    // The tier's modifiers as the file holds them, then 30 power rank, flags 0x33 alone.
    let power_rank = Modifier {
        stat: 25,
        amount: 30.0,
        label: String::new(),
        flags: 0x33,
        ..magic_find.clone()
    };
    assert_eq!(added(), [magic_find, power_rank]);
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A `ModData` the client reads from a map entry, its absent fields at their defaults.
fn modifier_of(obj: &Obj) -> Modifier {
    let int = |num| match obj.get(0, num) {
        Some(Val::Int(v)) => *v,
        _ => 0,
    };
    let float = |num| match obj.get(0, num) {
        Some(Val::F32(v)) => *v,
        _ => 0.0,
    };
    let label = match obj.get(0, 3) {
        Some(Val::Str(label)) => label.clone(),
        _ => String::new(),
    };
    Modifier {
        stat: int(0),
        op: int(1),
        amount: float(2),
        label,
        flags: int(5),
        depth_factor: float(6),
        depth_mode: int(7),
        added: float(8),
    }
}
