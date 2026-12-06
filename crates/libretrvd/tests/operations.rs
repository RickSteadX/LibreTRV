//! Operations end to end (`libretrvd::reload`): a data file of `world.data_dir` changed while a
//! player plays is picked up by `server.reload` without dropping its session, and one that does
//! not parse changes nothing. Every value is made up.

mod support;

use std::time::Duration;

use libretrv_admin::operations::ReloadReport;
use libretrv_admin::results::MobList;
use libretrv_admin::{AdminError, Request};
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Blob, Message as _};
use libretrv_world::data::Data;
use libretrvd::world::net_event::{self, Param};

use support::*;

/// The most mobs one `mob.spawn` brings: one a spawn offset of data/tuning.yaml's.
async fn spawn_max(harness: &Harness) -> u32 {
    let list: MobList = harness
        .admin()
        .await
        .call_as(&Request::MobList)
        .await
        .unwrap();
    list.spawn_max
}

/// The client's `Ping` and trvd's answer to it: the session is alive.
async fn pings(player: &mut Player) {
    let ping = wire::WorldNetEvent {
        entity_id: player.entity,
        params: Blob::new(
            "NetEventParams",
            net_event::encode_params(&[Param::F64(12.5), Param::F64(0.0)]),
        ),
        event_name: "Ping".to_owned(),
        event_constant: Some(84),
        ..Default::default()
    };
    player.world.send(&ping.to_raw()).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        match player.world.read(left).await {
            Some(Read::Message(message)) if message.type_id == wire::WorldNetEvent::TYPE_ID => {
                if server_event(&message).1 == "Ping" {
                    return;
                }
            }
            Some(Read::Message(_)) => {}
            Some(Read::Closed) => panic!("the session ended"),
            None => panic!("no Ping answered within 30 s"),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_changed_data_file_is_picked_up_by_reload_without_dropping_a_session() {
    let data = tempfile::tempdir().unwrap();
    let tuning_path = data.path().join("tuning.yaml");
    let tuning = Data::builtin_text("tuning.yaml").unwrap();
    // Two admin spawn offsets of the five at start.
    let five = "offsets: [[3.0, 0.0, 0.0], [3.0, 0.0, 2.0], [3.0, 0.0, -2.0], [5.0, 0.0, 1.0], \
                [5.0, 0.0, -1.0]]";
    assert!(
        tuning.contains(five),
        "data/tuning.yaml's admin_spawn changed"
    );
    let two = tuning.replacen(five, "offsets: [[3.0, 0.0, 0.0], [3.0, 0.0, 2.0]]", 1);
    std::fs::write(&tuning_path, &two).unwrap();
    let harness = Harness::start_with(Options {
        data_dir: Some(data.path().to_owned()),
        ..Options::default()
    })
    .await;
    assert_eq!(spawn_max(&harness).await, 2, "the folder's tuning at start");
    let glyph = 900_000_000_000_361;
    harness.allow_and_skip(glyph, "Zqreload").await;
    let mut player = enter(&harness, glyph, "zqreload@example.invalid", 36).await;

    // Three offsets now: the reload takes the changed file, and the session goes on.
    let three = tuning.replacen(
        five,
        "offsets: [[3.0, 0.0, 0.0], [3.0, 0.0, 2.0], [3.0, 0.0, -2.0]]",
        1,
    );
    std::fs::write(&tuning_path, &three).unwrap();
    let mut admin = harness.admin().await;
    let report: ReloadReport = admin.call_as(&Request::ServerReload).await.unwrap();
    assert_eq!(report.data_files, ["tuning.yaml"]);
    assert!(
        report.applied.is_empty() && report.restart.is_empty(),
        "{report:?}"
    );
    assert!(report.worlds_kept >= 1, "the hub runs on: {report:?}");
    assert_eq!(spawn_max(&harness).await, 3);
    pings(&mut player).await;

    // Read again unchanged, nothing is reloaded; a file that does not parse changes nothing.
    let again: ReloadReport = admin.call_as(&Request::ServerReload).await.unwrap();
    assert!(again.data_files.is_empty(), "{again:?}");
    std::fs::write(&tuning_path, "admin_spawn: [not, a, table").unwrap();
    let refused = admin.call(&Request::ServerReload).await.unwrap_err();
    let refused = refused.rpc().expect("trvd's refusal");
    assert_eq!(refused.code, AdminError::INVALID_STATE, "{refused:?}");
    assert!(refused.message.contains("tuning.yaml"), "{refused:?}");
    assert_eq!(spawn_max(&harness).await, 3);
    pings(&mut player).await;
}
