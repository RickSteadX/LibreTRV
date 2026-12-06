//! Broadcasts end to end (`crate::broadcasts`), with two test clients in the hub, each in a global
//! chat channel: a made-up chest's rare draw tells each of them one loot line, and a made-up
//! Proclaim-a-Phone's line goes to both and takes the phone.

mod support;

use std::sync::Arc;

use libretrv_codec::Message;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_content::tables::{
    BroadcastItem, GemTiers, ItemCatalog, ItemDef, Lockbox, UnlockRule, lockbox_rule,
};
use libretrv_entity::{EntityView, Val};
use libretrv_store::ItemRow;
use libretrv_world::WorldContent;
use libretrv_world::inventory::ContainerKind;
use libretrv_world::lootbox::{LootboxBook, LootboxData};
use libretrvd::protocol;
use libretrvd::world::net_event::{Param, encode_params};

use support::*;

const ALPHA: u64 = 900_000_000_000_741;
const BETA: u64 = 900_000_000_000_742;
const CHEST: &str = "item/lootbox/zq_chest";
const ORE: &str = "item/crafting/zq_ore";
const PHONE: &str = "item/broadcast_zq";
const CHANNEL: &str = "Global_Zq#en";

/// The chest's tables, each tier's one row the ore.
const TABLES: &str = "
split: {src: ours, common: 86, uncommon: 13, rare: 1}
amounts: {src: ours, material: {common: [1, 1], uncommon: [1, 1], rare: [1, 1]}, other: [1, 1]}
tables:
  zq_common: {src: ours, rows: [{p: 1, item: item/crafting/zq_ore, n: [2, 2]}]}
  zq_uncommon: {src: ours, rows: [{p: 1, item: item/crafting/zq_ore, n: [3, 3]}]}
  zq_rare: {src: ours, rows: [{p: 1, item: item/crafting/zq_ore, n: [4, 4]}]}
";

/// A chest of three tiers whose free open draws the rare one, a free-form phone any Mastery Rank
/// may use, and the ore.
fn content() -> Arc<WorldContent> {
    let free = UnlockRule {
        kind: lockbox_rule::FREE,
        tiers: (2, 2),
        costs: Vec::new(),
        step: 0,
        patron: 0,
    };
    let lockbox = Lockbox {
        rules: vec![free],
        tiers: ["zq_common", "zq_uncommon", "zq_rare"].map(str::to_owned),
    };
    let chest = ItemDef {
        category: "Items".into(),
        lockbox: Some(lockbox),
        components: vec![0x00, 0x62, 0x68, 0x1E2, 0x4A],
        ..ItemDef::new(CHEST)
    };
    let phone = ItemDef {
        category: "Items".into(),
        broadcast: Some(BroadcastItem {
            kind: BroadcastItem::FREE_FORM,
            colour: [251, 225, 34],
            mastery: 0,
            key: String::new(),
            portal: String::new(),
        }),
        components: vec![0x00, 0x62, 0x1F0],
        ..ItemDef::new(PHONE)
    };
    let ore = ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(ORE)
    };
    let catalog = ItemCatalog::from_items(vec![chest, phone, ore]);
    let tables = LootboxData::parse(TABLES).unwrap();
    let book = LootboxBook::load(&catalog, &GemTiers::default(), &tables);
    let placeholder = Arc::unwrap_or_clone(libretrvd::world::tables::placeholder());
    Arc::new(placeholder.with_items(catalog).with_lootboxes(book))
}

/// The ids of the items in the bag's first two slots, as `player` entered.
fn bag_items(player: &Player) -> [i64; 2] {
    let entity = player.loaded.field(2).unwrap().value.as_bytes().unwrap();
    let entity = EntityView::parse(entity).unwrap();
    let Some(Val::List(slots)) = entity.component(0x196).unwrap().get(0, 0) else {
        panic!("no bag");
    };
    let id = |slot: &Val| match slot {
        Val::Obj(slot) => match slot.get(0, 0) {
            Some(Val::Prefab { id, .. }) => *id,
            _ => panic!("not a prefab pointer"),
        },
        _ => panic!("not a slot"),
    };
    [id(&slots[0]), id(&slots[1])]
}

/// `ReceiveItemRPCFromClient (item, rpc, component, 0, values·00)` in `player`'s bag.
async fn item_rpc(player: &mut Player, item: i64, (rpc, component): (&str, i64), values: &[Param]) {
    let mut payload = encode_params(values);
    payload.push(0x00);
    let params = [
        Param::Int64(item),
        Param::text(rpc),
        Param::Int(component),
        Param::Int64(0),
        Param::text(payload),
    ];
    let bag = ContainerKind::Adventure.index();
    let event =
        protocol::net_event_message(player.entity, "ReceiveItemRPCFromClient", &params, bag);
    player.world.send(&event).await;
}

