//! Renames end to end (`crate::renames`): a made-up Club Rename Tag renames its Master's club and
//! a made-up Name Change Card its player, each used up, a refused name keeping it; the player's
//! next login carries the new name to the others; an admin renames an account.

mod support;

use std::sync::Arc;

use libretrv_admin::results::{ClubSummary, InventoryReport, Reclaimed, Renamed};
use libretrv_admin::{AccountParams, AccountRef, ReclaimParams, RenameParams, Request};
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};
use libretrv_content::tables::{ItemCatalog, ItemDef};
use libretrv_entity::{EntityView, Val};
use libretrv_store::{AccountId, Actor, ItemRow, NewClub, Store};
use libretrv_world::WorldContent;
use libretrv_world::inventory::ContainerKind;
use libretrvd::protocol;
use libretrvd::world::net_event::{self, Param, encode_params, parse_params};

use support::*;

const GLYPH_A: u64 = 900_000_000_000_951;
const GLYPH_B: u64 = 900_000_000_000_952;
const EMAIL_A: &str = "zqrename.a@example.invalid";
const EMAIL_B: &str = "zqrename.b@example.invalid";
const CARD: &str = "item/namechanger_zq";
const TAG: &str = "item/clubrenamer_zq";

/// A Name Change Card and a Club Rename Tag, by their components (0xFA, 0x2EC).
fn content() -> Arc<WorldContent> {
    let item = |prefab, component| ItemDef {
        category: "Items".into(),
        components: vec![0x00, 0x62, component],
        ..ItemDef::new(prefab)
    };
    let items = vec![
        item(CARD, net_event::NAME_CHANGER_COMPONENT),
        item(TAG, net_event::CLUB_RENAMER_COMPONENT),
    ];
    let placeholder = Arc::unwrap_or_clone(libretrvd::world::tables::placeholder());
    Arc::new(placeholder.with_items(ItemCatalog::from_items(items)))
}

