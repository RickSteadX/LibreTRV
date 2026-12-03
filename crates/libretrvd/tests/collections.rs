//! An account's collections end to end: a new account's 0x1BC lists only what the game gives
//! every player; an admin's `collection.grant`
//! reaches the player at once and is stored, so the next entry holds it too; `collection.remove`
//! deletes it, a default cannot be removed, and a prefab trvd does not give is refused. An
//! admin's all-collections switch (`account.collections`) owns every collectable at once, power
//! rank included, through a rejoin, and turned off leaves the account's own rows; each turn is
//! audited. Every value is made up (the synthetic builder's two mounts, `_1` the default).

mod support;

use std::sync::Arc;

use libretrv_admin::results::{
    AuditEntry, CollectionListReport, CollectionReport, CollectionsModeReport, HeldCollectable,
};
use libretrv_admin::{
    AccountCollectionsParams, AccountId, AccountRef, AuditTailParams, CollectableKey,
    CollectionKindName, CollectionListParams, CollectionParams, CollectionsMode, Request,
};
use libretrv_codec::Message;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_entity::{EntityView, UpdateView, Val};
use libretrvd::world::content::SYNTHETIC_MARK;

use support::*;

const GLYPH: u64 = 900_000_000_000_971;
const EMAIL: &str = "zq.collections@example.invalid";
const SWITCH_GLYPH: u64 = 900_000_000_000_972;
const SWITCH_EMAIL: &str = "zq.switch@example.invalid";

/// The synthetic builder's mount `n`.
fn mount(n: u32) -> String {
    format!("collections/mount/{SYNTHETIC_MARK}_{n}")
}

/// The placeholder content with the second mount carrying a collection bonus of 30 power rank.
fn bonus_content() -> Arc<libretrv_world::WorldContent> {
    use libretrv_content::tables::{CollectionBonus, ItemCatalog, ItemDef};
    let placeholder = libretrvd::world::tables::placeholder();
    let mut items = placeholder.items.items.clone();
    items.push(ItemDef {
        collection_bonus: Some(CollectionBonus {
            modifiers: Vec::new(),
            power_rank_key: 500,
            power_rank_label: "zq_dragon_powerrank".into(),
        }),
        ..ItemDef::new(&mount(2))
    });
    let mut ranks = placeholder.power_ranks.clone();
    ranks.rows.insert(500, 30);
    Arc::new(
        Arc::unwrap_or_clone(placeholder)
            .with_items(ItemCatalog::from_items(items))
            .with_power_ranks(ranks),
    )
}

/// The own entity's next update that carries 0x1BC: its body.
async fn next_collections(player: &mut Player) -> Vec<u8> {
    loop {
        let message = player.world.next().await;
        if message.type_id != wire::WorldEntityUpdate::TYPE_ID
            || message.field(0).and_then(|f| f.value.as_int()) != Some(i128::from(player.entity))
        {
            continue;
        }
        let run = message.field(1).unwrap().value.as_bytes().unwrap();
        if let Some(found) = UpdateView::parse_lenient(run).unwrap().component(0x1bc) {
            return found.body().to_vec();
        }
    }
}

/// The mounts 0x1BC lists as owned, in `body`.
fn mounts(body: &[u8]) -> Vec<Val> {
    let view = libretrv_entity::ComponentView::parse(0x1bc, body).unwrap();
    let Some(Val::Obj(mounts)) = view.get(0, 2) else {
        panic!("the mounts");
    };
    let Some(Val::List(owned)) = mounts.get(0, 0) else {
        panic!("the owned mounts");
    };
    owned.clone()
}

