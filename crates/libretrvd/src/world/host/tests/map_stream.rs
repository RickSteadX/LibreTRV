//! Map data streaming: the hub columns, their batches and the map outbox.

use super::*;

#[test]
fn map_frames_use_map_connection() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join_seat(2, bob, 42, Seat::Puppet { visible: true });
    drain(&mut to_alice);
    drain(&mut to_bob);
    let change = protocol::block_change([16, 80, 112], &[]);
    f.host
        .send_map(SessionId(1), vec![change.clone()], Delivery::Reliable);
    let mut map = f.maps.remove(&1).unwrap();
    assert_eq!(drain_frames(&mut map), vec![vec![change.clone()]]);
    assert!(
        drain(&mut to_alice).is_empty(),
        "not on the world connection"
    );
    // A puppet has no map-data connection: nothing goes anywhere.
    f.host
        .send_map(SessionId(2), vec![change], Delivery::Reliable);
    assert!(drain(&mut to_bob).is_empty());
    // A client that stops reading: what does not fit waits; once what waits passes the byte
    // limit, the lossy frames are dropped, and then the map-data connection closes.
    let big = protocol::map_column(0, 0, bytes::Bytes::from(vec![0; 64 * 1024]), None, false);
    let fits = MAP_OUTBOX_BYTES / big.encoded_len();
    for delivery in [Delivery::Lossy, Delivery::Reliable] {
        for _ in 0..fits {
            f.host.send_map(SessionId(1), vec![big.clone()], delivery);
        }
    }
    assert!(
        !map.fell_behind().is_cancelled(),
        "lossy frames are dropped"
    );
    f.host.send_map(SessionId(1), vec![big], Delivery::Reliable);
    assert!(map.fell_behind().is_cancelled());
    assert!(map.queued_bytes() <= MAP_OUTBOX_BYTES);
}

#[test]
fn hub_widens_to_columns() {
    let mut f = Fixture::streaming(MapStreamSettings::default());
    let instance = f.host.registry().instance(f.hub).unwrap();
    let (min, max) = columns::HUB_STREAM_BOUNDS;
    assert_eq!(instance.config().bounds, Aabb::from_corners(min, max));
    // The entry's ground and the flat ground beyond it.
    assert!(!instance.block_at(BlockPos::new(60, 40, 60)).is_air());
    assert!(instance.block_at(BlockPos::new(60, 41, 60)).is_air());
    assert!(!instance.block_at(BlockPos::new(3000, 40, -3000)).is_air());
    assert!(instance.block_at(BlockPos::new(3000, 41, -3000)).is_air());
    // A player walks far out; a puppet gets no columns.
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join_seat(2, bob, 42, Seat::Puppet { visible: true });
    f.moved(1, [3000.5, 41.0, 64.5]);
    let at = f
        .host
        .registry()
        .instance(f.hub)
        .unwrap()
        .player(SessionId(1));
    assert_eq!(at.unwrap().position.x, 3000.5);
    f.moved(2, [100.0, 41.0, 64.5]);
}

#[test]
fn streaming_batches_after_join() {
    // The official pace, shortened: nothing for the hold after the join, then at most a batch a
    // period, whatever the movement ticks between.
    let mut f = Fixture::streaming(MapStreamSettings::default());
    let pacing = StreamPacing {
        hold: Duration::from_millis(400),
        period: Duration::from_millis(250),
        batch: 3,
    };
    f.host.set_stream_pacing(pacing);
    let alice = f.account("Alice");
    let (_to_alice, _) = f.join(1, alice, 41);
    let mut map = f.maps.remove(&1).unwrap();
    for _ in 0..5 {
        f.step(1, [0.0, 0.0, 0.0]);
    }
    assert!(
        streamed(drain_frames(&mut map)).is_empty(),
        "held after the join"
    );
    std::thread::sleep(pacing.hold);
    f.step(1, [0.0, 0.0, 0.0]);
    let first = streamed(drain_frames(&mut map));
    assert_eq!(first.len(), pacing.batch);
    f.step(1, [0.0, 0.0, 0.0]);
    f.step(1, [0.0, 0.0, 0.0]);
    assert!(
        streamed(drain_frames(&mut map)).is_empty(),
        "one batch a period"
    );
    std::thread::sleep(pacing.period);
    f.step(1, [0.0, 0.0, 0.0]);
    let second = streamed(drain_frames(&mut map));
    assert_eq!(second.len(), pacing.batch);
    assert!(second.iter().all(|column| !first.contains(column)));
    // What players get: half the official hold, then the official server's larger frames.
    assert_eq!(
        StreamPacing::SERVED,
        StreamPacing {
            hold: Duration::from_secs(3),
            period: Duration::from_millis(530),
            batch: 33,
        }
    );
}

