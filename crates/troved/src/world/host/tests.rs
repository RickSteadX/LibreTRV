use std::time::Duration;

use trove_codec::generated::exe_103_457 as wire;
use trove_codec::typed::Message;
use trove_store::Store;
use trove_world::combat::{
    ABILITY_FACTOR, PLAYER_DAMAGE, REGEN_PERIOD, REMOVE_AFTER_DEATH, RESPAWN_DELAY,
};
use trove_world::mobs::{self, MAX_WORLD_MOBS, MOB_OFFSETS, mob_place};

use trove_content::blueprint::Blueprint;
use trove_content::kiwi::Cell;

use super::admin::PickedUp;
use super::mapdata::column_message;
use super::outbox::{OUTBOX_BYTES, OUTBOX_MESSAGES, frame_len};
use super::*;
use crate::reading;
use crate::world::columns::MapStreamSettings;
use crate::world::content::{BaseStats, HUB_TAG, MOB_HEALTH, MobRefusal, OWN_COMPONENTS};
use crate::world::net_event::{self, Param};
use crate::world::stamp::QuarterTurn;
use crate::world::tables;

/// Where the fixture's entity ids start, in trove-world's id space ([`Registry::new`]): above
/// the ids the tests give players, so that the items a new player holds ([`Fixture::starters`]),
/// then a mob, a placed object or a class switch's new entities get 100, 101 and so on.
const FIRST_ID: u64 = 100;

struct Fixture {
    store: Store,
    host: WorldHost,
    hub: WorldId,
    spawn: [f32; 3],
    /// The map-data outboxes of the clients joined, by session.
    maps: HashMap<u64, OutboxReader>,
}

impl Fixture {
    fn new() -> Self {
        Self::start(None)
    }

    /// A host streaming the hub's columns: the synthetic 2 x 2 entry of
    /// [`columns::tests::sample_entry`] around the spawn, ground at 40.
    fn streaming(settings: MapStreamSettings) -> Self {
        Self::with_entry(&columns::tests::sample_entry(), Some(settings))
    }

    /// A host whose hub has the entry columns `entry`, streamed past them with `settings`.
    fn with_entry(entry: &[RawMessage], settings: Option<MapStreamSettings>) -> Self {
        let blocks = tables::placeholder();
        let model = columns::HubModel::from_entry(entry).unwrap();
        let block_entities = model.block_entities();
        let terrain = model.terrain(&blocks.blocks).unwrap();
        Self::start(Some(MapStream {
            terrain,
            block_entities,
            settings,
        }))
    }

    /// A host whose hub keeps the plaza of the entry columns `entry` and generates the ground
    /// behind it (`world.map_beyond: generated`, seed 0), streamed past them with `settings`.
    fn generated(entry: &[RawMessage], settings: Option<MapStreamSettings>) -> Self {
        let blocks = tables::placeholder();
        let model =
            columns::HubModel::with_plaza(entry, &[], None, trove_world::GenSettings::default())
                .unwrap();
        let block_entities = model.block_entities();
        let terrain = model.terrain(&blocks.blocks).unwrap();
        Self::start(Some(MapStream {
            terrain,
            block_entities,
            settings,
        }))
    }

    fn start(map: Option<MapStream>) -> Self {
        Self::start_with(map, synthetic(), None, FIRST_ID)
    }

    /// How many ids a new account's first join draws from the counter for its starter items
    /// ([`HubEntry::starter_items`]).
    fn starters(&self) -> u64 {
        self.host.entry.starter_items().len() as u64
    }

    /// A host whose players see each other as the hub entry `entry` builds them; with
    /// `starter` (a wire number) classes are owned, as troved starts the host for an entry
    /// with a starter class. Its entity ids start at `first`.
    fn with_hub_entry(entry: Arc<HubEntry>, starter: Option<i64>, first: u64) -> Self {
        Self::start_with(None, entry, starter, first)
    }

    fn start_with(
        map: Option<MapStream>,
        entry: Arc<HubEntry>,
        starter: Option<i64>,
        first: u64,
    ) -> Self {
        let mut store = Store::open_in_memory().unwrap();
        let world_content = tables::placeholder();
        let classes = ClassNumbering::observed(&world_content.classes);
        let radius = Some(trove_world::provisional::DEFAULT_INTEREST_RADIUS);
        let starter = starter.map(|wire| classes.class(wire).unwrap());
        let (mut host, worlds) = WorldHost::start(
            &mut store,
            world_content,
            entry,
            classes,
            radius,
            map,
            AdventureGrounds::blank(),
            starter,
            EntityIds::new(first),
        )
        .unwrap();
        // The mobs' births as the synthetic catalog builds them, without an install.
        host.set_mobs(Arc::new(MobCatalog::synthetic()));
        // A transform with every tick, so that each step shows where the player stands
        // (the cadence of TRANSFORM_PERIOD has its own test).
        host.set_transform_period(Duration::ZERO);
        // Columns with every tick, at once (the official pace has its own test).
        host.set_stream_pacing(StreamPacing::IMMEDIATE);
        assert_eq!(worlds.len(), 1);
        let hub = worlds[0].world.id;
        let spawn = host.registry().instance(hub).unwrap().spawn();
        Self {
            store,
            host,
            hub,
            spawn: [spawn.x, spawn.y, spawn.z],
            maps: HashMap::new(),
        }
    }

    fn account(&mut self, name: &str) -> AccountId {
        let admin = Actor::Admin { uid: 1, pid: 1 };
        let glyph = format!("test-glyph-{name}");
        self.store
            .accounts()
            .allow(admin, &glyph, Some(name))
            .unwrap()
            .id
    }

    fn join(
        &mut self,
        session: u64,
        account: AccountId,
        entity: u64,
    ) -> (OutboxReader, Vec<RawMessage>) {
        self.join_seat(session, account, entity, Seat::Client)
    }

    fn join_seat(
        &mut self,
        session: u64,
        account: AccountId,
        entity: u64,
        seat: Seat,
    ) -> (OutboxReader, Vec<RawMessage>) {
        let (outbox, reader) = outbox();
        // A client's map-data connection; its reader is kept for the test to look at.
        let map = (seat == Seat::Client).then(|| {
            let (map, map_reader) = map_outbox();
            self.maps.insert(session, map_reader);
            map
        });
        let direct = self
            .host
            .join(
                &mut self.store,
                Join {
                    world: self.hub,
                    session: SessionId(session),
                    account,
                    entity: EntityId(entity),
                    outbox,
                    map,
                    seat,
                    // One id per role of what its own entity embeds, as troved's counter would
                    // give them, after the entity's.
                    embedded: (1..=self.host.entry.embedded_entities() as u64)
                        .map(|n| entity * 1000 + n)
                        .collect(),
                    shown_name: None,
                    clock: None,
                },
            )
            .unwrap();
        (reader, direct)
    }

    /// A `MovementUpdate` of `session`'s player to `at`, relative to the spawn.
    fn step(&mut self, session: u64, at: [f32; 3]) {
        let position = [
            self.spawn[0] + at[0],
            self.spawn[1] + at[1],
            self.spawn[2] + at[2],
        ];
        self.moved(session, position);
    }

    fn moved(&mut self, session: u64, position: [f32; 3]) {
        self.moved_at(session, position, update(position).velocity);
    }

    fn moved_at(&mut self, session: u64, position: [f32; 3], velocity: [f32; 3]) {
        let gate = TickGate::default();
        let update = MovementUpdate {
            velocity,
            ..update(position)
        };
        let tick = gate.tick(SessionId(session), &update).unwrap();
        self.host.tick(tick);
    }
}

/// The hub entry of most tests, as troved's integration tests serve it: players built from the
/// synthetic builder, every class available.
fn synthetic() -> Arc<HubEntry> {
    Arc::new(HubEntry::synthetic(None).unwrap())
}

fn update(position: [f32; 3]) -> MovementUpdate {
    MovementUpdate {
        position,
        velocity: [1.0, 0.0, -1.0],
        time: 100.0,
        interval: 0.2,
    }
}

/// The entity and velocity of a `SetVelocity`; `None` for any other message.
fn set_velocity_of(message: &RawMessage) -> Option<(u64, [f32; 3])> {
    let event = wire::WorldNetEvent::from_raw(message).ok()?;
    if event.event_name != net_event::SET_VELOCITY {
        return None;
    }
    match net_event::parse_params(&event.params.bytes)
        .ok()?
        .as_slice()
    {
        [Param::Vec3f(velocity)] => Some((event.entity_id, *velocity)),
        _ => None,
    }
}

/// The messages of `messages` that are no `SetVelocity`.
fn without_velocity(messages: Vec<RawMessage>) -> Vec<RawMessage> {
    messages
        .into_iter()
        .filter(|message| set_velocity_of(message).is_none())
        .collect()
}

fn drain(reader: &mut OutboxReader) -> Vec<RawMessage> {
    drain_frames(reader).into_iter().flatten().collect()
}

fn drain_frames(reader: &mut OutboxReader) -> Vec<Vec<RawMessage>> {
    let mut out = Vec::new();
    while let Ok(frame) = reader.rx.try_recv() {
        reader
            .queued_bytes
            .fetch_sub(frame_len(&frame), Ordering::AcqRel);
        out.push(frame);
    }
    out
}

#[test]
fn players_arrive_move_within_the_interest_radius_and_leave() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, direct) = f.join(1, alice, 41);
    assert!(direct.is_empty(), "alone in the hub");
    let (mut to_bob, direct) = f.join(2, bob, 42);
    // Bob is shown Alice on the hub's spawn, as WORLD_PLAYER_FULL_DATA with her class: a fresh
    // account's, the adventurer, 9 on the wire.
    assert_eq!(direct.len(), 1);
    assert_eq!(
        reading::parse_player_full_data(&direct[0]),
        Some(reading::ShownPlayer {
            entity: 41,
            position: Some(f.spawn),
            yaw: Some(0.0),
            class: Some(9),
        })
    );
    // Alice is told about Bob through her outbox.
    let told = drain(&mut to_alice);
    assert_eq!(told.len(), 1);
    assert_eq!(
        reading::parse_player_full_data(&told[0]).unwrap().entity,
        42
    );

    // Bob moves within the radius: Alice gets his velocity, then his transform with it.
    f.step(2, [3.0, 0.0, -1.0]);
    let moved = drain(&mut to_alice);
    assert_eq!(moved.len(), 2);
    assert_eq!(set_velocity_of(&moved[0]), Some((42, [1.0, 0.0, -1.0])));
    assert_eq!(moved[1].type_id, wire::WorldEntityUpdate::TYPE_ID);
    let (entity, at, velocity) = reading::parse_transform_update(&moved[1]).unwrap();
    assert_eq!((entity, velocity), (42, Some([1.0, 0.0, -1.0])));
    assert_eq!(at, [f.spawn[0] + 3.0, f.spawn[1], f.spawn[2] - 1.0]);
    assert!(drain(&mut to_bob).is_empty(), "nothing back to the mover");

    // Bob walks far away: Alice gets the last update (his velocity and transform), then nothing.
    f.step(2, [190.0, 0.0, 0.0]);
    assert_eq!(drain(&mut to_alice).len(), 2);
    f.step(2, [191.0, 0.0, 0.0]);
    assert!(drain(&mut to_alice).is_empty(), "out of range");
    // Alice moves meanwhile; Bob, out of range, hears nothing.
    f.step(1, [1.0, 0.0, 1.0]);
    assert!(drain(&mut to_bob).is_empty());
    // Bob comes back: Alice sees him, and Bob catches up on where Alice stands.
    f.step(2, [2.0, 0.0, 2.0]);
    assert_eq!(
        reading::parse_transform_update(&without_velocity(drain(&mut to_alice))[0])
            .unwrap()
            .0,
        42
    );
    let caught_up = drain(&mut to_bob);
    assert_eq!(
        reading::parse_transform_update(&caught_up[0]),
        Some((41, [f.spawn[0] + 1.0, f.spawn[1], f.spawn[2] + 1.0], None))
    );

    // A position outside the world is refused and reaches no one.
    f.moved(1, [f32::NAN, 0.0, 0.0]);
    f.moved(1, [1e9, 0.0, 0.0]);
    assert!(drain(&mut to_bob).is_empty());

    // Bob leaves: Alice is told with WORLD_PLAYER_REMOVED.
    f.host.leave(&mut f.store, SessionId(2));
    let left = drain(&mut to_alice);
    assert_eq!(left.len(), 1);
    assert_eq!(reading::parse_player_removed(&left[0]), Some(42));
}

#[test]
fn map_frames_reach_only_the_players_map_data_connection() {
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
        .send_map(SessionId(2), vec![change.clone()], Delivery::Reliable);
    assert!(drain(&mut to_bob).is_empty());
    // A frame that must not be missed and does not fit closes the map-data connection; a
    // lossy one is dropped.
    let big = protocol::map_column(0, 0, bytes::Bytes::from(vec![0; 64 * 1024]), None, false);
    let fits = MAP_OUTBOX_BYTES / big.encoded_len();
    for _ in 0..fits {
        f.host
            .send_map(SessionId(1), vec![big.clone()], Delivery::Lossy);
    }
    assert!(!map.fell_behind().is_cancelled());
    // What is left is less than one more such frame.
    f.host
        .send_map(SessionId(1), vec![big.clone()], Delivery::Lossy);
    assert!(
        !map.fell_behind().is_cancelled(),
        "lossy frames are dropped"
    );
    f.host.send_map(SessionId(1), vec![big], Delivery::Reliable);
    assert!(map.fell_behind().is_cancelled());
    assert!(map.queued_bytes() <= MAP_OUTBOX_BYTES);
}

/// The columns of the `WORLD_MAP_DATA` frames in `frames`, in order, each frame holding one
/// message. Streaming sends nothing else, a column notice least of all.
fn streamed(frames: Vec<Vec<RawMessage>>) -> Vec<(i32, i32)> {
    let mut columns = Vec::new();
    for frame in frames {
        assert_eq!(frame.len(), 1, "one message per frame");
        let message = &frame[0];
        let column = wire::WorldMapData::from_raw(message).unwrap();
        let origin = (column.x.unwrap_or(0), column.z.unwrap_or(0));
        assert!(
            column.entry_column.is_none() || ENTRY.contains(&origin),
            "only the entry's columns carry an owner"
        );
        columns.push(origin);
    }
    columns
}

const ENTRY: [(i32, i32); 4] = [(48, 48), (64, 48), (48, 64), (64, 64)];

#[test]
fn columns_stream_nearest_first_within_the_budget_and_the_radius() {
    let settings = MapStreamSettings { radius: 64 };
    let mut f = Fixture::streaming(settings);
    // The hub's spawn is on the entry's ground, in the column (48, 64).
    assert_eq!(f.spawn, [63.5, 41.0, 64.5]);
    let alice = f.account("Alice");
    let (_to_alice, _) = f.join(1, alice, 41);
    let mut map = f.maps.remove(&1).unwrap();
    // Nothing at the join: the entry's map data is on its way.
    assert!(drain_frames(&mut map).is_empty());
    // The first movement tick sends the first batch: the nearest columns the entry did not
    // send.
    f.step(1, [0.0, 0.0, 0.0]);
    let first = streamed(drain_frames(&mut map));
    assert_eq!(first.len(), columns::COLUMNS_PER_FRAME);
    let here = (48, 64);
    let distance = |c: &(i32, i32)| columns::column_distance(*c, here);
    assert!(first.windows(2).all(|w| distance(&w[0]) <= distance(&w[1])));
    assert_eq!(distance(&first[0]), 16);
    // Ring 1 holds 8 columns, 3 of them the entry's.
    assert_eq!(first.iter().filter(|c| distance(c) == 16).count(), 5);
    assert!(first.iter().all(|c| !ENTRY.contains(c)));

    // Standing still, each movement tick sends the next batch until the circle is covered: the
    // 49 columns within four of the spawn's.
    let mut all = first;
    for _ in 0..10 {
        f.step(1, [0.0, 0.0, 0.0]);
        all.extend(streamed(drain_frames(&mut map)));
    }
    let wanted = 49 - ENTRY.len();
    assert_eq!(all.len(), wanted);
    let distinct: HashSet<(i32, i32)> = all.iter().copied().collect();
    assert_eq!(distinct.len(), wanted, "no column twice");
    let within = |c: &(i32, i32), from: (i32, i32)| {
        trove_world::stream::within_reach([from.0, from.1], [c.0, c.1], 64)
    };
    assert!(all.iter().all(|c| within(c, here)));
    assert!(all.iter().all(|c| c.0 % 16 == 0 && c.1 % 16 == 0));
    f.step(1, [-0.5, 0.0, 0.5]);
    assert!(drain_frames(&mut map).is_empty(), "settled");

    // A step into the next column east brings the circle's new edge: one column a row, 9 rows.
    f.step(1, [16.0, 0.0, 0.0]);
    let east = streamed(drain_frames(&mut map));
    assert_eq!(east.len(), 9);
    assert!(
        east.iter()
            .all(|c| within(c, (64, 64)) && !within(c, here) && !distinct.contains(c))
    );
}