/// The 0x1BC of the own entity `player` entered with.
fn entered(player: &Player) -> Vec<u8> {
    let blob = player.loaded.field(2).unwrap().value.as_bytes().unwrap();
    let entity = EntityView::parse(blob).unwrap();
    entity.component(0x1bc).unwrap().body().to_vec()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_account_owns_the_defaults_and_a_grant_is_seen_stored_and_removed() {
    let harness = Harness::start().await;
    let id = harness.allow_and_skip(GLYPH, "Zq Collections").await;
    let account = || AccountRef::Id(AccountId(id));
    let mut admin = harness.admin().await;
    let change = |prefab: &str, grant: bool| {
        let params = CollectionParams {
            account: account(),
            prefab: Some(CollectableKey::new(prefab).unwrap()),
            kind: None,
        };
        if grant {
            Request::CollectionGrant(params)
        } else {
            Request::CollectionRemove(params)
        }
    };

    // A new account owns the default mount alone.
    let player = enter(&harness, GLYPH, EMAIL, 1).await;
    assert_eq!(mounts(&entered(&player)), [Val::Str(mount(1))]);

    // A grant is seen at once: an update of the own entity with its collections.
    let mut player = player;
    let granted: CollectionReport = admin.call_as(&change(&mount(2), true)).await.unwrap();
    assert_eq!((granted.online, granted.changed), (true, vec![mount(2)]));
    let shown = next_collections(&mut player).await;
    assert_eq!(mounts(&shown), [Val::Str(mount(1)), Val::Str(mount(2))]);

    // Stored: the next entry holds it, and the list says so.
    drop(player);
    harness.wait_for_sessions(0).await;
    let again = enter(&harness, GLYPH, EMAIL, 2).await;
    assert_eq!(
        mounts(&entered(&again)),
        [Val::Str(mount(1)), Val::Str(mount(2))]
    );
    drop(again);
    harness.wait_for_sessions(0).await;
    let listed: CollectionListReport = admin
        .call_as(&Request::CollectionList(CollectionListParams {
            account: account(),
            kind: Some(CollectionKindName::Mount),
        }))
        .await
        .unwrap();
    let [held] = &listed.kinds[..] else {
        panic!("one kind: {listed:?}");
    };
    assert_eq!((held.owned, held.total), (2, 2));

    // A removal deletes it; the default cannot be removed; trvd gives no unknown prefab.
    let removed: CollectionReport = admin.call_as(&change(&mount(2), false)).await.unwrap();
    assert_eq!((removed.online, removed.changed), (false, vec![mount(2)]));
    let back = enter(&harness, GLYPH, EMAIL, 3).await;
    assert_eq!(mounts(&entered(&back)), [Val::Str(mount(1))]);
    for refused in [
        change(&mount(1), false),
        change("collections/mount/nope", true),
    ] {
        assert!(admin.call_as::<CollectionReport>(&refused).await.is_err());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_all_collections_switch_owns_everything_at_once_and_earned_keeps_the_rows() {
    let harness = Harness::start_with(Options {
        world_content: Some(bonus_content()),
        ..Options::default()
    })
    .await;
    let id = harness.allow_and_skip(SWITCH_GLYPH, "Zq Switch").await;
    let account = || AccountRef::Id(AccountId(id));
    let mut admin = harness.admin().await;
    let wings = format!("collections/wings/{SYNTHETIC_MARK}_1");
    harness.collect(id, &wings).await;
    let switch = |mode| {
        Request::AccountCollections(AccountCollectionsParams {
            account: account(),
            mode,
        })
    };
    let list = |kind| {
        Request::CollectionList(CollectionListParams {
            account: account(),
            kind: Some(kind),
        })
    };

    // Earned: the default mount; the switch owns both at once, the bonus with them.
    let mut player = enter(&harness, SWITCH_GLYPH, SWITCH_EMAIL, 1).await;
    assert_eq!(mounts(&entered(&player)), [Val::Str(mount(1))]);
    let before: CollectionListReport = admin
        .call_as(&list(CollectionKindName::Mount))
        .await
        .unwrap();
    assert_eq!(
        (before.mode, before.kinds[0].owned),
        (CollectionsMode::Earned, 1)
    );
    let all: CollectionsModeReport = admin.call_as(&switch(CollectionsMode::All)).await.unwrap();
    assert_eq!((all.mode, all.online), (CollectionsMode::All, true));
    let rank = |report: Option<i64>| report.expect("a power rank in a world");
    assert_eq!(rank(all.power_rank), rank(before.power_rank) + 30);
    let both = [Val::Str(mount(1)), Val::Str(mount(2))];
    assert_eq!(mounts(&next_collections(&mut player).await), both);

    // Kept through a rejoin.
    drop(player);
    harness.wait_for_sessions(0).await;
    let again = enter(&harness, SWITCH_GLYPH, SWITCH_EMAIL, 2).await;
    assert_eq!(mounts(&entered(&again)), both);
    drop(again);
    harness.wait_for_sessions(0).await;

    // Earned again: the default and the account's own row, nothing else.
    let earned: CollectionsModeReport = admin
        .call_as(&switch(CollectionsMode::Earned))
        .await
        .unwrap();
    assert_eq!(
        (earned.mode, earned.online),
        (CollectionsMode::Earned, false)
    );
    let back = enter(&harness, SWITCH_GLYPH, SWITCH_EMAIL, 3).await;
    assert_eq!(mounts(&entered(&back)), [Val::Str(mount(1))]);
    let held = |key: &str, default| HeldCollectable {
        key: key.to_owned(),
        default,
    };
    let mounts_held: CollectionListReport = admin
        .call_as(&list(CollectionKindName::Mount))
        .await
        .unwrap();
    assert_eq!(mounts_held.kinds[0].earned, [held(&mount(1), true)]);
    let wings_held: CollectionListReport = admin
        .call_as(&list(CollectionKindName::Wings))
        .await
        .unwrap();
    assert_eq!(wings_held.mode, CollectionsMode::Earned);
    assert_eq!(
        (wings_held.kinds[0].owned, &wings_held.kinds[0].earned[..]),
        (1, &[held(&wings, false)][..])
    );

    // Each turn audited.
    let tail: Vec<AuditEntry> = admin
        .call_as(&Request::AuditTail(AuditTailParams {
            n: 10,
            action_prefix: Some("account.collections".to_owned()),
        }))
        .await
        .unwrap();
    let mut notes: Vec<_> = tail.into_iter().filter_map(|row| row.note).collect();
    notes.sort();
    assert_eq!(notes, ["all to earned", "earned to all"]);
}

/// The badges (kind 14, 0x1BC f15) a player starred, by position, in a 0x1BC body or update.
fn starred_badges(body: &[u8]) -> Vec<(u64, String)> {
    let view = libretrv_entity::ComponentView::parse(0x1bc, body).unwrap();
    let Some(Val::Obj(badges)) = view.get(0, 15) else {
        panic!("the badges: {:?}", view.get(0, 15));
    };
    let Some(Val::Map(starred)) = badges.get(0, 2) else {
        panic!("the starred badges: {:?}", badges.get(0, 2));
    };
    let key = |element: &Val| match element {
        Val::Obj(element) => match element.get(0, 0) {
            Some(Val::Str(key)) => key.clone(),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    starred
        .iter()
        .map(|(at, element)| (*at, key(element)))
        .collect()
}

/// A badge starred (`SetFavorite`), reordered (`SwapFavoritePositions`) and unstarred keeps its
/// place after a fresh entry: the HUD tracker and the Journal read 0x1BC f15 f2 in rising
/// position, and a swap of a badge that is no favourite fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_starred_badge_stays_first_after_reentry() {
    use libretrv_codec::{Blob, RawMessage};
    use libretrvd::world::content::PlayerBuilder;
    use libretrvd::world::net_event::{self, Param};

    const BADGE_GLYPH: u64 = 900_000_000_000_973;
    const BADGE_EMAIL: &str = "zq.badges@example.invalid";
    let [a, b, c] = ["zq_a", "zq_b", "zq_c"].map(|name| format!("collections/badge/{name}"));
    let badges = vec![a.clone(), b.clone(), c.clone()];
    let players = PlayerBuilder::synthetic().with_owned_only(14, badges);
    let entry = libretrvd::HubEntry::synthetic_with(players, None).unwrap();
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(entry)),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(BADGE_GLYPH, "Zq Badges").await;
    let event = |own: u64, name: &str, params: &[Param]| -> RawMessage {
        wire::WorldNetEvent {
            entity_id: own,
            params: Blob::new("NetEventParams", net_event::encode_params(params)),
            event_name: name.to_owned(),
            event_constant: Some(222),
            ..Default::default()
        }
        .to_raw()
    };
    let star = |own, key: &str, on: bool| {
        let on = Param::Uint(u64::from(on));
        event(own, "SetFavorite", &[Param::Int(14), Param::text(key), on])
    };
    let swap = |own, x: &str, y: &str| {
        let keys = [Param::Int(14), Param::text(x), Param::text(y)];
        event(own, "SwapFavoritePositions", &keys)
    };
    let listed = |pairs: &[(u64, &String)]| -> Vec<(u64, String)> {
        pairs
            .iter()
            .map(|(at, key)| (*at, (*key).clone()))
            .collect()
    };

    let mut player = enter(&harness, BADGE_GLYPH, BADGE_EMAIL, 1).await;
    let own = player.entity;
    // Each star takes the place after the highest.
    for key in [&a, &b, &c] {
        player.world.send(&star(own, key, true)).await;
    }
    let mut shown = Vec::new();
    for _ in 0..3 {
        shown = starred_badges(&next_collections(&mut player).await);
    }
    assert_eq!(shown, listed(&[(0, &a), (1, &b), (2, &c)]));
    // C to the front, B unstarred: the places are not closed up.
    player.world.send(&swap(own, &a, &c)).await;
    let swapped = starred_badges(&next_collections(&mut player).await);
    assert_eq!(swapped, listed(&[(0, &c), (1, &b), (2, &a)]));
    player.world.send(&star(own, &b, false)).await;
    let unstarred = starred_badges(&next_collections(&mut player).await);
    assert_eq!(unstarred, listed(&[(0, &c), (2, &a)]));
    // A swap with B, no favourite now, fails and changes nothing.
    player.world.send(&swap(own, &a, &b)).await;
    loop {
        let message = player.world.next().await;
        assert_ne!(message.type_id, wire::WorldEntityUpdate::TYPE_ID);
        let Ok(event) = wire::WorldNetEvent::from_raw(&message) else {
            continue;
        };
        if event.event_name == "OnSwapFavoriteFail" {
            let params = net_event::parse_params(&event.params.bytes).unwrap();
            assert_eq!(params, [Param::Int(14)]);
            assert_eq!(event.event_constant, Some(222));
            break;
        }
    }

    // A fresh entry holds them where they were: C first.
    drop(player);
    harness.wait_for_sessions(0).await;
    let again = enter(&harness, BADGE_GLYPH, BADGE_EMAIL, 2).await;
    assert_eq!(starred_badges(&entered(&again)), unstarred);
}
