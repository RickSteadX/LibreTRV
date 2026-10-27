//! An admin's change of an account's collections end to end (docs/gear-plan.md step 14):
//! `collection.remove` of a kind for an account in no world is stored, `collection.list` says so,
//! the next entry's 0x1BC lacks them; `collection.grant` reaches the player at once, and a prefab
//! troved does not give is refused. Every value is made up (the synthetic builder's two mounts).

mod support;

use trove_admin::results::{CollectionListReport, CollectionReport};
use trove_admin::{
    AccountId, AccountRef, CollectionKindName, CollectionListParams, CollectionParams, PrefabPath,
    Request,
};
use trove_codec::Message;
use trove_codec::generated::exe_103_457 as wire;
use trove_entity::{EntityView, UpdateView, Val};
use troved::world::content::SYNTHETIC_MARK;

use support::*;

const GLYPH: u64 = 900_000_000_000_971;
const EMAIL: &str = "zq.collections@example.invalid";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admins_collection_change_is_stored_listed_and_seen_at_once() {
    let harness = Harness::start().await;
    let id = harness.allow_and_skip(GLYPH, "Zq Collections").await;
    let account = || AccountRef::Id(AccountId(id));
    let mut admin = harness.admin().await;
    let mount = |n: u32| format!("collections/mount/{SYNTHETIC_MARK}_{n}");

    // In no world: both mounts taken away, stored.
    let removed: CollectionReport = admin
        .call_as(&Request::CollectionRemove(CollectionParams {
            account: account(),
            prefab: None,
            kind: Some(CollectionKindName::Mount),
        }))
        .await
        .unwrap();
    assert!(!removed.online);
    assert_eq!(removed.changed, [mount(1), mount(2)]);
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
    assert_eq!((held.owned, held.total), (0, 2));

    // The entry's 0x1BC lists no mount.
    let mut player = enter(&harness, GLYPH, EMAIL, 1).await;
    let blob = player
        .loaded
        .field(2)
        .unwrap()
        .value
        .as_bytes()
        .unwrap()
        .to_vec();
    let entity = EntityView::parse(&blob).unwrap();
    let collections = entity.component(0x1bc).unwrap();
    let Some(Val::Obj(mounts)) = collections.get(0, 2) else {
        panic!("the mounts");
    };
    assert_eq!(mounts.get(0, 0), Some(&Val::List(Vec::new())));

    // One given back, at once: an update of the own entity with its collections.
    let granted: CollectionReport = admin
        .call_as(&Request::CollectionGrant(CollectionParams {
            account: account(),
            prefab: Some(PrefabPath::new(mount(2)).unwrap()),
            kind: None,
        }))
        .await
        .unwrap();
    assert!(granted.online);
    assert_eq!(granted.changed, [mount(2)]);
    loop {
        let message = player.world.next().await;
        if message.type_id != wire::WorldEntityUpdate::TYPE_ID
            || message.field(0).and_then(|f| f.value.as_int()) != Some(i128::from(player.entity))
        {
            continue;
        }
        let run = message.field(1).unwrap().value.as_bytes().unwrap();
        if UpdateView::parse_lenient(run)
            .unwrap()
            .component(0x1bc)
            .is_some()
        {
            break;
        }
    }
    // A prefab troved does not give is refused.
    let refused = admin
        .call_as::<CollectionReport>(&Request::CollectionGrant(CollectionParams {
            account: account(),
            prefab: Some(PrefabPath::new("collections/mount/nope").unwrap()),
            kind: None,
        }))
        .await;
    assert!(refused.is_err());
}