#[test]
fn the_hub_widens_and_its_terrain_is_the_columns() {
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
fn streaming_waits_after_the_join_then_sends_a_batch_a_period() {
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
    // The official pace: six seconds, about half a second, 25 columns (the capture of 2026-10-26).
    assert_eq!(
        StreamPacing::OFFICIAL,
        StreamPacing {
            hold: Duration::from_secs(6),
            period: Duration::from_millis(530),
            batch: 25,
        }
    );
}

#[test]
fn a_full_map_outbox_holds_streaming_back() {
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
fn columns_that_leave_the_circle_go_again_as_the_model_has_them() {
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
    let captured = columns::tests::sample_entry();
    for message in &back {
        assert!(captured.contains(message));
    }
}

#[test]
fn a_kept_facing_rides_once_in_the_next_movement_update() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    let yaw_of = |message: &RawMessage| {
        reading::parse_transform_yaw(message.field(1).unwrap().value.as_bytes().unwrap())
    };
    // The first update tells the facing troved holds, the default until a SetInput.
    f.step(1, [1.0, 0.0, 1.0]);
    assert_eq!(yaw_of(&without_velocity(drain(&mut to_bob))[0]), Some(0.0));
    // Alice turns: the next update carries the new facing, the one after it none.
    f.host.face(SessionId(1), 1.25);
    f.step(1, [2.0, 0.0, 2.0]);
    let turned = yaw_of(&without_velocity(drain(&mut to_bob))[0]).unwrap();
    assert!((turned - 1.25).abs() < 1e-5, "{turned}");
    f.step(1, [3.0, 0.0, 3.0]);
    assert_eq!(yaw_of(&without_velocity(drain(&mut to_bob))[0]), None);
    assert_eq!(
        f.host.current_rotation(SessionId(1)).map(|r| r.yaw),
        Some(1.25)
    );
    // Not a number, or a player not in a world: nothing kept, nothing sent.
    f.host.face(SessionId(1), f32::NAN);
    f.host.face(SessionId(9), 2.0);
    assert_eq!(
        f.host.current_rotation(SessionId(1)).map(|r| r.yaw),
        Some(1.25)
    );
    assert!(drain(&mut to_bob).is_empty());
}

#[test]
fn a_velocity_that_is_not_plausible_is_not_passed_on() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    // A valid position with a velocity that is not finite or too fast: Alice gets the
    // position alone.
    let spawn = f.spawn;
    let at = |step: f32| [spawn[0] + step, spawn[1], spawn[2]];
    let bad = [
        [f32::NAN, 0.0, 0.0],
        [0.0, f32::INFINITY, 0.0],
        [-1e38, 0.0, 0.0],
        [MAX_SPEED, 1.0, 0.0],
    ];
    for (step, velocity) in bad.into_iter().enumerate() {
        f.moved_at(2, at(step as f32 + 1.0), velocity);
        // No SetVelocity either.
        let moved = drain(&mut to_alice);
        assert_eq!(moved.len(), 1, "{velocity:?}");
        let (entity, _, sent) = reading::parse_transform_update(&moved[0]).unwrap();
        assert_eq!((entity, sent), (42, None), "{velocity:?}");
    }
    // A fall as fast as S1's goes along.
    f.moved_at(2, at(9.0), [0.0, -24.5, 0.0]);
    let moved = drain(&mut to_alice);
    assert_eq!(set_velocity_of(&moved[0]), Some((42, [0.0, -24.5, 0.0])));
    assert_eq!(
        reading::parse_transform_update(&moved[1]).unwrap().2,
        Some([0.0, -24.5, 0.0])
    );
}

#[test]
fn a_new_velocity_goes_to_the_others_as_set_velocity_and_a_stop_reliably() {
    let mut f = Fixture::new();
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    let spawn = f.spawn;
    let at = |x: f32| [spawn[0] + x, spawn[1], spawn[2]];
    // Bob walks: SetVelocity before the transform, in one frame, and only when it changes (the
    // official relay, s7-net-events section 3.5).
    f.moved_at(2, at(1.0), [4.0, 0.0, 0.0]);
    let frames = drain_frames(&mut to_alice);
    assert_eq!(frames.len(), 1);
    assert_eq!(set_velocity_of(&frames[0][0]), Some((42, [4.0, 0.0, 0.0])));
    assert_eq!(frames[0].len(), 2);
    f.moved_at(2, at(2.0), [4.0, 0.0, 0.0]);
    let again = drain(&mut to_alice);
    assert_eq!(
        set_velocity_of(&again[0]),
        Some((42, [4.0, 0.0, 0.0])),
        "a moving player's velocity is refreshed"
    );
    // Carol comes: after the players present, the velocity Bob walks at; Alice stands.
    let (mut to_carol, direct) = f.join(3, carol, 43);
    let velocities: Vec<_> = direct.iter().filter_map(set_velocity_of).collect();
    assert_eq!(velocities, [(42, [4.0, 0.0, 0.0])]);
    assert_eq!(
        set_velocity_of(direct.last().unwrap()),
        velocities.first().copied()
    );
    // She walks out of range and back: the catch-up of Bob carries it too.
    f.moved_at(3, at(190.0), [0.0; 3]);
    drain(&mut to_carol);
    f.moved_at(3, at(-1.0), [0.0; 3]);
    let caught_up = drain(&mut to_carol);
    assert!(
        caught_up
            .iter()
            .any(|message| set_velocity_of(message) == Some((42, [4.0, 0.0, 0.0]))),
        "{} messages",
        caught_up.len()
    );
    // Bob stops: SetVelocity 0, reliably, so that no one sees him run on the spot.
    drain(&mut to_alice);
    f.moved_at(2, at(3.0), [0.0; 3]);
    let stopped = drain(&mut to_alice);
    assert_eq!(set_velocity_of(&stopped[0]), Some((42, [0.0; 3])));
}

#[test]
fn a_moving_players_transform_goes_about_once_a_second_and_at_its_stop() {
    let mut f = Fixture::new();
    f.host.set_transform_period(TRANSFORM_PERIOD);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    let spawn = f.spawn;
    let at = |x: f32| [spawn[0] + x, spawn[1], spawn[2]];
    let transforms = |messages: &[RawMessage]| {
        messages
            .iter()
            .filter(|message| reading::parse_transform_update(message).is_some())
            .count()
    };
    // The first update: its velocity and its transform.
    f.moved_at(2, at(1.0), [4.0, 0.0, 0.0]);
    let first = drain(&mut to_alice);
    assert_eq!((first.len(), transforms(&first)), (2, 1));
    // Walking on at the same velocity, within the period and within MAX_DRIFT of where Alice's
    // client carries Bob (the test's ticks take no time): his velocity alone, refreshed with
    // each update, and no transform; the client carries him on.
    for step in 1..5 {
        f.moved_at(2, at(1.0 + step as f32 * 0.2), [4.0, 0.0, 0.0]);
    }
    let walked = drain(&mut to_alice);
    assert_eq!((walked.len(), transforms(&walked)), (4, 0));
    // A new velocity alone: SetVelocity without a transform.
    f.moved_at(2, at(1.9), [0.0, 0.0, 4.0]);
    let turned = drain(&mut to_alice);
    assert_eq!((turned.len(), transforms(&turned)), (1, 0));
    assert_eq!(set_velocity_of(&turned[0]), Some((42, [0.0, 0.0, 4.0])));
    // Far from where Alice's client has him (a teleport): the transform at once.
    f.moved_at(2, at(9.0), [0.0, 0.0, 4.0]);
    let jumped = drain(&mut to_alice);
    assert_eq!(
        (jumped.len(), transforms(&jumped)),
        (2, 1),
        "its velocity and transform"
    );
    // The stop: its SetVelocity 0 and the transform of where Bob stands, reliably.
    f.moved_at(2, at(9.2), [0.0; 3]);
    let stop = drain_frames(&mut to_alice);
    assert_eq!(stop.len(), 1);
    assert_eq!(set_velocity_of(&stop[0][0]), Some((42, [0.0; 3])));
    let (_, where_, _) = reading::parse_transform_update(&stop[0][1]).unwrap();
    assert_eq!(where_, at(9.2));
}

#[test]
fn class_switches_are_stored_and_told_as_entity_updates() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (_to_alice, _) = f.join(1, alice, 7);
    let (mut to_bob, _) = f.join(2, bob, 8);
    // Wire number 6 is the icemage (class enum). Bob learns of it through an update of Alice's
    // entity, never a SetClass.
    let switch = f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    assert_eq!((switch.wire, switch.key.as_str()), (6, "icemage"));
    assert!(switch.changed);
    // The new class's abilities are new entities, fresh ids in the roles of the class's
    // abilities; every other item (the generic abilities, the collectables) keeps the id it got
    // at the join, as on the official switch.
    assert_eq!(switch.ids.entity, 7);
    let embedded = f.host.entry.embedded_entities();
    assert_eq!(switch.ids.embedded.len(), embedded);
    let joined: Vec<u64> = (1..=embedded as u64).map(|n| 7_000 + n).collect();
    let roles = f.host.entry.renewed_roles(
        &PlayerProfile::new("", 0, [0.0; 3]),
        &PlayerProfile::new("", 6, [0.0; 3]),
    );
    assert_eq!(roles, [0, 1]);
    for (role, id) in switch.ids.embedded.iter().enumerate() {
        assert_eq!(roles.contains(&role), !joined.contains(id), "role {role}");
    }
    assert_eq!(switch.ids.embedded[2..], joined[2..]);
    let told = drain(&mut to_bob);
    assert_eq!(told.len(), 1);
    assert_eq!(reading::parse_class_update(&told[0]), Some((7, 6)));
    let stored = f.store.profile().load(alice).unwrap().meta.unwrap().value;
    assert_eq!(stored.active_class_id, Some(switch.class.0));
    let again = f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    assert!(!again.changed);
    assert!(
        drain(&mut to_bob).is_empty(),
        "nothing changed, nothing told"
    );
    // Numbers outside the class enum are refused.
    for number in [-1, 18, 20, i64::MAX] {
        assert!(matches!(
            f.host.switch_class(&mut f.store, SessionId(1), number),
            Err(ClassRefusal::UnknownNumber(n)) if n == number
        ));
    }
    assert!(matches!(
        f.host.switch_class(&mut f.store, SessionId(9), 0),
        Err(ClassRefusal::NotInWorld)
    ));
    assert!(drain(&mut to_bob).is_empty());
    // Alone, a switch tells nobody and is still a change.
    f.host.leave(&mut f.store, SessionId(2));
    let alone = f.host.switch_class(&mut f.store, SessionId(1), 0).unwrap();
    assert!(alone.changed);
}

/// An arrival's entity, inflated.
fn shown_blob(message: &RawMessage) -> Vec<u8> {
    let stream = message.field(1).unwrap().value.as_bytes().unwrap();
    reading::read_zlib_unfinished(stream).unwrap()
}

/// The components of an entity update, in order.
fn update_components(message: &RawMessage) -> Vec<(u64, Vec<u8>)> {
    let run = message.field(1).unwrap().value.as_bytes().unwrap();
    // Framed as an entity, the run parses as one.
    let mut blob = vec![0x00, 0x00];
    trove_content::varint::write_uleb(run.len() as u64, &mut blob);
    blob.extend_from_slice(run);
    let entity = trove_content::binfab::parse_entity(&blob).unwrap();
    entity
        .components
        .iter()
        .map(|(kind, body)| (*kind, body.to_vec()))
        .collect()
}