/// A (1) and B (2); A's club, A the Master; the card and the tag in A's bag.
fn prepare(store: &mut Store) {
    let admin = Actor::Admin { uid: 1, pid: 1 };
    for (glyph, name) in [(GLYPH_A, "Zqa"), (GLYPH_B, "Zqb")] {
        let account = store
            .accounts()
            .allow(admin, &glyph.to_string(), Some(name))
            .unwrap();
        store.import().skip(admin, account.id).unwrap();
    }
    let club = NewClub {
        name: "Zq Crew".to_owned(),
        kind: 0,
        creator: AccountId(1),
        primary: true,
        position: 0,
        joined_at: 1_000,
        template: 2,
    };
    store.clubs().create(Actor::server(), &club).unwrap();
    let row = |slot, prefab: &str| ItemRow {
        container: ContainerKind::Adventure.index(),
        slot,
        prefab: prefab.to_owned(),
        count: 1,
        data: None,
    };
    let rows = [row(0, CARD), row(1, TAG)];
    store.items().write(AccountId(1), &rows, &[]).unwrap();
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

/// `ResetName (values)` on `component`'s index, `ReceiveItemRPCFromClient`'s wrapping in the bag.
fn reset_name(own: u64, item: i64, component: u64, values: &[Param]) -> RawMessage {
    let mut payload = encode_params(values);
    payload.push(0x00);
    let index = i64::try_from(component / 2).unwrap();
    let params = [
        Param::Int64(item),
        Param::text(net_event::RESET_NAME),
        Param::Int(index),
        Param::Int64(0),
        Param::text(payload),
    ];
    let bag = ContainerKind::Adventure.index();
    protocol::net_event_message(own, net_event::RECEIVE_ITEM_RPC_FROM_CLIENT, &params, bag)
}

/// The next rename answer to `player`, other messages skipped: its item, RPC and values.
async fn answer(player: &mut Player) -> (i64, String, Vec<Param>) {
    loop {
        let message = player.world.next().await;
        if message.type_id != wire::WorldNetEvent::TYPE_ID {
            continue;
        }
        let (actor, name, params) = server_event(&message);
        if actor != player.entity || name != "ReceiveItemRPC" {
            continue;
        }
        let [Param::Int64(item), rpc, Param::Int(_), payload] = &params[..] else {
            continue;
        };
        let rpc = String::from_utf8(rpc.as_text().unwrap().to_vec()).unwrap();
        if rpc != net_event::ON_NAME_CHANGE_RESPONSE && rpc != net_event::ON_CONSUMED_ITEM {
            continue;
        }
        let payload = payload.as_text().unwrap();
        let values = parse_params(payload.strip_suffix(&[0]).unwrap_or(payload)).unwrap();
        return (*item, rpc, values);
    }
}

/// The text of a rename refusal.
fn text(values: &[Param]) -> String {
    let [value] = values else {
        panic!("not one value: {values:?}");
    };
    String::from_utf8(value.as_text().unwrap().to_vec()).unwrap()
}

/// The next player's line on `player`'s AS, other `NET_NM` skipped: its sender and text.
async fn heard(player: &mut Player) -> (String, String) {
    loop {
        let message = player.as_conn.expect(wire::NetNm::TYPE_ID).await;
        if let Some(line) = libretrvd::reading::parse_player_line(&message) {
            return (line.sender, line.text);
        }
    }
}

/// A tag renames the club, a card the player; a refusal keeps either; both are used up; the
/// player's next login carries its new name; an admin renames the other player, who leaves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_name_change_card_renames_its_player_and_a_tag_its_club() {
    let harness = Harness::start_with(Options {
        world_content: Some(content()),
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    let mut a = enter(&harness, GLYPH_A, EMAIL_A, 81).await;
    let mut b = enter(&harness, GLYPH_B, EMAIL_B, 82).await;
    let [card, tag] = bag_items(&a);
    let mut admin = harness.admin().await;
    let clubs: Vec<ClubSummary> = admin.call_as(&Request::ClubList).await.unwrap();
    let club = i64::try_from(clubs[0].id).unwrap();
    let tag_component = net_event::CLUB_RENAMER_COMPONENT;
    let card_component = net_event::NAME_CHANGER_COMPONENT;

    // The tag: a name the club rules refuse is 0x20 and keeps it; a good one is 0x1D.
    let bad = [Param::Int64(club), Param::text("Zq!")];
    a.world
        .send(&reset_name(a.entity, tag, tag_component, &bad))
        .await;
    let refused = answer(&mut a).await;
    assert_eq!(
        refused,
        (
            tag,
            net_event::ON_NAME_CHANGE_RESPONSE.into(),
            vec![Param::Int(0x20)]
        )
    );
    let good = [Param::Int64(club), Param::text("Zq Two")];
    a.world
        .send(&reset_name(a.entity, tag, tag_component, &good))
        .await;
    let done = answer(&mut a).await;
    assert_eq!(
        done,
        (
            tag,
            net_event::ON_NAME_CHANGE_RESPONSE.into(),
            vec![Param::Int(0x1D)]
        )
    );
    let clubs: Vec<ClubSummary> = admin.call_as(&Request::ClubList).await.unwrap();
    assert_eq!(clubs[0].name, "Zq Two");

    // The card: too short, then B's name in other letters, each its key; then a free one.
    for (name, key) in [
        ("Zq", "$Name_TooShort"),
        ("ZQB", "$PlayerName_ErrorDuplicate"),
    ] {
        let asked = [Param::text(name)];
        a.world
            .send(&reset_name(a.entity, card, card_component, &asked))
            .await;
        let (item, rpc, values) = answer(&mut a).await;
        assert_eq!(
            (item, rpc.as_str()),
            (card, net_event::ON_NAME_CHANGE_RESPONSE)
        );
        assert_eq!(text(&values), key);
    }
    let asked = [Param::text("Zqnew")];
    a.world
        .send(&reset_name(a.entity, card, card_component, &asked))
        .await;
    let consumed = answer(&mut a).await;
    assert_eq!(
        consumed,
        (card, net_event::ON_CONSUMED_ITEM.into(), Vec::new())
    );

    // Both are gone from the bag.
    let list = Request::InventoryList(AccountParams {
        account: AccountRef::Id(libretrv_admin::AccountId(1)),
    });
    let held: InventoryReport = admin.call_as(&list).await.unwrap();
    assert_eq!(held.account.label.as_deref(), Some("Zqnew"));
    let prefabs: Vec<_> = held
        .slots
        .iter()
        .filter_map(|slot| slot.prefab.as_deref())
        .collect();
    assert!(
        !prefabs.contains(&CARD) && !prefabs.contains(&TAG),
        "{prefabs:?}"
    );

    // The client leaves to log in again (FACT); B hears it under its new name.
    drop(a);
    harness.wait_for_sessions(1).await;
    let mut a = enter(&harness, GLYPH_A, EMAIL_A, 83).await;
    // The club's world took the first world id: the hub's say channel by its own.
    let say = format!("$Channel_Say#{}", a.assignment.world_id);
    a.as_conn.send(&chat_line_on("hello", &say)).await;
    assert_eq!(
        heard(&mut b).await,
        ("Zqnew".to_owned(), "hello".to_owned())
    );

    // An admin renames B, who logs off to come back under it; nobody's name is unused a month.
    let rename = Request::AccountRename(RenameParams {
        account: AccountRef::Id(libretrv_admin::AccountId(2)),
        name: Some("Zqother".to_owned()),
        next_login: false,
    });
    let renamed: Renamed = admin.call_as(&rename).await.unwrap();
    assert_eq!(
        (renamed.account.label.as_deref(), renamed.ended),
        (Some("Zqother"), 1)
    );
    b.as_conn.closed().await;
    let reclaim = Request::AccountReclaimNames(ReclaimParams {
        days: Some(30),
        apply: false,
    });
    let reclaimed: Reclaimed = admin.call_as(&reclaim).await.unwrap();
    assert!(reclaimed.accounts.is_empty() && !reclaimed.applied);
    drop((a, b));
    harness.wait_for_sessions(0).await;
}
