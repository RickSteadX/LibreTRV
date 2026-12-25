//! The load test end to end (`bench.set`, `bench.show`, `bench.stop`): its players come into the
//! hub, a real client sees them unless they are hidden, and nothing of them stays.

mod support;

use std::time::Duration;

use libretrv_admin::{BenchActivity, BenchSetParams, BenchShowParams, BenchStatus, Request};
use libretrv_admin::{WorldName, WorldRef};
use libretrvd::reading;

use support::*;

const PLAYER: u64 = 900_000_000_000_701;

async fn set(harness: &Harness, params: BenchSetParams) -> BenchStatus {
    let mut admin = harness.admin().await;
    admin.call_as(&Request::BenchSet(params)).await.unwrap()
}

/// The test once `players` are in and a few seconds of them were measured.
async fn measured(harness: &Harness, players: u32) -> BenchStatus {
    let mut admin = harness.admin().await;
    let show = Request::BenchShow(BenchShowParams { seconds: Some(5) });
    for _ in 0..200 {
        let status: BenchStatus = admin.call_as(&show).await.unwrap();
        assert_eq!(status.trouble, None);
        let window = status.window.as_ref();
        if status.players == players && window.is_some_and(|window| window.seconds > 1.5) {
            return status;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{players} players were not measured in 20 s");
}

fn start(players: u32, hidden: bool) -> BenchSetParams {
    BenchSetParams {
        players,
        world: Some(WorldRef::Name(WorldName::new("hub").unwrap())),
        activity: Some(BenchActivity::Walk),
        hidden,
        minutes: Some(5),
    }
}

/// How many other players `client` is shown until none came for a second.
async fn shown(client: &mut Client) -> usize {
    let mut count = 0;
    while let Ok(message) = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let message = client.next().await;
            if reading::parse_player_full_data(&message).is_some() {
                return message;
            }
        }
    })
    .await
    {
        drop(message);
        count += 1;
    }
    count
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn players_come_and_go() {
    let harness = Harness::start().await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 71).await;
    let client = &mut player.world;

    let started = set(&harness, start(12, false)).await;
    assert_eq!(
        (started.wanted, started.world_name),
        (12, Some("hub".into()))
    );
    assert_eq!(shown(client).await, 12);
    let window = measured(&harness, 12).await.window.unwrap();
    assert_eq!(window.players, 13, "the watcher too");
    assert!(window.relay_p50_ms.is_some() && window.sent_kb_s > 0.0);

    // Fewer, more; another world or activity is another test.
    let more = |players| BenchSetParams {
        players,
        ..BenchSetParams::default()
    };
    set(&harness, more(3)).await;
    assert_eq!(measured(&harness, 3).await.window.unwrap().players, 4);
    set(&harness, more(5)).await;
    measured(&harness, 5).await;
    let mut admin = harness.admin().await;
    let fight = BenchSetParams {
        activity: Some(BenchActivity::Fight),
        ..more(5)
    };
    admin.call(&Request::BenchSet(fight)).await.unwrap_err();

    // Nobody is left, and no account of theirs in the list.
    let _: BenchStatus = admin.call_as(&Request::BenchStop).await.unwrap();
    let over: BenchStatus = (admin
        .call_as(&Request::BenchShow(BenchShowParams::default()))
        .await)
        .unwrap();
    assert_eq!(over, BenchStatus::default());
    let worlds: Vec<libretrv_admin::results::WorldSummary> =
        admin.call_as(&Request::WorldList).await.unwrap();
    assert_eq!(worlds[0].players, 1);
    let accounts: serde_json::Value = admin.call(&Request::AccountList).await.unwrap();
    assert_eq!(accounts.as_array().unwrap().len(), 1);

    // Those who roam are seen too, on their mounts.
    while tokio::time::timeout(Duration::from_millis(300), client.next())
        .await
        .is_ok()
    {}
    let roam = BenchSetParams {
        activity: Some(BenchActivity::Roam),
        ..start(3, false)
    };
    set(&harness, roam).await;
    let mut riders = std::collections::BTreeSet::new();
    let ridden = tokio::time::timeout(Duration::from_secs(10), async {
        while riders.len() < 3 {
            let message = client.next().await;
            let action = reading::parse_action_update(&message);
            if let Some(action) = action.filter(|action| action.conveyance == Some((0, Some(12)))) {
                riders.insert(action.entity);
            }
        }
    });
    ridden.await.expect("three players on their mounts");
    let _: BenchStatus = admin.call_as(&Request::BenchStop).await.unwrap();

    // Hidden ones play for the numbers alone.
    while tokio::time::timeout(Duration::from_millis(300), client.next())
        .await
        .is_ok()
    {}
    set(&harness, start(4, true)).await;
    measured(&harness, 4).await;
    assert_eq!(shown(client).await, 0);
}
