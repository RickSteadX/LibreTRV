//! What trvd logs of the game actions, at trace level: an event it does not handle is logged
//! once per name with its parameter kinds, and no parameter value of any event (here an item path,
//! a seed-like integer and a string of an unknown event, each a marker) reaches a log line
//! (docs/research/s7-net-events.md section 15: "log the parameter kinds of unknown events").
//!
//! This test installs the process-wide tracing subscriber, so it lives in its own test binary.

mod support;

use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Blob, Message, RawMessage};
use libretrvd::world::net_event::{self, Param};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use support::*;

const PATH_MARKER: &str = "collections/mount/PATHMARKERk4v8";
const TEXT_MARKER: &str = "TEXTMARKERj2x7";
const NUMBER_MARKER: u64 = 7_340_591_226_313;

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_events_are_logged_by_their_kinds_and_no_value_is_logged() {
    let captured = Captured::default();
    let sink = captured.clone();
    tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new("trace"))
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(move || sink.clone()),
        )
        .init();

    let harness = Harness::start_with(Options {
        world_content: Some(conveyance(PATH_MARKER)),
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_351;
    harness.allow_and_skip(glyph, "Logger").await;
    let mut player = enter(&harness, glyph, "logger@example.invalid", 51).await;
    let entity = player.entity;
    let marker = || Param::Text(TEXT_MARKER.as_bytes().to_vec().into());
    let path = Param::Text(PATH_MARKER.as_bytes().to_vec().into());
    let unknown = client_event(
        entity,
        "SetAimDirection",
        &[
            Param::Uint(NUMBER_MARKER),
            Param::List(vec![marker(), Param::Int(3)]),
        ],
        Some(84),
    );
    for message in [
        unknown.clone(),
        unknown,
        client_event(
            entity,
            net_event::BEGIN_OR_QUEUE_INTERACTION,
            &[Param::Int64(1), Param::Int64(1), path.clone()],
            None,
        ),
        client_event(
            entity,
            net_event::END_OR_QUEUE_INTERACTION,
            &[Param::Int64(NUMBER_MARKER as i64), path],
            None,
        ),
        // A known action in another layout carries a value too.
        client_event(entity, net_event::PING, &[marker()], Some(84)),
    ] {
        player.world.send(&message).await;
    }
    // The cooldown of the mount use comes 0.6 s later; after it, everything above was handled.
    let cooldown = player.world.expect(wire::WorldNetEvent::TYPE_ID).await;
    assert_eq!(server_event(&cooldown).1, "CooldownComplete");
    player.world.stays_open(Duration::from_millis(100)).await;

    let log = captured.text();
    let unknown_lines: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("SetAimDirection"))
        .collect();
    assert_eq!(unknown_lines.len(), 2, "{unknown_lines:#?}");
    assert!(
        unknown_lines[0].contains("kinds=uint, list[string, int]")
            && unknown_lines[0].contains("INFO"),
        "{}",
        unknown_lines[0]
    );
    assert!(
        unknown_lines[1].contains("DEBUG") && !unknown_lines[1].contains("kinds"),
        "{}",
        unknown_lines[1]
    );
    assert!(
        log.lines()
            .any(|line| line.contains("event=Ping") && line.contains("another layout")),
        "the Ping in another layout"
    );
    for value in [
        PATH_MARKER,
        "PATHMARKER",
        TEXT_MARKER,
        &NUMBER_MARKER.to_string(),
    ] {
        assert!(!log.contains(value), "{value} reached the log");
    }
}