#[test]
fn players_see_each_others_built_entity() {
    use crate::world::content::testing::{built, entry};
    use trove_entity::{Change, ComponentView, EntityView, Val};

    // Players troved builds, knights or ice mages of the fixture's body; new ones start as
    // knights and own that class alone, as troved starts the host for the binary's entry.
    let content = Arc::new(entry::hub(built::builder_of(&[0, 6])));
    // The counter of entity ids from 900,000 on: nothing but Alice's and Bob's starter items
    // draws from it before the purchase.
    let mut f = Fixture::with_hub_entry(Arc::clone(&content), Some(0), 900_000);
    f.host.set_player_health(1000.0);
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (_to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, direct) = f.join(2, bob, 42);

    // Bob is shown Alice as her own entity without what only she gets: the 130 components in
    // the official order, read whole.
    assert_eq!(direct.len(), 1);
    let blob = shown_blob(&direct[0]);
    let shown = EntityView::parse(&blob).unwrap();
    assert_eq!((shown.kind(), shown.id()), (0, 41));
    let wires: Vec<u64> = OWN_COMPONENTS.iter().map(|(wire, _)| *wire).collect();
    assert_eq!(shown.wires().collect::<Vec<_>>(), wires);
    // 0x14 holds the active class alone: strangers get f2 and f6 of it, and the builder sets
    // no f6 in the own entity either.
    let class = shown.component(0x14).unwrap();
    assert_eq!(
        (class.fields(0), class.field(2)),
        (vec![2], Some(Val::Int(0)))
    );
    // 0x02 holds the current health, not the energy (f5, the owner's alone).
    let health = shown.component(0x02).unwrap();
    assert_eq!(
        (health.fields(0), health.field(22)),
        (vec![22], Some(Val::F64(1000.0)))
    );
    // The name and the social id, the local account id her own entity carries.
    let own = shown.component(0x00).unwrap();
    assert_eq!(own.get(1, 2), Some(Val::Str("Alice".into())));
    assert_eq!(own.get(1, 3), Some(Val::I64(alice.0)));
    // All of it is what the hub entry builds of Alice as the host sees her, with the ids her
    // own entity got and the items she holds.
    let held = f.host.registry().inventory(SessionId(1)).unwrap().clone();
    let profile = PlayerProfile::new("Alice", 0, f.spawn)
        .with_health(Some(1000.0))
        .with_inventory(held);
    let ids = OwnIds {
        entity: 41,
        embedded: (1..=content.embedded_entities() as u64)
            .map(|n| 41_000 + n)
            .collect(),
    };
    assert_eq!(content.others_entity(&profile, &ids, alice.0), Some(blob));

    // The elements of a delta of the bar, by slot, and the ids of the entities they build from
    // prefabs.
    let patched = |body: &[u8]| -> Vec<(u64, Val)> {
        ComponentView::parse_delta(0x194, body)
            .unwrap()
            .patch(0, 0)
            .unwrap()
            .entries
            .into_iter()
            .map(|(slot, change)| match change {
                Change::Replace(value) | Change::Update(value) => (slot, value),
            })
            .collect()
    };
    let prefab_ids = |body: &[u8]| -> Vec<u64> {
        patched(body)
            .iter()
            .filter_map(|(_, slot)| match slot {
                Val::Obj(obj) => match obj.get(0, 0) {
                    Some(Val::Prefab { id, .. }) => u64::try_from(*id).ok(),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    };

    // Alice buys the ice mage. Its two abilities replace the knight's, new entities with fresh
    // ids from the counter in their roles; every other item keeps its slot and id.
    let bought = f
        .host
        .purchase_class(&mut f.store, SessionId(1), "icemage")
        .unwrap()
        .expect("granted: she owned the knight alone");
    let embedded = content.embedded_entities() as u64;
    let first = 900_000 + 2 * f.starters();
    let joined: Vec<u64> = (1..=embedded).map(|n| 41_000 + n).collect();
    let mut fresh = joined.clone();
    fresh[..2].copy_from_slice(&[first, first + 1]);
    assert_eq!(
        (bought.wire, bought.key.as_str(), bought.changed),
        (6, "icemage", true)
    );
    assert_eq!(
        bought.ids,
        OwnIds {
            entity: 41,
            embedded: fresh.clone()
        }
    );
    // Bob gets the class switch's changes, the ability bar first and the class progression
    // after the animation, the rig and the bindings, as the official update has them; the
    // head's scale last. The bar's delta holds the two new abilities alone; the class inventory
    // stays as it is, every class's gear held at once.
    let told = drain(&mut to_bob);
    assert_eq!(told.len(), 1);
    assert_eq!(reading::parse_class_update(&told[0]), Some((41, 6)));
    let components = update_components(&told[0]);
    let kinds: Vec<u64> = components.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(kinds, [0x194, 0x52, 0x50, 0x84, 0x14, 0x178]);
    assert_eq!(prefab_ids(&components[0].1), fresh[..2]);
    let class = ComponentView::parse(0x14, &components[4].1).unwrap();
    assert_eq!(
        (class.fields(0), class.field(2)),
        (vec![2], Some(Val::Int(6)))
    );
    // Bought again: owned, nothing changes and nobody is told.
    assert_eq!(
        f.host
            .purchase_class(&mut f.store, SessionId(1), "icemage")
            .unwrap(),
        None
    );
    assert!(drain(&mut to_bob).is_empty());
    // A switch back to the knight goes the same way, with fresh ids for its abilities again.
    let switch = f.host.switch_class(&mut f.store, SessionId(1), 0).unwrap();
    let mut again = joined.clone();
    again[..2].copy_from_slice(&[first + 2, first + 3]);
    assert_eq!(switch.ids.embedded, again);
    let told = drain(&mut to_bob);
    assert_eq!(told.len(), 1);
    assert_eq!(reading::parse_class_update(&told[0]), Some((41, 0)));
    let components = update_components(&told[0]);
    let switched: Vec<u64> = components.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(switched, kinds);
    assert_eq!(prefab_ids(&components[0].1), again[..2]);
    // A switch to the class she has changes nothing: her ids stay, nobody is told.
    let same = f.host.switch_class(&mut f.store, SessionId(1), 0).unwrap();
    assert!(!same.changed);
    assert_eq!(same.ids, switch.ids);
    assert!(drain(&mut to_bob).is_empty());

    // Alice is hurt (Bob's ability in a PvP world) and turns; a newcomer sees her current
    // health and facing, and the bodies the switch told Bob.
    f.host.face(SessionId(1), 1.25);
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, Actor::server(), hub, true, None)
        .unwrap();
    assert_eq!(
        f.host
            .strike(&mut f.store, SessionId(2), Strike::Ability, Instant::now()),
        1
    );
    let hurt = f.host.registry().player_health(SessionId(1)).unwrap().now;
    assert!(hurt < 1000.0, "{hurt}");
    let (_to_carol, direct) = f.join(3, carol, 43);
    let alice_shown = direct
        .iter()
        .find(|m| reading::parse_player_full_data(m).unwrap().entity == 41)
        .unwrap();
    let shown = reading::parse_player_full_data(alice_shown).unwrap();
    assert!((shown.yaw.unwrap() - 1.25).abs() < 1e-5, "{shown:?}");
    assert_eq!(shown.class, Some(0));
    let blob = shown_blob(alice_shown);
    let entity = EntityView::parse(&blob).unwrap();
    assert_eq!(
        entity.component(0x02).unwrap().field(22),
        Some(Val::F64(hurt))
    );
    for (kind, body) in &components {
        let held = entity.component(*kind).unwrap();
        match *kind {
            // Deltas: the newcomer's whole bar and bindings hold what they set.
            0x194 => {
                let Some(Val::List(slots)) = held.field(0) else {
                    panic!("the bar");
                };
                for (slot, value) in patched(body) {
                    assert_eq!(slots[slot as usize], value, "slot {slot}");
                }
            }
            0x84 => {
                let Some(Val::List(bindings)) = held.field(0) else {
                    panic!("the bindings");
                };
                let delta = ComponentView::parse_delta(0x84, body).unwrap();
                for (t, change) in delta.patch(0, 0).unwrap().entries {
                    let (Change::Replace(value) | Change::Update(value)) = change;
                    assert_eq!(bindings[t as usize], value, "slot type {t}");
                }
            }
            _ => assert_eq!(held.body(), body.as_slice(), "{kind:#x}"),
        }
    }
}

#[test]
fn loot_cubes_show_fly_go_and_are_noticed_as_the_official_ones() {
    use trove_world::LootCube;

    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    // Made-up values: a cube of two of an ore at a block's centre, for Alice's entity 41.
    let cube = LootCube {
        cube: EntityId(70_000),
        item: EntityId(70_001),
        owner: EntityId(41),
        prefab: "item/crafting/ore_zq".into(),
        count: 2,
        at: Position::new(20.5, 33.5, -4.5),
        toss: [7.0, 7.0, 0.0],
        flight: 0.25,
    };
    // One frame: the spawn, the toss and the collection.
    let frames = f.host.encode(
        &WorldEvent::LootCollected(cube.clone()),
        SessionId(1),
        &Default::default(),
    );
    assert_eq!(frames.len(), 1);
    let (messages, via) = &frames[0];
    assert_eq!(*via, Via::World(Delivery::Reliable));
    let at = [20.5, 33.5, -4.5];
    assert_eq!(
        messages,
        &[
            protocol::loot_cube_spawn(70_000, 70_001, 41, "item/crafting/ore_zq", 2, at, cube.toss),
            protocol::set_velocity(70_000, cube.toss),
            protocol::loot_cube_collected(70_000, 41, 0.25),
        ]
    );
    // The cube goes from its cell; the notice goes to the player's own entity.
    let gone = f.host.encode(
        &WorldEvent::LootGone {
            cube: EntityId(70_000),
            at: cube.at,
        },
        SessionId(1),
        &Default::default(),
    );
    assert_eq!(gone[0].0, [protocol::object_despawn(70_000, at)]);
    let items = vec![("$prefabs_item_crafting_ore_zq_item_name".to_owned(), 2)];
    let noticed = f.host.encode(
        &WorldEvent::LootNoticed {
            items: items.clone(),
        },
        SessionId(1),
        &Default::default(),
    );
    assert_eq!(noticed[0].0, [protocol::queued_text(41, &items)]);
}

#[test]
fn a_held_block_is_chosen_and_the_class_gear_bound() {
    use trove_entity::{ComponentView, Val};

    // The fixture's players hold what a new player holds: every class's starter weapon at its
    // class's weapon slot and the generic blocks in the build bag.
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let session = SessionId(1);
    let class = f
        .host
        .player_profile(&mut f.store, session)
        .unwrap()
        .active_class;
    let blocks = f
        .host
        .entry
        .starter_items()
        .iter()
        .filter(|(kind, _, _)| *kind == ContainerKind::Build)
        .count() as i64;
    assert!(blocks > 0);
    assert!(f.host.holds_block(session, 200));
    assert!(f.host.holds_block(session, 200 + blocks - 1));
    // Past the build bag's blocks, a class slot holding a weapon, an empty bag slot, no slot.
    for slot in [200 + blocks, 700 + class * 6 + 3, 0, -1] {
        assert!(!f.host.holds_block(session, slot), "{slot}");
    }
    assert!(!f.host.holds_block(SessionId(9), 200));
    // The equipment binds the chosen block and the active class's weapon.
    let body = f.host.equipment(&mut f.store, session, Some(201)).unwrap();
    let equipment = ComponentView::parse(0x84, &body).unwrap();
    let Some(Val::List(bound)) = equipment.get(0, 0) else {
        panic!("the bindings");
    };
    assert_eq!(bound[9], Val::Int(201));
    assert_eq!(bound[0], Val::Int(700 + class * 6 + 3));
    assert_eq!(f.host.equipment(&mut f.store, SessionId(9), None), None);
}

#[test]
fn an_inventory_change_reaches_its_owner_and_the_others_shown_it() {
    use trove_entity::ComponentView;
    use trove_world::ItemStack;
    use trove_world::inventory::Inventory;

    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // A stack into Alice's bag and one into her build bag, as trove-world tells of them: Alice
    // every slot, Bob the bag's alone (`InventoryUpdate::for_others`).
    let ids = EntityIds::new(7_000);
    let mut held = Inventory::new();
    let mut update = held
        .put_new(
            ContainerKind::Adventure,
            4,
            &ItemStack::new("item/zq_potion", 3),
            &ids,
        )
        .unwrap();
    update.merge(
        held.put_new(
            ContainerKind::Build,
            9,
            &ItemStack::new("placeable/zq_block", 5),
            &ids,
        )
        .unwrap(),
    );
    let changed = |update| WorldEvent::InventoryChanged {
        player: EntityId(41),
        update,
    };
    let shown = update.for_others();
    f.host.route(
        vec![
            Outgoing::new(SessionId(1), changed(update)),
            Outgoing::new(SessionId(2), changed(shown)),
        ],
        None,
    );
    let wires = |message: &RawMessage| -> Vec<u64> {
        update_components(message)
            .iter()
            .map(|(wire, _)| *wire)
            .collect()
    };
    let mine = drain(&mut to_alice);
    assert_eq!(mine.len(), 1);
    assert_eq!(wires(&mine[0]), [0x196, 0x192]);
    let components = update_components(&mine[0]);
    let bag = ComponentView::parse_delta(0x196, &components[0].1).unwrap();
    let patch = bag.patch(0, 0).unwrap();
    assert_eq!(patch.count, 150);
    assert_eq!(
        patch.entries.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
        [4]
    );
    let seen = drain(&mut to_bob);
    assert_eq!(seen.len(), 1);
    assert_eq!(wires(&seen[0]), [0x196]);
    // The power rank goes to nobody: the client computes it from the stats.
    f.host.route(
        vec![Outgoing::new(
            SessionId(1),
            WorldEvent::PowerRankChanged {
                player: EntityId(41),
                power_rank: 120,
            },
        )],
        None,
    );
    assert!(drain(&mut to_alice).is_empty());
}

#[test]
fn an_inventory_request_answers_its_player_and_shows_the_others_their_part() {
    use trove_entity::ComponentView;
    use trove_world::InventoryRefusal;

    // The fixture's players hold the starter weapons and the build bag's blocks.
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let wires = |message: &RawMessage| -> Vec<u64> {
        update_components(message)
            .iter()
            .map(|(wire, _)| *wire)
            .collect()
    };
    // Two block stacks swap: Alice gets both slots of her build bag, Bob nothing, the build bag
    // being hers alone.
    f.host
        .inventory_request(
            SessionId(1),
            InventoryRequest::Swap {
                container: ContainerKind::Build,
                from: 0,
                to: 1,
                count: 9_999,
            },
            Instant::now(),
        )
        .unwrap();
    let mine = drain(&mut to_alice);
    assert_eq!(mine.len(), 1);
    assert_eq!(wires(&mine[0]), [0x192]);
    let components = update_components(&mine[0]);
    let delta = ComponentView::parse_delta(0x192, &components[0].1).unwrap();
    let patch = delta.patch(0, 0).unwrap();
    assert_eq!(
        patch.entries.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
        [0, 1]
    );
    assert!(drain(&mut to_bob).is_empty());
    // A change of the active class's slots, which the others are shown: both get it, with the
    // bindings of the two slot types it touched.
    let class = f
        .host
        .player_profile(&mut f.store, SessionId(1))
        .unwrap()
        .active_class;
    let weapon = usize::try_from(class * 6 + 3).unwrap();
    f.host
        .inventory_request(
            SessionId(1),
            InventoryRequest::Swap {
                container: ContainerKind::Class,
                from: weapon,
                to: weapon + 1,
                count: 1,
            },
            Instant::now(),
        )
        .unwrap();
    // The weapon left its slot: its part leaves the rig.
    assert_eq!(wires(&drain(&mut to_alice)[0]), [0x1c0, 0x50, 0x84]);
    assert_eq!(wires(&drain(&mut to_bob)[0]), [0x1c0, 0x50, 0x84]);
    // A refused request changes nothing and tells nobody.
    assert_eq!(
        f.host.inventory_request(
            SessionId(1),
            InventoryRequest::Swap {
                container: ContainerKind::Build,
                from: 0,
                to: 1,
                count: 0,
            },
            Instant::now(),
        ),
        Err(InventoryError::Refused(InventoryRefusal::BadCount))
    );
    assert!(drain(&mut to_alice).is_empty() && drain(&mut to_bob).is_empty());
}

#[test]
fn a_built_player_alone_gets_fresh_ids_for_its_new_class() {
    use crate::world::content::testing::{built, entry};

    // Nobody is told of the switch, and the switcher's own update still needs new entities.
    let content = Arc::new(entry::hub(built::builder_of(&[0, 6])));
    let embedded = content.embedded_entities() as u64;
    let mut f = Fixture::with_hub_entry(content, None, 500);
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let switch = f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    assert!(switch.changed);
    // Fresh ids for the two class abilities from the counter, the others as the join gave them.
    let first = 500 + f.starters();
    let mut ids: Vec<u64> = (1..=embedded).map(|n| 41_000 + n).collect();
    ids[..2].copy_from_slice(&[first, first + 1]);
    assert_eq!(
        switch.ids,
        OwnIds {
            entity: 41,
            embedded: ids
        }
    );
    assert!(!switch.own.is_empty(), "its own update");
}

#[test]
fn a_full_outbox_drops_movement_and_closes_on_what_must_not_be_missed() {
    let (outbox, mut reader) = outbox();
    let tick = protocol::transform_update(1, [0.0; 3], Some([0.0; 3]), None);
    let mut queued = 0;
    while outbox.push(tick.clone(), Delivery::Lossy) == Pushed::Queued {
        queued += 1;
        assert!(queued <= OUTBOX_MESSAGES, "bounded in messages");
    }
    assert!(reader.queued_bytes() <= OUTBOX_BYTES, "bounded in bytes");
    assert!(!reader.fell_behind().is_cancelled(), "movement is lossy");
    assert_eq!(
        outbox.push(protocol::player_removed(2), Delivery::Reliable),
        Pushed::FellBehind
    );
    assert!(reader.fell_behind().is_cancelled());
    // Taking messages out frees their bytes.
    let before = reader.queued_bytes();
    let taken = reader.rx.try_recv().unwrap();
    reader
        .queued_bytes
        .fetch_sub(frame_len(&taken), Ordering::AcqRel);
    assert_eq!(reader.queued_bytes(), before - frame_len(&taken));
    drop(reader);
    assert_eq!(outbox.push(tick, Delivery::Lossy), Pushed::Gone);
}

#[test]
fn the_outbox_is_bounded_in_bytes_as_well() {
    // Movement is small enough for the message bound to come first; large arrivals and class
    // changes (16 KiB here) meet the byte bound after a few dozen.
    let (outbox, reader) = outbox();
    let large = RawMessage {
        type_id: wire::WorldEntityUpdate::TYPE_ID,
        fields: vec![trove_codec::RawField::bytes(1, vec![0; 16 * 1024])],
    };
    let mut queued = 0;
    while outbox.push(large.clone(), Delivery::Lossy) == Pushed::Queued {
        queued += 1;
        assert!(queued <= OUTBOX_MESSAGES, "bounded in messages only");
    }
    assert_eq!(queued, OUTBOX_BYTES / large.encoded_len());
    assert!(reader.queued_bytes() <= OUTBOX_BYTES);
    assert_eq!(outbox.push(large, Delivery::Reliable), Pushed::FellBehind);
    assert!(reader.fell_behind().is_cancelled());
}

#[test]
fn an_arrival_a_departure_or_a_class_change_that_does_not_fit_makes_the_player_fall_behind() {
    // Alice reads nothing; Bob's movement fills her outbox. Dropped movement alone does not
    // close her connection.
    let fill = |f: &mut Fixture, mover: u64| {
        for step in 0..OUTBOX_MESSAGES + 8 {
            let x = (step % 32) as f32;
            f.step(mover, [x, 0.0, 0.5]);
        }
    };

    // A newcomer's arrival that does not fit: Alice must not miss it.
    let mut f = Fixture::new();
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    fill(&mut f, 2);
    assert!(!to_alice.fell_behind().is_cancelled(), "movement is lossy");
    let (_to_carol, _) = f.join(3, carol, 43);
    assert!(to_alice.fell_behind().is_cancelled(), "an arrival");

    // A departure that does not fit: the same.
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    fill(&mut f, 2);
    assert!(!to_alice.fell_behind().is_cancelled(), "movement is lossy");
    f.host.leave(&mut f.store, SessionId(2));
    assert!(to_alice.fell_behind().is_cancelled(), "a departure");

    // A class change that does not fit: the same.
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    fill(&mut f, 2);
    f.host.switch_class(&mut f.store, SessionId(2), 7).unwrap();
    assert!(to_alice.fell_behind().is_cancelled(), "a class change");
}

#[test]
fn ticks_in_flight_are_bounded_per_session() {
    let gate = TickGate::default();
    let still = update([0.0; 3]);
    let held: Vec<Tick> = (0..TICKS_IN_FLIGHT)
        .map(|_| gate.tick(SessionId(1), &still).unwrap())
        .collect();
    assert!(gate.tick(SessionId(1), &still).is_none());
    drop(held);
    assert!(gate.tick(SessionId(1), &still).is_some());
}

#[test]
fn spawned_mobs_reach_the_world_and_later_arrivals_until_despawned() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (carol, dave) = (f.account("Carol"), f.account("Dave"));
    let mobs = MobCatalog::synthetic();
    let tortoise = protocol::mob("tortoise").unwrap();
    // Nobody is in a world yet.
    assert_eq!(f.host.whereabouts(alice), None);
    assert_eq!(
        f.host.spawn_objects(alice, tortoise, 1),
        Err(ObjectRefusal::NotInWorld)
    );
    assert_eq!(
        f.host.despawn_objects(alice),
        Err(ObjectRefusal::NotInWorld)
    );

    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [1.0, 0.0, -1.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let at = [f.spawn[0] + 1.0, f.spawn[1], f.spawn[2] - 1.0];
    assert_eq!(
        f.host.whereabouts(alice),
        Some(Whereabouts {
            world: f.hub,
            name: "hub".to_owned(),
            position: Position::new(at[0], at[1], at[2]),
            players: 2,
            objects: 0,
        })
    );

    // A mob whose prefab the install lacks is refused, and nobody is told.
    let empty = tempfile::tempdir().unwrap();
    let install = trove_content::Install::open(empty.path()).unwrap();
    let without = MobCatalog::load(&install, protocol::mobs());
    assert!(matches!(
        without.prefab(tortoise),
        Err(MobRefusal::Missing { .. })
    ));
    f.host.set_mobs(Arc::new(without));
    assert_eq!(
        f.host.spawn_objects(alice, tortoise, 1),
        Err(ObjectRefusal::Unspawnable { mob: "tortoise" })
    );
    f.host.set_mobs(Arc::new(MobCatalog::synthetic()));
    assert!(drain(&mut to_alice).is_empty() && drain(&mut to_bob).is_empty());
    assert_eq!(f.host.whereabouts(alice).unwrap().objects, 0);

    // Two tortoises beside Alice, born from their prefab, sent to both players as messages
    // they must not miss; the activations come only when asked for. Their ids are the
    // counter's first after the two players' starter items (the refusals drew none), each
    // ability's after its mob's.
    let first = FIRST_ID + 2 * f.starters();
    let spawned = f.host.spawn_objects(alice, tortoise, 2).unwrap();
    assert_eq!(spawned.told, [SessionId(1), SessionId(2)]);
    let at = Position::new(at[0], at[1], at[2]);
    let expected: Vec<(u64, [f32; 3])> = [(first, MOB_OFFSETS[0]), (first + 2, MOB_OFFSETS[1])]
        .into_iter()
        .map(|(entity, offset)| (entity, mob_place(at, offset).0))
        .collect();
    assert_eq!(spawned.entities, expected);
    let mut births = Vec::new();
    for reader in [&mut to_alice, &mut to_bob] {
        let messages = drain(reader);
        let shown: Vec<(u64, [f32; 3])> = messages
            .iter()
            .map(|message| {
                let object = reading::parse_object_spawn(message).unwrap();
                assert_eq!(object.asset_path.as_deref(), Some("npc/tortoise_giant"));
                (object.entity, object.position.unwrap())
            })
            .collect();
        assert_eq!(shown, expected);
        births.push(messages);
    }
    // The override list is the catalog's birth with this mob's place and ids and the hub's
    // tag, and the activation the catalog's.
    let (position, home, yaw) = mob_place(at, MOB_OFFSETS[0]);
    let birth = mobs
        .birth(tortoise, first + 1, position, home, yaw, HUB_TAG)
        .unwrap();
    let shown = &births[0][0];
    assert_eq!(shown.field(1).unwrap().value.as_bytes().unwrap(), &birth);
    assert_eq!(births[0], births[1], "the same births to both");
    let born = f
        .host
        .registry()
        .instance(f.hub)
        .unwrap()
        .mob(EntityId(first));
    assert_eq!(born.unwrap().max_health, MOB_HEALTH);
    assert_eq!(f.host.whereabouts(bob).unwrap().objects, 2);

    // The activations go to the players told, Bob gone meanwhile.
    f.host.leave(&mut f.store, SessionId(2));
    assert_eq!(
        f.host
            .activate_objects(f.hub, &[first, first + 2], &spawned.told),
        2
    );
    let activations = drain(&mut to_alice);
    let activated: Vec<u64> = activations
        .iter()
        .filter_map(|message| reading::parse_object_activation(message).map(|(e, _)| e))
        .collect();
    assert_eq!(activated, [first, first + 2]);
    let activation = activations
        .iter()
        .find(|message| reading::parse_object_activation(message).is_some())
        .unwrap();
    assert_eq!(
        activation.field(1).unwrap().value.as_bytes().unwrap(),
        &MobCatalog::activation()
    );
    assert!(drain(&mut to_bob).is_empty());
    let (mut to_bob, _) = f.join(5, bob, 45);
    drain(&mut to_alice);

    // Carol enters later: the players present and the velocity Alice last walked at, then each
    // mob's birth and activation.
    let (_to_carol, direct) = f.join(3, carol, 43);
    let kinds: Vec<u32> = direct.iter().map(|message| message.type_id).collect();
    let (full, event, spawn, update) = (
        wire::WorldPlayerFullData::TYPE_ID,
        wire::WorldNetEvent::TYPE_ID,
        wire::WorldSpawnEntity::TYPE_ID,
        wire::WorldEntityUpdate::TYPE_ID,
    );
    assert_eq!(kinds, [full, full, event, spawn, update, spawn, update]);
    assert_eq!(set_velocity_of(&direct[2]), Some((41, [1.0, 0.0, -1.0])));
    assert_eq!(
        reading::parse_object_activation(&direct[6]).unwrap().0,
        first + 2
    );
    drain(&mut to_alice);
    drain(&mut to_bob);

    // Mobs outlive the admin's stay; despawning tells everyone, and the next arrival gets
    // none. A late activation of a despawned mob sends nothing.
    f.host.leave(&mut f.store, SessionId(1));
    drain(&mut to_bob);
    assert_eq!(f.host.despawn_objects(bob), Ok(2));
    let gone: Vec<u64> = drain(&mut to_bob)
        .iter()
        .map(|message| reading::parse_object_despawn(message).unwrap())
        .collect();
    assert_eq!(gone, [first, first + 2]);
    assert_eq!(f.host.activate_objects(f.hub, &[first], &[SessionId(5)]), 0);
    assert_eq!(f.host.despawn_objects(bob), Ok(0));
    let (_to_dave, direct) = f.join(4, dave, 44);
    assert!(
        direct
            .iter()
            .all(|message| message.type_id == wire::WorldPlayerFullData::TYPE_ID)
    );
}

#[test]
fn a_world_keeps_a_bounded_number_of_mobs() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let spider = protocol::mob("spider").unwrap();
    // One spawn places at most one mob per offset.
    let spawned = f.host.spawn_objects(alice, spider, 10).unwrap();
    assert_eq!(spawned.entities.len(), MOB_OFFSETS.len());
    while f.host.whereabouts(alice).unwrap().objects + MOB_OFFSETS.len() <= MAX_WORLD_MOBS {
        f.host.spawn_objects(alice, spider, 5).unwrap();
        drain(&mut to_alice);
    }
    let held = f.host.whereabouts(alice).unwrap().objects;
    assert!(held <= MAX_WORLD_MOBS);
    assert_eq!(
        f.host.spawn_objects(alice, spider, 5),
        Err(ObjectRefusal::Full { held })
    );
    assert_eq!(f.host.whereabouts(alice).unwrap().objects, held);
}

/// A frame's messages by name: net events by their event name, the others by type id.
fn names(frame: &[RawMessage]) -> Vec<String> {
    frame
        .iter()
        .map(|message| match wire::WorldNetEvent::from_raw(message) {
            Ok(event) => event.event_name,
            Err(_) => format!("0x{:08X}", message.type_id),
        })
        .collect()
}

/// The `(actor, i64)` of a `SetHealthLocal`.
fn set_health(message: &RawMessage) -> Option<(u64, i64)> {
    let event = wire::WorldNetEvent::from_raw(message).ok()?;
    (event.event_name == "SetHealthLocal").then_some(())?;
    let params = crate::world::net_event::parse_params(&event.params.bytes).ok()?;
    let [crate::world::net_event::Param::Int64(health)] = params[..] else {
        return None;
    };
    Some((event.entity_id, health))
}

/// A fae spawned beside Alice (session 1, entity 41) and where it stands: the world's first
/// entity of its own, so its id is [`FIRST_ID`].
fn fae_beside(f: &mut Fixture, alice: AccountId) -> [f32; 3] {
    let fae = protocol::mob("fae").unwrap();
    f.host.spawn_objects(alice, fae, 1).unwrap().entities[0].1
}

#[test]
fn a_chosen_collectable_takes_its_slot_alone_and_is_stored() {
    use crate::world::content::SYNTHETIC_MARK;
    use trove_entity::{Change, ComponentView, Val};

    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let mount = format!("collections/mount/{SYNTHETIC_MARK}_2");
    // An unknown key, or a key under another kind, is refused and changes nothing.
    assert!(matches!(
        f.host
            .equip(&mut f.store, SessionId(1), 2, "collections/mount/nope"),
        Err(EquipRefusal::Unknown)
    ));
    assert!(matches!(
        f.host.equip(&mut f.store, SessionId(1), 7, &mount),
        Err(EquipRefusal::Unknown)
    ));
    assert!(drain(&mut to_alice).is_empty());
    let before = f.host.own_ids(EntityId(41)).embedded;
    f.host.equip(&mut f.store, SessionId(1), 2, &mount).unwrap();
    // The mount takes a fresh id; every other item keeps its own.
    let after = f.host.own_ids(EntityId(41)).embedded;
    let role = f.host.entry.collectable_role(2).unwrap();
    let renewed: Vec<usize> = (0..before.len())
        .filter(|i| before[*i] != after[*i])
        .collect();
    assert_eq!(renewed, [role]);
    // Alice gets one update: the mount's bar slot, its binding and her collections.
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    let own = drain_frames(&mut to_alice);
    assert_eq!(own.len(), 1);
    assert_eq!(names(&own[0]), [update.as_str()]);
    let components = update_components(&own[0][0]);
    let wires: Vec<u64> = components.iter().map(|(wire, _)| *wire).collect();
    assert_eq!(wires, [0x194, 0x84, 0x1bc]);
    let bar = ComponentView::parse_delta(0x194, &components[0].1).unwrap();
    let patch = bar.patch(0, 0).unwrap();
    assert_eq!(patch.count, 60);
    let [(slot, Change::Update(Val::Obj(held)))] = &patch.entries[..] else {
        panic!("one slot changes: {:?}", patch.entries);
    };
    let Some(Val::Prefab { path, id, .. }) = held.get(0, 0) else {
        panic!("the slot holds an item: {held:?}");
    };
    assert_eq!(
        (path.as_str(), *id),
        (mount.as_str(), i64::try_from(after[role]).unwrap())
    );
    // The mount's slot type (12) is bound to that slot again.
    let equipment = ComponentView::parse_delta(0x84, &components[1].1).unwrap();
    let global = 400 + i64::try_from(*slot).unwrap();
    assert_eq!(
        equipment.patch(0, 0).unwrap().entries,
        [(12, Change::Update(Val::Int(global)))]
    );
    // Bob gets the slot and the binding, not her collections, which only she gets.
    let seen = drain_frames(&mut to_bob);
    assert_eq!(seen.len(), 1);
    let seen = update_components(&seen[0][0]);
    assert_eq!(seen, components[..2]);
    // The same choice again changes nothing.
    f.host.equip(&mut f.store, SessionId(1), 2, &mount).unwrap();
    assert!(drain(&mut to_alice).is_empty());
    assert!(drain(&mut to_bob).is_empty());
    // The store keeps it, and the profile carries it from then on.
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert_eq!(profile.selected.get(&2), Some(&mount));
}

#[test]
fn a_style_and_a_ride_change_the_rig_in_place_for_everyone() {
    use crate::world::content::SYNTHETIC_MARK;
    use trove_entity::{Change, ComponentView, Val};

    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let wires = |message: &RawMessage| -> Vec<u64> {
        update_components(message)
            .iter()
            .map(|(wire, _)| *wire)
            .collect()
    };
    // A name no pool holds is refused and changes nothing.
    assert!(matches!(
        f.host
            .style(&mut f.store, SessionId(1), "zq_nope.blueprint", true),
        Err(StyleRefusal::Unknown)
    ));
    assert!(drain(&mut to_alice).is_empty());
    // The blade over Alice's starter sword: the sword changed in place (its new look to her, an
    // empty change to Bob), its part replaced at its key, her class's styles; every id kept.
    let blade = format!("{SYNTHETIC_MARK}_blade.blueprint");
    let ids = f.host.own_ids(EntityId(41)).embedded;
    f.host
        .style(&mut f.store, SessionId(1), &blade, true)
        .unwrap();
    assert_eq!(f.host.own_ids(EntityId(41)).embedded, ids);
    let mine = drain(&mut to_alice);
    let seen = drain(&mut to_bob);
    assert_eq!((mine.len(), seen.len()), (1, 1));
    assert_eq!(wires(&mine[0]), [0x1c0, 0x50, 0x1b6]);
    assert_eq!(wires(&seen[0]), [0x1c0, 0x50, 0x1b6]);
    let sword = |message: &RawMessage| {
        let components = update_components(message);
        let delta = ComponentView::parse_delta(0x1c0, &components[0].1).unwrap();
        match &delta.patch(0, 0).unwrap().entries[..] {
            [(_, Change::Update(Val::Obj(slot)))] => slot.get(0, 0).cloned(),
            other => panic!("{other:?}"),
        }
    };
    assert!(matches!(sword(&mine[0]), Some(Val::Patch { changes }) if changes.len() == 2));
    assert_eq!(sword(&seen[0]), Some(Val::Patch { changes: vec![] }));
    let components = update_components(&mine[0]);
    let rig = ComponentView::parse_delta(0x50, &components[1].1).unwrap();
    let parts = rig.patch(0, 1).unwrap();
    assert!(
        matches!(&parts.entries[..], [(0, Change::Replace(Val::Obj(part)))]
        if part.get(0, 0) == Some(&Val::Str(blade.clone())))
    );
    // The store keeps it; the same style again changes nothing.
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert_eq!(
        profile
            .styles
            .get(&profile.active_class)
            .and_then(|styles| styles.get(&trove_content::tables::item_type::WEAPON_MELEE)),
        Some(&blade)
    );
    f.host
        .style(&mut f.store, SessionId(1), &blade, true)
        .unwrap();
    assert!(drain(&mut to_alice).is_empty());
    // A ride takes the sword off Alice's rig for both, the dismount puts it back at its key.
    f.host.hide_weapon(SessionId(1), 1);
    let mine = drain(&mut to_alice);
    assert_eq!(wires(&mine[0]), [0x50]);
    assert_eq!(drain(&mut to_bob).len(), 1);
    let components = update_components(&mine[0]);
    let rig = ComponentView::parse_delta(0x50, &components[0].1).unwrap();
    assert_eq!(rig.patch(0, 1).unwrap().removed, [0]);
    f.host.hide_weapon(SessionId(1), 0);
    let mine = drain(&mut to_alice);
    let components = update_components(&mine[0]);
    let rig = ComponentView::parse_delta(0x50, &components[0].1).unwrap();
    assert_eq!(rig.patch(0, 1).unwrap().entries[0].0, 0);
    // Taken off: the sword's own look back, in place.
    f.host
        .style(&mut f.store, SessionId(1), &blade, false)
        .unwrap();
    assert_eq!(wires(&drain(&mut to_alice)[0]), [0x1c0, 0x50, 0x1b6]);
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert!(profile.styles.is_empty());
}

#[test]
fn a_kill_that_takes_a_class_up_a_level_is_stored_and_shown() {
    use trove_store::Character;

    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    // Alice's class stands 2 short of level 4 in the store (120 takes level 3 to 4).
    let (_, _) = f.join(1, alice, 41);
    let wire = f
        .host
        .player_profile(&mut f.store, SessionId(1))
        .unwrap()
        .active_class;
    f.host.leave(&mut f.store, SessionId(1));
    let class_id = u32::try_from(wire).unwrap();
    f.store
        .profile()
        .upsert_character_local(
            alice,
            &Character {
                class_id,
                level: 3,
                xp: 118,
                prestige: 0,
                gear: None,
            },
        )
        .unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    // The entry read it.
    assert_eq!(f.host.level(SessionId(1)), 3);
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert_eq!(
        profile.progress_of(wire),
        trove_world::Progress { level: 3, xp: 118 }
    );
    let mob = fae_beside(&mut f, alice);
    f.moved(1, [mob[0] - 1.0, mob[1], mob[2]]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let embedded_before = f.host.own_ids(EntityId(41)).embedded;
    let now = Instant::now();
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    for _ in 0..10 {
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, now);
        let own = drain_frames(&mut to_alice);
        let seen = drain_frames(&mut to_bob);
        if own.len() < 2 {
            continue;
        }
        // The kill, then GrantExperience, the level up and what level 4 changes in place: the
        // fixture's classes unlock nothing past level 1 and wear one skin, so her class
        // progression alone.
        assert_eq!(
            names(&own[1]),
            ["GrantExperience", "ApplyLevelUpEffects", update.as_str()]
        );
        let changed: Vec<u64> = update_components(&own[1][2])
            .iter()
            .map(|(wire, _)| *wire)
            .collect();
        assert_eq!(changed, [0x14]);
        // Bob sees the level up; nothing of his view of her changes.
        assert_eq!(names(&seen[1]), ["ApplyLevelUpEffects"]);
        // Then both get her new stats: the class progression's modifiers of level 4.
        for frames in [&own, &seen] {
            assert_eq!(names(&frames[2]), [update.as_str()]);
            let changed: Vec<u64> = update_components(&frames[2][0])
                .iter()
                .map(|(wire, _)| *wire)
                .collect();
            assert_eq!(changed, [0x0e]);
        }
        assert_eq!(f.host.registry().power_rank(SessionId(1)), Some(60));
        // Every item keeps its id: an ability that runs stays the entity the client holds.
        assert_eq!(f.host.own_ids(EntityId(41)).embedded, embedded_before);
        assert_eq!(f.host.level(SessionId(1)), 4);
        let stored: Vec<Character> = f
            .store
            .profile()
            .load(alice)
            .unwrap()
            .characters
            .into_iter()
            .map(|row| row.value)
            .collect();
        assert_eq!(
            stored,
            [Character {
                class_id,
                level: 4,
                xp: 4,
                prestige: 0,
                gear: None,
            }]
        );
        return;
    }
    panic!("no kill within ten abilities");
}

#[test]
fn a_level_up_unlocks_its_ability_as_a_new_item_and_keeps_every_other_id() {
    use crate::world::classes::CLASS_NUMBERS;
    use crate::world::content::testing::{built, entry};
    use crate::world::content::{BaseStats, PlayerBuilder};
    use trove_entity::{Change, ComponentView, Val};
    use trove_store::Character;

    // Every class the fixture's knight with a fourth ability (slot type 18) from level 4.
    let mut knight = built::knight();
    knight
        .abilities
        .push((4, built::item("abilities/zq/fourth", Some(18))));
    let classes = CLASS_NUMBERS
        .iter()
        .map(|(number, _)| (*number, knight.clone()))
        .collect();
    let players = PlayerBuilder::from_parts(
        classes,
        vec![built::item("ability_dodge", Some(20))],
        Vec::new(),
        BaseStats::troved(),
    );
    let mut f = Fixture::with_hub_entry(Arc::new(entry::hub(players)), None, 500);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    // Alice's class stands 2 short of level 4 in the store.
    f.join(1, alice, 41);
    let wire = f
        .host
        .player_profile(&mut f.store, SessionId(1))
        .unwrap()
        .active_class;
    f.host.leave(&mut f.store, SessionId(1));
    f.store
        .profile()
        .upsert_character_local(
            alice,
            &Character {
                class_id: u32::try_from(wire).unwrap(),
                level: 3,
                xp: 118,
                prestige: 0,
                gear: None,
            },
        )
        .unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let mob = fae_beside(&mut f, alice);
    f.moved(1, [mob[0] - 1.0, mob[1], mob[2]]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let before = f.host.own_ids(EntityId(41)).embedded;
    // The patched slot's item: its path and id.
    let unlocked = |body: &[u8]| -> Vec<(u64, String, i64, bool)> {
        ComponentView::parse_delta(0x194, body)
            .unwrap()
            .patch(0, 0)
            .unwrap()
            .entries
            .into_iter()
            .map(|(slot, change)| match change {
                Change::Update(Val::Obj(held)) => match held.get(0, 0) {
                    Some(Val::Prefab {
                        path,
                        id,
                        overrides,
                    }) => (
                        slot,
                        path.clone(),
                        *id,
                        overrides.iter().any(|(wire, _)| *wire == 0x68),
                    ),
                    other => panic!("slot {slot}: {other:?}"),
                },
                other => panic!("slot {slot}: {other:?}"),
            })
            .collect()
    };
    for _ in 0..10 {
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, Instant::now());
        let own = drain_frames(&mut to_alice);
        let seen = drain_frames(&mut to_bob);
        if own.len() < 2 {
            continue;
        }
        // The fourth ability comes unlocked under a fresh id, its slot type bound to its slot
        // again; Bob's view the same, without the class progression. Every other id stays.
        let after = f.host.own_ids(EntityId(41)).embedded;
        assert_eq!(after.len(), before.len());
        let changed: Vec<usize> = (0..before.len())
            .filter(|&r| before[r] != after[r])
            .collect();
        assert_eq!(changed, [2]);
        let fresh = i64::try_from(after[2]).unwrap();
        let mine = update_components(&own[1][2]);
        let theirs = update_components(&seen[1][1]);
        let wires = |components: &[(u64, Vec<u8>)]| -> Vec<u64> {
            components.iter().map(|(wire, _)| *wire).collect()
        };
        assert_eq!(wires(&mine), [0x194, 0x84, 0x14]);
        assert_eq!(wires(&theirs), [0x194, 0x84]);
        for components in [&mine, &theirs] {
            assert_eq!(
                unlocked(&components[0].1),
                [(2, "abilities/zq/fourth".to_owned(), fresh, false)]
            );
        }
        return;
    }
    panic!("no kill within ten abilities");
}

#[test]
fn swings_wear_a_mob_down_kill_it_and_it_goes_away() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let mob = fae_beside(&mut f, alice);
    // Alice steps west of it, within reach.
    f.moved(1, [mob[0] - 1.5, mob[1], mob[2]]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();
    let (east, west) = (std::f32::consts::FRAC_PI_2, -std::f32::consts::FRAC_PI_2);
    // Facing away it misses; a class ability hits at any angle; a shot along +x hits.
    assert_eq!(
        f.host.strike(
            &mut f.store,
            SessionId(1),
            Strike::Swing { yaw: Some(west) },
            now
        ),
        0
    );
    assert!(drain(&mut to_alice).is_empty());
    let mut hits = 0;
    let mut damage = 0.0;
    loop {
        let strike = match hits {
            0 => Strike::Ability,
            1 => Strike::Shot {
                origin: [mob[0] - 1.5, mob[1] + 1.5, mob[2]],
                direction: [1.0, 0.0, 0.0],
            },
            _ => Strike::Swing { yaw: Some(east) },
        };
        assert_eq!(f.host.strike(&mut f.store, SessionId(1), strike, now), 1);
        hits += 1;
        damage += match strike {
            Strike::Ability => PLAYER_DAMAGE * ABILITY_FACTOR,
            _ => PLAYER_DAMAGE,
        };
        let (own_frames, seen) = (drain_frames(&mut to_alice), drain_frames(&mut to_bob));
        assert_eq!(seen.len(), 1);
        let (own, seen) = (names(&own_frames[0]), names(&seen[0]));
        let died = own.contains(&"PlayDyingEffects".to_owned());
        // A kill's experience follows the kill for the killer alone: GrantExperience (6) and the
        // class progression (trove_world::progress).
        assert_eq!(own_frames.len(), if died { 2 } else { 1 });
        if died {
            let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
            assert_eq!(names(&own_frames[1]), ["GrantExperience", update.as_str()]);
        }
        let shown: &[&str] = if died {
            &["SetHealthLocal", "DamageReceived", "PlayDyingEffects"]
        } else {
            &["SetHealthLocal", "DamageReceived"]
        };
        // The attacker gets the numbers, the others only the mob's events; updates last.
        assert_eq!(&seen[..shown.len()], shown);
        assert_eq!(&own[..shown.len()], shown);
        assert_eq!(
            own[shown.len()..shown.len() + 2],
            ["QueueCombatText", "OnDamageDealt"]
        );
        assert_eq!(own.len(), seen.len() + 2);
        let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
        assert!(seen[shown.len()..].iter().all(|name| *name == update));
        if died {
            break;
        }
        assert!(hits < 10, "{damage} damage and still alive");
    }
    assert!(damage >= MOB_HEALTH - PLAYER_DAMAGE * 1.5, "{damage}");
    // A dead mob takes no more hits and goes away REMOVE_AFTER_DEATH after the blow.
    assert_eq!(
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, now),
        0
    );
    f.host.think(now + REMOVE_AFTER_DEATH / 2);
    assert!(drain(&mut to_alice).is_empty());
    f.host.think(now + REMOVE_AFTER_DEATH);
    for reader in [&mut to_alice, &mut to_bob] {
        let gone: Vec<u64> = drain(reader)
            .iter()
            .filter_map(reading::parse_object_despawn)
            .collect();
        assert_eq!(gone, [FIRST_ID + 2 * f.starters()]);
    }
    assert_eq!(f.host.whereabouts(alice).unwrap().objects, 0);
}

