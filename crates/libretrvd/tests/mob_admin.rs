//! The admin methods that do what an admin's `!spawn`, `!despawn` and `!where` do, for an
//! account's player rather than the admin's own (`mob.list`, `mob.spawn`, `mob.despawn`,
//! `player.where`; the admin GUI's Mobs and Players tabs). A hidden puppet stands in for the
//! player; the mobs are the synthetic catalog's. Accounts and names are made up.

mod support;

use std::sync::Arc;

use libretrv_admin::results::{MobDespawnReport, MobList, MobSpawnReport, PlayerWhereabouts};
use libretrv_admin::{
    AccountId, AccountParams, AccountRef, AdminError, MobName, MobSpawnParams, PuppetAddParams,
    Request,
};
use libretrvd::world::content::MobCatalog;

use support::*;

const PLAYER: u64 = 900_000_000_000_901;
const IDLE: u64 = 900_000_000_000_902;

fn spawn(account: u64, mob: &str, count: u32) -> Request {
    Request::MobSpawn(MobSpawnParams {
        account: AccountRef::Id(AccountId(account)),
        mob: MobName::new(mob).unwrap(),
        count,
        role: None,
    })
}

fn of(account: u64) -> AccountParams {
    AccountParams {
        account: AccountRef::Id(AccountId(account)),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admin_spawns_and_despawns_mobs_beside_a_player_and_finds_it() {
    let mut harness = Harness::start_with(Options {
        mobs: Some(Arc::new(MobCatalog::synthetic())),
        ..Options::default()
    })
    .await;
    let player = harness.allow_and_skip(PLAYER, "Standin").await;
    let idle = harness.allow_and_skip(IDLE, "Idle").await;
    let mut admin = harness.admin().await;

    let list: MobList = admin.call_as(&Request::MobList).await.unwrap();
    assert!(list.available);
    assert!(list.mobs.iter().any(|mob| mob == "spider"));
    assert_eq!(list.spawn_max, libretrv_admin::MOB_SPAWN_MAX);

    let _: serde_json::Value = admin
        .call(&Request::PuppetAdd(PuppetAddParams {
            account: AccountRef::Id(AccountId(player)),
            world: None,
            name: None,
            visible: false,
        }))
        .await
        .unwrap();

    let at: PlayerWhereabouts = admin
        .call_as(&Request::PlayerWhere(of(player)))
        .await
        .unwrap();
    assert_eq!(at.account.id, AccountId(player));
    assert_eq!(at.world_name, "hub");
    assert_eq!((at.players, at.mobs), (1, 0));

    let spawned: MobSpawnReport = admin.call_as(&spawn(player, "spider", 2)).await.unwrap();
    assert_eq!((spawned.mob.as_str(), spawned.spawned), ("spider", 2));
    assert_eq!(spawned.world, at.world);
    let at: PlayerWhereabouts = admin
        .call_as(&Request::PlayerWhere(of(player)))
        .await
        .unwrap();
    assert_eq!(at.mobs, 2);

    let removed: MobDespawnReport = admin
        .call_as(&Request::MobDespawn(of(player)))
        .await
        .unwrap();
    assert_eq!(removed.removed, 2);

    // Both changes are audited against the account.
    let tail: Vec<libretrv_admin::results::AuditEntry> = admin
        .call_as(&Request::AuditTail(libretrv_admin::AuditTailParams {
            n: 10,
            action_prefix: Some("mob.".to_owned()),
        }))
        .await
        .unwrap();
    let target = format!("account:{player}");
    let actions: Vec<&str> = tail
        .iter()
        .filter(|row| row.target.as_deref() == Some(target.as_str()))
        .map(|row| row.action.as_str())
        .collect();
    assert_eq!(actions, ["mob.spawn", "mob.despawn"]);

    // An account in no world, a mob nobody knows, too many mobs.
    let refused =
        |error: libretrv_admin::ClientError| -> AdminError { error.rpc().unwrap().clone() };
    let error = refused(admin.call(&spawn(idle, "spider", 1)).await.unwrap_err());
    assert!(
        error.message.contains("not in a world"),
        "{}",
        error.message
    );
    let error = refused(
        admin
            .call(&Request::PlayerWhere(of(idle)))
            .await
            .unwrap_err(),
    );
    assert!(
        error.message.contains("not in a world"),
        "{}",
        error.message
    );
    let error = refused(admin.call(&spawn(player, "nobody", 1)).await.unwrap_err());
    assert_eq!(error.code, AdminError::NOT_FOUND, "{}", error.message);
    let error = refused(admin.call(&spawn(player, "spider", 6)).await.unwrap_err());
    assert_eq!(error.code, AdminError::INVALID_PARAMS, "{}", error.message);
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_the_mob_prefabs_a_spawn_is_refused() {
    let mut harness = Harness::start().await;
    let player = harness.allow_and_skip(PLAYER, "Standin").await;
    let mut admin = harness.admin().await;
    let list: MobList = admin.call_as(&Request::MobList).await.unwrap();
    assert!(!list.available);
    let _: serde_json::Value = admin
        .call(&Request::PuppetAdd(PuppetAddParams {
            account: AccountRef::Id(AccountId(player)),
            world: None,
            name: None,
            visible: false,
        }))
        .await
        .unwrap();
    let error = admin.call(&spawn(player, "spider", 1)).await.unwrap_err();
    let error = error.rpc().unwrap();
    assert_eq!(error.code, AdminError::INVALID_STATE, "{}", error.message);
    harness.stop().await;
}