#[test]
fn full_draw_distance_streams_faster() {
    let mut f = Fixture::streaming(MapStreamSettings::default());
    let pacing = StreamPacing {
        hold: Duration::ZERO,
        period: Duration::from_millis(1_500),
        batch: 3,
    };
    f.host.set_stream_pacing(pacing);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    let mut full = f.maps.remove(&1).unwrap();
    let mut default = f.maps.remove(&2).unwrap();
    let hub = f.hub;
    f.host
        .draw_distance(hub, EntityId(41), columns::FULL_DRAW_DISTANCE);
    f.host.draw_distance(hub, EntityId(42), 192);
    assert_eq!(streamed(drain_frames(&mut full)).len(), pacing.batch);
    assert_eq!(streamed(drain_frames(&mut default)).len(), pacing.batch);
    std::thread::sleep(pacing.period / columns::FULL_DRAW_SPEED);
    f.step(1, [0.0, 0.0, 0.0]);
    f.step(2, [0.0, 0.0, 0.0]);
    assert_eq!(streamed(drain_frames(&mut full)).len(), pacing.batch);
    assert!(streamed(drain_frames(&mut default)).is_empty());
}

#[test]
fn full_outbox_holds_streaming() {
    let mut f = Fixture::streaming(MapStreamSettings::default());
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let mut map = f.maps.remove(&1).unwrap();
    f.step(1, [0.0, 0.0, 0.0]);
    drain_frames(&mut map);
    // Something big waits on the map-data connection: no columns join it.
    let big = protocol::map_column(0, 0, bytes::Bytes::from(vec![0; 600 * 1024]), None, false);
    f.host.send_map(SessionId(1), vec![big], Delivery::Reliable);
    f.step(1, [0.0, 0.0, 0.0]);
    assert_eq!(streamed(drain_frames(&mut map)).len(), 1);
    // Once it went out, streaming goes on.
    f.step(1, [0.0, 0.0, 0.0]);
    assert_eq!(
        streamed(drain_frames(&mut map)).len(),
        columns::COLUMNS_PER_FRAME
    );
    assert!(!map.fell_behind().is_cancelled());
}

#[test]
fn departed_columns_resend() {
    let settings = MapStreamSettings { radius: 32 };
    let mut f = Fixture::streaming(settings);
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let mut map = f.maps.remove(&1).unwrap();
    let mut got = Vec::new();
    for _ in 0..4 {
        f.step(1, [0.0, 0.0, 0.0]);
        got.extend(streamed(drain_frames(&mut map)));
    }
    // The circle of two columns around the spawn's: 13, the entry's 4 among them.
    assert_eq!(got.len(), 13 - ENTRY.len());
    // A walk of 400 east forgets every column so far, without a message, and brings the circle
    // there.
    f.step(1, [400.0, 0.0, 0.0]);
    let far = streamed(drain_frames(&mut map));
    assert_eq!(far.len(), 13);
    let instance = f.host.registry().instance(f.hub).unwrap();
    for origin in got.iter().chain(&ENTRY) {
        let cell = BlockPos::new(origin.0, 41, origin.1);
        assert!(!instance.has_column(SessionId(1), cell), "{origin:?}");
    }
    // Back at the spawn the entry's columns come again, as the model has them, their owner
    // included.
    let mut back = Vec::new();
    for _ in 0..4 {
        f.step(1, [0.0, 0.0, 0.0]);
        for frame in drain_frames(&mut map) {
            let column = wire::WorldMapData::from_raw(&frame[0]).unwrap();
            if ENTRY.contains(&(column.x.unwrap_or(0), column.z.unwrap_or(0))) {
                back.push(frame[0].clone());
            }
            streamed(vec![frame]);
        }
    }
    assert_eq!(back.len(), ENTRY.len());
    let captured: Vec<RawMessage> = columns::tests::sample_entry()
        .iter()
        .map(columns::tests::inflated)
        .collect();
    for message in &back {
        assert!(captured.contains(&columns::tests::inflated(message)));
    }
}