#[test]
fn with_player_death_off_a_hit_to_0_is_a_knockout() {
    let mut f = Fixture::new();
    f.host.set_player_health(1000.0);
    f.host.set_player_death(false);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(2, [2.0, 0.0, 0.0]);
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    for _ in 0..12 {
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, now);
        let frames = drain_frames(&mut to_bob);
        if frames.len() == 2 {
            // Bob's health shows 1, then comes back in full, and he is sent to the spawn.
            assert_eq!(set_health(&frames[0][0]), Some((42, 1)));
            assert_eq!(
                names(&frames[1]),
                [update.as_str(), "SetHealthLocal", "TeleportTo"]
            );
            assert_eq!(set_health(&frames[1][1]), Some((42, 1000)));
            return;
        }
    }
    panic!("no knockout within twelve hits");
}

#[test]
fn in_a_pvp_world_players_hit_each_other_down_to_a_death_and_respawn() {
    let mut f = Fixture::new();
    f.host.set_player_health(1000.0);
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    // A hidden puppet beside Alice too: never a target of a client's attack.
    let (mut to_carol, _) = f.join_seat(3, carol, 43, Seat::Puppet { visible: false });
    f.step(2, [2.0, 0.0, 0.0]);
    f.step(3, [0.0, 0.0, 2.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    drain(&mut to_carol);
    let now = Instant::now();
    // PvE: an ability within reach of Bob does nothing to him.
    assert_eq!(
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, now),
        0
    );
    assert!(drain(&mut to_bob).is_empty());

    // PvP on: the ability costs Bob twice PVP_HIT_SHARE, half again on a critical hit.
    let hub = f.hub;
    assert!(
        f.host
            .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
            .unwrap()
    );
    assert_eq!(
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, now),
        1
    );
    let hit = drain_frames(&mut to_bob).remove(0);
    assert_eq!(
        names(&hit),
        ["SetHealthLocal", "DamageReceived", "CancelFishing"]
    );
    let (entity, health) = set_health(&hit[0]).unwrap();
    assert_eq!(entity, 42);
    assert!(health == 840 || health == 760, "{health}");
    assert_eq!(
        names(&drain_frames(&mut to_alice).remove(0)),
        [
            "SetHealthLocal",
            "DamageReceived",
            "CancelFishing",
            "QueueCombatText",
            "OnDamageDealt"
        ]
    );
    // The hidden puppet sees Bob's hit, as puppets see everyone, but takes none.
    assert!(
        drain(&mut to_carol)
            .iter()
            .all(|message| set_health(message).is_none_or(|(entity, _)| entity != 43)),
        "the hidden puppet was not hit"
    );

    // More hits until a death (docs/research/ps4-stub.md section 4): Bob's own client gets
    // OnDeathSave before the hit, then the dying effects, its death screen, OnPlayerDeath and the
    // death update; Alice the hit with her numbers, then the dying effects, OnPlayerDeath and the
    // shared part of the update.
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    let mut died = false;
    for _ in 0..10 {
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, now);
        let frames = drain_frames(&mut to_bob);
        if frames.len() == 2 {
            assert_eq!(
                names(&frames[0]),
                [
                    "OnDeathSave",
                    "SetHealthLocal",
                    "DamageReceived",
                    "CancelFishing"
                ]
            );
            assert_eq!(set_health(&frames[0][1]), Some((42, 0)));
            assert_eq!(
                names(&frames[1]),
                [
                    "PlayDyingEffects",
                    "ShowDeathUI",
                    "OnPlayerDeath",
                    update.as_str()
                ]
            );
            let seen = drain_frames(&mut to_alice);
            assert_eq!(seen.len(), 2);
            assert_eq!(
                names(&seen[1]),
                ["PlayDyingEffects", "OnPlayerDeath", update.as_str()]
            );
            died = true;
            break;
        }
        drain(&mut to_alice);
    }
    assert!(died, "no death within ten hits");
    // Dead, Bob takes no more hits, and his respawn waits for its gate.
    assert_eq!(
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, now),
        0
    );
    f.host.respawn(SessionId(2));
    assert!(drain(&mut to_bob).is_empty());
    f.host.think(now + RESPAWN_DELAY);
    let opened = drain_frames(&mut to_bob);
    assert_eq!(opened.len(), 1);
    assert_eq!(names(&opened[0]), [update.as_str()]);
    assert!(
        drain(&mut to_alice).iter().all(|message| message.type_id
            != wire::WorldEntityUpdate::TYPE_ID
            || message.field(0).and_then(|f| f.value.as_int()) != Some(42)),
        "only Bob hears of his gate"
    );
    // His respawn: Bob's client goes to the spawn and lives again; Alice sees him live again.
    f.host.respawn(SessionId(2));
    let back = drain_frames(&mut to_bob);
    assert_eq!(back.len(), 1);
    assert_eq!(
        names(&back[0]),
        [
            update.as_str(),
            "TeleportTo",
            update.as_str(),
            "OnPlayerResurrect",
            "SetHealthLocal",
            update.as_str(),
            "ShowDeathUI",
            update.as_str()
        ]
    );
    assert_eq!(set_health(&back[0][4]), Some((42, 1000)));
    assert_eq!(
        names(&drain_frames(&mut to_alice).remove(0)),
        ["OnPlayerResurrect", update.as_str(), update.as_str()]
    );
    // Alive again, he is a target again.
    assert_eq!(
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, now),
        1
    );
    drain(&mut to_alice);
    drain(&mut to_bob);

    // The switch is stored: a restarted host has it; switched off, hits stop.
    let content = tables::placeholder();
    let classes = ClassNumbering::observed(&content.classes);
    let (again, _) = WorldHost::start(
        &mut f.store,
        content,
        synthetic(),
        classes,
        None,
        None,
        AdventureGrounds::blank(),
        None,
        EntityIds::new(FIRST_ID),
    )
    .unwrap();
    assert!(again.pvp(hub));
    assert!(
        f.host
            .set_pvp(&mut f.store, Actor::server(), hub, false, None)
            .unwrap()
    );
    drain(&mut to_bob);
    assert_eq!(
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, now),
        0
    );
    assert!(drain(&mut to_bob).is_empty());
}

