//! trvd's telemetry end to end: its book reads the worlds' numbers on its own timer and
//! `telemetry.report` sums a window of it; with telemetry off the method says so. Every client call
//! counts once by its kind, with how trvd met it, its shape and, for a request the client waits
//! on, its answer time; and play shows in the usage by feature, world and session. Every value is
//! made up.

mod support;

use std::time::Duration;

use libretrv_admin::results::{CallRow, TelemetryReport};
use libretrv_admin::{
    AdminError, Request, TelemetryReportParams, TelemetrySection, TelemetryWindow,
};
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Blob, Message as _, RawMessage};
use libretrvd::telemetry::{TelemetrySettings, Thresholds};
use libretrvd::world::net_event::{self, Param};

use support::*;

/// Telemetry as trvd runs it, each connection's tally merged at every message.
fn merged_at_once() -> Options {
    Options {
        telemetry: Some(TelemetrySettings {
            thresholds: Thresholds {
                merge_every_s: 0,
                ..Thresholds::default()
            },
            ..TelemetrySettings::default()
        }),
        ..Options::default()
    }
}

fn client_event(actor: u64, name: &str, params: &[Param], component: Option<u32>) -> RawMessage {
    wire::WorldNetEvent {
        entity_id: actor,
        params: Blob::new("NetEventParams", net_event::encode_params(params)),
        event_name: name.to_owned(),
        event_constant: component,
        ..Default::default()
    }
    .to_raw()
}

fn ping(actor: u64) -> RawMessage {
    client_event(
        actor,
        "Ping",
        &[Param::F64(12.5), Param::F64(0.0)],
        Some(84),
    )
}

/// Reads `conn` until the server's net event `name`; panics if the connection ends first.
async fn until_event(conn: &mut Client, name: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        match conn.read(left).await {
            Some(Read::Message(message)) if message.type_id == wire::WorldNetEvent::TYPE_ID => {
                if server_event(&message).1 == name {
                    return;
                }
            }
            Some(Read::Message(_)) => {}
            Some(Read::Closed) => panic!("the connection ended before {name}"),
            None => panic!("no {name} within 60 s"),
        }
    }
}

fn calls_report(all: bool) -> Request {
    Request::TelemetryReport(TelemetryReportParams {
        section: TelemetrySection::Calls,
        window: TelemetryWindow::Hour,
        all,
        ..TelemetryReportParams::default()
    })
}

/// The calls report once the world connection's last merge has `Ping` in it.
async fn calls_once_merged(harness: &Harness) -> TelemetryReport {
    let mut admin = harness.admin().await;
    for _ in 0..100 {
        let report: TelemetryReport = admin.call_as(&calls_report(false)).await.unwrap();
        if world_event(&report, "Ping").is_some() {
            return report;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the world connection's calls were never merged");
}

fn world_event<'a>(report: &'a TelemetryReport, name: &str) -> Option<&'a CallRow> {
    report
        .calls
        .iter()
        .find(|row| row.role == "world" && row.kind == "event" && row.name == name)
}

fn issues() -> Request {
    Request::TelemetryReport(TelemetryReportParams {
        section: TelemetrySection::Issues,
        window: TelemetryWindow::Hour,
        ..TelemetryReportParams::default()
    })
}