/// Joins the global chat channel [`CHANNEL`] and reads the AS's confirmation.
async fn join_global(player: &mut Player) {
    player.as_conn.send(&global_join(CHANNEL)).await;
    let confirmed = player.as_conn.expect(wire::NetNm::TYPE_ID).await;
    let inner = wire::NetNm::from_raw(&confirmed).unwrap().inner();
    assert!(matches!(inner, Ok(wire::NetNmInner::ChannelJoin(_))));
}

/// The loot lines `player` heard on its AS before the phone's line, and that line.
async fn heard(player: &mut Player) -> (Vec<wire::NmLootAnnouncement>, wire::FriendStatus) {
    let mut loot = Vec::new();
    loop {
        let message = player.as_conn.next().await;
        let Ok(envelope) = wire::NetNm::from_raw(&message) else {
            continue;
        };
        match envelope.inner() {
            Ok(wire::NetNmInner::NmLootAnnouncement(line)) => loot.push(line),
            Ok(wire::NetNmInner::FriendStatus(line)) => return (loot, line),
            _ => {}
        }
    }
}

/// A rare draw tells every session one loot line; a Proclaim-a-Phone's line goes to all and takes
/// the phone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rare_draw_and_a_phones_line_reach_every_player() {
    let prepare = |store: &mut libretrv_store::Store| {
        let admin = libretrv_store::Actor::Admin { uid: 0, pid: 1 };
        let accounts = store
            .accounts()
            .allow(admin, &ALPHA.to_string(), Some("Zq Alpha"));
        let account = accounts.unwrap().id;
        store.import().skip(admin, account).unwrap();
        let row = |slot, prefab: &str| ItemRow {
            container: ContainerKind::Adventure.index(),
            slot,
            prefab: prefab.to_owned(),
            count: 1,
            data: None,
        };
        store
            .items()
            .write(account, &[row(0, CHEST), row(1, PHONE)], &[])
            .unwrap();
    };
    let mut harness = Harness::start_with(Options {
        world_content: Some(content()),
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(BETA, "Zq Beta").await;
    let mut alpha = enter(&harness, ALPHA, "a@example.invalid", 1).await;
    let mut beta = enter(&harness, BETA, "b@example.invalid", 2).await;
    join_global(&mut alpha).await;
    join_global(&mut beta).await;
    let [chest, phone] = bag_items(&alpha);

    let open = [Param::Int(lockbox_rule::FREE)];
    item_rpc(&mut alpha, chest, ("Upgrade", 241), &open).await;
    let text = Param::text("Hello all");
    item_rpc(&mut alpha, phone, ("BroadcastMessage", 248), &[text]).await;

    for player in [&mut alpha, &mut beta] {
        let (loot, line) = heard(player).await;
        let [loot] = &loot[..] else {
            panic!("not one loot line: {}", loot.len());
        };
        let told = (
            loot.item_path.as_str(),
            loot.source_path.as_str(),
            loot.unknown_5,
        );
        assert_eq!(told, (ORE, CHEST, Some(true)));
        assert_eq!(
            (
                loot.player_name.expose().as_str(),
                loot.channel_name.as_str()
            ),
            ("Zq Alpha", CHANNEL)
        );
        let key = line.unknown_1.as_ref().map(|key| key.expose().clone());
        assert_eq!(key.as_deref(), Some("$Broadcast_Proclaim"));
        let args: Vec<String> = (line.unknown_4.iter().flatten())
            .map(|arg| arg.expose().clone())
            .collect();
        assert_eq!(args, ["Zq Alpha", "Hello all"]);
        assert_eq!(
            (line.unknown_2, line.unknown_3),
            (Some(-69_131_776), Some(true))
        );
    }
    // The phone was taken.
    let mut admin = harness.admin().await;
    let list = libretrv_admin::Request::InventoryList(libretrv_admin::AccountParams {
        account: libretrv_admin::AccountRef::Id(libretrv_admin::AccountId(1)),
    });
    let held: libretrv_admin::results::InventoryReport = admin.call_as(&list).await.unwrap();
    assert!(
        !held
            .slots
            .iter()
            .any(|slot| slot.prefab.as_deref() == Some(PHONE))
    );
    drop((alpha, beta));
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}