#[test]
fn every_player_has_health_from_its_entry_on() {
    // Before the server sets the entry content's maximum: troved's base stats' maximum.
    let mut f = Fixture::new();
    let base = f64::from(BaseStats::troved().max_health());
    assert_eq!(f.host.player_health(), base);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    // Each player's health is trove-world's.
    let full = |f: &Fixture, session: u64| {
        let health = f.host.registry().player_health(SessionId(session)).unwrap();
        (health.now == health.max).then_some(health.max)
    };
    assert_eq!(full(&f, 1), Some(base));
    // A maximum that is not finite and positive changes nothing; another one holds from the
    // next entry on.
    for refused in [f64::NAN, f64::INFINITY, 0.0, -5.0] {
        f.host.set_player_health(refused);
        assert_eq!(f.host.player_health(), base);
    }
    f.host.set_player_health(base / 2.0);
    f.join(2, bob, 42);
    assert_eq!(full(&f, 2), Some(base / 2.0));
    assert_eq!(full(&f, 1), Some(base));
}

#[test]
fn every_player_has_the_power_rank_of_its_class_level() {
    // troved's base power rank is 0, as officially; the class level gives 15 a level, and this
    // content's items and collectables give none (gear step 7).
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    assert_eq!(BaseStats::troved().0[trove_world::stats::POWER_RANK], 0.0);
    assert_eq!(f.host.registry().power_rank(SessionId(1)), Some(15));
}

#[test]
fn a_mobs_hits_cost_a_player_health_that_comes_back() {
    let mut f = Fixture::new();
    f.host.set_player_health(1000.0);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let mob = fae_beside(&mut f, alice);
    f.moved(1, [mob[0] - 1.0, mob[1], mob[2]]);
    drain(&mut to_alice);
    // Three seconds next to it: it swings, and each hit costs 3 % of the maximum.
    let start = Instant::now();
    let mut now = start;
    let mut healths = Vec::new();
    while now < start + Duration::from_secs(3) {
        now += mobs::TICK;
        f.host.think(now);
        for frame in drain_frames(&mut to_alice) {
            let at = names(&frame);
            if let Some((41, health)) = frame.first().and_then(set_health) {
                assert_eq!(
                    at,
                    [
                        "SetHealthLocal",
                        "DamageReceived",
                        "CancelFishing",
                        "OnDamageDealt"
                    ]
                );
                healths.push(health);
            }
        }
    }
    assert!(healths.len() >= 2, "{healths:?}");
    assert_eq!(healths[0], 970);
    assert!(healths.windows(2).all(|pair| pair[1] < pair[0]));
    // Far away, health comes back by 1 % every REGEN_PERIOD up to the maximum, then rests.
    f.moved(1, [mob[0] + 200.0, mob[1], mob[2]]);
    let mut regen = Vec::new();
    let until = now + REGEN_PERIOD * 20;
    while now < until {
        now += mobs::TICK;
        f.host.think(now);
        regen.extend(
            drain(&mut to_alice)
                .iter()
                .filter_map(reading::parse_health_update)
                .filter(|(entity, _)| *entity == 41)
                .map(|(_, health)| health),
        );
    }
    assert!(regen.windows(2).all(|pair| pair[1] > pair[0]), "{regen:?}");
    assert_eq!(regen.last(), Some(&1000.0));
    assert!(regen.len() <= 10);
}

#[test]
fn a_puppet_knows_its_bar_and_who_hears_it() {
    let mut f = Fixture::new();
    let (alice, robot, shown) = (f.account("Alice"), f.account("Robot"), f.account("Shown"));
    let _alice = f.join(1, alice, 41);
    let _robot = f.join_seat(2, robot, 42, Seat::Puppet { visible: false });
    let _shown = f.join_seat(3, shown, 43, Seat::Puppet { visible: true });
    // The bar names the ids its own entity got (the fixture's 43,001 to 43,003), the basic
    // ability first, as the others' entity of it does.
    let bar = f.host.ability_bar(SessionId(3)).unwrap();
    let ids: Vec<u64> = bar.iter().map(|(_, id)| *id).take(3).collect();
    assert_eq!(ids, [43_001, 43_002, 43_003]);
    assert!(bar[0].0.ends_with("/basic"), "{}", bar[0].0);
    assert_eq!(f.host.ability_bar(SessionId(9)), None);
    // The visible puppet is heard by the client alone, under its display name; the hidden one
    // by nobody; Alice, the only client, by no other client.
    assert_eq!(
        f.host.listeners(SessionId(3)),
        Some(Listeners {
            name: "Shown".to_owned(),
            accounts: vec![alice],
        })
    );
    assert_eq!(f.host.listeners(SessionId(2)).unwrap().accounts, []);
    assert_eq!(f.host.listeners(SessionId(1)).unwrap().accounts, []);
    assert_eq!(f.host.listeners(SessionId(9)), None);
    // Players by the name they are shown under, in any case, the asker left out.
    assert_eq!(f.host.player_named(SessionId(3), "alice"), Ok(41));
    assert_eq!(f.host.player_named(SessionId(3), "ROBOT"), Ok(42));
    assert!(
        f.host.player_named(SessionId(3), "Shown").is_err(),
        "itself"
    );
    assert!(f.host.player_named(SessionId(3), "Zq").is_err());
    assert!(f.host.player_named(SessionId(9), "Alice").is_err());
}