fn usage() -> Request {
    Request::TelemetryReport(TelemetryReportParams {
        section: TelemetrySection::Usage,
        window: TelemetryWindow::Hour,
        ..TelemetryReportParams::default()
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_book_reads_the_worlds_think_times_and_a_report_sums_its_window() {
    // A loaded test machine may take one think past the 40 ms default; this test reads the
    // think times, not slow thinks, so no think counts as slow here.
    let thresholds = Thresholds {
        sample_every_s: 1,
        slow_think_ms: u64::MAX,
        ..Thresholds::default()
    };
    let harness = Harness::start_with(Options {
        telemetry: Some(TelemetrySettings {
            thresholds,
            ..TelemetrySettings::default()
        }),
        ..Options::default()
    })
    .await;
    let mut admin = harness.admin().await;
    let mut report: TelemetryReport = admin.call_as(&usage()).await.unwrap();
    for _ in 0..50 {
        if report.hist.contains_key("think_ns") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        report = admin.call_as(&usage()).await.unwrap();
    }
    let thinks = &report.hist["think_ns"];
    assert!(thinks.count > 0, "{report:?}");
    assert_eq!(report.window, "1h");
    assert_eq!(report.summary.runs, 1, "this run, nothing written yet");
    assert_eq!(report.summary.records, 0);
    assert!(report.summary.think_p99_ns.is_some());
    assert!(
        report
            .usage
            .iter()
            .any(|row| row.key == "think_p99_worst_ns" && row.peak > 0),
        "{:?}",
        report.usage
    );
    // Nothing was refused, dropped or failed.
    let summary: TelemetryReport = admin
        .call_as(&Request::TelemetryReport(TelemetryReportParams::default()))
        .await
        .unwrap();
    assert!(
        summary.summary.top_issues.is_empty(),
        "{:?}",
        summary.summary.top_issues
    );
    assert_eq!(summary.summary.unanswered, 0);

    let off = Harness::start_with(Options {
        telemetry: Some(TelemetrySettings::off()),
        ..Options::default()
    })
    .await;
    let refused = off.admin().await.call(&usage()).await.unwrap_err();
    let error = refused.rpc().unwrap();
    assert_eq!(error.code, AdminError::INVALID_STATE);
    assert!(
        error.message.contains("telemetry.enabled"),
        "{}",
        error.message
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unanswered_calls_count_once_per_kind_with_their_shape_and_an_answered_request_is_timed() {
    const MARKER: &str = "ZQTELEMETRYMARK GPU 9000";
    let harness = Harness::start_with(merged_at_once()).await;
    let glyph = 900_000_000_000_981;
    harness.allow_and_skip(glyph, "Zqtelemetry").await;
    let mut player = enter(&harness, glyph, "zqtelemetry@example.invalid", 81).await;
    let own = player.entity;
    let log_fps = client_event(own, "LogFps", &[Param::text(MARKER)], Some(84));
    player.world.send(&log_fps).await;
    player.world.send(&log_fps).await;
    // An item RPC no arm serves: `build_rpc`'s fall-through.
    let rpc = [
        Param::Int64(5),
        Param::text("GetBlockSuccessor"),
        Param::Int(100),
        Param::Int64(0),
        Param::text([0x00]),
    ];
    let rpc = client_event(own, net_event::RECEIVE_ITEM_RPC_FROM_CLIENT, &rpc, None);
    player.world.send(&rpc).await;
    let products = client_event(
        own,
        "RequestProductList",
        &[Param::text("PLAYERCLASS")],
        Some(83),
    );
    player.world.send(&products).await;
    until_event(&mut player.world, "HandleProductBookResponse").await;
    // Two messages in one frame: each counts as the dispatch gets it.
    let mut frame = log_fps.encode().unwrap();
    frame.extend(ping(own).encode().unwrap());
    player.world.send_payload(&frame).await.unwrap();
    until_event(&mut player.world, "Ping").await;
    drop(player);

    let report = calls_once_merged(&harness).await;
    let fps = world_event(&report, "LogFps").expect("LogFps counted");
    assert_eq!(fps.n, 3, "{fps:?}");
    assert_eq!(fps.f4, Some(84));
    assert_eq!(fps.out.get("ignored:by_design"), Some(&3), "{fps:?}");
    assert_eq!(
        (fps.area.as_str(), fps.expects.as_str()),
        ("diagnostics", "none")
    );
    assert!(fps.first <= fps.last, "{fps:?}");
    assert_eq!(fps.worlds.get("hub"), Some(&3), "{fps:?}");
    assert_eq!(fps.shapes, ["(string)"], "kinds only");
    let not_served = report
        .calls
        .iter()
        .find(|row| row.kind == "rpc")
        .expect("the RPC counted");
    assert_eq!(
        (not_served.name.as_str(), not_served.f4),
        ("ReceiveItemRPCFromClient/GetBlockSuccessor", Some(100))
    );
    assert_eq!(not_served.out.get("not_served"), Some(&1), "{not_served:?}");
    let ping = world_event(&report, "Ping").unwrap();
    assert_eq!((ping.n, ping.out.get("handled")), (1, Some(&1)), "{ping:?}");
    let book = report
        .replies
        .iter()
        .find(|row| row.ask == "RequestProductList")
        .expect("the product list timed");
    assert_eq!((book.answered, book.never), (1, 0), "{book:?}");
    assert_eq!(book.ms.count, 1);
    let text = serde_json::to_string(&report).unwrap();
    for secret in [
        "ZQTELEMETRYMARK",
        "zqtelemetry@",
        "Zqtelemetry",
        &glyph.to_string(),
    ] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}

/// The field 4 trvd's arm for `name` is guarded on, where it has a guard (`world/game.rs`
/// `net_event`): a name sent with another falls to `unhandled`.
fn guard(name: &str) -> Option<u32> {
    use net_event as e;
    let guarded: [(&[&str], u32); 12] = [
        (&[e::OPEN_PORTAL], e::OPEN_PORTAL_COMPONENT),
        (&e::CRAFTING_EVENTS, e::CRAFTING_COMPONENT_ID),
        (&e::FORGE_EVENTS, e::FORGE_COMPONENT_ID),
        (&e::DECONSTRUCT_EVENTS, e::DECONSTRUCT_COMPONENT_ID),
        (&[e::CLIENT_SEEN_ALL], e::CLAIMS_COMPONENT_ID),
        (
            &[e::NOTIFY_OPENED_UI, e::REFRESH_DAILY_REWARDS],
            e::LOGIN_REWARDS_COMPONENT_ID,
        ),
        (&e::BOARD_REQUESTS, e::LEADERBOARDS_COMPONENT_ID),
        (
            &[e::ADD_FAVORITE, e::REMOVE_FAVORITE],
            e::LEADERBOARDS_COMPONENT_ID,
        ),
        (&[e::CONSUME], e::COLLECTABLE_COMPONENT_ID),
        (&e::MARKET_EVENTS, e::MARKET_COMPONENT_ID),
        (&e::CLUB_EVENTS, e::CLUB_COMPONENT_ID),
        (&e::CLUB_EVENTS_UNSERVED, e::CLUB_COMPONENT_ID),
    ];
    guarded
        .iter()
        .find(|(names, _)| names.contains(&name))
        .map(|(_, component)| *component)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_client_call_is_counted_once_and_none_ends_the_connection() {
    let harness = Harness::start_with(merged_at_once()).await;
    let glyph = 900_000_000_000_982;
    harness.allow_and_skip(glyph, "Zqprobe").await;
    let mut admin = harness.admin().await;
    let catalogue: TelemetryReport = admin.call_as(&calls_report(true)).await.unwrap();
    let names: Vec<String> = catalogue
        .unseen
        .iter()
        .filter_map(|call| call.strip_prefix("world event "))
        .filter_map(|call| call.split_once(' ').map(|(name, _)| name.to_owned()))
        .filter(|name| !["AssignToHubWorld", "Ping"].contains(&name.as_str()))
        .collect();
    assert!(names.len() > 250, "{}", names.len());
    let mut player = enter(&harness, glyph, "zqprobe@example.invalid", 82).await;
    for name in &names {
        // Field 4 as trvd's arm guards it, else as the schema set or, for the names only S7
        // shows, the capture gives it.
        let f4 = match name.as_str() {
            "LogFps" => Some(84),
            "Equip" => Some(222),
            "Loot" => None,
            name => guard(name).or_else(|| wire::net_events::component(name)),
        };
        let event = client_event(player.entity, name, &[], f4);
        player.world.send(&event).await;
    }
    player.world.send(&ping(player.entity)).await;
    until_event(&mut player.world, "Ping").await;
    drop(player);

    let report = calls_once_merged(&harness).await;
    let mut unhandled = Vec::new();
    let ping = "Ping".to_owned();
    for name in names.iter().chain([&ping]) {
        let rows: Vec<&CallRow> = report
            .calls
            .iter()
            .filter(|row| row.kind == "event" && &row.name == name)
            .collect();
        let n: u64 = rows.iter().map(|row| row.n).sum();
        assert_eq!(n, 1, "{name}: {rows:?}");
        if rows.iter().any(|row| row.out.contains_key("unhandled")) {
            unhandled.push(name.as_str());
        }
    }
    unhandled.sort_unstable();
    eprintln!(
        "{} client net events trvd has no arm for: {}",
        unhandled.len(),
        unhandled.join(", ")
    );
    // The note lists them all; one that gained an arm is only told.
    let listed = unhandled_in_note();
    let unlisted: Vec<&str> = unhandled
        .iter()
        .copied()
        .filter(|name| !listed.contains(*name))
        .collect();
    assert!(
        unlisted.is_empty(),
        "unhandled but not in docs/research/unhandled-net-events.md: {unlisted:?}"
    );
    let handled: Vec<&String> = listed
        .iter()
        .filter(|name| !unhandled.contains(&name.as_str()))
        .collect();
    if !handled.is_empty() {
        eprintln!("handled now, still in the note: {handled:?}");
    }
}

/// The names docs/research/unhandled-net-events.md lists, in its `text` blocks.
fn unhandled_in_note() -> std::collections::BTreeSet<String> {
    let note = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/research/unhandled-net-events.md");
    let note = std::fs::read_to_string(note).unwrap();
    let mut names = std::collections::BTreeSet::new();
    let mut in_block = false;
    for line in note.lines() {
        match line.trim() {
            "```text" => in_block = true,
            "```" => in_block = false,
            words if in_block => names.extend(words.split_whitespace().map(str::to_owned)),
            _ => {}
        }
    }
    // The note was read: it lists many names, fewer as trvd handles more.
    assert!(names.len() > 100, "{}", names.len());
    names
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_request_is_counted_by_type_and_class_and_closes_as_refused() {
    let harness = Harness::start_with(merged_at_once()).await;
    let glyph = 900_000_000_000_983;
    harness.allow_and_skip(glyph, "Zqrefused").await;
    let mut player = enter(&harness, glyph, "zqrefused@example.invalid", 83).await;
    let own = player.entity;
    // A store product that does not exist: trvd answers with the purchase's refusal.
    let purchase = [
        Param::text("ZQNOSUCHPRODUCT"),
        Param::text("ZQCURMARK"),
        Param::Int(-1),
    ];
    let purchase = client_event(own, "RequestPurchase", &purchase, Some(83));
    player.world.send(&purchase).await;
    until_event(&mut player.world, "HandlePurchaseUpdate").await;
    // A class number trvd has no class for: trvd answers nothing.
    player.world.send(&set_class(own, 987_654)).await;
    player.world.send(&ping(own)).await;
    until_event(&mut player.world, "Ping").await;
    drop(player);

    let mut admin = harness.admin().await;
    let mut report: TelemetryReport = admin.call_as(&calls_report(false)).await.unwrap();
    for _ in 0..100 {
        if report.replies.iter().any(|row| row.ask == "SetClass") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        report = admin.call_as(&calls_report(false)).await.unwrap();
    }
    let reply = |ask: &str| {
        let row = report.replies.iter().find(|row| row.ask == ask);
        row.unwrap_or_else(|| panic!("{ask} timed: {:?}", report.replies))
    };
    let class = reply("SetClass");
    assert_eq!(
        (class.refused, class.never, class.answered),
        (1, 0, 0),
        "{class:?}"
    );
    let bought = reply("RequestPurchase");
    assert_eq!((bought.refused, bought.answered), (1, 0), "{bought:?}");

    let issues: TelemetryReport = admin.call_as(&issues()).await.unwrap();
    let count = |class: &str, key: &str| {
        let row = issues
            .issues
            .iter()
            .find(|row| row.class == class && row.key == key);
        row.map(|row| row.n)
    };
    assert_eq!(
        count(
            "refused/data_miss",
            "store::PurchaseRefusal::ProductNotFound"
        ),
        Some(1),
        "{:?}",
        issues.issues
    );
    assert_eq!(
        count("refused/data_miss", "host::ClassRefusal::UnknownNumber"),
        Some(1),
        "{:?}",
        issues.issues
    );
    let text = serde_json::to_string(&(&report, &issues)).unwrap();
    for secret in [
        "ZQNOSUCHPRODUCT",
        "ZQCURMARK",
        "987654",
        "zqrefused@",
        "Zqrefused",
        &glyph.to_string(),
    ] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_that_drops_without_logging_out_is_a_crash_suspect_and_one_that_logs_out_is_not() {
    let harness = Harness::start_with(Options {
        telemetry: Some(TelemetrySettings {
            thresholds: Thresholds {
                merge_every_s: 0,
                crash_hold_ms: 200,
                ..Thresholds::default()
            },
            ..TelemetrySettings::default()
        }),
        ..Options::default()
    })
    .await;
    let (glyph_a, glyph_b) = (900_000_000_000_984, 900_000_000_000_985);
    harness.allow_and_skip(glyph_a, "Zqquitter").await;
    harness.allow_and_skip(glyph_b, "Zqcrasher").await;
    let a = enter(&harness, glyph_a, "zqquitter@example.invalid", 84).await;
    let b = enter(&harness, glyph_b, "zqcrasher@example.invalid", 85).await;
    // A quits the game, then closes its world connection: a clean quit, whichever end trvd
    // meets first.
    let Player {
        mut as_conn,
        world,
        mapdata,
        ..
    } = a;
    let exit = wire::AuthLogout {
        reason: Some(1),
        unknown_fields: Vec::new(),
    };
    as_conn.send(&exit.to_raw()).await;
    drop((world, mapdata));
    assert!(as_conn.closed().await.is_empty());
    // B's connections drop with no logout, as a crashed client's do.
    drop(b);
    harness.wait_for_sessions(0).await;

    let mut admin = harness.admin().await;
    let count = |report: &TelemetryReport, class: &str, key: &str| {
        let rows = report.issues.iter();
        let rows = rows.filter(|row| row.class == class && row.key == key);
        rows.map(|row| row.n).sum::<u64>()
    };
    let mut report: TelemetryReport = admin.call_as(&issues()).await.unwrap();
    for _ in 0..100 {
        if count(&report, "crash_risk", "crash_suspect") > 0
            && count(&report, "disconnect", "as/logged_out_exit") > 0
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        report = admin.call_as(&issues()).await.unwrap();
    }
    // Past another hold, nothing else turns up.
    tokio::time::sleep(Duration::from_millis(400)).await;
    report = admin.call_as(&issues()).await.unwrap();
    assert_eq!(
        count(&report, "disconnect", "as/logged_out_exit"),
        1,
        "{:?}",
        report.issues
    );
    // B's AS connection, closed or reset as its socket had data unread.
    let dropped = count(&report, "disconnect", "as/peer_closed")
        + count(&report, "disconnect", "as/peer_reset");
    assert_eq!(dropped, 1, "{:?}", report.issues);
    assert_eq!(
        count(&report, "crash_risk", "crash_suspect"),
        1,
        "B's alone: {:?}",
        report.issues
    );
    assert_eq!(report.summary.crash_suspects, 1);
    let samples = &report.samples["crash_suspects"];
    assert_eq!(samples.len(), 1, "{samples:?}");
    let sample = &samples[0];
    assert_eq!(sample["world"], "hub", "{sample}");
    let received = sample["received"].as_array().unwrap();
    assert!(
        received.iter().any(|kind| kind["kind"] == "WORLD_READY"),
        "{sample}"
    );
    let sent = sample["sent"].as_array().unwrap();
    assert!(!sent.is_empty() && sent.iter().all(|kind| kind["ms_before"].is_u64()));
    let text = serde_json::to_string(&report).unwrap();
    for secret in [
        "Zqquitter",
        "Zqcrasher",
        "zqquitter@",
        "zqcrasher@",
        &glyph_a.to_string(),
        &glyph_b.to_string(),
        "127.0.0.1",
    ] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}

/// A window close's logout is the client's "log off", never the menu's own; a gap next to a frame
/// that sets the draw distance, the frame before it or the one that closes it, is the client's
/// settings pause (Settings > Video stops it there), while one between plain frames is a stall.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_window_close_logs_off_and_a_video_settings_pause_is_no_stall() {
    let harness = Harness::start_with(Options {
        telemetry: Some(TelemetrySettings {
            thresholds: Thresholds {
                merge_every_s: 0,
                stall_ms: 1_000,
                ..Thresholds::default()
            },
            ..TelemetrySettings::default()
        }),
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_987;
    harness.allow_and_skip(glyph, "Zqsettler").await;
    let Player {
        mut as_conn,
        mut world,
        mapdata,
        entity,
        ..
    } = enter(&harness, glyph, "zqsettler@example.invalid", 87).await;
    let draw = wire::WorldChannelJoin2 {
        draw_distance: 128,
        unknown_fields: Vec::new(),
    };
    let gap = || tokio::time::sleep(Duration::from_millis(1_300));
    // The first frame after the entry ends the loading, which is no gap.
    world.send(&ping(entity)).await;
    gap().await;
    world.send(&draw.to_raw()).await;
    gap().await;
    world.send(&ping(entity)).await;
    gap().await;
    world.send(&ping(entity)).await;
    let window_close = wire::AuthLogout {
        reason: Some(2),
        unknown_fields: Vec::new(),
    };
    as_conn.send(&window_close.to_raw()).await;
    drop((world, mapdata));
    assert!(as_conn.closed().await.is_empty());
    harness.wait_for_sessions(0).await;

    let mut admin = harness.admin().await;
    let count = |report: &TelemetryReport, class: &str, key: &str| {
        let rows = report.issues.iter();
        let rows = rows.filter(|row| row.class == class && row.key == key);
        rows.map(|row| row.n).sum::<u64>()
    };
    let mut report: TelemetryReport = admin.call_as(&issues()).await.unwrap();
    for _ in 0..100 {
        if count(&report, "disconnect", "as/logged_out_log_off") > 0
            && count(&report, "crash_risk", "stall") > 0
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        report = admin.call_as(&issues()).await.unwrap();
    }
    assert_eq!(
        count(&report, "disconnect", "as/logged_out_log_off"),
        1,
        "{:?}",
        report.issues
    );
    assert_eq!(count(&report, "disconnect", "as/logged_out_menu"), 0);
    assert_eq!(
        count(&report, "crash_risk", "stall"),
        1,
        "{:?}",
        report.issues
    );
    let usage: TelemetryReport = admin.call_as(&usage()).await.unwrap();
    let paused = usage
        .usage
        .iter()
        .filter(|row| row.what == "settings_pause");
    let paused: Vec<_> = paused.map(|row| (row.key.as_str(), row.n)).collect();
    assert_eq!(paused, [("hub", 2)], "{:?}", usage.usage);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn play_shows_in_usage_by_feature_and_world_and_a_session_by_its_length() {
    use libretrv_content::tables::{Prefab, Prefabs};
    // A prefab trvd serves no use of: its begin is cancelled.
    const USED: &str = "zqprobe/use";
    let content = std::sync::Arc::unwrap_or_clone(libretrvd::world::tables::placeholder());
    let prefab = Prefab {
        path: USED.to_owned(),
        ..Prefab::default()
    };
    let content = content.with_prefabs(Prefabs::from_prefabs([prefab]));
    let harness = Harness::start_with(Options {
        world_content: Some(std::sync::Arc::new(content)),
        ..merged_at_once()
    })
    .await;
    let glyph = 900_000_000_000_986;
    harness.allow_and_skip(glyph, "Zqplayer").await;
    let Player {
        mut as_conn,
        mut world,
        mapdata,
        entity,
        ..
    } = enter(&harness, glyph, "zqplayer@example.invalid", 86).await;
    let products = client_event(
        entity,
        "RequestProductList",
        &[Param::text("PLAYERCLASS")],
        Some(83),
    );
    world.send(&products).await;
    until_event(&mut world, "HandleProductBookResponse").await;
    let begin = [
        Param::Int64(0),
        Param::Int64(7),
        Param::text(format!("prefabs/{USED}.binfab")),
    ];
    let begin = client_event(entity, net_event::BEGIN_OR_QUEUE_INTERACTION, &begin, None);
    world.send(&begin).await;
    until_event(&mut world, net_event::CANCEL_INTERACTION_RPC).await;
    let exit = wire::AuthLogout {
        reason: Some(1),
        unknown_fields: Vec::new(),
    };
    as_conn.send(&exit.to_raw()).await;
    drop((world, mapdata));
    assert!(as_conn.closed().await.is_empty());
    harness.wait_for_sessions(0).await;

    let mut admin = harness.admin().await;
    let used = |report: &TelemetryReport, what: &str, key: &str| {
        let rows = report.usage.iter();
        let rows = rows.filter(|row| row.what == what && row.key == key);
        rows.map(|row| row.n).sum::<u64>()
    };
    let version = format!("{VERSION} accepted");
    let mut report: TelemetryReport = admin.call_as(&usage()).await.unwrap();
    for _ in 0..100 {
        let sessions = report.hist.get("session_s").map_or(0, |hist| hist.count);
        if sessions > 0 && used(&report, "act", "login_day") > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        report = admin.call_as(&usage()).await.unwrap();
    }
    assert_eq!(used(&report, "world_entry", "hub"), 1, "{:?}", report.usage);
    assert_eq!(used(&report, "act", "login_day"), 1, "{:?}", report.usage);
    assert_eq!(used(&report, "area", "store"), 1, "{:?}", report.usage);
    assert_eq!(
        used(&report, "client_version", &version),
        1,
        "{:?}",
        report.usage
    );
    assert_eq!(report.hist["session_s"].count, 1, "{:?}", report.hist);
    assert_eq!(used(&report, "session", "ended"), 1, "{:?}", report.usage);
    assert_eq!(report.summary.sessions, 1);
    // The begin counts by its game key, its cancel as a data miss and as the call's outcome.
    assert_eq!(used(&report, "ability", USED), 1, "{:?}", report.usage);
    let issues: TelemetryReport = admin.call_as(&issues()).await.unwrap();
    let cancelled = format!("cancelled:{USED}");
    let miss = issues
        .issues
        .iter()
        .find(|row| row.class == "data_miss" && row.key == cancelled);
    assert_eq!(miss.map(|row| row.n), Some(1), "{:?}", issues.issues);
    let unanswered = Request::TelemetryReport(TelemetryReportParams {
        section: TelemetrySection::Calls,
        window: TelemetryWindow::Hour,
        unanswered: true,
        ..TelemetryReportParams::default()
    });
    let calls: TelemetryReport = admin.call_as(&unanswered).await.unwrap();
    let begun = world_event(&calls, net_event::BEGIN_OR_QUEUE_INTERACTION).expect("unanswered");
    assert_eq!(
        (begun.n, begun.out.get("cancelled")),
        (1, Some(&1)),
        "{begun:?}"
    );
    let text = serde_json::to_string(&(&report, &issues, &calls)).unwrap();
    for secret in ["Zqplayer", "zqplayer@", &glyph.to_string(), "127.0.0.1"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}