#[test]
fn a_hidden_puppet_is_shown_to_puppets_only() {
    let mut f = Fixture::new();
    f.host.set_player_health(1000.0);
    let (alice, robot, shown) = (f.account("Alice"), f.account("Robot"), f.account("Shown"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    // The hidden puppet sees Alice; Alice is told nothing of it, not even its arrival.
    let (mut to_robot, direct) = f.join_seat(2, robot, 42, Seat::Puppet { visible: false });
    let kinds: Vec<u32> = direct.iter().map(|message| message.type_id).collect();
    assert_eq!(kinds, [wire::WorldPlayerFullData::TYPE_ID]);
    assert!(drain(&mut to_alice).is_empty());
    // A visible puppet is shown to both, and is told of the hidden one.
    let (mut to_shown, direct) = f.join_seat(3, shown, 43, Seat::Puppet { visible: true });
    assert_eq!(direct.len(), 2, "Alice and the hidden puppet");
    assert_eq!(drain(&mut to_alice).len(), 1);
    assert_eq!(drain(&mut to_robot).len(), 1);
    // Its moves, relays and the hits it takes stay hidden too.
    f.step(2, [1.0, 0.0, 0.0]);
    f.host.relay(
        SessionId(2),
        vec![(vec![protocol::rotation_local(42, 1.0)], Delivery::Lossy)],
    );
    assert!(drain(&mut to_alice).is_empty());
    assert_eq!(drain(&mut to_shown).len(), 3, "velocity, transform, facing");
    let mob = fae_beside(&mut f, robot);
    drain(&mut to_alice);
    drain(&mut to_shown);
    f.moved(1, [mob[0] + 60.0, mob[1], mob[2]]);
    f.moved(3, [mob[0] + 60.0, mob[1], mob[2] + 2.0]);
    f.moved(2, [mob[0] - 1.0, mob[1], mob[2]]);
    let start = Instant::now();
    let mut now = start;
    let mut robot_hit = false;
    while now < start + Duration::from_secs(2) {
        now += mobs::TICK;
        f.host.think(now);
        robot_hit |= drain(&mut to_robot)
            .iter()
            .filter_map(set_health)
            .any(|(entity, _)| entity == 42);
        assert!(
            !drain(&mut to_alice)
                .iter()
                .filter_map(set_health)
                .any(|(e, _)| e == 42)
        );
        drain(&mut to_shown);
    }
    assert!(robot_hit, "the mob hit the puppet");
    // It leaves unseen.
    f.host.leave(&mut f.store, SessionId(2));
    assert!(
        drain(&mut to_alice)
            .iter()
            .all(|message| message.type_id != wire::WorldPlayerRemoved::TYPE_ID)
    );
    assert!(
        drain(&mut to_shown)
            .iter()
            .any(|message| message.type_id == wire::WorldPlayerRemoved::TYPE_ID)
    );
}

#[test]
fn a_replaced_session_leaves_before_the_new_one_joins() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let (_old, _) = f.join(1, alice, 3);
    let (_new, _) = f.join(2, alice, 4);
    assert_eq!(f.host.session_of_account(alice), Some(SessionId(2)));
    assert_eq!(f.host.player_count(f.hub), 1);
    // The old connection's own leave comes later and changes nothing.
    f.host.leave(&mut f.store, SessionId(1));
    assert_eq!(f.host.player_count(f.hub), 1);
}

#[test]
fn action_relays_reach_the_others_in_range_frame_by_frame() {
    let mut f = Fixture::new();
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let (mut to_carol, _) = f.join(3, carol, 43);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // Carol walks out of Alice's range; Bob stays on the spawn.
    f.step(3, [190.0, 0.0, 0.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    drain(&mut to_carol);

    let jump = protocol::jump_begin_relay(41, 7);
    let end = protocol::jump_end_relay(41, 7);
    f.host.relay(
        SessionId(1),
        vec![
            (jump.clone(), Delivery::Lossy),
            (vec![end.clone()], Delivery::Lossy),
        ],
    );
    // Bob gets both frames whole and in order; Alice herself and Carol, out of range, nothing.
    assert_eq!(drain_frames(&mut to_bob), [jump, vec![end]]);
    assert!(drain(&mut to_alice).is_empty());
    assert!(drain(&mut to_carol).is_empty());
    // A player no longer in a world relays nothing.
    f.host.leave(&mut f.store, SessionId(1));
    drain(&mut to_bob);
    f.host.relay(
        SessionId(1),
        vec![(vec![protocol::end_interaction(41)], Delivery::Reliable)],
    );
    assert!(drain(&mut to_bob).is_empty());
}

// ----- block edits ---------------------------------------------------------------------

/// The placeholder palette's colour block, as a held item names it.
const PLAZA_ITEM: &str = "placeable/block/color/placeholder_plaza";

fn place(pos: [i32; 3]) -> BuildRequest {
    BuildRequest::Place {
        pos,
        item: bytes::Bytes::from_static(PLAZA_ITEM.as_bytes()),
    }
}

/// The cells of the block changes on `session`'s map-data connection: (block, override).
fn changed(f: &mut Fixture, session: u64) -> Vec<([i32; 3], CellOverride)> {
    let map = f.maps.get_mut(&session).unwrap();
    drain(map)
        .iter()
        .filter_map(reading::parse_block_change)
        .flat_map(|(corner, cells)| {
            cells.into_iter().map(move |cell| {
                let i = i32::from(cell.cell);
                let pos = [
                    corner[0] + i % 16,
                    corner[1] + i / 256,
                    corner[2] + i / 16 % 16,
                ];
                (pos, cell)
            })
        })
        .collect()
}

/// One `MAPDATA_BLOCK_DAMAGE`: block, amount, maximum health, hitter.
type Damage = ([i32; 3], i32, Option<u32>, Option<u64>);

/// The block damage on `session`'s map-data connection.
fn damaged(f: &mut Fixture, session: u64) -> Vec<Damage> {
    let map = f.maps.get_mut(&session).unwrap();
    drain(map)
        .iter()
        .filter_map(|message| wire::MapdataBlockDamage::from_raw(message).ok())
        .map(|d| {
            let pos = [d.x, d.y, d.z].map(|v| v.unwrap_or(0));
            (pos, d.amount.unwrap_or(0), d.max_health, d.actor_entity_id)
        })
        .collect()
}

use crate::protocol::CellOverride;

/// A cell as the test reads it back: kind, whole data word, light.
fn cell_of(change: &CellOverride) -> (u16, u32, u16) {
    (change.kind, change.data, change.light)
}

#[test]
fn placed_and_broken_blocks_reach_every_player_and_refusals_only_the_editor() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    let now = Instant::now();
    // Outside the protected plaza (x 47 to 79), on the flat ground (top at y 84).
    f.step(1, [40.0, 0.0, 0.0]);
    let target = [105, 85, 64];
    f.host.build(&mut f.store, SessionId(1), place(target), now);
    for session in [1, 2] {
        let cells = changed(&mut f, session);
        assert_eq!(cells.len(), 1, "session {session}");
        assert_eq!(cells[0].0, target);
        // The whole data word: the colour block's value 0x808080.
        assert_eq!((cells[0].1.kind, cells[0].1.data), (24, 0x80_8080));
    }
    // Placing into a block is refused: the editor gets the block back, Bob nothing.
    f.host.build(&mut f.store, SessionId(1), place(target), now);
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 1);
    assert_eq!(
        cell_of(&cells[0].1),
        (24, 0x80_8080, 0),
        "the whole data word"
    );
    assert!(changed(&mut f, 2).is_empty());
    // The block tool takes it away: air with sky light for both.
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: target },
        now,
    );
    for session in [1, 2] {
        let cells = changed(&mut f, session);
        assert_eq!(cells.len(), 1);
        assert_eq!(cell_of(&cells[0].1), (0, 0, trove_world::SKY_LIGHT));
    }
    // Inside the plaza: refused, the editor alone gets the cell back.
    f.step(1, [0.0, 0.0, 0.0]);
    let plaza = [64, 85, 66];
    f.host.build(&mut f.store, SessionId(1), place(plaza), now);
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 1);
    assert_eq!((cells[0].0, cells[0].1.kind), (plaza, 0));
    assert!(changed(&mut f, 2).is_empty());
    let floor = [64, 84, 66];
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: floor },
        now,
    );
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 1);
    assert_ne!(cells[0].1.kind, 0, "the plaza's floor comes back");
    assert!(changed(&mut f, 2).is_empty());
    // Out of reach, or an item that places no block: refused alike.
    f.host
        .build(&mut f.store, SessionId(1), place([63 + 30, 85, 64]), now);
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Place {
            pos: [64, 85, 66],
            item: bytes::Bytes::from_static(b"placeable/crafting/forge_basic"),
        },
        now,
    );
    assert_eq!(changed(&mut f, 1).len(), 2);
    assert!(changed(&mut f, 2).is_empty());
    assert_eq!(f.host.registry().instance(f.hub).unwrap().edit_count(), 1);
}

/// What one hit of the block tool does for the players troved builds: 100 at stat 14 of 1,000.
fn tool_damage() -> i32 {
    i32::try_from(build::hit_damage(BaseStats::troved().0[build::MINING_STAT])).unwrap()
}

#[test]
fn damaged_blocks_regrow_unless_they_go() {
    // The synthetic entry and the flat column beyond it: stone under grass at 40. The stone's
    // variant, 0x01_0203, is above 10: 1,200 to wear (mining.md section 2.1).
    let mut f = Fixture::with_entry(&columns::tests::sample_entry(), None);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    let start = Instant::now();
    let stone = [104, 39, 64];
    let air = [104, 90, 64];
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Damage {
            positions: vec![stone, air],
        },
        start,
    );
    let hit = (
        stone,
        tool_damage(),
        Some(build::BLOCK_TOOL_POWER),
        Some(41),
    );
    for session in [1, 2] {
        assert_eq!(damaged(&mut f, session), [hit], "air takes no damage");
    }
    // Another hit 3 s later, then 5 s of quiet: the whole damage regrows in one step, to
    // both, without power or hitter.
    let later = start + Duration::from_secs(3);
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Damage {
            positions: vec![stone],
        },
        later,
    );
    for session in [1, 2] {
        assert_eq!(damaged(&mut f, session).len(), 1);
    }
    f.host.think(start + trove_world::wear::REGROW_AFTER);
    assert!(
        damaged(&mut f, 1).is_empty(),
        "five seconds after the last hit"
    );
    f.host.think(later + trove_world::wear::REGROW_AFTER);
    let regrowth = (stone, -2 * tool_damage(), None, None);
    for session in [1, 2] {
        assert_eq!(damaged(&mut f, session), [regrowth]);
    }
    // A block hit and then taken away does not regrow.
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Damage {
            positions: vec![stone],
        },
        later,
    );
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: stone },
        later,
    );
    damaged(&mut f, 1);
    f.host.think(later + 2 * trove_world::wear::REGROW_AFTER);
    assert!(damaged(&mut f, 1).is_empty());
    assert_eq!(changed(&mut f, 2).len(), 1, "Bob saw it go");
}

/// The block damage and the block changes on `session`'s map-data connection.
fn wear_and_changes(f: &mut Fixture, session: u64) -> (Vec<Damage>, Vec<[i32; 3]>) {
    let map = f.maps.get_mut(&session).unwrap();
    let messages = drain(map);
    let damage = messages
        .iter()
        .filter_map(|message| wire::MapdataBlockDamage::from_raw(message).ok())
        .map(|d| {
            let pos = [d.x, d.y, d.z].map(|v| v.unwrap_or(0));
            (pos, d.amount.unwrap_or(0), d.max_health, d.actor_entity_id)
        })
        .collect();
    let changes = messages
        .iter()
        .filter_map(reading::parse_block_change)
        .flat_map(|(corner, cells)| {
            cells.into_iter().map(move |cell| {
                let i = i32::from(cell.cell);
                [
                    corner[0] + i % 16,
                    corner[1] + i / 256,
                    corner[2] + i / 16 % 16,
                ]
            })
        })
        .collect();
    (damage, changes)
}

#[test]
fn blocks_wear_against_their_kinds_maximum_and_go_at_it() {
    let mut f = Fixture::with_entry(&plaza_entry(), None);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    let now = Instant::now();
    let power = Some(build::BLOCK_TOOL_POWER);
    let damage = |f: &mut Fixture, positions: Vec<[i32; 3]>| {
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Damage { positions },
            now,
        );
    };
    // Grass, 50 (FACT): the hit does its 50, and it goes for both, as the authority's tally
    // makes it go; the client's confirm then finds air and breaks nothing twice.
    let grass = [104, 40, 64];
    damage(&mut f, vec![grass]);
    for session in [1, 2] {
        assert_eq!(
            wear_and_changes(&mut f, session),
            (vec![(grass, 50, power, Some(41))], vec![grass])
        );
    }
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: grass },
        now,
    );
    assert_eq!(wear_and_changes(&mut f, 1), (vec![], vec![grass]));
    assert_eq!(wear_and_changes(&mut f, 2), (vec![], vec![]));
    // Stone of 1,200: a hit of the tool's damage, then the client's confirm, which goes with
    // the rest as one last hit before the change.
    let stone = [104, 39, 64];
    damage(&mut f, vec![stone]);
    let rest = 1_200 - tool_damage();
    for session in [1, 2] {
        assert_eq!(
            wear_and_changes(&mut f, session).0,
            [(stone, tool_damage(), power, Some(41))]
        );
    }
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: stone },
        now,
    );
    for session in [1, 2] {
        assert_eq!(
            wear_and_changes(&mut f, session),
            (vec![(stone, rest, power, Some(41))], vec![stone])
        );
    }
    // The official protection holds where the client's gates refuse: a cell with bit 30 (the
    // plaza's kind 23, hardness 500, and its grass), and the stone of a column owned by 1.
    // None of them is hit.
    let (plaza, plaza_grass, owned_stone) = ([50, 40, 70], [60, 40, 70], [50, 39, 70]);
    damage(&mut f, vec![plaza, plaza_grass, owned_stone]);
    for session in [1, 2] {
        assert_eq!(wear_and_changes(&mut f, session), (vec![], vec![]));
    }
    // Protection off: the column is released, the plaza opened to kind 24 (50) without bit 30.
    let hub = f.hub;
    f.host
        .set_protection(&mut f.store, Actor::server(), hub, false, None)
        .unwrap();
    for session in [1, 2] {
        drain(f.maps.get_mut(&session).unwrap());
    }
    damage(&mut f, vec![owned_stone]);
    for session in [1, 2] {
        assert_eq!(
            wear_and_changes(&mut f, session),
            (vec![(owned_stone, tool_damage(), power, Some(41))], vec![])
        );
    }
    damage(&mut f, vec![plaza]);
    let (hits, changes) = wear_and_changes(&mut f, 1);
    assert_eq!(hits, [(plaza, 50, power, Some(41))]);
    // Worn out, but in trove-world's protected centre: the hitter gets the cell back.
    assert_eq!(changes, [plaza]);
    assert_eq!(wear_and_changes(&mut f, 2).1, Vec::<[i32; 3]>::new());
}

#[test]
fn stored_edits_reach_players_who_enter_after_a_restart() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    let now = Instant::now();
    let (kept, gone) = ([105, 85, 64], [104, 84, 64]);
    f.host.build(&mut f.store, SessionId(1), place(kept), now);
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: gone },
        now,
    );
    f.host.leave(&mut f.store, SessionId(1));
    f.host.flush_all(&mut f.store).unwrap();
    // A new host on the same store, as after a restart.
    let content = tables::placeholder();
    let classes = ClassNumbering::observed(&content.classes);
    let (host, _) = WorldHost::start(
        &mut f.store,
        content,
        synthetic(),
        classes,
        None,
        None,
        AdventureGrounds::blank(),
        None,
        EntityIds::new(FIRST_ID),
    )
    .unwrap();
    f.host = host;
    let bob = f.account("Bob");
    f.join(2, bob, 42);
    let mut cells = changed(&mut f, 2);
    cells.sort_by_key(|(pos, _)| *pos);
    assert_eq!(cells.len(), 2);
    assert_eq!((cells[0].0, cells[0].1.kind), (gone, 0));
    assert_eq!(
        (cells[1].0, cell_of(&cells[1].1)),
        (kept, (24, 0x80_8080, 0))
    );
}

#[test]
fn with_the_entrys_columns_a_refusal_puts_the_captured_cell_back() {
    let mut f = Fixture::with_entry(&columns::tests::sample_entry(), None);
    // Without streaming the hub keeps its bounds, and stands on the columns' ground.
    let instance = f.host.registry().instance(f.hub).unwrap();
    let (min, max) = trove_world::provisional::HUB_BOUNDS;
    assert_eq!(instance.config().bounds, Aabb::from_corners(min, max));
    assert_eq!(f.spawn[1], 41.0);
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let now = Instant::now();
    // The plaza's grass: refused, the captured grass comes back (kind 2, its data).
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: [63, 40, 64] },
        now,
    );
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 1);
    assert_eq!(cell_of(&cells[0].1), (2, 0x0001_0000, 0));
    // Air above it, and the stone below, the same way.
    f.host
        .build(&mut f.store, SessionId(1), place([63, 41, 64]), now);
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: [62, 38, 64] },
        now,
    );
    let cells = changed(&mut f, 1);
    assert_eq!(cell_of(&cells[0].1), (0, 0, trove_world::SKY_LIGHT));
    // The captured stone comes back whole (the synthetic column's word 0x0001_0203).
    assert_eq!(cell_of(&cells[1].1), (3, 0x0001_0203, 0));
}

#[test]
fn a_probe_reaches_its_player_alone_in_front_of_it() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    let probe = Cell {
        kind: 2,
        data: 1 << 16,
        light: 0,
    };
    // Facing +z (yaw 0): 2 blocks ahead, 1 up.
    let at = f.host.probe(alice, probe).unwrap();
    let [sx, sy, sz] = f.spawn.map(|v| v.floor() as i32);
    assert_eq!(at, [sx, sy + 1, sz + 2]);
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 1);
    assert_eq!((cells[0].0, cell_of(&cells[0].1)), (at, (2, 1 << 16, 0)));
    assert!(changed(&mut f, 2).is_empty());
    // Facing +x.
    f.host.face(SessionId(1), std::f32::consts::FRAC_PI_2);
    assert_eq!(f.host.probe(alice, probe), Some([sx + 2, sy + 1, sz]));
    assert_eq!(f.host.registry().instance(f.hub).unwrap().edit_count(), 0);
    f.host.leave(&mut f.store, SessionId(1));
    assert_eq!(f.host.probe(alice, probe), None);
}

// ----- placed objects (W7) ---------------------------------------------------------------

/// The placeholder's crafting station item, the prefab its object is spawned from, and its
/// decoration item, spawned from itself.
const STATION_ITEM: &str = tables::PLACEHOLDER_OBJECTS[0].0;
const STATION: &str = tables::PLACEHOLDER_OBJECTS[0].1;
const PLANT_ITEM: &str = tables::PLACEHOLDER_OBJECTS[1].0;

fn place_object(item: &'static str, pos: [i32; 3], orientation: i64) -> BuildRequest {
    BuildRequest::PlaceObject {
        pos,
        item: bytes::Bytes::from_static(item.as_bytes()),
        orientation,
    }
}

/// The placed objects shown and taken away in `messages`: their spawns, and the entities
/// taken away.
fn objects_in(messages: &[RawMessage]) -> (Vec<reading::ShownObject>, Vec<u64>) {
    let spawns = messages
        .iter()
        .filter_map(reading::parse_object_spawn)
        .collect();
    let gone = messages
        .iter()
        .filter_map(reading::parse_object_despawn)
        .collect();
    (spawns, gone)
}

/// The audit rows of world actions, oldest first: action and note.
fn world_audit(store: &mut Store) -> Vec<(String, String)> {
    store
        .audit()
        .tail(100, Some("world."))
        .unwrap()
        .into_iter()
        .map(|row| (row.action, row.note.unwrap_or_default()))
        .collect()
}

/// A blueprint entity record naming `path` in its field 6, the usual form.
fn record(pos: [i32; 3], path: &str) -> trove_content::blueprint::BlueprintEntity {
    let mut data = vec![0x68, u8::try_from(path.len()).unwrap()];
    data.extend_from_slice(path.as_bytes());
    data.push(0x1E);
    trove_content::blueprint::BlueprintEntity { pos, data }
}

#[test]
fn placed_objects_reach_every_player_and_their_owner_breaks_them() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    // Outside the protected plaza (x 47 to 79), on the flat ground (top at y 84).
    f.step(1, [40.0, 0.0, 0.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();
    let cell = [105, 85, 64];
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(STATION_ITEM, cell, 1),
        now,
    );
    // Its spawn reaches both, the placer too: the station's world entity on the cell's floor
    // centre, turned a quarter.
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    assert_eq!(spawns.len(), 1);
    let station = spawns[0].clone();
    assert_eq!(station.asset_path.as_deref(), Some(STATION));
    assert_eq!(station.position, Some([105.5, 85.0, 64.5]));
    let yaw = station.yaw.unwrap().rem_euclid(std::f32::consts::TAU);
    assert!(
        (yaw - 3.0 * std::f32::consts::FRAC_PI_2).abs() < 1e-5,
        "{yaw}"
    );
    assert_eq!(
        objects_in(&drain(&mut to_bob)).0,
        std::slice::from_ref(&station)
    );
    assert!(
        changed(&mut f, 1).is_empty(),
        "no block change for an object"
    );
    let stored = f.store.objects().list(f.hub).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(
        (stored[0].pos, stored[0].rotation, stored[0].owner),
        (cell, 1, Some(alice))
    );

    // Its cell is taken: a block placed there is refused, the editor gets air back.
    f.host.build(&mut f.store, SessionId(1), place(cell), now);
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 1);
    assert_eq!((cells[0].0, cells[0].1.kind), (cell, 0));
    // Out of reach, in the plaza, or an item that places no object: refused alike, the
    // placer gets the cell back, nobody a spawn.
    for (item, pos) in [
        (STATION_ITEM, [140, 85, 64]),
        (STATION_ITEM, [64, 85, 66]),
        ("placeable/crafting/forge_basic", [106, 85, 64]),
    ] {
        f.host
            .build(&mut f.store, SessionId(1), place_object(item, pos, 0), now);
        let cells = changed(&mut f, 1);
        assert_eq!((cells.len(), cells[0].0), (1, pos), "{item}");
    }
    assert!(objects_in(&drain(&mut to_alice)).0.is_empty());

    // Bob may not take it: his break and his hit leave it.
    f.step(2, [41.0, 0.0, 1.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    f.host.build(
        &mut f.store,
        SessionId(2),
        BuildRequest::Destroy { pos: cell },
        now,
    );
    f.host.build(
        &mut f.store,
        SessionId(2),
        BuildRequest::Damage {
            positions: vec![cell],
        },
        now,
    );
    assert!(objects_in(&drain(&mut to_alice)).1.is_empty());
    assert!(damaged(&mut f, 1).is_empty());
    assert_eq!(f.store.objects().list(f.hub).unwrap().len(), 1);

    // Alice wears it down with the block tool, both see the hits, and it goes when worn out
    // (200 of the tool's 100 a hit): a despawn on the world connections, air on the map-data
    // ones.
    let hits = trove_world::wear::OBJECT_MAX_HEALTH / tool_damage().unsigned_abs();
    for _ in 1..hits {
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Damage {
                positions: vec![cell],
            },
            now,
        );
        for session in [1, 2] {
            let hits = damaged(&mut f, session);
            assert_eq!(hits, [(cell, 100, Some(build::BLOCK_TOOL_POWER), Some(41))]);
        }
    }
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Damage {
            positions: vec![cell],
        },
        now,
    );
    for session in [1, 2] {
        let map = drain(f.maps.get_mut(&session).unwrap());
        assert!(
            map.iter()
                .any(|m| m.type_id == wire::MapdataBlockDamage::TYPE_ID)
        );
        let kinds: Vec<u16> = map
            .iter()
            .filter_map(reading::parse_block_change)
            .flat_map(|(_, cells)| cells.into_iter().map(|cell| cell.kind))
            .collect();
        assert_eq!(kinds, [0], "the cell as air");
    }
    for reader in [&mut to_alice, &mut to_bob] {
        assert_eq!(objects_in(&drain(reader)).1, [station.entity]);
    }
    assert!(f.store.objects().list(f.hub).unwrap().is_empty());
    assert_eq!(f.host.registry().instance(f.hub).unwrap().object_count(), 0);
    // A player's placement and pick-up are not audited.
    assert!(
        world_audit(&mut f.store)
            .iter()
            .all(|(action, _)| !action.contains("objects"))
    );
    // The cell is free again.
    f.host.build(&mut f.store, SessionId(1), place(cell), now);
    assert_eq!(changed(&mut f, 2).len(), 1);
}

#[test]
fn objects_outlive_a_restart_reach_newcomers_and_admins_take_anyones() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    let now = Instant::now();
    let plant = [105, 85, 64];
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(PLANT_ITEM, plant, 0),
        now,
    );
    f.host.leave(&mut f.store, SessionId(1));
    // A new host on the same store, as after a restart, its entity ids from 500,000 on; Bob
    // is an admin.
    let content = tables::placeholder();
    let classes = ClassNumbering::observed(&content.classes);
    let (host, _) = WorldHost::start(
        &mut f.store,
        content,
        synthetic(),
        classes,
        None,
        None,
        AdventureGrounds::blank(),
        None,
        EntityIds::new(500_000),
    )
    .unwrap();
    f.host = host;
    f.host.set_admins([bob]);
    assert!(matches!(
        f.host.pickup(&mut f.store, bob),
        Err(PickupRefusal::NotInWorld)
    ));
    // Entering, Bob is shown the plant after the players present: unturned, from its item.
    let (mut to_bob, direct) = f.join(2, bob, 42);
    let (spawns, _) = objects_in(&direct);
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0].asset_path.as_deref(), Some(PLANT_ITEM));
    assert_eq!(spawns[0].position, Some([105.5, 85.0, 64.5]));
    assert_eq!(spawns[0].yaw, None);
    let plant_id = 500_000 + f.starters();
    assert_eq!(
        spawns[0].entity, plant_id,
        "from the shared counter, after Bob's starter items"
    );

    // !pickup takes the nearest within reach, audited as the server naming the account.
    assert!(matches!(
        f.host.pickup(&mut f.store, bob),
        Err(PickupRefusal::NothingNear)
    ));
    f.step(2, [40.0, 0.0, 2.0]);
    drain(&mut to_bob);
    let picked = f.host.pickup(&mut f.store, bob).unwrap();
    assert_eq!(
        picked,
        PickedUp {
            path: PLANT_ITEM.to_owned(),
            cell: plant,
        }
    );
    assert_eq!(objects_in(&drain(&mut to_bob)).1, [plant_id]);
    assert!(f.store.objects().list(f.hub).unwrap().is_empty());
    let picked_note = format!(
        "picked up in chat by account:{}; 1 removed, 0 missing",
        bob.0
    );
    assert_eq!(
        world_audit(&mut f.store).pop(),
        Some(("world.remove_objects".to_owned(), picked_note))
    );

    // Alice places a station again; Bob, an admin, breaks it with the block tool.
    let (mut to_alice, _) = f.join(1, alice, 43);
    f.step(1, [40.0, 0.0, 0.0]);
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(STATION_ITEM, plant, 2),
        now,
    );
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    assert_eq!(spawns.len(), 1);
    // Alice's held items took new ids at her join, as every stored item does.
    let station_id = plant_id + 1 + f.starters();
    assert_eq!(spawns[0].entity, station_id, "a new id for a new object");
    f.host.build(
        &mut f.store,
        SessionId(2),
        BuildRequest::Destroy { pos: plant },
        now,
    );
    assert_eq!(objects_in(&drain(&mut to_alice)).1, [station_id]);
    let broken_note = format!(
        "broken with the block tool by account:{}; 1 removed, 0 missing",
        bob.0
    );
    assert_eq!(
        world_audit(&mut f.store).pop(),
        Some(("world.remove_objects".to_owned(), broken_note))
    );
}

#[test]
fn objects_in_columns_not_yet_sent_follow_their_column() {
    let settings = MapStreamSettings { radius: 64 };
    let mut f = Fixture::streaming(settings);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    // Alice streams every column within 64 blocks and walks east, out of the plaza.
    for _ in 0..12 {
        f.step(1, [0.0, 0.0, 0.0]);
    }
    f.step(1, [25.0, 0.0, 0.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // On the entry's ground (top at 40), in the column (80, 64): Bob has only the entry's.
    let cell = [90, 41, 64];
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(STATION_ITEM, cell, 0),
        Instant::now(),
    );
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    assert_eq!(spawns.len(), 1);
    assert!(
        objects_in(&drain(&mut to_bob)).0.is_empty(),
        "not Bob's column yet"
    );
    // Bob's columns stream in: the station follows its column.
    let mut shown = Vec::new();
    for _ in 0..12 {
        f.step(2, [0.0, 0.0, 0.0]);
        shown.extend(objects_in(&drain(&mut to_bob)).0);
    }
    assert_eq!(shown, spawns);
}

#[test]
fn a_stamps_entities_become_objects_and_unstamp_takes_them_away() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    drain(&mut to_alice);
    let voxel = |pos, block_type, flags| trove_content::blueprint::Voxel {
        pos,
        block_type,
        colour: trove_content::blueprint::Colour {
            r: 200,
            g: 30,
            b: 30,
        },
        flags,
    };
    let hut = Blueprint {
        version: 5,
        origin: Some([0, 0, 0]),
        bounds: None,
        voxels: vec![
            voxel([0, 0, 0], 21, 0),
            voxel([1, 0, 0], 5, 8),
            voxel([0, 0, 1], 4, 0),
        ],
        entities: vec![
            record([1, 0, 0], STATION),
            record([0, 0, 1], "placeable/deco/not_installed"),
            trove_content::blueprint::BlueprintEntity {
                pos: [0, 0, 0],
                data: vec![0x1E],
            },
        ],
    };
    let installed = |path: &str| path != "placeable/deco/not_installed";
    let stamped = f
        .host
        .stamp(
            &mut f.store,
            alice,
            "hut",
            &hut,
            Some(QuarterTurn::R0),
            &installed,
        )
        .unwrap();
    // The admin's feet at (103, 85, 64): the hut 2 blocks ahead, from (103, 85, 66).
    assert_eq!(stamped.origin, [103, 85, 66]);
    assert_eq!(
        (stamped.changed, stamped.objects, stamped.objects_left),
        (1, 1, 2)
    );
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0].asset_path.as_deref(), Some(STATION));
    // On its anchor's cell, turned by the anchor's w bits 3 and 4 (1).
    assert_eq!(spawns[0].position, Some([104.5, 85.0, 66.5]));
    assert!(spawns[0].yaw.is_some());
    let stored = f.store.objects().list(f.hub).unwrap();
    assert_eq!((stored.len(), stored[0].owner), (1, None), "the server's");

    let unstamped = f.host.unstamp(&mut f.store, alice).unwrap();
    assert_eq!((unstamped.restored, unstamped.objects), (1, 1));
    assert_eq!(objects_in(&drain(&mut to_alice)).1, [spawns[0].entity]);
    assert!(f.store.objects().list(f.hub).unwrap().is_empty());
    let actions: Vec<String> = world_audit(&mut f.store)
        .into_iter()
        .map(|(action, _)| action)
        .filter(|action| action.contains("stamp") || action.contains("objects"))
        .collect();
    assert_eq!(
        actions,
        [
            "world.stamp",
            "world.place_objects",
            "world.unstamp",
            "world.remove_objects"
        ]
    );
}

/// The synthetic entry with the plaza column of [`columns::tests::plaza_message`] at the
/// spawn's (48, 64): owned by 1, kind 23 and bit 30 on its ground layer.
fn plaza_entry() -> Vec<RawMessage> {
    let mut entry = columns::tests::sample_entry();
    entry[2] = columns::tests::plaza_message(48, 64);
    entry
}

/// Movement ticks of `session`'s player at `at` (from the spawn) until streaming settles;
/// the columns it was sent.
fn stream_at(f: &mut Fixture, session: u64, at: [f32; 3]) -> Vec<(i32, i32)> {
    let mut got = Vec::new();
    for _ in 0..8 {
        f.step(session, at);
        let frames = drain_frames(f.maps.get_mut(&session).unwrap());
        got.extend(streamed(frames));
    }
    got
}

/// Map columns by origin, in the order they came.
type SentColumns = Vec<((i32, i32), RawMessage)>;

/// The map columns in `frames`, in order, and the blocks of the block changes, each with how
/// many columns came before it.
fn columns_and_edits(frames: Vec<Vec<RawMessage>>) -> (SentColumns, Vec<(usize, [i32; 3])>) {
    let (mut columns, mut edits) = (Vec::new(), Vec::new());
    for message in frames.into_iter().flatten() {
        if let Ok(column) = wire::WorldMapData::from_raw(&without_owner(&message)) {
            columns.push(((column.x.unwrap_or(0), column.z.unwrap_or(0)), message));
        } else if let Some((corner, cells)) = reading::parse_block_change(&message) {
            for cell in cells {
                let i = i32::from(cell.cell);
                let pos = [
                    corner[0] + i % 16,
                    corner[1] + i / 256,
                    corner[2] + i / 16 % 16,
                ];
                edits.push((columns.len(), pos));
            }
        }
    }
    (columns, edits)
}

/// A `WORLD_MAP_DATA` without its owner, for the typed view.
fn without_owner(message: &RawMessage) -> RawMessage {
    let mut message = message.clone();
    message.fields.retain(|field| field.num != 4);
    message
}

/// The cell at block `pos` of the column a `WORLD_MAP_DATA` carries: the edits inside a
/// column the host sends are in its cells.
fn column_cell(message: &RawMessage, pos: [i32; 3]) -> Option<Cell> {
    let data = wire::WorldMapData::from_raw(&without_owner(message)).ok()?;
    let inflated = trove_content::kiwi::inflate_column(&data.column).ok()?;
    let column = trove_content::kiwi::KiwiColumn::decode(&inflated).ok()?;
    let [x, y, z] = pos;
    let (ox, oz) = (data.x.unwrap_or(0), data.z.unwrap_or(0));
    column.cell(
        usize::try_from(x - ox).ok()?,
        usize::try_from(y).ok()?,
        usize::try_from(z - oz).ok()?,
    )
}

/// The column at `origin` as the hub's instance of `f` sends it, in the variant `open` names.
fn instance_column(f: &Fixture, origin: (i32, i32), open: bool) -> RawMessage {
    let instance = f.host.registry().instance(f.hub).unwrap();
    column_message(instance, &f.host.block_entities, [origin.0, origin.1], open).unwrap()
}

#[test]
fn a_protection_switch_sends_every_held_column_again_with_its_edits() {
    let entry = plaza_entry();
    let settings = MapStreamSettings { radius: 32 };
    let mut f = Fixture::with_entry(&entry, Some(settings));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join_seat(2, bob, 42, Seat::Puppet { visible: true });
    // Alice walks east, places a block there and comes back part of the way, to the column
    // (64, 64): she holds the circle of two columns around it, the plaza's (48, 64) and the
    // block's (96, 64) among them, and the columns that left it are forgotten.
    stream_at(&mut f, 1, [40.0, 0.0, 0.0]);
    let placed = [105, 41, 64];
    f.host
        .build(&mut f.store, SessionId(1), place(placed), Instant::now());
    let placed_cell = {
        let changes = changed(&mut f, 1);
        assert_eq!(changes.len(), 1);
        let change = changes[0].1;
        Cell {
            kind: change.kind,
            data: change.data,
            light: change.light,
        }
    };
    stream_at(&mut f, 1, [16.0, 0.0, 0.0]);
    let held: HashSet<(i32, i32)> = trove_world::stream::stream_offsets(32)
        .into_iter()
        .map(|[dx, dz]| (64 + 16 * dx, 64 + 16 * dz))
        .collect();
    assert!(held.contains(&(96, 64)) && held.contains(&(48, 64)));
    assert_eq!(held.len(), 13, "the circle of two columns");
    let instance = f.host.registry().instance(f.hub).unwrap();
    let holds = |origin: (i32, i32)| {
        instance.has_column(SessionId(1), BlockPos::new(origin.0, 41, origin.1))
    };
    assert!(held.iter().all(|&origin| holds(origin)));
    assert!(!holds((128, 64)) && !holds((48, 32)), "left the circle");

    // Protection off: stored, and the nearest columns go out at once.
    let hub = f.hub;
    assert!(
        f.host
            .set_protection(&mut f.store, Actor::server(), hub, false, None)
            .unwrap()
    );
    assert!(!f.host.protection(hub));
    let map = f.maps.get_mut(&1).unwrap();
    let (first, mut edits) = columns_and_edits(drain_frames(map));
    assert_eq!(first.len(), held.len(), "all within the first batch");
    assert_eq!(first[0].0, (64, 64), "her own column first");
    // Nothing more with the next movement ticks: every one came once.
    let mut again = first;
    for _ in 0..6 {
        f.step(1, [16.0, 0.0, 0.0]);
        let (columns, more) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
        edits.extend(more.into_iter().map(|(at, pos)| (at + again.len(), pos)));
        again.extend(columns);
    }
    let origins: Vec<(i32, i32)> = again.iter().map(|(origin, _)| *origin).collect();
    let distinct: HashSet<(i32, i32)> = origins.iter().copied().collect();
    assert_eq!(origins.len(), distinct.len(), "each once");
    assert_eq!(distinct, held);
    // In the open variant: no owner anywhere, the plaza opened.
    for (origin, message) in &again {
        assert_eq!(message, &instance_column(&f, *origin, true), "{origin:?}");
        assert!(message.field(4).is_none());
    }
    let opened = &again.iter().find(|(o, _)| *o == (48, 64)).unwrap().1;
    assert_ne!(opened, &entry[2], "the plaza opened");
    // The stored edit came again inside its column (96, 64), no block change after it.
    let east = &again.iter().find(|(o, _)| *o == (96, 64)).unwrap().1;
    assert_eq!(column_cell(east, placed), Some(placed_cell));
    assert!(edits.is_empty(), "{edits:?}");

    // Protection on again: the protected variant, the plaza column as captured.
    assert!(
        f.host
            .set_protection(&mut f.store, Actor::server(), hub, true, None)
            .unwrap()
    );
    let (back, _) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
    // As captured, its owner included, and its field 3 in its cells, so without field 3.
    let plaza = &back.iter().find(|(o, _)| *o == (48, 64)).unwrap().1;
    assert_eq!(plaza, &instance_column(&f, (48, 64), false));
    let int = |n| plaza.field(n).and_then(|field| field.value.as_int());
    assert_eq!((int(3), int(4), int(5)), (None, Some(1), Some(1)));
    assert_eq!(
        column_cell(plaza, [53, 32, 64]),
        Some(Cell {
            kind: trove_world::HARD_PLAZA_KIND,
            data: 0x4000_00FF,
            light: 0
        }),
        "the override of field 3"
    );
    for _ in 0..6 {
        f.step(1, [16.0, 0.0, 0.0]);
    }
    drain_frames(f.maps.get_mut(&1).unwrap());
    // The same switch again changes nothing and sends nothing.
    assert!(
        !f.host
            .set_protection(&mut f.store, Actor::server(), hub, true, None)
            .unwrap()
    );
    f.step(1, [16.0, 0.0, 0.0]);
    assert!(drain_frames(f.maps.get_mut(&1).unwrap()).is_empty());
    let actions: Vec<String> = world_audit(&mut f.store)
        .into_iter()
        .map(|(action, note)| format!("{action}: {note}"))
        .filter(|row| row.starts_with("world.protection"))
        .collect();
    assert_eq!(
        actions,
        [
            "world.protection: protection off",
            "world.protection: protection on"
        ]
    );
}

#[test]
fn in_generated_ground_a_refusal_puts_the_generated_cell_back() {
    let mut f = Fixture::generated(&plaza_entry(), None);
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    // The plaza is the spawn's column (48, 64); the entry's other columns are generated, and
    // (64, 48) lies inside the hub's protected centre (x 47 to 79, z 48 to 80).
    let (x, z) = (70, 52);
    let (top, ground, air) = {
        let instance = f.host.registry().instance(f.hub).unwrap();
        let terrain = instance.column_terrain().unwrap();
        let set = terrain.set().unwrap();
        assert!(set.generates([64, 48]) && !set.generates([48, 64]));
        let top = terrain.top_solid_y(x, z).unwrap();
        let at = |y| {
            terrain
                .cell_at(trove_world::BlockPos::new(x, y, z))
                .unwrap()
        };
        (top, at(top), at(top + 1))
    };
    // The plaza's floor is protected, so its edge has no ground: the default layers' grass.
    assert_eq!((ground.kind, ground.data), (2, 0));
    assert_eq!(air.kind, 0);
    let now = Instant::now();
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: [x, top, z] },
        now,
    );
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0].0, [x, top, z]);
    assert_eq!(
        cell_of(&cells[0].1),
        (ground.kind, ground.data, ground.light)
    );
    // A block placed in the air above: the generated air comes back.
    f.host
        .build(&mut f.store, SessionId(1), place([x, top + 1, z]), now);
    let cells = changed(&mut f, 1);
    assert_eq!(cell_of(&cells[0].1), (air.kind, air.data, air.light));
    // The plaza's own cells come back as captured.
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: [55, 40, 66] },
        now,
    );
    assert_eq!(cell_of(&changed(&mut f, 1)[0].1), (23, 0x6012_3456, 0));
    assert_eq!(
        f.host.registry().instance(f.hub).unwrap().edit_count(),
        0,
        "every edit refused"
    );
}

#[test]
fn a_protection_switch_sends_generated_ground_again_as_it_was() {
    let settings = MapStreamSettings { radius: 32 };
    let mut f = Fixture::generated(&plaza_entry(), Some(settings));
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let mut held: HashSet<(i32, i32)> = ENTRY.into_iter().collect();
    held.extend(stream_at(&mut f, 1, [0.0, 0.0, 0.0]));
    assert_eq!(
        held.len(),
        13,
        "the circle of two columns around the spawn's"
    );
    let before: HashMap<(i32, i32), RawMessage> = held
        .iter()
        .map(|&origin| (origin, instance_column(&f, origin, false)))
        .collect();
    // Protection off: every column again, the generated ones as they were, the plaza opened.
    let hub = f.hub;
    assert!(
        f.host
            .set_protection(&mut f.store, Actor::server(), hub, false, None)
            .unwrap()
    );
    let (mut again, edits) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
    for _ in 0..4 {
        f.step(1, [0.0, 0.0, 0.0]);
        let (more, _) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
        again.extend(more);
    }
    assert!(edits.is_empty());
    let origins: HashSet<(i32, i32)> = again.iter().map(|(origin, _)| *origin).collect();
    assert_eq!(origins, held);
    assert_eq!(again.len(), held.len(), "each once");
    for (origin, message) in &again {
        assert!(message.field(4).is_none(), "{origin:?}: no owner when open");
        if *origin == (48, 64) {
            assert_ne!(message, &before[origin], "the plaza opened");
            assert_eq!(
                column_cell(message, [50, 40, 70]).map(|cell| cell.kind),
                Some(trove_world::OPEN_PLAZA_KIND)
            );
        } else {
            assert_eq!(
                message, &before[origin],
                "{origin:?}: the same generated ground"
            );
            assert!(message.field(5).is_none());
        }
    }
}

#[test]
fn a_column_the_client_asks_for_goes_again_as_it_was() {
    let settings = MapStreamSettings { radius: 32 };
    let mut f = Fixture::generated(&plaza_entry(), Some(settings));
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let held: HashSet<(i32, i32)> = stream_at(&mut f, 1, [0.0, 0.0, 0.0])
        .into_iter()
        .chain(ENTRY)
        .collect();
    assert_eq!(held.len(), 13);
    // A generated column the client says it lacks goes again at once, alone and the same.
    let gap = (32, 64);
    assert!(held.contains(&gap));
    f.host.column_requested(SessionId(1), [gap.0, gap.1]);
    let (again, edits) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
    assert!(edits.is_empty());
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].0, gap);
    assert_eq!(again[0].1, instance_column(&f, gap, false));
    // So does the plaza's, with its owner as the switch in force has it.
    f.host.column_requested(SessionId(1), [48, 64]);
    let (plaza, _) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
    assert_eq!(plaza.len(), 1);
    assert_eq!(plaza[0].1, instance_column(&f, (48, 64), false));
    assert!(plaza[0].1.field(4).is_some(), "protected: its owner");
    // One the player was never sent, or off the grid, sends nothing; streaming has it.
    f.host.column_requested(SessionId(1), [160, 160]);
    f.host.column_requested(SessionId(1), [17, 32]);
    assert!(drain_frames(f.maps.get_mut(&1).unwrap()).is_empty());
    // Nor does the next movement tick send any column twice.
    f.step(1, [0.0, 0.0, 0.0]);
    assert!(drain_frames(f.maps.get_mut(&1).unwrap()).is_empty());
}

#[test]
fn without_streaming_the_entrys_columns_come_again_and_refusals_follow_the_switch() {
    let entry = plaza_entry();
    let mut f = Fixture::with_entry(&entry, None);
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    // A refused edit on the plaza (the protected centre) puts its captured cell back.
    let plaza = [55, 40, 66];
    let destroy = BuildRequest::Destroy { pos: plaza };
    f.host
        .build(&mut f.store, SessionId(1), destroy.clone(), Instant::now());
    assert_eq!(cell_of(&changed(&mut f, 1)[0].1), (23, 0x6012_3456, 0));

    // Protection off: the entry's four columns come again at once, opened.
    let hub = f.hub;
    f.host
        .set_protection(&mut f.store, Actor::server(), hub, false, None)
        .unwrap();
    let (again, edits) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
    let origins: HashSet<(i32, i32)> = again.iter().map(|(origin, _)| *origin).collect();
    assert_eq!(origins, ENTRY.into_iter().collect());
    assert!(edits.is_empty(), "no stored edits");
    assert!(again.iter().all(|(_, message)| message.field(4).is_none()));
    // The same refusal now puts the plaza back opened.
    f.host
        .build(&mut f.store, SessionId(1), destroy, Instant::now());
    assert_eq!(cell_of(&changed(&mut f, 1)[0].1), (24, 0x2012_3456, 0));
}

#[test]
fn a_switch_while_a_player_entered_reaches_it_at_its_join() {
    let entry = plaza_entry();
    let mut f = Fixture::with_entry(&entry, None);
    let hub = f.hub;
    // Alice's entry goes out protected, before the switch; Bob's after it, opened; Carol's
    // map-data connection gave up waiting for the host and sent hers as captured, protected.
    let alice_entry = f.host.entry_map_data(hub, EntityId(41), entry.clone());
    assert_eq!(alice_entry.len(), ENTRY.len());
    assert!(alice_entry.iter().any(|message| message.field(4).is_some()));
    f.host
        .set_protection(&mut f.store, Actor::server(), hub, false, None)
        .unwrap();
    let bob_entry = f.host.entry_map_data(hub, EntityId(42), entry.clone());
    assert!(bob_entry.iter().all(|message| message.field(4).is_none()));
    f.host.entry_map_data_sent(hub, EntityId(43), false);
    let joined = |f: &mut Fixture, session: u64, name: &str| {
        let account = f.account(name);
        let (outbox, _reader) = outbox();
        let (map, mut map_reader) = map_outbox();
        f.host
            .join(
                &mut f.store,
                Join {
                    world: hub,
                    session: SessionId(session),
                    account,
                    entity: EntityId(40 + session),
                    outbox,
                    map: Some(map),
                    seat: Seat::Client,
                    embedded: Vec::new(),
                    shown_name: None,
                    clock: None,
                },
            )
            .unwrap();
        columns_and_edits(drain_frames(&mut map_reader)).0
    };
    let again = joined(&mut f, 1, "Alice");
    assert_eq!(again.len(), ENTRY.len());
    assert!(again.iter().all(|(_, message)| message.field(4).is_none()));
    assert!(joined(&mut f, 2, "Bob").is_empty());
    assert_eq!(joined(&mut f, 3, "Carol").len(), ENTRY.len());
}

#[test]
fn the_protection_command_reports_and_switches_the_players_world() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    assert!(matches!(
        f.host.protection_command(&mut f.store, alice, None),
        Err(SwitchRefusal::NotInWorld)
    ));
    f.join(1, alice, 41);
    let name = |on: bool| (String::from("hub"), on);
    assert_eq!(
        f.host
            .protection_command(&mut f.store, alice, None)
            .unwrap(),
        name(true)
    );
    assert_eq!(
        f.host
            .protection_command(&mut f.store, alice, Some(false))
            .unwrap(),
        name(false)
    );
    // Without columns of its own the hub has nothing to send again; the switch is stored.
    assert!(!f.host.protection(f.hub));
    assert!(!f.store.worlds().get(f.hub).unwrap().unwrap().protection);
    let note = format!("protection off; asked in chat by account:{}", alice.0);
    assert!(
        world_audit(&mut f.store).contains(&("world.protection".to_owned(), note)),
        "audited as the server, naming the account"
    );
}

#[test]
fn a_firefly_shoots_a_bullet_that_hits_and_goes_for_everyone() {
    let mut f = Fixture::new();
    f.host.set_player_health(1000.0);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let firefly = protocol::mob("firefly").unwrap();
    let mob = f.host.spawn_objects(alice, firefly, 1).unwrap().entities[0].0;
    drain(&mut to_alice);
    drain(&mut to_bob);
    // The firefly's 0x0E updates: whether each adds a shot's slow (key 1) or removes it.
    let cast = |message: &RawMessage| -> Option<bool> {
        if message.type_id != wire::WorldEntityUpdate::TYPE_ID
            || message.field(0)?.value.as_int()? != i128::from(mob)
        {
            return None;
        }
        let (_, stats) = update_components(message)
            .into_iter()
            .find(|(kind, _)| *kind == trove_entity::wires::STATS)?;
        let added = [0x12, 0x00, 0x10, 0x10, 0x08, 0x24];
        if stats.windows(added.len()).any(|window| window == added) {
            Some(true)
        } else {
            stats.ends_with(&[0x16, 0x08, 0x1e]).then_some(false)
        }
    };
    // Beside Alice it shoots at her: Bob is shown the bullet as she is, and the shot's slow on
    // the firefly; its hit costs her health, the bullet is told the velocity that ends its way
    // in the hit's frame, and it goes for both.
    let start = Instant::now();
    let mut now = start;
    let (mut bullet, mut hit, mut stopped, mut gone) = (None, false, 0, 0);
    // Per player, the shots' slows added and removed.
    let mut slowed = [[0, 0], [0, 0]];
    while now < start + Duration::from_secs(4) && gone < 2 {
        now += mobs::TICK;
        f.host.think(now);
        for (reader, to_her) in [(&mut to_alice, true), (&mut to_bob, false)] {
            for message in drain(reader) {
                if let Some(shown) = reading::parse_object_spawn(&message)
                    && shown.asset_path.as_deref() == Some(protocol::FIREFLY_SHOT.bullet)
                {
                    assert!(bullet.is_none_or(|known| known == shown.entity));
                    bullet = Some(shown.entity);
                }
                if to_her && set_health(&message).is_some_and(|(entity, _)| entity == 41) {
                    hit = true;
                }
                if let Some((entity, velocity)) = set_velocity_of(&message)
                    && Some(entity) == bullet
                {
                    let speed = velocity.iter().map(|v| v * v).sum::<f32>().sqrt();
                    assert!(speed <= f32::from(protocol::FIREFLY_SHOT.speed) + 1e-3);
                    stopped += 1;
                }
                if bullet.is_some() && reading::parse_object_despawn(&message) == bullet {
                    gone += 1;
                }
                if let Some(added) = cast(&message) {
                    slowed[usize::from(!to_her)][usize::from(!added)] += 1;
                }
            }
        }
    }
    assert!(bullet.is_some(), "a bullet");
    assert!(hit, "its hit");
    assert_eq!(stopped, 2, "its last velocity for both");
    assert_eq!(gone, 2, "gone for both");
    // Each shot's slow went out to both, and each that ended too: at most the last one is on.
    assert_eq!(slowed[0], slowed[1]);
    let [added, removed] = slowed[0];
    assert!(
        added >= 1 && (0..=1).contains(&(added - removed)),
        "{slowed:?}"
    );
}
