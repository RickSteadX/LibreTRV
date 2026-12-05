use std::time::Duration;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::typed::Message;
use libretrv_store::{Character, Store};
use libretrv_world::data::{Data, Tuning};
use libretrv_world::mobs::{self, mob_place};

use libretrv_content::blueprint::Blueprint;
use libretrv_content::kiwi::Cell;

use super::admin::PickedUp;
use super::mapdata::column_message;
use super::outbox::{OUTBOX_BYTES, OUTBOX_MESSAGES, frame_len};
use super::*;
use crate::reading;
use crate::world::columns::MapStreamSettings;
use crate::world::content::{BaseStats, HUB_TAG, MobRefusal, OWN_COMPONENTS};
use crate::world::net_event::{self, Param};
use crate::world::stamp::QuarterTurn;
use crate::world::tables;

/// The built-in data's tuning (data/tuning.yaml).
fn tuning() -> &'static Tuning {
    Data::builtin().tuning()
}

/// The data's mob `name`.
fn mob(name: &str) -> libretrv_world::data::MobId {
    libretrv_world::data::Data::builtin().find(name).unwrap()
}

/// Where the fixture's entity ids start, in libretrv-world's id space ([`Registry::new`]): above
/// the ids the tests give players, so that the items a new player holds ([`Fixture::starters`]),
/// then a mob, a placed object or a class switch's new entities get 100, 101 and so on.
const FIRST_ID: u64 = 100;

/// The role the tests' admin spawns are born as.
const ROLE: libretrv_world::mobs::MobRole = libretrv_world::mobs::MobRole::Normal;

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
            objects: Vec::new(),
        }))
    }

    /// A host whose hub keeps the plaza of the entry columns `entry` and generates the ground
    /// behind it (`world.map_beyond: generated`, seed 0), streamed past them with `settings`.
    fn generated(entry: &[RawMessage], settings: Option<MapStreamSettings>) -> Self {
        let blocks = tables::placeholder();
        let ground = libretrv_world::GenSettings::default();
        let model = columns::HubModel::with_plaza(entry, &[], None, ground, None).unwrap();
        let block_entities = model.block_entities();
        let terrain = model.terrain(&blocks.blocks).unwrap();
        Self::start(Some(MapStream {
            terrain,
            block_entities,
            settings,
            objects: Vec::new(),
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

    /// This host putting fresh accounts on the new-account start, as trvd's does
    /// (`world.new_account_start`); the synthetic entry keeps every account on the older start,
    /// whose starter items hold the synthetic builder's placeables the tests place.
    fn on_new_start(self) -> Self {
        self.on_start(false)
    }

    /// [`Fixture::on_new_start`], new accounts beginning in the tutorial with `tutorial`
    /// (`world.tutorial`).
    fn on_start(self, tutorial: bool) -> Self {
        let mut start = libretrv_world::new_start::NewStart::builtin().clone();
        start.tutorial = tutorial;
        self.on(start)
    }

    /// [`Fixture::on_new_start`] with `start`.
    fn on(mut self, start: libretrv_world::new_start::NewStart) -> Self {
        let entry = (*self.host.entry).clone();
        let entry = entry.with_new_start(start, &self.host.registry.content().items);
        self.host.registry.set_new_start(entry.new_start().cloned());
        self.host.entry = Arc::new(entry);
        self
    }

    /// A host whose players see each other as the hub entry `entry` builds them; with
    /// `starter` (a wire number) classes are owned, as trvd starts the host for an entry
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
        Self::start_with_content(map, entry, starter, first, tables::placeholder())
    }

    /// [`Fixture::start_with`] over `world_content`.
    fn start_with_content(
        map: Option<MapStream>,
        entry: Arc<HubEntry>,
        starter: Option<i64>,
        first: u64,
        world_content: Arc<libretrv_world::WorldContent>,
    ) -> Self {
        let grounds = AdventureGrounds::blank();
        Self::start_with_grounds(map, entry, starter, first, world_content, grounds)
    }

    /// [`Fixture::start_with_content`], its adventure worlds on `grounds`.
    fn start_with_grounds(
        map: Option<MapStream>,
        entry: Arc<HubEntry>,
        starter: Option<i64>,
        first: u64,
        world_content: Arc<libretrv_world::WorldContent>,
        grounds: AdventureGrounds,
    ) -> Self {
        let mut store = Store::open_in_memory().unwrap();
        let classes = ClassNumbering::observed(&world_content.classes);
        let radius = Some(libretrv_world::provisional::DEFAULT_INTEREST_RADIUS);
        let starter = starter.map(|wire| classes.class(wire).unwrap());
        let (mut host, worlds) = WorldHost::start(
            &mut store,
            world_content,
            entry,
            classes,
            radius,
            map,
            grounds,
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

    /// `account` earns the collectables `keys` (`KCollectionType`, key), as an admin's grant
    /// gives them (`collections`).
    fn collect(&mut self, account: AccountId, keys: &[(i64, String)]) {
        (self.host)
            .change_collections(&mut self.store, Actor::server(), account, keys, true)
            .unwrap();
    }

    /// `account`'s all-collections switch on, for a test whose subject is not what it owns
    /// (`collections`); a player in a world sees it at its next join.
    fn own_all(&mut self, account: AccountId) {
        let on = serde_json::Value::Bool(true);
        let extras = [(super::collections::COLLECTIONS_ALL_KEY, &on)];
        self.store.profile().set_extras(account, &extras).unwrap();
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
                    // One id per role of what its own entity embeds, as trvd's counter would
                    // give them, after the entity's.
                    embedded: (1..=self.host.entry.embedded_entities() as u64)
                        .map(|n| entity * 1000 + n)
                        .collect(),
                    shown_name: None,
                    clock: None,
                    started: None,
                },
            )
            .unwrap();
        // Its client has loaded the world, as `game.rs` tells the host at its first
        // `MovementUpdate`; until then no mob fights it.
        self.host.client_loaded(SessionId(session));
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

/// The hub entry of most tests, as trvd's integration tests serve it: players built from the
/// synthetic builder, every class available.
fn synthetic() -> Arc<HubEntry> {
    Arc::new(HubEntry::synthetic(None).unwrap())
}

/// The class page of every class of the exe's enum at the built-in data's prices and order.
fn class_page() -> crate::world::content::ClassPage {
    use crate::world::content::{CLASS_PAGE, ClassPage, StoreData};
    let offer = StoreData::builtin().class_page();
    ClassPage::build(crate::world::classes::CLASS_NUMBERS, CLASS_PAGE, offer).unwrap()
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

/// Whether `message` is an own update of the player's counters, which a tick sends a second
/// after they changed (the `tally` module).
fn counters_told(message: &RawMessage) -> bool {
    let run = message.field(1).and_then(|field| field.value.as_bytes());
    let update = run.and_then(|run| libretrv_entity::UpdateView::parse(run).ok());
    message.type_id == wire::WorldEntityUpdate::TYPE_ID
        && update.is_some_and(|update| update.component(protocol::METRICS_COMPONENT).is_some())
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

    // Bob walks far away: Alice gets the last update (his transform; his velocity did not
    // change), then nothing.
    f.step(2, [190.0, 0.0, 0.0]);
    assert_eq!(drain(&mut to_alice).len(), 1);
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
    // The official pace: six seconds, about half a second, 25 columns.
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
    let captured: Vec<RawMessage> = columns::tests::sample_entry()
        .iter()
        .map(columns::tests::inflated)
        .collect();
    for message in &back {
        assert!(captured.contains(&columns::tests::inflated(message)));
    }
}

#[test]
fn a_teleport_sends_the_destinations_entry_set_in_one_frame() {
    // An admin's world.tp far out while streaming is held after the join: the columns nearest the
    // destination in the official spiral, TELEPORT_BURST of them, queued at once.
    let mut f = Fixture::streaming(MapStreamSettings::default());
    f.host.set_stream_pacing(StreamPacing::OFFICIAL);
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let mut map = f.maps.remove(&1).unwrap();
    f.step(1, [0.0, 0.0, 0.0]);
    assert!(
        streamed(drain_frames(&mut map)).is_empty(),
        "held after the join"
    );
    let to = [2_000.5, 41.0, -300.5];
    assert!(f.host.teleport(alice, to));
    let frames = drain_frames(&mut map);
    assert_eq!(frames.len(), 1, "one frame");
    let burst = streamed(
        frames[0]
            .iter()
            .map(|column| vec![column.clone()])
            .collect(),
    );
    let here = libretrv_world::column_origin(2_000, -301);
    let spiral: Vec<(i32, i32)> = (libretrv_world::stream::spiral_offsets(192).iter())
        .take(libretrv_world::stream::TELEPORT_BURST)
        .map(|&[dx, dz]| (here[0] + 16 * dx, here[1] + 16 * dz))
        .collect();
    assert_eq!(burst, spiral);
    // A position the client sent before it took the TeleportTo forgets none of them, and nothing
    // more streams there until the pacing allows.
    f.step(1, [-20.0, 0.0, 0.0]);
    assert!(streamed(drain_frames(&mut map)).is_empty());
    let instance = f.host.registry().instance(f.hub).unwrap();
    for &(x, z) in &burst {
        let cell = BlockPos::new(x, 41, z);
        assert!(instance.has_column(SessionId(1), cell), "{x} {z}");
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
    // The first update tells the facing trvd holds, the default until a SetInput.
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
    // Bob walks: SetVelocity before the transform, in one frame (the official relay,
    // s7-net-events section 3.5).
    f.moved_at(2, at(1.0), [4.0, 0.0, 0.0]);
    let frames = drain_frames(&mut to_alice);
    assert_eq!(frames.len(), 1);
    assert_eq!(set_velocity_of(&frames[0][0]), Some((42, [4.0, 0.0, 0.0])));
    assert_eq!(frames[0].len(), 2);
    // Then only once it is more than 1 block a second from the one told (the client authority's
    // rule, FACT FUN_1408fa410): not at the same velocity nor 0.9 off, but 1.1 off.
    f.moved_at(2, at(2.0), [4.0, 0.0, 0.0]);
    f.moved_at(2, at(3.0), [4.9, 0.0, 0.0]);
    let within: Vec<_> = drain(&mut to_alice)
        .iter()
        .filter_map(set_velocity_of)
        .collect();
    assert!(within.is_empty(), "{within:?}");
    f.moved_at(2, at(4.0), [5.1, 0.0, 0.0]);
    let past: Vec<_> = drain(&mut to_alice)
        .iter()
        .filter_map(set_velocity_of)
        .collect();
    assert_eq!(past, [(42, [5.1, 0.0, 0.0])]);
    // Without a deadband (`network.velocity_deadband: 0`) it goes with every update.
    f.host.set_relaying(Relaying {
        velocity_deadband: None,
        ..Relaying::default()
    });
    f.moved_at(2, at(5.0), [5.1, 0.0, 0.0]);
    let again: Vec<_> = drain(&mut to_alice)
        .iter()
        .filter_map(set_velocity_of)
        .collect();
    assert_eq!(again, [(42, [5.1, 0.0, 0.0])], "refreshed");
    f.host.set_relaying(Relaying::default());
    f.moved_at(2, at(1.0), [4.0, 0.0, 0.0]);
    drain(&mut to_alice);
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
    // client carries Bob (the test's ticks take no time): nothing, the client carries him on.
    for step in 1..5 {
        f.moved_at(2, at(1.0 + step as f32 * 0.2), [4.0, 0.0, 0.0]);
    }
    let walked = drain(&mut to_alice);
    assert_eq!((walked.len(), transforms(&walked)), (0, 0));
    // A new velocity alone: SetVelocity without a transform.
    f.moved_at(2, at(1.9), [0.0, 0.0, 4.0]);
    let turned = drain(&mut to_alice);
    assert_eq!((turned.len(), transforms(&turned)), (1, 0));
    assert_eq!(set_velocity_of(&turned[0]), Some((42, [0.0, 0.0, 4.0])));
    // Far from where Alice's client has him (a teleport): the transform at once, his velocity
    // told already.
    f.moved_at(2, at(9.0), [0.0, 0.0, 4.0]);
    let jumped = drain(&mut to_alice);
    assert_eq!((jumped.len(), transforms(&jumped)), (1, 1), "its transform");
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
/// `drained`, what a player's outbox held after `switch`, after the switch's own update, which its
/// connection sends first (`crate::world::game`).
fn with_own(switch: &ClassSwitch, drained: Vec<RawMessage>) -> Vec<RawMessage> {
    switch.own_update().into_iter().chain(drained).collect()
}

fn update_components(message: &RawMessage) -> Vec<(u64, Vec<u8>)> {
    let run = message.field(1).unwrap().value.as_bytes().unwrap();
    // Framed as an entity, the run parses as one.
    let mut blob = vec![0x00, 0x00];
    libretrv_content::varint::write_uleb(run.len() as u64, &mut blob);
    blob.extend_from_slice(run);
    let entity = libretrv_content::binfab::parse_entity(&blob).unwrap();
    entity
        .components
        .iter()
        .map(|(kind, body)| (*kind, body.to_vec()))
        .collect()
}

#[test]
fn players_see_each_others_built_entity() {
    use crate::world::content::testing::{built, entry};
    use libretrv_entity::{Change, ComponentView, EntityView, Val};

    // Players trvd builds, knights or ice mages of the fixture's body; new ones start as
    // knights and own that class alone, as trvd starts the host for the binary's entry.
    let content = Arc::new(entry::hub(built::builder_of(&[0, 6]), Some(0)));
    // The counter of entity ids from 900,000 on: nothing but Alice's and Bob's starter items
    // draws from it before the purchase.
    let mut f = Fixture::with_hub_entry(Arc::clone(&content), Some(0), 900_000);
    f.host.set_player_health(1000.0);
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, direct) = f.join(2, bob, 42);
    // A new player holds its starter class's weapon alone.
    let weapons = |f: &Fixture| -> Vec<(usize, String)> {
        let held = f.host.registry().inventory(SessionId(1)).unwrap();
        let gear = held.container(ContainerKind::Class).unwrap().slots();
        let gear = gear.enumerate();
        gear.filter_map(|(at, slot)| Some((at, slot.as_ref()?.item.prefab.clone())))
            .collect()
    };
    let weapon = |at| (at, "equipment/starterweapon_zq".to_owned());
    assert_eq!(weapons(&f), [weapon(3)]);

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
    // own entity got, the items she holds and her stats sheet.
    let held = f.host.registry().inventory(SessionId(1)).unwrap().clone();
    let profile = PlayerProfile::new("Alice", 0, f.spawn)
        .with_health(Some(1000.0))
        .with_inventory(held)
        .with_stats(f.host.registry().stats(SessionId(1)).cloned())
        .with_mount(protocol::MountState::ON_FOOT);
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

    // Alice buys the ice mage. Its starter weapon goes in its weapon slot first, under the next
    // id from the counter; its two abilities replace the knight's, new entities with fresh ids
    // in their roles; every other item keeps its slot and id.
    drain(&mut to_alice);
    let bought = f
        .host
        .purchase_class(&mut f.store, SessionId(1), "icemage")
        .unwrap()
        .expect("granted: she owned the knight alone");
    let embedded = content.embedded_entities() as u64;
    let first = 900_000 + 2 * f.starters() + 1;
    let joined: Vec<u64> = (1..=embedded).map(|n| 41_000 + n).collect();
    let mut fresh = joined.clone();
    fresh[..2].copy_from_slice(&[first, first + 1]);
    assert_eq!(weapons(&f), [weapon(3), weapon(39)]);
    // The weapon's slot goes in the switch's own update, as the game's SetClass grants it before
    // it loads the equipment, and in no update of its own.
    let slots = |components: &[(u64, Vec<u8>)]| -> Vec<u64> {
        let (_, gear) = components.iter().find(|(wire, _)| *wire == 0x1c0).unwrap();
        let gear = ComponentView::parse_delta(0x1c0, gear).unwrap();
        gear.patch(0, 0)
            .unwrap()
            .entries
            .iter()
            .map(|(at, _)| *at)
            .collect()
    };
    assert_eq!(slots(&bought.own), [39]);
    let updates = drain(&mut to_alice);
    let mut updates = updates
        .iter()
        .filter(|m| wire::WorldEntityUpdate::from_raw(m).is_ok());
    assert!(updates.all(|m| update_components(m).iter().all(|(wire, _)| *wire != 0x1c0)));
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
    // head's class (f7) and scale last. The bar's delta holds the two new abilities alone; the class inventory
    // stays as it is, every class's gear held at once.
    let told = drain(&mut to_bob);
    assert_eq!(told.len(), 1);
    assert_eq!(reading::parse_class_update(&told[0]), Some((41, 6)));
    let components = update_components(&told[0]);
    let kinds: Vec<u64> = components.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(kinds, [0x194, 0x1c0, 0x52, 0x50, 0x84, 0x14, 0xdc, 0x178]);
    assert_eq!(prefab_ids(&components[0].1), fresh[..2]);
    assert_eq!(slots(&components), [39]);
    let class = ComponentView::parse(0x14, &components[5].1).unwrap();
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
    assert_eq!(weapons(&f), [weapon(3), weapon(39)]);
    // A switch back to the knight goes the same way, with fresh ids for its abilities again.
    let switch = f.host.switch_class(&mut f.store, SessionId(1), 0).unwrap();
    let mut again = joined;
    again[..2].copy_from_slice(&[first + 2, first + 3]);
    assert_eq!(switch.ids.embedded, again);
    let told = drain(&mut to_bob);
    assert_eq!(told.len(), 1);
    assert_eq!(reading::parse_class_update(&told[0]), Some((41, 0)));
    let components = update_components(&told[0]);
    let switched: Vec<u64> = components.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(switched, [0x194, 0x52, 0x50, 0x84, 0x14, 0xdc, 0x178]);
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
        f.host.strike(
            &mut f.store,
            SessionId(2),
            Strike::Ability,
            None,
            Instant::now()
        ),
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

/// A crowd's push goes as a lossy `SetVelocity` and a mob's stop as a reliable one.
#[test]
fn a_crowds_push_goes_lossy_and_a_mobs_stop_reliable() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let (mob, pushed) = (EntityId(70_000), [1.5, 0.0, -0.5]);
    let encode = |event: &WorldEvent| {
        f.host
            .encode(event, SessionId(1), &Default::default(), None)
    };
    let push = encode(&WorldEvent::MobPushed {
        mob,
        velocity: pushed,
    });
    let stop = encode(&WorldEvent::MobVelocity {
        mob,
        velocity: [0.0; 3],
    });
    let lossy = Via::World(Delivery::Lossy);
    assert_eq!(
        push,
        [(vec![protocol::set_velocity(70_000, pushed)], lossy)]
    );
    let reliable = Via::World(Delivery::Reliable);
    assert_eq!(
        stop,
        [(vec![protocol::set_velocity(70_000, [0.0; 3])], reliable)]
    );
}

/// A mob's locomotion state (0x58) goes to each player only when it changed for that player's
/// client, and a steer of [`WorldEvent::MobSteered`] carries no transform.
#[test]
fn a_mobs_locomotion_goes_only_when_it_changed_for_each_player() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    let (mob, at) = (EntityId(70_000), [1.5, 32.0, -0.5]);
    let told = |f: &mut Fixture, event: &WorldEvent, to: u64| {
        let size = f.host.note_told(SessionId(to), event);
        let frames = f
            .host
            .encode(event, SessionId(to), &Default::default(), size);
        let [(frame, via)] = &frames[..] else {
            panic!("{frames:?}");
        };
        assert_eq!(*via, Via::World(Delivery::Reliable));
        frame.clone()
    };
    let moved = |velocity: [f32; 3]| WorldEvent::MobMoved {
        mob,
        position: at,
        yaw: 0.0,
        look: 0.0,
        velocity,
    };
    let (run, stop) = ([0.0, 0.0, 6.8], [0.0; 3]);
    let full = |velocity| protocol::mob_motion(70_000, at, 0.0, 0.0, velocity);
    assert_eq!(told(&mut f, &moved(run), 1), full(run), "its start");
    let mut again = full([0.0, 0.0, 6.0]);
    again.remove(2);
    assert_eq!(
        told(&mut f, &moved([0.0, 0.0, 6.0]), 1),
        again,
        "the same state"
    );
    let steer = WorldEvent::MobSteered {
        mob,
        yaw: 0.1,
        look: 0.1,
        velocity: [0.6, 0.0, 6.7],
    };
    let steered = vec![
        protocol::rotation_local(70_000, 0.1),
        protocol::set_velocity(70_000, [0.6, 0.0, 6.7]),
    ];
    assert_eq!(
        told(&mut f, &steer, 1),
        steered,
        "no transform, the same state"
    );
    assert_eq!(
        told(&mut f, &moved(run), 2),
        full(run),
        "Bob's client never had it"
    );
    assert_eq!(
        told(&mut f, &moved(stop), 1),
        full(stop),
        "its stop changes it"
    );
    let gone = WorldEvent::MobRemoved { mob, position: at };
    told(&mut f, &gone, 1);
    assert_eq!(
        told(&mut f, &moved(stop), 1),
        full(stop),
        "shown again, told again"
    );
}

#[test]
fn loot_cubes_show_fly_go_and_are_noticed_as_the_official_ones() {
    use libretrv_world::LootCube;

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
        data: libretrv_world::ItemData::Plain,
        collects_itself: true,
        at: Position::new(20.5, 33.5, -4.5),
        toss: [7.0, 7.0, 0.0],
        flight: 0.25,
        particles: String::new(),
        sound: String::new(),
    };
    // One frame: the spawn, the toss and the collection.
    let frames = f.host.encode(
        &WorldEvent::LootCollected(cube.clone()),
        SessionId(1),
        &Default::default(),
        None,
    );
    assert_eq!(frames.len(), 1);
    let (messages, via) = &frames[0];
    assert_eq!(*via, Via::World(Delivery::Reliable));
    let at = [20.5, 33.5, -4.5];
    assert_eq!(
        messages,
        &[
            protocol::loot_cube_spawn(&cube, &Default::default()).unwrap(),
            protocol::set_velocity(70_000, cube.toss),
            protocol::loot_cube_collected(70_000, 41, 0.25),
        ]
    );
    // A cube that waits: its spawn and toss alone; its looting later, the collection alone.
    let waiting = LootCube {
        collects_itself: false,
        flight: 0.0,
        ..cube.clone()
    };
    let spawned = f.host.encode(
        &WorldEvent::LootSpawned(waiting.clone()),
        SessionId(1),
        &Default::default(),
        None,
    );
    assert_eq!(
        spawned[0].0,
        [
            protocol::loot_cube_spawn(&waiting, &Default::default()).unwrap(),
            protocol::set_velocity(70_000, cube.toss),
        ]
    );
    // A drop's, its field 7 true and with its sound: the same two, its pick-up later.
    let drop = LootCube {
        sound: "$ZQ".to_owned(),
        ..cube.clone()
    };
    let spawned = f.host.encode(
        &WorldEvent::LootSpawned(drop),
        SessionId(1),
        &Default::default(),
        None,
    );
    assert_eq!(spawned[0].0.len(), 2);
    let form = spawned[0].0[0].field(1).unwrap().value.as_bytes().unwrap();
    assert!(form.windows(3).any(|bytes| bytes == b"$ZQ"));
    // A piece Magic Find raised: its owner's `$MagicFind_Triggered` line, then its cube with the
    // find's particles and sound (f9, f10); another player gets no line.
    let raised = LootCube {
        particles: libretrv_world::drops::MAGIC_FIND_PARTICLES.to_owned(),
        sound: libretrv_world::drops::MAGIC_FIND_SOUND.to_owned(),
        ..waiting.clone()
    };
    let line = WorldEvent::MagicFindTriggered {
        player: EntityId(41),
    };
    let said = f
        .host
        .encode(&line, SessionId(1), &Default::default(), None);
    assert_eq!(said[0].0, [protocol::magic_find_line()]);
    let elsewhere = WorldEvent::MagicFindTriggered {
        player: EntityId(42),
    };
    let none = f
        .host
        .encode(&elsewhere, SessionId(1), &Default::default(), None);
    assert!(none.is_empty());
    let spawned = f.host.encode(
        &WorldEvent::LootSpawned(raised),
        SessionId(1),
        &Default::default(),
        None,
    );
    let form = spawned[0].0[0].field(1).unwrap().value.as_bytes().unwrap();
    let holds = |text: &str| {
        form.windows(text.len())
            .any(|bytes| bytes == text.as_bytes())
    };
    assert!(holds("Particles/item_treasureChest_spawn_01.pkfx") && holds("Play_ui_magic_find"));
    let picked = f.host.encode(
        &WorldEvent::LootPickedUp {
            cube: EntityId(70_000),
            collector: EntityId(41),
            flight: 0.25,
        },
        SessionId(1),
        &Default::default(),
        None,
    );
    assert_eq!(
        picked[0].0,
        [protocol::loot_cube_collected(70_000, 41, 0.25)]
    );
    // The cube goes from its cell; the notice goes to the player's own entity.
    let gone = f.host.encode(
        &WorldEvent::LootGone {
            cube: EntityId(70_000),
            at: cube.at,
        },
        SessionId(1),
        &Default::default(),
        None,
    );
    assert_eq!(gone[0].0, [protocol::object_despawn(70_000, at)]);
    let items = vec![(
        "$prefabs_item_crafting_ore_zq_item_name".to_owned(),
        2,
        false,
    )];
    let noticed = f.host.encode(
        &WorldEvent::LootNoticed {
            items: items.clone(),
        },
        SessionId(1),
        &Default::default(),
        None,
    );
    assert_eq!(noticed[0].0, [protocol::queued_text(41, &items)]);
}

/// A room's props and a totem's quest go out as the world tells them; a wave sets the 209 mask
/// (FACT, the install).
#[test]
fn a_rooms_props_and_a_totems_quest_go_out_as_the_world_tells_them() {
    use libretrv_content::tables::{Prefab, Prefabs, RigidBody, prefab_key};
    use libretrv_world::dungeon_runs::Prop;
    use libretrv_world::skulls::Stage;

    let mut content = (*tables::placeholder()).clone();
    let prefab = Prefab {
        path: prefab_key(content.data.prop_prefab(Prop::Skulls)),
        rigid_body: Some(RigidBody {
            mask: 209,
            group: 8,
            aabb: None,
            capsule: None,
            parts: Vec::new(),
        }),
        ..Prefab::default()
    };
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([prefab]));
    let f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let data = &f.host.registry().content().data;
    let (chest, totem, quest) = (EntityId(90_001), EntityId(90_002), EntityId(90_003));
    let (at, cell) = ([1.5, 32.0, 2.5], [1, 32, 2]);
    let waves = vec![vec!["npc/zq_mob".to_owned()]];
    let running = Stage::Wave {
        index: 0,
        mobs: vec![(EntityId(90_004), false)],
    };
    let spawned = |entity, prop, health, quest| WorldEvent::PropSpawned {
        entity,
        prop,
        position: at,
        yaw: None,
        health,
        quest,
        lock: None,
    };
    let told = [
        spawned(chest, Prop::ShadowChest, 3, None),
        spawned(totem, Prop::Skulls, 0, Some(quest)),
        WorldEvent::QuestShown {
            quest,
            at: cell,
            waves: waves.clone(),
            titan: None,
        },
        WorldEvent::QuestChanged {
            quest,
            totem,
            stage: running.clone(),
        },
    ];
    let looks = Default::default();
    let sent = told.map(|event| f.host.encode(&event, SessionId(1), &looks, None));
    let spawn = |entity: EntityId, prop, health, quest| {
        protocol::prop_spawn(entity.0, data.prop_prefab(prop), prop, at, health, quest)
    };
    let skulls = data.prop_prefab(Prop::Skulls);
    let expected = [
        vec![spawn(chest, Prop::ShadowChest, 3, None)],
        vec![spawn(totem, Prop::Skulls, 0, Some(quest.0))],
        vec![protocol::quest_spawn(quest.0, skulls, cell, &waves, None)],
        protocol::quest_change(quest.0, totem.0, &running, Some(209)),
    ];
    let world = Via::World(Delivery::Reliable);
    assert_eq!(sent, expected.map(|frame| vec![(frame, world)]));
}

/// A Hard vault's Titan Souls come with a member's first `souls_per_week` openings of its floor
/// in a week: three with shadow_tower.yaml's key at 3, the first alone without the key, and again
/// the next week.
#[test]
fn a_vaults_souls_come_with_a_members_first_souls_per_week_openings_of_the_week() {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_world::ItemStack;
    use libretrv_world::locks::VaultKit;
    use libretrv_world::tower::Difficulty;

    // The shipped file without the key, and with it at 3; floor 3's vault at Hard of each.
    const TOWER: &str = include_str!("../../../../../data/shadow_tower.yaml");
    const SOUL: &str = "item/crafting/titansoul";
    let keyed = |line: &&str| line.starts_with("souls_per_week:");
    assert_eq!(TOWER.lines().filter(keyed).count(), 1);
    let absent = TOWER.lines().filter(|line| !keyed(line));
    let absent: String = absent.map(|line| format!("{line}\n")).collect();
    let three = format!("{absent}souls_per_week: 3\n");
    let vault = |text: &str| {
        let data = TowerData::parse(text).unwrap();
        VaultKit::of(&data, 3, Difficulty::Hard).unwrap()
    };
    let (three, absent) = (vault(&three), vault(&absent));
    assert_eq!(three.souls, vec![ItemStack::new(SOUL, 3)]);
    let soul = ItemDef {
        category: "Currency".into(),
        stackable: true,
        name_key: "$titansoul".into(),
        ..ItemDef::new(SOUL)
    };
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let mut content = content.with_items(ItemCatalog::from_items(vec![soul]));
    let names = &mut content.names;
    names.insert(EARNED.into(), "Earned: {0} ({1})".into());
    names.insert("$titansoul".into(), "Titan Soul".into());
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (alices, bobs) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alices, 41);
    let (mut to_bob, _) = f.join(2, bobs, 42);
    let line = protocol::world_line("Earned: Titan Soul (3)");
    // Session `n`'s member through `kit`'s vault: whether it was told the souls, and how many it
    // holds.
    let open = |f: &mut Fixture, to: &mut OutboxReader, n: u64, kit: &VaultKit| {
        drain(to);
        let event = WorldEvent::VaultOpened {
            floor: kit.floor,
            difficulty: kit.difficulty,
            souls: kit.souls.clone(),
            souls_per_week: kit.souls_per_week,
            at: f.spawn,
        };
        let opened = Outgoing {
            to: SessionId(n),
            event,
        };
        let host = &mut f.host;
        host.route_engine(&mut f.store, vec![opened], Instant::now());
        let lined = drain(to).contains(&line);
        let held = f.host.registry().inventory(SessionId(n)).unwrap();
        (lined, held.count_of(SOUL))
    };

    let mut alice = |f: &mut Fixture| open(f, &mut to_alice, 1, &three);
    let mut bob = |f: &mut Fixture| open(f, &mut to_bob, 2, &absent);

    assert_eq!(alice(&mut f), (true, 3));
    assert_eq!(alice(&mut f), (true, 6));
    assert_eq!(alice(&mut f), (true, 9));
    assert_eq!(alice(&mut f), (false, 9), "three a week");
    // The week turned: the store holds the souls given the week before.
    let mut given = Souls::default();
    let week_ago = crate::tower::now_ms() - 7 * 24 * 3_600_000;
    assert!(given.take(3, Difficulty::Hard, week_ago, 3));
    f.host
        .store_extra(&mut f.store, alices, SOULS_KEY, &given)
        .unwrap();
    assert_eq!(alice(&mut f), (true, 12));
    assert_eq!(bob(&mut f), (true, 3));
    assert_eq!(bob(&mut f), (false, 3), "once a week");
}

/// The own 0x272 holds the week's clears with their times (OBSERVED, 103-463 capture).
#[test]
fn the_own_tower_record_holds_the_weeks_clears_with_their_times() {
    use libretrv_entity::{ComponentView, EntityView, Obj, Val};
    use libretrv_world::tower::{Clears, Difficulty};

    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let mut clears = Clears::default();
    clears.record(1, Difficulty::Hard, crate::tower::now_ms());
    f.host
        .store_extra(&mut f.store, alice, CLEARS_KEY, &clears)
        .unwrap();
    // The own entity's 0x272 f0 at the entry of session `n`.
    let record = |f: &mut Fixture, n: u64| {
        let (to_alice, _) = f.join(n, alice, 40 + n);
        let profile = f.host.own_profile(&mut f.store, SessionId(n));
        let ids = OwnIds {
            entity: 40 + n,
            embedded: Vec::new(),
        };
        let players = f.host.entry.players();
        let blob = players.own(&profile.unwrap(), &ids, 7).unwrap();
        let entity = EntityView::parse(&blob).unwrap();
        (to_alice, entity.component(0x272).unwrap().get(0, 0))
    };
    // By (floor set, difficulty, seconds).
    let entries = |entries: &[(i64, i64, f32)]| {
        let entry = |&(set, difficulty, seconds): &(i64, i64, f32)| {
            let entry = Obj::new().with(0, Val::Int(set));
            let entry = entry.with(1, Val::Int(difficulty));
            Val::Obj(entry.with(3, Val::F32(seconds)))
        };
        Some(Val::List(entries.iter().map(entry).collect()))
    };
    let (mut to_alice, first) = record(&mut f, 1);
    assert_eq!(first, entries(&[(0, 0, 0.0), (0, 1, 0.0)]));
    drain(&mut to_alice);
    let event = WorldEvent::FloorCleared {
        floor: 2,
        difficulty: Difficulty::Normal,
        seconds: Some(80.0),
    };
    let cleared = Outgoing {
        to: SessionId(1),
        event,
    };
    let host = &mut f.host;
    host.route_engine(&mut f.store, vec![cleared], Instant::now());
    let after = entries(&[(0, 0, 0.0), (0, 1, 0.0), (1, 0, 80.0)]);
    let told = drain(&mut to_alice);
    assert_eq!(told.len(), 2);
    let event = wire::WorldNetEvent::from_raw(&told[0]).unwrap();
    let params = net_event::parse_params(&event.params.bytes).unwrap();
    let list = Param::List(Vec::new());
    let clear = [Param::Int(1), Param::Int(0), Param::F32(80.0), list];
    let told_clear = (
        event.event_name.as_str(),
        event.entity_id,
        event.event_constant,
    );
    assert_eq!(told_clear, ("OnFloorSetCompleted", 41, Some(313)));
    assert_eq!(params, clear);
    let components = update_components(&told[1]);
    let entity = told[1].field(0).and_then(|field| field.value.as_int());
    assert_eq!((entity, components[0].0), (Some(41), 0x272));
    let shown = ComponentView::parse(0x272, &components[0].1).unwrap();
    assert_eq!(shown.field(0), after);
    f.host.leave(&mut f.store, SessionId(1));
    assert_eq!(record(&mut f, 2).1, after);
}

/// A key mold placed lists its own categories, made up, then the recipe of
/// the tower's Hard key, made up, under the tower's collection name (shadow_tower.yaml's `molds`).
#[test]
fn a_placed_key_mold_lists_the_old_keys_recipes_beside_its_own() {
    use libretrv_content::tables::{
        Category, Recipe, RecipeBook, RecipeItem, Station, StationBook,
    };
    use libretrv_entity::{Obj, UpdateView, Val};

    const MOLD_ITEM: &str = "placeable/crafting/zq_mold";
    let tower = libretrv_world::tower::TowerData::builtin();
    let molds = &tower.molds;
    let hard_key = Recipe {
        id: "recipe_zq_hard_key".into(),
        results: vec![RecipeItem {
            prefab: tower.keys[1].clone(),
            count: 1,
            ..RecipeItem::default()
        }],
        ..Recipe::default()
    };
    let own = vec!["recipe_zq_key".to_owned()];
    let name = "zq".to_owned();
    let station = Station {
        profession: -1,
        categories: vec![Category {
            name,
            recipes: own.clone(),
        }],
        ..Station::default()
    };
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let pair = (MOLD_ITEM.to_owned(), molds.prefabs[0].clone());
    content.objects = libretrv_world::ObjectCatalog::from_pairs([pair]);
    content.stations = StationBook::from_stations([(molds.prefabs[0].clone(), station)]);
    content.recipes = RecipeBook::from_recipes([hard_key]);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    let (cell, hub) = ([f.spawn[0] as i32 + 41, 85, f.spawn[2] as i32], f.hub);
    let host = &mut f.host;
    host.place_object_for_admin(&mut f.store, Actor::server(), hub, MOLD_ITEM, cell, 0)
        .unwrap();
    let spawns = drain(&mut to_alice);
    let spawn = spawns
        .iter()
        .find(|message| reading::parse_object_spawn(message).is_some());
    let overrides = spawn.unwrap().field(1).unwrap().value.as_bytes();
    let overrides = UpdateView::parse_lenient(overrides.unwrap()).unwrap();
    let listed = |name: &str, recipes: &[String]| {
        let recipes = Val::List(recipes.iter().cloned().map(Val::Str).collect());
        let category = Obj::new().with(0, Val::Str(name.into()));
        Val::Obj(category.with(1, recipes).with(2, Val::Bool(false)))
    };
    let hard_key = ["recipe_zq_hard_key".to_owned()];
    let listed = vec![listed("zq", &own), listed(&molds.category, &hard_key)];
    let crafting = overrides.component(0x7a).unwrap();
    assert_eq!(crafting.get(0, 14), Some(Val::List(listed)));
}

#[test]
fn a_held_block_is_chosen_and_the_class_gear_bound() {
    use libretrv_entity::{ComponentView, Val};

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
    use libretrv_entity::ComponentView;
    use libretrv_world::ItemStack;
    use libretrv_world::inventory::Inventory;

    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // A stack into Alice's bag and one into her build bag, as libretrv-world tells of them: Alice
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
    use libretrv_entity::ComponentView;
    use libretrv_world::InventoryRefusal;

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
    // binding of the slot type it touched. (No plain move reaches those slots: a trash does.)
    let class = f
        .host
        .player_profile(&mut f.store, SessionId(1))
        .unwrap()
        .active_class;
    let weapon = usize::try_from(class * 6 + 3).unwrap();
    f.host
        .inventory_request(
            SessionId(1),
            InventoryRequest::Trash {
                container: ContainerKind::Class,
                at: weapon,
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

/// A class bought in the store takes the class page's price with the class, 500 credits or 5,000
/// cubits; a short balance or another currency is refused with nothing taken or given, and a
/// class owned already is answered with nothing taken.
#[test]
fn a_bought_class_takes_its_price_and_a_short_balance_buys_nothing() {
    use crate::world::content::testing::{built, entry};
    use crate::world::content::{Catalog, PlayerBuilder, PurchaseRefusal, StoreData};
    use libretrv_store::Currency;

    // Knights, gunslingers and ice mages; a new player owns the knight alone.
    let content = Arc::new(entry::hub(built::builder_of(&[0, 1, 6]), Some(0)));
    let mut f = Fixture::with_hub_entry(content, Some(0), 900_000);
    let (data, world) = (StoreData::builtin(), f.host.registry().content());
    let catalog = Catalog::load(class_page(), data, world, &PlayerBuilder::synthetic()).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let give = |f: &mut Fixture, currency, amount| {
        let admin = Actor::Admin { uid: 1, pid: 1 };
        f.store
            .wallets()
            .grant(admin, alice, currency, amount)
            .unwrap();
    };
    give(&mut f, Currency::Credits, 499);
    let _ = f.join(1, alice, 41);
    let wallet = |f: &mut Fixture| {
        let wallet = f.store.wallets().get(alice).unwrap();
        (wallet.credits, wallet.cubits)
    };
    let owned = |f: &mut Fixture| f.store.profile().owned_classes(alice).unwrap();
    let buy = |f: &mut Fixture, id: &str, code: &str| {
        let (id, code) = (id.as_bytes(), code.as_bytes());
        f.host.buy_class(&mut f.store, SessionId(1), (id, code))
    };
    const ICE: &str = "PLAYERCLASS_ICESAGE";
    assert_eq!(owned(&mut f), ["knight"]);

    // 499 credits do not buy the ice mage, nor does a currency it has no price in.
    let short = buy(&mut f, ICE, "TWC").err();
    assert_eq!(short, Some(PurchaseRefusal::InsufficientFunds));
    let other = buy(&mut f, ICE, "ZQC").err();
    assert_eq!(other, Some(PurchaseRefusal::InvalidCurrency));
    assert_eq!(
        (wallet(&mut f), owned(&mut f)),
        ((499, 0), vec!["knight".into()])
    );

    // 500 do, in the transaction that grants it; it is active, the wallet's update with it.
    give(&mut f, Currency::Credits, 1);
    let bought = buy(&mut f, ICE, "TWC").unwrap().expect("not owned before");
    let switch = bought.switch.expect("switched to");
    assert_eq!((bought.paid, switch.wire, switch.changed), (500, 6, true));
    assert!(bought.update.is_some());
    // What the grant told, the class owned and the knight still active, is held for the
    // connection to send before the switch's update, which it would otherwise undo.
    let told = bought.told.iter().filter_map(reading::parse_class_update);
    assert_eq!(told.collect::<Vec<_>>(), [(41, 0)]);
    assert_eq!(wallet(&mut f), (0, 0));
    assert_eq!(owned(&mut f), ["icemage", "knight"]);

    // Owned already: nothing taken.
    give(&mut f, Currency::Credits, 500);
    assert!(matches!(buy(&mut f, ICE, "TWC"), Ok(None)));
    assert_eq!(wallet(&mut f), (500, 0));

    // 5,000 cubits buy the gunslinger, the credits left as they were.
    give(&mut f, Currency::Cubits, 5000);
    let bought = buy(&mut f, "PLAYERCLASS_GUNSLINGER", "TWP")
        .unwrap()
        .unwrap();
    assert_eq!(bought.paid, 5000);
    assert_eq!(wallet(&mut f), (500, 0));
    assert_eq!(owned(&mut f), ["gunslinger", "icemage", "knight"]);
    // What no class of the page is is not sold here.
    let none = buy(&mut f, "ZQ_BUNDLE", "TWC").err();
    assert_eq!(none, Some(PurchaseRefusal::ProductNotFound));
}

#[test]
fn a_built_player_alone_gets_fresh_ids_for_its_new_class() {
    use crate::world::content::testing::{built, entry};

    // Nobody is told of the switch, and the switcher's own update still needs new entities.
    let content = Arc::new(entry::hub(built::builder_of(&[0, 6]), None));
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

/// An outbox is bounded in messages and in bytes and closes on what must not be missed, and the
/// ticks in flight are bounded per session.
#[test]
fn an_outbox_is_bounded_and_closes_on_what_must_not_be_missed() {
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
    // Movement is small enough for the message bound to come first; large arrivals and class
    // changes (16 KiB here) meet the byte bound after a few dozen.
    let (outbox, reader) = super::outbox::outbox();
    let large = RawMessage {
        type_id: wire::WorldEntityUpdate::TYPE_ID,
        fields: vec![libretrv_codec::RawField::bytes(1, vec![0; 16 * 1024])],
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
    let gate = TickGate::default();
    let still = update([0.0; 3]);
    let held: Vec<Tick> = (0..TICKS_IN_FLIGHT)
        .map(|_| gate.tick(SessionId(1), &still).unwrap())
        .collect();
    assert!(gate.tick(SessionId(1), &still).is_none());
    drop(held);
    assert!(gate.tick(SessionId(1), &still).is_some());
}

/// Past half an outbox, what follows waits in order; frames join up to the frame budget.
#[test]
fn an_arrival_a_departure_or_a_class_change_past_half_an_outbox_waits_and_cuts_nothing_off() {
    // Alice reads nothing; Bob's movement fills half her outbox, then waits.
    let fill = |f: &mut Fixture, mover: u64| {
        for step in 0..OUTBOX_MESSAGES + 8 {
            let x = (step % 32) as f32;
            f.step(mover, [x, 0.0, 0.5]);
        }
    };
    // Once she reads again, the next tick sends her what waited.
    let read_on = |f: &mut Fixture, to_alice: &mut OutboxReader| {
        assert!(!to_alice.fell_behind().is_cancelled());
        drain(to_alice);
        f.host.think(&mut f.store, Instant::now());
        drain(to_alice)
    };

    // A newcomer's arrival waits: Alice must not miss it.
    let mut f = Fixture::new();
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    fill(&mut f, 2);
    let (_to_carol, _) = f.join(3, carol, 43);
    let told = read_on(&mut f, &mut to_alice);
    let full = wire::WorldPlayerFullData::TYPE_ID;
    assert!(told.iter().any(|m| m.type_id == full), "an arrival");

    // A departure waits: the same.
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    fill(&mut f, 2);
    f.host.leave(&mut f.store, SessionId(2));
    let told = read_on(&mut f, &mut to_alice);
    assert!(told.contains(&protocol::player_removed(42)), "a departure");

    // A class change waits: the same.
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    fill(&mut f, 2);
    f.host.switch_class(&mut f.store, SessionId(2), 7).unwrap();
    let told = read_on(&mut f, &mut to_alice);
    let switched = told.iter().filter_map(reading::parse_class_update);
    assert_eq!(switched.collect::<Vec<_>>(), [(42, 7)], "a class change");
    // Past half of an outbox, what follows waits, and once the client read it arrives joined and
    // in order, a newer move of an entity replacing the one that waited, but no lossy message that
    // is not a move (a cancel).
    let (outbox, mut reader) = outbox();
    let mut lane = Lane::new(outbox);
    let step = |x: f32| {
        (
            protocol::transform_update(42, [x; 3], None, None),
            Delivery::Lossy,
        )
    };
    for x in 0..=OUTBOX_MESSAGES / 2 {
        assert_eq!(lane.send(vec![step(x as f32)]), Pushed::Queued);
    }
    let (gone, left) = (protocol::player_removed(43), protocol::player_removed(44));
    let [first, second] = [1, 2].map(|counter| protocol::cancel_interaction(42, counter));
    let lossy = |message: &RawMessage| (message.clone(), Delivery::Lossy);
    let reliable = |message: &RawMessage| (message.clone(), Delivery::Reliable);
    lane.send(vec![step(1.0), reliable(&gone), lossy(&first)]);
    lane.send(vec![step(2.0), reliable(&left), lossy(&second)]);
    assert_eq!(drain_frames(&mut reader).len(), OUTBOX_MESSAGES / 2 + 1);
    lane.flush();
    let joined = vec![gone, first, step(2.0).0, left, second];
    assert_eq!(drain_frames(&mut reader), [joined]);
    // A lane joins messages in frames up to `build::MAP_FRAME_BYTES`, in order, one larger than
    // that alone.
    let cell = Cell {
        kind: 21,
        data: 0x00FF_0000,
        light: 0,
    };
    // Ten half-full chunks of 2,048 cells each: one change apiece, about 18 KB each.
    let cells = (0..10).flat_map(|chunk| {
        (0..2048).map(move |i| ([chunk * 16 + i % 16, i / 256, i / 16 % 16], cell))
    });
    let changes = build::block_changes(cells);
    assert_eq!(changes.len(), 10);
    let budget = build::MAP_FRAME_BYTES;
    let sizes = changes.iter().map(RawMessage::encoded_len);
    assert!(sizes.into_iter().all(|size| size > 4096 && size < budget));
    let (outbox, mut reader) = map_outbox();
    let mut lane = Lane::new(outbox);
    let reliable = changes.iter().map(|m| (m.clone(), Delivery::Reliable));
    assert_eq!(lane.send(reliable.collect()), Pushed::Queued);
    let framed = drain_frames(&mut reader);
    assert!(framed.len() > 1 && framed.len() < 10, "{}", framed.len());
    assert!(framed.iter().all(|frame| frame_len(frame) <= budget));
    assert_eq!(framed.concat(), changes, "nothing lost or reordered");
}

/// For `server.metrics`, a lane whose client stopped reading counts each lossy message it
/// drops, and a close once, with no drop after it.
#[test]
fn a_lane_counts_each_lossy_message_it_drops_and_a_close_once() {
    let (outbox, _reader) = outbox();
    let mut lane = Lane::new(outbox);
    // 16 KiB updates that no newer one replaces: a few dozen fill the outbox and its lane.
    let large = |delivery| {
        let fields = vec![libretrv_codec::RawField::bytes(1, vec![0; 16 * 1024])];
        let type_id = wire::WorldEntityUpdate::TYPE_ID;
        vec![(RawMessage { type_id, fields }, delivery)]
    };
    let mut waited = 0;
    while lane.send(large(Delivery::Lossy)) == Pushed::Queued {
        waited = lane.occupancy().waiting;
    }
    assert!(waited > 0);
    assert_eq!(lane.take_counts().dropped, waited + 1, "the last one too");
    assert_eq!(lane.occupancy().waiting, 0);
    while lane.send(large(Delivery::Reliable)) == Pushed::Queued {}
    assert_eq!(
        lane.flush(),
        Pushed::Queued,
        "nothing waits after the close"
    );
    let counts = lane.take_counts();
    assert_eq!((counts.dropped, counts.closed), (0, 1));
}

#[test]
fn spawned_mobs_reach_the_world_and_later_arrivals_until_despawned() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (carol, dave) = (f.account("Carol"), f.account("Dave"));
    let mobs = MobCatalog::synthetic();
    let tortoise = mob("tortoise");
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
    let none = libretrv_content::tables::Prefabs::default();
    let without = MobCatalog::of(&none, libretrv_world::data::Data::builtin());
    assert!(matches!(
        without.prefab(tortoise),
        Err(MobRefusal::Missing { .. })
    ));
    f.host.set_mobs(Arc::new(without));
    assert_eq!(
        f.host.spawn_objects(alice, tortoise, 1, ROLE),
        Err(ObjectRefusal::Unspawnable {
            mob: "tortoise".to_owned()
        })
    );
    f.host.set_mobs(Arc::new(MobCatalog::synthetic()));
    assert!(drain(&mut to_alice).is_empty() && drain(&mut to_bob).is_empty());
    assert_eq!(f.host.whereabouts(alice).unwrap().objects, 0);

    // Two tortoises beside Alice, born from their prefab, sent to both players as messages
    // they must not miss; the activations come only when asked for. Their ids are the
    // counter's first after the two players' starter items (the refusals drew none), each
    // ability's after its mob's.
    let first = FIRST_ID + 2 * f.starters();
    let spawned = f.host.spawn_objects(alice, tortoise, 2, ROLE).unwrap();
    assert_eq!(spawned.told, [SessionId(1), SessionId(2)]);
    let at = Position::new(at[0], at[1], at[2]);
    let offsets = &tuning().admin_spawn.offsets;
    let expected: Vec<(u64, [f32; 3])> = [(first, offsets[0]), (first + 2, offsets[1])]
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
    let (position, home, yaw) = mob_place(at, offsets[0]);
    let birth = mobs
        .birth(tortoise, first + 1, position, home, yaw, HUB_TAG)
        .unwrap();
    let shown = &births[0][0];
    assert_eq!(shown.field(1).unwrap().value.as_bytes().unwrap(), &birth);
    assert_eq!(births[0], births[1], "the same births to both");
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
        &MobCatalog::activation(Data::builtin())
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
    // none.
    f.host.leave(&mut f.store, SessionId(1));
    drain(&mut to_bob);
    assert_eq!(f.host.despawn_objects(bob), Ok(2));
    let gone: Vec<u64> = drain(&mut to_bob)
        .iter()
        .map(|message| reading::parse_object_despawn(message).unwrap())
        .collect();
    assert_eq!(gone, [first, first + 2]);
    let (_to_dave, direct) = f.join(4, dave, 44);
    assert!(
        direct
            .iter()
            .all(|message| message.type_id == wire::WorldPlayerFullData::TYPE_ID)
    );
}

/// A full world refuses an admin's spawn as `Full`, with the count it holds (libretrv-world's
/// registry twin checks the bound itself).
#[test]
fn a_full_world_refuses_an_admin_spawn() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let spider = mob("spider");
    let (offsets, max) = (tuning().admin_spawn.offsets.len(), tuning().world.max_mobs);
    while f.host.whereabouts(alice).unwrap().objects + offsets <= max {
        f.host.spawn_objects(alice, spider, 5, ROLE).unwrap();
        drain(&mut to_alice);
    }
    let held = f.host.whereabouts(alice).unwrap().objects;
    assert_eq!(
        f.host.spawn_objects(alice, spider, 5, ROLE),
        Err(ObjectRefusal::Full { held })
    );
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

#[test]
fn a_heal_shows_the_targets_health_to_everyone_and_its_number_of_kind_5_to_its_healer() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    // Made-up values: Alice heals Bob's entity 42 by 59.6 to 640.4.
    let healed = WorldEvent::Healed {
        target: EntityId(42),
        healer: EntityId(41),
        amount: 59.6,
        health_after: 640.4,
    };
    let encode = |to| {
        f.host
            .encode(&healed, SessionId(to), &Default::default(), None)
    };
    let (own, seen) = (encode(1), encode(2));
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].1, Via::World(Delivery::Reliable));
    assert_eq!(names(&own[0].0), ["SetHealthLocal", "QueueCombatText"]);
    assert_eq!(set_health(&own[0].0[0]), Some((42, 640)));
    let text = wire::WorldNetEvent::from_raw(&own[0].0[1]).unwrap();
    assert_eq!(text.entity_id, 41);
    assert_eq!(
        net_event::parse_params(&text.params.bytes).unwrap(),
        [
            Param::Int64(41),
            Param::Int64(42),
            Param::Int64(60),
            Param::Int(5)
        ]
    );
    assert_eq!(seen.len(), 1);
    assert_eq!(names(&seen[0].0), ["SetHealthLocal"]);
}

/// A refresh without its patch goes out as its `ResetActivationTime` alone.
#[test]
fn a_refresh_without_its_patch_goes_out_as_its_rpc_alone() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    // Made-up values: Alice's untold effect 900.
    let refreshed = |patch| WorldEvent::EffectRefreshed {
        holder: EntityId(41),
        effect: EntityId(900),
        map: libretrv_world::effects::EffectMap::F1,
        component: 0x110,
        index: 0x110 / 2,
        source: None,
        start: Instant::now(),
        grown: Vec::new(),
        patch,
    };
    let encode = |patch| {
        f.host
            .encode(&refreshed(patch), SessionId(1), &Default::default(), None)
    };
    let rpc = protocol::effect_refresh_rpc(41, 900, 0x110);
    assert_eq!(encode(false), [(vec![rpc], Via::World(Delivery::Reliable))]);
    assert!(encode(true).is_empty());
}

/// The components of an update's or a spawn's run, each with its fields by section.
fn forms(run: &[u8]) -> Vec<(u64, Vec<(usize, u64)>)> {
    let update = libretrv_entity::UpdateView::parse(run).unwrap();
    let fields = |view: &libretrv_entity::ComponentView<'_>| {
        (0..view.sections().len())
            .flat_map(|section| view.fields(section).into_iter().map(move |f| (section, f)))
            .collect()
    };
    update
        .components()
        .iter()
        .map(|view| (view.wire(), fields(view)))
        .collect()
}

/// A walker's birth, activation and states go out on its brain's component.
#[test]
fn a_walkers_birth_activation_and_states_go_out_on_its_brains_component() {
    use libretrv_entity::{UpdateView, Val};
    use libretrv_world::MobState;
    use libretrv_world::ability_entities::MinionView;
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    // Its one frame's update, as (wire, fields).
    let run = |event: WorldEvent| {
        let frames = f
            .host
            .encode(&event, SessionId(1), &Default::default(), None);
        assert_eq!(frames.len(), 1);
        let bytes = frames[0].0[0].field(1).unwrap().value.as_bytes().unwrap();
        (forms(bytes), bytes.to_vec())
    };
    let wires = |event| -> Vec<u64> { run(event).0.iter().map(|form| form.0).collect() };
    // Made-up values: Alice's walker 900.
    let minion = EntityId(900);
    let born = |brain: &str, start| {
        WorldEvent::MinionSpawned(MinionView {
            entity: minion,
            prefab: "abilities/test/walker".into(),
            skeleton: None,
            armed: false,
            position: [1.5, 33.5, 2.25],
            velocity: [1.0, 4.0, 2.0],
            yaw: Some(0.5),
            owner: EntityId(41),
            team: 1,
            parent: None,
            home: [1, 32, 2],
            brain: brain.into(),
            items: Vec::new(),
            slots: 16,
            stats: None,
            start,
            health: Some(100.0),
            tags: Vec::new(),
        })
    };
    let (chicken, _) = run(born("meleeBasic", Some(Instant::now())));
    assert_eq!(chicken[0], (0x2E, vec![(0, 0), (0, 1), (0, 6)]));
    let order: Vec<u64> = chicken.iter().map(|form| form.0).collect();
    assert_eq!(
        order,
        [0x2E, 0x56, 0x0C, 0x0E, 0x02, 0x50, 0xDE, 0x162, 0x76]
    );
    // A creature's slots hold its abilities, from slot 0, in their order.
    let WorldEvent::MinionSpawned(mut view) = born("meleeBasic", None) else {
        unreachable!()
    };
    view.items = vec![
        (EntityId(901), "abilities/test/cut".into()),
        (EntityId(902), "abilities/test/stomp".into()),
    ];
    let (creature, bytes) = run(WorldEvent::MinionSpawned(view));
    assert_eq!(creature[1].0, 0x16);
    let at = |text: &str| bytes.windows(text.len()).position(|w| w == text.as_bytes());
    assert!(at("abilities/test/cut") < at("abilities/test/stomp"));
    assert!(at("abilities/test/cut").is_some());
    // A phoenix's: 0xDE f1 names 0x25C by its registry index, and its states go on it.
    let (phoenix, bytes) = run(born("minionMelee", None));
    let order: Vec<u64> = phoenix.iter().map(|form| form.0).collect();
    assert_eq!(order, [0x2E, 0x56, 0x0C, 0x0E, 0x02, 0x50, 0xDE, 0x25C]);
    // Its spawner's tags follow 0x0C.
    let WorldEvent::MinionSpawned(mut lootless) = born("minionMelee", None) else {
        unreachable!()
    };
    lootless.tags = vec!["noloot".into()];
    let (tagged, written) = run(WorldEvent::MinionSpawned(lootless));
    assert_eq!((tagged[3].0, &tagged[3].1[..]), (0xD4, &[(0, 1)][..]));
    assert!(written.windows(6).any(|w| w == b"noloot"));
    let host = UpdateView::parse(&bytes).unwrap();
    assert_eq!(host.component(0xDE).unwrap().get(0, 1), Some(Val::Int(302)));
    let activated = |brain: &str| WorldEvent::WalkerActivated {
        minion,
        brain: brain.into(),
    };
    assert_eq!(wires(activated("meleeBasic")), [0x58, 0x26, 0x0E, 0x76]);
    assert_eq!(wires(activated("minionMelee")), [0x58, 0x26, 0x0E, 0x25C]);
    let state = |brain: &str, state| WorldEvent::WalkerState {
        minion,
        brain: brain.into(),
        state,
    };
    let chase = MobState::Chase {
        target: EntityId(950),
    };
    assert_eq!(wires(state("meleeBasic", chase)), [0x56, 0x0E, 0x76]);
    assert_eq!(wires(state("minionMelee", chase)), [0x56, 0x0E, 0x25C]);
    assert_eq!(wires(state("meleeBasic", MobState::Idle)), [0x76]);
    // A phoenix that lost its target idles with no target told.
    assert_eq!(wires(state("minionMelee", MobState::Idle)), [0x56, 0x25C]);
    // One that goes to its owner changes its state alone.
    assert_eq!(wires(state("minionMelee", MobState::Follow)), [0x25C]);
}

#[test]
fn a_minions_birth_its_activation_and_its_growth_go_out_in_the_official_plants_forms() {
    use libretrv_world::ability_entities::{InheritedStats, MinionView};
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    // Made-up values: Alice's turret 900 with its slot's ability 902, two stats of hers.
    let birth = WorldEvent::MinionSpawned(MinionView {
        entity: EntityId(900),
        prefab: "abilities/test/plant".into(),
        skeleton: None,
        armed: false,
        position: [1.5, 32.001, 2.25],
        velocity: [0.0; 3],
        yaw: Some(0.5),
        owner: EntityId(41),
        team: 1,
        parent: None,
        home: [1, 32, 2],
        brain: "turret".into(),
        items: vec![(EntityId(902), "abilities/test/plant_shoot".into())],
        slots: 16,
        stats: Some(InheritedStats {
            values: Box::new([3.0; libretrv_world::stats::STAT_COUNT]),
            listed: vec![1, 25],
            whole: false,
        }),
        start: Some(Instant::now()),
        health: None,
        tags: Vec::new(),
    });
    let encode = |event: &WorldEvent| {
        let mut frames = f
            .host
            .encode(event, SessionId(1), &Default::default(), None);
        assert_eq!(frames.len(), 1);
        let (mut frame, via) = frames.remove(0);
        assert_eq!((frame.len(), via), (1, Via::World(Delivery::Reliable)));
        frame.remove(0)
    };
    // A form-A spawn without fields 6 and 7, its overrides those of the official plants, in their
    // order: 0x2E, the gatling's 0x16, 0x56, 0x0C, 0x0E, 0x50, 0xDE, 0x162 and 0x76.
    let spawn = encode(&birth);
    assert_eq!(spawn.type_id, wire::WorldSpawnEntity::TYPE_ID);
    assert!(spawn.field(6).is_none() && spawn.field(7).is_none());
    let run = spawn.field(1).unwrap().value.as_bytes().unwrap();
    let expected: [(u64, &[(usize, u64)]); 9] = [
        (0x2E, &[(0, 0), (0, 6)]),
        (0x16, &[(0, 0)]),
        (0x56, &[(0, 10), (0, 15), (0, 26)]),
        (0x0C, &[(0, 0), (0, 1)]),
        (0x0E, &[(0, 0)]),
        (0x50, &[(0, 3)]),
        (0xDE, &[(0, 1)]),
        (0x162, &[(0, 5)]),
        (0x76, &[(1, 0)]),
    ];
    let expected: Vec<(u64, Vec<(usize, u64)>)> = expected
        .iter()
        .map(|(wire, fields)| (*wire, fields.to_vec()))
        .collect();
    assert_eq!(forms(run), expected);
    // Its activation: the mobs' without 0x0E.
    let activation = encode(&WorldEvent::MinionActivated {
        minion: EntityId(900),
    });
    let run = activation.field(1).unwrap().value.as_bytes().unwrap();
    let wires: Vec<u64> = forms(run).into_iter().map(|(wire, _)| wire).collect();
    assert_eq!(wires, [0x58, 0x26, 0x76]);
    // A growth: its scale, its capsule's radius and height, its box, in one update.
    let scaled = encode(&WorldEvent::Scaled {
        entity: EntityId(900),
        scale: 0.45,
        capsule: Some([3.0, 6.0]),
        bounds: Some([1.5; 3]),
    });
    let run = scaled.field(1).unwrap().value.as_bytes().unwrap();
    assert_eq!(
        forms(run),
        [
            (0x2E, vec![(0, 4)]),
            (0x0A, vec![(0, 4)]),
            (0x2A, vec![(0, 0)])
        ]
    );
}

/// A creature's birth names its spawner in 0x0C f2, and f1 only off its prefab's team (OBSERVED,
/// the five goldens and hub-world).
#[test]
fn a_creatures_birth_names_its_spawner_in_0x0c_f2_and_its_team_only_off_its_prefab() {
    use crate::world::content::{BIRTH_COMPONENTS, CREATURE_KIND, MobCatalog, plain_view};
    use libretrv_content::tables::{Prefab, Prefabs, prefab_key};
    use libretrv_entity::{UpdateView, Val, wires};
    use libretrv_world::ability_entities::MinionView;
    let (plant, decoy) = ("abilities/test/zq_plant", "abilities/test/zq_decoy");
    let mut content = (*tables::placeholder()).clone();
    let of_team = |path: &str, team| Prefab {
        path: prefab_key(path),
        team: Some(team),
        ..Prefab::default()
    };
    let held = [of_team(plant, 0), of_team(decoy, 1)];
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(held));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    // Its 0x0C's fields with their values, as anyone is told it.
    let team = |f: &Fixture, event: &WorldEvent| -> Vec<(u64, Val)> {
        let frames = f
            .host
            .encode(event, SessionId(1), &Default::default(), None);
        let run = frames[0].0[0].field(1).unwrap().value.as_bytes().unwrap();
        let update = UpdateView::parse(run).unwrap();
        let team = update.component(wires::TEAM).unwrap();
        let fields = team.fields(0).into_iter();
        fields.map(|num| (num, team.field(num).unwrap())).collect()
    };
    let (owner, spawner) = (Val::I64(41), Val::I64(950));
    let minion = |prefab: &str, parent| {
        WorldEvent::MinionSpawned(MinionView {
            entity: EntityId(900),
            prefab: prefab.into(),
            skeleton: None,
            armed: false,
            position: [1.5, 32.001, 2.25],
            velocity: [0.0; 3],
            yaw: None,
            owner: EntityId(41),
            team: 1,
            parent,
            home: [1, 32, 2],
            brain: "immobile".into(),
            items: Vec::new(),
            slots: 0,
            stats: None,
            start: None,
            health: None,
            tags: Vec::new(),
        })
    };
    // A 0x11A's spawn of a prefab of team 0, a client seed's, and a decoy's of its prefab's team.
    let spawned = team(&f, &minion(plant, Some(EntityId(950))));
    assert_eq!(
        spawned,
        [(0, owner.clone()), (1, Val::I64(1)), (2, spawner.clone())]
    );
    let seeded = team(&f, &minion(plant, None));
    assert_eq!(seeded, [(0, owner.clone()), (1, Val::I64(1))]);
    let own_team = team(&f, &minion(decoy, Some(EntityId(41))));
    assert_eq!(own_team, [(0, owner.clone()), (2, owner)]);
    // A zone spawn of a prefab of the mobs' team, then of one of the players' team.
    let (data, tortoise) = (Data::builtin(), mob("tortoise"));
    let mut view = plain_view(data, tortoise, 70_002, [3.5, 32.0, 3.5], [3, 32, 3], 0.0);
    (view.entity, view.owner) = (EntityId(70_001), Some(EntityId(950)));
    let zone = WorldEvent::MobSpawned(view);
    let ours = [(0, spawner.clone()), (2, spawner.clone())];
    assert_eq!(team(&f, &zone), ours);
    let friendly = Prefab {
        path: prefab_key(&data.mob(tortoise).prefab),
        kind: CREATURE_KIND,
        components: BIRTH_COMPONENTS.into(),
        slots: Some(16),
        stats: Some(vec![0.0; 47]),
        team: Some(1),
        ..Prefab::default()
    };
    let catalog = MobCatalog::of(&Prefabs::from_prefabs([friendly]), data);
    f.host.set_mobs(Arc::new(catalog));
    let mobs = Val::I64(protocol::MOB_TEAM);
    assert_eq!(
        team(&f, &zone),
        [(0, spawner.clone()), (1, mobs), (2, spawner)]
    );
}

#[test]
fn a_minion_wears_the_parts_its_owners_skin_hangs_on_its_skeleton() {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_entity::{Change, Patch, UpdateView, Val};
    use libretrv_world::ability_entities::MinionView;
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    // Made-up values: Alice's plant 900 on the flower skeleton the level skin of her class (the
    // adventurer) dresses, as the gatling's prefab hangs no parts of its own on its skeleton.
    let born = |skeleton: &str| {
        WorldEvent::MinionSpawned(MinionView {
            entity: EntityId(900),
            prefab: "abilities/test/plant".into(),
            skeleton: Some(skeleton.to_owned()),
            armed: false,
            position: [1.5, 32.001, 2.25],
            velocity: [0.0; 3],
            yaw: None,
            owner: EntityId(41),
            team: 1,
            parent: None,
            home: [1, 32, 2],
            brain: "immobile".into(),
            items: Vec::new(),
            slots: 0,
            stats: None,
            start: Some(Instant::now()),
            health: None,
            tags: Vec::new(),
        })
    };
    let run = |event: &WorldEvent, to| {
        let frames = f
            .host
            .encode(event, SessionId(to), &Default::default(), None);
        let [(frame, _)] = &frames[..] else {
            panic!("{frames:?}");
        };
        frame[0]
            .field(1)
            .unwrap()
            .value
            .as_bytes()
            .unwrap()
            .to_vec()
    };
    let part = |piece: &str, point: &str| {
        let blueprint = format!("C_P_{SYNTHETIC_MARK}_adventurer_{piece}");
        Val::Obj(
            libretrv_entity::Obj::new()
                .with(0, Val::Str(blueprint))
                .with(1, Val::Str(point.into())),
        )
    };
    let parts = [part("flower_bot", "AP_bot"), part("flower_top", "AP_top")];
    let flower = born(&format!("{SYNTHETIC_MARK}_adventurer_flower.skeleton.gr2"));
    // Its owner and the others see its parts: entries 0 and 1 of the rig's map, and the same
    // parts in 0x178 f1.
    for to in [1, 2] {
        let bytes = run(&flower, to);
        let update = UpdateView::parse(&bytes).unwrap();
        let rig = update.component(0x50).unwrap();
        let Some(Patch { count, entries, .. }) = rig.patch(0, 1) else {
            panic!("no parts in the rig");
        };
        assert_eq!(count, 2);
        let inserted: Vec<(u64, Val)> = entries
            .into_iter()
            .map(|(key, change)| match change {
                Change::Replace(value) => (key, value),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(inserted, [(0, parts[0].clone()), (1, parts[1].clone())]);
        assert_eq!(
            update.component(0x178).unwrap().get(0, 1),
            Some(Val::List(parts.to_vec()))
        );
    }
    // A skeleton the skin does not dress keeps its prefab's parts: nothing of them is sent.
    let bytes = run(&born("zq_bulb.skeleton.gr2"), 1);
    let update = UpdateView::parse(&bytes).unwrap();
    assert_eq!(update.component(0x50).unwrap().fields(0), [3]);
    assert!(update.component(0x178).is_none());
}

#[test]
fn an_armed_minion_carries_its_owners_shown_weapon_at_ap_weapon_in_its_rig_alone() {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_entity::{Change, Patch, UpdateView, Val};
    use libretrv_world::ability_entities::MinionView;
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    // Made-up values: Alice's staff 900 of a bare skeleton no skin dresses, as the Fae
    // Trickster's (0x16E f8 set); her class's first weapon entry is its melee one at `AP_r_prop`.
    let unarmed = MinionView {
        entity: EntityId(900),
        prefab: "abilities/test/staff".into(),
        skeleton: Some("zq_staff.skeleton.gr2".into()),
        armed: false,
        position: [1.5, 32.001, 2.25],
        velocity: [0.0; 3],
        yaw: None,
        owner: EntityId(41),
        team: 1,
        parent: None,
        home: [1, 32, 2],
        brain: "turret".into(),
        items: Vec::new(),
        slots: 0,
        stats: None,
        start: None,
        health: None,
        tags: Vec::new(),
    };
    let armed = MinionView {
        armed: true,
        ..unarmed.clone()
    };
    let run = |view: &MinionView, to| {
        let event = WorldEvent::MinionSpawned(view.clone());
        let frames = f
            .host
            .encode(&event, SessionId(to), &Default::default(), None);
        let [(frame, _)] = &frames[..] else {
            panic!("{frames:?}");
        };
        frame[0]
            .field(1)
            .unwrap()
            .value
            .as_bytes()
            .unwrap()
            .to_vec()
    };
    let weapon = Val::Obj(
        libretrv_entity::Obj::new()
            .with(
                0,
                Val::Str(format!("{SYNTHETIC_MARK}_adventurer_weapon.blueprint")),
            )
            .with(1, Val::Str("AP_weapon".into())),
    );
    // Its owner and the others see one part, her starter weapon's model at `AP_weapon`, in the
    // rig alone.
    for to in [1, 2] {
        let bytes = run(&armed, to);
        let update = UpdateView::parse(&bytes).unwrap();
        let rig = update.component(0x50).unwrap();
        let Some(Patch { count, entries, .. }) = rig.patch(0, 1) else {
            panic!("no parts in the rig");
        };
        assert_eq!(count, 1);
        assert!(matches!(&entries[..], [(0, Change::Replace(part))] if *part == weapon));
        assert!(update.component(0x178).is_none());
    }
    // Unarmed, it keeps its prefab's bare rig: its scale alone.
    let bytes = run(&unarmed, 1);
    let update = UpdateView::parse(&bytes).unwrap();
    assert_eq!(update.component(0x50).unwrap().fields(0), [3]);
    assert!(update.component(0x178).is_none());
}

#[test]
fn a_turrets_target_turn_and_use_go_out_as_the_official_plants_and_its_hit_shows_kind_4_to_its_owner()
 {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    let encode = |event: &WorldEvent, to| {
        let frames = f
            .host
            .encode(event, SessionId(to), &Default::default(), None);
        let [(frame, via)] = &frames[..] else {
            panic!("{frames:?}");
        };
        assert_eq!(*via, Via::World(Delivery::Reliable));
        frame.clone()
    };
    let run = |message: &RawMessage| forms(message.field(1).unwrap().value.as_bytes().unwrap());
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    // Made-up values: Alice's turret 900 takes the mob 950, turns to it and uses its slot 0.
    let (turret, mob) = (EntityId(900), EntityId(950));
    let target = encode(
        &WorldEvent::MinionTargeted {
            minion: turret,
            target: Some(mob),
        },
        1,
    );
    assert_eq!(
        run(&target[0]),
        [(0x56, vec![(0, 8), (0, 18)]), (0x76, vec![(0, 0)])]
    );
    let turn = encode(
        &WorldEvent::MinionTurned {
            minion: turret,
            yaw: 0.5,
        },
        1,
    );
    assert_eq!(names(&turn), ["SetRotationLocal", update.as_str()]);
    assert_eq!(run(&turn[1]), [(0x2E, vec![(0, 6)])]);
    let used = encode(
        &WorldEvent::MinionUsed {
            minion: turret,
            slot: 0,
        },
        1,
    );
    assert_eq!(names(&used), ["UseItemInSlot"]);
    let cooled = encode(
        &WorldEvent::MinionCooled {
            minion: turret,
            path: "abilities/zq/strike".into(),
        },
        1,
    );
    let complete = bytes::Bytes::from_static(b"abilities/zq/strike");
    assert_eq!(
        cooled,
        [protocol::cooldown_complete(turret.0, complete, "", "")]
    );
    // Its bullet's hit: Alice's client gets its number of kind 4 and `OnDamageDealt` on it; Bob's
    // neither.
    let hit = WorldEvent::MobHit {
        mob,
        attacker: turret,
        kind: libretrv_world::HitKind::Shot,
        health_after: 700.0,
        died: false,
        provoked: false,
        amount: 300.4,
        critical: false,
        text: 4,
        yaw: 0.0,
        stopped: None,
        form: libretrv_world::HitForm::Direct,
        owner: Some(EntityId(41)),
        creature: true,
    };
    let (own, seen) = (encode(&hit, 1), encode(&hit, 2));
    let shown = [
        "SetHealthLocal",
        "DamageReceived",
        "QueueCombatText",
        "OnDamageDealt",
        update.as_str(),
    ];
    assert_eq!(names(&own), shown);
    let text = wire::WorldNetEvent::from_raw(&own[2]).unwrap();
    assert_eq!(
        net_event::parse_params(&text.params.bytes).unwrap(),
        [
            Param::Int64(900),
            Param::Int64(950),
            Param::Int64(300),
            Param::Int(4)
        ]
    );
    assert_eq!(
        names(&seen),
        ["SetHealthLocal", "DamageReceived", update.as_str()]
    );
    // A fuse's death has no creature's state to clear (OBSERVED 2 of 2).
    let mut fuse = hit.clone();
    if let WorldEvent::MobHit { died, creature, .. } = &mut fuse {
        (*died, *creature) = (true, false);
    }
    assert_eq!(
        names(&encode(&fuse, 2)),
        ["SetHealthLocal", "DamageReceived", "PlayDyingEffects"]
    );
    // A hit of her minion's effect names Alice herself: its f22 all the same, 3 when critical.
    let kind = |critical| {
        let mut through = hit.clone();
        if let WorldEvent::MobHit {
            attacker,
            critical: crit,
            ..
        } = &mut through
        {
            (*attacker, *crit) = (EntityId(41), critical);
        }
        let own = encode(&through, 1);
        let text = wire::WorldNetEvent::from_raw(&own[2]).unwrap();
        net_event::parse_params(&text.params.bytes)
            .unwrap()
            .into_iter()
            .nth(3)
    };
    assert_eq!(
        (kind(false), kind(true)),
        (Some(Param::Int(4)), Some(Param::Int(3)))
    );
}

/// A fae spawned beside Alice (session 1, entity 41) and where it stands: the world's first
/// entity of its own, so its id is [`FIRST_ID`].
fn fae_beside(f: &mut Fixture, alice: AccountId) -> [f32; 3] {
    let fae = mob("fae");
    f.host.spawn_objects(alice, fae, 1, ROLE).unwrap().entities[0].1
}

#[test]
fn a_chosen_collectable_takes_its_slot_alone_and_is_stored() {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_entity::{Change, ComponentView, Val};

    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let mount = format!("collections/mount/{SYNTHETIC_MARK}_2");
    f.collect(alice, &[(2, mount.clone())]);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // Bob has not earned it: refused.
    assert!(matches!(
        f.host.equip(&mut f.store, SessionId(2), 2, &mount),
        Err(EquipRefusal::Unknown)
    ));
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
    let role = f.host.entry.collectable_role(12).unwrap();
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

/// A collectable taken away empties its bar slot in place, under a fresh id, and is stored, in a
/// world or not; a default cannot be taken away.
#[test]
fn a_collectable_taken_away_empties_its_bar_slot_in_place_and_is_stored() {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_entity::{Change, ComponentView, Val};

    let mut f = Fixture::new();
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let first = format!("collections/mount/{SYNTHETIC_MARK}_1");
    let second = format!("collections/mount/{SYNTHETIC_MARK}_2");
    f.collect(alice, &[(2, second.clone())]);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.host
        .equip(&mut f.store, SessionId(1), 2, &second)
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    // Unknown names, both of a kind, and a removal of a kind without its default.
    let named =
        |f: &Fixture, key: Option<&str>, kind, grant| f.host.collectables_named(key, kind, grant);
    assert!(named(&f, Some("collections/mount/nope"), None, true).is_err());
    assert!(named(&f, Some(&first), Some(5), true).is_err());
    assert_eq!(
        named(&f, None, Some(2), true),
        Ok(vec![(2, first.clone()), (2, second.clone())])
    );
    assert_eq!(
        named(&f, None, Some(2), false),
        Ok(vec![(2, second.clone())])
    );
    assert!(named(&f, Some(&first), None, false).is_err(), "a default");
    let taken = [(2, second.clone())];
    let before = f.host.own_ids(EntityId(41)).embedded;
    let made = (f.host)
        .change_collections(&mut f.store, Actor::server(), alice, &taken, false)
        .unwrap();
    assert_eq!(
        (made.changed.clone(), made.online),
        (vec![second.clone()], true)
    );
    // The mount's slot empties under a fresh id and its slot type is unbound, for both players;
    // Alice's collections no longer list it.
    let after = f.host.own_ids(EntityId(41)).embedded;
    let role = f.host.entry.collectable_role(12).unwrap();
    let renewed: Vec<usize> = (0..before.len())
        .filter(|i| before[*i] != after[*i])
        .collect();
    assert_eq!(renewed, [role]);
    let own = drain_frames(&mut to_alice);
    let components = update_components(&own[0][0]);
    let wires: Vec<u64> = components.iter().map(|(wire, _)| *wire).collect();
    assert_eq!(wires, [0x194, 0x84, 0x1bc]);
    let bar = ComponentView::parse_delta(0x194, &components[0].1).unwrap();
    let [(_, Change::Update(emptied))] = &bar.patch(0, 0).unwrap().entries[..] else {
        panic!("one slot: {:?}", bar.patch(0, 0));
    };
    assert_eq!(emptied, &protocol::empty_slot());
    let equipment = ComponentView::parse_delta(0x84, &components[1].1).unwrap();
    assert_eq!(
        equipment.patch(0, 0).unwrap().entries,
        [(12, Change::Update(Val::Int(-1)))]
    );
    let seen = drain_frames(&mut to_bob);
    assert_eq!(update_components(&seen[0][0]), components[..2]);
    // Taking it away again changes nothing; choosing it is refused; the default is chosen.
    let again = (f.host)
        .change_collections(&mut f.store, Actor::server(), alice, &taken, false)
        .unwrap();
    assert!(again.changed.is_empty());
    assert!(matches!(
        f.host.equip(&mut f.store, SessionId(1), 2, &second),
        Err(EquipRefusal::Unknown)
    ));
    f.host.equip(&mut f.store, SessionId(1), 2, &first).unwrap();
    // A grant gives it back to her collections.
    drain(&mut to_alice);
    let back = (f.host)
        .change_collections(&mut f.store, Actor::server(), alice, &taken, true)
        .unwrap();
    assert_eq!(back.changed, std::slice::from_ref(&second));
    let held = f.host.collections_of(&mut f.store, alice, Some(2)).unwrap();
    let [mounts] = &held.kinds[..] else {
        panic!("one kind: {held:?}");
    };
    let earned = vec![(first.clone(), true), (second.clone(), false)];
    assert_eq!(
        (mounts.owned, mounts.total, &mounts.earned),
        (2, 2, &earned)
    );
    // An account in no world: stored, and its player joins with it.
    let offline = (f.host)
        .change_collections(&mut f.store, Actor::server(), carol, &taken, true)
        .unwrap();
    assert!(!offline.online);
    f.join(3, carol, 43);
    let profile = f.host.player_profile(&mut f.store, SessionId(3)).unwrap();
    assert!(profile.collected.holds(2, &second));
}

/// A first earned collectable fills its kind's empty slot under a fresh id, every other id kept;
/// a ridden mount stays on the bar, owned, until the ride ends, then the slot shows what she owns
/// under a fresh id; a glide from the mount holds its wings so too.
#[test]
fn an_earned_collectable_takes_a_fresh_id_and_a_ride_keeps_its_mount() {
    use crate::world::content::SYNTHETIC_MARK;

    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let first = format!("collections/mount/{SYNTHETIC_MARK}_1");
    let second = format!("collections/mount/{SYNTHETIC_MARK}_2");
    let wings = format!("collections/wings/{SYNTHETIC_MARK}_1");
    f.collect(alice, &[(2, second.clone())]);
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host
        .equip(&mut f.store, SessionId(1), 2, &second)
        .unwrap();
    drain(&mut to_alice);
    let renewed = |was: &[u64], now: &[u64]| -> Vec<usize> {
        (0..was.len()).filter(|i| was[*i] != now[*i]).collect()
    };
    let on_bar = |f: &mut Fixture| -> Vec<String> {
        let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
        let players = f.host.entry.players();
        let shown = players.chosen_on_bar(&profile).into_iter();
        shown.map(|(path, _)| path.to_owned()).collect()
    };
    let before = f.host.own_ids(EntityId(41)).embedded;
    f.collect(alice, &[(7, wings.clone())]);
    let after = f.host.own_ids(EntityId(41)).embedded;
    let role = |slot_type| HubEntry::collectable_role(&f.host.entry, slot_type).unwrap();
    let (mount_role, wings_role) = (role(12), role(13));
    assert_eq!(renewed(&before, &after), [wings_role]);
    assert!(on_bar(&mut f).contains(&wings));
    assert!(!drain(&mut to_alice).is_empty(), "her bar and collections");

    // Riding the mount: taken away, it stays, its id kept; at the ride's end its slot empties,
    // as a removal empties it on foot, the id renewed.
    let riding = |slot| crate::world::actions::Riding {
        slot,
        kind: 0,
        shown: slot,
        joins: true,
    };
    assert!(
        f.host
            .ride(&mut f.store, SessionId(1), riding(Some(12)))
            .is_none()
    );
    let taken = [(2, second.clone())];
    (f.host)
        .change_collections(&mut f.store, Actor::server(), alice, &taken, false)
        .unwrap();
    assert_eq!(f.host.own_ids(EntityId(41)).embedded, after);
    assert!(on_bar(&mut f).contains(&second));
    let dismounted = f.host.ride(&mut f.store, SessionId(1), riding(None));
    assert!(dismounted.is_some(), "the bar's change");
    let done = f.host.own_ids(EntityId(41)).embedded;
    assert_eq!(renewed(&after, &done), [mount_role]);
    let mounts = on_bar(&mut f);
    assert!(
        !mounts
            .iter()
            .any(|path| path.starts_with("collections/mount/"))
    );
    // Her default mount is hers to choose again.
    f.host.equip(&mut f.store, SessionId(1), 2, &first).unwrap();

    // A glide from the mount keeps the mount's slot, and holds the wings it glides on too until
    // it lands.
    f.host.ride(&mut f.store, SessionId(1), riding(Some(12)));
    let glide = crate::world::actions::Riding {
        kind: crate::protocol::WINGS_KIND,
        shown: None,
        ..riding(Some(12))
    };
    f.host.ride(&mut f.store, SessionId(1), glide);
    let taken = [(7, wings.clone())];
    (f.host)
        .change_collections(&mut f.store, Actor::server(), alice, &taken, false)
        .unwrap();
    assert!(on_bar(&mut f).contains(&wings));
    f.host.ride(&mut f.store, SessionId(1), riding(None));
    assert!(!on_bar(&mut f).contains(&wings));
}

/// The first start after store migration 18 makes what the rewards already paid each account's
/// own, and turns the switch on for an admin's account alone, once.
#[test]
fn the_start_after_migration_18_keeps_what_rewards_paid_and_switches_the_admins_on() {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_content::tables::{BadgeGroup, BadgeTable, BadgeTier, Claim, Claims, Collectable};

    let dragon = format!("collections/mount/{SYNTHETIC_MARK}_2");
    let wings = format!("collections/wings/{SYNTHETIC_MARK}_1");
    let claim = |kind, key: &str| Claim {
        collectables: vec![Collectable {
            kind,
            key: key.to_owned(),
        }],
        ..Claim::default()
    };
    let mut content = (*tables::placeholder()).clone();
    content.claims = Claims::from_claims([
        ("badge_zq_dragon".to_owned(), claim(2, &dragon)),
        ("zq_gift".to_owned(), claim(7, &wings)),
    ]);
    let tier = BadgeTier {
        rank: 0,
        rewards: vec!["zq_dragon".into()],
        class: "made-up".into(),
        goal: libretrv_content::tables::Goal::None,
    };
    let group = BadgeGroup {
        id: "zq_dragon_badge".into(),
        tiers: vec![tier],
    };
    let ids = [("zq_dragon".to_owned(), "badge_zq_dragon".to_owned())];
    content.badges = BadgeTable::from_parts(vec![group], ids, []);
    let entry = Arc::new(HubEntry::synthetic(None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    // Alice was paid the dragon's tier, Bob holds a claim of the wings; Carol is the admin's.
    let paid = serde_json::json!({"zq_dragon_badge": 0});
    let marks = [(super::badges::BADGES_KEY, &paid)];
    f.store.profile().set_extras(alice, &marks).unwrap();
    let row = libretrv_store::ClaimRow {
        template: Some("zq_gift".into()),
        ..super::claims::new_row(0)
    };
    f.store.claims().add(bob, &row).unwrap();
    f.host.set_admins([carol]);
    f.host.settle_collections(&mut f.store);
    let collected = |f: &mut Fixture, account| f.host.stored_collected(&mut f.store, account);
    assert!(collected(&mut f, alice).holds(2, &dragon));
    assert!(collected(&mut f, bob).holds(7, &wings));
    let switched = [alice, bob, carol].map(|account| collected(&mut f, account).all);
    assert_eq!(switched, [false, false, true]);
    let audits = f
        .store
        .audit()
        .tail(5, Some("account.collections"))
        .unwrap();
    assert_eq!(audits.len(), 1);
    // Once: the marker is gone, and a later start changes nothing.
    assert!(
        !f.store
            .profile()
            .has_marker(super::collections::MIGRATION_MARKER)
            .unwrap()
    );
    f.host.set_admins([alice]);
    f.host.settle_collections(&mut f.store);
    assert!(!collected(&mut f, alice).all);
}

/// A host whose content has three made-up recipes: two every player knows and one to unlock,
/// spelled in mixed case as the collection spells some ids.
fn recipe_fixture() -> Fixture {
    use libretrv_content::tables::{Recipe, RecipeBook};

    let recipe = |id: &str, needs_unlock| Recipe {
        id: id.to_owned(),
        needs_unlock,
        ..Recipe::default()
    };
    let book = RecipeBook::from_recipes([
        recipe("recipe_zq_a", false),
        recipe("recipe_zq_b", false),
        recipe("recipe_zq_Locked", true),
    ]);
    let players = crate::world::content::PlayerBuilder::synthetic().with_recipes(book.defaults());
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut content = (*tables::placeholder()).clone();
    content.recipes = book;
    Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content))
}

/// The recipe ids in 0x1BC field 1 of `body`, `None` when it leaves the field out.
fn known_recipes(body: &[u8]) -> Option<Vec<String>> {
    use libretrv_entity::{ComponentView, Val};

    let Val::Obj(recipes) = ComponentView::parse(0x1bc, body).unwrap().get(0, 1)? else {
        panic!("field 1 is an object");
    };
    let Some(Val::List(ids)) = recipes.get(0, 0) else {
        panic!("its field 0 is a list: {recipes:?}");
    };
    let id = |id: &Val| match id {
        Val::Str(id) => id.clone(),
        other => panic!("a recipe id: {other:?}"),
    };
    Some(ids.iter().map(id).collect())
}

/// A player knows every default recipe from its entry; an admin's unlock reaches it at once with
/// its whole list, and a later 0x1BC change leaves the list out.
#[test]
fn unlocked_recipes_go_whole_and_only_when_they_change() {
    use crate::world::content::SYNTHETIC_MARK;

    let mut f = recipe_fixture();
    let alice = f.account("Alice");
    f.own_all(alice);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    let defaults = ["recipe_zq_a", "recipe_zq_b"];
    let entry = f.host.entry.collections(&profile).unwrap();
    assert_eq!(known_recipes(&entry).unwrap(), defaults);
    // Named in any case; the registry's spelling is kept.
    let keys = f
        .host
        .recipes_named(Some("recipes/RECIPE_ZQ_LOCKED"))
        .unwrap();
    let made = f
        .host
        .change_recipes(&mut f.store, Actor::server(), alice, &keys, true)
        .unwrap();
    assert_eq!(
        (made.changed, made.online),
        (vec!["recipe_zq_Locked".into()], true)
    );
    let own = drain_frames(&mut to_alice);
    let components = update_components(&own[0][0]);
    assert_eq!(components.len(), 1);
    assert_eq!(
        known_recipes(&components[0].1).unwrap(),
        ["recipe_zq_a", "recipe_zq_b", "recipe_zq_Locked"]
    );
    // A mount chosen: 0x1BC changes without the recipes.
    let mount = format!("collections/mount/{SYNTHETIC_MARK}_2");
    f.host.equip(&mut f.store, SessionId(1), 2, &mount).unwrap();
    let own = drain_frames(&mut to_alice);
    let (wire, collections) = update_components(&own[0][0]).pop().unwrap();
    assert_eq!((wire, known_recipes(&collections)), (0x1bc, None));
    // Locked again: the list goes whole once more.
    f.host
        .change_recipes(&mut f.store, Actor::server(), alice, &keys, false)
        .unwrap();
    let own = drain_frames(&mut to_alice);
    assert_eq!(
        known_recipes(&update_components(&own[0][0])[0].1).unwrap(),
        defaults
    );
}

/// An account in no world finds its unlock at its next entry; a recipe every player knows, or one
/// the registry lacks, cannot be unlocked or locked.
#[test]
fn an_offline_unlock_waits_for_the_entry_and_a_default_is_refused() {
    let mut f = recipe_fixture();
    let bob = f.account("Bob");
    assert!(f.host.recipes_named(Some("recipes/recipe_zq_a")).is_err());
    assert!(
        f.host
            .recipes_named(Some("recipes/recipe_zq_nope"))
            .is_err()
    );
    let every = f.host.recipes_named(None).unwrap();
    assert_eq!(every, ["recipe_zq_Locked"]);
    let made = f
        .host
        .change_recipes(&mut f.store, Actor::server(), bob, &every, true)
        .unwrap();
    assert!(!made.online);
    let held = f.host.recipes_of(&mut f.store, bob);
    assert_eq!((held.known, held.total), (3, 3));
    f.join(2, bob, 42);
    let profile = f.host.player_profile(&mut f.store, SessionId(2)).unwrap();
    assert_eq!(
        known_recipes(&f.host.entry.collections(&profile).unwrap()).unwrap(),
        ["recipe_zq_a", "recipe_zq_b", "recipe_zq_Locked"]
    );
}

const ZQ_ORE: &str = "item/zq_ore";
const ZQ_PORTAL: &str = "placeable/zq_portal";
const ZQ_RING: &str = "item/zq_ring";
const ZQ_LESSON: &str = "item/zq_lesson";

/// A host whose placeholder station is `station`, with made-up recipes: S1's portal craft, a
/// profession ring, and lessons that teach, grant or give.
fn crafting_fixture(station: libretrv_content::tables::Station) -> Fixture {
    crafting_fixture_with(station, Vec::new())
}

/// [`crafting_fixture`] with the recipes `more` too.
fn crafting_fixture_with(
    station: libretrv_content::tables::Station,
    more: Vec<libretrv_content::tables::Recipe>,
) -> Fixture {
    let content = crafting_content(station, more);
    Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content))
}

/// The world content of [`crafting_fixture_with`], its Loot Collector book of one table.
fn crafting_content(
    station: libretrv_content::tables::Station,
    more: Vec<libretrv_content::tables::Recipe>,
) -> libretrv_world::WorldContent {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_content::tables::{
        Claim, Claims, Collectable, DeconstructBook, ItemCatalog, ItemDef, MasteryTable,
        ProfessionTier, Professions, Recipe, RecipeBook, RecipeItem, StationBook, collection_type,
        recipe_item_type,
    };

    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let row = |prefab: &str, count| RecipeItem {
        prefab: prefab.into(),
        count,
        kind: recipe_item_type::PREFAB,
        ..RecipeItem::default()
    };
    let recipe = |id: &str, input, result, seconds| Recipe {
        id: id.into(),
        inputs: vec![row(ZQ_ORE, input)],
        results: vec![row(result, 1)],
        seconds,
        needs_station: true,
        batch_max: 999,
        ..Recipe::default()
    };
    let grant = |id: &str, result| Recipe {
        results: vec![result],
        ..recipe(id, 1, ZQ_RING, 0.0)
    };
    let collectable = |kind, key: String| RecipeItem {
        collectable: Collectable { kind, key },
        kind: recipe_item_type::COLLECTABLE,
        ..RecipeItem::default()
    };
    let lesson = ItemDef {
        teaches: vec!["recipe_zq_lamp".into()],
        ..item(ZQ_LESSON, "Items")
    };
    let items = ItemCatalog::from_items(vec![
        item(ZQ_ORE, "Crafting"),
        item(ZQ_PORTAL, "Building"),
        item(ZQ_RING, "Items"),
        lesson,
    ]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    content.recipes = RecipeBook::from_recipes([
        recipe("recipe_zq_Portal", 15, ZQ_PORTAL, 3.0),
        recipe("recipe_zq_ring", 2, ZQ_RING, 0.0),
        Recipe {
            needs_unlock: true,
            ..recipe("recipe_zq_lamp", 1, ZQ_RING, 0.0)
        },
        grant(
            "recipe_zq_teach",
            collectable(collection_type::RECIPE, "recipe_zq_lamp".into()),
        ),
        grant(
            "recipe_zq_mount",
            collectable(
                collection_type::MOUNT,
                format!("collections/mount/{SYNTHETIC_MARK}_2"),
            ),
        ),
        Recipe {
            results: vec![
                row(ZQ_RING, 1),
                collectable(collection_type::FISH, "zq_fish".into()),
            ],
            ..recipe("recipe_zq_fish", 1, ZQ_RING, 0.0)
        },
        grant(
            "recipe_zq_mage",
            RecipeItem {
                claim: "crafting_class_zq".into(),
                kind: recipe_item_type::CLAIM,
                ..RecipeItem::default()
            },
        ),
        grant(
            "recipe_zq_cart",
            RecipeItem {
                claim: "crafting_cart_zq".into(),
                kind: recipe_item_type::CLAIM,
                ..RecipeItem::default()
            },
        ),
    ]);
    let recipes = content.recipes.iter().cloned().chain(more);
    content.recipes = RecipeBook::from_recipes(recipes);
    let mage = Claim {
        grants: vec!["PLAYERCLASS_ICESAGE".into()],
        ..Claim::default()
    };
    let cart = Claim {
        collectables: vec![Collectable {
            kind: collection_type::CART,
            key: format!("collections/magrider/{SYNTHETIC_MARK}_2"),
        }],
        ..Claim::default()
    };
    content.claims = Claims::from_claims([
        ("crafting_class_zq".to_owned(), mage),
        ("crafting_cart_zq".to_owned(), cart),
    ]);
    content.mastery = MasteryTable {
        deltas: vec![0, 0, 25],
        level_rewards: vec![Vec::new(); 3],
        points: BTreeMap::from([(2, 2)]),
        ..MasteryTable::default()
    };
    content.stations = StationBook::from_stations([(STATION.to_owned(), station)]);
    let kind = libretrv_content::tables::upgrade_station::DECONSTRUCTOR;
    content.deconstruct = DeconstructBook::default().with_table(-1, kind, "zq", Vec::new());
    let mut tiers = vec![Vec::new(); 7];
    tiers[1] = vec![ProfessionTier {
        recipes: vec!["recipe_zq_ring".into()],
        ..ProfessionTier::default()
    }];
    content.professions = Professions::from_tiers(tiers);
    content
}

/// Alice (session 1) and Bob (2) beside the placeholder station an admin placed, which Alice holds
/// `ore` of the made-up ore beside; the station's entity id, both outboxes drained.
fn at_station(f: &mut Fixture, ore: u32) -> (u64, OutboxReader, OutboxReader) {
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    let cell = [f.spawn[0] as i32 + 41, 85, f.spawn[2] as i32];
    let hub = f.hub;
    f.host
        .place_object_for_admin(&mut f.store, Actor::server(), hub, STATION_ITEM, cell, 0)
        .unwrap();
    let station = objects_in(&drain(&mut to_alice)).0[0].entity;
    let stack = [libretrv_world::ItemStack::new(ZQ_ORE, ore)];
    f.host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    (station, to_alice, to_bob)
}

/// The fields 0x7A's delta sets in an update's last component, which must be 0x7A.
fn crafting_fields(update: &RawMessage) -> Vec<(u64, libretrv_entity::Val)> {
    let (wire, body) = update_components(update).pop().unwrap();
    assert_eq!(wire, 0x7a);
    let delta = libretrv_entity::ComponentView::parse_delta(0x7a, &body).unwrap();
    let fields = delta.fields(0);
    fields
        .into_iter()
        .map(|num| (num, delta.get(0, num).unwrap()))
        .collect()
}

/// The live events at an entry are the captured ones brought up to it: on 2026-12-05 the week's
/// Chaos Chest is the Chaos Crafter's next item, after the weeks the captures show, and its recipe
/// crafts then, not the week before.
#[test]
fn the_weeks_chaos_chest_is_live_and_its_recipe_crafts() {
    use crate::world::content::live_events_testing::{body, event, lists, null};
    use crate::world::content::{CHAOS_CRAFTER, EventSchedule};
    use libretrv_content::tables::{Category, Recipe, RecipeItem, Station, StationBook};

    const WEEK: i64 = 7 * 86_400_000;
    // Tuesdays 11:00 UTC: S1's week (2026-10-20), and 2026-12-01.
    const CAPTURED: i64 = 1_792_494_000_000;
    const DEC_1: i64 = CAPTURED + 6 * WEEK;
    let goldfish = "chaos_chest_pet_zq_goldfish";
    let recipe = Recipe {
        id: "recipe_zq_goldfish".into(),
        inputs: vec![RecipeItem {
            prefab: ZQ_ORE.into(),
            count: 1,
            ..RecipeItem::default()
        }],
        results: vec![RecipeItem {
            prefab: ZQ_RING.into(),
            count: 1,
            ..RecipeItem::default()
        }],
        needs_station: true,
        batch_max: 1,
        event: goldfish.into(),
        ..Recipe::default()
    };
    let bench = Station {
        profession: -1,
        categories: vec![Category {
            name: "zq".into(),
            recipes: vec![recipe.id.clone()],
        }],
        ..Station::default()
    };
    let mut f = crafting_fixture_with(bench.clone(), vec![recipe]);
    let poop = "chaos_chest_pet_zq_poop";
    let week = || event("ChaosChest", poop, [CAPTURED, CAPTURED + WEEK], "zq/poop");
    let captured = body(vec![null(), week()], vec![week()], Vec::new());
    let stations = StationBook::from_stations([(CHAOS_CRAFTER.to_owned(), bench)]);
    let recipes = &f.host.registry.content().recipes;
    let schedule = EventSchedule::new(&captured, recipes, &stations).unwrap();
    f.host.set_live_events(Some(Arc::new(schedule)));
    let (station, _to_alice, _) = at_station(&mut f, 1);
    let held = |f: &Fixture| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        (inventory.count_of(ZQ_ORE), inventory.count_of(ZQ_RING))
    };
    let start = Instant::now();
    let craft = |f: &mut Fixture, wall: i64| {
        f.host.registry.set_wall_clock(start, wall);
        f.host.begin_craft(
            &mut f.store,
            SessionId(1),
            "recipe_zq_goldfish",
            1,
            station as i64,
            start,
        );
        f.host
            .think(&mut f.store, start + Duration::from_millis(40));
        f.host.live_events_body(start).map(|body| lists(&body))
    };

    // Friday 2026-11-20: the capture's last week, its item not yet out.
    let lists = craft(&mut f, DEC_1 - 2 * WEEK + 3 * 86_400_000).unwrap();
    let carpet = (
        "chaos_chest_mount_carpet_ace".to_owned(),
        DEC_1 - 2 * WEEK,
        DEC_1 - WEEK,
    );
    assert_eq!(lists[1], [carpet]);
    assert_eq!(held(&f), (1, 0), "refused: its event never ran");

    // Saturday 2026-12-05: the Chaos Crafter's first item, after the Megacore's week.
    let lists = craft(&mut f, DEC_1 + 4 * 86_400_000 + 3_600_000).unwrap();
    let live = (goldfish.to_owned(), DEC_1, DEC_1 + WEEK);
    assert_eq!(lists[1], std::slice::from_ref(&live), "the events on");
    assert_eq!(lists[0], [(String::new(), 0, 0), live], "the Welcome slots");
    let past: Vec<(&str, i64)> = lists[2]
        .iter()
        .map(|(id, at, _)| (id.as_str(), *at))
        .collect();
    let megacore = "chaos_chest_lootbox_chaos_megacore";
    let ran = [poop, megacore, "chaos_chest_mount_blastflower_bell"];
    let ran = ran.into_iter().chain([
        "chaos_chest_pet_caterpillar_duck",
        "chaos_chest_mount_carpet_ace",
        megacore,
    ]);
    let weeks = (0..).map(|week| CAPTURED + week * WEEK);
    assert_eq!(
        past,
        ran.zip(weeks).collect::<Vec<_>>(),
        "the weeks that ran"
    );
    assert_eq!(held(&f), (0, 1), "made: its event is on");
}

/// A craft starts at the next tick and ends with its notice, as S1's portal craft did.
#[test]
fn a_craft_starts_at_the_next_tick_and_ends_with_its_notice() {
    use libretrv_entity::Val;

    let bench = libretrv_content::tables::Station {
        profession: -1,
        categories: vec![libretrv_content::tables::Category {
            name: "zq".into(),
            recipes: vec!["recipe_zq_portal".into()],
        }],
        ..libretrv_content::tables::Station::default()
    };
    let mut f = crafting_fixture(bench);
    let (station, mut to_alice, mut to_bob) = at_station(&mut f, 15);
    let held = |f: &Fixture| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        (inventory.count_of(ZQ_ORE), inventory.count_of(ZQ_PORTAL))
    };
    let ms = Duration::from_millis;
    let start = Instant::now();
    f.host.begin_craft(
        &mut f.store,
        SessionId(1),
        "RECIPE_ZQ_PORTAL",
        1,
        station as i64,
        start,
    );
    assert!(drain(&mut to_alice).is_empty(), "nothing before the tick");
    f.host.think(&mut f.store, start + ms(40));
    let own = drain_frames(&mut to_alice);
    assert_eq!(own.len(), 1);
    assert_eq!(
        crafting_fields(&own[0][0]),
        [
            (3, Val::Str("recipe_zq_Portal".into())),
            (6, Val::Bool(true)),
            (7, Val::Int(0)),
            (8, Val::Int(0)),
        ]
    );
    f.host.think(&mut f.store, start + ms(2_000));
    assert!(drain(&mut to_alice).is_empty());
    assert_eq!(held(&f), (15, 0), "an item takes its ore when it is made");
    f.host.think(&mut f.store, start + ms(3_040));
    let own = drain_frames(&mut to_alice);
    assert_eq!(own.len(), 1);
    let notice = wire::WorldLocNotification::from_raw(&own[0][0]).unwrap();
    assert_eq!(
        (notice.key.as_str(), notice.unknown_3),
        ("$Crafting_Complete", Some(-65_536))
    );
    let mut wires: Vec<u64> = update_components(&own[0][1]).iter().map(|c| c.0).collect();
    assert_eq!(wires.pop(), Some(0x7a));
    wires.sort_unstable();
    assert_eq!(
        wires,
        [0x120, 0x192],
        "the ore's and the portal's containers"
    );
    assert_eq!(
        crafting_fields(&own[0][1]),
        [(6, Val::Bool(false)), (7, Val::Int(-1)), (8, Val::Int(1))]
    );
    assert_eq!(held(&f), (0, 1));
    assert!(drain(&mut to_bob).is_empty(), "the others see nothing");

    // Two more from 5 s: the first made 3 s later, then the interrupt; the second's ore stays.
    let stack = [libretrv_world::ItemStack::new(ZQ_ORE, 30)];
    let alice = f.host.members[&SessionId(1)].account;
    f.host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    drain(&mut to_alice);
    f.host.begin_craft(
        &mut f.store,
        SessionId(1),
        "recipe_zq_portal",
        2,
        station as i64,
        start + ms(5_000),
    );
    f.host.think(&mut f.store, start + ms(5_040));
    f.host.think(&mut f.store, start + ms(8_040));
    let own = drain_frames(&mut to_alice);
    assert_eq!(
        (own.len(), own[1].len()),
        (2, 1),
        "no notice before the end"
    );
    assert_eq!(
        crafting_fields(&own[1][0]),
        [(7, Val::Int(0)), (8, Val::Int(1))]
    );
    f.host
        .interrupt_craft(&mut f.store, SessionId(1), start + ms(9_000));
    let own = drain_frames(&mut to_alice);
    assert_eq!((own.len(), own[0].len()), (1, 1));
    assert_eq!(
        crafting_fields(&own[0][0]),
        [(6, Val::Bool(false)), (7, Val::Int(-1)), (8, Val::Int(1))]
    );
    assert_eq!(held(&f), (15, 2));

    f.host.refuse_featured(SessionId(1));
    let own = drain(&mut to_alice);
    assert_eq!(crafting_fields(&own[0]), [(17, Val::Str(String::new()))]);
}

/// A station's interaction is left to its window, and a profession skill is kept.
#[test]
fn a_station_is_left_to_its_window_and_a_profession_skill_is_kept() {
    use libretrv_entity::Val;

    let ring_bench = libretrv_content::tables::Station {
        profession: 1,
        ..libretrv_content::tables::Station::default()
    };
    let mut f = crafting_fixture(ring_bench);
    let (station, mut to_alice, mut to_bob) = at_station(&mut f, 6);
    let cell = [f.spawn[0] as i32 + 43, 85, f.spawn[2] as i32];
    let (hub, plant) = (f.hub, tables::PLACEHOLDER_OBJECTS[1].0);
    f.host
        .place_object_for_admin(&mut f.store, Actor::server(), hub, plant, cell, 0)
        .unwrap();
    let plant = objects_in(&drain(&mut to_alice)).0[0].entity;
    drain(&mut to_bob);
    let cancelled =
        |messages: Vec<RawMessage>| names(&messages).contains(&"CancelInteractionRPC".into());
    f.host
        .world_interaction(&mut f.store, SessionId(1), station as i64, 7);
    assert!(!cancelled(drain(&mut to_alice)) && !cancelled(drain(&mut to_bob)));
    f.host
        .world_interaction(&mut f.store, SessionId(1), plant as i64, 8);
    assert!(cancelled(drain(&mut to_alice)) && cancelled(drain(&mut to_bob)));

    // Three rings of no time: all made at the first tick, each +1 to profession 1.
    let start = Instant::now();
    f.host.begin_craft(
        &mut f.store,
        SessionId(1),
        "recipe_zq_ring",
        3,
        station as i64,
        start,
    );
    f.host.think(&mut f.store, start);
    let own = drain_frames(&mut to_alice);
    assert_eq!(own.len(), 1, "the start and the end, in one frame");
    let skills = Val::List([0, 3, 0, 0, 0, 0, 0].map(Val::Int).to_vec());
    assert_eq!(
        crafting_fields(own[0].last().unwrap()),
        [
            (6, Val::Bool(false)),
            (7, Val::Int(-1)),
            (8, Val::Int(3)),
            (13, skills.clone()),
        ]
    );
    let alice = f.host.members[&SessionId(1)].account;
    f.host.leave(&mut f.store, SessionId(1));
    f.join(3, alice, 43);
    let profile = f.host.player_profile(&mut f.store, SessionId(3)).unwrap();
    let ids = OwnIds {
        entity: 43,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
    assert_eq!(entity.component(0x7a).unwrap().get(0, 13), Some(skills));
}

/// A forge's interaction is left to its window, and a Ring Polisher's is cancelled.
#[test]
fn a_forge_is_left_to_its_window_and_a_ring_polisher_is_cancelled() {
    use libretrv_content::tables::upgrade_station::{
        CHAOS_FORGE, COMPOST_DECONSTRUCTOR, DECONSTRUCTOR, UPGRADE_TREE,
    };
    use libretrv_content::tables::{DeconstructBook, Station, UpgradeStation};

    for (kind, yields, cancelled) in [
        (CHAOS_FORGE, true, false),
        (DECONSTRUCTOR, true, false),
        (COMPOST_DECONSTRUCTOR, true, false),
        (DECONSTRUCTOR, false, true),
        (UPGRADE_TREE, true, true),
    ] {
        let upgrades = UpgradeStation {
            kind,
            ..UpgradeStation::default()
        };
        let station = Station {
            upgrades: Some(upgrades),
            ..Station::default()
        };
        let mut content = crafting_content(station, Vec::new());
        if !yields {
            content.deconstruct = DeconstructBook::default();
        }
        let content = Arc::new(content);
        let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content);
        let (station, mut to_alice, mut to_bob) = at_station(&mut f, 1);
        f.host
            .world_interaction(&mut f.store, SessionId(1), station as i64, 7);
        let cancel = protocol::cancel_interaction(41, 7);
        let told = |to: &mut OutboxReader| drain(to).contains(&cancel);
        let both = (told(&mut to_alice), told(&mut to_bob));
        assert_eq!(both, (cancelled, cancelled), "{kind} {yields}");
    }
}

/// A bench listing `recipes`.
fn bench(recipes: &[&str]) -> libretrv_content::tables::Station {
    libretrv_content::tables::Station {
        profession: -1,
        categories: vec![libretrv_content::tables::Category {
            name: "zq".into(),
            recipes: recipes.iter().map(|id| (*id).to_owned()).collect(),
        }],
        ..libretrv_content::tables::Station::default()
    }
}

/// 0x7A field 18 with the history of reset kind `kind`: `crafts` counted, its reset at `next`.
fn history(kind: u64, next: i64, crafts: &[(&str, i64)]) -> libretrv_entity::Val {
    use libretrv_entity::{Obj, Val};
    let keys = crafts
        .iter()
        .map(|(id, _)| Val::Str((*id).into()))
        .collect();
    let counts: Vec<Val> = crafts.iter().map(|(_, count)| Val::Int(*count)).collect();
    let entry = Obj::new()
        .with(0, Val::List(keys))
        .with(1, Val::List(counts.clone()))
        .with(2, Val::Obj(Obj::new().with(0, Val::I64(next))))
        .with(3, Val::List(counts));
    Val::Obj(Obj::new().with(kind - 1, Val::Obj(entry)))
}

/// A weekly recipe takes more with each craft, and its history is kept and reset on Monday.
#[test]
fn a_weekly_recipe_takes_more_with_each_craft_and_its_history_is_kept() {
    use libretrv_content::tables::{Recipe, RecipeItem, recipe_item_type, repeat_increase_type};
    use libretrv_entity::Val;

    let row = |prefab: &str, count, op, factor| RecipeItem {
        prefab: prefab.into(),
        count,
        kind: recipe_item_type::PREFAB,
        op,
        factor,
        ..RecipeItem::default()
    };
    let weekly = Recipe {
        id: "recipe_zq_Weekly".into(),
        inputs: vec![row(ZQ_ORE, 2, repeat_increase_type::SUM, 3.0)],
        results: vec![row(ZQ_RING, 1, 0, 0.0)],
        needs_station: true,
        reset: 2,
        batch_max: 999,
        ..Recipe::default()
    };
    let mut f = crafting_fixture_with(bench(&["recipe_zq_weekly"]), vec![weekly]);
    // Wednesday 2026-11-04 12:00 UTC: the week resets on Monday the 9th at 11:00.
    const MONDAY: i64 = 1_794_222_000_000;
    let start = Instant::now();
    f.host.registry.set_wall_clock(start, 1_793_793_600_000);
    let (station, mut to_alice, _) = at_station(&mut f, 7);

    let held = |f: &Fixture| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        (inventory.count_of(ZQ_ORE), inventory.count_of(ZQ_RING))
    };
    let craft = |f: &mut Fixture, at| {
        let (station, at) = (station as i64, start + Duration::from_millis(at));
        f.host.begin_craft(
            &mut f.store,
            SessionId(1),
            "recipe_zq_weekly",
            3,
            station,
            at,
        );
        f.host.think(&mut f.store, at);
    };
    for (n, at, ore) in [(1, 100, 5), (2, 200, 0)] {
        craft(&mut f, at);
        let own = drain_frames(&mut to_alice);
        assert_eq!(own.len(), 1, "the start and the end, in one frame");
        let week = history(2, MONDAY, &[("recipe_zq_Weekly", n)]);
        assert_eq!(
            crafting_fields(own[0].last().unwrap()),
            [
                (6, Val::Bool(false)),
                (7, Val::Int(-1)),
                (8, Val::Int(1)),
                (18, week),
            ]
        );
        assert_eq!(held(&f), (ore, n as u64));
    }
    craft(&mut f, 300);
    assert!(drain(&mut to_alice).is_empty(), "8 ore needed, none held");

    let alice = f.host.members[&SessionId(1)].account;
    f.host.leave(&mut f.store, SessionId(1));
    let (mut to_alice, _) = f.join(3, alice, 43);
    let profile = f.host.player_profile(&mut f.store, SessionId(3)).unwrap();
    let ids = OwnIds {
        entity: 43,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
    let Some(Val::Obj(kept)) = entity.component(0x7a).unwrap().get(0, 18) else {
        panic!("0x7A field 18 at the entry");
    };
    let (Val::Obj(week), Val::Obj(day)) = (
        history(2, MONDAY, &[("recipe_zq_Weekly", 2)]),
        history(1, 0, &[]),
    ) else {
        unreachable!()
    };
    assert_eq!(
        (kept.get(0, 1), kept.get(0, 0)),
        (week.get(0, 1), day.get(0, 0))
    );
    assert!(kept.get(0, 7).is_some(), "all eight entries");

    // Monday 11:00 passes: the week's history goes out renewed, empty.
    drain(&mut to_alice);
    let monday = start + Duration::from_millis(400);
    f.host.registry.set_wall_clock(monday, MONDAY);
    f.host.think(&mut f.store, monday);
    let own = drain(&mut to_alice);
    let reset = own
        .iter()
        .find(|m| update_components(m).last().is_some_and(|c| c.0 == 0x7a));
    let next_week = history(2, MONDAY + 7 * 86_400_000, &[]);
    assert_eq!(crafting_fields(reset.unwrap()), [(18, next_week)]);
}

/// A lesson given to Alice (session 1), and its item id.
fn give_lesson(f: &mut Fixture) -> i64 {
    let alice = f.host.members[&SessionId(1)].account;
    let stack = [libretrv_world::ItemStack::new(ZQ_LESSON, 1)];
    f.host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let (.., slot) = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == ZQ_LESSON)
        .unwrap();
    slot.item.id.0 as i64
}

/// A recipe item teaches its recipe, and a second of a known one stays.
#[test]
fn a_recipe_item_teaches_its_recipe_and_a_known_one_stays() {
    let mut f = crafting_fixture(bench(&["recipe_zq_lamp"]));
    let (station, mut to_alice, _) = at_station(&mut f, 1);
    let held = |f: &Fixture, prefab| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        inventory.count_of(prefab)
    };
    let lamp = |f: &mut Fixture, at| {
        let station = station as i64;
        f.host
            .begin_craft(&mut f.store, SessionId(1), "recipe_zq_lamp", 1, station, at);
        f.host.think(&mut f.store, at);
    };
    let start = Instant::now();
    lamp(&mut f, start);
    assert_eq!(held(&f, ZQ_RING), 0, "not known yet");
    let item = give_lesson(&mut f);
    drain(&mut to_alice);
    f.host.consume_item(&mut f.store, SessionId(1), item);
    let own = drain(&mut to_alice);
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    assert_eq!(
        names(&own)[..4],
        ["ReceiveItemRPC", &update, &update, "GrantExperience"]
    );
    let reply = wire::WorldNetEvent::from_raw(&own[0]).unwrap();
    let params = net_event::parse_params(&reply.params.bytes).unwrap();
    let consumed = [
        Param::Int64(item),
        Param::text("OnConsumed"),
        Param::Int(223),
    ];
    let in_bag = Some(203);
    assert_eq!(
        (&params[..3], reply.event_constant),
        (&consumed[..], in_bag)
    );
    assert_eq!(update_components(&own[1])[0].0, 0x196, "the emptied slot");
    let collections = update_components(&own[2]).pop().unwrap().1;
    assert_eq!(known_recipes(&collections).unwrap(), ["recipe_zq_lamp"]);
    assert_eq!(held(&f, ZQ_LESSON), 0);
    lamp(&mut f, start + Duration::from_secs(1));
    assert_eq!(held(&f, ZQ_RING), 1, "known now");

    let item = give_lesson(&mut f);
    drain(&mut to_alice);
    f.host.consume_item(&mut f.store, SessionId(1), item);
    let own = drain(&mut to_alice);
    let fail = wire::RecipeUnlockFail::from_raw(&own[0]).unwrap();
    let recipe = fail.unknown_1.as_ref().map(|key| key.expose().as_str());
    assert_eq!(
        (own.len(), fail.unknown_0, recipe),
        (1, Some(false), Some("recipe_zq_lamp"))
    );
    assert_eq!(held(&f, ZQ_LESSON), 1);
}

/// A used recipe stash and a used Club Card are stored with what they pay for in one commit: with
/// no flush after the use, the store holds the recipe and no stash, the club and no card; a club
/// whose name is taken keeps the card, in the bag and in the store.
#[test]
fn a_recipe_stash_and_a_club_card_write_with_what_they_pay_for_in_one_commit() {
    use libretrv_content::tables::{ClubType, ItemCatalog, ItemDef, RandomUnlock, collection_type};
    use libretrv_store::{NewClub, RECIPE_COLLECTION};

    const STASH: &str = "item/unlocker/zq_stash";
    const CARD: &str = "item/zq_clubcard";
    let content = crafting_content(bench(&[]), Vec::new());
    let stash = ItemDef {
        category: "Items".into(),
        random_unlock: Some(RandomUnlock {
            groups: vec!["Zq Lamps".into()],
            kinds: vec![collection_type::RECIPE],
        }),
        ..ItemDef::new(STASH)
    };
    let card = ItemDef {
        category: "Items".into(),
        club_card: Some(ClubType::World),
        ..ItemDef::new(CARD)
    };
    let items: Vec<ItemDef> = content
        .items
        .items
        .iter()
        .cloned()
        .chain([stash, card])
        .collect();
    let mut content = content.with_items(ItemCatalog::from_items(items));
    content.recipes = (content.recipes.clone()).with_group("Zq Lamps", ["recipe_zq_lamp".into()]);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (_rx, _) = f.join(1, alice, 42);
    let give = |f: &mut Fixture, prefab: &str| {
        let stack = [libretrv_world::ItemStack::new(prefab, 1)];
        (f.host)
            .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
            .unwrap();
        f.host.flush_all(&mut f.store).unwrap();
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        let held = inventory
            .items()
            .find(|(.., slot)| slot.item.prefab == prefab);
        held.unwrap().2.item.id.0 as i64
    };
    let stored = |f: &mut Fixture, prefab: &str| {
        let rows = f.store.items().load(alice).unwrap();
        rows.iter().filter(|row| row.prefab == prefab).count()
    };

    let item = give(&mut f, STASH);
    f.host.consume_item(&mut f.store, SessionId(1), item);
    let known = f.store.profile().collection_keys(alice, RECIPE_COLLECTION);
    assert_eq!(known.unwrap(), ["recipe_zq_lamp"]);
    assert_eq!(
        stored(&mut f, STASH),
        0,
        "the stash's take went with the recipe"
    );

    let new = |name: &str| NewClub {
        name: name.into(),
        kind: 0,
        creator: alice,
        primary: true,
        position: 0,
        joined_at: 1_000,
        template: 1,
    };
    let item = give(&mut f, CARD);
    let made = f
        .host
        .create_with_club_card(&mut f.store, alice, item, &new("Zq Crew"));
    assert!(matches!(made, CardTake::Made(_)));
    assert_eq!(f.store.clubs().list().unwrap().len(), 1);
    assert_eq!(
        stored(&mut f, CARD),
        0,
        "the card's take went with the club"
    );

    let item = give(&mut f, CARD);
    let taken = f
        .host
        .create_with_club_card(&mut f.store, alice, item, &new("zq crew"));
    assert!(matches!(taken, CardTake::NameTaken));
    assert_eq!(f.store.clubs().list().unwrap().len(), 1);
    assert_eq!(stored(&mut f, CARD), 1, "a refused club keeps its card");
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(CARD), 1);
}

/// A crafted recipe, class or collectable is granted once, and one no player may own (a fish key
/// no fish prefab has) never; a real fish joins at the Loot Collector
/// (`a_fish_at_the_loot_collector_pays_its_ver1_rule_joins_the_collection_and_pays_mastery_once`).
#[test]
fn a_crafted_recipe_class_or_collectable_is_granted_once() {
    use crate::world::content::SYNTHETIC_MARK;

    let recipes = [
        "recipe_zq_teach",
        "recipe_zq_mage",
        "recipe_zq_mount",
        "recipe_zq_cart",
        "recipe_zq_fish",
    ];
    let mut f = crafting_fixture(bench(&recipes));
    let (station, mut to_alice, _) = at_station(&mut f, 5);
    let alice = f.host.members[&SessionId(1)].account;
    let mount = format!("collections/mount/{SYNTHETIC_MARK}_2");
    drain(&mut to_alice);
    let start = Instant::now();
    let mut craft = |f: &mut Fixture, recipe, seconds| {
        let at = start + Duration::from_secs(seconds);
        f.host
            .begin_craft(&mut f.store, SessionId(1), recipe, 1, station as i64, at);
        f.host.think(&mut f.store, at);
        drain_frames(&mut to_alice)
    };
    let own = craft(&mut f, "recipe_zq_teach", 0);
    let collections = update_components(&own[0][0]).pop().unwrap().1;
    assert_eq!(known_recipes(&collections).unwrap(), ["recipe_zq_lamp"]);
    assert!(craft(&mut f, "recipe_zq_teach", 1).is_empty(), "known");

    let own = craft(&mut f, "recipe_zq_mage", 2);
    let wires: Vec<u64> = update_components(&own[0][0]).iter().map(|c| c.0).collect();
    assert_eq!(
        wires,
        [0x14, 0xa6],
        "the class progression, the ice mage owned, and its product in the store's"
    );
    let owned = f.store.profile().owned_classes(alice).unwrap();
    assert!(owned.iter().any(|class| class == "icemage"));
    assert!(craft(&mut f, "recipe_zq_mage", 3).is_empty(), "owned");

    let own = craft(&mut f, "recipe_zq_mount", 4);
    let wires: Vec<u64> = update_components(&own[0][0]).iter().map(|c| c.0).collect();
    assert_eq!(wires, [0x1bc], "the collections, the mount earned");
    assert!(
        f.host
            .stored_collected(&mut f.store, alice)
            .holds(2, &mount)
    );
    assert!(craft(&mut f, "recipe_zq_mount", 5).is_empty(), "owned");
    // A claim's collectable too.
    let own = craft(&mut f, "recipe_zq_cart", 6);
    let wires: Vec<u64> = update_components(&own[0][0]).iter().map(|c| c.0).collect();
    assert_eq!(wires, [0x1bc], "the collections, the magrider earned");
    assert!(craft(&mut f, "recipe_zq_cart", 7).is_empty(), "owned");
    assert!(
        craft(&mut f, "recipe_zq_fish", 8).is_empty(),
        "no such fish"
    );
    let ore = f
        .host
        .registry
        .inventory(SessionId(1))
        .unwrap()
        .count_of(ZQ_ORE);
    assert_eq!(ore, 1, "the five refused took nothing");
}

/// An unlocker used from the bag, a store product's unlocker and a claim each make their
/// collectables the account's own, with what they bring, once; kept after a rejoin.
#[test]
fn an_unlocker_a_product_and_a_claim_each_give_their_collectables_once() {
    use crate::world::content::{
        Catalog, Claiming, Cost, PlayerBuilder, PurchaseRefusal, SYNTHETIC_MARK, StoreData,
    };
    use libretrv_content::tables::{
        Claim, Claims, Collectable, ItemCatalog, ItemDef, StoreItem, collection_type,
    };

    const MOUNT_ITEM: &str = "item/mount/zq_mount";
    const UNLOCKER: &str = "item/unlocker/zq_wings";
    // A product of wings, sold as its unlocker alone; a product of what every player owns
    // would give nothing.
    const STORE: &str = "
class_page: {credits: 500, cubits: 5000, order: reversed, src: made up}
boxes: []
products:
  - {home: UNLOCKS, id: ZQ_WINGS, grants: {12: collections/wings/zqsynthetic_1}, src: made up}
  - {tab: MORE, id: ZQ_WINGS_UNLOCKER, items: {item/unlocker/zq_wings: 1}, credits: 9, src: made up}
collectables: {tab: STYLE, tables: {}, observed: {}}
new: []
";
    let made = |dir: &str| format!("collections/{dir}/{SYNTHETIC_MARK}_2");
    let (mount, wings) = (
        made("mount"),
        format!("collections/wings/{SYNTHETIC_MARK}_1"),
    );
    let costume = format!("{SYNTHETIC_MARK}_knight_costume");
    let blade = format!("{SYNTHETIC_MARK}_blade.blueprint");
    let item = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let mount_item = ItemDef {
        unlocks: vec![Collectable {
            kind: collection_type::MOUNT,
            key: mount.clone(),
        }],
        ..item(MOUNT_ITEM)
    };
    let unlocker = ItemDef {
        store_item: Some(StoreItem::Unlocker {
            category: "UNLOCKS".into(),
            product: "ZQ_WINGS".into(),
        }),
        ..item(UNLOCKER)
    };
    let gift = Claim {
        collectables: vec![
            Collectable {
                kind: collection_type::SKIN,
                key: costume.clone(),
            },
            Collectable {
                kind: collection_type::CART,
                key: made("magrider"),
            },
        ],
        ..Claim::default()
    };
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let mut content = content.with_items(ItemCatalog::from_items(vec![mount_item, unlocker]));
    content.claims = Claims::from_claims([("zq_gift".to_owned(), gift)]);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let data = StoreData::parse(STORE).unwrap();
    let content = Arc::clone(f.host.registry().content());
    let catalog = Catalog::load(classes, &data, &content, &PlayerBuilder::synthetic()).unwrap();
    assert!(
        catalog.product("ZQ_WINGS_UNLOCKER").is_some(),
        "its unlocker has a use"
    );
    f.host.set_catalog(Arc::new(catalog.clone()));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let stack = [
        libretrv_world::ItemStack::new(MOUNT_ITEM, 2),
        libretrv_world::ItemStack::new(UNLOCKER, 2),
    ];
    f.host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    let held = |f: &Fixture, prefab: &str| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        let found = inventory
            .items()
            .find(|(.., slot)| slot.item.prefab == prefab);
        found.map(|(.., slot)| (slot.item.id.0 as i64, slot.count))
    };
    let owns =
        |f: &Fixture, kind, key: &str| f.host.members[&SessionId(1)].collected.holds(kind, key);
    drain(&mut to_alice);

    // The mount's item: used up for the mount, OnConsumed, the slot, then 0x1BC in one frame.
    let (id, _) = held(&f, MOUNT_ITEM).unwrap();
    f.host.consume_item(&mut f.store, SessionId(1), id);
    let own = drain_frames(&mut to_alice);
    assert_eq!(names(&own[0]), ["ReceiveItemRPC"]);
    let updates = own.iter().flatten();
    let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
    let wires: Vec<u64> = updates.flat_map(update_components).map(|c| c.0).collect();
    assert!(
        wires.contains(&0x196) && wires.contains(&0x1bc),
        "{wires:?}"
    );
    assert!(owns(&f, collection_type::MOUNT, &mount));
    assert_eq!(held(&f, MOUNT_ITEM).map(|(_, n)| n), Some(1));
    // The second stays, and nothing answers.
    f.host.consume_item(&mut f.store, SessionId(1), id);
    assert!(drain(&mut to_alice).is_empty());
    assert_eq!(held(&f, MOUNT_ITEM).map(|(_, n)| n), Some(1));

    // The unlocker gives its product's wings once; the second is refused, the item kept.
    let (id, _) = held(&f, UNLOCKER).unwrap();
    assert!(
        f.host
            .grant_from_item(&mut f.store, SessionId(1), id, None)
            .is_some()
    );
    assert!(owns(&f, collection_type::WINGS, &wings));
    assert!(
        f.host
            .grant_from_item(&mut f.store, SessionId(1), id, None)
            .is_none()
    );
    assert_eq!(held(&f, UNLOCKER).map(|(_, n)| n), Some(1));
    let product = catalog.product("ZQ_WINGS").unwrap();
    let refused = f
        .host
        .grant_product(&mut f.store, alice, product, Cost::Claim);
    assert_eq!(refused.err(), Some(PurchaseRefusal::AlreadyOwn));

    // A claim of a costume pays it and the style it brings, and a magrider.
    let claimed = catalog.claimed(
        &f.host.registry().content().claims,
        &["zq_gift".into()],
        Claiming::Items,
    );
    f.host
        .grant_product(&mut f.store, alice, &claimed, Cost::Claim)
        .unwrap();
    assert!(owns(&f, collection_type::SKIN, &costume));
    assert!(owns(&f, collection_type::EQUIPMENT_APPEARANCE, &blade));
    assert!(owns(&f, collection_type::CART, &made("magrider")));

    // All of it is the account's after a rejoin.
    f.host.leave(&mut f.store, SessionId(1));
    let _ = f.join(1, alice, 41);
    let kept = [
        (collection_type::MOUNT, &mount),
        (collection_type::WINGS, &wings),
        (collection_type::EQUIPMENT_APPEARANCE, &blade),
    ];
    assert!(kept.iter().all(|(kind, key)| owns(&f, *kind, key)));
}

/// The parameters of each mastery grant among `messages` (a class's experience has one).
fn mastery_granted(messages: &[RawMessage]) -> Vec<Vec<crate::world::net_event::Param>> {
    use crate::world::net_event::parse_params;
    let events = messages
        .iter()
        .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok());
    let grants = events.filter(|e| e.event_name == "GrantExperience");
    let params = grants.map(|e| parse_params(&e.params.bytes).unwrap());
    params.filter(|params| params.len() == 4).collect()
}

/// The parameters of a mastery grant of the track's points of `source` (once `multiplier`), told
/// with `detail` and `name`.
fn mastery_grant(
    table: &libretrv_content::tables::MasteryTable,
    (source, multiplier): (i64, i64),
    detail: i64,
    name: &str,
) -> Vec<crate::world::net_event::Param> {
    use crate::world::net_event::Param;
    vec![
        Param::Int(i64::from(table.points[&source]) * multiplier),
        Param::Int(source),
        Param::Int(detail),
        Param::text(name.as_bytes().to_vec()),
    ]
}

/// A mount used from the bag and a Helmet style the Loot Collector takes pay the files' mastery,
/// each told with its source on 0x1C4; the mount an admin grants pays none.
#[test]
fn collectables_earned_in_play_pay_their_mastery_with_their_source_and_an_admins_none() {
    use crate::world::content::{PlayerBuilder, SYNTHETIC_MARK, Style};
    use libretrv_content::tables::{Appearance, Collectable, ItemCatalog, ItemDef, MasteryTable};
    use libretrv_content::tables::{Material, Multipliers, Station, UpgradeStation, YieldRule};
    use libretrv_content::tables::{appearance_type, collection_type, item_type, upgrade_station};
    use libretrv_world::inventory::global_slot;

    const MOUNT_ITEM: &str = "item/mount/zq_mount";
    const HAT: &str = "item/equipment/zq_helm";
    let mount = format!("collections/mount/{SYNTHETIC_MARK}_2");
    let helm = format!("{SYNTHETIC_MARK}_helm.blueprint");
    let collector = Station {
        profession: -1,
        upgrades: Some(UpgradeStation {
            kind: upgrade_station::DECONSTRUCTOR,
            offers: Vec::new(),
        }),
        ..Station::default()
    };
    let mut content = crafting_content(collector, Vec::new());
    let mount_item = ItemDef {
        unlocks: vec![Collectable {
            kind: collection_type::MOUNT,
            key: mount.clone(),
        }],
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(MOUNT_ITEM)
    };
    let hat = ItemDef {
        item_type: item_type::HAT,
        blueprint: Some(helm.clone()),
        tags: vec![libretrv_world::deconstruct::UNLOCKED_TAG.into()],
        category: "Items".into(),
        ..ItemDef::new(HAT)
    };
    let items = content.items.items.iter().cloned().chain([mount_item, hat]);
    let items = ItemCatalog::from_items(items.collect());
    content = content.with_items(items);
    let rule = YieldRule {
        fixed: vec![Material {
            prefab: ZQ_ORE.into(),
            count: 1,
        }],
        ..YieldRule::default()
    };
    let kind = upgrade_station::DECONSTRUCTOR;
    content.deconstruct = (content.deconstruct).with_table(item_type::HAT, kind, "hat", vec![rule]);
    // The sources EquipmentAppearanceHelmet's and Mount's points (FACT, the 103-457 track), the
    // mount in a ×2 group.
    content.mastery = MasteryTable {
        deltas: vec![0, 0, 1_000],
        level_rewards: vec![Vec::new(); 3],
        points: BTreeMap::from([(1, 10), (3, 50)]),
        ..MasteryTable::default()
    };
    content.multipliers = Multipliers::from_rows([(collection_type::MOUNT, mount.as_str(), 2.0)]);
    let wanted = [
        mastery_grant(&content.mastery, (3, 2), collection_type::MOUNT, &mount),
        mastery_grant(
            &content.mastery,
            (1, 1),
            collection_type::EQUIPMENT_APPEARANCE,
            &helm,
        ),
    ];
    let style = Style {
        appearance: Appearance {
            blueprint: helm,
            name_key: String::new(),
            description_key: String::new(),
            appearance_type: appearance_type::HELMET,
            tags: Vec::new(),
            prefab: String::new(),
        },
        item_type: item_type::HAT,
        group: String::new(),
    };
    let players = PlayerBuilder::synthetic();
    let looks = players.looks().clone().with_style(style);
    let entry = Arc::new(HubEntry::synthetic_with(players.with_looks(looks), None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let (station, mut to_alice, mut to_bob) = at_station(&mut f, 1);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let stack = [
        libretrv_world::ItemStack::new(MOUNT_ITEM, 1),
        libretrv_world::ItemStack::new(HAT, 1),
    ];
    f.host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    let held = |f: &Fixture, prefab: &str| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        let mut items = inventory.items();
        let (kind, at, slot) = items.find(|(.., slot)| slot.item.prefab == prefab).unwrap();
        (slot.item.id.0 as i64, global_slot(kind, at).unwrap())
    };
    let granted = |messages: Vec<RawMessage>| mastery_granted(&messages);
    drain(&mut to_alice);

    let (mount_item, _) = held(&f, MOUNT_ITEM);
    f.host.consume_item(&mut f.store, SessionId(1), mount_item);
    assert_eq!(granted(drain(&mut to_alice)), wanted[..1]);

    f.host
        .change_collections(
            &mut f.store,
            Actor::server(),
            bob,
            &[(2, mount.clone())],
            true,
        )
        .unwrap();
    assert!(f.host.members[&SessionId(2)].collected.holds(2, &mount));
    assert!(
        granted(drain(&mut to_bob)).is_empty(),
        "an admin's grant pays none"
    );

    let (_, slot) = held(&f, HAT);
    let request = Deconstruct {
        operation: Operation::Collect,
        items: vec![(slot, 1)],
        station: station as i64,
    };
    f.host
        .deconstruct(&mut f.store, SessionId(1), &request)
        .unwrap();
    assert_eq!(granted(drain(&mut to_alice)), wanted[1..]);
}

/// A dropped piece is its look all the way (the owner's report of 2026-12-05: the pick-up line,
/// the bag and the Collections each named another item). Rolled over a loot prefab of its type,
/// its cube and its bag slot carry it whole with an empty path and the look's model and name, as
/// the official server sent every dropped piece; its pick-up line names the look, and the Loot
/// Collector collects the look's style, not the prefab's.
#[test]
fn a_dropped_piece_is_its_look_on_the_ground_in_the_line_in_the_bag_and_in_the_collection() {
    use crate::world::content::{PlayerBuilder, Style};
    use libretrv_content::tables::upgrade_station::DECONSTRUCTOR;
    use libretrv_content::tables::{Appearance, Equip, Gear, ItemCatalog, ItemDef, Material};
    use libretrv_content::tables::{Station, UpgradeStation, YieldRule, appearance_type};
    use libretrv_content::tables::{collection_type, item_rarity, item_type, slot_type};
    use libretrv_entity::{Change, ComponentView, EmbeddedEntity, EntityView, UpdateView, Val};
    use libretrv_world::drops::LookFrom;
    use libretrv_world::inventory::{ContainerKind, global_slot};

    const PIECE: &str = "equipment/zq_loot_hat";
    let collector = Station {
        profession: -1,
        upgrades: Some(UpgradeStation {
            kind: DECONSTRUCTOR,
            offers: Vec::new(),
        }),
        ..Station::default()
    };
    let mut content = crafting_content(collector, Vec::new());
    // A loot prefab of the hat type with its own name and model, and a style of the Legendary
    // group the pieces it carries wear.
    let hat = ItemDef {
        category: "Equipment".into(),
        name_key: "$prefabs_loot_zq_hat_name".into(),
        blueprint: Some("zq_prefab.blueprint".into()),
        item_type: item_type::HAT,
        equip: Some(Equip {
            slot_type: slot_type::HAT,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        ..ItemDef::new(PIECE)
    };
    let appearance = |blueprint: &str, name: &str| Appearance {
        blueprint: blueprint.into(),
        name_key: name.into(),
        description_key: String::new(),
        appearance_type: appearance_type::HAT,
        tags: Vec::new(),
        prefab: String::new(),
    };
    let look = appearance("zq_look.blueprint", "$zq_look_name");
    let items = content.items.items.iter().cloned().chain([hat]).collect();
    content = content.with_items(ItemCatalog::from_items(items));
    let legendary = [("Legendary".to_owned(), vec![look.clone()])].into();
    content.style_groups = [(item_type::HAT, legendary)].into();
    let rule = YieldRule {
        fixed: vec![Material {
            prefab: ZQ_ORE.into(),
            count: 1,
        }],
        ..YieldRule::default()
    };
    content.deconstruct =
        (content.deconstruct).with_table(item_type::HAT, DECONSTRUCTOR, "hat", vec![rule]);
    let content = Arc::new(content);
    // Both models are styles players may own.
    let style = |appearance| Style {
        appearance,
        item_type: item_type::HAT,
        group: String::new(),
    };
    let players = PlayerBuilder::synthetic();
    let looks = players.looks().clone().with_style(style(look.clone()));
    let looks = looks.with_style(style(appearance("zq_prefab.blueprint", "")));
    let entry = Arc::new(HubEntry::synthetic_with(players.with_looks(looks), None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::clone(&content));
    let (station, mut to_alice, _) = at_station(&mut f, 1);

    // What a whole item shows: its path, model and name.
    let shows = |item: &EmbeddedEntity| {
        let body = |wire| {
            &item
                .components
                .iter()
                .find(|(at, _)| *at == wire)
                .unwrap()
                .1
        };
        let core = libretrv_content::binfab::parse_sections(body(0x00));
        let path = core.sections[0]
            .get(0)
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        let text = |wire, field| match ComponentView::parse(wire, body(wire))
            .unwrap()
            .get(0, field)
        {
            Some(Val::Str(text)) => text,
            other => panic!("{wire:#x} f{field}: {other:?}"),
        };
        (path.unwrap(), text(0x4a, 0), text(0x62, 1))
    };
    let looked = (String::new(), look.blueprint.clone(), look.name_key.clone());

    // The roll: a Legendary hat drawn outside any biome, in its rarity's style.
    let def = content.items.get(PIECE).unwrap();
    let from = LookFrom::Fell {
        drawn: item_rarity::LEGENDARY,
        biome: None,
    };
    let piece = libretrv_world::drops::piece(&content, def, (item_rarity::LEGENDARY, 0), from, 1);
    let piece = piece.unwrap();
    assert_eq!(piece.data.look(), Some(&look));
    // It falls at Alice's feet and waits: its cube carries it whole.
    let at = [f.spawn[0] + 40.0, f.spawn[1], f.spawn[2]];
    let drop = libretrv_world::LootDrop {
        owner: SessionId(1),
        at: libretrv_world::Position::new(at[0], at[1], at[2]),
        items: vec![piece],
    };
    let now = Instant::now();
    let dropped = f.host.registry.drop_loot(f.hub, drop, now).unwrap();
    f.host.route(dropped.events, None);
    let told = drain(&mut to_alice);
    let spawn = told
        .iter()
        .find(|m| m.type_id == wire::WorldSpawnEntity::TYPE_ID)
        .unwrap();
    let cube =
        EntityView::parse_lenient(spawn.field(1).unwrap().value.as_bytes().unwrap()).unwrap();
    let Some(Val::Entity(inside)) = cube.component(0x00).unwrap().get(1, 6) else {
        panic!("not a cube of a whole item");
    };
    assert_eq!(shows(&inside), looked, "the cube");

    // Looted, it lands in the bag whole, and the line a moment later names the look.
    let later = now + Data::builtin().tuning().loot.pickup_after + Duration::from_millis(10);
    assert_eq!(f.host.loot(SessionId(1), 0, later), 1);
    let bag = protocol::container_wire(ContainerKind::Adventure);
    let slots = drain(&mut to_alice).into_iter().filter_map(|m| {
        let run = m.field(1)?.value.as_bytes()?.to_vec();
        let update = UpdateView::parse(&run).ok()?;
        Some(update.component(bag)?.patch(0, 0)?.entries)
    });
    let held = slots.flatten().find_map(|(_, change)| match change {
        Change::Update(Val::Obj(slot)) => match slot.get(0, 0) {
            Some(Val::Entity(item)) => Some(item.clone()),
            _ => None,
        },
        _ => None,
    });
    assert_eq!(
        shows(&held.expect("no whole item in the bag")),
        looked,
        "the bag"
    );
    let noticed = later + Data::builtin().tuning().loot.notice_after + Duration::from_millis(10);
    f.host.think(&mut f.store, noticed);
    let line = protocol::queued_text(41, &[(look.name_key.clone(), 1, false)]);
    assert!(
        drain(&mut to_alice).contains(&line),
        "no line naming the look"
    );

    // At the Loot Collector it gives the look's style.
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let (kind, at, _) = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == PIECE)
        .unwrap();
    let request = Deconstruct {
        operation: Operation::Collect,
        items: vec![(global_slot(kind, at).unwrap(), 1)],
        station: station as i64,
    };
    f.host
        .deconstruct(&mut f.store, SessionId(1), &request)
        .unwrap();
    let collected = &f.host.members[&SessionId(1)].collected;
    let owns = |key| collected.holds(collection_type::EQUIPMENT_APPEARANCE, key);
    assert!(owns("zq_look.blueprint") && !owns("zq_prefab.blueprint"));
}

/// A fish at the Loot Collector pays its `_ver1` rule (and a trophy's warp seeds), joins the Fish
/// collection, 0x1BC field 13, and pays the Fish source's mastery the first time its species comes;
/// an admin's fish is a fresh one, and the radiant shardine pays its Radiant Shard.
#[test]
fn a_fish_at_the_loot_collector_pays_its_ver1_rule_joins_the_collection_and_pays_mastery_once() {
    use crate::world::content::PlayerBuilder;
    use libretrv_content::tables::{Fish, ItemCatalog, ItemDef, MasteryTable, Material};
    use libretrv_content::tables::{Station, UpgradeStation, YieldRule};
    use libretrv_content::tables::{collection_type, item_type, upgrade_station};
    use libretrv_entity::{ComponentView, Val};
    use libretrv_world::inventory::{FishData, ItemData, global_slot};

    const COMMON: &str = "item/fish/water/common_01";
    const UNCOMMON: &str = "item/fish/water/uncommon_bottle";
    // Its rules pay Radiant Shards.
    const SHARDINE: &str = "item/fish/water/uncommon_radiantshardine";
    const PASTE: &str = "item/crafting/fish_paste_common";
    const PASTE_UNCOMMON: &str = "item/crafting/fish_paste_uncommon";
    const SEEDS: &str = "item/crafting/warpseed";
    const SHARD: &str = "item/crafting/radiantshard";
    let collector = Station {
        profession: -1,
        upgrades: Some(UpgradeStation {
            kind: upgrade_station::DECONSTRUCTOR,
            offers: Vec::new(),
        }),
        ..Station::default()
    };
    let mut content = crafting_content(collector, Vec::new());
    let fish = |path: &str, rarity, tag: &str| ItemDef {
        category: "Items".into(),
        item_type: item_type::FISH,
        rarity,
        tags: vec![tag.into()],
        components: vec![0x26e],
        stackable: true,
        ..ItemDef::new(path)
    };
    let material = |path: &str| ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let defs = [
        fish(COMMON, 0, "common_01"),
        fish(UNCOMMON, 1, "uncommonfish"),
        fish(SHARDINE, 1, "radiantfish"),
        material(PASTE),
        material(PASTE_UNCOMMON),
        material(SEEDS),
        material(SHARD),
    ];
    let items: Vec<ItemDef> = content.items.items.iter().cloned().chain(defs).collect();
    content = content.with_items(ItemCatalog::from_items(items));
    // The 103-457 `deconstruct_fish` rules these fish meet (FACT, the install), and two they
    // must not: the rarity's own empty rule, the "Fermented" one and a basic trophy's.
    let rule = |tag: &str, prefab: &str, count| YieldRule {
        tags: vec![tag.into()],
        fixed: vec![Material {
            prefab: prefab.into(),
            count,
        }],
        ..YieldRule::default()
    };
    let rules = vec![
        rule("Common", "", 0),
        rule("common_01_ver0", SEEDS, 3),
        rule("common_01_ver1", PASTE, 3),
        rule("uncommonfish_ver1", PASTE_UNCOMMON, 2),
        rule("radiantfish_ver1", SHARD, 1),
        rule("Common_Basic", SEEDS, 75),
        rule("Uncommon_Gold", SEEDS, 600),
    ];
    let kind = upgrade_station::DECONSTRUCTOR;
    content.deconstruct = (content.deconstruct).with_table(item_type::FISH, kind, "fish", rules);
    content.mastery = MasteryTable {
        deltas: vec![0, 0, 1_000],
        level_rewards: vec![Vec::new(); 3],
        points: BTreeMap::from([(18, 25)]),
        ..MasteryTable::default()
    };
    let common = Fish {
        rarity: 0,
        tags: vec!["common_01".into()],
        ..Fish::default()
    };
    content.fishing.fish.insert(COMMON.into(), common);
    content.fishing.weights.insert(0, [1.0, 20.0]);
    let fished = [COMMON, UNCOMMON, SHARDINE].map(String::from).to_vec();
    let players = PlayerBuilder::synthetic().with_owned_only(collection_type::FISH, fished);
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let (station, mut to_alice, _) = at_station(&mut f, 1);
    let alice = f.account("Alice");
    let caught = |weight, size| {
        ItemData::Fish(FishData {
            weight,
            size,
            version: 1,
        })
    };
    let stacks = [
        libretrv_world::ItemStack::new(COMMON, 1),
        libretrv_world::ItemStack::new(COMMON, 1).with_data(caught(640, 0)),
        libretrv_world::ItemStack::new(UNCOMMON, 1).with_data(caught(3_000, 3)),
        libretrv_world::ItemStack::new(SHARDINE, 1).with_data(caught(900, 0)),
    ];
    f.host
        .grant_items(
            &mut f.store,
            Actor::server(),
            "test",
            alice,
            &stacks,
            "test",
        )
        .unwrap();
    let inventory = |f: &Fixture| f.host.registry.inventory(SessionId(1)).unwrap().clone();
    let held: Vec<ItemData> = (inventory(&f).items())
        .filter(|(.., slot)| slot.item.prefab == COMMON)
        .map(|(.., slot)| slot.item.data.clone())
        .collect();
    assert_eq!(
        held,
        [caught(1_050, 0), caught(640, 0)],
        "the admin's fish fresh, at its band's middle; two stacks"
    );
    // A craft takes fish across their single stacks.
    let items = f.host.registry.content().items.clone();
    let mut tried = inventory(&f);
    tried.take_prefab(COMMON, 2, &items).unwrap();
    assert_eq!(tried.count_of(COMMON), 0);
    drain(&mut to_alice);

    let fish_listed = |messages: &[RawMessage]| -> Option<Vec<Val>> {
        let updates = messages.iter();
        let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
        let mut collections = updates.flat_map(update_components);
        let (_, body) = collections.rfind(|(wire, _)| *wire == 0x1bc)?;
        let Some(Val::Obj(fish)) = ComponentView::parse(0x1bc, &body).unwrap().get(0, 13) else {
            panic!("field 13 is an object");
        };
        let Some(Val::List(keys)) = fish.get(0, 0) else {
            panic!("its field 0 is a list");
        };
        Some(keys.clone())
    };
    let mut collect = |f: &mut Fixture, prefab: &str| {
        let slot = (f.host.registry.inventory(SessionId(1)).unwrap().items())
            .find(|(.., slot)| slot.item.prefab == prefab)
            .map(|(kind, at, _)| global_slot(kind, at).unwrap())
            .unwrap();
        let request = Deconstruct {
            operation: Operation::Collect,
            items: vec![(slot, 1)],
            station: station as i64,
        };
        f.host
            .deconstruct(&mut f.store, SessionId(1), &request)
            .unwrap();
        drain(&mut to_alice)
    };
    let mastery = f.host.registry.content().mastery.clone();
    let paid = |prefab| {
        vec![mastery_grant(
            &mastery,
            (18, 1),
            collection_type::FISH,
            prefab,
        )]
    };

    let own = collect(&mut f, COMMON);
    assert_eq!(inventory(&f).count_of(PASTE), 3, "common_01_ver1");
    assert_eq!(inventory(&f).count_of(SEEDS), 0, "not ver0, not a trophy");
    assert_eq!(fish_listed(&own), Some(vec![Val::Str(COMMON.into())]));
    assert_eq!(mastery_granted(&own), paid(COMMON));
    let stored = f.host.stored_collected(&mut f.store, alice);
    assert!(stored.holds(collection_type::FISH, COMMON));

    let own = collect(&mut f, COMMON);
    assert_eq!(inventory(&f).count_of(PASTE), 6, "it yields again");
    assert_eq!(fish_listed(&own), None, "the species was held");
    assert!(mastery_granted(&own).is_empty());

    let own = collect(&mut f, UNCOMMON);
    assert_eq!(inventory(&f).count_of(PASTE_UNCOMMON), 2);
    assert_eq!(inventory(&f).count_of(SEEDS), 600, "Uncommon_Gold");
    assert_eq!(mastery_granted(&own), paid(UNCOMMON));

    let own = collect(&mut f, SHARDINE);
    assert_eq!(inventory(&f).count_of(SHARDINE), 0);
    assert_eq!(inventory(&f).count_of(SHARD), 1, "radiantfish_ver1");
    assert_eq!(mastery_granted(&own), paid(SHARDINE));
}

/// The fastest a client lets `ally` move after the spawn and updates among `messages`: its stat 8,
/// MovementSpeed, as the client computes it ([`libretrv_world::stats::StatSheet::value`], FACT
/// `FUN_1408f35b0`) from the ally's 0x0E as its updates leave it, times 0.1 (FACT
/// `FUN_140775c10`). The base is its prefab's, 0 in every ally NPC prefab (FACT, the install),
/// unless a spawn sets it, and the context the schema's default, which an ally's spawn leaves.
fn ally_top_speed(messages: &[RawMessage], ally: u64) -> f32 {
    use libretrv_content::tables::Modifier;
    use libretrv_entity::{Change, ComponentView, Val};
    use libretrv_world::stats::{STAT_COUNT, Source, StatSheet};
    let mut base = 0.0;
    let mut modifiers: BTreeMap<u64, Modifier> = BTreeMap::new();
    let about = |m: &&RawMessage| m.field(0).and_then(|f| f.value.as_int()) == Some(ally.into());
    for message in messages.iter().filter(about) {
        let spawned = message.type_id == wire::WorldSpawnEntity::TYPE_ID;
        if !spawned && message.type_id != wire::WorldEntityUpdate::TYPE_ID {
            continue;
        }
        for (_, body) in update_components(message)
            .into_iter()
            .filter(|(w, _)| *w == 0x0E)
        {
            let stats = ComponentView::parse_delta(0x0E, &body).unwrap();
            let stat = stats.patch(0, 0).into_iter().flat_map(|p| p.entries);
            if let Some((_, Change::Update(Val::F32(speed)))) = stat.into_iter().find(|e| e.0 == 8)
            {
                base = speed;
            }
            let Some(changed) = stats.patch(0, 1) else {
                continue;
            };
            for key in changed.removed {
                modifiers.remove(&key);
            }
            for (key, change) in changed.entries {
                let Change::Replace(Val::Obj(entry)) = change else {
                    panic!("a fresh modifier: {change:?}");
                };
                let int = |field, default| match entry.get(0, field) {
                    Some(Val::Int(value)) => *value,
                    _ => default,
                };
                let label = match entry.get(0, 3) {
                    Some(Val::Str(label)) => label.clone(),
                    _ => String::new(),
                };
                let amount = match entry.get(0, 2) {
                    Some(Val::F32(amount)) => *amount,
                    _ => 0.0,
                };
                let modifier = Modifier {
                    stat: int(0, 0),
                    op: int(1, 0),
                    amount,
                    label,
                    flags: int(5, Modifier::DEFAULT_FLAGS),
                    depth_factor: 0.0,
                    depth_mode: 0,
                    added: 0.0,
                };
                modifiers.insert(key, modifier);
            }
        }
    }
    let mut stats = [0.0; STAT_COUNT];
    stats[8] = base;
    let mut sheet = StatSheet::new(stats);
    for (key, modifier) in modifiers {
        // An effect's source holds its modifier as it is, unmerged.
        sheet.set(Source::Effect(key), vec![modifier]);
    }
    sheet.value(8) * 0.1
}

/// An ally follows its player for everyone and goes when taken off or when its player leaves.
#[test]
fn an_ally_follows_its_player_for_everyone_and_goes_when_taken_off() {
    use crate::world::content::{ALLY_KIND, SYNTHETIC_MARK};
    use libretrv_content::tables::{Equip, ItemCatalog, ItemDef, PowerRankTable};

    let pet = |n: u32| format!("collections/pet/{SYNTHETIC_MARK}_{n}");
    let npc = |n: u32| format!("collections/pet/{SYNTHETIC_MARK}_{n}_npc");
    let items = ItemCatalog::from_items(
        (1..=2)
            .map(|n| ItemDef {
                category: "Collections".into(),
                equip: Some(Equip {
                    slot_type: 11,
                    modifiers: Vec::new(),
                    power_rank_key: 401,
                    class: -1,
                }),
                ally_npc: Some(format!("{}.prefab", npc(n))),
                ..ItemDef::new(&pet(n))
            })
            .collect(),
    );
    let content = Arc::new(
        Arc::unwrap_or_clone(tables::placeholder())
            .with_items(items)
            .with_power_ranks(PowerRankTable {
                rows: [(401, 20)].into(),
            }),
    );
    let entry = Arc::new(HubEntry::synthetic(None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, content);
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    for account in [alice, bob, carol] {
        f.own_all(account);
    }
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let spawned_npc = |frames: &[Vec<RawMessage>]| -> Vec<(u64, String)> {
        frames
            .iter()
            .flatten()
            .filter(|m| m.type_id == wire::WorldSpawnEntity::TYPE_ID)
            .filter_map(|m| {
                let entity = u64::try_from(m.field(0)?.value.as_int()?).ok()?;
                let path = m.field(2)?.value.as_bytes()?;
                Some((entity, String::from_utf8_lossy(path).into_owned()))
            })
            .collect()
    };
    let gone = |frames: &[Vec<RawMessage>]| -> Vec<u64> {
        frames
            .iter()
            .flatten()
            .filter(|m| m.type_id == wire::WorldEntityPosition::TYPE_ID)
            .filter_map(|m| u64::try_from(m.field(0)?.value.as_int()?).ok())
            .collect()
    };
    let before = f.host.registry().power_rank(SessionId(1)).unwrap();
    // No ally until one is chosen.
    assert!(
        f.host
            .registry()
            .ally_of(SessionId(1), Instant::now())
            .is_none()
    );
    f.host
        .equip(&mut f.store, SessionId(1), ALLY_KIND, &pet(1))
        .unwrap();
    let seen_by_bob = drain_frames(&mut to_bob);
    let seen = spawned_npc(&seen_by_bob);
    let [(ally, path)] = &seen[..] else {
        panic!("one ally spawn: {seen:?}");
    };
    assert_eq!(path, &npc(1));
    assert_eq!(spawned_npc(&drain_frames(&mut to_alice)), seen);
    assert_eq!(
        f.host.registry().power_rank(SessionId(1)),
        Some(before + 20),
        "its power rank under Pet"
    );
    // Alice walks off at 7 blocks a second: her ally is sent after her at her speed, and Bob's
    // client lets it go that fast, as Carol's does at her join.
    let spawn = f.spawn;
    f.moved_at(1, [spawn[0], spawn[1], spawn[2] + 10.0], [0.0, 0.0, 7.0]);
    f.host.think(&mut f.store, Instant::now());
    let mut bobs: Vec<RawMessage> = seen_by_bob.into_iter().flatten().collect();
    bobs.extend(drain(&mut to_bob));
    let (_, direct) = f.join(3, carol, 43);
    assert!(
        spawned_npc(std::slice::from_ref(&direct))
            .iter()
            .any(|(id, _)| id == ally)
    );
    for messages in [&bobs, &direct] {
        let top = ally_top_speed(messages, *ally);
        let sent = messages
            .iter()
            .filter_map(set_velocity_of)
            .filter(|(entity, _)| entity == ally)
            .map(|(_, [x, _, z])| x.hypot(z))
            .next_back();
        assert!(
            sent.is_some_and(|sent| (sent - top).abs() < 1e-3 && (sent - 7.0).abs() < 1e-3),
            "sent {sent:?}, the client's top speed {top}"
        );
    }
    // Alice stops short of it: it walks on at a mob's walk, which Bob's client lets it go only
    // with the mob's MovementSpeed its spawn gave it.
    f.moved_at(1, [spawn[0], spawn[1], spawn[2] + 10.0], [0.0; 3]);
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_millis(50));
    bobs.extend(drain(&mut to_bob));
    let top = ally_top_speed(&bobs, *ally);
    let walked = bobs
        .iter()
        .filter_map(set_velocity_of)
        .filter(|(entity, _)| entity == ally)
        .map(|(_, [x, _, z])| x.hypot(z))
        .next_back();
    let walk = libretrv_world::allies::walk_speed(Data::builtin());
    assert!(
        walked.is_some_and(|walked| (walked - top).abs() < 1e-3 && (walked - walk).abs() < 1e-3),
        "walked {walked:?}, the client's top speed {top}"
    );
    // Another ally replaces it; taking that one off leaves none.
    drain(&mut to_bob);
    f.host
        .equip(&mut f.store, SessionId(1), ALLY_KIND, &pet(2))
        .unwrap();
    let frames = drain_frames(&mut to_bob);
    assert_eq!(gone(&frames), [*ally]);
    let next = spawned_npc(&frames);
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].1, npc(2));
    f.host
        .unequip_collectable(&mut f.store, SessionId(1), ALLY_KIND, &pet(2))
        .unwrap();
    assert_eq!(gone(&drain_frames(&mut to_bob)), [next[0].0]);
    assert!(
        f.host
            .registry()
            .ally_of(SessionId(1), Instant::now())
            .is_none()
    );
    assert_eq!(f.host.registry().power_rank(SessionId(1)), Some(before));
    // Chosen again, it goes when Alice leaves.
    f.host
        .equip(&mut f.store, SessionId(1), ALLY_KIND, &pet(1))
        .unwrap();
    let again = spawned_npc(&drain_frames(&mut to_bob));
    f.host.leave(&mut f.store, SessionId(1));
    assert_eq!(gone(&drain_frames(&mut to_bob)), [again[0].0]);
}

#[test]
fn a_style_and_a_ride_change_the_rig_in_place_for_everyone() {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_entity::{Change, ComponentView, Val};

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
    // A name no pool holds, or a style she does not own, is refused and changes nothing.
    let blade = format!("{SYNTHETIC_MARK}_blade.blueprint");
    for name in ["zq_nope.blueprint", &blade] {
        assert!(matches!(
            f.host.style(&mut f.store, SessionId(1), name, true),
            Err(StyleRefusal::Unknown)
        ));
    }
    assert!(drain(&mut to_alice).is_empty());
    f.collect(alice, &[(0, blade.clone())]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // The blade over Alice's starter sword: the sword changed in place (its new look to her, an
    // empty change to Bob), its part replaced at its key, her class's styles; every id kept.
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
            .and_then(|styles| styles.get(&libretrv_content::tables::item_type::WEAPON_MELEE)),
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
fn a_costume_changes_the_skin_in_place_for_everyone_and_is_stored() {
    use crate::world::classes::CLASS_NUMBERS;
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_entity::{Change, ComponentView, Val};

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
    let class = f
        .host
        .player_profile(&mut f.store, SessionId(1))
        .unwrap()
        .active_class;
    let stem = |class: i64| {
        CLASS_NUMBERS
            .iter()
            .find(|(number, _)| *number == class)
            .map(|(_, stem)| *stem)
            .unwrap()
    };
    let costume = format!("{SYNTHETIC_MARK}_{}_costume", stem(class));
    let other = format!("{SYNTHETIC_MARK}_{}_costume", stem((class + 1) % 18));
    // An unknown skin, one she does not own and another class's costume are refused, nothing
    // sent.
    for name in ["zq_nope", &costume] {
        assert!(matches!(
            f.host.costume(&mut f.store, SessionId(1), name, true),
            Err(CostumeRefusal::Unknown)
        ));
    }
    assert!(matches!(
        f.host.costume(&mut f.store, SessionId(1), &other, true),
        Err(CostumeRefusal::NotForClass)
    ));
    assert!(drain(&mut to_alice).is_empty());
    f.collect(alice, &[(4, costume.clone())]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // On: the skin's parts replaced at their keys, the class's costume, the attachments and the
    // effect mappings, to both, every id kept.
    let ids = f.host.own_ids(EntityId(41)).embedded;
    f.host
        .costume(&mut f.store, SessionId(1), &costume, true)
        .unwrap();
    assert_eq!(f.host.own_ids(EntityId(41)).embedded, ids);
    let (mine, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(wires(&mine[0]), [0x50, 0x1ac, 0x178, 0x1ca]);
    assert_eq!(wires(&seen[0]), [0x50, 0x1ac, 0x178, 0x1ca]);
    let components = update_components(&mine[0]);
    let rig = ComponentView::parse_delta(0x50, &components[0].1).unwrap();
    let parts = rig.patch(0, 1).unwrap();
    assert!(parts.removed.is_empty());
    assert!(parts.entries.iter().all(|(_, change)| matches!(change,
        Change::Replace(Val::Obj(part))
            if matches!(part.get(0, 0), Some(Val::Str(model)) if model.ends_with("_costume")))));
    // Stored; the same again changes nothing; off, the level's skin again.
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert_eq!(profile.costumes.get(&class), Some(&costume));
    f.host
        .costume(&mut f.store, SessionId(1), &costume, true)
        .unwrap();
    assert!(drain(&mut to_alice).is_empty());
    f.host
        .costume(&mut f.store, SessionId(1), &costume, false)
        .unwrap();
    assert_eq!(wires(&drain(&mut to_alice)[0]), [0x50, 0x1ac, 0x178, 0x1ca]);
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert!(profile.costumes.is_empty());
}

/// A kill that takes a class up a level is stored and shown, and pays the level's mastery; at 20
/// also its milestone's and the level skin's it reaches.
#[test]
fn a_kill_that_takes_a_class_up_a_level_is_stored_and_shown() {
    use crate::world::classes::CLASS_NUMBERS;
    use crate::world::content::testing::{built, entry};
    use crate::world::content::{BaseStats, PlayerBuilder};
    use libretrv_content::tables::{MasteryTable, collection_type};
    use libretrv_store::Character;
    use libretrv_world::progress::XP_TO_NEXT;

    // Every class the fixture's knight with a level skin at 20, as the class files name theirs.
    const LEVEL_SKIN: &str = "zq_lvl3";
    let mut knight = built::knight();
    knight.look.skins.insert(20, LEVEL_SKIN.to_owned());
    let skin = knight.skins["zq_lvl1"].clone();
    knight.skins.insert(LEVEL_SKIN.to_owned(), skin);
    let classes = CLASS_NUMBERS
        .iter()
        .map(|(number, _)| (*number, knight.clone()));
    let dodge = vec![built::item("ability_dodge", Some(20))];
    let stats = BaseStats::of(libretrv_world::data::Data::builtin());
    let players = PlayerBuilder::from_parts(classes.collect(), dodge, Vec::new(), stats);
    // The sources ClassLevel's, ClassLevel20Milestone's and Skin's points (FACT, the 103-457
    // track), a level far off, so the mastery level stays.
    let mut content = (*tables::placeholder()).clone();
    content.mastery = MasteryTable {
        deltas: vec![0, 1_000_000],
        level_rewards: vec![Vec::new(); 2],
        points: BTreeMap::from([(5, 35), (8, 15), (9, 125)]),
        ..MasteryTable::default()
    };
    let fourth = mastery_grant(&content.mastery, (8, 1), 4, "");
    let wanted = [
        mastery_grant(&content.mastery, (8, 1), 20, ""),
        mastery_grant(&content.mastery, (9, 1), 20, ""),
        mastery_grant(&content.mastery, (5, 1), collection_type::SKIN, LEVEL_SKIN),
    ];
    let entry = Arc::new(entry::hub(players, None));
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let xp = libretrv_world::data::Data::builtin().tuning().xp;
    let kill = xp.slowed(f64::from(xp.kill[0]));
    let (_, _) = f.join(1, alice, 41);
    let wire = f
        .host
        .player_profile(&mut f.store, SessionId(1))
        .unwrap()
        .active_class;
    f.host.leave(&mut f.store, SessionId(1));
    let class_id = u32::try_from(wire).unwrap();
    // Alice's class stands a Novice kill short of the level after `level` in the store.
    let stand = |f: &mut Fixture, level: u32| {
        let character = Character {
            class_id,
            level,
            xp: i64::from(XP_TO_NEXT[level as usize] - kill),
            prestige: 0,
            gear: None,
        };
        let mut profile = f.store.profile();
        profile.upsert_character_local(alice, &character).unwrap();
    };
    // Alice beside a fae and Bob past the kill's reach, so its experience is Alice's alone.
    let beside_a_fae = |f: &mut Fixture| {
        let mob = fae_beside(f, alice);
        f.moved(1, [mob[0] - 1.0, mob[1], mob[2]]);
        let reach = libretrv_world::data::Data::builtin().loot().near.reach;
        f.moved(2, [mob[0] - 1.0 - reach - 5.0, mob[1], mob[2]]);
    };
    // Alice's abilities until the fae dies: the frames of the kill to each.
    let killed = |f: &mut Fixture, to_alice: &mut OutboxReader, to_bob: &mut OutboxReader| {
        let now = Instant::now();
        for _ in 0..10 {
            f.host
                .strike(&mut f.store, SessionId(1), Strike::Ability, None, now);
            let own = drain_frames(to_alice);
            let seen = drain_frames(to_bob);
            if own.len() >= 2 {
                return (own, seen);
            }
        }
        panic!("no kill within ten abilities");
    };
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    let changed = |message: &RawMessage| -> Vec<u64> {
        let components = update_components(message);
        components.iter().map(|(wire, _)| *wire).collect()
    };

    // From 3 to 4: the level up changes her class progression alone, so Bob sees only the level
    // up, and the level's mastery alone pays.
    stand(&mut f, 3);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    beside_a_fae(&mut f);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let (own, seen) = killed(&mut f, &mut to_alice, &mut to_bob);
    assert_eq!(
        names(&own[1]),
        ["GrantExperience", "ApplyLevelUpEffects", update.as_str()]
    );
    assert_eq!(changed(&own[1][2]), [0x14]);
    assert_eq!(names(&seen[1]), ["ApplyLevelUpEffects"]);
    assert_eq!(mastery_granted(&own[2]), [fourth]);
    f.host.leave(&mut f.store, SessionId(2));
    f.host.leave(&mut f.store, SessionId(1));

    // From 19 to 20.
    stand(&mut f, 19);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    // The entry read it.
    assert_eq!(f.host.level(SessionId(1)), 19);
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert_eq!(
        profile.progress_of(wire),
        libretrv_world::Progress::at(19, XP_TO_NEXT[19] - kill)
    );
    beside_a_fae(&mut f);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let embedded_before = f.host.own_ids(EntityId(41)).embedded;
    let (own, seen) = killed(&mut f, &mut to_alice, &mut to_bob);
    // The kill, then GrantExperience, the level up and what level 20 changes in place: her class
    // progression and the level skin she wears now.
    assert_eq!(
        names(&own[1]),
        ["GrantExperience", "ApplyLevelUpEffects", update.as_str()]
    );
    assert_eq!(changed(&own[1][2]), [0x14, 0x1ac, 0x178]);
    // Bob sees the level up and her skin.
    assert_eq!(names(&seen[1]), ["ApplyLevelUpEffects", update.as_str()]);
    // Her own client then gets the mastery of the level, its milestone and the level skin, in that
    // order, and her 0x1C4.
    assert_eq!(mastery_granted(&own[2]), wanted);
    assert_eq!(names(&own[2]).last(), Some(&update));
    // Then both get her new stats: the class progression's modifiers of level 20.
    for frame in [&own[3], &seen[2]] {
        assert_eq!(names(frame), [update.as_str()]);
        assert_eq!(changed(&frame[0]), [0x0e]);
    }
    // Every item keeps its id: an ability that runs stays the entity the client holds.
    assert_eq!(f.host.own_ids(EntityId(41)).embedded, embedded_before);
    assert_eq!(f.host.level(SessionId(1)), 20);
    let stored = |f: &mut Fixture| -> Vec<(u32, u32, i64)> {
        let rows = f.store.profile().load(alice).unwrap().characters;
        rows.into_iter()
            .map(|row| (row.value.class_id, row.value.level, row.value.xp))
            .collect()
    };
    // A level up is stored at once, with no flush, before the mastery it pays.
    assert_eq!(stored(&mut f), [(class_id, 20, 0)]);
}

#[test]
fn a_level_up_unlocks_its_ability_as_a_new_item_and_keeps_every_other_id() {
    use crate::world::classes::CLASS_NUMBERS;
    use crate::world::content::testing::{built, entry};
    use crate::world::content::{BaseStats, PlayerBuilder};
    use libretrv_entity::{Change, ComponentView, Val};
    use libretrv_store::Character;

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
        BaseStats::of(Data::builtin()),
    );
    let mut f = Fixture::with_hub_entry(Arc::new(entry::hub(players, None)), None, 500);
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
    // An Other is heard where the bar binds it: the dodge at 20, the locked fourth and a block from
    // the bag at none, the fourth at 18 once unlocked.
    let slots = ["ability_dodge", "abilities/zq/fourth", "placeable/block/zq"];
    let slots = slots.map(|path| f.host.bar_slot_type(SessionId(1), path));
    assert_eq!(slots, [Some(20), None, None]);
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
        f.host.strike(
            &mut f.store,
            SessionId(1),
            Strike::Ability,
            None,
            Instant::now(),
        );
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
        let fourth = f.host.bar_slot_type(SessionId(1), "abilities/zq/fourth");
        assert_eq!(fourth, Some(18));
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
    let combat = tuning().combat.clone();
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
    let east = std::f32::consts::FRAC_PI_2;
    // A class ability, a shot along +x, then swings facing it.
    let mut hits = 0;
    loop {
        let strike = match hits {
            0 => Strike::Ability,
            1 => Strike::Shot {
                origin: [mob[0] - 1.5, mob[1] + 1.5, mob[2]],
                direction: [1.0, 0.0, 0.0],
            },
            _ => Strike::Swing { yaw: Some(east) },
        };
        assert_eq!(
            f.host.strike(&mut f.store, SessionId(1), strike, None, now),
            1
        );
        hits += 1;
        let (own_frames, seen_frames) = (drain_frames(&mut to_alice), drain_frames(&mut to_bob));
        let (own, seen) = (names(&own_frames[0]), names(&seen_frames[0]));
        let died = own.contains(&"PlayDyingEffects".to_owned());
        // A kill's experience follows the kill for the killer and for Bob near it, each its own:
        // GrantExperience and the class progression (libretrv_world::progress).
        for frames in [&own_frames, &seen_frames] {
            assert_eq!(frames.len(), if died { 2 } else { 1 });
            if died {
                let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
                assert_eq!(names(&frames[1]), ["GrantExperience", update.as_str()]);
            }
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
        assert!(hits < 10, "still alive");
    }
    // The dead mob goes away remove_after_death after the blow.
    f.host.think(&mut f.store, now + combat.remove_after_death);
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
    let start = Instant::now();
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    for k in 0..12 {
        // Each past the last one's hit window.
        let now = start + tuning().combat.hit_window * k;
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, None, now);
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

/// A strike hits with its ability's damage and the striker's stats.
#[test]
fn a_strike_hits_with_its_abilitys_damage_and_the_strikers_stats() {
    use libretrv_content::tables::{BlockAttacks, DamageInfo};
    let knight = DamageInfo {
        flat: 150,
        damage_type: 0,
        factor: 4.55,
        critical: 1.0,
        ..DamageInfo::DEFAULT
    };
    let players = crate::world::content::PlayerBuilder::synthetic().with_attacks(
        BlockAttacks::default()
            .with_damage([
                ("abilities/zq/swing", knight),
                ("abilities/zq/icicle", DamageInfo::DEFAULT),
            ])
            .with_harmless(["abilities/zq/heal"]),
    );
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with(None, entry, None, FIRST_ID);
    f.host.set_player_health(1000.0);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();
    let mut bobs_health = |f: &mut Fixture, ability: &[u8], at: Instant| {
        let hits = f.host.strike(
            &mut f.store,
            SessionId(1),
            Strike::Ability,
            Some(ability),
            at,
        );
        assert_eq!(hits, 1);
        drain_frames(&mut to_bob)
            .iter()
            .flatten()
            .find_map(set_health)
            .map(|(_, health)| health)
    };
    assert_eq!(
        bobs_health(&mut f, b"Abilities/ZQ/Swing", now),
        Some(1000 - 605)
    );
    // A heal hurts nobody: no strike at all.
    assert_eq!(
        f.host.strike(
            &mut f.store,
            SessionId(1),
            Strike::Ability,
            Some(b"abilities/zq/heal"),
            now
        ),
        0
    );
    // An attack of nothing trvd reads, past the swing's hit window: twice player_damage and the
    // base's 100, the 395 Bob has left at most.
    let later = now + tuning().combat.hit_window;
    assert_eq!(bobs_health(&mut f, b"abilities/zq/icicle", later), Some(0));
}

#[test]
fn a_death_save_tells_0_then_1_and_its_own_client_the_save_in_one_frame() {
    let mut f = Fixture::new();
    f.host.set_player_health(1000.0);
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let (mut to_carol, _) = f.join(3, carol, 43);
    f.step(2, [2.0, 0.0, 0.0]);
    f.step(3, [0.0, 90.0, 0.0]);
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
        .unwrap();
    drain(&mut to_bob);
    let start = Instant::now();
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    for k in 0..10 {
        drain(&mut to_alice);
        drain(&mut to_carol);
        // Each past the last one's hit window.
        let now = start + tuning().combat.hit_window * k;
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, None, now);
        let hit = drain_frames(&mut to_bob).remove(0);
        if !names(&hit).iter().any(|name| name == "OnDeathSave") {
            continue;
        }
        assert_eq!(
            names(&hit),
            [
                "SetHealthLocal",
                "SetHealthLocal",
                "DamageReceived",
                "CancelFishing",
                "OnDeathSave",
                update.as_str()
            ]
        );
        assert_eq!(set_health(&hit[0]), Some((42, 0)));
        assert_eq!(set_health(&hit[1]), Some((42, 1)));
        // Who only sees him gets the two healths and the hit, not the save.
        let seen = drain_frames(&mut to_carol).remove(0);
        assert_eq!(
            names(&seen),
            [
                "SetHealthLocal",
                "SetHealthLocal",
                "DamageReceived",
                "CancelFishing"
            ]
        );
        return;
    }
    panic!("no save within ten hits");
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
    // PvP on: the ability, which trvd knows no damage of, costs Bob twice its flat amount and
    // trvd's base physical damage of 100, through his incoming factor of 1: 660.
    let hub = f.hub;
    assert!(
        f.host
            .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
            .unwrap()
    );
    assert_eq!(
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, None, now),
        1
    );
    let hit = drain_frames(&mut to_bob).remove(0);
    assert_eq!(
        names(&hit),
        ["SetHealthLocal", "DamageReceived", "CancelFishing"]
    );
    let (entity, health) = set_health(&hit[0]).unwrap();
    assert_eq!(entity, 42);
    assert_eq!(health, 340);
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

    // More hits until a death (docs/research/ps4-stub.md section 4): Bob's own client gets the
    // hit, then the dying effects, its death screen, OnPlayerDeath and the death update; Alice the
    // hit with her numbers, then the dying effects, OnPlayerDeath and the shared part of the
    // update. The save before it is the next test's. Each hit comes past the last one's hit
    // window.
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    let (mut died, mut at) = (false, now);
    for _ in 0..10 {
        at += tuning().combat.hit_window;
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, None, at);
        let frames = drain_frames(&mut to_bob);
        if frames.len() == 2 {
            assert_eq!(
                names(&frames[0]),
                ["SetHealthLocal", "DamageReceived", "CancelFishing"]
            );
            assert_eq!(set_health(&frames[0][0]), Some((42, 0)));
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
    // His respawn waits for its gate.
    f.host.respawn(SessionId(2));
    assert!(drain(&mut to_bob).is_empty());
    f.host
        .think(&mut f.store, at + tuning().combat.respawn_delay);
    // His death's counters aside.
    let mut opened = drain_frames(&mut to_bob);
    opened.retain(|frame| !frame.iter().all(counters_told));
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

    // The switch is stored: a restarted host has it.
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
}

#[test]
fn every_player_has_health_from_its_entry_on() {
    // Before the server sets the entry content's maximum: trvd's base stats' maximum.
    let mut f = Fixture::new();
    let base = f64::from(BaseStats::of(Data::builtin()).max_health());
    assert_eq!(f.host.player_health(), base);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    // Each player's health is libretrv-world's.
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
    // trvd's base power rank is 0, as officially; the class level gives 15 a level, and this
    // content's items and collectables give none.
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    assert_eq!(f.host.registry().power_rank(SessionId(1)), Some(15));
}

#[test]
fn a_mobs_hits_cost_a_player_health_that_comes_back() {
    let mut f = Fixture::new();
    // A maximum of 100, so that the hub mob's small hits outrun her 1 % a regen period.
    f.host.set_player_health(100.0);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let mob = fae_beside(&mut f, alice);
    f.moved(1, [mob[0] - 1.0, mob[1], mob[2]]);
    drain(&mut to_alice);
    // Three seconds next to it: it swings, and each hit costs its attack's level 0 physical
    // damage, 6, times 1 times its stat 12, 0.95 (mob_tiers.yaml), 5 whole, and no share.
    let start = Instant::now();
    let mut now = start;
    let mut healths = Vec::new();
    while now < start + Duration::from_secs(3) {
        now += mobs::TICK;
        f.host.think(&mut f.store, now);
        for frame in drain_frames(&mut to_alice) {
            // A hit's four events, in the tick's frame.
            let hit: Vec<_> = frame
                .into_iter()
                .skip_while(|m| set_health(m).is_none())
                .collect();
            if let Some((41, health)) = hit.first().and_then(set_health) {
                assert_eq!(
                    names(&hit[..4]),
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
    assert_eq!(healths[0], 95);
    // Far away, health comes back, told as health updates, up to the maximum.
    f.moved(1, [mob[0] + 200.0, mob[1], mob[2]]);
    let mut regen = Vec::new();
    let until = now + tuning().combat.regen_period * 20;
    while now < until {
        now += mobs::TICK;
        f.host.think(&mut f.store, now);
        regen.extend(
            drain(&mut to_alice)
                .iter()
                .filter_map(reading::parse_health_update)
                .filter(|(entity, _)| *entity == 41)
                .map(|(_, health)| health),
        );
    }
    assert_eq!(regen.last(), Some(&100.0));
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
        f.host.think(&mut f.store, now);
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

// block edits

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
        assert_eq!(cell_of(&cells[0].1), (0, 0, libretrv_world::SKY_LIGHT));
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

/// What one hit of the block tool does for the players trvd builds: 100 at stat 14 of 1,000.
fn tool_damage() -> i32 {
    let base = BaseStats::of(Data::builtin());
    i32::try_from(build::hit_damage(base.0[build::MINING_STAT])).unwrap()
}

#[test]
fn damaged_blocks_regrow_unless_they_go() {
    // The synthetic entry and the flat column beyond it: stone under grass at 40. The stone's
    // variant, 0x01_0203, is past the table's last, 17: 600 to wear (mining.md section 2.1).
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
    // Another hit 3 s later, then 5 s of quiet: the damage heals a fifth of the stone's 600 at a
    // time, to both, without power or hitter, the rest 5 s later.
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
    let every = tuning().wear.regrow_after;
    let step = 120;
    for (at, healed) in [
        (later + every, step),
        (later + every * 2, 2 * tool_damage() - step),
    ] {
        f.host.think(&mut f.store, at);
        for session in [1, 2] {
            assert_eq!(damaged(&mut f, session), [(stone, -healed, None, None)]);
        }
    }
}

/// The block damage and the block changes on `session`'s map-data connection.
fn wear_and_changes(f: &mut Fixture, session: u64) -> (Vec<Damage>, Vec<[i32; 3]>) {
    wear_and_changes_in(&drain(f.maps.get_mut(&session).unwrap()))
}

/// The block damage and the block changes in map-data `messages`.
fn wear_and_changes_in(messages: &[RawMessage]) -> (Vec<Damage>, Vec<[i32; 3]>) {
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
    // Stone of 600: a hit of the tool's damage, then the client's confirm, which goes with the
    // rest as one last hit before the change.
    let stone = [104, 39, 64];
    damage(&mut f, vec![stone]);
    let rest = 600 - tool_damage();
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
    // Worn out, but in libretrv-world's protected centre: the hitter gets the cell back.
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
    let (min, max) = libretrv_world::provisional::HUB_BOUNDS;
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
    assert_eq!(cell_of(&cells[0].1), (0, 0, libretrv_world::SKY_LIGHT));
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

// placed objects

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
fn record(pos: [i32; 3], path: &str) -> libretrv_content::blueprint::BlueprintEntity {
    let mut data = vec![0x68, u8::try_from(path.len()).unwrap()];
    data.extend_from_slice(path.as_bytes());
    data.push(0x1E);
    libretrv_content::blueprint::BlueprintEntity { pos, data }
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
    let hits = tuning().wear.object_max_health / tool_damage().unsigned_abs();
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

/// Placing takes the held item from the build bag, and with none left the placement is refused;
/// an object its owner breaks comes back, its cube trvd's (docs/research/drops.md).
#[test]
fn placing_takes_from_the_build_bag_and_an_owners_object_comes_back() {
    use libretrv_content::tables::{
        ItemCatalog, ItemDef, PlaceableItem, PlaceableItems, PlacementMaterial,
    };
    use libretrv_world::ItemStack;
    use libretrv_world::block_kinds::Primal;

    // Primal Blue and the workbench as the install names them, the colour made up.
    const WORKBENCH: &str = "placeable/crafting/workbench";
    let blue = Primal::Blue.item();
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let primal = PlaceableItem {
        path: blue.into(),
        material: PlacementMaterial {
            block_type: 24,
            flags: 0,
            value: 0x1638,
        },
        places: None,
    };
    let items = PlaceableItems {
        items: vec![primal],
    };
    content.blocks = std::mem::take(&mut content.blocks)
        .with_items(&items)
        .unwrap();
    let spawn = format!("{WORKBENCH}_interactive");
    content.objects = libretrv_world::ObjectCatalog::from_pairs([(WORKBENCH.to_owned(), spawn)]);
    let def = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    content.items =
        ItemCatalog::from_items(vec![def(blue, "Blocks"), def(WORKBENCH, "Building")]).into();
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    let one_each = [ItemStack::new(blue, 1), ItemStack::new(WORKBENCH, 1)];
    f.host
        .grant_items(
            &mut f.store,
            Actor::server(),
            "inventory.grant",
            alice,
            &one_each,
            "test",
        )
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();
    let held = |f: &Fixture, item| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        inventory.count_of(item)
    };
    let block = |pos| BuildRequest::Place {
        pos,
        item: bytes::Bytes::from_static(blue.as_bytes()),
    };

    // Placing the primal takes it from the build bag in one delta; with none left the next is
    // refused, the editor alone getting the cell back as air.
    f.host
        .build(&mut f.store, SessionId(1), block([105, 85, 64]), now);
    assert_eq!(deltas(&drain(&mut to_alice), 41, 0x192).len(), 1);
    assert_eq!(held(&f, blue), 0);
    assert_eq!(changed(&mut f, 2).len(), 1);
    f.host
        .build(&mut f.store, SessionId(1), block([106, 85, 64]), now);
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 2);
    assert_eq!((cells[1].0, cells[1].1.kind), ([106, 85, 64], 0));
    assert!(changed(&mut f, 2).is_empty());
    assert!(deltas(&drain(&mut to_alice), 41, 0x192).is_empty());

    // The workbench: placing takes it, and broken by its owner it is back in the bag, its cube
    // flying to her for both to see.
    let cell = [105, 85, 66];
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(WORKBENCH, cell, 0),
        now,
    );
    assert_eq!(held(&f, WORKBENCH), 0);
    drain(&mut to_alice);
    drain(&mut to_bob);
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: cell },
        now,
    );
    assert_eq!(held(&f, WORKBENCH), 1);
    let cubes = |messages: &[RawMessage]| {
        let item = WORKBENCH.as_bytes();
        messages
            .iter()
            .filter_map(|message| wire::WorldSpawnEntity::from_raw(message).ok())
            .filter(|spawn| spawn.entity.windows(item.len()).any(|bytes| bytes == item))
            .count()
    };
    let (seen_by_alice, seen_by_bob) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(deltas(&seen_by_alice, 41, 0x192).len(), 1);
    assert_eq!((cubes(&seen_by_alice), cubes(&seen_by_bob)), (1, 1));
}

/// A Hub Portal placed in its owner's world holds its item's material cell, kind 5 with its turn,
/// which the block tool targets: anyone else's break gets the cell back, its owner's takes it
/// with the item back. Its interaction is a world change to the hub, not cancelled.
#[test]
fn a_hub_portal_leads_to_the_hub_and_its_cell_lets_its_owner_take_it() {
    use libretrv_content::tables::{
        HUB_PORTAL, ItemCatalog, ItemDef, PlaceableItem, PlaceableItems, PlacedPortal,
        PlacementMaterial, PortalBook,
    };
    use libretrv_world::ItemStack;

    // The install's Hub Portal: a kind-5 material placing `hub_interactive`, a type-4 portal.
    const PORTAL: &str = "placeable/portal/hub";
    const SPAWN: &str = "placeable/portal/hub_interactive";
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let items = PlaceableItems {
        items: vec![PlaceableItem {
            path: PORTAL.into(),
            material: PlacementMaterial {
                block_type: 5,
                flags: 0,
                value: 0,
            },
            places: Some(SPAWN.into()),
        }],
    };
    content.objects = libretrv_world::ObjectCatalog::from_items(&items, &content.blocks, |_| true);
    let hub = PlacedPortal {
        kind: HUB_PORTAL,
        level: 0,
        hub: -1,
    };
    content.portals = PortalBook::from_portals([(SPAWN.to_owned(), hub)]);
    let def = ItemDef {
        category: "Building".into(),
        stackable: true,
        ..ItemDef::new(PORTAL)
    };
    content.items = ItemCatalog::from_items(vec![def]).into();
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (trips, mut asked) = tokio::sync::mpsc::unbounded_channel();
    f.host.set_trips(trips);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    let portal = [ItemStack::new(PORTAL, 1)];
    f.host
        .grant_items(
            &mut f.store,
            Actor::server(),
            "inventory.grant",
            alice,
            &portal,
            "test",
        )
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();

    // Placed turned once, Bob is shown its cell, kind 5 with the turn in bits 27 and 28, then it.
    let cell = [105, 85, 66];
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(PORTAL, cell, 1),
        now,
    );
    let cells = changed(&mut f, 2);
    assert_eq!(cells.len(), 1);
    assert_eq!(
        (cells[0].0, cells[0].1.kind, cells[0].1.data),
        (cell, 5, 1 << 27)
    );
    let entity = objects_in(&drain(&mut to_bob)).0[0].entity;
    drain(&mut to_alice);
    changed(&mut f, 1);

    // Its use asks for the hub, and the interaction is not cancelled.
    f.host
        .world_interaction(&mut f.store, SessionId(1), entity as i64, 7);
    let to_hub = crate::travel::Trip {
        account: alice,
        to: crate::travel::Destination::Hub,
    };
    assert_eq!(asked.try_recv().ok(), Some(to_hub));
    assert!(!names(&drain(&mut to_alice)).contains(&"CancelInteractionRPC".into()));

    // Bob's break leaves it and gives him the cell back; Alice's takes it, the item hers again
    // and the cell air for Bob.
    let destroy = BuildRequest::Destroy { pos: cell };
    f.host
        .build(&mut f.store, SessionId(2), destroy.clone(), now);
    let back = changed(&mut f, 2);
    assert_eq!((back.len(), back[0].1.kind), (1, 5));
    f.host.build(&mut f.store, SessionId(1), destroy, now);
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(PORTAL), 1);
    let gone = changed(&mut f, 2);
    assert_eq!((gone.len(), gone[0].0, gone[0].1.kind), (1, cell, 0));
    assert_eq!(objects_in(&drain(&mut to_bob)).1, [entity]);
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
    let voxel = |pos, block_type, flags| libretrv_content::blueprint::Voxel {
        pos,
        block_type,
        colour: libretrv_content::blueprint::Colour {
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
            libretrv_content::blueprint::BlueprintEntity {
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
    let ((ox, oz), column) = decoded_column(message)?;
    let [x, y, z] = pos;
    column.cell(
        usize::try_from(x - ox).ok()?,
        usize::try_from(y).ok()?,
        usize::try_from(z - oz).ok()?,
    )
}

/// The origin and the decoded column of a `WORLD_MAP_DATA`.
fn decoded_column(
    message: &RawMessage,
) -> Option<((i32, i32), libretrv_content::kiwi::KiwiColumn)> {
    let map_data = wire::WorldMapData::from_raw(&without_owner(message)).ok()?;
    let inflated = libretrv_content::kiwi::inflate_column(&map_data.column).ok()?;
    let column = libretrv_content::kiwi::KiwiColumn::decode(&inflated).ok()?;
    Some(((map_data.x.unwrap_or(0), map_data.z.unwrap_or(0)), column))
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
    let held: HashSet<(i32, i32)> = libretrv_world::stream::stream_offsets(32)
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
            kind: libretrv_world::HARD_PLAZA_KIND,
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
                .cell_at(libretrv_world::BlockPos::new(x, y, z))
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
                Some(libretrv_world::OPEN_PLAZA_KIND)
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
    // Alice's entry goes out protected, before the switch; Bob's after it, opened.
    let alice_entry = f.host.entry_map_data(hub, EntityId(41), entry.clone());
    assert_eq!(alice_entry.len(), ENTRY.len());
    assert!(alice_entry.iter().any(|message| message.field(4).is_some()));
    f.host
        .set_protection(&mut f.store, Actor::server(), hub, false, None)
        .unwrap();
    let bob_entry = f.host.entry_map_data(hub, EntityId(42), entry);
    assert!(bob_entry.iter().all(|message| message.field(4).is_none()));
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
                    started: None,
                },
            )
            .unwrap();
        columns_and_edits(drain_frames(&mut map_reader)).0
    };
    let again = joined(&mut f, 1, "Alice");
    assert_eq!(again.len(), ENTRY.len());
    assert!(again.iter().all(|(_, message)| message.field(4).is_none()));
    assert!(joined(&mut f, 2, "Bob").is_empty());
}

#[tokio::test]
async fn a_busy_world_thread_holds_the_entry_back_instead_of_sending_it_twice() {
    // The hub's protection off: its entry goes opened, from the model.
    let entry = plaza_entry();
    let mut f = Fixture::with_entry(&entry, None);
    let hub = f.hub;
    f.host
        .set_protection(&mut f.store, Actor::server(), hub, false, None)
        .unwrap();
    let Fixture { store, host, .. } = f;
    let actor = crate::store_actor::StoreActor::spawn(store).unwrap();
    let handle = actor.handle();
    handle
        .start_worlds(move |_| Ok::<_, ()>((host, ())))
        .await
        .unwrap()
        .unwrap();
    // A job on the world's thread past the one second the map-data connection used to wait
    // before it sent the entry as captured, protected, and the join sent it again.
    let busy = handle.clone();
    let job = tokio::spawn(async move {
        busy.call(|_| std::thread::sleep(Duration::from_millis(1500)))
            .await
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let started = std::time::Instant::now();
    let world = crate::store_actor::WorldHandle::from(handle);
    let sent = crate::world::mapdata::entry_map_data(&world, hub, EntityId(41), entry.clone())
        .await
        .unwrap();
    assert!(
        started.elapsed() >= Duration::from_millis(1200),
        "behind the job"
    );
    assert_eq!(sent.len(), ENTRY.len());
    assert!(
        sent.iter().all(|message| message.field(4).is_none()),
        "opened"
    );
    job.await.unwrap().unwrap();
    actor.shutdown().await;
}

#[test]
fn the_protection_command_reports_and_switches_the_players_world() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    assert!(matches!(
        f.host
            .switch_command(&mut f.store, alice, WorldSwitch::Protection, None),
        Err(SwitchRefusal::NotInWorld)
    ));
    f.join(1, alice, 41);
    let name = |on: bool| (String::from("hub"), on);
    assert_eq!(
        f.host
            .switch_command(&mut f.store, alice, WorldSwitch::Protection, None)
            .unwrap(),
        name(true)
    );
    assert_eq!(
        f.host
            .switch_command(&mut f.store, alice, WorldSwitch::Protection, Some(false))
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
    let firefly = mob("firefly");
    let shooter = mobs::firefly_shooter();
    let mob = f
        .host
        .spawn_objects(alice, firefly, 1, ROLE)
        .unwrap()
        .entities[0]
        .0;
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
            .find(|(kind, _)| *kind == libretrv_entity::wires::STATS)?;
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
        f.host.think(&mut f.store, now);
        for (reader, to_her) in [(&mut to_alice, true), (&mut to_bob, false)] {
            for message in drain(reader) {
                if let Some(shown) = reading::parse_object_spawn(&message)
                    && shown.asset_path.as_deref() == Some(shooter.bullets[0].as_str())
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
                    assert!(speed <= shooter.speed + 1e-3);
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

/// Attacks wear blocks with their ability's power and damage, shown to every player.
#[test]
fn attacks_wear_blocks_with_their_abilitys_power_and_damage() {
    use libretrv_content::tables::{BlockAttack, BlockAttacks};
    let attack = |power, damage| BlockAttack {
        power,
        damage,
        mining_factor: None,
        damage_type: 0,
    };
    let players = crate::world::content::PlayerBuilder::synthetic().with_attacks(
        BlockAttacks::from_entries([
            ("abilities/zq/shot", attack(200, 20)),
            ("abilities/zq/swing", attack(100, 12)),
        ]),
    );
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let blocks = tables::placeholder();
    let model = columns::HubModel::from_entry(&plaza_entry()).unwrap();
    let map = MapStream {
        block_entities: model.block_entities(),
        terrain: model.terrain(&blocks.blocks).unwrap(),
        settings: None,
        objects: Vec::new(),
    };
    let mut f = Fixture::start_with(Some(map), entry, None, FIRST_ID);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    // Alice stands on the grass (50 to wear) and shoots it from her hand.
    let grass = [104, 40, 64];
    f.moved(1, [104.5, 41.0, 64.5]);
    wear_and_changes(&mut f, 1);
    wear_and_changes(&mut f, 2);
    let now = Instant::now();
    let shot = Strike::Shot {
        origin: [104.5, 42.5, 64.5],
        direction: [0.0, -1.0, 0.0],
    };
    // A swing of power 100 leaves grass alone, and an ability trvd knows no attack of hits
    // nothing.
    f.host.attack_blocks(
        SessionId(1),
        Strike::Swing { yaw: Some(0.0) },
        Some(b"abilities/zq/swing"),
        now,
    );
    f.host
        .attack_blocks(SessionId(1), shot.clone(), Some(b"abilities/zq/other"), now);
    f.host.attack_blocks(SessionId(1), shot.clone(), None, now);
    for session in [1, 2] {
        assert_eq!(wear_and_changes(&mut f, session), (vec![], vec![]));
    }
    for (amount, gone) in [(20, false), (20, false), (10, true)] {
        f.host
            .attack_blocks(SessionId(1), shot.clone(), Some(b"abilities/zq/shot"), now);
        for session in [1, 2] {
            let changes = if gone { vec![grass] } else { vec![] };
            assert_eq!(
                wear_and_changes(&mut f, session),
                (vec![(grass, amount, Some(200), Some(41))], changes),
                "session {session}"
            );
        }
    }
}

/// The fixture of `a_level_up_unlocks_its_ability_as_a_new_item_and_keeps_every_other_id`: every
/// class the fixture's knight with a fourth ability (slot type 18) from level 4.
fn fourth_ability_fixture() -> Fixture {
    use crate::world::classes::CLASS_NUMBERS;
    use crate::world::content::PlayerBuilder;
    use crate::world::content::testing::{built, entry};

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
        BaseStats::of(Data::builtin()),
    );
    Fixture::with_hub_entry(Arc::new(entry::hub(players, None)), None, 500)
}

/// A listed class's 0x12A passive P that level 3 unlocks, in place of a stand-in P0 that level
/// takes away, is worn from a level set to 3 and taken off at 2.
#[test]
fn a_passive_its_level_unlocks_is_worn_from_the_level_up_and_off_below_it() {
    use crate::world::content::PlayerBuilder;
    use crate::world::content::testing::{built, entry};
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, BARE_EFFECT_COMPONENT, Effect, EffectBase, EffectDetail,
        ITEM_EFFECTS_USE, ItemEffects, Prefab, Prefabs, UseKind, prefab_key,
    };
    use libretrv_world::progress::ProgressChange;
    const P0: &str = "abilities/zq/p0";
    const P: &str = "abilities/zq/p";
    const MARK: &str = "abilities/zq/p_effect";
    let mut class = built::knight();
    class.abilities = vec![
        (1, built::item(P0, Some(15))),
        (3, built::item(P, Some(15))),
    ];
    class.look.removed = [(3, vec![P0.to_owned()])].into();
    let classes = [(0, built::knight()), (16, class)].into();
    let base = BaseStats::of(Data::builtin());
    let players = PlayerBuilder::from_parts(classes, vec![], vec![], base);
    let worn = AbilityUse {
        path: prefab_key(P),
        components: vec![ITEM_EFFECTS_USE],
        slot_type: Some(15),
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![prefab_key(MARK)],
            casts: false,
        }),
        ..AbilityUse::default()
    };
    let base = EffectBase {
        world_check: true,
        duration: f32::MIN,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let detail = EffectDetail::Bare;
    let mark = Prefab {
        path: prefab_key(MARK),
        components: vec![BARE_EFFECT_COMPONENT],
        effect: Some(Effect {
            component: BARE_EFFECT_COMPONENT,
            base,
            detail,
        }),
        ..Prefab::default()
    };
    let mut content = (*tables::placeholder()).clone();
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([mark]));
    content.abilities = AbilityUses::from_uses(vec![worn])
        .with_class("bard", [P])
        .with_readiness(&content.prefabs);
    let hub = Arc::new(entry::hub(players, Some(16)));
    let mut f = Fixture::start_with_content(None, hub, Some(16), FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let mut set = |f: &mut Fixture, level| {
        let admin = Actor::Admin { uid: 1, pid: 1 };
        let set = ProgressChange::SetLevel(level);
        f.host
            .change_progress(&mut f.store, admin, "level.set", alice, None, set)
            .unwrap();
        drain(&mut to_alice);
        let instance = f.host.registry().instance(f.hub).unwrap();
        let on = instance.effects().on(libretrv_world::EntityId(41));
        on.map(|effect| effect.prefab.clone()).collect::<Vec<_>>()
    };
    assert_eq!(set(&mut f, 3), [prefab_key(MARK)]);
    assert!(set(&mut f, 2).is_empty());
}

/// A subclass from the Subclasses window: checked when it arrives with nothing sent or changed,
/// then answered, shown in 0x14 f8 and the stats, kept over a relog, refused for a class not owned,
/// and named by each class switch.
#[test]
fn a_subclass_is_chosen_answered_stored_and_named_at_each_switch() {
    use crate::world::content::testing::{built, entry};
    use libretrv_content::tables::{ClassGear, Modifier};
    use libretrv_entity::{ComponentView, Val};
    use libretrv_world::subclass::SubclassRefusal;

    // Knights, gunslingers and solarions; new ones start as knights and own what they are given.
    let content = Arc::new(entry::hub(built::builder_of(&[0, 1, 17]), Some(0)));
    let light = |amount| Modifier {
        stat: 39,
        op: 1,
        amount,
        label: "subclassLightTierI".into(),
        flags: 3,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let solarion = ClassGear {
        subclass_stats: [(1, vec![light(5.0)]), (10, vec![light(10.0)])].into(),
        ..ClassGear::default()
    };
    let mut world = Arc::unwrap_or_clone(tables::placeholder());
    world.class_gear = [("solarion".to_owned(), solarion)].into();
    let mut f = Fixture::start_with_content(None, content, Some(0), FIRST_ID, Arc::new(world));
    let alice = f.account("Alice");
    let mut profile = f.store.profile();
    for key in ["knight", "solarion"] {
        profile.grant_class_local(alice, key).unwrap();
    }
    let character = Character {
        class_id: 17,
        level: 10,
        xp: 0,
        prestige: 0,
        gear: None,
    };
    profile.upsert_character_local(alice, &character).unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let alice_s = SessionId(1);
    let f8 = |f: &mut Fixture| {
        let profile = f.host.player_profile(&mut f.store, alice_s).unwrap();
        let body = f.host.entry.class_progress(&profile).unwrap();
        match ComponentView::parse(0x14, &body).unwrap().field(8) {
            Some(Val::List(entries)) => entries,
            other => panic!("f8 {other:?}"),
        }
    };
    let light_of = |f: &Fixture| f.host.registry().stats(alice_s).unwrap().value(39);
    assert_eq!(f8(&mut f), vec![Val::Int(-1); 18]);
    let power_rank = f.host.registry().power_rank(alice_s).unwrap();

    // Taken when it arrives: nothing is sent or changed until its answer.
    let now = Instant::now();
    f.host
        .check_subclass(&mut f.store, alice_s, (0, 17), now)
        .unwrap();
    assert!(drain(&mut to_alice).is_empty());
    assert_eq!(light_of(&f), 0.0);
    // The answer: the subclass named, then 0x14 with f8 and the stats in one update, 5 + 10 Light
    // and 30 power rank under `subclassmods`.
    let frame = f
        .host
        .set_subclass(&mut f.store, alice_s, (0, 17), now)
        .unwrap();
    assert_eq!(frame[0], protocol::subclass_reply(41, 17));
    let own: Vec<u64> = update_components(&frame[1])
        .iter()
        .map(|(wire, _)| *wire)
        .collect();
    assert_eq!(own, [0x14, 0x0e]);
    assert_eq!(f8(&mut f)[0], Val::Int(17));
    assert_eq!(light_of(&f), 15.0);
    assert_eq!(f.host.registry().power_rank(alice_s), Some(power_rank + 30));

    // Refused: again within 0.5 s, a class not owned.
    let later = now + Duration::from_secs(1);
    let refused =
        |f: &mut Fixture, asked, at| f.host.check_subclass(&mut f.store, alice_s, asked, at);
    assert!(matches!(
        refused(&mut f, (0, 17), now),
        Err(SubclassRefused::Refused(SubclassRefusal::Unchanged))
    ));
    assert!(matches!(
        refused(&mut f, (17, 0), now),
        Err(SubclassRefused::Refused(SubclassRefusal::TooSoon))
    ));
    assert!(matches!(
        refused(&mut f, (0, 1), later),
        Err(SubclassRefused::Refused(SubclassRefusal::NotOwned(_)))
    ));

    // A switch names the new class's subclass: none for the solarion, the solarion back.
    let away = f.host.switch_class(&mut f.store, alice_s, 17).unwrap();
    assert_eq!((away.subclass, light_of(&f)), (-1, 0.0));
    let back = f.host.switch_class(&mut f.store, alice_s, 0).unwrap();
    assert_eq!((back.subclass, light_of(&f)), (17, 15.0));

    // Kept over a relog.
    f.host.leave(&mut f.store, alice_s);
    let (_, _) = f.join(1, alice, 41);
    assert_eq!(f8(&mut f)[0], Val::Int(17));
    assert_eq!(light_of(&f), 15.0);
}

/// The subclass's passive on the bar: at its own slot, bound at slot type 34, worn to every player
/// of the world; a switch tells its cooldowns apart from its update and none for the passive; a
/// `SetSubclass` replaces that slot alone, answered in one update in the official order, and the
/// passive's tier follows the subclass's own power rank.
#[test]
fn a_subclass_passive_takes_its_slot_and_tier_and_keeps_every_other_id() {
    use crate::world::content::PlayerBuilder;
    use crate::world::content::testing::{built, entry};
    use libretrv_content::tables::{
        APPLY_EFFECTS_COMPONENT, AbilityUse, AbilityUses, ApplyEffects, BARE_EFFECT_COMPONENT,
        Condition, Effect, EffectBase, EffectDetail, ITEM_EFFECTS_USE, ItemEffects, Prefab,
        Prefabs, REQUIREMENTS_COMPONENT, Requirements, UseKind, prefab_key,
    };
    use libretrv_entity::{ComponentView, Val};
    use libretrv_world::stats::{Granted, power_rank_modifier};

    // The install's names: each passive wears a chooser of two tiers, one per power rank band.
    const GUNSLINGER: &str = "abilities/subclass/gun_slinger/gun_slinger";
    const GS_CHOOSER: &str = "abilities/subclass/gun_slinger/gun_slinger_effect_tier_chooser";
    const KNIGHT: &str = "abilities/subclass/knight/knight";
    const KN_CHOOSER: &str = "abilities/subclass/knight/knight_defense_effect_tier_chooser";
    const KN_TIER1: &str = "abilities/subclass/knight/knight_effect_defense_tier1";
    const KN_TIER2: &str = "abilities/subclass/knight/knight_effect_defense_tier2";
    const GS_TIER1: &str = "abilities/subclass/gun_slinger/gun_slinger_effect_tier1";
    const GS_TIER2: &str = "abilities/subclass/gun_slinger/gun_slinger_effect_tier2";
    let base = EffectBase {
        world_check: true,
        duration: f32::MIN,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    // Each tier and the gunslinger's chooser have a shape (0x2C), so their holder's clients are
    // told of them, as of the install's; the knight's chooser has none.
    let held = |path: &str, component, detail, band: Option<(i64, i64, i64)>| Prefab {
        path: prefab_key(path),
        components: [component]
            .into_iter()
            .chain((band.is_some() || path == GS_CHOOSER).then_some(0x2c))
            .chain(band.map(|_| REQUIREMENTS_COMPONENT))
            .collect(),
        effect: Some(Effect {
            component,
            base: base.clone(),
            detail,
        }),
        requirements: band.map(|(low, high, mode)| Requirements {
            conditions: vec![Condition::SubclassPowerRank { low, high, mode }],
            of_controller: false,
        }),
        ..Prefab::default()
    };
    let chooser = |path, tiers: [&str; 2]| {
        let list = ApplyEffects {
            effects: tiers.map(prefab_key).to_vec(),
            held: true,
            ends_children: true,
            ..ApplyEffects::default()
        };
        held(
            path,
            APPLY_EFFECTS_COMPONENT,
            EffectDetail::Apply(list),
            None,
        )
    };
    let tier = |path, band| held(path, BARE_EFFECT_COMPONENT, EffectDetail::Bare, Some(band));
    let passive = |path: &str, chooser: &str| AbilityUse {
        path: prefab_key(path),
        components: vec![ITEM_EFFECTS_USE],
        slot_type: Some(34),
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![prefab_key(chooser)],
            casts: true,
        }),
        ..AbilityUse::default()
    };
    let mut content = (*tables::placeholder()).clone();
    let chain = [
        chooser(GS_CHOOSER, [GS_TIER1, GS_TIER2]),
        tier(GS_TIER1, (0, 4_999, 1)),
        tier(GS_TIER2, (5_000, 9_999, 2)),
        chooser(KN_CHOOSER, [KN_TIER1, KN_TIER2]),
        tier(KN_TIER1, (0, 4_999, 1)),
        tier(KN_TIER2, (5_000, 9_999, 2)),
    ];
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(chain));
    content.abilities = AbilityUses::from_uses(vec![
        passive(GUNSLINGER, GS_CHOOSER),
        passive(KNIGHT, KN_CHOOSER),
    ])
    .with_subclass_passive("gunslinger", GUNSLINGER)
    .with_subclass_passive("knight", KNIGHT)
    .with_readiness(&content.prefabs);
    // Knights, gunslingers and solarions, the first two with their passives.
    let classes = [0, 1, 17].map(|class| {
        let mut body = built::knight_of(class);
        body.subclass_item = [(0, KNIGHT), (1, GUNSLINGER)]
            .into_iter()
            .find(|(of, _)| *of == class)
            .map(|(_, path)| built::item(path, Some(34)));
        (class, body)
    });
    let generic = vec![
        built::item("ability_dodge", Some(20)),
        built::item("abilities/jump/multi", Some(40)),
    ];
    let base_stats = BaseStats::of(Data::builtin());
    let players = PlayerBuilder::from_parts(classes.into(), generic, vec![], base_stats);
    let hub = Arc::new(entry::hub(players, Some(0)));
    let mut f = Fixture::start_with_content(None, hub, Some(0), FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let mut profile = f.store.profile();
    for key in ["knight", "gunslinger", "solarion"] {
        profile.grant_class_local(alice, key).unwrap();
    }
    let character = Character {
        class_id: 17,
        level: 10,
        xp: 0,
        prestige: 0,
        gear: None,
    };
    profile.upsert_character_local(alice, &character).unwrap();
    // A knight and a solarion, each with a gunslinger subclass.
    let kept = BTreeMap::from([(0_i64, 1_i64), (17, 1)]);
    let key = super::subclass::SUBCLASSES_KEY;
    f.host.store_extra(&mut f.store, alice, key, &kept).unwrap();
    let (mut to_bob, _) = f.join(2, bob, 42);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let alice_s = SessionId(1);
    let on_alice = |f: &Fixture| -> Vec<String> {
        let instance = f.host.registry().instance(f.hub).unwrap();
        let on = instance.effects().on(libretrv_world::EntityId(41));
        on.map(|effect| effect.prefab.clone()).collect()
    };
    let bar = |f: &Fixture| f.host.usable_bar(alice_s).unwrap();
    let bound = |f: &mut Fixture| {
        let profile = f.host.player_profile(&mut f.store, alice_s).unwrap();
        let body = f
            .host
            .entry
            .players()
            .equipment_body(&profile, None)
            .unwrap();
        match ComponentView::parse(0x84, &body).unwrap().field(0) {
            Some(Val::List(bindings)) => bindings[34].clone(),
            other => panic!("0x84 f0 {other:?}"),
        }
    };
    let slot_of = |bar: &[(String, u64)], path: &str| bar.iter().position(|(p, _)| p == path);

    // The gunslinger's passive at a slot of its own, bound at slot type 34, its chooser and tier
    // worn (in the entity Bob is shown).
    let joined = bar(&f);
    let at = slot_of(&joined, GUNSLINGER).expect("the passive on the bar");
    // Bar slot 5, after two class abilities, two generic ones and the launcher's: global slot 405
    // (FACT, `FUN_1408d5060`).
    assert_eq!(bound(&mut f), Val::Int(405));
    let worn = on_alice(&f);
    assert!(worn.contains(&prefab_key(GS_CHOOSER)) && worn.contains(&prefab_key(GS_TIER1)));
    assert!(!worn.contains(&prefab_key(GS_TIER2)), "{worn:?}");

    // A switch to the solarion of the same subclass keeps the passive and its id. Its cooldowns
    // come apart from the switch's update and none is the passive's (OBSERVED aw: a switch with a
    // subclass told 0x112 0.85 s later in an update of its own, the class's abilities and the
    // flask in it, not the slot-34 item).
    let switch = f.host.switch_class(&mut f.store, alice_s, 17).unwrap();
    assert_eq!(switch.subclass, 1);
    let switched = bar(&f);
    assert_eq!(
        switched[slot_of(&switched, GUNSLINGER).unwrap()],
        joined[at]
    );
    let own = update_components(&switch.own_update().unwrap());
    assert!(own.iter().all(|(wire, _)| *wire != 0x112));
    let told = with_own(&switch, drain(&mut to_alice));
    let started = cooldowns_started(&told, 41);
    assert!(
        started
            .iter()
            .all(|(path, _)| *path != prefab_key(GUNSLINGER))
    );

    // The knight as its subclass: that slot alone takes the knight's passive under a fresh id,
    // and Bob is told of its effects.
    drain(&mut to_bob);
    let now = Instant::now() + Duration::from_secs(1);
    f.host
        .check_subclass(&mut f.store, alice_s, (17, 0), now)
        .unwrap();
    let frame = f
        .host
        .set_subclass(&mut f.store, alice_s, (17, 0), now)
        .unwrap();
    // One update after the reply, in the official answer's order (OBSERVED aw); neither subclass
    // has stat rows here, so no 0x0E follows the effects.
    let mut own: Vec<u64> = update_components(&frame[1])
        .iter()
        .map(|(w, _)| *w)
        .collect();
    own.dedup();
    assert_eq!((frame.len(), own), (2, vec![0x194, 0x84, 0x14, 0x102]));
    let (added, _) = f1_patches(&drain(&mut to_bob), 41);
    let added: Vec<&str> = added.iter().map(|(_, path, _)| path.as_str()).collect();
    assert_eq!(added, [prefab_key(KN_TIER1)]);
    let chosen = bar(&f);
    let (path, id) = &chosen[slot_of(&chosen, KNIGHT).expect("the knight's passive")];
    assert!(path == KNIGHT && !switched.iter().any(|(_, old)| old == id));
    let others = |bar: &[(String, u64)]| -> Vec<(String, u64)> {
        let others = bar.iter().filter(|(p, _)| p != GUNSLINGER && p != KNIGHT);
        others.cloned().collect()
    };
    assert_eq!(others(&chosen), others(&switched));
    // Its tier by the knight's own power rank, under 5,000, then past it.
    let rank = f
        .host
        .registry()
        .class_power_rank(alice_s, ClassId(0))
        .unwrap();
    assert!(rank < 5_000, "{rank}");
    let worn = on_alice(&f);
    assert!(!worn.contains(&prefab_key(GS_CHOOSER)), "{worn:?}");
    assert!(worn.contains(&prefab_key(KN_TIER1)) && !worn.contains(&prefab_key(KN_TIER2)));
    let raised = vec![power_rank_modifier(5_000, "zq_bonus")];
    let events = (f.host.registry).set_granted(alice_s, Granted::Bonuses, raised);
    f.host.route(events.unwrap(), None);
    let worn = on_alice(&f);
    assert!(worn.contains(&prefab_key(KN_TIER2)) && !worn.contains(&prefab_key(KN_TIER1)));
    assert!(worn.contains(&prefab_key(KN_CHOOSER)), "{worn:?}");
}

/// The star chart's requests, on a made-up copy of its Cubesly path under the install's names: the
/// first touch makes the status with its three roots, keys unlock a major star and pay its claim,
/// spheres light the stars each after its parent, the Minor Star of Light puts its 50 Light on, a
/// relog keeps it all, and one key refunds the chart, its spheres back, its effects ended and its
/// paths kept.
#[test]
fn the_star_chart_unlocks_upgrades_and_refunds_through_its_requests() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::net_event::ProgressionAsk::{self, Refund, Touch, Unlock, Upgrade};
    use libretrv_content::tables::{
        Claim, Claims, EffectDetail, Grant, ItemCatalog, ItemDef, Material, Modifier, Node, Param,
        Prefabs, ProgressionSystem, ProgressionSystems, Requirement, Root, STAT_EFFECT_COMPONENT,
        StatEffect, Upgrade as Star, prefab_key,
    };
    use libretrv_entity::{ComponentView, Obj, ObjectBuilder, Val};
    use libretrv_world::inventory::ContainerKind;

    const KEY: &str = "item/currency/progression/progression_branch_unlock";
    const SPHERE: &str = "item/currency/progression/progression_node_unlock";
    const FRAGMENT: &str = "item/dragon/egg/zq_balefire_fragment";
    const CLAIM: &str = "progression_balefire_dragon_fragment";
    const LIGHT: &str = "abilities/progression/pve/b.0.a.1.a.1_light_node_unlock_statmod";
    const STAR: &str = "gl.pve.b.0.a.1.a.1";
    let cost = |prefab: &str, count| {
        vec![Material {
            prefab: prefab.to_owned(),
            count,
        }]
    };
    let needs = |node: &str, tree: &str| {
        let text = |text: &str| Param::Text(text.to_owned());
        Some(Requirement {
            kind: "progression".to_owned(),
            fields: vec![(0, text("standard")), (1, text(node)), (2, text(tree))],
            children: Vec::new(),
        })
    };
    let node = |cost, requirement, auto_unlock| Node {
        cost,
        requirement,
        auto_unlock,
        ..Node::default()
    };
    let major = |keys, requirement| Node {
        unlock_claims: vec![CLAIM.to_owned()],
        ..node(cost(KEY, keys), requirement, false)
    };
    let roots = ["gl.gathering", "gl.pve", "gl.combat"];
    let chain = [
        "gl.pve",
        "gl.pve.b",
        "gl.pve.b.0",
        "gl.pve.b.0.a",
        "gl.pve.b.0.a.1",
    ];
    let chain = chain.iter().chain(&["gl.pve.b.0.a.1.a", STAR]);
    let mut nodes: BTreeMap<String, Node> = roots
        .iter()
        .map(|root| (root.to_string(), node(Vec::new(), None, true)))
        .collect();
    nodes.extend([
        ("gl.pve.b".to_owned(), node(Vec::new(), None, true)),
        ("gl.pve.b.0".to_owned(), major(3, needs("", "gl.pve"))),
        (
            "gl.pve.b.0.a".to_owned(),
            node(Vec::new(), needs("gl.pve.b.0", ""), true),
        ),
        (
            "gl.pve.b.0.a.1".to_owned(),
            node(Vec::new(), needs("gl.pve.b.0.a", ""), true),
        ),
        (
            "gl.pve.b.0.a.1.a".to_owned(),
            major(30, needs("gl.pve.b.0", "")),
        ),
        (
            STAR.to_owned(),
            node(Vec::new(), needs("gl.pve.b.0.a.1.a", ""), true),
        ),
    ]);
    let chain: Vec<&str> = chain.copied().collect();
    let mut upgrades: BTreeMap<String, Star> = roots
        .iter()
        .map(|root| {
            (
                root.to_string(),
                Star {
                    root: root.to_string(),
                    ..Star::default()
                },
            )
        })
        .collect();
    for pair in chain.windows(2) {
        let star = Star {
            cost: cost(SPHERE, 1),
            parent: Some(pair[0].to_owned()),
            root: "gl.pve".to_owned(),
            grant: if pair[1] == STAR {
                Grant::Effects(vec![prefab_key(LIGHT)])
            } else {
                Grant::Nothing
            },
            ..Star::default()
        };
        upgrades.insert(pair[1].to_owned(), star);
        let parent = upgrades.get_mut(pair[0]).unwrap();
        parent.children.push(pair[1].to_owned());
    }
    let chart = ProgressionSystem {
        name: "standard".to_owned(),
        roots: (roots.iter())
            .map(|root| Root {
                node: root.to_string(),
                at_creation: true,
            })
            .collect(),
        unlock_cap: -1,
        upgrade_cap: -1,
        downgrade: false,
        reset_mode: 0,
        reset_cost: cost(KEY, 1),
        nodes,
        upgrades,
    };
    let light = Modifier {
        stat: 39,
        op: 1,
        amount: 50.0,
        label: "progression_gl_physdmg_unlock".into(),
        flags: 3,
        ..Modifier::read(&Default::default())
    };
    let stats = EffectDetail::Stats(StatEffect {
        modifiers: vec![light],
        holder_is_source: false,
    });
    let effect = effect_prefab(LIGHT, vec![STAT_EFFECT_COMPONENT], -1.0, stats);
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = [
        item(KEY, "Currency"),
        item(SPHERE, "Currency"),
        item(FRAGMENT, "Items"),
    ];
    let fragment = Obj::new()
        .with(0, Val::Str(FRAGMENT.into()))
        .with(1, Val::Int(1));
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    object
        .set_in(1, 0, Val::List(vec![Val::Obj(fragment)]))
        .unwrap();
    let template = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(FRAGMENT.into(), 1)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    let mut content = Arc::unwrap_or_clone(tables::placeholder())
        .with_items(ItemCatalog::from_items(Vec::from(items)));
    content.claims = Claims::from_claims([(CLAIM.to_owned(), template)]);
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([effect]));
    content.progression = ProgressionSystems {
        systems: [("standard".to_owned(), chart)].into(),
    };
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(
        classes,
        StoreData::builtin(),
        f.host.registry().content(),
        &players,
    );
    f.host.set_catalog(Arc::new(catalog.unwrap()));
    let alice = f.account("Alice");
    let held = [(KEY, 34), (SPHERE, 6)].map(|(prefab, count)| libretrv_store::ItemRow {
        container: ContainerKind::Currency.index(),
        slot: if prefab == KEY { 0 } else { 1 },
        prefab: prefab.into(),
        count,
        data: None,
    });
    f.store.items().write(alice, &held, &[]).unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let alice_s = SessionId(1);
    let ask = |f: &mut Fixture, ask: ProgressionAsk| {
        f.host.progression(&mut f.store, alice_s, "standard", &ask);
    };
    let count = |f: &Fixture, prefab| {
        let inventory = f.host.registry().inventory(alice_s).unwrap();
        inventory.crafting_count(prefab)
    };
    let light_of = |f: &Fixture| f.host.registry().stats(alice_s).unwrap().value(39);
    // 0x7E8 f1's standard status in the frame, its upgrades (f0) and open nodes (f1).
    let shown = |frame: &[RawMessage]| {
        let body = deltas(frame, 41, protocol::PROGRESSION_COMPONENT)
            .pop()
            .unwrap();
        let view = ComponentView::parse_delta(protocol::PROGRESSION_COMPONENT, &body).unwrap();
        let Some(Val::StrMap(systems)) = view.get(0, 1) else {
            panic!("no f1 in {body:?}");
        };
        let [(name, Val::Obj(status))] = &systems[..] else {
            panic!("{systems:?}");
        };
        let list = |num| match status.get(0, num) {
            Some(Val::List(ids)) => ids.iter().map(|id| format!("{id:?}")).collect::<Vec<_>>(),
            other => panic!("f{num} {other:?}"),
        };
        assert_eq!(name, "standard");
        (list(0), list(1))
    };
    let quoted = |ids: &[&str]| -> Vec<String> {
        ids.iter()
            .map(|id| format!("{:?}", Val::Str((*id).to_owned())))
            .collect()
    };
    let refresh_alone = |frames: Vec<Vec<RawMessage>>| {
        assert_eq!(
            frames.iter().map(|frame| names(frame)).collect::<Vec<_>>(),
            [["ClientRefreshProgressionUI"]]
        );
    };
    let base = light_of(&f);

    // The first touch makes the status with its three roots; the second sends nothing.
    ask(&mut f, Touch);
    let frames = drain_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    assert_eq!(names(frame).last().unwrap(), "ClientRefreshProgressionUI");
    assert_eq!(shown(frame).0, quoted(&roots));
    ask(&mut f, Touch);
    assert!(drain(&mut to_alice).is_empty());

    // Three keys unlock the major star and pay its claim, after the answer's frame.
    ask(&mut f, Unlock("gl.pve.b.0".into()));
    let frames = drain_frames(&mut to_alice);
    assert_eq!(
        names(&frames[0]).last().unwrap(),
        "ClientRefreshProgressionUI"
    );
    assert!(
        shown(&frames[0])
            .1
            .contains(&quoted(&["gl.pve.b.0.a.1"])[0])
    );
    assert_eq!((count(&f, KEY), count(&f, FRAGMENT)), (31, 1));
    // Spheres light the stars along the path, each after its parent.
    for star in &chain[1..5] {
        ask(&mut f, Upgrade((*star).into()));
    }
    assert_eq!(count(&f, SPHERE), 2);
    drain(&mut to_alice);
    ask(&mut f, Unlock("gl.pve.b.0.a.1.a".into()));
    drain(&mut to_alice);
    ask(&mut f, Upgrade(STAR.into()));
    refresh_alone(drain_frames(&mut to_alice));
    ask(&mut f, Upgrade("gl.pve.b.0.a.1.a".into()));
    drain(&mut to_alice);
    ask(&mut f, Upgrade(STAR.into()));
    let frames = drain_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    assert_eq!(names(frame).last().unwrap(), "ClientRefreshProgressionUI");
    let added = map_patches(frame, 41, 1).0;
    assert!(added.iter().any(|(_, path, _)| *path == prefab_key(LIGHT)));
    assert_eq!((light_of(&f) - base, count(&f, SPHERE)), (50.0, 0));
    let sheet = f.host.registry().stats(alice_s).unwrap();
    let labels = sheet.modifiers().values().map(|m| m.label.as_str());
    assert_eq!(
        labels
            .filter(|l| *l == "progression_gl_physdmg_unlock")
            .count(),
        1
    );

    // A relog keeps the status and its Light.
    f.host.leave(&mut f.store, alice_s);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    assert_eq!(light_of(&f) - base, 50.0);
    let profile = f.host.own_profile(&mut f.store, alice_s).unwrap();
    let held: Vec<&str> = profile.progression[0]
        .1
        .upgrades
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(held, [&roots[..], &chain[1..]].concat());

    // One key refunds it: the spheres back, the Light gone, the paths kept, the roots again.
    ask(&mut f, Refund);
    let frames = drain_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    assert_eq!(names(frame).last().unwrap(), "ClientRefreshProgressionUI");
    assert_eq!(shown(frame).0, quoted(&roots));
    assert!(!map_patches(frame, 41, 1).1.is_empty());
    assert_eq!((count(&f, KEY), count(&f, SPHERE)), (0, 6));
    assert_eq!(light_of(&f), base);
    let status = &f.host.members[&alice_s].progression["standard"];
    assert_eq!(status.unlocked, ["gl.pve.b.0", "gl.pve.b.0.a.1.a"]);
    // Without a key, the next refund gets the refresh alone.
    ask(&mut f, Refund);
    refresh_alone(drain_frames(&mut to_alice));
}

/// A merchant data/merchants.yaml names sells from its spawn's own inline catalog: its
/// interaction stands, a purchase takes the price and gives the item in one frame with 0xA6 f15
/// and `OnPurchaseCompleted (offer, true)`, up to the offer's limit; a purchase it cannot pay,
/// one past the limit and one after `NotifyFinished` get `(offer, false)` alone; another 0x218
/// holder's interaction is cancelled; f15 goes in the entry only once the account bought.
#[test]
fn a_named_merchant_sells_from_its_own_catalog_up_to_its_limit() {
    use crate::world::content::EntryContext;
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_entity::{Body, EntityBuilder, EntityView, Obj, Val};
    use libretrv_store::WorldKind;
    use libretrv_world::inventory::ContainerKind;

    const ECHOES: &str = "item/currency/progression/progression_essence";
    const SPHERE: &str = "item/currency/progression/progression_node_unlock";
    const KEY: &str = "purchase_nodes_2";
    let (celestial, other) = (900_001_u64, 900_002_u64);
    // A form-B spawn of `prefab` whose 0x218 holds one catalog: a sphere for 1,100 echoes, limit 2.
    let spawn = |id: u64, prefab: &str| {
        let requirement = Obj::new()
            .with(0, Val::Str("none".into()))
            .with(1, Val::Obj(Obj::new()));
        let offer = Obj::new()
            .with(0, Val::Str(SPHERE.into()))
            .with(1, Val::Int(1))
            .with(2, Val::Str(ECHOES.into()))
            .with(3, Val::Int(1_100))
            .with(6, Val::Str(KEY.into()))
            .with(11, Val::Str(KEY.into()))
            .with(17, Val::Obj(requirement));
        let limit = Val::Obj(Obj::new().with(0, Val::Int(2)));
        let catalog = Obj::new()
            .with(0, Val::List(vec![Val::Obj(offer)]))
            .with(1, Val::StrMap(vec![(KEY.into(), limit)]))
            .with(4, Val::Int(-1));
        let mut store = Body::new(0x218).unwrap();
        store
            .set_in(1, 0, Val::List(vec![Val::Obj(catalog)]))
            .unwrap();
        let mut own = Body::new(0x00).unwrap();
        own.set_in(0, 0, Val::Str(prefab.into())).unwrap();
        let mut entity = EntityBuilder::new(0x58, i64::try_from(id).unwrap());
        entity.push(&own).push(&store);
        wire::WorldSpawnEntity {
            entity_id: Some(id),
            entity: entity.assemble().into(),
            ..wire::WorldSpawnEntity::default()
        }
    };
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = entry.with_spawn(spawn(celestial, "npc/chloromancer_progression_hub"));
    let entry = entry.with_spawn(spawn(other, "npc/merchant_geode"));
    let item = |path: &str| ItemDef {
        category: "Currency".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![item(ECHOES), item(SPHERE)]);
    let content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let mut f =
        Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    for (account, echoes) in [(alice, 2_300), (bob, 1_100)] {
        let held = libretrv_store::ItemRow {
            container: ContainerKind::Currency.index(),
            slot: 0,
            prefab: ECHOES.into(),
            count: echoes,
            data: None,
        };
        f.store.items().write(account, &[held], &[]).unwrap();
    }
    let (alice_s, bob_s) = (SessionId(1), SessionId(2));
    // 0xA6 f15 of Alice's own entity at an entry.
    let entry_counts = |f: &mut Fixture| {
        let profile = f.host.own_profile(&mut f.store, alice_s).unwrap();
        let mut at = EntryContext::new(f.hub.0, "hub", WorldKind::Hub, alice.0, 9, 41, [0; 3]);
        at = at.with_profile(profile, Vec::new());
        let loaded = f.host.entry.player_loaded_messages(&at);
        let own = (loaded.iter())
            .find(|m| m.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID)
            .unwrap();
        let blob = own.field(2).unwrap().value.as_bytes().unwrap();
        let entity = EntityView::parse(blob).unwrap();
        let store = entity.component(protocol::STORE_COMPONENT).unwrap();
        store.get(0, protocol::NPC_PURCHASES_FIELD)
    };
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    assert_eq!(entry_counts(&mut f), None);
    let count = |f: &Fixture, session, prefab| {
        let inventory = f.host.registry().inventory(session).unwrap();
        inventory.crafting_count(prefab)
    };
    let buy = |f: &mut Fixture, session| f.host.purchase(&mut f.store, session, 0, 0);
    let interact = |f: &mut Fixture, session, subject: u64, counter| {
        let subject = i64::try_from(subject).unwrap();
        f.host
            .world_interaction(&mut f.store, session, subject, counter);
    };
    let answer = |own, ok| protocol::purchase_completed(own, 0, ok);
    // The one frame of a purchase: its answer last, and 0xA6 f15 before it.
    let bought = |reader: &mut OutboxReader| {
        let frames = drain_frames(reader);
        let [frame] = &frames[..] else {
            panic!("{} frames", frames.len());
        };
        assert_eq!(frame.last(), Some(&answer(41, true)));
        let bodies = deltas(frame, 41, protocol::STORE_COMPONENT);
        let view = libretrv_entity::ComponentView::parse_delta(0xa6, &bodies[0]).unwrap();
        view.get(0, protocol::NPC_PURCHASES_FIELD)
    };
    let shown = |n| {
        let element = Val::Obj(Obj::new().with(0, Val::Int(n)));
        Some(Val::StrMap(vec![(KEY.into(), element)]))
    };

    // Before its store is open a purchase is refused; the Celestial's interaction stands.
    buy(&mut f, alice_s);
    assert_eq!(drain(&mut to_alice), [answer(41, false)]);
    interact(&mut f, alice_s, celestial, 7);
    assert!(drain(&mut to_alice).is_empty());
    // Two purchases take 1,100 echoes each and give a sphere each, the count shown in f15.
    buy(&mut f, alice_s);
    assert_eq!(bought(&mut to_alice), shown(1));
    buy(&mut f, alice_s);
    assert_eq!(bought(&mut to_alice), shown(2));
    let held = |f: &Fixture, session| (count(f, session, ECHOES), count(f, session, SPHERE));
    assert_eq!(held(&f, alice_s), (100, 2));
    // The third is past the limit: refused alone, nothing changed.
    buy(&mut f, alice_s);
    assert_eq!(drain(&mut to_alice), [answer(41, false)]);
    assert_eq!(held(&f, alice_s), (100, 2));

    // Bob's store closes at NotifyFinished; opened again it sells him one, and a second he
    // cannot pay for is refused.
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_bob);
    drain(&mut to_alice);
    interact(&mut f, bob_s, celestial, 3);
    f.host.close_merchant(bob_s);
    buy(&mut f, bob_s);
    assert_eq!(drain(&mut to_bob), [answer(42, false)]);
    interact(&mut f, bob_s, celestial, 4);
    buy(&mut f, bob_s);
    let frames = drain_frames(&mut to_bob);
    assert_eq!(frames[0].last(), Some(&answer(42, true)));
    assert_eq!(held(&f, bob_s), (0, 1));
    buy(&mut f, bob_s);
    assert_eq!(drain(&mut to_bob), [answer(42, false)]);
    assert_eq!(held(&f, bob_s), (0, 1));

    // Another holder of 0x218 is not served: its interaction is cancelled.
    drain(&mut to_alice);
    interact(&mut f, alice_s, other, 9);
    assert_eq!(drain(&mut to_alice), [protocol::cancel_interaction(41, 9)]);
    drain(&mut to_bob);

    // The counts are kept: after a relog the entry shows them, and the limit still holds.
    f.host.leave(&mut f.store, alice_s);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    assert_eq!(entry_counts(&mut f), shown(2));
    interact(&mut f, alice_s, celestial, 10);
    buy(&mut f, alice_s);
    assert_eq!(drain(&mut to_alice), [answer(41, false)]);
}

#[test]
fn an_admins_level_set_is_shown_as_a_level_up_and_back_down_in_place() {
    use libretrv_world::progress::ProgressChange;

    let mut f = fourth_ability_fixture();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    let wires = |message: &RawMessage| -> Vec<u64> {
        update_components(message)
            .iter()
            .map(|(wire, _)| *wire)
            .collect()
    };
    let before = f.host.own_ids(EntityId(41)).embedded;
    // Up to level 4: the experience it takes, the level up, the fourth ability unlocked under a
    // fresh id, then the stats; Bob sees the level up and the ability.
    let made = f
        .host
        .change_progress(
            &mut f.store,
            admin,
            "level.set",
            alice,
            None,
            ProgressChange::SetLevel(4),
        )
        .unwrap();
    assert!(made.online && made.active);
    assert_eq!(
        (made.before.level, made.after.level, made.gained),
        (1, 4, 180)
    );
    let own = drain_frames(&mut to_alice);
    let seen = drain_frames(&mut to_bob);
    assert_eq!(
        names(&own[0]),
        ["GrantExperience", "ApplyLevelUpEffects", update.as_str()]
    );
    assert_eq!(wires(&own[0][2]), [0x194, 0x84, 0x14]);
    assert_eq!(names(&seen[0]), ["ApplyLevelUpEffects", update.as_str()]);
    assert_eq!(wires(&seen[0][1]), [0x194, 0x84]);
    for frames in [&own, &seen] {
        assert_eq!(frames.len(), 2);
        assert_eq!(wires(&frames[1][0]), [0x0e]);
    }
    let after = f.host.own_ids(EntityId(41)).embedded;
    let changed: Vec<usize> = (0..before.len())
        .filter(|&r| before[r] != after[r])
        .collect();
    assert_eq!(changed, [2]);
    assert_eq!(f.host.registry().power_rank(SessionId(1)), Some(60));
    // Back down to 2: no experience, no level up, the ability locked again under a fresh id.
    let made = f
        .host
        .change_progress(
            &mut f.store,
            admin,
            "level.set",
            alice,
            None,
            ProgressChange::SetLevel(2),
        )
        .unwrap();
    assert_eq!((made.after.level, made.gained), (2, 0));
    let own = drain_frames(&mut to_alice);
    let seen = drain_frames(&mut to_bob);
    assert_eq!(names(&own[0]), [update.as_str()]);
    assert_eq!(wires(&own[0][0]), [0x194, 0x84, 0x14]);
    assert_eq!(names(&seen[0]), [update.as_str()]);
    assert_eq!(wires(&seen[0][0]), [0x194, 0x84]);
    let again = f.host.own_ids(EntityId(41)).embedded;
    assert_ne!(again[2], after[2]);
    assert_eq!(again[..2], after[..2]);
    assert_eq!(again[3..], after[3..]);
    assert_eq!(f.host.registry().power_rank(SessionId(1)), Some(30));
    let stored: Vec<(u32, i64)> = f
        .store
        .profile()
        .load(alice)
        .unwrap()
        .characters
        .into_iter()
        .map(|row| (row.value.level, row.value.xp))
        .collect();
    assert_eq!(stored, [(2, 0)]);
    let audit = f.store.audit().tail(2, Some("level.")).unwrap();
    assert_eq!(audit.len(), 2);
    assert_eq!(
        audit[1].target.as_deref(),
        Some(format!("account:{}", alice.0).as_str())
    );
}

#[test]
fn an_admins_experience_reaches_a_named_class_and_an_account_in_no_world() {
    use libretrv_world::progress::ProgressChange;

    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let catalog = f.host.registry().content().classes.clone();
    let active = f
        .host
        .registry()
        .world_of(SessionId(1))
        .and_then(|world| f.host.registry().instance(world)?.player(SessionId(1)))
        .unwrap()
        .class;
    let other = catalog
        .iter()
        .find(|entry| entry.id != active && f.host.classes().wire(entry.id).is_some())
        .unwrap()
        .key
        .clone();
    // Another class than the active one: its progress shows in the class progression alone.
    let made = f
        .host
        .change_progress(
            &mut f.store,
            admin,
            "xp.grant",
            alice,
            Some(&other),
            ProgressChange::Gain(65),
        )
        .unwrap();
    assert!(!made.active);
    assert_eq!((made.after.level, made.after.xp, made.gained), (3, 5, 65));
    let own = drain_frames(&mut to_alice);
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    assert_eq!(own.len(), 1);
    assert_eq!(names(&own[0]), [update.as_str()]);
    // The active class: GrantExperience and its progression, no level up below 20.
    f.host
        .change_progress(
            &mut f.store,
            admin,
            "xp.grant",
            alice,
            None,
            ProgressChange::Gain(7),
        )
        .unwrap();
    let own = drain_frames(&mut to_alice);
    assert_eq!(names(&own[0]), ["GrantExperience", update.as_str()]);
    // An unknown class is refused; an account in no world has its progress stored.
    assert!(matches!(
        f.host.change_progress(
            &mut f.store,
            admin,
            "xp.grant",
            alice,
            Some("nosuchclass"),
            ProgressChange::Gain(1),
        ),
        Err(ProgressRefusal::UnknownClass(_))
    ));
    f.host.leave(&mut f.store, SessionId(1));
    let made = f
        .host
        .change_progress(
            &mut f.store,
            admin,
            "xp.grant",
            alice,
            Some(&other),
            ProgressChange::Gain(120),
        )
        .unwrap();
    assert!(!made.online);
    assert_eq!((made.before.level, made.before.xp), (3, 5));
    assert_eq!((made.after.level, made.after.xp), (4, 5));
    let (_, _) = f.join(1, alice, 41);
    let wire_other = f
        .host
        .classes()
        .wire(catalog.by_key(&other).unwrap().id)
        .unwrap();
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert_eq!(
        profile.progress_of(wire_other),
        libretrv_world::Progress::at(4, 5)
    );
}

/// A community chest is shared and shown to a newcomer with what it holds.
#[test]
fn a_community_chest_is_shared_and_shown_with_what_it_holds() {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_world::chests::ChestMove;
    use libretrv_world::inventory::ContainerKind;

    const POTION: &str = "item/zq_potion";
    let items = ItemCatalog::from_items(vec![ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(POTION)
    }]);
    let content = Arc::new(Arc::unwrap_or_clone(tables::placeholder()).with_items(items));
    let entry = Arc::new(HubEntry::synthetic(None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, content);
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    f.step(2, [40.0, 0.0, 2.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();
    let chest_item = tables::PLACEHOLDER_OBJECTS[2].0;
    let cell = [f.spawn[0] as i32 + 41, 85, f.spawn[2] as i32];
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(chest_item, cell, 0),
        now,
    );
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    let chest = EntityId(spawns[0].entity);
    drain(&mut to_bob);
    f.host
        .grant_items(
            &mut f.store,
            Actor::server(),
            "inventory.grant",
            alice,
            &[libretrv_world::ItemStack::new(POTION, 5)],
            "test",
        )
        .unwrap();
    drain(&mut to_alice);
    let chest_updates = |frames: &[Vec<RawMessage>]| -> usize {
        frames
            .iter()
            .flatten()
            .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
            .filter(|m| m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(chest.0)))
            .count()
    };
    f.host
        .chest_move(
            &mut f.store,
            SessionId(1),
            chest,
            ChestMove::Deposit {
                from: ContainerKind::Adventure,
                at: 0,
                count: 3,
                target: None,
            },
            now,
        )
        .unwrap();
    assert_eq!(chest_updates(&drain_frames(&mut to_alice)), 1);
    assert_eq!(chest_updates(&drain_frames(&mut to_bob)), 1);
    f.host
        .chest_move(
            &mut f.store,
            SessionId(2),
            chest,
            ChestMove::Withdraw {
                at: 0,
                count: 1,
                to: ContainerKind::Adventure,
                target: None,
            },
            now,
        )
        .unwrap();
    assert_eq!(
        f.host
            .registry()
            .inventory(SessionId(2))
            .unwrap()
            .count_of(POTION),
        1
    );
    drain(&mut to_alice);
    // A refused move changes nothing and tells nobody.
    assert!(
        f.host
            .chest_move(
                &mut f.store,
                SessionId(2),
                chest,
                ChestMove::Withdraw {
                    at: 5,
                    count: 1,
                    to: ContainerKind::Adventure,
                    target: None,
                },
                now,
            )
            .is_err()
    );
    assert!(drain(&mut to_alice).is_empty());
    // Carol is shown the chest holding its two potions: its ServiceInventory (0x822).
    let (_, direct) = f.join(3, carol, 43);
    let shown = direct
        .iter()
        .find(|m| {
            m.type_id == wire::WorldSpawnEntity::TYPE_ID
                && m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(chest.0))
        })
        .expect("the chest's spawn");
    let run = shown.field(1).unwrap().value.as_bytes().unwrap();
    let held = libretrv_entity::UpdateView::parse(run)
        .unwrap()
        .component(0x822)
        .map(|c| c.body().to_vec())
        .expect("its ServiceInventory");
    let held = libretrv_entity::ComponentView::parse(0x822, &held).unwrap();
    let Some(libretrv_entity::Val::List(slots)) = held.get(0, 0) else {
        panic!("its slots");
    };
    assert_eq!(slots.len(), tables::placeholder().chest_slots());
    // Its interaction stands; another world entity's is cancelled for the player and the others.
    drain(&mut to_alice);
    drain(&mut to_bob);
    f.host.world_interaction(
        &mut f.store,
        SessionId(1),
        i64::try_from(chest.0).unwrap(),
        7,
    );
    assert!(drain(&mut to_alice).is_empty());
    f.host
        .world_interaction(&mut f.store, SessionId(1), 99_999, 8);
    let cancel = protocol::cancel_interaction(41, 8);
    assert_eq!(drain(&mut to_alice), std::slice::from_ref(&cancel));
    assert_eq!(drain(&mut to_bob), [cancel]);
}

/// `content` with its dungeons' bosses all bosses: no spot draws Cursed Skulls in place of one
/// (`libretrv_world::skulls`).
pub(crate) fn without_skulls(
    content: Arc<libretrv_world::WorldContent>,
) -> Arc<libretrv_world::WorldContent> {
    use libretrv_world::data::SkullShares;
    let mut content = Arc::unwrap_or_clone(content);
    content.data = Arc::new(Data::clone(&content.data).with_skulls(SkullShares::NONE));
    Arc::new(content)
}

/// A one-room lair kit for every biome: a 9 × 9 floor, its boss in the middle.
pub(crate) fn one_room_kits() -> libretrv_world::dungeons::Kits {
    let (kit, source) = one_room("room", 4);
    let biomes = libretrv_world::worlds::Biome::ALL.to_vec();
    libretrv_world::dungeons::Kits::with_biomes(vec![(kit, biomes)], Arc::new(source))
}

/// A one-room lair kit `name`, its pieces' cells: a 9 × 9 floor, its boss's tag `boss` (4, or 3)
/// in the middle, its completion spot beside it.
fn one_room(
    name: &str,
    boss: u8,
) -> (
    libretrv_content::dungeon::Kit,
    libretrv_world::dungeons::MemoryPieces,
) {
    use libretrv_content::blueprint::BoundingBox;
    use libretrv_content::dungeon::{
        Joint, Kit, KitKind, KitPiece, PieceCell, PieceCells, PieceShape,
    };
    use libretrv_world::dungeons::MemoryPieces;
    use std::path::PathBuf;
    let path = PathBuf::from("room.blueprint");
    let cells = (0..9)
        .flat_map(|x| (0..9).map(move |z| (x, z)))
        .filter(|&(x, z)| (x, z) != (0, 0))
        .map(|(x, z)| PieceCell {
            pos: [x, 0, z],
            kind: 21,
            data: 0x30_4050,
        })
        .collect();
    let mut source = MemoryPieces::new();
    source.insert(
        path.clone(),
        PieceCells {
            cells,
            ..PieceCells::default()
        },
    );
    let tag = |number, pos| Joint {
        number,
        turns: 0,
        pos,
    };
    let shape = PieceShape {
        name: "room".into(),
        path,
        plug: tag(0, [0, 0, 0]),
        sockets: Vec::new(),
        tags: vec![tag(boss, [4, 1, 4]), tag(8, [4, 1, 7])],
        bounds: BoundingBox {
            min: [0, 0, 0],
            max: [8, 1, 8],
        },
        collisions: Vec::new(),
        cells: 80,
    };
    let kit = Kit {
        name: name.into(),
        kind: KitKind::Lair,
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: false,
    };
    (kit, source)
}

/// An admin's recipe lair shows on the map at its boss and leaves the recipe chest.
#[test]
fn an_admins_recipe_lair_shows_on_the_map_at_its_boss_and_leaves_the_recipe_chest() {
    use crate::world::content::{DUNGEON_MAP, DUNGEON_RECIPE};
    use libretrv_entity::{ComponentView, Val};
    use libretrv_world::dungeons::{Kits, Spot};
    let (kit, source) = one_room("shrine/fae/recipe", 3);
    let grounds = AdventureGrounds {
        dungeons: Kits::archive(vec![kit], Arc::new(source), &[]),
        ..AdventureGrounds::blank()
    };
    let content = tables::placeholder();
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let novice = libretrv_world::worlds::ZoneLevel::new(0).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, novice, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (placed, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "shrine/fae/recipe", None)
        .unwrap();
    let spots = dungeon.spots();
    let (_, boss_at) = *spots.iter().find(|(spot, _)| *spot == Spot::Quest).unwrap();
    assert_ne!(boss_at, dungeon.origin);
    // The world map's records, each its type and where it stands.
    let body = placed.dungeon_map.unwrap();
    let view = ComponentView::parse(DUNGEON_MAP, &body).unwrap();
    let Some(Val::Map(cells)) = view.field(0) else {
        panic!("{:?}", view.field(0))
    };
    let records: Vec<(Option<Val>, Option<Val>)> = cells
        .iter()
        .filter_map(|(_, cell)| match cell {
            Val::Obj(cell) => cell.get(0, 0).cloned(),
            _ => None,
        })
        .flat_map(|records| match records {
            Val::List(records) => records,
            _ => Vec::new(),
        })
        .filter_map(|record| match record {
            Val::Obj(record) => Some((record.get(0, 0).cloned(), record.get(0, 1).cloned())),
            _ => None,
        })
        .collect();
    let at = |cell: [i32; 3]| Some(Val::Ints(cell.map(i64::from).to_vec()));
    assert!(records.contains(&(Some(Val::Int(DUNGEON_RECIPE)), at(boss_at))));
    assert!(records.iter().all(|(_, spot)| *spot != at(dungeon.origin)));
    // Alice beside its boss strikes until it falls: the recipe lair's chest comes.
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let here = libretrv_world::dungeon_runs::stand(boss_at);
    f.moved(1, [here[0] + 1.5, here[1], here[2]]);
    let mut now = Instant::now();
    f.host.think(&mut f.store, now);
    let asset = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).ok()?.asset_path;
    let chest = (0..5_000).any(|_| {
        now += Duration::from_millis(10);
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, None, now);
        f.host.think(&mut f.store, now);
        let told = drain(&mut to_alice);
        told.iter()
            .any(|m| asset(m).as_deref() == Some("gameplay/chest_quest_recipe"))
    });
    assert!(chest, "the recipe chest");
}

/// A lair's clear tells each player standing in it `$Quest_Complete` in its chat, before the
/// clear's experience (OBSERVED, the new-account capture's 10 lair clears); a player elsewhere in
/// the world, whom the clear credits nothing, hears nothing.
#[test]
fn a_lair_clear_tells_those_in_it_the_quest_is_complete_before_its_experience() {
    use libretrv_world::dungeon_runs::stand;
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = without_skulls(tables::placeholder());
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let here = stand(dungeon.spots()[0].1);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.moved(1, [here[0] + 1.5, here[1], here[2]]);
    f.moved(2, [here[0] + 60.0, here[1], here[2]]);
    let line = protocol::world_line(protocol::QUEST_COMPLETE_LINE);
    let granted = |m: &RawMessage| {
        wire::WorldNetEvent::from_raw(m).is_ok_and(|event| event.event_name == "GrantExperience")
    };
    let mut now = Instant::now();
    f.host.think(&mut f.store, now);
    let (mut alice_told, mut bob_told) = (Vec::new(), Vec::new());
    for _ in 0..5_000 {
        now += Duration::from_millis(10);
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, None, now);
        f.host.think(&mut f.store, now);
        alice_told.extend(drain(&mut to_alice));
        bob_told.extend(drain(&mut to_bob));
        if alice_told.contains(&line) {
            break;
        }
    }
    let at = alice_told.iter().position(|m| *m == line);
    let at = at.expect("the quest's notice");
    assert_eq!(alice_told.iter().filter(|m| **m == line).count(), 1);
    assert!(
        alice_told[at + 1..].iter().any(granted),
        "the clear's experience after it"
    );
    for _ in 0..20 {
        now += Duration::from_millis(50);
        f.host.think(&mut f.store, now);
        bob_told.extend(drain(&mut to_bob));
    }
    assert!(!bob_told.contains(&line));
}

/// A lair's boss quest is spawned with its dungeon, its region round its boss's cell holding the
/// player beside it, so the HUD lists it there (FACT `FUN_1403c7490`), its objective naming its
/// boss; its boss's death ends it in one frame, after the chest at its rewards point:
/// `QuestRewardsGranted` there and the controller's end (OBSERVED, the na capture's lair ends; the
/// owner's item 6: no quest showed in a dungeon).
#[test]
fn a_lairs_boss_quest_shows_round_its_boss_and_ends_with_its_death() {
    use libretrv_entity::{ComponentView, EntityView, Val};
    use libretrv_world::dungeon_runs::stand;
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = without_skulls(tables::placeholder());
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let cell = dungeon.spots()[0].1;
    let here = stand(cell);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.moved(1, [here[0] + 1.5, here[1], here[2]]);
    drain(&mut to_alice);
    let mut now = Instant::now();
    f.host.think(&mut f.store, now);
    let woke = drain(&mut to_alice);
    // The quest: kind 0x4E, its controller's region a cylinder (2) round the boss's cell, its
    // objective the boss's prefab and name key, born.
    let spawns: Vec<Vec<u8>> = woke
        .iter()
        .filter_map(|m| Some(wire::WorldSpawnEntity::from_raw(m).ok()?.entity.to_vec()))
        .collect();
    let quests: Vec<EntityView> = (spawns.iter())
        .filter_map(|blob| EntityView::parse(blob).ok())
        .filter(|entity| entity.kind() == 0x4e && entity.component(0xc2).is_some())
        .collect();
    let [entity] = &quests[..] else {
        panic!("one quest: {}", quests.len());
    };
    let quest = &entity.id().cast_unsigned();
    let controller = entity.component(0xc0).unwrap();
    let Some(Val::Obj(region)) = controller.field(9) else {
        panic!("{:?}", controller.field(9));
    };
    assert_eq!(region.get(0, 2), Some(&Val::Int(2)));
    let centre: Vec<f32> = cell.iter().map(|&v| v as f32).collect();
    assert_eq!(region.get(0, 3), Some(&Val::Floats(centre)));
    assert_eq!(controller.field(10), Some(Val::Int(6)));
    let kill = entity.component(0xc2).unwrap();
    let boss = kill.field(0);
    assert!(
        matches!(&boss, Some(Val::Str(path)) if path.starts_with("npc/")),
        "{boss:?}"
    );
    assert!(matches!(kill.field(1), Some(Val::Str(name)) if name.starts_with('$')));
    assert_eq!(kill.field(3), Some(Val::Bool(true)));
    // Struck down: the chest at the rewards point, then `QuestRewardsGranted` there and the
    // controller's end.
    let mut told = Vec::new();
    for _ in 0..5_000 {
        now += Duration::from_millis(10);
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, None, now);
        f.host.think(&mut f.store, now);
        told.extend(drain(&mut to_alice));
        if told.contains(&protocol::world_line(protocol::QUEST_COMPLETE_LINE)) {
            break;
        }
    }
    let rewards = [cell[0] as f32 + 0.5, cell[1] as f32, cell[2] as f32 - 0.5];
    let granted = told.iter().position(|m| {
        let Ok(event) = wire::WorldNetEvent::from_raw(m) else {
            return false;
        };
        let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
        event.entity_id == *quest
            && event.event_name == net_event::QUEST_REWARDS_GRANTED
            && params == [Param::Vec3f(rewards)]
    });
    let granted = granted.expect("the rewards granted");
    let chest = told.iter().position(|m| {
        let Ok(spawn) = wire::WorldSpawnEntity::from_raw(m) else {
            return false;
        };
        spawn.asset_path.as_deref() == Some("gameplay/chest_quest_standard_small")
    });
    assert!(
        chest.is_some_and(|chest| chest < granted),
        "the chest first"
    );
    let ended = deltas(&told[granted..], *quest, 0xc0).iter().any(|body| {
        let delta = ComponentView::parse_delta(0xc0, body).unwrap();
        delta.get(0, 12) == Some(Val::Bool(true))
    });
    assert!(ended, "the controller's end");
}

#[test]
fn an_admin_places_a_dungeon_and_makes_a_world_anew() {
    use libretrv_world::worlds::ZoneLevel;
    let mut store = Store::open_in_memory().unwrap();
    let content = tables::placeholder();
    let classes = ClassNumbering::observed(&content.classes);
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let (mut host, _) = WorldHost::start(
        &mut store,
        content,
        synthetic(),
        classes,
        None,
        None,
        grounds,
        None,
        EntityIds::new(FIRST_ID),
    )
    .unwrap();
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = ZoneLevel::new(1).unwrap();
    let hosted = host
        .create_tier_world(&mut store, admin, adept, Some(42))
        .unwrap();
    let world = hosted.world.id;
    assert!(hosted.dungeon_map.is_some());
    // An unknown kit is refused; the lair placed near the spawn stands, stored and on the map.
    assert!(matches!(
        host.place_dungeon(&mut store, admin, world, "nothing", None),
        Err(WorldError::InvalidConfig(_))
    ));
    let (placed, dungeon, ground) = host
        .place_dungeon(&mut store, admin, world, "lair", None)
        .unwrap();
    assert_eq!(dungeon.kit.name, "room");
    assert_eq!(ground.placed_kits().len(), 1);
    assert!(placed.dungeon_map.is_some());
    assert!(
        ground
            .mapped_dungeons()
            .iter()
            .any(|(_, mapped)| mapped.origin == dungeon.origin)
    );
    assert_eq!(store.worlds().placed_dungeons(world).unwrap().len(), 1);
    // Made anew: its seed changes and the placed lair goes.
    let (anew, discarded) = host.regen_world(&mut store, admin, world, 7).unwrap();
    assert_eq!(anew.world.seed, Some(7));
    assert_eq!(discarded, 0);
    assert!(store.worlds().placed_dungeons(world).unwrap().is_empty());
    assert!(anew.spawn.is_some());
}

/// The Sky Realm's map lists its arrival as an outpost, in the entry's body and in the update a
/// Dark Heart's end sends ([`WorldEvent::DungeonsCleared`]), so the marker never drops off.
#[test]
fn the_sky_realms_map_keeps_its_arrival_in_every_update() {
    use crate::world::content::{DUNGEON_MAP, DUNGEON_OUTPOST};
    use libretrv_entity::{ComponentView, Val};
    let content = tables::placeholder();
    let mut f = Fixture::start_with_grounds(
        None,
        synthetic(),
        None,
        FIRST_ID,
        content,
        AdventureGrounds::blank(),
    );
    let hosted = f.host.serve_sky_world(&mut f.store, 0, 0x5eed).unwrap();
    let world = hosted.world.id;
    let arrival = libretrv_world::adventure::sky::ARRIVAL_ORIGIN;
    let record = libretrv_world::adventure::sky::ARRIVAL_RECORD;
    let at: Vec<i64> = (0..3)
        .map(|axis| i64::from(arrival[axis] + record[axis]))
        .collect();
    let outpost = (Some(Val::Int(DUNGEON_OUTPOST)), Some(Val::Ints(at)));
    let records = |body: &[u8]| -> Vec<(Option<Val>, Option<Val>)> {
        let view = ComponentView::parse(DUNGEON_MAP, body).unwrap();
        let Some(Val::Map(cells)) = view.field(0) else {
            panic!("{:?}", view.field(0))
        };
        (cells.iter())
            .filter_map(|(_, cell)| match cell {
                Val::Obj(cell) => cell.get(0, 0).cloned(),
                _ => None,
            })
            .flat_map(|records| match records {
                Val::List(records) => records,
                _ => Vec::new(),
            })
            .filter_map(|record| match record {
                Val::Obj(record) => Some((record.get(0, 0).cloned(), record.get(0, 1).cloned())),
                _ => None,
            })
            .collect()
    };
    let entry = hosted.dungeon_map.unwrap();
    assert_eq!(records(&entry).first(), Some(&outpost));
    let update = marked_map_of(&f.host.registry, world).unwrap();
    assert_eq!(records(&update).first(), Some(&outpost));
}

/// A dungeon past the world map's first rings (`MAP_RINGS` of the spawn's hex) joins the map as a
/// player comes near it: an update of the map service inserts its cell with its record, and a
/// player who comes later has it in the whole map (the owner's ghost dungeons: a boss and a chest,
/// no record on the map).
#[test]
fn a_dungeon_past_the_maps_first_rings_joins_the_map_as_a_player_comes_near() {
    use crate::world::content::{DUNGEON_LAIR, DUNGEON_MAP};
    use libretrv_entity::{Body, Change, ComponentView, EntityBuilder, Val};
    use libretrv_world::adventure::dungeons::{MAP_REACH, MAP_RINGS};
    use libretrv_world::dungeon_runs::stand;
    // The official map service's entity (OBSERVED, aw and na), its body empty.
    const SERVICE: u64 = 22;
    let mut service = EntityBuilder::new(0x36, SERVICE.cast_signed());
    service.push_raw(DUNGEON_MAP, Body::new(DUNGEON_MAP).unwrap().encode());
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = Arc::new(entry.with_sent_service(SERVICE, service.assemble().into()));
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = tables::placeholder();
    let mut f = Fixture::start_with_grounds(None, entry, None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    // A lair one ring past the map's first rings.
    let instance = f.host.registry.instance(f.hub).unwrap();
    let ground = instance.adventure_ground().unwrap();
    let size = ground.layout().hex_size();
    let far = ground.spawn_hex().ring(MAP_RINGS + 1);
    let dungeon = far.into_iter().find_map(|hex| {
        let [x, z] = hex.centre(size);
        let at = Some([x as i32, z as i32]);
        let placed = f.host.place_dungeon(&mut f.store, admin, f.hub, "lair", at);
        placed.ok().map(|(_, dungeon, _)| dungeon)
    });
    let dungeon = dungeon.expect("a hex past the rings that takes a lair");
    let spot = dungeon.record_spot();
    let record = (
        Some(Val::Int(DUNGEON_LAIR)),
        Some(Val::Ints(spot.iter().map(|&v| i64::from(v)).collect())),
    );
    let records_of = |cell: &Val| -> Vec<(Option<Val>, Option<Val>)> {
        let Val::Obj(cell) = cell else {
            return Vec::new();
        };
        let Some(Val::List(records)) = cell.get(0, 0) else {
            return Vec::new();
        };
        let records = records.iter().filter_map(|record| match record {
            Val::Obj(record) => Some((record.get(0, 0).cloned(), record.get(0, 1).cloned())),
            _ => None,
        });
        records.collect()
    };
    let whole = |body: &[u8]| -> Vec<(Option<Val>, Option<Val>)> {
        let view = ComponentView::parse(DUNGEON_MAP, body).unwrap();
        let Some(Val::Map(cells)) = view.field(0) else {
            return Vec::new();
        };
        cells
            .iter()
            .flat_map(|(_, cell)| records_of(cell))
            .collect()
    };
    let before = marked_map_of(&f.host.registry, f.hub).unwrap();
    assert!(
        !whole(&before).contains(&record),
        "the map lists it from the load"
    );
    // Alice comes within the map's reach of its record: the update inserts its cell with it.
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let here = stand(spot);
    let off = MAP_REACH - 40.0;
    f.moved(1, [here[0] + off, here[1], here[2]]);
    drain(&mut to_alice);
    f.host.think(&mut f.store, Instant::now());
    let told = drain(&mut to_alice);
    let inserted: Vec<(Option<Val>, Option<Val>)> = deltas(&told, SERVICE, DUNGEON_MAP)
        .iter()
        .filter_map(|body| {
            ComponentView::parse_delta(DUNGEON_MAP, body)
                .ok()?
                .patch(0, 0)
        })
        .flat_map(|patch| patch.entries)
        .flat_map(|(_, change)| match change {
            Change::Replace(cell) => records_of(&cell),
            Change::Update(_) => Vec::new(),
        })
        .collect();
    assert!(inserted.contains(&record), "{inserted:?}");
    // Bob, who comes later, has it in the whole map his entry sends.
    let bob = f.account("Bob");
    let (mut to_bob, joined) = f.join(2, bob, 42);
    let mut told = joined;
    told.extend(drain(&mut to_bob));
    let bodies = deltas(&told, SERVICE, DUNGEON_MAP);
    assert!(bodies.iter().any(|body| whole(body).contains(&record)));
}

/// `world.place_object`: an admin places a community chest, by its item or its object, as the
/// server's, shown to the player and audited; an occupied cell and an unknown prefab are refused.
#[test]
fn an_admin_places_an_object_the_game_refuses_a_player_there() {
    let entry = Arc::new(HubEntry::synthetic(None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, tables::placeholder());
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    drain(&mut to_alice);
    let (item, object) = tables::PLACEHOLDER_OBJECTS[2];
    let cell = [f.spawn[0] as i32 + 41, 85, f.spawn[2] as i32];
    let hub = f.hub;
    let placed = f
        .host
        .place_object_for_admin(&mut f.store, Actor::server(), hub, item, cell, 1)
        .unwrap();
    assert_eq!(
        (placed.path.as_str(), placed.cell.to_array()),
        (object, cell)
    );
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    assert_eq!(spawns.len(), 1, "the player sees it");
    // The object itself names it too, on another cell; the same cell is taken.
    let next = [cell[0] + 2, cell[1], cell[2]];
    assert!(
        f.host
            .place_object_for_admin(&mut f.store, Actor::server(), hub, object, next, 0)
            .is_ok()
    );
    assert!(matches!(
        f.host
            .place_object_for_admin(&mut f.store, Actor::server(), hub, item, cell, 0),
        Err(super::admin::PlaceRefusal::Refused)
    ));
    assert!(matches!(
        f.host.place_object_for_admin(
            &mut f.store,
            Actor::server(),
            hub,
            "placeable/zq_nothing",
            next,
            0
        ),
        Err(super::admin::PlaceRefusal::UnknownObject)
    ));
    let audit = world_audit(&mut f.store);
    let placements: Vec<_> = audit
        .iter()
        .filter(|(action, _)| action == "world.place_objects")
        .collect();
    assert_eq!(placements.len(), 3, "{audit:?}");
    assert!(placements[0].1.contains(object), "{:?}", placements[0]);
}

/// A community chest is used through the `gmworldinventory` service (OBSERVED on the rig).
#[test]
fn a_community_chest_is_used_through_the_chest_service() {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_world::chests::ChestMove;
    use libretrv_world::inventory::ContainerKind;

    const POTION: &str = "item/zq_potion";
    const SERVICE: u64 = 35;
    let items = ItemCatalog::from_items(vec![ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(POTION)
    }]);
    let content = Arc::new(Arc::unwrap_or_clone(tables::placeholder()).with_items(items));
    let entry = Arc::new(
        HubEntry::synthetic(None)
            .unwrap()
            .with_service(SERVICE, "gmworldinventory"),
    );
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, content);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    f.step(2, [40.0, 0.0, 2.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();
    let cell = [f.spawn[0] as i32 + 41, 85, f.spawn[2] as i32];
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(tables::PLACEHOLDER_OBJECTS[2].0, cell, 0),
        now,
    );
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    let chest = spawns[0].entity;
    drain(&mut to_bob);
    f.host
        .grant_items(
            &mut f.store,
            Actor::server(),
            "inventory.grant",
            alice,
            &[libretrv_world::ItemStack::new(POTION, 5)],
            "test",
        )
        .unwrap();
    drain(&mut to_alice);
    let service_slots = |frames: &[RawMessage]| -> Vec<usize> {
        frames
            .iter()
            .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
            .filter(|m| m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(SERVICE)))
            .filter_map(|m| {
                let run = m.field(1)?.value.as_bytes()?;
                let update = libretrv_entity::UpdateView::parse(run).ok()?;
                let body = update.component(0x822)?.body().to_vec();
                Some(body.len())
            })
            .collect()
    };
    let deposit = ChestMove::Deposit {
        from: ContainerKind::Adventure,
        at: 0,
        count: 3,
        target: None,
    };
    // Nothing open: a move naming the service is refused.
    assert!(
        f.host
            .chest_move(&mut f.store, SessionId(1), EntityId(SERVICE), deposit, now)
            .is_err()
    );
    // Opening the chest shows its slots in the service's ServiceInventory.
    f.host
        .world_interaction(&mut f.store, SessionId(1), i64::try_from(chest).unwrap(), 7);
    assert_eq!(service_slots(&drain(&mut to_alice)).len(), 1);
    // A deposit naming the service goes to the open chest; only Alice, who has it open, is told.
    f.host
        .chest_move(&mut f.store, SessionId(1), EntityId(SERVICE), deposit, now)
        .unwrap();
    assert_eq!(service_slots(&drain(&mut to_alice)).len(), 1);
    assert!(service_slots(&drain(&mut to_bob)).is_empty());
    // Bob opens it, sees it, and takes one out through the service.
    f.host
        .world_interaction(&mut f.store, SessionId(2), i64::try_from(chest).unwrap(), 9);
    assert_eq!(service_slots(&drain(&mut to_bob)).len(), 1);
    let (_, held) = f
        .host
        .registry
        .chest(&mut f.store, SessionId(2), EntityId(chest))
        .unwrap()
        .unwrap();
    assert_eq!(held.get(0).map(|slot| slot.count), Some(3));
    f.host
        .chest_move(
            &mut f.store,
            SessionId(2),
            EntityId(SERVICE),
            ChestMove::Withdraw {
                at: 0,
                count: 1,
                to: ContainerKind::Adventure,
                target: None,
            },
            now,
        )
        .unwrap();
    assert_eq!(service_slots(&drain(&mut to_alice)).len(), 1);
    assert_eq!(service_slots(&drain(&mut to_bob)).len(), 1);
}

/// An admin's `account.privilege` makes a player staff at once and for its next entry.
#[test]
fn an_admin_makes_a_player_staff_at_once_and_for_its_next_entry() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let online = f
        .host
        .change_privilege(&mut f.store, Actor::server(), alice, STAFF_PRIVILEGE)
        .unwrap();
    assert!(online);
    let told: Vec<(u64, Vec<Param>)> = drain(&mut to_alice)
        .iter()
        .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok())
        .filter(|event| event.event_name == "SetEffectivePrivilegeLevel")
        .map(|event| {
            (
                event.entity_id,
                net_event::parse_params(&event.params.bytes).unwrap(),
            )
        })
        .collect();
    assert_eq!(told, [(41, vec![Param::Int(400)])]);
    let stored: i64 = f
        .host
        .stored_extra(&mut f.store, alice, super::progress::PRIVILEGE_KEY);
    assert_eq!(stored, 400);
    assert_eq!(
        f.host
            .player_profile(&mut f.store, SessionId(1))
            .map(|profile| profile.privilege),
        Some(400)
    );
    let audit = f.store.audit().tail(1, Some("account.privilege")).unwrap();
    assert_eq!(audit.len(), 1);
    f.host
        .change_privilege(&mut f.store, Actor::server(), alice, PLAYER_PRIVILEGE)
        .unwrap();
    let stored: i64 = f
        .host
        .stored_extra(&mut f.store, alice, super::progress::PRIVILEGE_KEY);
    assert_eq!(stored, 100);
}

/// A swing reaches as far as its ability's melee volume in the install.
#[test]
fn a_swing_reaches_as_far_as_its_abilitys_melee_volume() {
    use libretrv_content::tables::{BlockAttacks, MeleeShape, MeleeVolume};
    let blade = MeleeVolume {
        shape: MeleeShape::Lengthwise {
            radius: 0.2,
            length: 3.25,
        },
        bone: Some("AP_r_prop".to_owned()),
    };
    let wedge = |length| MeleeVolume {
        shape: MeleeShape::Wedge {
            near: 0.5,
            far: 1.4,
            length,
            height: 1.9,
        },
        bone: None,
    };
    let players = crate::world::content::PlayerBuilder::synthetic().with_attacks(
        BlockAttacks::default().with_melee([
            ("abilities/zq/blade", blade),
            ("abilities/zq/lute", wedge(2.0)),
            ("abilities/zq/smash", wedge(4.0)),
        ]),
    );
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with(None, entry, None, FIRST_ID);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let mob = fae_beside(&mut f, alice);
    f.moved(1, [mob[0] - 3.8, mob[1], mob[2]]);
    drain(&mut to_alice);
    let now = Instant::now();
    let (east, west) = (std::f32::consts::FRAC_PI_2, -std::f32::consts::FRAC_PI_2);
    let strike = |f: &mut Fixture, strike: Strike, ability: &[u8], yaw| {
        let strike = f
            .host
            .melee_of(SessionId(1), strike, Some(ability), yaw, now, None);
        f.host
            .strike(&mut f.store, SessionId(1), strike, Some(ability), now)
    };
    let swing = |yaw| Strike::Swing { yaw: Some(yaw) };
    assert_eq!(strike(&mut f, swing(east), b"abilities/zq/none", None), 0);
    assert_eq!(strike(&mut f, swing(east), b"abilities/zq/lute", None), 0);
    assert_eq!(strike(&mut f, swing(west), b"abilities/zq/blade", None), 0);
    assert_eq!(strike(&mut f, swing(east), b"abilities/zq/blade", None), 1);
    // The smash ahead reaches it, behind it does not; without a facing, only what is close.
    assert_eq!(
        strike(&mut f, Strike::Ability, b"abilities/zq/smash", Some(west)),
        0
    );
    assert_eq!(
        strike(&mut f, Strike::Ability, b"abilities/zq/smash", None),
        0
    );
    assert_eq!(
        strike(&mut f, Strike::Ability, b"abilities/zq/smash", Some(east)),
        1
    );
    drain(&mut to_alice);
}

/// A swing with a second bone (0x6C f20) sweeps both passes, one hit a target.
#[test]
fn a_swing_with_a_second_bone_sweeps_both_passes_one_hit_a_target() {
    use libretrv_content::tables::{
        BlockAttacks, MeleeShape, MeleeVolume, SwingPath, SwingSample, Swings,
    };
    const SPIN: &str = "abilities/zq/spin";
    let capsule = MeleeVolume {
        shape: MeleeShape::Lengthwise {
            radius: 0.2,
            length: 2.45,
        },
        bone: Some("AP_r_prop".to_owned()),
    };
    let (begin, end) = (1.0 / 3.0, 17.0 / 30.0);
    let path = |bone: &str, samples| SwingPath {
        ability: SPIN.to_owned(),
        state: "whirlwind".to_owned(),
        variant: "whirlwind".to_owned(),
        animation: "models/zq@whirlwind.gr2".to_owned(),
        bone: bone.to_owned(),
        duration: 0.8,
        at_attack_speed: false,
        events: vec![(begin, "hit_begin".to_owned()), (end, "hit_end".to_owned())],
        samples,
    };
    let still = |time| SwingSample {
        time,
        position: [0.0; 3],
        orientation: [0.0, 0.0, 0.0, 1.0],
    };
    // Half a block out and a block up, turned a full circle through the window.
    let circling = |k: u16| {
        let time = f32::from(k) / 60.0;
        let turn = std::f32::consts::TAU * ((time - begin) / (end - begin)).clamp(0.0, 1.0);
        SwingSample {
            time,
            position: [0.5 * turn.sin(), 1.0, 0.5 * turn.cos()],
            orientation: [0.0, (turn / 2.0).sin(), 0.0, (turn / 2.0).cos()],
        }
    };
    let first = path("AP_r_prop", vec![still(0.0), still(0.8)]);
    let second = path("prop_l_JNT", (0..=48).map(circling).collect());
    let east = std::f32::consts::FRAC_PI_2;
    let struck = |seconds: Vec<SwingPath>| {
        let swings = Swings::from_paths([first.clone()]).with_seconds(seconds);
        let players = crate::world::content::PlayerBuilder::synthetic()
            .with_attacks(BlockAttacks::default().with_melee([(SPIN, capsule.clone())]))
            .with_swings(&swings);
        let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
        let mut f = Fixture::start_with(None, entry, None, FIRST_ID);
        let alice = f.account("Alice");
        let (mut to_alice, _) = f.join(1, alice, 41);
        // Each fae is born 3 blocks east (+x) of Alice; facing east, her left is -z.
        let (c, at) = f
            .host
            .spawn_objects(alice, mob("fae"), 1, ROLE)
            .unwrap()
            .entities[0];
        let born = |f: &mut Fixture, dx: f32, dz: f32| {
            f.moved(1, [at[0] - 3.0 + dx, at[1], at[2] + dz]);
            f.host
                .spawn_objects(alice, mob("fae"), 1, ROLE)
                .unwrap()
                .entities[0]
                .0
        };
        let (a, b) = (born(&mut f, -4.0, 0.0), born(&mut f, -2.0, -2.0));
        f.moved(1, [at[0] - 2.0, at[1], at[2]]);
        drain(&mut to_alice);
        let now = Instant::now();
        let hit = SwingHit {
            variant: 0,
            hit: 0,
            began: now,
            rate: 1.0,
        };
        let swing = Strike::Swing { yaw: Some(east) };
        let strike = (f.host).melee_of(
            SessionId(1),
            swing,
            Some(SPIN.as_bytes()),
            None,
            now,
            Some(hit),
        );
        f.host.strike(
            &mut f.store,
            SessionId(1),
            strike,
            Some(SPIN.as_bytes()),
            now,
        );
        let told: Vec<u64> = drain(&mut to_alice)
            .iter()
            .filter_map(set_health)
            .map(|(id, _)| id)
            .collect();
        [a, b, c].map(|mob| told.iter().filter(|&&id| id == mob).count())
    };
    assert_eq!(struck(vec![second]), [1, 1, 1]);
    assert_eq!(struck(Vec::new()), [0, 0, 1], "f15 alone: today's read");
}

/// A swing on a bone sweeps the variant the client plays.
#[test]
fn a_swing_on_a_bone_sweeps_the_variant_the_client_plays() {
    use libretrv_content::tables::{
        BlockAttacks, MeleeShape, MeleeVolume, SwingCycle, SwingPath, SwingSample, Swings,
    };
    let blade = MeleeVolume {
        shape: MeleeShape::Lengthwise {
            radius: 0.2,
            length: 3.25,
        },
        bone: Some("AP_r_prop".to_owned()),
    };
    // The bone a block up, turned so its +z (the blade) points to the attacker's left (+x of
    // its frame), or its right.
    let half = std::f32::consts::FRAC_PI_4;
    let held = |side: f32, time| SwingSample {
        time,
        position: [0.3 * side, 1.0, 0.0],
        orientation: [0.0, side * half.sin(), 0.0, half.cos()],
    };
    let path = |variant: &str, side: f32| SwingPath {
        ability: "abilities/zq/swing".to_owned(),
        state: "melee_swing".to_owned(),
        variant: variant.to_owned(),
        animation: format!("models/zq@{variant}.gr2"),
        bone: "AP_r_prop".to_owned(),
        duration: 0.8,
        at_attack_speed: true,
        events: vec![(0.1, "hit_begin".to_owned()), (0.3, "hit_end".to_owned())],
        samples: (0..=8).map(|k| held(side, k as f32 * 0.1)).collect(),
    };
    let swings = Swings::from_paths([path("melee_swing", 1.0), path("melee_swing_1", -1.0)])
        .with_cycle(
            "abilities/zq/swing",
            SwingCycle {
                start: 0,
                next: vec![1, 0],
                exit_on_end: vec![true, true],
            },
        );
    let attacks = BlockAttacks::default().with_melee([
        ("abilities/zq/swing", blade.clone()),
        ("abilities/zq/arc", blade),
    ]);
    let players = crate::world::content::PlayerBuilder::synthetic()
        .with_attacks(attacks)
        .with_swings(&swings);
    let (_, set) = players.swing_set("abilities/zq/swing").unwrap();
    let [left, right] = [0, 1].map(|k| set.variants[k].sweep.clone().unwrap());
    assert_ne!(left, right);
    assert!(players.swing_set("abilities/zq/arc").is_none());
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with(None, entry, None, FIRST_ID);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let mob = fae_beside(&mut f, alice);
    // Facing east (+x), the attacker's left is -z: the fae stands 3 to its left.
    let east = std::f32::consts::FRAC_PI_2;
    f.moved(1, [mob[0], mob[1], mob[2] + 3.0]);
    drain(&mut to_alice);
    let start = Instant::now();
    let melee = |f: &mut Fixture, ability: &[u8], at: Duration| {
        f.host.melee_of(
            SessionId(1),
            Strike::Swing { yaw: Some(east) },
            Some(ability),
            None,
            start + at,
            None,
        )
    };
    let swept = |strike: &Strike| match strike {
        Strike::Melee { reach, .. } => reach.sweep.clone(),
        _ => None,
    };
    let ms = Duration::from_millis;
    // S1's arc misses the fae at its side.
    let arc = melee(&mut f, b"abilities/zq/arc", ms(0));
    assert_eq!(swept(&arc), None);
    assert_eq!(
        f.host.strike(
            &mut f.store,
            SessionId(1),
            arc,
            Some(b"abilities/zq/arc"),
            start
        ),
        0
    );
    // A held attack: left, right, left, each 0.4 s after the last.
    let first = melee(&mut f, b"abilities/zq/swing", ms(100));
    assert_eq!(swept(&first), Some(left.clone()));
    assert_eq!(
        f.host.strike(
            &mut f.store,
            SessionId(1),
            first,
            Some(b"abilities/zq/swing"),
            start
        ),
        1
    );
    let second = melee(&mut f, b"abilities/zq/swing", ms(500));
    assert_eq!(swept(&second), Some(right.clone()));
    assert_eq!(
        f.host.strike(
            &mut f.store,
            SessionId(1),
            second,
            Some(b"abilities/zq/swing"),
            start
        ),
        0
    );
    assert_eq!(
        swept(&melee(&mut f, b"abilities/zq/swing", ms(900))),
        Some(left.clone())
    );
    assert_eq!(
        swept(&melee(&mut f, b"abilities/zq/swing", ms(1300))),
        Some(right)
    );
    // A pause past the right swing's 0.8 s: the cycle starts again on the left.
    assert_eq!(
        swept(&melee(&mut f, b"abilities/zq/swing", ms(2200))),
        Some(left.clone())
    );
    // Another ability between: so does it.
    melee(&mut f, b"abilities/zq/arc", ms(2400));
    assert_eq!(
        swept(&melee(&mut f, b"abilities/zq/swing", ms(2600))),
        Some(left)
    );
    // A held attack's plan: the client's swings at its attack speed (trvd's players' 100: at
    // speed 1), each variant's hit at its window's end, the next swing at its end (no
    // `interruptible` here) with the other variant; it starts after the last swing.
    let plan = |f: &mut Fixture, at: Duration| {
        f.host
            .swing_plan(SessionId(1), b"abilities/zq/swing", start + at)
            .unwrap()
    };
    let first = plan(&mut f, ms(2700));
    assert_eq!(first.start, 1, "the left swing at 2.6 s still plays");
    let planned = |after| crate::world::actions::PlannedSwing {
        hits: vec![0.3],
        keys: Vec::new(),
        next_at: 0.8,
        after,
        rate: 1.0,
    };
    assert_eq!(first.variants, [planned(1), planned(0)]);
    assert_eq!(plan(&mut f, ms(4000)).start, 0);
    assert!(
        f.host
            .swing_plan(SessionId(1), b"abilities/zq/arc", start)
            .is_none()
    );
    // A timed hit sweeps its own swing's window, whatever came before.
    let timed = |variant| SwingHit {
        variant,
        hit: 0,
        began: start + ms(5000),
        rate: 1.0,
    };
    let hit = f.host.melee_of(
        SessionId(1),
        Strike::Swing { yaw: Some(east) },
        Some(b"abilities/zq/swing"),
        None,
        start + ms(5300),
        Some(timed(1)),
    );
    assert_eq!(swept(&hit).map(|sweep| sweep.anchors().len()), Some(3));
    assert_eq!(
        f.host.strike(
            &mut f.store,
            SessionId(1),
            hit,
            Some(b"abilities/zq/swing"),
            start
        ),
        0,
        "the right swing misses the fae on the left"
    );
    // And the next plan goes on from it.
    assert_eq!(plan(&mut f, ms(5500)).start, 0);
    drain(&mut to_alice);
}

// the ability engine through the inbox

/// A self-cast costing 10 with a cooldown of 0.5 s, its ready VFX and sound made up.
fn engine_cast(path: &str) -> libretrv_content::tables::AbilityUse {
    use libretrv_content::tables::{AbilityUse, SELF_CAST_USE, SelfCast, UseKind, prefab_key};
    AbilityUse {
        path: prefab_key(path),
        components: vec![SELF_CAST_USE],
        kind: UseKind::SelfCast(SelfCast {
            state: "shield".into(),
            effects: Vec::new(),
            cooldown: 0.5,
            cooldown_vfx: "$VFX_TEST_READY".into(),
            cooldown_sound: "$SFX_TEST_READY".into(),
            cost: 10,
            field_8: true,
            deferred: false,
            consumes: false,
            field_11: false,
            weapon_check: false,
            field_16: false,
            toggle: false,
            toggle_wait: 0.0,
            field_19: f64::MIN,
            field_20: true,
            charges: 1,
        }),
        ..AbilityUse::default()
    }
}

/// A host whose content runs the first ability of a new player's bar on the engine as
/// [`engine_cast`], with Alice (session 1, entity 41) and Bob (session 2) in the hub: the
/// fixture, their outboxes and the ability's item id and path.
fn engine_fixture() -> (Fixture, OutboxReader, OutboxReader, u64, String) {
    use libretrv_content::tables::{AbilityUses, Prefabs};
    engine_fixture_with(|path, content| {
        content.abilities =
            AbilityUses::from_uses([engine_cast(path)]).with_readiness(&Prefabs::default());
    })
}

/// [`engine_fixture`] over the placeholder content as `adapt` makes it, given the path of that
/// first ability, which it makes engine-ready.
fn engine_fixture_with(
    adapt: impl FnOnce(&str, &mut libretrv_world::WorldContent),
) -> (Fixture, OutboxReader, OutboxReader, u64, String) {
    let (path, item) = new_bar()[0].clone();
    let mut content = (*tables::placeholder()).clone();
    adapt(&path, &mut content);
    assert!(content.abilities.engine_ready(&path));
    let (f, to_alice, to_bob, _) = two_players(synthetic(), None, content);
    (f, to_alice, to_bob, item, path)
}

/// A new player's bar over the placeholder content: each item's path and id.
fn new_bar() -> Vec<(String, u64)> {
    let mut probe = Fixture::new();
    let alice = probe.account("Alice");
    probe.join(1, alice, 41);
    probe.host.ability_bar(SessionId(1)).unwrap()
}

/// A host of `content` whose new players are `starter` in `hub`, with Alice (session 1, entity 41)
/// and Bob (session 2) in the hub, both owning every collectable (`Fixture::own_all`), their
/// outboxes drained: the fixture, the outboxes and what each join sent its own player directly.
fn two_players(
    hub: Arc<HubEntry>,
    starter: Option<i64>,
    content: libretrv_world::WorldContent,
) -> (Fixture, OutboxReader, OutboxReader, [Vec<RawMessage>; 2]) {
    let mut f = Fixture::start_with_content(None, hub, starter, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.own_all(alice);
    f.own_all(bob);
    let (mut to_alice, joined) = f.join(1, alice, 41);
    let (mut to_bob, seen) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    (f, to_alice, to_bob, [joined, seen])
}

/// The base of the made-up effects here: lasting `duration`, the schema's defaults else.
fn effect_base(duration: f32) -> libretrv_content::tables::EffectBase {
    libretrv_content::tables::EffectBase {
        world_check: true,
        duration,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    }
}

/// A made-up effect at `path` of `detail`, lasting `duration`, the first of `components` its own.
fn effect_prefab(
    path: &str,
    components: Vec<u64>,
    duration: f32,
    detail: libretrv_content::tables::EffectDetail,
) -> libretrv_content::tables::Prefab {
    use libretrv_content::tables::{Effect, Prefab, prefab_key};
    let (component, base) = (components[0], effect_base(duration));
    Prefab {
        path: prefab_key(path),
        effect: Some(Effect {
            component,
            base,
            detail,
        }),
        components,
        ..Prefab::default()
    }
}

/// A trigger whose holder applies `effect` to itself at each hearing, a begin at `on_begin`
/// (−1 none) among them, at most once in `cooldown` s, and hears nothing else.
fn trigger(effect: &str, on_begin: i64, cooldown: f64) -> libretrv_content::tables::Trigger {
    use libretrv_content::tables::{Applies, Trigger, prefab_key};
    Trigger {
        applies: Applies {
            effect: prefab_key(effect),
            by_holder: true,
            ..Applies::default()
        },
        on_taken: false,
        on_taken_by_brain: false,
        on_dealt: false,
        on_death: false,
        on_critical: false,
        on_near_death: false,
        on_kill: false,
        dead_tag: String::new(),
        on_fell: false,
        fell_unheard_effects: false,
        on_saved: false,
        on_low_victim: false,
        on_dealt_type: None,
        on_low: false,
        every: 1,
        dealt_tag: String::new(),
        blocked_tags: Vec::new(),
        on_healed: false,
        health_share: 0.0,
        on_begin,
        removes_at_end: false,
        energy_at_most: None,
        energy_at_least: None,
        chance: 1.0,
        cooldown,
        on_holder: true,
        unread: Vec::new(),
    }
}

/// An item at `path` that wears `effects`.
fn wearing(path: &str, effects: &[&str]) -> libretrv_content::tables::AbilityUse {
    use libretrv_content::tables::{
        AbilityUse, ITEM_EFFECTS_USE, ItemEffects, UseKind, prefab_key,
    };
    AbilityUse {
        path: prefab_key(path),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: effects.iter().copied().map(prefab_key).collect(),
            casts: false,
        }),
        ..AbilityUse::default()
    }
}

/// [`engine_cast`] at slot type `slot`, free and with no cooldown, applying `effects`.
fn free_cast(
    path: &str,
    slot: Option<i64>,
    effects: &[&str],
) -> libretrv_content::tables::AbilityUse {
    use libretrv_content::tables::{UseKind, prefab_key};
    let mut cast = engine_cast(path);
    cast.slot_type = slot;
    if let UseKind::SelfCast(own) = &mut cast.kind {
        own.effects = effects.iter().copied().map(prefab_key).collect();
        (own.cost, own.cooldown) = (0, 0.0);
    }
    cast
}

/// A swap of each pair's first item for its second.
fn swaps(pairs: &[(&str, &str)]) -> libretrv_content::tables::EffectDetail {
    use libretrv_content::tables::{EffectDetail, Swap, prefab_key};
    let swap = |&(from, to): &(&str, &str)| Swap {
        from: prefab_key(from),
        to: prefab_key(to),
    };
    EffectDetail::Swap(pairs.iter().map(swap).collect())
}

/// A class gem `gem` of `augment`, bound to the ice mage (wire 6), so worn, which a gem slot
/// open from level 1 takes, and its use, which wears `augment`.
fn class_gem(
    uses: &mut Vec<libretrv_content::tables::AbilityUse>,
    content: &mut libretrv_world::WorldContent,
    gem: &str,
    augment: &str,
) {
    use libretrv_content::tables::{Gem, GemSlot, GemSlots, ItemCatalog, ItemDef};
    uses.push(wearing(gem, &[augment]));
    let gem_def = Gem {
        tier: 3,
        colours: Vec::new(),
        class: 6,
        level: -1,
        pool: Vec::new(),
        more: Vec::new(),
        augments: vec![augment.into()],
    };
    content.items = ItemCatalog::from_items(vec![ItemDef {
        category: "Items".into(),
        gem: Some(gem_def),
        ..ItemDef::new(gem)
    }])
    .into();
    let slot = GemSlot {
        min_tier: 0,
        max_tier: 99,
        unlock_level: 1,
        needs_unlock: false,
        colour: -1,
    };
    content.gem_slots = GemSlots {
        groups: vec![vec![slot]],
    };
}

/// A slow of the move speed (stat 8) by `amount`.
fn slow(amount: f32) -> libretrv_content::tables::Modifier {
    use libretrv_content::tables::Modifier;
    Modifier {
        stat: 8,
        op: 4,
        amount,
        ..Modifier::read(&Default::default())
    }
}

/// `hit` with no effect on it.
fn hit_of(hit: libretrv_content::tables::DamageInfo) -> libretrv_content::tables::DamageParameters {
    libretrv_content::tables::DamageParameters {
        hit,
        on_hit: String::new(),
        second_effect: String::new(),
    }
}

/// A bare picker at `path` and slot type `slot` that plays the item at `plays`.
fn bare_pick(path: &str, slot: i64, plays: i64) -> libretrv_content::tables::AbilityUse {
    use libretrv_content::tables::{AbilityUse, UseKind, VARIANT_COMPONENT, prefab_key};
    AbilityUse {
        path: prefab_key(path),
        components: vec![VARIANT_COMPONENT],
        slot_type: Some(slot),
        kind: UseKind::Other(VARIANT_COMPONENT),
        plays: Some(plays),
        ..AbilityUse::default()
    }
}

/// A hit of 10, of damage type 0.
fn ten() -> libretrv_content::tables::DamageParameters {
    use libretrv_content::tables::DamageInfo;
    hit_of(DamageInfo {
        flat: 10,
        damage_type: 0,
        ..DamageInfo::DEFAULT
    })
}

/// Grants Alice (session 1) one `gem` from the server: the request that sockets it from her bag
/// into her first gem slot.
fn gem_socket(f: &mut Fixture, gem: &str) -> GemRequest {
    let alice = f.host.members[&SessionId(1)].account;
    let stack = libretrv_world::ItemStack::new(gem, 1);
    f.host
        .grant_items(&mut f.store, Actor::server(), "grant", alice, &[stack], "")
        .unwrap();
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let (kind, at, _) = inventory
        .items()
        .find(|(.., held)| held.item.prefab == gem)
        .unwrap();
    GemRequest::Socket {
        index: 0,
        slot: at as i64,
        container: i64::from(kind.index()),
    }
}

/// `input` arrived at `at` in Alice's inbox.
fn push(f: &Fixture, input: libretrv_world::abilities::AbilityInput, at: Instant) {
    assert!(f.host.inbox(SessionId(1)).unwrap().push(input, at));
}

/// A begin of `item` at `path` with `counter`.
fn begin(item: u64, counter: i64, path: &str) -> libretrv_world::abilities::AbilityInput {
    libretrv_world::abilities::AbilityInput::Begin {
        item,
        counter,
        path: path.to_owned(),
        hit: libretrv_world::ability_entities::ShotHit::Full,
    }
}

/// The 0x112 start of the ability at `path` as [`engine_cast`] makes it: 0.5 s, its one charge
/// spent, the map holding it alone.
fn cast_cooldown_started(path: &str) -> RawMessage {
    let path = libretrv_content::tables::prefab_key(path);
    let entry = protocol::CooldownEntry {
        path: &path,
        duration: 0.5,
        vfx: "$VFX_TEST_READY",
        sound: "$SFX_TEST_READY",
        remaining: 0.5,
        charges: 0,
        max_charges: 1,
        no_reduction: false,
    };
    protocol::cooldowns_update(41, &[protocol::CooldownChange::Started(entry)], 1)
}

/// An engine begin spends energy and starts a cooldown that completes; a begin during it is
/// refused at its deadline; and the inbox drains in order, cancelling a begin off the bar.
#[test]
fn an_engine_begin_spends_cools_down_waits_out_its_cooldown_and_drains_in_order() {
    let (mut f, mut to_alice, mut to_bob, item, path) = engine_fixture();
    let t0 = Instant::now();
    push(&f, begin(item, 1, &path), t0);
    f.host.drain_inbox(&mut f.store, SessionId(1));
    // The owner alone gets its energy, the whole number after the cost, and its cooldown's
    // whole entry; the others see the interaction begin.
    let told = drain(&mut to_alice);
    assert!(told.contains(&protocol::set_combat_energy_local(41, 90)));
    assert!(told.contains(&cast_cooldown_started(&path)));
    let seen = drain(&mut to_bob);
    assert!(seen.contains(&protocol::begin_interaction(41, item as i64)));
    assert!(!seen.contains(&protocol::set_combat_energy_local(41, 90)));
    // At the first tick past its 0.5 s: the ready VFX and sound, then the entry gone.
    let mut at = t0;
    while at < t0 + Duration::from_millis(480) {
        f.host.think(&mut f.store, at);
        at += Duration::from_millis(40);
    }
    let path_key = libretrv_content::tables::prefab_key(&path);
    let complete = protocol::cooldown_complete(
        41,
        bytes::Bytes::from(path_key.clone()),
        "$VFX_TEST_READY",
        "$SFX_TEST_READY",
    );
    assert!(
        !drain(&mut to_alice).contains(&complete),
        "not before its end"
    );
    f.host.think(&mut f.store, t0 + Duration::from_millis(520));
    let removed =
        protocol::cooldowns_update(41, &[protocol::CooldownChange::Removed(&path_key)], 0);
    let told = drain(&mut to_alice);
    let at = told
        .iter()
        .position(|message| *message == complete)
        .unwrap();
    assert_eq!(told.get(at + 1), Some(&removed));
    assert!(!drain(&mut to_bob).contains(&complete));
    let (mut f, mut to_alice, _to_bob, item, path) = engine_fixture();
    let t0 = Instant::now();
    f.host.think(&mut f.store, t0);
    push(&f, begin(item, 1, &path), t0);
    let end = libretrv_world::abilities::AbilityInput::End {
        counter: 1,
        path: path.clone(),
        until: None,
    };
    push(&f, end, t0);
    // 0.1 s later, with 0.4 s of the cooldown left: queued, its deadline 0.2 s on.
    push(&f, begin(item, 2, &path), t0 + Duration::from_millis(100));
    f.host.drain_inbox(&mut f.store, SessionId(1));
    let cancel = protocol::cancel_interaction(41, 2);
    let mut at = t0 + Duration::from_millis(40);
    while at <= t0 + Duration::from_millis(280) {
        f.host.think(&mut f.store, at);
        at += Duration::from_millis(40);
    }
    assert!(
        !drain(&mut to_alice).contains(&cancel),
        "still within its deadline"
    );
    f.host.think(&mut f.store, t0 + Duration::from_millis(320));
    assert!(drain(&mut to_alice).contains(&cancel));
    let (mut f, mut to_alice, _to_bob, item, path) = engine_fixture();
    let t0 = Instant::now();
    // The first post was dropped (the relay bound full): its input waits in the inbox. It names
    // an item that is not the ability on the bar.
    push(&f, begin(item + 77, 5, &path), t0);
    // The next one comes, and its drain takes both, in their order.
    push(&f, begin(item, 6, &path), t0 + Duration::from_millis(10));
    f.host.drain_inbox(&mut f.store, SessionId(1));
    let told = drain(&mut to_alice);
    let cancel = told
        .iter()
        .position(|message| *message == protocol::cancel_interaction(41, 5));
    let spent = told
        .iter()
        .position(|message| *message == protocol::set_combat_energy_local(41, 90));
    assert!(cancel.is_some() && spent.is_some());
    assert!(
        cancel < spent,
        "the cancel of the first, then the second's start"
    );
    assert!(f.host.inbox(SessionId(1)).unwrap().take().is_empty());
}

/// The bar of [`ice_mage_fixture`]'s made-up class keyed `icemage`, each item's unlock level,
/// path and slot type: a shot, a summon, self-casts unlocked at levels 3 and 5, and a passive.
const ICE_MAGE_BAR: [(u64, &str, usize); 5] = [
    (1, "abilities/zqmage/shot", 17),
    (1, "abilities/zqmage/crash", 1),
    (3, "abilities/zqmage/chill", 2),
    (5, "abilities/zqmage/ward", 3),
    (1, "abilities/zqmage/passive", 15),
];

/// [`ice_mage_fixture`]'s host, Alice's and Bob's outboxes, Alice's bar (the locked items too) and
/// what each join sent its own player directly.
type IceMageFixture = (
    Fixture,
    OutboxReader,
    OutboxReader,
    Vec<(String, u64)>,
    [Vec<RawMessage>; 2],
);

/// A host whose new players are the starter `icemage` of [`ICE_MAGE_BAR`] at level 1, with Alice
/// (session 1, entity 41) and Bob in the hub.
fn ice_mage_fixture() -> IceMageFixture {
    ice_mage_fixture_with(|_, _| {})
}

/// [`ice_mage_fixture`] with its uses and its content as `adapt` makes them, before their
/// readiness is assessed.
fn ice_mage_fixture_with(
    adapt: impl FnOnce(
        &mut Vec<libretrv_content::tables::AbilityUse>,
        &mut libretrv_world::WorldContent,
    ),
) -> IceMageFixture {
    use crate::world::content::PlayerBuilder;
    use crate::world::content::testing::{built, entry};
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, BARE_EFFECT_COMPONENT, EffectDetail, Prefabs, SUMMON_USE, Summon,
        UseKind, prefab_key,
    };
    let [_, crash, chill, ward, passive] = ICE_MAGE_BAR.map(|(_, path, _)| path);
    let mut mage = built::knight();
    mage.abilities = ICE_MAGE_BAR
        .iter()
        .map(|&(level, path, slot)| (level, built::item(path, Some(slot))))
        .collect();
    let mut knight = built::knight();
    knight.abilities = [(1, crash, 1), (1, passive, 15)]
        .map(|(level, path, slot)| (level, built::item(path, Some(slot))))
        .into();
    let classes = [(0, knight), (6, mage)].into();
    let players =
        PlayerBuilder::from_parts(classes, vec![], vec![], BaseStats::of(Data::builtin()));
    let summon = AbilityUse {
        path: prefab_key(crash),
        components: vec![SUMMON_USE],
        kind: UseKind::Summon(Summon {
            count: 1,
            range: 5.0,
            width: 0.0,
            cost: 15.0,
            weapon: false,
            cooldown: 0.6,
            cast_modifiers: Vec::new(),
            release: 1,
            end_state: "idle".into(),
            height: 4.5,
            aim_marker: String::new(),
            use_target: true,
            scale: true,
            charges: 1,
        }),
        ..AbilityUse::default()
    };
    let effect = format!("{passive}_effect");
    let worn = wearing(passive, &[&effect]);
    // A particle effect (0x2C): a bare 0x1D2 with no shape is told to no one.
    let components = vec![BARE_EFFECT_COMPONENT, 0x2C];
    let bare = effect_prefab(&effect, components, f32::MIN, EffectDetail::Bare);
    let mut content = (*tables::placeholder()).clone();
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([bare]));
    let mut uses = vec![summon, engine_cast(chill), engine_cast(ward), worn];
    adapt(&mut uses, &mut content);
    content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
    let hub = Arc::new(entry::hub(players, Some(6)));
    let (f, to_alice, to_bob, joins) = two_players(hub, Some(6), content);
    let bar = f.host.ability_bar(SessionId(1)).unwrap();
    (f, to_alice, to_bob, bar, joins)
}

/// Each add to an effect map by its id, with its prefab, the components over it and the fields
/// of the effect's section 0.
type Added = Vec<(u64, String, Vec<u64>, Vec<u64>)>;

/// The deltas of component `kind` in the updates of `entity` among `messages`, in order.
fn deltas(messages: &[RawMessage], entity: u64, kind: u64) -> Vec<Vec<u8>> {
    let of = |message: &&RawMessage| {
        wire::WorldEntityUpdate::from_raw(message)
            .is_ok_and(|update| update.entity_or_container_id as u64 == entity)
    };
    let components = messages.iter().filter(of).flat_map(update_components);
    let bodies = components.filter(|(wire, _)| *wire == kind);
    bodies.map(|(_, body)| body).collect()
}

/// Each add to an effect map by its id, with its prefab and the components over it, each with
/// its bytes.
type Overrides = Vec<(u64, String, Vec<(u64, Vec<u8>)>)>;

/// The changes of `messages` to `holder`'s effect map f1: its adds ([`Overrides`]) and the ids it
/// removes.
fn f1_patches(messages: &[RawMessage], holder: u64) -> (Overrides, Vec<u64>) {
    map_patches(messages, holder, 1)
}

/// [`f1_patches`] of `holder`'s effect map `map`, f0 a hit's.
fn map_patches(messages: &[RawMessage], holder: u64, map: u64) -> (Overrides, Vec<u64>) {
    use libretrv_entity::{Change, ComponentView, Val};
    let (mut added, mut removed) = (Vec::new(), Vec::new());
    for body in deltas(messages, holder, 0x102) {
        let Some(patch) = ComponentView::parse_delta(0x102, &body)
            .unwrap()
            .patch(0, map)
        else {
            continue;
        };
        removed.extend(patch.removed);
        for (id, change) in patch.entries {
            let Change::Replace(Val::Obj(entry)) = change else {
                panic!("not an add: {change:?}");
            };
            let Some(Val::Prefab {
                path, overrides, ..
            }) = entry.get(0, 0)
            else {
                panic!("not a prefab reference");
            };
            added.push((id, path.clone(), overrides.clone()));
        }
    }
    (added, removed)
}

/// The changes of `messages` to `holder`'s effect map f1: its adds ([`Added`]) and the ids it
/// removes.
fn f1_changes(messages: &[RawMessage], holder: u64) -> (Added, Vec<u64>) {
    use libretrv_entity::ComponentView;
    let (patched, removed) = f1_patches(messages, holder);
    let added = patched.into_iter().map(|(id, path, overrides)| {
        let (kind, body) = &overrides[0];
        let section = ComponentView::parse_delta(*kind, body).unwrap().fields(0);
        let wires = overrides.iter().map(|(wire, _)| *wire).collect();
        (id, path, wires, section)
    });
    (added.collect(), removed)
}

/// The cooldowns `messages` start on `own`'s 0x112 (op 1), each by path with its duration.
fn cooldowns_started(messages: &[RawMessage], own: u64) -> Vec<(String, f64)> {
    use libretrv_entity::{Change, ComponentView, Val};
    let patch = |body: Vec<u8>| {
        ComponentView::parse_delta(0x112, &body)
            .unwrap()
            .named_patch(0, 2)
    };
    let entries = deltas(messages, own, 0x112).into_iter().filter_map(patch);
    let started = entries.flat_map(|patch| patch.entries);
    let started = started.filter_map(|(path, change)| match change {
        Change::Replace(Val::Obj(entry)) => match entry.get(0, 2) {
            Some(Val::F64(duration)) => Some((path, *duration)),
            other => panic!("not a duration: {other:?}"),
        },
        _ => None,
    });
    started.collect()
}

/// The running cooldowns `messages` change on `own`'s 0x112 (op 2), each by path with its f5 and f6.
fn cooldown_changes(messages: &[RawMessage], own: u64) -> Vec<(String, Option<f64>, Option<i64>)> {
    use libretrv_entity::{Change, ComponentView, Val};
    let patch = |body: Vec<u8>| {
        ComponentView::parse_delta(0x112, &body)
            .unwrap()
            .named_patch(0, 2)
    };
    let entries = deltas(messages, own, 0x112).into_iter().filter_map(patch);
    let changes = entries.flat_map(|patch| patch.entries);
    let changes = changes.filter_map(|(path, change)| match change {
        Change::Update(Val::Obj(entry)) => {
            let remaining = match entry.get(0, 5) {
                Some(Val::F64(remaining)) => Some(*remaining),
                _ => None,
            };
            let charges = match entry.get(0, 6) {
                Some(Val::Int(charges)) => Some(*charges),
                _ => None,
            };
            Some((path, remaining, charges))
        }
        _ => None,
    });
    changes.collect()
}

/// An ice mage's locked begin is cancelled, and its switches move its cooldowns and passive.
#[test]
fn an_ice_mages_locked_begin_is_cancelled_and_its_switches_move_its_cooldowns_and_passive() {
    let (mut f, mut to_alice, mut to_bob, bar, [joined, seen]) = ice_mage_fixture();
    // At the joins, her passive's add in her f1, to both, bare: no source in its section 0, no
    // 0x0C.
    use libretrv_content::tables::{BARE_EFFECT_COMPONENT, prefab_key};
    let passive = prefab_key("abilities/zqmage/passive_effect");
    let form = vec![BARE_EFFECT_COMPONENT, libretrv_entity::wires::TAGS];
    let bare = |added: &Added| -> u64 {
        let [(id, path, wires, section)] = &added[..] else {
            panic!("{added:?}");
        };
        assert_eq!((path, wires, section), (&passive, &form, &vec![0, 5]));
        *id
    };
    let worn = bare(&f1_changes(&joined, 41).0);
    assert_eq!(bare(&f1_changes(&seen, 41).0), worn);
    let t0 = Instant::now();
    // At level 1 the self-cast unlocked at level 3 is locked: its begin is cancelled, to Alice
    // alone, with nothing spent.
    let (chill, item) = bar[2].clone();
    push(&f, begin(item, 1, &chill), t0);
    f.host.drain_inbox(&mut f.store, SessionId(1));
    assert_eq!(drain(&mut to_alice), [protocol::cancel_interaction(41, 1)]);
    assert!(drain(&mut to_bob).is_empty());
    // The summon, unlocked at level 1, starts: 15 of her 100 energy spent, its begin shown.
    let (crash, item) = bar[1].clone();
    push(&f, begin(item, 2, &crash), t0);
    f.host.drain_inbox(&mut f.store, SessionId(1));
    assert!(drain(&mut to_alice).contains(&protocol::set_combat_energy_local(41, 85)));
    assert!(drain(&mut to_bob).contains(&protocol::begin_interaction(41, item as i64)));
    // She buys the knight, whose bar holds the summon and the passive too: the summon's pending
    // cooldown completes with empty strings, its switch cooldown starts at 4 s and the passive
    // moves, for both.
    let crash = prefab_key(&crash);
    let bought = f.host.purchase_class(&mut f.store, SessionId(1), "knight");
    let bought = bought.unwrap().unwrap();
    assert!(bought.changed);
    let (told, seen) = (with_own(&bought, drain(&mut to_alice)), drain(&mut to_bob));
    let complete = protocol::cooldown_complete(41, bytes::Bytes::from(crash.clone()), "", "");
    assert!(told.contains(&complete));
    assert_eq!(cooldowns_started(&told, 41), [(crash.clone(), 4.0)]);
    let (added, removed) = f1_changes(&told, 41);
    assert_eq!(removed, [worn]);
    assert_eq!(f1_changes(&seen, 41), (added.clone(), vec![worn]));
    assert_ne!(bare(&added), worn);
    // Back to the ice mage: the summon's switch cooldown alone, at 4 s (the self-casts are
    // locked), and the passive again.
    let back = f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    let (told, seen) = (with_own(&back, drain(&mut to_alice)), drain(&mut to_bob));
    assert_eq!(cooldowns_started(&told, 41), [(crash, 4.0)]);
    let again = bare(&f1_changes(&told, 41).0);
    assert_eq!(bare(&f1_changes(&seen, 41).0), again);
    // The same class again tells nothing: no cooldown, no effect, no completion.
    let same = f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    assert!(!same.changed);
    assert!(drain(&mut to_alice).is_empty() && drain(&mut to_bob).is_empty());
}

/// A class gem swaps its ability in place, and its removal swaps back.
#[test]
fn a_class_gem_swaps_its_ability_in_place_and_its_removal_swaps_back() {
    use libretrv_content::tables::{AbilityUse, Prefabs, SWAP_COMPONENT, UseKind, prefab_key};
    use libretrv_world::abilities::AbilityInput;
    const GEM: &str = "item/gem/zq_swap_gem";
    const AUGMENT: &str = "abilities/gems/zqmage_swap";
    let [shot, kept, .., passive] = ICE_MAGE_BAR.map(|(_, path, _)| path);
    let (shards, passive_hl) = ("abilities/zqmage/shards", "abilities/zqmage/passive_hl");
    let unready = "abilities/zqmage/unready";
    let fixture = ice_mage_fixture_with(|uses, content| {
        uses.push(engine_shooter(shot));
        uses.push(AbilityUse {
            path: prefab_key(unready),
            components: vec![0x550],
            kind: UseKind::Other(0x550),
            slot_type: Some(1),
            ..AbilityUse::default()
        });
        uses.push(AbilityUse {
            slot_type: Some(17),
            ..engine_shooter(shards)
        });
        uses.push(AbilityUse {
            slot_type: Some(15),
            ..wearing(passive_hl, &[&format!("{passive}_effect")])
        });
        class_gem(uses, content, GEM, AUGMENT);
        let pairs = [(shot, shards), (passive, passive_hl), (kept, unready)];
        let swap = effect_prefab(AUGMENT, vec![SWAP_COMPONENT], -1.0, swaps(&pairs));
        let prefabs = content.prefabs.iter().cloned();
        content.prefabs = Prefabs::from_prefabs(prefabs.chain([wearing_bullet(), swap]));
    });
    let (mut f, mut to_alice, mut to_bob, bar, [joined, _]) = fixture;
    let [(worn, ..)] = f1_changes(&joined, 41).0[..] else {
        panic!("not one passive effect at the join");
    };
    // The bullets every player is shown.
    let fired = |messages: &[RawMessage]| {
        let spawns = messages
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        spawns.count()
    };
    let shoot = |counter| AbilityInput::Shot {
        counter,
        origin: [0.0; 3],
        direction: [0.0, 1.0, 0.0],
    };
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    let inputs = |f: &mut Fixture, inputs: Vec<(AbilityInput, u64)>| {
        for (input, at) in inputs {
            push(f, input, ms(at));
        }
        f.host.drain_inbox(&mut f.store, SessionId(1));
    };
    // Alice's basic attack is live and fires.
    let (basic, basic_id) = bar[0].clone();
    inputs(
        &mut f,
        vec![(begin(basic_id, 1, &basic), 0), (shoot(1), 10)],
    );
    drain(&mut to_alice);
    assert_eq!(fired(&drain(&mut to_bob)), 1);
    // She sockets the gem from her bag.
    let socket = gem_socket(&mut f, GEM);
    let GemRequest::Socket { slot: at, .. } = socket else {
        unreachable!("a socket request");
    };
    drain(&mut to_alice);
    drain(&mut to_bob);
    f.host
        .gem_request(&mut f.store, SessionId(1), socket)
        .unwrap();
    // Each gets the bar and its bindings in one update, and the same effects added and removed.
    let swapped = |told: &[RawMessage], seen: &[RawMessage]| {
        for messages in [told, seen] {
            let bars: Vec<Vec<u64>> = messages
                .iter()
                .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
                .map(|m| update_components(m).into_iter().map(|(w, _)| w).collect())
                .filter(|wires: &Vec<u64>| wires.contains(&0x194))
                .collect();
            assert_eq!(bars, [vec![0x194, 0x84]]);
        }
        let (added, removed) = f1_changes(told, 41);
        assert_eq!(f1_changes(seen, 41), (added.clone(), removed.clone()));
        let added: Vec<(u64, String)> =
            added.into_iter().map(|(id, path, ..)| (id, path)).collect();
        (added, removed)
    };
    // The passive's effect moves, and the gem's goes on.
    let passive_effect = prefab_key(&format!("{passive}_effect"));
    let (added, removed) = swapped(&drain(&mut to_alice), &drain(&mut to_bob));
    let on_bar = f.host.usable_bar(SessionId(1)).unwrap();
    assert!(on_bar.iter().any(|(path, _)| *path == kept));
    assert!(!on_bar.iter().any(|(path, _)| *path == unready));
    assert_eq!(removed, [worn]);
    let [(moved, ref moved_path), (augment, ref augment_path)] = added[..] else {
        panic!("not two adds: {added:?}");
    };
    assert_eq!(
        [moved_path, augment_path],
        [&passive_effect, &prefab_key(AUGMENT)]
    );
    // The live basic attack's next shot fires nothing; `shards` begins and fires, and the
    // basic attack's begin is trvd's to cancel.
    let usable = f.host.usable_bar(SessionId(1)).unwrap();
    let held = |path: &str| usable.iter().find(|(p, _)| p == path).map(|(_, id)| *id);
    assert_eq!(held(&basic), None);
    let shards_id = held(shards).unwrap();
    inputs(&mut f, vec![(shoot(1), 200)]);
    assert_eq!(fired(&drain(&mut to_bob)), 0);
    let shards_begin = begin(shards_id, 2, shards);
    let basic_begin = begin(basic_id, 3, &basic);
    inputs(
        &mut f,
        vec![(shards_begin, 300), (shoot(2), 310), (basic_begin, 320)],
    );
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert!(seen.contains(&protocol::begin_interaction(41, shards_id as i64)));
    assert_eq!(fired(&seen), 1);
    assert!(told.contains(&protocol::cancel_interaction(41, 3)));
    // She takes the gem out while `shards` is live: the reverse, and its next shot fires nothing.
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let (_, _, gem) = inventory
        .items()
        .find(|(kind, ..)| *kind == ContainerKind::Gems)
        .unwrap();
    let remove = GemRequest::Remove {
        index: 0,
        gem: gem.item.id.0 as i64,
        keep: true,
        target: at,
    };
    f.host
        .gem_request(&mut f.store, SessionId(1), remove)
        .unwrap();
    let (added, removed) = swapped(&drain(&mut to_alice), &drain(&mut to_bob));
    assert_eq!(removed, [augment, moved]);
    let [(_, ref back)] = added[..] else {
        panic!("not one add: {added:?}");
    };
    assert_eq!(back, &passive_effect);
    let (_, basic_id) = f.host.usable_bar(SessionId(1)).unwrap()[0].clone();
    let shards_begin = begin(shards_id, 4, shards);
    let basic_begin = begin(basic_id, 5, &basic);
    inputs(
        &mut f,
        vec![(shoot(2), 500), (shards_begin, 510), (basic_begin, 520)],
    );
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(fired(&seen), 0);
    assert!(told.contains(&protocol::cancel_interaction(41, 4)));
    assert!(seen.contains(&protocol::begin_interaction(41, basic_id as i64)));
}

/// A summon of f13 0 summons at its end, and a switch cools the socketed swap's item.
#[test]
fn a_summon_of_f13_0_summons_at_its_end_and_a_switch_cools_the_socketed_swap() {
    use libretrv_content::tables::{
        AbilityUse, Prefab, Prefabs, SWAP_COMPONENT, Spawner, UseKind, prefab_key,
    };
    use libretrv_world::abilities::AbilityInput;
    const GEM: &str = "item/gem/zq_dance_gem";
    const AUGMENT: &str = "abilities/gems/zqmage_dance";
    const STAFF: &str = "abilities/zqmage/staff";
    const SWAPPED: &str = "abilities/zqmage/crash_gem";
    let fixture = ice_mage_fixture_with(|uses, content| {
        let dance = &mut uses[0];
        dance.components.push(0x146);
        dance.spawner = Some(Spawner {
            prefab: prefab_key(STAFF),
            ..Spawner::default()
        });
        let UseKind::Summon(summon) = &mut dance.kind else {
            panic!("not the summon");
        };
        summon.release = 0;
        (summon.count, summon.width, summon.use_target) = (2, 4.0, false);
        let mut swapped = AbilityUse {
            path: prefab_key(SWAPPED),
            slot_type: Some(1),
            ..dance.clone()
        };
        if let UseKind::Summon(summon) = &mut swapped.kind {
            summon.cooldown = 6.0;
        }
        uses.push(swapped);
        class_gem(uses, content, GEM, AUGMENT);
        let pair = swaps(&[(ICE_MAGE_BAR[1].1, SWAPPED)]);
        let swap = effect_prefab(AUGMENT, vec![SWAP_COMPONENT], -1.0, pair);
        let staff = Prefab {
            path: prefab_key(STAFF),
            components: vec![0x2E],
            ..Prefab::default()
        };
        let prefabs = content.prefabs.iter().cloned().chain([swap, staff]);
        content.prefabs = Prefabs::from_prefabs(prefabs);
    });
    let (mut f, mut to_alice, mut to_bob, bar, _) = fixture;
    let staff = prefab_key(STAFF);
    let staves = |messages: &[RawMessage]| {
        let spawns = messages
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        (spawns.filter(|spawn| spawn.asset_path.as_deref() == Some(&staff))).count()
    };
    // Its begin and its aim summon nothing, its end both, which Bob is shown.
    let (dance, item) = bar[1].clone();
    let (direction, target) = ([1.0, 0.0, 0.0], [0.0; 3]);
    let aim = AbilityInput::Aim {
        counter: 1,
        direction,
        target,
    };
    let end = AbilityInput::End {
        counter: 1,
        path: dance.clone(),
        until: None,
    };
    let t0 = Instant::now();
    for (inputs, staves_told) in [(vec![begin(item, 1, &dance), aim], 0), (vec![end], 2)] {
        for input in inputs {
            push(&f, input, t0);
        }
        f.host.drain_inbox(&mut f.store, SessionId(1));
        assert_eq!(staves(&drain(&mut to_bob)), staves_told);
    }
    // She sockets the gem, buys the knight and switches back.
    let socket = gem_socket(&mut f, GEM);
    f.host
        .gem_request(&mut f.store, SessionId(1), socket)
        .unwrap();
    // It is on her bar (`bar_id` finds it).
    bar_id(&f, SWAPPED);
    let bought = f.host.purchase_class(&mut f.store, SessionId(1), "knight");
    assert!(bought.unwrap().is_some_and(|switch| switch.changed));
    drain(&mut to_alice);
    f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    let told = drain(&mut to_alice);
    assert_eq!(cooldowns_started(&told, 41), [(prefab_key(SWAPPED), 6.0)]);
}

/// Empowered Growth swaps in place for its effect's life, and the class gem's aura heals a friend.
#[test]
fn empowered_growth_swaps_in_place_for_its_effects_life_and_the_class_gems_aura_heals_a_friend() {
    use libretrv_content::tables::{
        AbilityUse, Applies, ApplyEffects, EffectDetail, Filter, Finder, HealingParameters,
        MeleeShape, Prefabs, Pulse, SWAP_COMPONENT, SelfCast, UseKind, prefab_key,
    };
    const GEM: &str = "item/gem/zq_growth_gem";
    const EMPOWER: &str = "abilities/zqmage/empower";
    const SWAP: &str = "abilities/zqmage/empower_swap";
    const TRIGGER: &str = "abilities/gems/zq_growth_trigger";
    const AURA: &str = "abilities/gems/zq_growth_aura";
    const HEAL: &str = "abilities/gems/zq_growth_heal";
    let [shot, crash, ..] = ICE_MAGE_BAR.map(|(_, path, _)| path);
    let shards = "abilities/zqmage/shards";
    let effect = |path: &str, component, duration, detail| {
        effect_prefab(path, vec![component], duration, detail)
    };
    let fixture = ice_mage_fixture_with(|uses, content| {
        let mut grow = engine_cast(crash);
        if let UseKind::SelfCast(cast) = &mut grow.kind {
            *cast = SelfCast {
                effects: vec![prefab_key(EMPOWER)],
                cost: 0,
                ..cast.clone()
            };
        }
        uses[0] = AbilityUse {
            slot_type: Some(1),
            ..grow
        };
        uses.push(AbilityUse {
            slot_type: Some(17),
            ..engine_shooter(shards)
        });
        class_gem(uses, content, GEM, TRIGGER);
        let empower = EffectDetail::Apply(ApplyEffects {
            effects: vec![prefab_key(SWAP)],
            field_7: Vec::new(),
            held: true,
            ends_children: true,
            to_owner: false,
            ends_at_begin: false,
            delay: 0.0,
            icon: "ui/zq/empower.png".into(),
        });
        let swap = swaps(&[(shot, shards)]);
        let trigger = EffectDetail::Trigger(trigger(AURA, 1, 40.0));
        let aura = EffectDetail::Pulse(Pulse {
            applies: Applies {
                effect: prefab_key(HEAL),
                by_holder: true,
                ..Applies::default()
            },
            period: 1.5,
            at_holder: false,
            keeps_holder: false,
            shape: None,
            bone: String::new(),
            offset: [0.0; 3],
            delay: 1.0,
        });
        let heal = EffectDetail::Heal {
            heal: HealingParameters {
                health_share: 0.1,
                ..HealingParameters::default()
            },
            resets_save: false,
        };
        let mut aura = effect(AURA, 0x108, 12.0, aura);
        aura.components.push(0x1B0);
        aura.finder = Some(Box::new(Finder {
            count: 5,
            source: "Chunk".into(),
            shape: Some(MeleeShape::Sphere { radius: 7.0 }),
            bone: None,
            offset: [0.0; 3],
            types: vec![0, 44],
            everywhere: false,
            filter: Filter::class("Friendly"),
            sort: "None".into(),
            sort_types: Vec::new(),
        }));
        let prefabs = content.prefabs.iter().cloned().chain([
            wearing_bullet(),
            effect(EMPOWER, 0x5C, 2.0, empower),
            effect(SWAP, SWAP_COMPONENT, 3.0, swap),
            effect(TRIGGER, 0x12C, -1.0, trigger),
            aura,
            effect(HEAL, 0x1D6, 0.1, heal),
        ]);
        content.prefabs = Prefabs::from_prefabs(prefabs);
    });
    let (mut f, mut to_alice, mut to_bob, bar, _) = fixture;
    // Alice sockets the gem; Bob, 2 away, is hurt in a moment of PvP.
    let socket = gem_socket(&mut f, GEM);
    let actor = Actor::server();
    f.host
        .gem_request(&mut f.store, SessionId(1), socket)
        .unwrap();
    f.step(2, [2.0, 0.0, 0.0]);
    let hub = f.hub;
    for on in [true, false] {
        f.host
            .set_pvp(&mut f.store, actor, hub, on, Some("test"))
            .unwrap();
        if on {
            let now = Instant::now();
            assert_eq!(
                f.host
                    .strike(&mut f.store, SessionId(1), Strike::Ability, None, now),
                1
            );
        }
    }
    let most = f.host.registry.player_health(SessionId(2)).unwrap().max;
    drain(&mut to_alice);
    drain(&mut to_bob);
    // The ids of the shot and `shards` on Alice's bar, and the bar updates among messages.
    let shot_key = prefab_key(shot);
    let ids = |f: &Fixture| {
        let usable = f.host.usable_bar(SessionId(1)).unwrap();
        let id = |path: &str| usable.iter().find(|(p, _)| *p == path).map(|(_, id)| *id);
        (id(&shot_key), id(shards))
    };
    let bars = |messages: &[RawMessage]| {
        let updates = messages
            .iter()
            .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
        let wires = updates.map(|m| update_components(m).into_iter().map(|(w, _)| w).collect());
        wires
            .filter(|wires: &Vec<u64>| wires.contains(&0x194))
            .collect::<Vec<_>>()
    };
    // Its begin swaps the shot for `shards` under a fresh id, in one update to each.
    let (shot_id, _) = ids(&f);
    let t0 = Instant::now();
    let (grow, item) = bar[1].clone();
    push(&f, begin(item, 1, &grow), t0);
    f.host.drain_inbox(&mut f.store, SessionId(1));
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(
        (bars(&told), bars(&seen)),
        (vec![vec![0x194, 0x84]], vec![vec![0x194, 0x84]])
    );
    let (none, shards_id) = ids(&f);
    assert!(none.is_none() && shards_id.is_some_and(|id| Some(id) != shot_id));
    // The aura heals Bob by 10 % of his most 1 s after it went on, at the tick after the begin,
    // and 1.5 s later; the swap goes back at the first tick past 2 s.
    let mut heals = Vec::new();
    let mut back = Vec::new();
    for ms in (40..=3_000).step_by(40) {
        f.host.think(&mut f.store, t0 + Duration::from_millis(ms));
        let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
        for event in told
            .iter()
            .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok())
        {
            if event.event_name == "QueueCombatText" {
                let params = net_event::parse_params(&event.params.bytes).unwrap();
                heals.push((ms, params));
            }
        }
        if !bars(&told).is_empty() {
            back.push((ms, bars(&told), bars(&seen)));
        }
    }
    let amount = Param::Int64((most / 10.0).round() as i64);
    let text = vec![Param::Int64(41), Param::Int64(42), amount, Param::Int(5)];
    assert_eq!(heals, [(1_040, text.clone()), (2_560, text)]);
    let one = vec![vec![0x194, 0x84]];
    assert_eq!(back, [(2_040, one.clone(), one)]);
    let (again, gone) = ids(&f);
    assert!(gone.is_none() && again.is_some_and(|id| Some(id) != shot_id));
}

/// A shooter of `abilities/zq/wearing_bullet` at 30 blocks a second for 1 s, free.
fn engine_shooter(path: &str) -> libretrv_content::tables::AbilityUse {
    use libretrv_content::tables::{AbilityUse, Shooter, UseKind, prefab_key};
    AbilityUse {
        path: prefab_key(path),
        components: vec![0xBA],
        kind: UseKind::Shooter(Shooter {
            speed: 30.0,
            life: 1.0,
            bullets: vec![prefab_key("abilities/zq/wearing_bullet")],
            ..Shooter::default()
        }),
        ..AbilityUse::default()
    }
}

/// [`engine_shooter`]'s bullet: a ray whose hit does 80 of power 200 to a block, nothing to a
/// body.
fn wearing_bullet() -> libretrv_content::tables::Prefab {
    use libretrv_content::tables::{DamageInfo, Prefab, Projectile, prefab_key};
    let hit = DamageInfo {
        power: Some(200),
        block_damage: 80,
        ..DamageInfo::DEFAULT
    };
    Prefab {
        path: prefab_key("abilities/zq/wearing_bullet"),
        components: vec![0x2E, 0xAE],
        projectile: Some(Box::new(Projectile {
            life: 9.0,
            hit: hit_of(hit),
            mask: 0x40F,
            ..Projectile::default()
        })),
        gravity: Some(0.0),
        ..Prefab::default()
    }
}

/// A click on a removable effect's icon ends it with its children and nothing else.
#[test]
fn a_click_on_a_removable_effects_icon_ends_it_with_its_children_and_nothing_else() {
    use libretrv_content::tables::{
        APPLY_EFFECTS_COMPONENT, AbilityUses, ApplyEffects, BARE_EFFECT_COMPONENT, EffectDetail,
        Prefabs, REMOVABLE_COMPONENT, UseKind, prefab_key,
    };
    let [p, d, s, q] =
        ["ghost", "drain", "stats", "other"].map(|name| format!("abilities/zq/{name}"));
    let effect = |path: &str, component, removable, detail| {
        let mut made = effect_prefab(path, vec![component, REMOVABLE_COMPONENT], -1.0, detail);
        made.effect.as_mut().unwrap().base.removable = removable;
        made
    };
    let (mut f, mut to_alice, mut to_bob, item, path) = engine_fixture_with(|path, content| {
        let list = EffectDetail::Apply(ApplyEffects {
            effects: vec![prefab_key(&d), prefab_key(&s)],
            field_7: vec![prefab_key(&d)],
            held: true,
            ends_children: true,
            to_owner: false,
            ends_at_begin: false,
            delay: 0.0,
            icon: "ui/zq/ghost.png".into(),
        });
        let bare = |path: &str| {
            let mut bare = effect(path, BARE_EFFECT_COMPONENT, false, EffectDetail::Bare);
            // A particle effect (0x2C): a bare 0x1D2 with no shape is told to no one.
            bare.components.push(0x2C);
            bare
        };
        let made = [
            effect(&p, APPLY_EFFECTS_COMPONENT, true, list),
            bare(&d),
            bare(&s),
            bare(&q),
        ];
        content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(made));
        let mut cast = engine_cast(path);
        if let UseKind::SelfCast(own) = &mut cast.kind {
            own.effects = vec![prefab_key(&p), prefab_key(&q)];
        }
        content.abilities = AbilityUses::from_uses([cast]).with_readiness(&content.prefabs);
    });
    push(&f, begin(item, 1, &path), Instant::now());
    f.host.drain_inbox(&mut f.store, SessionId(1));
    let (added, _) = f1_changes(&drain(&mut to_alice), 41);
    drain(&mut to_bob);
    let id = |path: &String| {
        let key = prefab_key(path);
        added
            .iter()
            .find(|(_, prefab, ..)| *prefab == key)
            .unwrap()
            .0
    };
    let [p, d, s, q] = [&p, &d, &s, &q].map(id);
    for other in [q, p + 100] {
        f.host.click_off(&mut f.store, SessionId(1), other as i64);
        for to in [&mut to_alice, &mut to_bob] {
            assert_eq!(f1_changes(&drain(to), 41), (vec![], vec![]));
        }
    }
    f.host.click_off(&mut f.store, SessionId(1), p as i64);
    let mut ended = vec![p, d, s];
    ended.sort_unstable();
    for to in [&mut to_alice, &mut to_bob] {
        let (added, mut removed) = f1_changes(&drain(to), 41);
        removed.sort_unstable();
        assert_eq!((added, removed), (vec![], ended.clone()));
    }
}

/// An engine hit that wears blocks out takes them away, tells them whole and fills the build bag.
#[test]
fn an_engine_hit_that_wears_blocks_out_takes_them_away_and_tells_them_whole() {
    use super::outbox::FRAME_MESSAGES;
    use libretrv_content::tables::{AbilityUses, ItemCatalog, ItemDef, Prefabs};
    let (mut f, mut to_alice, mut to_bob, item, path) = engine_fixture_with(|path, content| {
        let prefabs = content.prefabs.iter().cloned().chain([wearing_bullet()]);
        content.prefabs = Prefabs::from_prefabs(prefabs);
        content.abilities =
            AbilityUses::from_uses([engine_shooter(path)]).with_readiness(&content.prefabs);
        // The colour block's own item, which breaking it gives.
        let block = ItemDef {
            category: "Blocks".into(),
            ..ItemDef::new(PLAZA_ITEM)
        };
        content.items = ItemCatalog::from_items(vec![block]).into();
    });
    // Alice places a colour block (50 to wear) on the flat ground beside her.
    f.step(1, [40.0, 0.0, 0.0]);
    let block = [105, 85, 64];
    let t0 = Instant::now();
    f.host.build(&mut f.store, SessionId(1), place(block), t0);
    for session in [1, 2] {
        assert_eq!(wear_and_changes(&mut f, session).1, [block]);
    }
    drain(&mut to_alice);
    drain(&mut to_bob);
    // She shoots it from beside it: its bullet's hit of 80 wears it out at once.
    push(&f, begin(item, 1, &path), t0);
    let shot = libretrv_world::abilities::AbilityInput::Shot {
        counter: 1,
        origin: [103.5, 85.5, 64.5],
        direction: [1.0, 0.0, 0.0],
    };
    push(&f, shot, t0 + Duration::from_millis(10));
    f.host.drain_inbox(&mut f.store, SessionId(1));
    for tick in 1..=5 {
        f.host
            .think(&mut f.store, t0 + Duration::from_millis(40 * tick));
    }
    for session in [1, 2] {
        let messages = drain(f.maps.get_mut(&session).unwrap());
        assert_eq!(
            wear_and_changes_in(&messages),
            (vec![(block, 50, Some(200), Some(41))], vec![block]),
            "session {session}"
        );
        // The last hit comes before the change (docs/flows.md).
        let hit = messages
            .iter()
            .position(|m| wire::MapdataBlockDamage::from_raw(m).is_ok());
        let change = messages
            .iter()
            .position(|m| reading::parse_block_change(m).is_some());
        assert!(hit < change, "session {session}");
    }
    // Its item reaches Alice's build bag in one delta; nobody sees a cube of trvd's.
    let cubes = |messages: &[RawMessage]| {
        messages
            .iter()
            .filter_map(|message| wire::WorldSpawnEntity::from_raw(message).ok())
            .filter(|spawn| {
                let item = PLAZA_ITEM.as_bytes();
                spawn.entity.windows(item.len()).any(|bytes| bytes == item)
            })
            .count()
    };
    let (alice, bob) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!((cubes(&alice), cubes(&bob)), (0, 0));
    assert_eq!(deltas(&alice, 41, 0x192).len(), 1);
    // The one she placed from her starter stack is back.
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    let starter = u64::from(crate::world::content::STARTER_BLOCK_COUNT);
    assert_eq!(held.count_of(PLAZA_ITEM), starter);
    // A blast that wears out 1,331 blocks in one tick, as `item/testbomb` broke some 1,300 in the
    // hub, reaches its hitter in frames of at most FRAME_MESSAGES, both connections open.
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    drain(&mut to_alice);
    drain(f.maps.get_mut(&1).unwrap());
    let tool = BlockTool {
        power: 300,
        damage: 1000,
        damage_type: 3,
    };
    let cube: Vec<[i32; 3]> = (98..109)
        .flat_map(|x| (74..85).flat_map(move |y| (59..70).map(move |z| [x, y, z])))
        .collect();
    let worn = cube.iter().map(|&pos| Outgoing {
        to: SessionId(1),
        event: WorldEvent::BlockWornOut {
            pos: build::block_pos(pos),
            tool,
        },
    });
    f.host
        .route_engine(&mut f.store, worn.collect(), Instant::now());
    let map = f.maps.get_mut(&1).unwrap();
    let frames = drain_frames(map);
    assert!(!map.fell_behind().is_cancelled() && !to_alice.fell_behind().is_cancelled());
    assert!(frames.iter().all(|frame| frame.len() <= FRAME_MESSAGES));
    let shown: HashSet<[i32; 3]> = frames
        .iter()
        .flat_map(|frame| wear_and_changes_in(frame).1)
        .collect();
    assert!(cube.iter().all(|cell| shown.contains(cell)));
}

/// A made-up thrower of [`wearing_bullet`] at 12 blocks a second under gravity −10, consumed,
/// its client predicting it or not.
fn zq_thrower(path: &str, predicted: bool) -> libretrv_content::tables::AbilityUse {
    use libretrv_content::tables::{AbilityUse, THROWER_USE, Thrower, UseKind, prefab_key};
    AbilityUse {
        path: prefab_key(path),
        components: vec![THROWER_USE],
        kind: UseKind::Thrower(Thrower {
            bullet: prefab_key("abilities/zq/wearing_bullet"),
            speed: 12.0,
            gravity: -10.0,
            consumes: true,
            slow: 1.0,
            cost: 0.0,
            predicted,
            cooldown: 0.0,
            fuel: 0.0,
            field_22: false,
            masks: [Vec::new(), Vec::new()],
            charges: 1,
            charge: None,
        }),
        ..AbilityUse::default()
    }
}

/// A made-up launcher of [`wearing_bullet`] at 12 blocks a second under gravity −10, a 0.5 s
/// cooldown, free.
fn zq_launcher(path: &str) -> libretrv_content::tables::AbilityUse {
    use libretrv_content::tables::{AbilityUse, LAUNCHER_USE, Launcher, UseKind, prefab_key};
    AbilityUse {
        path: prefab_key(path),
        components: vec![LAUNCHER_USE],
        kind: UseKind::Launcher(Launcher {
            bullet: prefab_key("abilities/zq/wearing_bullet"),
            cost: 0.0,
            speed: 12.0,
            gravity: -10.0,
            cooldown: 0.5,
            bone: String::new(),
            lift: -0.25,
            repeat: false,
            life: None,
            mask: Vec::new(),
        }),
        ..AbilityUse::default()
    }
}

/// A bomb thrown from the bag draws once, takes one, and its blast breaks a block.
#[test]
fn a_thrown_bomb_draws_once_takes_one_and_its_blast_breaks_a_block() {
    use crate::world::actions::Actions;
    use libretrv_content::tables::{AbilityUse, AbilityUses, Explosion, ItemCatalog, ItemDef};
    use libretrv_content::tables::{MeleeShape, Prefab, Prefabs, Spawner, prefab_key};
    const BOMB: &str = "item/zq/bomb";
    const BLAST: &str = "abilities/zq/blast";
    const GLITTER: &str = "abilities/zq/glitter";
    let (mut f, mut to_alice, mut to_bob, _, _) = engine_fixture_with(|path, content| {
        // The shell wears nothing itself; where it hits, a blast of its hit in a sphere of 4.
        let mut shell = wearing_bullet();
        let hit = shell.projectile.as_deref().unwrap().hit.clone();
        shell.projectile.as_mut().unwrap().hit.hit.block_damage = 0;
        let prefab = prefab_key(BLAST);
        shell.spawner = Some(Box::new(Spawner {
            prefab,
            ..Spawner::default()
        }));
        let shape = Some(MeleeShape::Sphere { radius: 4.0 });
        let explosion = Explosion {
            hit,
            shape,
            offset: [0.0; 3],
            max_targets: 100,
            removes: true,
        };
        let blast = Prefab {
            path: prefab_key(BLAST),
            components: vec![0x2E, 0xB2],
            explosion: Some(Box::new(explosion)),
            ..Prefab::default()
        };
        let prefabs = content.prefabs.iter().cloned().chain([shell, blast]);
        content.prefabs = Prefabs::from_prefabs(prefabs);
        // The class's throw equips to Ability1.
        let glitter = AbilityUse {
            slot_type: Some(2),
            ..zq_thrower(GLITTER, true)
        };
        let uses = [
            engine_cast(path),
            zq_thrower(BOMB, true),
            zq_thrower("item/zq/ball", false),
            glitter,
        ];
        content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
        let bomb = ItemDef {
            category: "Items".into(),
            stackable: true,
            ..ItemDef::new(BOMB)
        };
        content.items = ItemCatalog::from_items(vec![ItemDef::new(PLAZA_ITEM), bomb]).into();
    });
    // Alice holds 2 bombs in her bag and stands beside a colour block she placed.
    let (alice, server) = (f.host.members[&SessionId(1)].account, Actor::server());
    let stack = [libretrv_world::ItemStack::new(BOMB, 2)];
    f.host
        .grant_items(&mut f.store, server, "test", alice, &stack, "test")
        .unwrap();
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    let (.., slot) = held
        .items()
        .find(|(.., slot)| slot.item.prefab == BOMB)
        .unwrap();
    let bomb = slot.item.id.0 as i64;
    f.step(1, [40.0, 0.0, 0.0]);
    let (block, t0) = ([105, 85, 64], Instant::now());
    f.host.build(&mut f.store, SessionId(1), place(block), t0);
    wear_and_changes(&mut f, 1);
    wear_and_changes(&mut f, 2);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let (game, mut actions) = (Game::new(&f, t0), Actions::default());
    // Her client's begin, throw (45° down along +x, from `container`) and end of `item`, routed
    // into her inbox as the game connection routes them; what she is told at once.
    let bag = ContainerKind::Adventure.index();
    let mut throw = |f: &Fixture, item: i64, counter: i64, path: &str, container: u32| {
        let mut aim = net_event::encode_params(&[Param::Vec3f([1.0, -1.0, 0.0])]);
        aim.push(0x00);
        let name = Param::text(net_event::SET_AIM_DIRECTION_AND_FIRE);
        let (item, counter) = (Param::Int64(item), Param::Int64(counter));
        let mut own = Vec::new();
        for (event, params, component) in [
            (
                net_event::BEGIN_OR_QUEUE_INTERACTION,
                vec![item.clone(), counter.clone(), Param::text(path)],
                None,
            ),
            (
                net_event::RECEIVE_ITEM_RPC_FROM_CLIENT,
                vec![
                    item,
                    name,
                    Param::Int(57),
                    counter.clone(),
                    Param::text(aim),
                ],
                Some(container),
            ),
            (
                net_event::END_OR_QUEUE_INTERACTION,
                vec![counter, Param::text(path)],
                None,
            ),
        ] {
            let context = game.context(tokio::time::Instant::now(), component);
            let answer = actions.on_event(&context, event, &params).unwrap();
            for input in answer.draws.iter().chain(&answer.inputs) {
                push(f, input.clone(), t0);
            }
            own.extend(answer.own);
        }
        own
    };
    assert_eq!(
        throw(&f, 9_999, 1, "item/zq/ball", bag),
        [vec![protocol::cancel_interaction(41, 1)]]
    );
    // The class's throw, named by no class here, keeps its route: trvd does not cancel it.
    assert!(throw(&f, 9_998, 2, GLITTER, bag).is_empty());
    f.host.drain_inbox(&mut f.store, SessionId(1));
    let cancel = protocol::cancel_interaction(41, 2);
    assert!(!drain(&mut to_alice).contains(&cancel));
    // A throw from her build bag, which does not hold the bomb, takes none.
    let build = ContainerKind::Build.index();
    assert!(throw(&f, bomb, 3, BOMB, build).is_empty());
    f.host.drain_inbox(&mut f.store, SessionId(1));
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(held.count_of(BOMB), 2);
    assert!(throw(&f, bomb, 4, BOMB, bag).is_empty());
    f.host.drain_inbox(&mut f.store, SessionId(1));
    for tick in 1..=8 {
        f.host
            .think(&mut f.store, t0 + Duration::from_millis(40 * tick));
    }
    // Her one shell's form-A spawn holds her and her third draw: the ball drew nothing, the
    // class's throw and the failed throw once each.
    let told = drain(&mut to_alice);
    let shell = prefab_key("abilities/zq/wearing_bullet");
    let spawns: Vec<(wire::WorldSpawnEntity, &RawMessage)> = told
        .iter()
        .filter_map(|m| Some((wire::WorldSpawnEntity::from_raw(m).ok()?, m)))
        .filter(|(spawn, _)| spawn.asset_path.as_deref() == Some(shell.as_str()))
        .collect();
    let [(spawn, message)] = &spawns[..] else {
        panic!("not one shell: {told:?}");
    };
    let mut draws = libretrv_world::abilities::Prediction::new(41);
    draws.next_u64();
    draws.next_u64();
    let draw = draws.next_u64() as i64;
    assert_eq!(
        (spawn.owner_entity_id, spawn.unknown_7),
        (Some(41), Some(draw))
    );
    // At f1 along the aim lifted by atan 0.4: 12 × (0.919, −0.394, 0), under f2.
    let (_, transform) = update_components(message)
        .into_iter()
        .find(|c| c.0 == 0x2E)
        .unwrap();
    let transform = libretrv_entity::ComponentView::parse_delta(0x2E, &transform).unwrap();
    assert_eq!(transform.field(3), Some(libretrv_entity::Val::F32(-10.0)));
    let velocity = transform.field(1);
    let Some(libretrv_entity::Val::Floats(velocity)) = velocity else {
        panic!("{velocity:?}");
    };
    let expected = [11.029_8, -4.727_0, 0.0];
    assert!(
        velocity
            .iter()
            .zip(expected)
            .all(|(v, e)| (v - e).abs() < 1e-3),
        "{velocity:?}"
    );
    // One bomb is left, as her bag's delta told her; the blast broke the block.
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(held.count_of(BOMB), 1);
    assert!(!deltas(&told, 41, 0x196).is_empty());
    // Each player gets the blast's hits, then its changes, in one map frame ...
    let one_frame = |f: &mut Fixture, session: u64| {
        let frames = drain_frames(f.maps.get_mut(&session).unwrap());
        let [frame] = &frames[..] else {
            panic!("session {session}: {} map frames", frames.len());
        };
        let (damage, changes) = wear_and_changes_in(frame);
        let hits = frame
            .iter()
            .take_while(|m| reading::parse_block_change(m).is_none());
        assert_eq!(
            hits.count(),
            damage.len(),
            "session {session}: the hits first"
        );
        (damage, changes)
    };
    for session in [1, 2] {
        let (damage, changes) = one_frame(&mut f, session);
        assert!(
            damage.len() > 1 && changes.contains(&block),
            "session {session}"
        );
    }
    // ... and the regrowth of the cells it cracked in one more.
    let regrown = t0 + Duration::from_millis(400) + tuning().wear.regrow_after;
    f.host.think(&mut f.store, regrown);
    for session in [1, 2] {
        let (damage, changes) = one_frame(&mut f, session);
        assert!(damage.len() > 1 && damage.iter().all(|d| d.1 < 0) && changes.is_empty());
    }
}

/// A conveyance's launcher fires as its rider plays it, on a mount or a boat, and never on foot.
#[test]
fn a_conveyance_fires_glides_swims_and_sails_as_its_rider_plays_it() {
    use crate::world::actions::Actions;
    use crate::world::classes::CLASS_NUMBERS;
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_content::tables::prefab_key;
    use libretrv_content::tables::{AbilityUses, Applies, ApplyEffects, BARE_EFFECT_COMPONENT};
    use libretrv_content::tables::{BLOCK_TRIGGER_COMPONENT, BlockConverter, BlockEntry, Effect};
    use libretrv_content::tables::{EffectDetail, IDENTITY_COMPONENT, ItemCatalog, ItemDef};
    use libretrv_content::tables::{MOUNT_DATA_COMPONENT, MeleeShape, MountAccessory};
    use libretrv_content::tables::{PlacementMaterial, Prefab, Prefabs, RIDE_TRIGGER_COMPONENT};
    use libretrv_entity::{Change, ComponentView, Obj, Val};
    use libretrv_world::abilities::{AbilityInput, Prediction};
    use libretrv_world::adventure::SEA_LEVEL;
    use libretrv_world::liquids::WATER_VFX;
    use libretrv_world::worlds::ZoneLevel;
    use libretrv_world::{BlockCatalog, BlockKey};
    const CANNON: &str = "abilities/zq/cannon";
    const HULL_CANNON: &str = "collections/boat/zq_cannon";
    let (mut f, mut to_alice, mut to_bob, _, _) = engine_fixture_with(|path, content| {
        let prefabs = content.prefabs.iter().cloned().chain([wearing_bullet()]);
        content.prefabs = Prefabs::from_prefabs(prefabs);
        let uses = [
            engine_cast(path),
            zq_launcher(CANNON),
            zq_launcher(HULL_CANNON),
        ];
        content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
        // The conveyances she has chosen, each attaching its gun at slot 29 for 17, in any kind.
        let conveyance = |kind: &str, gun: &str| ItemDef {
            components: vec![IDENTITY_COMPONENT, MOUNT_DATA_COMPONENT],
            accessories: vec![MountAccessory {
                slot_type: 29,
                attach_point: "AP_head".into(),
                prefab: gun.into(),
                stands_for: 17,
                kind: -1,
            }],
            ..ItemDef::new(&format!("collections/{kind}/{SYNTHETIC_MARK}_1"))
        };
        let items = vec![conveyance("mount", CANNON), conveyance("boat", HULL_CANNON)];
        content.items = ItemCatalog::from_items(items).into();
    });
    // Alice stands beside a colour block she placed; her taps aim at it.
    f.step(1, [40.0, 0.0, 0.0]);
    let (block, t0) = ([105, 85, 64], Instant::now());
    f.host.build(&mut f.store, SessionId(1), place(block), t0);
    wear_and_changes(&mut f, 1);
    let mut tap = |f: &mut Fixture, gun: &str, counter: i64, at: Instant| {
        let (origin, direction) = ([103.5, 86.0, 64.5], [1.0, 0.0, 0.0]);
        push(f, begin(7, counter, gun), at);
        push(
            f,
            AbilityInput::Shot {
                counter,
                origin,
                direction,
            },
            at,
        );
        f.host.drain_inbox(&mut f.store, SessionId(1));
        f.host.think(&mut f.store, at + Duration::from_millis(40));
        drain(&mut to_alice)
    };
    let shell = prefab_key("abilities/zq/wearing_bullet");
    let shells = |messages: &[RawMessage]| -> Vec<wire::WorldSpawnEntity> {
        let spawns = messages
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        spawns
            .filter(|spawn| spawn.asset_path.as_deref() == Some(&shell))
            .collect()
    };
    let mut draws = Prediction::new(41);
    let told = tap(&mut f, CANNON, 1, t0);
    draws.next_u64();
    assert!(told.contains(&protocol::cancel_interaction(41, 1)) && shells(&told).is_empty());
    drain(&mut to_bob);
    let riding = |slot, kind| crate::world::actions::Riding {
        slot: Some(slot),
        kind,
        shown: Some(slot),
        joins: true,
    };
    // Its gun works in any kind, so the mount puts it on her bar.
    let mounted = f.host.ride(&mut f.store, SessionId(1), riding(12, 0));
    assert!(mounted.is_some());
    let told = tap(&mut f, CANNON, 2, t0);
    let ready = protocol::cooldown_complete(41, bytes::Bytes::from(prefab_key(CANNON)), "", "");
    let [spawn] = &shells(&told)[..] else {
        panic!("not one shell: {told:?}");
    };
    assert!(!told.contains(&ready));
    let draw = Some(draws.next_u64() as i64);
    assert_eq!((spawn.owner_entity_id, spawn.unknown_7), (Some(41), draw));
    let frames = drain_frames(&mut to_bob);
    let frame = frames.iter().find(|frame| !shells(frame).is_empty());
    let relay = protocol::aim_direction(41, 7, [1.0, 0.0, 0.0]);
    assert_eq!(
        frame.map(|frame| (frame.len(), &frame[0])),
        Some((2, &relay))
    );
    assert!(wear_and_changes(&mut f, 2).1.contains(&block));
    f.host.ride(&mut f.store, SessionId(1), riding(14, 3));
    let told = tap(&mut f, CANNON, 3, t0 + Duration::from_millis(600));
    assert!(told.contains(&protocol::cancel_interaction(41, 3)) && told.contains(&ready));
    let told = tap(&mut f, HULL_CANNON, 4, t0 + Duration::from_millis(600));
    assert_eq!(shells(&told).len(), 1);
    // In flight: a flying mount's launcher joins her bar at take-off under a fresh
    // id and leaves at landing, and a worn 0x5A of kind 2 hears both.
    let (rides, child) = ("abilities/zq/rides", "abilities/zq/rides_child");
    let (mut f, mut to_alice, _, _, _) = engine_fixture_with(|path, content| {
        let effect = |path, components, detail| effect_prefab(path, components, -1.0, detail);
        let applies = Applies {
            effect: prefab_key(child),
            by_holder: true,
            ..Applies::default()
        };
        let detail = EffectDetail::RideTrigger {
            applies,
            slot: -1,
            kind: protocol::WINGS_KIND,
        };
        // A particle effect (0x2C): a bare 0x1D2 with no shape is told to no one.
        let made = [
            effect(rides, vec![RIDE_TRIGGER_COMPONENT], detail),
            effect(child, vec![BARE_EFFECT_COMPONENT, 0x2C], EffectDetail::Bare),
        ];
        let prefabs = content.prefabs.iter().cloned().chain([wearing_bullet()]);
        content.prefabs = Prefabs::from_prefabs(prefabs.chain(made));
        let uses = [wearing(path, &[rides]), zq_launcher(CANNON)];
        content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
        let mount = ItemDef {
            components: vec![IDENTITY_COMPONENT, MOUNT_DATA_COMPONENT],
            accessories: vec![MountAccessory {
                slot_type: 29,
                attach_point: "AP_head".into(),
                prefab: CANNON.into(),
                stands_for: 17,
                kind: protocol::WINGS_KIND,
            }],
            ..ItemDef::new(&format!("collections/mount/{SYNTHETIC_MARK}_1"))
        };
        content.items = ItemCatalog::from_items(vec![mount]).into();
    });
    f.step(1, [40.0, 0.0, 0.0]);
    let t0 = Instant::now();
    let (game, mut actions) = (Game::new(&f, t0), Actions::default());
    // Her client's event, through the game actions to the world host as the game connection
    // carries it; the updates of a change of her bar back.
    let mut act = |f: &mut Fixture, event: &str, params: &[Param]| {
        let context = game.context(tokio::time::Instant::now(), None);
        let riding = actions.on_event(&context, event, params).unwrap().riding;
        f.host.ride(&mut f.store, SessionId(1), riding.unwrap())
    };
    let mounted = [Param::Uint(2), Param::Int(12)];
    assert!(act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted).is_none());
    assert!(map_patches(&drain(&mut to_alice), 41, 0).0.is_empty());
    let before = f.host.own_ids(EntityId(41)).embedded;
    let [mine, theirs] = act(&mut f, net_event::ENABLE_WINGS_MOVEMENT, &[]).unwrap();
    let components = update_components(&mine);
    let wires = |components: &[(u64, Vec<u8>)]| -> Vec<u64> {
        components.iter().map(|(wire, _)| *wire).collect()
    };
    // Her own client is told no kind: it picks its own.
    assert_eq!(wires(&components), [0x194, 0x84]);
    // The others get the conveyance too, gliding without a slot: they keep the mount.
    let gliding = protocol::conveyance_body(protocol::WINGS_KIND, None);
    let told = update_components(&theirs);
    assert_eq!(wires(&told), [0x194, 0x84, protocol::CONVEYANCE_COMPONENT]);
    assert_eq!(told[2].1, gliding);
    let (added, _) = map_patches(&drain(&mut to_alice), 41, 0);
    let [(on, prefab, _)] = &added[..] else {
        panic!("not one effect on: {added:?}");
    };
    assert_eq!(prefab, &prefab_key(child));
    let bar = ComponentView::parse_delta(0x194, &components[0].1).unwrap();
    let [(slot, Change::Update(Val::Obj(held)))] = &bar.patch(0, 0).unwrap().entries[..] else {
        panic!("one slot changes: {bar:?}");
    };
    let Some(Val::Prefab { path, id, .. }) = held.get(0, 0) else {
        panic!("the slot holds an item: {held:?}");
    };
    let cannon = u64::try_from(*id).unwrap();
    assert_eq!((path.as_str(), before.contains(&cannon)), (CANNON, false));
    let bound = |body: &[u8]| ComponentView::parse_delta(0x84, body).unwrap().patch(0, 0);
    let global = 400 + i64::try_from(*slot).unwrap();
    let entries = bound(&components[1].1).unwrap().entries;
    assert_eq!(entries, [(29, Change::Update(Val::Int(global)))]);
    // While she flies, the launcher's begin and shot fire.
    push(&f, begin(cannon, 1, CANNON), t0);
    let (origin, direction) = ([103.5, 86.0, 64.5], [1.0, 0.0, 0.0]);
    let shot = AbilityInput::Shot {
        counter: 1,
        origin,
        direction,
    };
    push(&f, shot, t0);
    f.host.drain_inbox(&mut f.store, SessionId(1));
    f.host.think(&mut f.store, t0 + Duration::from_millis(40));
    let told = drain(&mut to_alice);
    let shell = prefab_key("abilities/zq/wearing_bullet");
    let spawns = told
        .iter()
        .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
    let fired = spawns.filter(|spawn| spawn.asset_path.as_deref() == Some(&shell));
    assert!(!told.contains(&protocol::cancel_interaction(41, 1)));
    assert_eq!(fired.count(), 1);
    // Her landing empties the slot and unbinds it, back on the mount.
    let [mine, theirs] = act(&mut f, net_event::DISABLE_WINGS_MOVEMENT, &[]).unwrap();
    assert_eq!(map_patches(&drain(&mut to_alice), 41, 0).1, [*on]);
    let told = update_components(&theirs);
    assert_eq!(told[2].1, protocol::conveyance_body(0, Some(12)));
    let components = update_components(&mine);
    let bar = ComponentView::parse_delta(0x194, &components[0].1).unwrap();
    let empty = Change::Update(protocol::empty_slot());
    assert_eq!(bar.patch(0, 0).unwrap().entries, [(*slot, empty)]);
    let entries = bound(&components[1].1).unwrap().entries;
    assert_eq!(entries, [(29, Change::Update(Val::Int(-1)))]);
    assert_eq!(components.len(), 2);
    // Touchdown's landing in its client's order. A glide's fold before its
    // landing move waits for the ground, so that the block trigger it laid runs.
    let path = |name: &str| prefab_key(&format!("abilities/zq/gl4_{name}"));
    let (mut f, mut to_alice, _, _, _) = engine_fixture_with(|worn, content| {
        let effect =
            |name: &str, components, detail| effect_prefab(&path(name), components, -1.0, detail);
        let rides = EffectDetail::RideTrigger {
            applies: Applies {
                effect: path("s"),
                by_holder: true,
                ..Applies::default()
            },
            slot: protocol::WINGS_SLOT,
            kind: -1,
        };
        let lays = EffectDetail::Apply(ApplyEffects {
            effects: vec![path("b")],
            held: true,
            ends_children: true,
            delay: 2.0,
            ..ApplyEffects::default()
        });
        let feet = vec![BlockEntry {
            effect: path("t"),
            blocks: Vec::new(),
            tracked: false,
        }];
        let lands = EffectDetail::BlockTrigger {
            feet,
            body: Vec::new(),
            with_caster: true,
        };
        let made = [
            effect("r", vec![RIDE_TRIGGER_COMPONENT], rides),
            effect("s", vec![0x5C], lays),
            effect("b", vec![BLOCK_TRIGGER_COMPONENT, 0x2C], lands),
            effect("t", vec![BARE_EFFECT_COMPONENT, 0x2C], EffectDetail::Bare),
        ];
        content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(made));
        let worn = wearing(worn, &[&path("r")]);
        content.abilities = AbilityUses::from_uses([worn]).with_readiness(&content.prefabs);
    });
    let t0 = Instant::now();
    let (game, mut actions) = (Game::new(&f, t0), Actions::default());
    // Her client's events of one frame through the game actions to the world host; what the
    // others are told.
    let mut act = |f: &mut Fixture, frame: &[(&str, Vec<Param>)]| {
        let context = game.context(tokio::time::Instant::now(), None);
        let mut others = Vec::new();
        for (event, params) in frame {
            let answer = actions.on_event(&context, event, params).unwrap();
            if let Some(riding) = answer.riding {
                f.host.ride(&mut f.store, SessionId(1), riding);
            }
            others.extend(answer.others.into_iter().flat_map(|(messages, _)| messages));
        }
        others
    };
    let (mounts, hides) = (
        net_event::SET_CLIENT_MOUNTED,
        net_event::HIDE_EQUIPMENT_SLOT,
    );
    let frame = |state, hide: u64| {
        let mut frame = vec![
            (mounts, vec![Param::Uint(state), Param::Int(13)]),
            (hides, vec![Param::Int(0), Param::Uint(hide), Param::Int(1)]),
        ];
        frame.extend((state != 0).then(|| (net_event::ENABLE_WINGS_MOVEMENT, Vec::new())));
        frame
    };
    let (take_off, fold) = (frame(2, 2), frame(0, 0));
    let riding = |f: &Fixture| f.host.members[&SessionId(1)].riding;
    let think = |f: &mut Fixture, ms| f.host.think(&mut f.store, t0 + Duration::from_millis(ms));
    let prefab = |name: &str, added: &Overrides| added.iter().any(|(_, at, _)| *at == path(name));
    f.step(1, [0.0, 0.0, 0.0]);
    f.step(1, [0.0, 5.0, 0.0]);
    drain(&mut to_alice);
    // The others' updates of one take-off; folded before B, the landing gives no T.
    let others = act(&mut f, &take_off);
    let update = protocol::conveyance_update(41, protocol::WINGS_KIND, Some(13), 1);
    let wings = protocol::wings_movement(41, true);
    assert_eq!(others, [update, protocol::hide_mask_update(41, 1), wings]);
    think(&mut f, 1_700);
    assert_eq!(riding(&f), Some(13));
    act(&mut f, &fold);
    f.step(1, [0.0, 0.0, 0.0]);
    think(&mut f, 2_500);
    let (added, _) = map_patches(&drain(&mut to_alice), 41, 1);
    assert!(!prefab("b", &added) && !prefab("t", &added));
    // Again, past B: the fold 0.15 over the ground ends nothing; the landing tells T, then B goes.
    f.step(1, [0.0, 5.0, 0.0]);
    act(&mut f, &take_off);
    think(&mut f, 2_600);
    let (added, _) = map_patches(&drain(&mut to_alice), 41, 1);
    let (b, ..) = added.iter().find(|(_, at, _)| *at == path("b")).unwrap();
    f.step(1, [0.0, 0.15, 0.0]);
    act(&mut f, &fold);
    let none = (Vec::new(), Vec::new());
    assert_eq!(
        (map_patches(&drain(&mut to_alice), 41, 1), riding(&f)),
        (none, None)
    );
    f.step(1, [0.0, 0.0, 0.0]);
    let told: Vec<_> = (drain(&mut to_alice).iter())
        .map(|m| map_patches(std::slice::from_ref(m), 41, 1))
        .collect();
    let t = told.iter().position(|(added, _)| prefab("t", added));
    let gone = told.iter().position(|(_, gone)| gone.contains(b));
    assert!(t.is_some() && t < gone, "{told:?}");
    // A swimmer's liquid state and water's effect go to her and to Bob, layer by
    // layer, and no gravity.
    // Water's effect under the exe's path, made up but for its component and tag.
    let water = Prefab {
        path: WATER_VFX.into(),
        components: vec![0x136],
        tags: vec!["transient".into()],
        effect: Some(Effect {
            component: 0x136,
            base: effect_base(f32::MIN),
            detail: EffectDetail::Other,
        }),
        ..Prefab::default()
    };
    let mut content = (*tables::placeholder()).clone();
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([water]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let level = ZoneLevel::new(1).unwrap();
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let sea = f
        .host
        .create_tier_world(&mut f.store, admin, level, Some(5));
    f.hub = sea.unwrap().world.id;
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let seat = Seat::Puppet { visible: true };
    let (mut to_alice, _) = f.join_seat(1, alice, 41, seat);
    let (mut to_bob, _) = f.join_seat(2, bob, 42, seat);
    // Above the Sea of Regret past the world's edge, in its top cell, a layer down, back up, out.
    let sea_level = SEA_LEVEL as f32;
    for y in [3.0, 0.4, -0.6, 0.4, 2.0] {
        f.moved(1, [7_000.5, sea_level + y, 40.5]);
    }
    for told in [drain(&mut to_alice), drain(&mut to_bob)] {
        let field = |state: &ComponentView<'_>, num| match state.get(0, num) {
            Some(Val::I64(value) | Val::Int(value)) => Some(value),
            _ => None,
        };
        let states: Vec<[Option<i64>; 3]> = deltas(&told, 41, 0x26)
            .iter()
            .map(|body| {
                let state = ComponentView::parse_delta(0x26, body).unwrap();
                [0, 1, 2].map(|num| field(&state, num))
            })
            .collect();
        let (added, removed) = f1_changes(&told, 41);
        let [(effect, path, ..)] = &added[..] else {
            panic!("water's effect, once: {added:?}");
        };
        assert_eq!(path, WATER_VFX);
        let id = i64::try_from(*effect).unwrap();
        assert_eq!(
            states,
            [
                [Some(id), Some(19), None],
                [None, None, Some(16)],
                [None, None, Some(0)],
                [Some(0), Some(0), None],
            ]
        );
        assert_eq!(removed, [*effect]);
        let transforms = deltas(&told, 41, 0x2E);
        let gravity = |body: &[u8]| ComponentView::parse_delta(0x2E, body).unwrap().get(0, 3);
        assert!(transforms.iter().all(|body| gravity(body).is_none()));
    }
    // A galleon tramples nothing and its 18 particle mappings ride with it, a costume's before
    // them; a dragon's destroyer breaks the dirt its box overlaps.
    const HARVESTER: &str = "abilities/zq/harvester";
    const DESTROYER: &str = "abilities/zq/destroyer";
    const TUFT: &str = "placeable/block/natural/zq_tuft";
    const DIRT: &str = "placeable/block/natural/zq_dirt";
    const HARD: &str = "placeable/block/natural/zq_hard_dirt";
    let (mut f, mut to_alice, _, _, _) = engine_fixture_with(|path, content| {
        // A grass tuft (block type 8), dirt (1) and hard dirt (50) in the palette; a harvester and
        // a destroyer: block converters.
        let key = |path, block_type| {
            let material = PlacementMaterial {
                block_type,
                flags: 0,
                value: 0,
            };
            BlockKey::with_material(path, material)
        };
        // Its hits' power is the data's, here made up.
        let tuning = include_str!("../../../../../data/tuning.yaml")
            .replace("trample_power: 1000", "trample_power: 777");
        let mobs = include_str!("../../../../../data/mobs.yaml");
        let biomes = include_str!("../../../../../data/biomes.yaml");
        let traps = include_str!("../../../../../data/traps.yaml");
        content.data = Arc::new(Data::parse(mobs, biomes, &tuning, traps).unwrap());
        let keys = content.blocks.iter().map(|entry| entry.key.clone());
        let keys = keys.chain([key(TUFT, 8), key(DIRT, 1), key(HARD, 50)]);
        content.blocks = BlockCatalog::from_keys(keys).unwrap();
        let converter = |path, hardness, y| Prefab {
            path: prefab_key(path),
            converter: Some(Box::new(BlockConverter {
                hardness,
                refused_flags: 2,
                shape: MeleeShape::Box { size: [1.0; 3] },
                offset: [0.0, y, 0.0],
                period: 1.0 / 60.0,
                refused: Vec::new(),
                allowed: Vec::new(),
            })),
            ..Prefab::default()
        };
        let harvester = converter(HARVESTER, [100, 100], 0.5);
        let destroyer = converter(DESTROYER, [0, 200], -0.5);
        let prefabs = content.prefabs.iter().cloned();
        let added = [wearing_bullet(), harvester, destroyer];
        content.prefabs = Prefabs::from_prefabs(prefabs.chain(added));
        let uses = [
            engine_cast(path),
            zq_launcher(CANNON),
            zq_launcher(HULL_CANNON),
        ];
        content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
        // Her dragon, its cannon in flight; her galleon, its cannon in any kind; her clipper.
        let cannon = |prefab: &str, kind| MountAccessory {
            slot_type: 29,
            attach_point: "AP_cannon".into(),
            prefab: prefab.into(),
            stands_for: 17,
            kind,
        };
        let item = |kind: &str, n: u32, tags: &[&str]| ItemDef {
            components: vec![IDENTITY_COMPONENT, MOUNT_DATA_COMPONENT],
            tags: tags.iter().map(|&tag| tag.into()).collect(),
            ..ItemDef::new(&format!("collections/{kind}/{SYNTHETIC_MARK}_{n}"))
        };
        let dragon = ItemDef {
            riding_abilities: vec![HARVESTER.into(), DESTROYER.into()],
            accessories: vec![cannon(CANNON, 2)],
            ..item("mount", 1, &[])
        };
        let galleon = ItemDef {
            accessories: vec![cannon(HULL_CANNON, -1)],
            ..item("boat", 1, &["galleon"])
        };
        let items = vec![dragon, galleon, item("boat", 2, &["clipper"])];
        content.items = ItemCatalog::from_items(items).into();
    });
    let content = Arc::clone(f.host.registry.content());
    let (game, mut actions) = (Game::new(&f, Instant::now()), Actions::default());
    // Her client's event, through the game actions to the world host: the hide mask, then the
    // ride, whose updates come back.
    let mut act = |f: &mut Fixture, event: &str, params: &[Param]| {
        let context = game.context(tokio::time::Instant::now(), None);
        let answer = actions.on_event(&context, event, params).unwrap();
        if let Some(mask) = answer.weapon_hidden {
            f.host.hide_weapon(SessionId(1), mask);
        }
        f.host.ride(&mut f.store, SessionId(1), answer.riding?)
    };
    let mounted = |state: u64, slot: i64| [Param::Uint(state), Param::Int(slot)];
    let component = |update: &RawMessage, wire: u64| {
        let mut components = update_components(update).into_iter();
        components.find(|(found, _)| *found == wire).unwrap().1
    };
    // An update's 0x1CA particle mappings, whole and keyed from 0, or a delta of them; a 0x194 or
    // 0x84 delta's field 0.
    let mappings = |update: &RawMessage| -> Vec<Val> {
        let body = component(update, 0x1CA);
        let view = ComponentView::parse(0x1CA, &body).unwrap();
        let Some(Val::Map(particles)) = view.get(0, 2) else {
            panic!("no particles");
        };
        let keys = particles.iter().map(|(key, _)| *key);
        assert!(keys.eq(0..particles.len() as u64));
        particles.into_iter().map(|(_, mapping)| mapping).collect()
    };
    let changed = |update: &RawMessage| {
        let delta = component(update, 0x1CA);
        let view = ComponentView::parse_delta(0x1CA, &delta).unwrap();
        view.patch(0, 2).unwrap()
    };
    let mapping = |name: String, file: String| {
        Val::Obj(Obj::new().with(0, Val::Str(name)).with(1, Val::Str(file)))
    };
    let entries = |update: &RawMessage, wire| {
        let delta = component(update, wire);
        let view = ComponentView::parse_delta(wire, &delta).unwrap();
        view.patch(0, 0).unwrap().entries
    };
    // A tuft beside her, past the plaza.
    f.step(1, [40.0, 0.0, 0.0]);
    let tuft = [0, 1, 2].map(|axis| (f.spawn[axis] + [41.0, 0.0, 0.0][axis]).floor() as i32);
    let id = content.blocks.ids_of_path(TUFT)[0];
    let at = BlockPos::new(tuft[0], tuft[1], tuft[2]);
    f.host
        .edit_block(SessionId(1), at, Block::Palette(id))
        .unwrap();
    wear_and_changes(&mut f, 1);
    // Her galleon passes it, its 18 mappings added after hers, for her and for Bob.
    let [mine, theirs] = act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(2, 14)).unwrap();
    f.step(1, [41.0, 0.0, 0.0]);
    assert!(!wear_and_changes(&mut f, 1).1.contains(&tuft), "trampled");
    let added = changed(&mine);
    assert_eq!(changed(&theirs), added);
    // A costume while she sails: the boat's after the costume's, those the mount added.
    let class = f
        .host
        .player_profile(&mut f.store, SessionId(1))
        .unwrap()
        .active_class;
    let (_, stem) = CLASS_NUMBERS
        .iter()
        .find(|(number, _)| *number == class)
        .unwrap();
    let costume = format!("{SYNTHETIC_MARK}_{stem}_costume");
    drain(&mut to_alice);
    f.host
        .costume(&mut f.store, SessionId(1), &costume, true)
        .unwrap();
    let costumed = mappings(&drain(&mut to_alice)[0]);
    let (own, sailed) = costumed.split_at(costumed.len() - 18);
    let name = format!("$VFX_{SYNTHETIC_MARK}_COSTUME");
    let worn = mapping(name, format!("{costume}.pkfx"));
    assert_eq!(own.last(), Some(&worn));
    let boat = (added.count - 18..).zip(sailed.iter().cloned().map(Change::Replace));
    assert!(added.entries.into_iter().eq(boat) && added.removed.is_empty());
    let wake = "Particles/character_boat_waterWake_01.pkfx";
    assert!(sailed.contains(&mapping("$VFX_BOAT_WAKE_WATER".into(), wake.into())));
    // Off, exactly the boat's go.
    let [mine, _] = act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(0, 14)).unwrap();
    let (removed, own) = (changed(&mine), own.len() as u64);
    assert!(removed.entries.is_empty() && removed.removed.into_iter().eq(own..own + 18));
    assert_eq!(removed.count, own);
    // Her dragon tramples the tuft; in flight its cannon takes slot 29, and in one frame she
    // swaps to the galleon, whose cannon takes it.
    let under = |x: f32| [f.spawn[0] + x, f.spawn[1] - 1.0, f.spawn[2]].map(|v| v.floor() as i32);
    let (dirt, hard) = (under(41.0), under(43.0));
    for (cell, path) in [(dirt, DIRT), (hard, HARD)] {
        let id = Block::Palette(content.blocks.ids_of_path(path)[0]);
        let at = BlockPos::new(cell[0], cell[1], cell[2]);
        f.host.edit_block(SessionId(1), at, id).unwrap();
    }
    wear_and_changes(&mut f, 1);
    assert!(act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(2, 12)).is_none());
    f.step(1, [41.0, 0.0, 0.0]);
    let (damage, changes) = wear_and_changes(&mut f, 1);
    assert!(changes.contains(&tuft) && changes.contains(&dirt));
    let hit = |cell, amount| (cell, amount, Some(777), Some(41));
    assert!(damage.contains(&hit(tuft, 1)) && damage.contains(&hit(dirt, 150)));
    f.step(1, [43.0, 0.0, 0.0]);
    let (damage, changes) = wear_and_changes(&mut f, 1);
    assert!(!changes.contains(&hard) && damage.iter().all(|hit| hit.0 != hard));
    let [mine, _] = act(&mut f, net_event::ENABLE_WINGS_MOVEMENT, &[]).unwrap();
    let flying = (entries(&mine, 0x194), entries(&mine, 0x84));
    act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(0, 12));
    let [mine, _] = act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(2, 14)).unwrap();
    let sailing = (entries(&mine, 0x194), entries(&mine, 0x84));
    let holds = |entries: &[(u64, Change)]| match entries {
        [(slot, Change::Update(Val::Obj(held)))] => match held.get(0, 0) {
            Some(Val::Prefab { path, .. }) => Some((*slot, path.clone())),
            _ => None,
        },
        _ => None,
    };
    let (slot, path) = holds(&flying.0).unwrap();
    let hull = Some((slot, HULL_CANNON.to_owned()));
    assert_eq!((path.as_str(), holds(&sailing.0)), (CANNON, hull));
    let bound = Change::Update(Val::Int(400 + i64::try_from(slot).unwrap()));
    assert_eq!(
        (&flying.1, sailing.1),
        (&vec![(29, bound)], flying.1.clone())
    );
    // Her clipper adds 12.
    act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(0, 14));
    let clipper = format!("collections/boat/{SYNTHETIC_MARK}_2");
    f.host
        .equip(&mut f.store, SessionId(1), 9, &clipper)
        .unwrap();
    let [mine, _] = act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(2, 14)).unwrap();
    let added = changed(&mine);
    assert_eq!((added.entries.len(), added.count), (12, own + 12));
}

// pickers

/// A strike of `flat` + 2 x the stat, of damage type 0.
fn strikes(flat: i64) -> libretrv_content::tables::DamageInfo {
    libretrv_content::tables::DamageInfo {
        flat,
        damage_type: 0,
        factor: 2.0,
        critical: 1.0,
        ..libretrv_content::tables::DamageInfo::DEFAULT
    }
}

/// The 0.8 s melee swing of `ability`, at attack speed, with `events`.
fn zq_swing(ability: &str, events: &[(f32, &str)]) -> libretrv_content::tables::SwingPath {
    libretrv_content::tables::SwingPath {
        ability: ability.to_owned(),
        state: "melee_swing".to_owned(),
        variant: "melee_swing".to_owned(),
        animation: "models/zq@melee_swing.gr2".to_owned(),
        bone: "AP_r_prop".to_owned(),
        duration: 0.8,
        at_attack_speed: true,
        events: events
            .iter()
            .map(|&(at, event)| (at, event.to_owned()))
            .collect(),
        samples: Vec::new(),
    }
}

/// A bow and two blades, each with its item type.
const PICKER_WEAPONS: [(&str, i64); 3] = [
    ("equipment/zq_bow", 5),
    ("equipment/zq_blade", 14),
    ("equipment/zq_blade_2", 14),
];

/// The variants [`picker_fixture`]'s bar holds beside its pickers: the basic picker's bow (slot
/// type 18, a shooter) and blade (19, a melee of 300 + 2 x the stat, its picker's strike 250 + 2 x),
/// the boomerang picker's bow (23, a fan of three yaws) and the bomb picker's (51, a thrower).
const PICKED_BOW: &str = "abilities/zq/basic_bow";
const PICKED_BOMB: &str = "abilities/zq/bomb_bow";
const PICKED_BLADE: &str = "abilities/zq/basic_blade";
const PICKED_RANG: &str = "abilities/zq/rang_bow";
/// The blade's swing's text key, and the charm off the bar that wears it, a bare effect's trigger.
const PICKED_KEY: &str = "VFX_burst";
const KEYS_CHARM: &str = "abilities/zq/keys_charm";
/// A second key the charm wears, and what it throws from a ring, a capped entity.
const FLING_KEY: &str = "zq_fling";
const FLUNG: &str = "abilities/zq/flung";
const HIDE_KEY: &str = "zq_hide";
/// Keys that cut the bomb's cooldown, by a little and past 0, and that stun.
const CUT_KEY: &str = "zq_cut";
const DEEP_CUT_KEY: &str = "zq_deep_cut";
const STUN_KEY: &str = "zq_stun";
const FAMILIAR: &str = "abilities/zq/familiar";
const FAMILIAR_NPC: &str = "abilities/zq/familiar_npc";
const FLING_RING: libretrv_content::tables::Ring = libretrv_content::tables::Ring {
    radius: 1.0,
    velocity: [0.0, 4.0, 3.0],
    offset: [0.0; 3],
};

/// A host whose new players are a listed class `bard` (wire 16) with three pickers, whose variants
/// a bow (type 5) and a blade (type 14) choose, and who can buy the knight, with a picker of its
/// own: Alice (session 1, entity 41) and Bob in the hub, their outboxes drained.
fn picker_fixture() -> (Fixture, OutboxReader, OutboxReader) {
    picker_fixture_with(false)
}

/// [`picker_fixture`], with the fan and the blade the engine cannot run all of when `unready`.
fn picker_fixture_with(unready: bool) -> (Fixture, OutboxReader, OutboxReader) {
    use crate::world::content::PlayerBuilder;
    use crate::world::content::testing::{built, entry};
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, AreaCap, BlockAttacks, ClassGear, CooldownChange,
        EQUIPMENT_ABILITY_COMPONENT, EffectDetail, Equip, EquipmentAbility, Fan, ITEM_EFFECTS_USE,
        ItemCatalog, ItemDef, ItemEffects, MELEE_COMPONENT, Prefab, Prefabs, STUN_COMPONENT,
        Shooter, SpawnPrefabs, Stun, Swings, TextKey, UseKind, VARIANT_COMPONENT, prefab_key,
    };
    // Each picker's path, class, slot type and variants, the bow's first.
    let pickers = [
        ("abilities/zq/basic", 16, 17, 18, 19),
        ("abilities/zq/rang", 16, 1, 23, 39),
        ("abilities/zq/bomb", 16, 2, 51, 52),
        ("abilities/zq/knight_basic", 0, 17, 18, 19),
    ];
    let bar = |class| {
        pickers
            .iter()
            .filter(move |picker| picker.1 == class)
            .map(|&(path, _, slot, ..)| (1, built::item(path, Some(slot as usize))))
            .chain((class == 16).then(|| (1, built::item(FAMILIAR, Some(28)))))
            .collect()
    };
    let variants = [
        (PICKED_BOW, 18),
        (PICKED_BLADE, 19),
        (PICKED_RANG, 23),
        (PICKED_BOMB, 51),
    ];
    let (mut ranger, mut knight) = (built::knight(), built::knight());
    (ranger.abilities, knight.abilities) = (bar(16), bar(0));
    let on_bar = |(path, slot)| (1, built::item(path, Some(slot)));
    ranger.abilities.extend(variants.map(on_bar));
    let classes = [(0, knight), (16, ranger)].into();
    let swing = zq_swing(PICKED_BLADE, &[(0.1, PICKED_KEY), (0.3, "hit")]);
    let players =
        PlayerBuilder::from_parts(classes, vec![], vec![], BaseStats::of(Data::builtin()))
            .with_attacks(BlockAttacks::default().with_damage([
                ("abilities/zq/basic", strikes(250)),
                (PICKED_BLADE, strikes(300)),
            ]))
            .with_swings(&Swings::from_paths([swing]));
    let wears = pickers.map(|(path, class, slot, bow, melee)| {
        let effect = format!("{path}_effect");
        let rule = EquipmentAbility {
            picker_slot: slot,
            weapon_slot: 0,
            variants: vec![(5, bow), (14, melee)],
            class,
        };
        let use_ = AbilityUse {
            path: prefab_key(path),
            components: vec![VARIANT_COMPONENT, ITEM_EFFECTS_USE],
            slot_type: Some(slot),
            kind: UseKind::ItemEffects(ItemEffects {
                effects: vec![prefab_key(&effect)],
                casts: false,
            }),
            plays: Some(bow),
            ..AbilityUse::default()
        };
        let detail = EffectDetail::EquipmentAbility(rule);
        let worn = effect_prefab(&effect, vec![EQUIPMENT_ABILITY_COMPONENT], -1.0, detail);
        (use_, worn)
    });
    let mut content = (*tables::placeholder()).clone();
    let (mut uses, worn): (Vec<_>, Vec<_>) = wears.into_iter().unzip();
    let shooter = |path, slot| AbilityUse {
        slot_type: Some(slot),
        ..engine_shooter(path)
    };
    let mut bomb = AbilityUse {
        slot_type: Some(51),
        ..zq_thrower(PICKED_BOMB, true)
    };
    if let UseKind::Thrower(throw) = &mut bomb.kind {
        (throw.consumes, throw.cooldown, throw.charges) = (false, 20.0, 5);
        throw.masks[0] = vec![1];
    }
    let mut rang = shooter(PICKED_RANG, 23);
    if let UseKind::Shooter(base) = rang.kind {
        rang.kind = UseKind::Fan(Fan {
            shooter: Shooter { charges: 4, ..base },
            yaws: vec![5.0, 0.0, -5.0],
            unread: unready,
        });
    }
    uses.extend([
        shooter(PICKED_BOW, 18),
        rang,
        AbilityUse {
            path: prefab_key(PICKED_BLADE),
            components: [MELEE_COMPONENT]
                .into_iter()
                .chain(unready.then_some(0x7FFF))
                .collect(),
            slot_type: Some(19),
            kind: UseKind::Melee(Default::default()),
            ..AbilityUse::default()
        },
        bomb,
        AbilityUse {
            path: prefab_key(FAMILIAR),
            components: vec![0x9A],
            slot_type: Some(28),
            kind: UseKind::Other(0x9A),
            familiar: Some(prefab_key(FAMILIAR_NPC)),
            ..AbilityUse::default()
        },
    ]);
    let kit: Vec<String> = uses.iter().map(|use_| use_.path.clone()).collect();
    uses.push(wearing(KEYS_CHARM, &["abilities/zq/keys"]));
    // Effects whose component the prefab does not list.
    let of_kind = |path: &str, component, detail| Prefab {
        components: Vec::new(),
        ..effect_prefab(path, vec![component], -1.0, detail)
    };
    let key = |key: &str, effect: &str| TextKey {
        key: key.to_owned(),
        effect: prefab_key(effect),
    };
    let keys = EffectDetail::Keys(vec![
        key(PICKED_KEY, "abilities/zq/keyed"),
        key(FLING_KEY, "abilities/zq/fling"),
        key(HIDE_KEY, "abilities/zq/hide"),
        key(CUT_KEY, "abilities/zq/cut"),
        key(DEEP_CUT_KEY, "abilities/zq/deep_cut"),
        key(STUN_KEY, "abilities/zq/stun"),
    ]);
    let cut = |add| {
        EffectDetail::CooldownChange(CooldownChange {
            add,
            multiply: 1.0,
            slots: vec![51],
            may_lengthen: false,
            except: Vec::new(),
        })
    };
    let cuts = [
        of_kind("abilities/zq/cut", 0x22C, cut(-1.0)),
        of_kind("abilities/zq/deep_cut", 0x22C, cut(-100.0)),
        of_kind(
            "abilities/zq/stun",
            STUN_COMPONENT,
            EffectDetail::Stun(Stun {
                freezes_animation: true,
                field_3: false,
            }),
        ),
    ];
    let hide = of_kind(
        "abilities/zq/hide",
        0x298,
        EffectDetail::SlotHide(libretrv_content::tables::SlotHide {
            slot: 28,
            reason: 1,
            hides: true,
        }),
    );
    let keys = of_kind("abilities/zq/keys", 0x278, keys);
    let mut bare = of_kind("abilities/zq/keyed", 0x1D2, EffectDetail::Bare);
    // A particle effect (0x2C): a bare 0x1D2 with no shape is told to no one.
    bare.components.push(0x2C);
    let fling = EffectDetail::Spawn(SpawnPrefabs {
        place: "Ring".to_owned(),
        ring: Some(FLING_RING),
        prefabs: vec![prefab_key(FLUNG)],
        ..SpawnPrefabs::default()
    });
    let fling = of_kind("abilities/zq/fling", 0x11A, fling);
    let flung = Prefab {
        path: prefab_key(FLUNG),
        area_cap: Some(AreaCap {
            count: 3,
            radius: 30.0,
            same_owner: true,
            tag: String::new(),
            raised: Vec::new(),
        }),
        ..Prefab::default()
    };
    content.prefabs = Prefabs::from_prefabs(
        content
            .prefabs
            .iter()
            .cloned()
            .chain(worn)
            .chain(cuts)
            .chain([wearing_bullet(), keys, bare, fling, flung, hide]),
    );
    content.abilities = AbilityUses::from_uses(uses)
        .with_class("bard", kit.iter().map(String::as_str))
        .with_readiness(&content.prefabs);
    let weapon = |path, item_type| ItemDef {
        category: "Items".into(),
        item_type,
        equip: Some(Equip {
            slot_type: 0,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new(path)
    };
    let weapons = PICKER_WEAPONS.map(|(path, item_type)| weapon(path, item_type));
    content.items = ItemCatalog::from_items(weapons.into()).into();
    let gear = ClassGear {
        item_types: vec![5, 14],
        ..ClassGear::default()
    };
    content.class_gear = ["bard", "knight"]
        .map(|stem| (stem.to_owned(), gear.clone()))
        .into();
    let hub = Arc::new(entry::hub(players, Some(16)));
    let (mut f, mut to_alice, mut to_bob, _) = two_players(hub, Some(16), content);
    let alice = f.host.members[&SessionId(1)].account;
    let stacks = PICKER_WEAPONS.map(|(path, _)| libretrv_world::ItemStack::new(path, 1));
    f.host
        .grant_items(
            &mut f.store,
            Actor::server(),
            "inventory.grant",
            alice,
            &stacks,
            "test",
        )
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    (f, to_alice, to_bob)
}

/// In the bar's updates of Alice in `messages`, each changed slot's in-place changes.
fn bar_patches(messages: &[RawMessage]) -> Vec<Vec<(u64, Vec<u8>)>> {
    use libretrv_entity::{Change, ComponentView, Val};
    let bodies = deltas(messages, 41, 0x194);
    let parsed = bodies.iter().map(|body| {
        let delta = ComponentView::parse_delta(0x194, body).unwrap();
        delta.patch(0, 0).unwrap().entries
    });
    parsed
        .flatten()
        .map(|(_, change)| match change {
            Change::Update(Val::Obj(slot)) => match slot.get(0, 0) {
                Some(Val::Patch { changes }) => changes.clone(),
                other => panic!("no change in place: {other:?}"),
            },
            other => panic!("no slot's update: {other:?}"),
        })
        .collect()
}

/// How many whole slots of the bar's updates `bodies` write each of `plays` as an override.
fn bar_overrides(bodies: &[Vec<u8>], plays: [u8; 3]) -> [usize; 3] {
    plays.map(|zigzag| {
        let written = [0xc4, 0x02, 0x04, 0x1e, 0x00, zigzag, 0x1e];
        let held = |body: &Vec<u8>| body.windows(7).filter(|w| *w == written).count();
        bodies.iter().map(held).sum()
    })
}

/// A weapon's type sets what the pickers play, and the bar says so.
#[test]
fn a_weapons_type_sets_what_the_pickers_play_and_the_bar_says_so() {
    let (mut f, mut to_alice, mut to_bob) = picker_fixture();
    let alice = SessionId(1);
    let equip = |f: &mut Fixture, prefab: &str| {
        f.host
            .equip_prefab(&mut f.store, alice, prefab)
            .expect("the equip");
    };
    let quiet = |to_alice: &mut OutboxReader, to_bob: &mut OutboxReader| {
        assert!(deltas(&drain(to_alice), 41, 0x194).is_empty());
        assert!(deltas(&drain(to_bob), 41, 0x194).is_empty());
    };
    let picks =
        |zigzags: [u8; 3]| zigzags.map(|zigzag| vec![(0x144, vec![0x1e, 0x00, zigzag, 0x1e])]);
    let [bow, blade, blade_2] = PICKER_WEAPONS.map(|(path, _)| path);
    let (at_bow, at_blade) = ([36, 46, 102], [38, 78, 104]);
    // The prefabs already play the bow's.
    equip(&mut f, bow);
    quiet(&mut to_alice, &mut to_bob);
    // The blade: the patches follow the equip's own update in its frame.
    equip(&mut f, blade);
    let frames = drain_frames(&mut to_alice);
    let frame = frames
        .iter()
        .find(|frame| !deltas(frame, 41, 0x194).is_empty())
        .expect("the bar's update");
    assert!(!deltas(frame, 41, 0x84).is_empty(), "not the equip's frame");
    assert_eq!(bar_patches(frame), picks(at_blade));
    let body = &deltas(frame, 41, 0x194)[0];
    let nine = [0x01, 0x00, 0xc4, 0x02, 0x04, 0x1e, 0x00, 38, 0x1e];
    assert!(body.windows(9).any(|window| window == nine));
    assert_eq!(bar_patches(&drain(&mut to_bob)), [vec![], vec![], vec![]]);
    // The same type, then no weapon.
    equip(&mut f, blade_2);
    quiet(&mut to_alice, &mut to_bob);
    let weapon_slot = 700 + 16 * 6 + 3;
    f.host
        .equip_request(&mut f.store, alice, weapon_slot, EquipRequest::Unequip)
        .unwrap();
    quiet(&mut to_alice, &mut to_bob);
    // Back to the bow: the value is written, though it is the default.
    equip(&mut f, bow);
    assert_eq!(bar_patches(&drain(&mut to_alice)), picks(at_bow));
    assert_eq!(bar_patches(&drain(&mut to_bob)), [vec![], vec![], vec![]]);
    equip(&mut f, blade);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // The knight, with the other blade.
    f.host
        .purchase_class(&mut f.store, alice, "knight")
        .unwrap();
    equip(&mut f, blade_2);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // Back in the class with its blade, each whole slot says so; with a bow, none does. The
    // switch answers its owner with its bodies, and the others get theirs.
    let own_bar = |switch: &ClassSwitch| -> Vec<Vec<u8>> {
        let bars = switch.own.iter().filter(|(wire, _)| *wire == 0x194);
        bars.map(|(_, body)| body.clone()).collect()
    };
    let switch = f.host.switch_class(&mut f.store, alice, 16).unwrap();
    assert_eq!(bar_overrides(&own_bar(&switch), at_blade), [1, 1, 1]);
    let seen = drain(&mut to_bob);
    let bars = deltas(&seen, 41, 0x194);
    assert_eq!(bar_overrides(&bars, at_blade), [1, 1, 1]);
    // The worn 0x224s are told with their tags alone.
    let (added, _) = f1_changes(&seen, 41);
    let forms: Vec<&Vec<u64>> = added.iter().map(|(_, _, wires, _)| wires).collect();
    assert_eq!(forms, [&[libretrv_entity::wires::TAGS]; 3]);
    // So does the whole player a newcomer is shown.
    let carol = f.account("Carol");
    let (mut to_carol, direct) = f.join(3, carol, 43);
    let shown: Vec<Vec<u8>> = drain(&mut to_carol)
        .iter()
        .chain(&direct)
        .filter(|message| message.type_id == wire::WorldPlayerFullData::TYPE_ID)
        .filter(|message| reading::parse_player_full_data(message).unwrap().entity == 41)
        .map(shown_blob)
        .collect();
    assert_eq!(bar_overrides(&shown, at_blade), [1, 1, 1]);
    equip(&mut f, bow);
    f.host.switch_class(&mut f.store, alice, 0).unwrap();
    drain(&mut to_bob);
    let switch = f.host.switch_class(&mut f.store, alice, 16).unwrap();
    assert_eq!(bar_overrides(&own_bar(&switch), at_bow), [0, 0, 0]);
    let seen = deltas(&drain(&mut to_bob), 41, 0x194);
    assert_eq!(bar_overrides(&seen, at_bow), [0, 0, 0]);
}

/// What the game actions read of Alice's world as her game connection holds it, its clock from
/// its making.
struct Game {
    engine: crate::world::actions::EngineAbilities,
    clock: crate::world::actions::WorldClock,
    objects: libretrv_world::ObjectCatalog,
    blocks: libretrv_world::BlockCatalog,
    items: libretrv_content::tables::ItemCatalog,
    prefabs: libretrv_content::tables::Prefabs,
    lootboxes: libretrv_world::lootbox::LootboxBook,
    recipes: libretrv_content::tables::RecipeBook,
}

impl Game {
    fn new(f: &Fixture, base: Instant) -> Self {
        use crate::world::actions::{EngineAbilities, WorldClock};
        let content = f.host.registry.content();
        let (abilities, prefabs, items) = (&content.abilities, &content.prefabs, &content.items);
        Self {
            engine: EngineAbilities::of(abilities, prefabs, items),
            clock: WorldClock::new(base),
            objects: Default::default(),
            blocks: Default::default(),
            items: Default::default(),
            prefabs: Default::default(),
            lootboxes: Default::default(),
            recipes: Default::default(),
        }
    }

    /// The actions' context of an event of hers at `now`, on `component`.
    fn context(
        &self,
        now: tokio::time::Instant,
        component: Option<u32>,
    ) -> crate::world::actions::Context<'_> {
        crate::world::actions::Context {
            entity: 41,
            clock: &self.clock,
            home: None,
            now,
            objects: &self.objects,
            blocks: &self.blocks,
            keys: &[],
            items: &self.items,
            prefabs: &self.prefabs,
            lootboxes: &self.lootboxes,
            recipes: &self.recipes,
            engine: &self.engine,
            component,
            catalog: None,
        }
    }
}

/// A picker's client as the game connection serves it: its events through the game actions, the
/// inputs in the inbox and drained, and a melee pick's swings asked of the world host.
struct PickerClient {
    actions: crate::world::actions::Actions,
    game: Game,
    /// When its events arrive, set at its making, so that a test's own time adds nothing.
    base: Instant,
    /// How far past its base its events arrive.
    late: Duration,
}

impl PickerClient {
    fn new(f: &Fixture) -> Self {
        let base = Instant::now();
        let mut actions = crate::world::actions::Actions::default();
        actions.follow_rides(f.host.inbox(SessionId(1)));
        Self {
            actions,
            game: Game::new(f, base),
            base,
            late: Duration::ZERO,
        }
    }

    fn act(&mut self, f: &mut Fixture, event: &str, params: &[Param]) {
        self.answer(f, event, params);
    }

    /// [`PickerClient::act`], its answer given back, a ride in it carried to the world host.
    fn answer(
        &mut self,
        f: &mut Fixture,
        event: &str,
        params: &[Param],
    ) -> crate::world::actions::Answer {
        let now = tokio::time::Instant::from_std(self.base + self.late);
        let context = self.game.context(now, None);
        let mut answer = self.actions.on_event(&context, event, params).unwrap();
        if let Some((counter, path)) = answer.swing_begin.take() {
            let plan = f.host.swing_plan(SessionId(1), &path, now.into_std());
            self.actions.set_plan(counter, plan);
        }
        if let Some((counter, item, path)) = answer.picker_begin.take() {
            let picked = f
                .host
                .picked_swings(SessionId(1), item, &path, now.into_std());
            if let Some(picked) = picked {
                self.actions.swing_picked(counter, picked, now);
            }
        }
        let inputs = std::mem::take(&mut answer.draws).into_iter();
        for input in inputs.chain(std::mem::take(&mut answer.inputs)) {
            push(f, input, now.into_std());
        }
        if let Some(riding) = answer.riding {
            f.host.ride(&mut f.store, SessionId(1), riding);
        }
        f.host.drain_inbox(&mut f.store, SessionId(1));
        answer
    }

    fn begin(&mut self, f: &mut Fixture, item: u64, counter: i64, path: &str) {
        let params = [
            Param::Int64(item as i64),
            Param::Int64(counter),
            Param::text(path.as_bytes().to_vec()),
        ];
        self.act(f, net_event::BEGIN_OR_QUEUE_INTERACTION, &params);
    }

    fn end(&mut self, f: &mut Fixture, counter: i64) {
        let params = [Param::Int64(counter), Param::text(Vec::new())];
        self.act(f, net_event::END_OR_QUEUE_INTERACTION, &params);
    }

    fn rpc(
        &mut self,
        f: &mut Fixture,
        name: &str,
        part: i64,
        item: u64,
        c: i64,
        payload: &[Param],
    ) {
        let mut bytes = net_event::encode_params(payload);
        bytes.push(0x00);
        let params = [
            Param::Int64(item as i64),
            Param::text(name.as_bytes().to_vec()),
            Param::Int(part),
            Param::Int64(c),
            Param::text(bytes),
        ];
        self.act(f, net_event::RECEIVE_ITEM_RPC_FROM_CLIENT, &params);
    }

    fn verify(&mut self, f: &mut Fixture, item: u64, counter: i64, slot: i32) {
        self.rpc(
            f,
            "VerifySlot",
            162,
            item,
            counter,
            &[Param::Int(slot.into())],
        );
    }

    fn shoot(&mut self, f: &mut Fixture, item: u64, counter: i64) {
        let shot = [
            Param::Vec3f([103.5, 86.0, 64.5]),
            Param::Vec3f([1.0, 0.0, 0.0]),
        ];
        self.rpc(f, "SetProjectileOrigin", 93, item, counter, &shot);
    }

    /// A charged shooter's shot, as [`PickerClient::shoot`]'s.
    fn charge(&mut self, f: &mut Fixture, item: u64, counter: i64) {
        let shot = [
            Param::Vec3f([103.5, 86.0, 64.5]),
            Param::Vec3f([1.0, 0.0, 0.0]),
        ];
        let on = net_event::CHARGED_COMPONENT;
        self.rpc(f, "SetProjectileOrigin", on, item, counter, &shot);
    }
}

/// The id on Alice's bar of the item at `path`.
fn bar_id(f: &Fixture, path: &str) -> u64 {
    let bar = f.host.usable_bar(SessionId(1)).unwrap();
    let key = libretrv_content::tables::prefab_key(path);
    bar.iter().find(|(held, _)| *held == key).unwrap().1
}

/// How many of `messages` spawn the picked shooter's bullet.
fn bullets(messages: &[RawMessage]) -> usize {
    let shell = libretrv_content::tables::prefab_key("abilities/zq/wearing_bullet");
    let spawns = messages
        .iter()
        .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
    spawns
        .filter(|spawn| spawn.asset_path.as_deref() == Some(&shell))
        .count()
}

/// [`picker_fixture_with`] `unready`, Alice's client, and her weapon [`PICKER_WEAPONS`]`[weapon]`
/// equipped, the outboxes drained.
fn armed(weapon: usize, unready: bool) -> (Fixture, OutboxReader, OutboxReader, PickerClient) {
    let (mut f, mut to_alice, mut to_bob) = picker_fixture_with(unready);
    let client = PickerClient::new(&f);
    let weapon = PICKER_WEAPONS[weapon].0;
    f.host
        .equip_prefab(&mut f.store, SessionId(1), weapon)
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    (f, to_alice, to_bob, client)
}

/// A picker's picks fire, swing and key what the engine runs, by the ids they play.
#[test]
fn a_pickers_picks_fire_swing_and_key_what_the_engine_runs_by_the_ids_they_play() {
    use libretrv_entity::{Change, ComponentView, UpdateView, Val};
    use libretrv_world::abilities::Prediction;
    let (mut f, mut to_alice, _, mut client) = armed(0, true);
    let blade = PICKER_WEAPONS[1].0;
    let rang = bar_id(&f, "abilities/zq/rang");
    client.begin(&mut f, rang, 1, "abilities/zq/rang");
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 1)));
    f.host
        .equip_prefab(&mut f.store, SessionId(1), blade)
        .unwrap();
    drain(&mut to_alice);
    let basic = bar_id(&f, "abilities/zq/basic");
    let swings = f.host.picked_swings(
        SessionId(1),
        basic as i64,
        b"abilities/zq/basic",
        Instant::now(),
    );
    assert!(swings.is_none());
    client.begin(&mut f, basic, 2, "abilities/zq/basic");
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 2)));
    // The picked bomb's stock and mask.
    let (mut f, mut to_alice, _, mut client) = armed(0, false);
    let (picker, bomb) = (bar_id(&f, "abilities/zq/bomb"), bar_id(&f, PICKED_BOMB));
    client.begin(&mut f, picker, 1, "abilities/zq/bomb");
    let aim = [Param::Vec3f([1.0, 0.0, 0.0])];
    client.rpc(&mut f, "SetAimDirectionAndFire", 57, bomb, 1, &aim);
    let told = drain(&mut to_alice);
    let body = &deltas(&told, 41, 0x112)[0];
    let delta = ComponentView::parse_delta(0x112, body).unwrap();
    let patch = delta.named_patch(0, 2).unwrap();
    let Change::Replace(Val::Obj(entry)) = &patch.entries[0].1 else {
        panic!("{patch:?}");
    };
    assert_eq!(
        (entry.get(0, 6), entry.get(0, 7)),
        (Some(&Val::Int(4)), Some(&Val::Int(5)))
    );
    let spawn = told
        .iter()
        .find_map(|message| wire::WorldSpawnEntity::from_raw(message).ok())
        .unwrap();
    let overrides = UpdateView::parse(&spawn.entity).unwrap();
    assert_eq!(
        overrides.component(0xae).unwrap().field(6),
        Some(Val::Int(1))
    );
    // A second throw spends a charge of the live entry: what changed, not the entry anew.
    client.end(&mut f, 1);
    client.begin(&mut f, picker, 2, "abilities/zq/bomb");
    client.rpc(&mut f, "SetAimDirectionAndFire", 57, bomb, 2, &aim);
    let told = drain(&mut to_alice);
    assert!(cooldowns_started(&told, 41).is_empty());
    assert_eq!(
        cooldown_changes(&told, 41),
        [(prefab_key(PICKED_BOMB), Some(20.0), Some(3))]
    );
    // The cuts.
    let (mut f, mut to_alice, mut to_bob, mut client) = armed(0, false);
    let alice = SessionId(1);
    let (picker, bomb) = (bar_id(&f, "abilities/zq/bomb"), bar_id(&f, PICKED_BOMB));
    let aim = [Param::Vec3f([1.0, 0.0, 0.0])];
    for counter in 1..=2 {
        client.begin(&mut f, picker, counter, "abilities/zq/bomb");
        client.rpc(&mut f, "SetAimDirectionAndFire", 57, bomb, counter, &aim);
        client.end(&mut f, counter);
    }
    let path = prefab_key(PICKED_BOMB);
    let worn = vec![(1, prefab_key(KEYS_CHARM))];
    f.host
        .registry
        .wear(alice, worn, Vec::new(), Instant::now());
    drain(&mut to_alice);
    drain(&mut to_bob);
    f.host
        .text_key(&mut f.store, alice, CUT_KEY, Instant::now());
    assert_eq!(
        cooldown_changes(&drain(&mut to_alice), 41),
        [(path.clone(), Some(19.0), None)]
    );
    f.host
        .text_key(&mut f.store, alice, DEEP_CUT_KEY, Instant::now());
    assert!(cooldown_changes(&drain(&mut to_alice), 41).is_empty());
    f.host.think(&mut f.store, Instant::now());
    assert_eq!(
        cooldown_changes(&drain(&mut to_alice), 41),
        [(path, Some(20.0), Some(4))]
    );
    assert!(deltas(&drain(&mut to_bob), 41, 0x112).is_empty());
    // The fan.
    let (mut f, mut to_alice, _, mut client) = armed(0, false);
    let (picker, fan) = (bar_id(&f, "abilities/zq/rang"), bar_id(&f, PICKED_RANG));
    let shot = [
        Param::Vec3f([103.5, 86.0, 64.5]),
        Param::Vec3f([0.0, 0.0, 1.0]),
    ];
    let mut draws = Prediction::new(41);
    client.rpc(&mut f, "SetProjectileOrigin", 382, fan, 0, &shot);
    assert_eq!(bullets(&drain(&mut to_alice)), 0);
    (0..3).for_each(|_| {
        draws.next_u64();
    });
    client.begin(&mut f, picker, 1, "abilities/zq/rang");
    client.rpc(&mut f, "SetProjectileOrigin", 382, picker, 1, &shot);
    assert_eq!(bullets(&drain(&mut to_alice)), 0);
    client.rpc(&mut f, "SetProjectileOrigin", 382, fan, 1, &shot);
    let told = drain(&mut to_alice);
    let shell = libretrv_content::tables::prefab_key("abilities/zq/wearing_bullet");
    let spawns = told
        .iter()
        .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok())
        .filter(|spawn| spawn.asset_path.as_deref() == Some(shell.as_str()));
    let fired: Vec<Option<i64>> = spawns.map(|spawn| spawn.unknown_7).collect();
    let expected: Vec<Option<i64>> = (0..3).map(|_| Some(draws.next_u64() as i64)).collect();
    assert_eq!(fired, expected);
    // The bow's shooter under its picker.
    let (mut f, mut to_alice, mut to_bob, mut client) = armed(0, false);
    let (picker, shooter) = (bar_id(&f, "abilities/zq/basic"), bar_id(&f, PICKED_BOW));
    let (cancelled, begun) = (
        |counter| protocol::cancel_interaction(41, counter),
        protocol::begin_interaction(41, picker as i64),
    );
    client.begin(&mut f, picker, 1, "abilities/zq/basic");
    client.verify(&mut f, picker, 1, 18);
    client.shoot(&mut f, shooter, 1);
    let told = drain(&mut to_alice);
    assert_eq!(bullets(&told), 1);
    assert!(!told.contains(&cancelled(1)));
    let seen = drain(&mut to_bob);
    assert!(seen.contains(&begun));
    client.verify(&mut f, picker, 1, 19);
    assert!(drain(&mut to_alice).contains(&cancelled(1)));
    assert!(drain(&mut to_bob).contains(&cancelled(1)));
    client.shoot(&mut f, shooter, 1);
    assert_eq!(bullets(&drain(&mut to_alice)), 0);
    // A picked throw fires by the id of what its picker plays, by no other.
    let (bomb_picker, bomb) = (bar_id(&f, "abilities/zq/bomb"), bar_id(&f, PICKED_BOMB));
    let aim = [Param::Vec3f([1.0, 0.0, 0.0])];
    client.begin(&mut f, bomb_picker, 2, "abilities/zq/bomb");
    client.rpc(&mut f, "SetAimDirectionAndFire", 57, bomb_picker, 2, &aim);
    assert_eq!(bullets(&drain(&mut to_alice)), 0);
    client.rpc(&mut f, "SetAimDirectionAndFire", 57, bomb, 2, &aim);
    assert_eq!(bullets(&drain(&mut to_alice)), 1);
    client.end(&mut f, 2);
    drain(&mut to_bob);
    // A class switch starts the boomerang picker's cooldown, which holds its bow back, however
    // ready the bow's own is, until its begin's deadline.
    f.host
        .purchase_class(&mut f.store, SessionId(1), "knight")
        .unwrap();
    f.host.switch_class(&mut f.store, SessionId(1), 16).unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    let rang = bar_id(&f, "abilities/zq/rang");
    client.begin(&mut f, rang, 3, "abilities/zq/rang");
    assert!(drain(&mut to_bob).is_empty());
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_millis(400));
    assert!(drain(&mut to_alice).contains(&cancelled(3)));
    // Unarmed, the shooter is refused to its owner.
    let picker = bar_id(&f, "abilities/zq/basic");
    let weapon_slot = 700 + 16 * 6 + 3;
    f.host
        .equip_request(
            &mut f.store,
            SessionId(1),
            weapon_slot,
            EquipRequest::Unequip,
        )
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    client.begin(&mut f, picker, 4, "abilities/zq/basic");
    assert!(drain(&mut to_alice).contains(&cancelled(4)));
    assert!(drain(&mut to_bob).is_empty());
    // The keys: a swing's plan holds the keys a 0x278 names, worn or not; what a key throws from a
    // ring goes to everyone; a familiar's slot hide is told.
    let (mut f, _to_alice, mut to_bob) = picker_fixture();
    let alice = SessionId(1);
    let keys = |f: &mut Fixture| {
        let plan = f
            .host
            .swing_plan(alice, PICKED_BLADE.as_bytes(), Instant::now());
        plan.unwrap().variants.remove(0).keys
    };
    assert_eq!(keys(&mut f), [(0.1, PICKED_KEY.to_owned())]);
    let worn = vec![(1, prefab_key(KEYS_CHARM))];
    f.host
        .registry
        .wear(alice, worn, Vec::new(), Instant::now());
    assert_eq!(keys(&mut f), [(0.1, PICKED_KEY.to_owned())]);
    drain(&mut to_bob);
    f.host
        .text_key(&mut f.store, alice, PICKED_KEY, Instant::now());
    assert!(!drain(&mut to_bob).is_empty());
    // What a key throws.
    let (mut f, _to_alice, mut to_bob) = picker_fixture();
    let alice = SessionId(1);
    let worn = vec![(1, prefab_key(KEYS_CHARM))];
    f.host
        .registry
        .wear(alice, worn, Vec::new(), Instant::now());
    drain(&mut to_bob);
    f.host
        .text_key(&mut f.store, alice, FLING_KEY, Instant::now());
    let spawn = drain(&mut to_bob)
        .iter()
        .find_map(|message| wire::WorldSpawnEntity::from_raw(message).ok())
        .expect("the spawn");
    assert_eq!(spawn.asset_path.as_deref(), Some(FLUNG));
    let view = libretrv_entity::UpdateView::parse(&spawn.entity).unwrap();
    let transform = view.component(libretrv_entity::wires::TRANSFORM).unwrap();
    assert_eq!(transform.fields(0), [0, 1, 6]);
    assert!(view.component(0x162).unwrap().get(0, 5).is_some());
    // The familiar.
    let (mut f, mut to_alice, mut to_bob) = picker_fixture();
    let alice = SessionId(1);
    let spawned = |messages: &[RawMessage]| -> Vec<u64> {
        let spawns = messages
            .iter()
            .filter_map(|message| wire::WorldSpawnEntity::from_raw(message).ok());
        spawns
            .filter(|spawn| spawn.asset_path.as_deref() == Some(FAMILIAR_NPC))
            .filter_map(|spawn| spawn.entity_id)
            .collect()
    };
    f.host.think(&mut f.store, Instant::now());
    let seen = spawned(&drain(&mut to_bob));
    assert_eq!(spawned(&drain(&mut to_alice)), seen);
    // Alice's, then Bob's own.
    let [fairy, _] = seen[..] else {
        panic!("a familiar each: {seen:?}");
    };
    let worn = vec![(1, prefab_key(KEYS_CHARM)), (2, prefab_key(FAMILIAR))];
    f.host
        .registry
        .wear(alice, worn, Vec::new(), Instant::now());
    f.host
        .text_key(&mut f.store, alice, HIDE_KEY, Instant::now());
    assert!(drain(&mut to_bob).contains(&protocol::slot_hide_update(41, 28, 1)));
    f.host.think(&mut f.store, Instant::now());
    let gone = drain(&mut to_bob);
    let gone = gone
        .iter()
        .filter(|m| m.type_id == wire::WorldEntityPosition::TYPE_ID)
        .filter_map(|m| u64::try_from(m.field(0)?.value.as_int()?).ok());
    assert_eq!(gone.collect::<Vec<_>>(), [fairy]);
    // A blade's picks: the begin swings as the blade with the blade's damage
    // until the blade comes off, a `VerifySlot` of another slot or a stun's deadline cancels it.
    let (mut f, mut to_alice, mut to_bob, mut client) = armed(1, false);
    let (alice, weapon_slot) = (SessionId(1), 700 + 16 * 6 + 3);
    f.host.set_player_health(1000.0);
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    let picker = bar_id(&f, "abilities/zq/basic");
    let due = tokio::time::Instant::now() + Duration::from_secs(1);
    client.begin(&mut f, picker, 1, "abilities/zq/basic");
    client.verify(&mut f, picker, 1, 19);
    assert!(drain(&mut to_bob).contains(&protocol::begin_interaction(41, picker as i64)));
    assert!(drain(&mut to_alice).is_empty());
    let attack = client.actions.attacks(due).remove(0);
    let path = attack.ability.clone().unwrap();
    assert_eq!(&path[..], PICKED_BLADE.as_bytes());
    let hits = f.host.strike(
        &mut f.store,
        alice,
        attack.strike,
        Some(&path),
        Instant::now(),
    );
    assert_eq!(hits, 1);
    let bobs = drain_frames(&mut to_bob);
    let health = bobs.iter().flatten().find_map(set_health);
    assert_eq!(health, Some((42, 1000 - 500)));
    client.end(&mut f, 1);
    assert!(drain(&mut to_bob).contains(&protocol::end_interaction(41)));
    drain(&mut to_alice);
    // The blade comes off mid-use: cancelled for all, and no more swings.
    let cancelled = |counter| protocol::cancel_interaction(41, counter);
    let inbox = f.host.inbox(alice).unwrap();
    client.begin(&mut f, picker, 2, "abilities/zq/basic");
    f.host
        .equip_request(&mut f.store, alice, weapon_slot, EquipRequest::Unequip)
        .unwrap();
    assert!(drain(&mut to_alice).contains(&cancelled(2)));
    assert!(drain(&mut to_bob).contains(&cancelled(2)));
    assert_eq!(inbox.take_stopped(), [2]);
    client.actions.stop_swings(2);
    assert!(client.actions.attacks(due).is_empty());
    // Unarmed it still swings on its last pick, until a VerifySlot against it.
    client.begin(&mut f, picker, 3, "abilities/zq/basic");
    assert!(!drain(&mut to_bob).is_empty());
    client.verify(&mut f, picker, 3, 18);
    assert!(drain(&mut to_alice).contains(&cancelled(3)));
    assert!(drain(&mut to_bob).contains(&cancelled(3)));
    assert_eq!(inbox.take_stopped(), [3]);
    // Armed again, another blade of the type taking its slot cancels too.
    let [_, _, other] = PICKER_WEAPONS.map(|(path, _)| path);
    f.host
        .equip_request(&mut f.store, alice, weapon_slot, EquipRequest::Equip)
        .unwrap();
    drain(&mut to_alice);
    client.begin(&mut f, picker, 4, "abilities/zq/basic");
    f.host.equip_prefab(&mut f.store, alice, other).unwrap();
    assert!(drain(&mut to_alice).contains(&cancelled(4)));
    assert_eq!(inbox.take_stopped(), [4]);
    // An admin taking the blade cancels too: the client cancels its own at the removal and sends
    // no end, so nothing else would stop the swings.
    let account = f.host.members.get(&alice).unwrap().account;
    client.begin(&mut f, picker, 5, "abilities/zq/basic");
    f.host
        .take_items(
            &mut f.store,
            Actor::server(),
            account,
            ContainerKind::Class,
            16 * 6 + 3,
            None,
        )
        .unwrap();
    assert!(drain(&mut to_alice).contains(&cancelled(5)));
    assert!(drain(&mut to_bob).contains(&cancelled(5)));
    assert_eq!(inbox.take_stopped(), [5]);
    // Stunned.
    let (mut f, mut to_alice, _, mut client) = armed(1, false);
    let worn = vec![(1, prefab_key(KEYS_CHARM))];
    f.host
        .registry
        .wear(alice, worn, Vec::new(), Instant::now());
    f.host
        .text_key(&mut f.store, alice, STUN_KEY, Instant::now());
    let picker = bar_id(&f, "abilities/zq/basic");
    let inbox = f.host.inbox(alice).unwrap();
    client.begin(&mut f, picker, 1, "abilities/zq/basic");
    assert!(inbox.take_stopped().is_empty());
    drain(&mut to_alice);
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_millis(400));
    let cancel = protocol::cancel_interaction(41, 1);
    assert!(drain(&mut to_alice).contains(&cancel));
    assert_eq!(inbox.take_stopped(), [1]);
}

/// A bare picker and the sword it plays, named apart, so that only the data leads from one to the
/// other.
const BARE_PICKER: &str = "abilities/zq/left_hand";
const BARE_SWORD: &str = "abilities/zq/sword";
/// The sword's swing's text key, at its hit.
const BARE_KEY: &str = "melee_zq";

/// A host whose new players are the listed `bard` (wire 16) with a bare picker that plays a sword,
/// and the abilities `more`: Alice (session 1, entity 41) and Bob in the hub, in PvP.
fn bare_picker_kit(
    more: Vec<libretrv_content::tables::AbilityUse>,
    prefabs: Vec<libretrv_content::tables::Prefab>,
) -> (Fixture, OutboxReader, OutboxReader) {
    bare_picker_kit_with(more, prefabs, |_| {})
}

/// [`bare_picker_kit`] with `tweak` made to its content.
fn bare_picker_kit_with(
    more: Vec<libretrv_content::tables::AbilityUse>,
    prefabs: Vec<libretrv_content::tables::Prefab>,
    tweak: impl FnOnce(&mut libretrv_world::WorldContent),
) -> (Fixture, OutboxReader, OutboxReader) {
    bare_picker_kit_swung(more, prefabs, |swing| swing, tweak)
}

/// [`bare_picker_kit_with`], each melee ability of `more` swinging as `swung` makes the sword's
/// swing, its ability set.
fn bare_picker_kit_swung(
    more: Vec<libretrv_content::tables::AbilityUse>,
    prefabs: Vec<libretrv_content::tables::Prefab>,
    swung: impl Fn(libretrv_content::tables::SwingPath) -> libretrv_content::tables::SwingPath,
    tweak: impl FnOnce(&mut libretrv_world::WorldContent),
) -> (Fixture, OutboxReader, OutboxReader) {
    use crate::world::content::PlayerBuilder;
    use crate::world::content::testing::{built, entry};
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, BlockAttacks, ClassGear, Equip, FuelDef, FuelDefs, FuelMode,
        ItemCatalog, ItemDef, MELEE_COMPONENT, Prefabs, SwingPath, Swings, UseKind, prefab_key,
    };
    let mut class = built::knight();
    let on_bar = |path: &str, slot| (1, built::item(path, Some(slot)));
    class.abilities = vec![on_bar(BARE_PICKER, 17), on_bar(BARE_SWORD, 18)];
    // Its skin dresses a pet's skeleton, as a dracolyte skin its dragon's, and a
    // transform body with a small head, as a lunar lancer skin.
    for skin in class.skins.values_mut() {
        let part = |model: &str, point: &str| libretrv_content::tables::SkinPart {
            model: model.to_owned(),
            attach_point: point.to_owned(),
            ..skin.parts[0].clone()
        };
        let body = |skeleton: &str, parts, head_scale| libretrv_content::tables::SkinBody {
            skeleton: skeleton.to_owned(),
            parts,
            head_scale,
            ..Default::default()
        };
        let transform = vec![
            part(TRANSFORM_HEAD, "AP_head"),
            part("C_P_zq_transform_torso", "AP_torso"),
        ];
        skin.creatures = vec![
            body(PET_SKELETON, vec![part("C_P_zq_pet_wing", "AP_wing")], None),
            body(TRANSFORM_SKELETON, transform, Some(0.25)),
        ];
    }
    for ability in more.iter().filter(|ability| ability.slot_type != Some(24)) {
        let slot = usize::try_from(ability.slot_type.unwrap()).unwrap();
        class.abilities.push(on_bar(&ability.path, slot));
    }
    let swing = zq_swing(
        BARE_SWORD,
        &[(0.3, "hit"), (0.3, BARE_KEY), (0.5, "VFX_zq")],
    );
    let melee = more
        .iter()
        .filter(|ability| matches!(ability.kind, UseKind::Melee(_)));
    let mut swings: Vec<SwingPath> = melee
        .map(|ability| {
            swung(SwingPath {
                ability: ability.path.clone(),
                ..swing.clone()
            })
        })
        .collect();
    swings.push(swing);
    let base = BaseStats::of(Data::builtin());
    let classes = [(0, built::knight()), (16, class)].into();
    let players = PlayerBuilder::from_parts(classes, vec![], vec![], base)
        .with_attacks(
            BlockAttacks::default()
                .with_damage([(BARE_PICKER, strikes(250)), (BARE_SWORD, strikes(300))]),
        )
        .with_swings(&Swings::from_paths(swings));
    let mut uses = vec![
        bare_pick(BARE_PICKER, 17, 18),
        AbilityUse {
            path: prefab_key(BARE_SWORD),
            components: vec![MELEE_COMPONENT],
            slot_type: Some(18),
            kind: UseKind::Melee(Default::default()),
            ..AbilityUse::default()
        },
    ];
    uses.extend(more);
    let kit: Vec<String> = uses.iter().map(|ability| ability.path.clone()).collect();
    let mut content = (*tables::placeholder()).clone();
    let held = content.prefabs.iter().cloned();
    content.prefabs = Prefabs::from_prefabs(held.chain(prefabs));
    content.abilities = AbilityUses::from_uses(uses)
        .with_class("bard", kit.iter().map(String::as_str))
        .with_readiness(&content.prefabs);
    let (mode, flags) = (FuelMode::Reset, vec![1]);
    let shuriken = (
        2,
        FuelDef {
            max: 3.0,
            mode,
            rate: 10.0,
            flags,
        },
    );
    content.fuels = FuelDefs::from_defs([shuriken]);
    let (modifiers, class) = (Vec::new(), -1);
    let equip = Some(Equip {
        slot_type: 0,
        modifiers,
        power_rank_key: 0,
        class,
    });
    let weapon = ItemDef {
        item_type: 14,
        equip,
        ..ItemDef::new("equipment/starterweapon_zq")
    };
    content.items = Arc::new(ItemCatalog::from_items(vec![weapon]));
    let gear = ClassGear {
        item_types: vec![14],
        ..ClassGear::default()
    };
    content.class_gear = [("bard".to_owned(), gear)].into();
    tweak(&mut content);
    let players = players.with_tiers(&content.abilities);
    let hub = Arc::new(entry::hub(players, Some(16)));
    let (mut f, mut to_alice, mut to_bob, _) = two_players(hub, Some(16), content);
    f.host.set_player_health(1000.0);
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    (f, to_alice, to_bob)
}

/// A fae Alice spawns, she half a block from it and Bob 11 aside, the outboxes drained: its id.
fn beside_a_fae(f: &mut Fixture, to_alice: &mut OutboxReader, to_bob: &mut OutboxReader) -> u64 {
    let account = f.host.members[&SessionId(1)].account;
    let (fae, [x, y, z]) = f
        .host
        .spawn_objects(account, mob("fae"), 1, ROLE)
        .unwrap()
        .entities[0];
    f.moved(1, [x - 0.5, y, z]);
    f.moved(2, [x, y, z + 11.0]);
    drain(to_alice);
    drain(to_bob);
    fae
}

/// A listed bare picker's begin swings what it plays.
#[test]
fn a_listed_bare_pickers_begin_swings_what_it_plays() {
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(Vec::new(), Vec::new());
    let mut client = PickerClient::new(&f);
    let (alice, picker) = (SessionId(1), bar_id(&f, BARE_PICKER));
    let due = tokio::time::Instant::now() + Duration::from_secs(1);
    client.begin(&mut f, picker, 1, BARE_PICKER);
    client.verify(&mut f, picker, 1, 18);
    assert!(drain(&mut to_bob).contains(&protocol::begin_interaction(41, picker as i64)));
    assert!(drain(&mut to_alice).is_empty());
    let attack = client.actions.attacks(due).remove(0);
    assert!(matches!(attack.strike, Strike::Swing { .. }));
    let path = attack.ability.clone().unwrap();
    assert_eq!(&path[..], BARE_SWORD.as_bytes());
    let hits = f.host.strike(
        &mut f.store,
        alice,
        attack.strike,
        Some(&path),
        Instant::now(),
    );
    let health = drain_frames(&mut to_bob)
        .iter()
        .flatten()
        .find_map(set_health);
    assert_eq!((hits, health), (1, Some((42, 1000 - 500))));
    drain(&mut to_alice);
    let inbox = f.host.inbox(alice).unwrap();
    client.verify(&mut f, picker, 1, 19);
    let cancelled = protocol::cancel_interaction(41, 1);
    assert!(drain(&mut to_alice).contains(&cancelled));
    assert!(drain(&mut to_bob).contains(&cancelled));
    assert_eq!(inbox.take_stopped(), [1]);
}

/// A listed bare melee runs on the engine with its cost and cooldown, its slow to its next swing.
#[test]
fn a_listed_bare_melee_runs_on_the_engine_with_its_cost_cooldown_and_slow() {
    use libretrv_content::tables::{
        AbilityUse, DamageParameters, EffectDetail, MELEE_COMPONENT, Melee, STUN_COMPONENT, Stun,
        UseKind, prefab_key,
    };
    const BASIC: &str = "abilities/zq/basic_slash";
    const SLAM: &str = "abilities/zq/slam";
    const HEAVE: &str = "abilities/zq/heave";
    const STUN: &str = "abilities/zq/slash_stun";
    const SMASH: &str = "abilities/zq/smash";
    let melee = |path: &str, slot, melee: Melee, on_hit: &str| {
        let hit = DamageParameters {
            on_hit: on_hit.to_owned(),
            ..ten()
        };
        AbilityUse {
            path: prefab_key(path),
            components: vec![MELEE_COMPONENT],
            slot_type: Some(slot),
            kind: UseKind::Melee(melee),
            hits: vec![(MELEE_COMPONENT, 0, hit)],
            ..AbilityUse::default()
        }
    };
    let (charges, cast_modifiers) = (1, vec![slow(0.7)]);
    let swinging = Melee {
        cast_modifiers,
        charges,
        ..Melee::default()
    };
    let slam = Melee {
        cost: 20,
        cooldown: 2.0,
        charges,
        ..Melee::default()
    };
    let heave = Melee {
        cost: 150,
        charges,
        ..Melee::default()
    };
    let more = vec![
        melee(BASIC, 1, swinging, &prefab_key(STUN)),
        melee(SLAM, 2, slam, ""),
        melee(HEAVE, 3, heave, ""),
    ];
    let detail = EffectDetail::Stun(Stun {
        freezes_animation: true,
        field_3: false,
    });
    let stun = effect_prefab(STUN, vec![STUN_COMPONENT], 1.0, detail);
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, vec![stun]);
    let mut client = PickerClient::new(&f);
    let (alice, inbox) = (SessionId(1), f.host.inbox(SessionId(1)).unwrap());
    let fae = beside_a_fae(&mut f, &mut to_alice, &mut to_bob);
    let (ms, began) = (Duration::from_millis, client.base);
    let at = |late| tokio::time::Instant::from_std(began + ms(late));
    let ids = [BASIC, SLAM, HEAVE].map(|path| bar_id(&f, path));
    // As the game connection posts them: the strikes of a use the engine does not run fall away.
    let strike = |f: &mut Fixture, client: &mut PickerClient, late, path: &str| {
        let attacks = client.actions.attacks(at(late));
        let ours = attacks
            .iter()
            .filter(|a| a.ability.as_deref() == Some(path.as_bytes()))
            .filter(|a| !f.host.unrun_melee(alice, a.ability.as_deref(), a.counter));
        let ours: Vec<_> = ours.collect();
        let hits = ours.into_iter().map(|a| {
            f.host.strike(
                &mut f.store,
                alice,
                a.strike.clone(),
                Some(path.as_bytes()),
                Instant::now(),
            )
        });
        hits.collect::<Vec<usize>>()
    };
    // Held 1 s: the begin and the mod on, one swing's hit at 0.3 s, the stun on the mob, then
    // the end and the mod off.
    client.begin(&mut f, ids[0], 1, BASIC);
    let seen = drain(&mut to_bob);
    assert!(seen.contains(&protocol::begin_interaction(41, ids[0] as i64)));
    assert_eq!(deltas(&seen, 41, 0x0E).len(), 1, "the mod on");
    assert!(strike(&mut f, &mut client, 290, BASIC).is_empty());
    assert_eq!(strike(&mut f, &mut client, 310, BASIC), [1]);
    let (stunned, _) = map_patches(&drain(&mut to_bob), fae, 0);
    let stunned: Vec<&String> = stunned.iter().map(|(_, path, _)| path).collect();
    assert_eq!(stunned, [&prefab_key(STUN)]);
    client.late = ms(1000);
    client.end(&mut f, 1);
    assert!(drain(&mut to_bob).contains(&protocol::end_interaction(41)));
    // The swing begun at 0.8 s, before the end, hits at 1.1 s; none begins after it.
    assert_eq!(strike(&mut f, &mut client, 1400, BASIC), [1]);
    f.host.think(&mut f.store, began + ms(1650));
    assert_eq!(
        deltas(&drain(&mut to_bob), 41, 0x0E).len(),
        1,
        "the mod off"
    );
    assert!(strike(&mut f, &mut client, 1990, BASIC).is_empty());
    // A click of the slam: 20 spent and its cooldown told at once, one strike at its hit.
    client.late = ms(2000);
    drain(&mut to_alice);
    client.begin(&mut f, ids[1], 2, SLAM);
    client.late = ms(2100);
    client.end(&mut f, 2);
    let told = drain(&mut to_alice);
    assert!(told.contains(&protocol::set_combat_energy_local(41, 80)));
    assert_eq!(cooldowns_started(&told, 41), [(prefab_key(SLAM), 2.0)]);
    assert_eq!(strike(&mut f, &mut client, 2310, SLAM), [1]);
    assert!(strike(&mut f, &mut client, 3000, SLAM).is_empty());
    // A click within the cooldown, then one below 0 energy: each cancelled at its deadline, its
    // strike stopped, and one that falls before the connection hears strikes nothing.
    for (late, counter) in [(2500, 3), (5000, 5)] {
        client.late = ms(late);
        if counter == 5 {
            client.begin(&mut f, ids[2], 4, HEAVE);
            client.end(&mut f, 4);
        }
        drain(&mut to_alice);
        client.begin(&mut f, ids[1], counter, SLAM);
        client.end(&mut f, counter);
        f.host.think(&mut f.store, began + ms(late + 300));
        assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, counter)));
        assert_eq!(inbox.take_stopped(), [counter]);
        assert!(strike(&mut f, &mut client, late + 1000, SLAM).is_empty());
        client.actions.stop_swings(counter);
    }
    // A slam begun under the heave's id is no bar item's: cancelled at once, its swings stopped.
    client.late = ms(7000);
    client.begin(&mut f, ids[2], 6, SLAM);
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 6)));
    assert_eq!(inbox.take_stopped(), [6]);
    // The slows' ends.
    let melee = |path: &str, slot, amount| {
        let (cast_modifiers, charges) = (vec![slow(amount)], 1);
        AbilityUse {
            path: prefab_key(path),
            components: vec![MELEE_COMPONENT],
            slot_type: Some(slot),
            kind: UseKind::Melee(Melee {
                cast_modifiers,
                charges,
                ..Melee::default()
            }),
            ..AbilityUse::default()
        }
    };
    let more = vec![
        melee(BASIC, 1, 0.7),
        melee(SLAM, 2, 0.1),
        melee(SMASH, 3, 0.1),
    ];
    let swung = |mut swing: libretrv_content::tables::SwingPath| {
        if swing.ability == prefab_key(SMASH) {
            swing.events.push((0.6, "interruptible".to_owned()));
        }
        swing
    };
    let (mut f, _to_alice, mut to_bob) = bare_picker_kit_swung(more, Vec::new(), swung, |_| {});
    let mut client = PickerClient::new(&f);
    let (ms, began) = (Duration::from_millis, client.base);
    let ids = [BASIC, SLAM, SMASH].map(|path| bar_id(&f, path));
    let mut slows = || deltas(&drain(&mut to_bob), 41, 0x0E).len();
    let cases = [
        (0, 1, 0, 1000, 1600),
        (2000, 2, 0, 2050, 2800),
        (3000, 3, 1, 3100, 3800),
    ];
    for (begin, counter, k, end, off) in cases {
        let path = [BASIC, SLAM][k];
        client.late = ms(begin);
        client.begin(&mut f, ids[k], counter, path);
        assert_eq!(slows(), 1, "{path} at {begin}: the mod on");
        client.late = ms(end);
        client.end(&mut f, counter);
        assert_eq!(slows(), 0, "{path} at {end}: the mod kept");
        f.host.think(&mut f.store, began + ms(off - 50));
        assert_eq!(slows(), 0, "{path}: kept to {off}");
        f.host.think(&mut f.store, began + ms(off + 50));
        assert_eq!(slows(), 1, "{path}: off past {off}");
    }
    client.late = ms(4000);
    client.begin(&mut f, ids[0], 4, BASIC);
    client.late = ms(5000);
    client.end(&mut f, 4);
    slows();
    client.late = ms(5200);
    client.begin(&mut f, ids[1], 5, SLAM);
    assert_eq!(slows(), 2, "the basic's mod off, the slam's on");
    f.host.think(&mut f.store, began + ms(5650));
    assert_eq!(slows(), 0, "nothing at the basic's next-swing point");
    client.late = ms(5700);
    client.end(&mut f, 5);
    f.host.think(&mut f.store, began + ms(6100));
    slows();
    // The smash's hit struck, as the connection's tick finds it, before its End.
    client.late = ms(7000);
    client.begin(&mut f, ids[2], 6, SMASH);
    let at = tokio::time::Instant::from_std(began + ms(7400));
    let attacks = client.actions.attacks(at);
    let smash = attacks.iter().filter(|a| a.counter == Some(6));
    assert_eq!(smash.count(), 1, "the smash's hit");
    client.late = ms(7450);
    client.end(&mut f, 6);
    assert_eq!(slows(), 1, "the smash's mod on, and kept at its End");
    f.host.think(&mut f.store, began + ms(7550));
    assert_eq!(slows(), 0, "the smash: kept to 7600");
    f.host.think(&mut f.store, began + ms(7650));
    assert_eq!(slows(), 1, "the smash: off past 7600");
}

/// A fuel pick or a sword's list spends, strikes and cools as its data says.
#[test]
fn a_fuel_pick_or_a_swords_list_spends_strikes_and_cools_as_its_data_says() {
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, DamageInfo, EffectDetail, FUEL_PICK_USE, FuelPick,
        HealingParameters, ITEM_EFFECTS_USE, ItemEffects, MELEE_COMPONENT, Melee, Modifier,
        SWAP_COMPONENT, SelfCast, StatEffect, Trigger, UseKind, prefab_key,
    };
    const PICKER: &str = "abilities/zq/blast";
    const BEAM: &str = "abilities/zq/eye_beam";
    let pick = FuelPick {
        kind: 2,
        tiers: vec![(0.0, prefab_key(BEAM))],
        ..FuelPick::default()
    };
    let hit = ten();
    let (cost, charges) = (30, 1);
    let more = vec![
        AbilityUse {
            path: prefab_key(PICKER),
            components: vec![FUEL_PICK_USE],
            slot_type: Some(1),
            kind: UseKind::FuelPick(pick),
            ..AbilityUse::default()
        },
        AbilityUse {
            path: prefab_key(BEAM),
            components: vec![MELEE_COMPONENT],
            slot_type: Some(24),
            kind: UseKind::Melee(Melee {
                cost,
                charges,
                ..Melee::default()
            }),
            hits: vec![(MELEE_COMPONENT, 0, hit)],
            ..AbilityUse::default()
        },
    ];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, Vec::new());
    let mut client = PickerClient::new(&f);
    let alice = SessionId(1);
    beside_a_fae(&mut f, &mut to_alice, &mut to_bob);
    let (ms, began) = (Duration::from_millis, client.base);
    let mut hits = Vec::new();
    let picker = bar_id(&f, PICKER);
    client.begin(&mut f, picker, 1, PICKER);
    let told = drain(&mut to_alice);
    assert!(told.contains(&protocol::set_combat_energy_local(41, 70)));
    for late in (100..=2500).step_by(100) {
        if late == 2000 {
            client.late = ms(2000);
            client.end(&mut f, 1);
        }
        let attacks = client
            .actions
            .attacks(tokio::time::Instant::from_std(began + ms(late)));
        for attack in attacks {
            assert_eq!(attack.ability.as_deref(), Some(prefab_key(BEAM).as_bytes()));
            assert!(
                !f.host
                    .unrun_melee(alice, attack.ability.as_deref(), attack.counter)
            );
            let ability = attack.ability.as_deref();
            hits.push((
                late,
                f.host
                    .strike(&mut f.store, alice, attack.strike, ability, Instant::now()),
            ));
        }
    }
    assert_eq!(hits, [(300, 1)]);
    assert!(!drain(&mut to_alice).contains(&protocol::set_combat_energy_local(41, 40)));
    // The sword's own 0x12A list is worn while it is on the bar, its hits carry its tags to a
    // trigger, and a picker {f1 5} cools itself and the cast it plays.
    const PASSIVE: &str = "abilities/zq/passive";
    const WORN: &str = "abilities/zq/sword_worn";
    const STILL: &str = "abilities/zq/no_regen";
    const HEARS: &str = "abilities/zq/hears_tagm";
    const GAIN: &str = "abilities/zq/gain";
    const DELEGATE: &str = "abilities/zq/delegate";
    const CAST: &str = "abilities/zq/cast";
    const SWAP: &str = "abilities/zq/swap";
    const PLAIN: &str = "abilities/zq/plain_sword";
    let effect = effect_prefab;
    let still = EffectDetail::Stats(StatEffect {
        modifiers: vec![Modifier {
            stat: 5,
            op: 2,
            amount: 0.0,
            ..Modifier::read(&Default::default())
        }],
        holder_is_source: false,
    });
    let hears = EffectDetail::Trigger(Trigger {
        on_dealt: true,
        dealt_tag: "tagm".into(),
        ..trigger(GAIN, -1, 0.0)
    });
    let gain = EffectDetail::Heal {
        heal: HealingParameters {
            energy_share: 0.01,
            ..HealingParameters::default()
        },
        resets_save: false,
    };
    let swap = swaps(&[(BARE_SWORD, PLAIN)]);
    let prefabs = vec![
        effect(WORN, vec![0x1D2, 0x2C], -1.0, EffectDetail::Bare),
        effect(STILL, vec![0x110], -1.0, still),
        effect(HEARS, vec![0x12C], f32::MIN, hears),
        effect(GAIN, vec![0x1D6], f32::MIN, gain),
        effect(SWAP, vec![SWAP_COMPONENT], 1.0, swap),
    ];
    let mut cast = engine_cast(CAST);
    if let UseKind::SelfCast(own) = &mut cast.kind {
        *own = SelfCast {
            effects: vec![prefab_key(SWAP)],
            cooldown: 2.0,
            cost: 30,
            ..own.clone()
        };
    }
    let worn = |effects: Vec<&str>| ItemEffects {
        effects: effects.into_iter().map(prefab_key).collect(),
        casts: false,
    };
    let more = vec![
        AbilityUse {
            path: prefab_key(PASSIVE),
            components: vec![ITEM_EFFECTS_USE],
            slot_type: Some(15),
            kind: UseKind::ItemEffects(worn(vec![STILL, HEARS])),
            ..AbilityUse::default()
        },
        AbilityUse {
            pick_cooldown: 5.0,
            ..bare_pick(DELEGATE, 2, 3)
        },
        AbilityUse {
            slot_type: Some(3),
            ..cast
        },
    ];
    let tweak = |content: &mut libretrv_world::WorldContent| {
        let mut uses: Vec<AbilityUse> = content.abilities.iter().cloned().collect();
        let kit: Vec<String> = uses.iter().map(|ability| ability.path.clone()).collect();
        let sword = uses.iter_mut().find(|a| a.path == prefab_key(BARE_SWORD));
        let sword = sword.unwrap();
        let plain = AbilityUse {
            path: prefab_key(PLAIN),
            ..sword.clone()
        };
        sword.components.extend([0xD4, ITEM_EFFECTS_USE]);
        sword.tags = vec!["tagm".into()];
        let hit = hit_of(DamageInfo {
            damage_type: 0,
            ..DamageInfo::DEFAULT
        });
        sword.hits = vec![(MELEE_COMPONENT, 0, hit)];
        sword.worn_list = Some(worn(vec![WORN, "abilities/zq/not_in_the_install"]));
        uses.push(plain);
        content.abilities = AbilityUses::from_uses(uses)
            .with_class("bard", kit.iter().map(String::as_str))
            .with_readiness(&content.prefabs);
    };
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit_with(more, prefabs, tweak);
    let mut client = PickerClient::new(&f);
    let alice = SessionId(1);
    beside_a_fae(&mut f, &mut to_alice, &mut to_bob);
    let (ms, began) = (Duration::from_millis, client.base);
    let [picker, delegate] = [BARE_PICKER, DELEGATE].map(|path| bar_id(&f, path));
    let worn_ids = |messages: &[RawMessage]| {
        let (added, removed) = f1_patches(messages, 41);
        let on = added
            .iter()
            .filter(|(_, path, _)| *path == prefab_key(WORN));
        (on.count(), removed.len())
    };
    // The delegate plays the cast: 30 spent, both cooldowns told, W off with the sword; at 1 s
    // both are back. The cooldowns tick from a think at the start.
    f.host.think(&mut f.store, began);
    drain(&mut to_alice);
    client.begin(&mut f, delegate, 1, DELEGATE);
    client.verify(&mut f, delegate, 1, 3);
    let told = drain(&mut to_alice);
    assert!(told.contains(&protocol::set_combat_energy_local(41, 70)));
    let mut started = cooldowns_started(&told, 41);
    started.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        started,
        [(prefab_key(CAST), 2.0), (prefab_key(DELEGATE), 5.0)]
    );
    assert_eq!(worn_ids(&told), (0, 1), "W off");
    f.host.think(&mut f.store, began + ms(1100));
    assert_eq!(worn_ids(&drain(&mut to_alice)).0, 1, "W on");
    // The sword's swing on the fae carries `tagm`: 71 at the next tick.
    client.late = ms(1200);
    client.begin(&mut f, picker, 2, BARE_PICKER);
    client.verify(&mut f, picker, 2, 18);
    let attack = client
        .actions
        .attacks(tokio::time::Instant::from_std(began + ms(1600)));
    let attack = attack.into_iter().next().unwrap();
    let path = attack.ability.clone().unwrap();
    assert_eq!(&path[..], BARE_SWORD.as_bytes());
    let hits = f.host.strike(
        &mut f.store,
        alice,
        attack.strike,
        Some(&path),
        Instant::now(),
    );
    assert_eq!(hits, 1);
    f.host.think(&mut f.store, began + ms(1600));
    let told = drain(&mut to_alice);
    assert!(told.contains(&protocol::set_combat_energy_local(41, 71)));
    client.late = ms(1600);
    client.end(&mut f, 2);
    // The delegate's begin at 3 s, the cast cooled, is cancelled at its deadline by its own 5 s;
    // at 5.1 s it plays.
    f.host.think(&mut f.store, began + ms(3000));
    client.late = ms(3000);
    client.begin(&mut f, delegate, 3, DELEGATE);
    client.verify(&mut f, delegate, 3, 3);
    f.host.think(&mut f.store, began + ms(3300));
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 3)));
    f.host.think(&mut f.store, began + ms(5100));
    client.late = ms(5100);
    client.begin(&mut f, delegate, 4, DELEGATE);
    client.verify(&mut f, delegate, 4, 3);
    assert!(drain(&mut to_alice).contains(&protocol::set_combat_energy_local(41, 41)));
}

/// The made-up kit beside the bare picker: two items the picker may be swapped to, at 23 and 19,
/// and self-casts that swap it to them.
const SWAP_BLADES: &str = "abilities/zq/blades";
const SWAP_THROW: &str = "abilities/zq/throw";
const SWAP_MARK: &str = "abilities/zq/mark";
const SWAP_FLIP: &str = "abilities/zq/flip";
const SWAP_VANISH: &str = "abilities/zq/vanish";

/// The s1.f10 of each slot swap the 0x102 updates of Alice in `messages` add.
fn swapped_from(messages: &[RawMessage]) -> Vec<Option<libretrv_entity::Val>> {
    use libretrv_content::tables::SLOT_SWAP_COMPONENT;
    use libretrv_entity::ComponentView;
    let (added, _) = f1_patches(messages, 41);
    let swaps = added.iter().flat_map(|(_, _, overrides)| overrides);
    let swaps = swaps.filter(|(wire, _)| *wire == SLOT_SWAP_COMPONENT);
    let f10 =
        |(wire, own): &(u64, Vec<u8>)| ComponentView::parse_delta(*wire, own).unwrap().get(1, 10);
    swaps.map(f10).collect()
}

/// A slot swap lays its slot over the picker until it or its parent goes.
#[test]
fn a_slot_swap_lays_its_slot_over_the_picker_until_it_or_its_parent_goes() {
    use libretrv_content::tables::{
        APPLY_EFFECTS_COMPONENT, AbilityUse, ApplyEffects, EffectDetail, FUEL_CHANGE_COMPONENT,
        FUEL_PICK_USE, FuelPick, Prefab, REMOVABLE_COMPONENT, SLOT_SWAP_COMPONENT, SlotSwap,
        UseKind, prefab_key,
    };
    use libretrv_entity::{ComponentView, Val};
    use std::slice;
    let swap = |path: &str, plays, duration, ends_at_begin| {
        let swap = EffectDetail::SlotSwap(SlotSwap {
            plays,
            picker: 17,
            ends_at_begin,
            ends_mid_use: true,
        });
        effect_prefab(path, vec![SLOT_SWAP_COMPONENT], duration, swap)
    };
    let item = |path: &str, slot, kind: UseKind| AbilityUse {
        path: prefab_key(path),
        components: kind.component().into_iter().collect(),
        slot_type: Some(slot),
        kind,
        ..AbilityUse::default()
    };
    let cast = |path, slot, effect| free_cast(path, Some(slot), &[effect]);
    let more = vec![
        item(SWAP_BLADES, 23, UseKind::Melee(Default::default())),
        item(SWAP_THROW, 19, UseKind::Melee(Default::default())),
        item("abilities/zq/broken", 30, UseKind::Other(0x7E2)),
        cast(SWAP_MARK, 2, "abilities/zq/mark_swap"),
        cast(SWAP_FLIP, 1, "abilities/zq/flip_swap"),
        cast(SWAP_VANISH, 3, "abilities/zq/vanish_swap"),
    ];
    // The flip's swap is refreshable (base f6), as the install's `shadow_flip_effect_swap`.
    let mut flip_swap = swap("abilities/zq/flip_swap", 19, -1.0, true);
    flip_swap.refreshes.refreshable = true;
    let prefabs = vec![
        swap("abilities/zq/mark_swap", 23, 8.0, false),
        flip_swap,
        swap("abilities/zq/vanish_swap", 30, -1.0, false),
    ];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, prefabs);
    let content = Arc::clone(f.host.registry.content());
    assert!(content.abilities.engine_ready(SWAP_MARK));
    let vanish = content.abilities.readiness(SWAP_VANISH).unwrap();
    assert_eq!(vanish.unread, [prefab_key("abilities/zq/vanish_swap")]);
    let mut client = PickerClient::new(&f);
    let (alice, picker) = (SessionId(1), bar_id(&f, BARE_PICKER));
    let (mark, flip) = (bar_id(&f, SWAP_MARK), bar_id(&f, SWAP_FLIP));
    let plays = |slot: u8| vec![vec![(0x144, vec![0x1e, 0x00, slot * 2, 0x1e])]];
    let swung = |client: &mut PickerClient, path: &str| {
        let due = tokio::time::Instant::now() + Duration::from_secs(1);
        let attacks = client.actions.attacks(due);
        attacks
            .iter()
            .any(|attack| attack.ability.as_deref() == Some(path.as_bytes()))
    };
    client.begin(&mut f, mark, 1, SWAP_MARK);
    let told = drain(&mut to_alice);
    assert_eq!(bar_patches(&told), plays(23));
    assert_eq!(swapped_from(&told), [Some(libretrv_entity::Val::Int(18))]);
    assert_eq!(bar_patches(&drain(&mut to_bob)), [vec![]]);
    client.begin(&mut f, picker, 2, BARE_PICKER);
    client.verify(&mut f, picker, 2, 23);
    assert!(swung(&mut client, SWAP_BLADES));
    let cancel = protocol::cancel_interaction(41, 2);
    assert!(!drain(&mut to_alice).contains(&cancel));
    drain(&mut to_bob);
    // At 8 s, mid-hold.
    let inbox = f.host.inbox(alice).unwrap();
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_millis(8100));
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(bar_patches(&told), plays(18));
    assert_eq!(bar_patches(&seen), [vec![]]);
    assert!(told.contains(&cancel) && seen.contains(&cancel));
    assert_eq!(inbox.take_stopped(), [2]);
    // A second swap ends the first at once.
    client.begin(&mut f, mark, 3, SWAP_MARK);
    assert_eq!(bar_patches(&drain(&mut to_alice)), plays(23));
    client.begin(&mut f, flip, 4, SWAP_FLIP);
    let told = drain(&mut to_alice);
    assert_eq!(f1_changes(&told, 41).1.len(), 1);
    assert_eq!(bar_patches(&told), plays(19));
    // Its f2: the begin of what it plays gives the picker back, the use holding.
    client.begin(&mut f, picker, 5, BARE_PICKER);
    client.verify(&mut f, picker, 5, 19);
    assert!(swung(&mut client, SWAP_THROW));
    let told = drain(&mut to_alice);
    assert_eq!(bar_patches(&told), plays(18));
    let cancel = protocol::cancel_interaction(41, 5);
    assert!(!told.contains(&cancel));
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_millis(8200));
    let told = drain(&mut to_alice);
    assert_eq!(f1_changes(&told, 41).1.len(), 1);
    assert!(bar_patches(&told).is_empty() && !told.contains(&cancel));
    // A swap's start ends the use of what its picker played before it: the cast that applied it
    // interrupted that use, so its swings stop and nothing is cancelled.
    client.begin(&mut f, picker, 6, BARE_PICKER);
    client.verify(&mut f, picker, 6, 18);
    client.begin(&mut f, mark, 7, SWAP_MARK);
    let cancel = protocol::cancel_interaction(41, 6);
    assert!(!drain(&mut to_alice).contains(&cancel) && !drain(&mut to_bob).contains(&cancel));
    assert_eq!(inbox.take_stopped(), [6]);
    // The 0x12E's CanApply: while the flip's swap holds, the mark's, of f6
    // false, is refused, its begin cancelled with no patch to 23, both begun before one think and
    // one after the other. Between the two, the picker's begin ends the flip's swap, so the second
    // flip lays it anew.
    let base = client.base + Duration::from_secs(20);
    let at = |n| base + Duration::from_millis(n);
    for (start, counter, apart) in [(0, 9, false), (1_000, 12, true)] {
        push(&f, begin(flip, counter - 1, SWAP_FLIP), at(start));
        if apart {
            f.host.think(&mut f.store, at(start));
            assert!(bar_patches(&drain(&mut to_alice)).contains(&plays(19)[0]));
        }
        push(&f, begin(mark, counter, SWAP_MARK), at(start + 100));
        f.host.think(&mut f.store, at(start + 100));
        f.host.think(&mut f.store, at(start + 400));
        let told = drain(&mut to_alice);
        assert!(told.contains(&protocol::cancel_interaction(41, counter)));
        assert!(!bar_patches(&told).contains(&plays(23)[0]));
        if !apart {
            client.late = Duration::from_millis(20_500);
            client.begin(&mut f, picker, 10, BARE_PICKER);
            client.verify(&mut f, picker, 10, 19);
            client.end(&mut f, 10);
            f.host.think(&mut f.store, at(600));
            let told = drain(&mut to_alice);
            assert_eq!(bar_patches(&told), plays(18));
            assert_eq!(f1_changes(&told, 41).1.len(), 1);
        }
    }
    // A ghost form: a click on the icon of a swap's held parent mid-use ends both, the picker back
    // to 18 and the swinging use cancelled for both players.
    const GHOST: &str = "abilities/zq/ghost";
    const GHOST_FORM: &str = "abilities/zq/ghost_form";
    const GHOST_SWAP: &str = "abilities/zq/ghost_swap";
    let effect = |path: &str, component, removable, detail| {
        let mut made = effect_prefab(path, vec![component, REMOVABLE_COMPONENT], -1.0, detail);
        made.effect.as_mut().unwrap().base.removable = removable;
        made
    };
    let swap = SlotSwap {
        plays: 23,
        picker: 17,
        ends_at_begin: false,
        ends_mid_use: true,
    };
    let list = ApplyEffects {
        effects: vec![prefab_key(GHOST_SWAP)],
        field_7: Vec::new(),
        held: true,
        ends_children: true,
        to_owner: false,
        ends_at_begin: false,
        delay: 0.0,
        icon: "ui/zq/ghost.png".into(),
    };
    let prefabs = vec![
        effect(
            GHOST_FORM,
            APPLY_EFFECTS_COMPONENT,
            true,
            EffectDetail::Apply(list),
        ),
        effect(
            GHOST_SWAP,
            SLOT_SWAP_COMPONENT,
            false,
            EffectDetail::SlotSwap(swap),
        ),
    ];
    let cast = free_cast(GHOST, Some(2), &[GHOST_FORM]);
    let melee = UseKind::Melee(Default::default());
    let blades = AbilityUse {
        path: prefab_key(SWAP_BLADES),
        components: melee.component().into_iter().collect(),
        slot_type: Some(23),
        kind: melee,
        ..AbilityUse::default()
    };
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(vec![blades, cast], prefabs);
    assert!(f.host.registry.content().abilities.engine_ready(GHOST));
    let mut client = PickerClient::new(&f);
    let (alice, picker, ghost) = (SessionId(1), bar_id(&f, BARE_PICKER), bar_id(&f, GHOST));
    client.begin(&mut f, ghost, 1, GHOST);
    let told = drain(&mut to_alice);
    assert_eq!(bar_patches(&told), plays(23));
    let (added, _) = f1_changes(&told, 41);
    let form = (added.iter())
        .find(|(_, prefab, ..)| *prefab == prefab_key(GHOST_FORM))
        .map(|(id, ..)| *id)
        .expect("the ghost form");
    client.begin(&mut f, picker, 2, BARE_PICKER);
    client.verify(&mut f, picker, 2, 23);
    let due = tokio::time::Instant::now() + Duration::from_secs(1);
    let attacks = client.actions.attacks(due);
    assert!(
        attacks
            .iter()
            .any(|a| a.ability.as_deref() == Some(SWAP_BLADES.as_bytes()))
    );
    drain(&mut to_alice);
    drain(&mut to_bob);
    let inbox = f.host.inbox(alice).unwrap();
    f.host.click_off(&mut f.store, alice, form as i64);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(f1_changes(&told, 41).1.len(), 2);
    assert_eq!(bar_patches(&told), plays(18));
    assert_eq!(bar_patches(&seen), [vec![]]);
    let cancel = protocol::cancel_interaction(41, 2);
    assert!(told.contains(&cancel) && seen.contains(&cancel));
    assert_eq!(inbox.take_stopped(), [2]);
    // A fuel picker a swap lays over the bare picker plays the tier its fuel reaches, its owner
    // told `SetActiveInteractable` after each `OnFuelChanged`.
    const THROW: &str = "abilities/zq/throw";
    const TIER_A: &str = "abilities/zq/throw_1";
    const TIER_B: &str = "abilities/zq/throw_2";
    const CHARGE: &str = "abilities/zq/charge";
    const STAR: &str = "abilities/zq/star";
    // A held swap {f8 19, f2} and a 0x20C {2, +1}, which self-casts apply.
    let effect = |path: &str, component, duration, detail| {
        effect_prefab(path, vec![component], duration, detail)
    };
    let (plays, picker, ends_at_begin, ends_mid_use) = (19, 17, true, true);
    let swap = EffectDetail::SlotSwap(SlotSwap {
        plays,
        picker,
        ends_at_begin,
        ends_mid_use,
    });
    let fuel = EffectDetail::Fuel {
        kind: 2,
        amount: 1.0,
    };
    let prefabs = vec![
        effect("zq/flip_swap", SLOT_SWAP_COMPONENT, -1.0, swap),
        effect("zq/charge", FUEL_CHANGE_COMPONENT, f32::MIN, fuel),
        wearing_bullet(),
        Prefab {
            path: prefab_key(STAR),
            ..wearing_bullet()
        },
    ];
    let cast = |path, slot, effect| free_cast(path, Some(slot), &[effect]);
    let tier = |path: &str, bullet: &str| {
        let mut ability = AbilityUse {
            slot_type: Some(24),
            ..engine_shooter(path)
        };
        if let UseKind::Shooter(shooter) = &mut ability.kind {
            shooter.bullets = vec![prefab_key(bullet)];
            (shooter.fuel_type, shooter.fuel_amount) = (2, -1.0);
        }
        ability
    };
    let pick = FuelPick {
        kind: 2,
        tiers: vec![(1.0, prefab_key(TIER_A)), (2.0, prefab_key(TIER_B))],
        ..FuelPick::default()
    };
    let more = vec![
        AbilityUse {
            path: prefab_key(THROW),
            components: vec![FUEL_PICK_USE],
            slot_type: Some(19),
            kind: UseKind::FuelPick(pick),
            ..AbilityUse::default()
        },
        tier(TIER_A, "abilities/zq/wearing_bullet"),
        tier(TIER_B, STAR),
        cast(SWAP_FLIP, 1, "zq/flip_swap"),
        cast(CHARGE, 2, "zq/charge"),
    ];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, prefabs);
    let mut client = PickerClient::new(&f);
    let (picker, throw) = (bar_id(&f, BARE_PICKER), bar_id(&f, THROW));
    let (flip, charge) = (bar_id(&f, SWAP_FLIP), bar_id(&f, CHARGE));
    let (a, b) = (bar_id(&f, TIER_A), bar_id(&f, TIER_B));
    let at = |messages: &[RawMessage], wanted: &RawMessage| {
        messages.iter().position(|m| m == wanted).unwrap()
    };
    let fuel_at = |messages: &[RawMessage], change: (f32, f32)| {
        let told = |m: &RawMessage| {
            fuel_told(slice::from_ref(m))
                .first()
                .map(|t| (t.1.1, t.1.2))
        };
        messages
            .iter()
            .position(|m| told(m) == Some(change))
            .unwrap()
    };
    let star = |messages: &[RawMessage], bullet: &str| {
        let spawns = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).ok();
        let path = Some(prefab_key(bullet));
        messages
            .iter()
            .position(|m| spawns(m).is_some_and(|s| s.asset_path == path))
    };
    let once = |f: &mut Fixture, client: &mut PickerClient, item, counter, path: &str| {
        client.begin(f, item, counter, path);
        client.end(f, counter);
    };
    let active = |tier: &str| protocol::active_interactable(41, throw, &prefab_key(tier));
    // The pick follows each change, after its event.
    once(&mut f, &mut client, charge, 1, CHARGE);
    let told = drain(&mut to_alice);
    assert!(fuel_at(&told, (0.0, 1.0)) < at(&told, &active(TIER_A)));
    assert!(!drain(&mut to_bob).contains(&active(TIER_A)));
    once(&mut f, &mut client, charge, 2, CHARGE);
    assert!(drain(&mut to_alice).contains(&active(TIER_B)));
    // At 2 the swapped picker plays B, under B's id; its shot empties the pool, silently.
    once(&mut f, &mut client, flip, 3, SWAP_FLIP);
    client.begin(&mut f, picker, 4, BARE_PICKER);
    client.verify(&mut f, picker, 4, 19);
    drain(&mut to_alice);
    drain(&mut to_bob);
    client.shoot(&mut f, b, 4);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert!(star(&seen, STAR).unwrap() < fuel_at(&seen, (2.0, 0.0)));
    assert!(fuel_at(&told, (2.0, 0.0)) < at(&told, &active("")));
    assert!(fuel_at(&seen, (2.0, 0.0)) < at(&seen, &protocol::end_interaction(41)));
    let cancel = protocol::cancel_interaction(41, 4);
    assert!(!told.contains(&cancel) && !seen.contains(&cancel));
    // At 2 again, the client names A, which plays.
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_millis(100));
    once(&mut f, &mut client, charge, 5, CHARGE);
    once(&mut f, &mut client, charge, 6, CHARGE);
    once(&mut f, &mut client, flip, 7, SWAP_FLIP);
    client.begin(&mut f, picker, 8, BARE_PICKER);
    client.verify(&mut f, picker, 8, 19);
    drain(&mut to_bob);
    client.shoot(&mut f, a, 8);
    let seen = drain(&mut to_bob);
    let bullet = star(&seen, "abilities/zq/wearing_bullet");
    assert!(bullet.unwrap() < fuel_at(&seen, (2.0, 0.0)) && star(&seen, STAR).is_none());
    // A and B unbound, at the last roles: a newcomer sees them last on Alice's bar, after the
    // kit's other items in bar order.
    let body = f.host.equipment(&mut f.store, SessionId(1), None).unwrap();
    let equipment = ComponentView::parse(0x84, &body).unwrap();
    let Some(Val::List(bound)) = equipment.get(0, 0) else {
        panic!("the bindings");
    };
    assert_eq!(bound[24], Val::Int(-1));
    let bar = [picker, bar_id(&f, BARE_SWORD), throw, flip, charge, a, b];
    assert_eq!(shown_bar(&mut f), bar);
}

/// A dash's aim reaches the engine and the others, and its end pays 45.
#[test]
fn a_dashs_aim_reaches_the_engine_and_the_others_and_its_end_pays_45() {
    use libretrv_content::tables::{
        AbilityUse, DASH_COMPONENT, DamageInfo, Dash, UseKind, prefab_key,
    };
    const DASH: &str = "abilities/zq/dash";
    let hit = hit_of(DamageInfo::DEFAULT);
    let dash = AbilityUse {
        path: prefab_key(DASH),
        components: vec![DASH_COMPONENT],
        slot_type: Some(1),
        kind: UseKind::Dash(Dash {
            hit: hit.clone(),
            slow: 0.5,
            cost: 45,
            cooldown: 0.0,
        }),
        hits: vec![(DASH_COMPONENT, 1, hit)],
        ..AbilityUse::default()
    };
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(vec![dash], Vec::new());
    let mut client = PickerClient::new(&f);
    let item = bar_id(&f, DASH);
    client.begin(&mut f, item, 1, DASH);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let (target, position) = ([40.5, 32.0, 0.5], [0.5, 32.0, 0.5]);
    let aim = [Param::Vec3f(target), Param::Vec3f(position)];
    let on = i64::from(net_event::LEAP_COMPONENT);
    for _ in 0..2 {
        client.rpc(&mut f, net_event::SET_POSITION_TARGET, on, item, 1, &aim);
    }
    let relay = protocol::dash_aim(41, item, target, position);
    assert_eq!(drain(&mut to_bob), [relay]);
    assert!(drain(&mut to_alice).is_empty());
    client.end(&mut f, 1);
    assert!(drain(&mut to_alice).contains(&protocol::set_combat_energy_local(41, 55)));
}

/// A charged shot fires the tier its hold reached, once, and ends its use there.
#[test]
fn a_charged_shot_fires_the_tier_its_hold_reached_once_and_ends_its_use_there() {
    use libretrv_content::tables::{
        AbilityUse, CHARGED_USE, ChargeTier, Charged, Prefab, UseKind, prefab_key,
    };
    use libretrv_entity::{UpdateView, Val, wires::TRANSFORM};
    use libretrv_world::abilities::Prediction;
    const PICK: &str = "abilities/zq/charge";
    const SHOT: &str = "abilities/zq/charge_shot";
    let bullets = ["abilities/zq/a", "abilities/zq/b", "abilities/zq/c"];
    let tier = |percent, at: usize, speed| ChargeTier {
        percent,
        bullet: prefab_key(bullets[at]),
        speed,
        energy: 40.0,
    };
    let tiers = [
        tier(0.0, 0, 20.0),
        tier(40.0, 1, 35.0),
        tier(100.0, 2, 150.0),
    ];
    let charged = Charged {
        tiers: (0..).zip(tiers).collect(),
        full: 1.0,
        cast_modifiers: vec![slow(0.6)],
        pierces_bodies: false,
        pierces_terrain: false,
        meets_bodies: true,
        cooldown: 0.0,
        cooldown_vfx: String::new(),
        cooldown_sound: String::new(),
    };
    let more = vec![
        bare_pick(PICK, 1, 19),
        AbilityUse {
            path: prefab_key(SHOT),
            components: vec![CHARGED_USE],
            slot_type: Some(19),
            kind: UseKind::Charged(charged),
            ..AbilityUse::default()
        },
    ];
    let prefabs = bullets.map(|path| Prefab {
        path: prefab_key(path),
        ..wearing_bullet()
    });
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, prefabs.to_vec());
    let mut client = PickerClient::new(&f);
    let (picker, shot) = (bar_id(&f, PICK), bar_id(&f, SHOT));
    // The charged bullets Alice is told of, each's prefab, draw and velocity, and her energy.
    let fired = |told: &[RawMessage]| {
        let spawns = told
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        let spawns =
            spawns.filter(|spawn| bullets.map(Some).contains(&spawn.asset_path.as_deref()));
        let fired = spawns.map(|spawn| {
            let view = UpdateView::parse(&spawn.entity).unwrap();
            let velocity = view.component(TRANSFORM).unwrap().field(1);
            (spawn.asset_path.unwrap(), spawn.unknown_7, velocity)
        });
        fired.collect::<Vec<_>>()
    };
    let energy = |told: &[RawMessage]| {
        (-75..=100).find(|e| told.contains(&protocol::set_combat_energy_local(41, *e)))
    };
    let mut draws = Prediction::new(41);
    let mut next = |path: &str, speed: f32| {
        let velocity = Some(Val::Floats(vec![speed, 0.0, 0.0]));
        (path.to_owned(), Some(draws.next_u64() as i64), velocity)
    };
    let begin = |f: &mut Fixture, client: &mut PickerClient, counter| {
        client.begin(f, picker, counter, PICK);
        client.verify(f, picker, counter, 19);
    };
    let ms = Duration::from_millis;
    // A at 0.2 s: the next draw, 40 spent, and the end told to Bob at the shot, the slow off.
    begin(&mut f, &mut client, 1);
    let seen = drain(&mut to_bob);
    assert!(seen.contains(&protocol::begin_interaction(41, picker as i64)));
    assert_eq!(deltas(&seen, 41, 0x0E).len(), 1);
    drain(&mut to_alice);
    client.late = ms(200);
    client.charge(&mut f, shot, 1);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(fired(&told), [next(bullets[0], 20.0)]);
    assert_eq!(energy(&told), Some(60));
    assert!(seen.contains(&protocol::end_interaction(41)));
    assert_eq!(deltas(&seen, 41, 0x0E).len(), 1);
    client.end(&mut f, 1);
    assert!(drain(&mut to_alice).is_empty() && drain(&mut to_bob).is_empty());
    // An End with no shot fires and spends nothing.
    begin(&mut f, &mut client, 2);
    client.end(&mut f, 2);
    let told = drain(&mut to_alice);
    assert!(fired(&told).is_empty() && energy(&told).is_none());
    // B at 0.5 s and C at 1.2 s, each's repeat drawing and firing nothing.
    for (counter, start, hold, at) in [(3, 1000, 500, 1), (4, 2000, 1200, 2)] {
        client.late = ms(start);
        begin(&mut f, &mut client, counter);
        client.late += ms(hold);
        client.charge(&mut f, shot, counter);
        client.charge(&mut f, shot, counter);
        client.end(&mut f, counter);
        let speed = [20.0, 35.0, 150.0][at];
        assert_eq!(fired(&drain(&mut to_alice)), [next(bullets[at], speed)]);
    }
    // Shots at one instant spend it below 1, and the next begin waits for its deadline and is
    // cancelled to Alice.
    client.late = ms(60_000);
    for counter in 5..=7 {
        begin(&mut f, &mut client, counter);
        client.charge(&mut f, shot, counter);
        client.end(&mut f, counter);
        let fired = fired(&drain(&mut to_alice));
        if counter == 5 {
            assert_eq!(fired, [next(bullets[0], 20.0)]);
        }
    }
    begin(&mut f, &mut client, 8);
    drain(&mut to_bob);
    f.host
        .think(&mut f.store, client.base + client.late + ms(300));
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 8)));
    assert!(!drain(&mut to_bob).contains(&protocol::cancel_interaction(41, 8)));
    // Unarmed, its energy back, the begin is cancelled to Alice at once.
    client.late = ms(120_000);
    let weapon_slot = 700 + 16 * 6 + 3;
    f.host
        .equip_request(
            &mut f.store,
            SessionId(1),
            weapon_slot,
            EquipRequest::Unequip,
        )
        .unwrap();
    drain(&mut to_alice);
    begin(&mut f, &mut client, 9);
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 9)));
}

/// A no-ride ends the ride once, refuses rides, and clears at the off press and at death.
#[test]
fn a_no_ride_ends_the_ride_once_refuses_rides_and_clears_at_the_off_press_and_death() {
    use libretrv_content::tables::{
        AbilityUse, ApplyEffects, EffectDetail, NO_RIDE_COMPONENT, SelfCast, UseKind, prefab_key,
    };
    use libretrv_entity::{ComponentView, Val};
    const FORM: &str = "abilities/zq/form";
    const HOLD: &str = "abilities/zq/form_hold";
    const NO_RIDE: &str = "abilities/zq/form_no_ride";
    let effect = |path: &str, component, duration, detail| {
        effect_prefab(path, vec![component], duration, detail)
    };
    let hold = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(NO_RIDE)],
        held: true,
        ends_children: true,
        ..ApplyEffects::default()
    });
    let prefabs = vec![
        effect(HOLD, 0x5C, 12.0, hold),
        effect(NO_RIDE, NO_RIDE_COMPONENT, -1.0, EffectDetail::Other),
    ];
    let mut form = engine_cast(FORM);
    if let UseKind::SelfCast(cast) = &mut form.kind {
        *cast = SelfCast {
            effects: vec![prefab_key(HOLD)],
            cost: 0,
            toggle: true,
            toggle_wait: 2.0,
            ..cast.clone()
        };
    }
    let more = vec![AbilityUse {
        slot_type: Some(3),
        ..form
    }];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, prefabs);
    let mut client = PickerClient::new(&f);
    let item = bar_id(&f, FORM);
    let ms = Duration::from_millis;
    // f6 as its four indices rising, each set to `reason`, then the terminator.
    let f6 = |reason: u8| {
        let mut body = vec![0xBE, 0x06, 0x40];
        body.extend([0x04, 0x14, 0x24, 0x34].iter().flat_map(|i| [*i, reason]));
        body.extend([0x08, 0x1E]);
        vec![(protocol::CONVEYANCE_COMPONENT, body)]
    };
    let blocks = |told: &[RawMessage]| -> Vec<Vec<(u64, Vec<u8>)>> {
        let updates = told
            .iter()
            .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
        let wires = updates.map(update_components);
        wires
            .filter(|on| on.iter().any(|(wire, _)| *wire == 0xA2))
            .collect()
    };
    let rode = |told: &[RawMessage]| {
        let (added, _) = f1_patches(told, 41);
        let own = added.iter().flat_map(|(_, _, overrides)| overrides);
        let own = own.filter(|(wire, _)| *wire == NO_RIDE_COMPONENT);
        let s1_f0 = |(wire, body): &(u64, Vec<u8>)| {
            ComponentView::parse_delta(*wire, body).unwrap().get(1, 0)
        };
        own.map(s1_f0).collect::<Vec<_>>()
    };
    let press = |f: &mut Fixture, client: &mut PickerClient, counter, at| {
        f.host.think(&mut f.store, client.base + ms(at));
        client.late = ms(at);
        client.begin(f, item, counter, FORM);
        let end = [Param::Int64(counter), Param::text(Vec::new())];
        client.answer(f, net_event::END_OR_QUEUE_INTERACTION, &end)
    };
    let mount = |state| [Param::Uint(state), Param::Int(12)];
    let on_foot = protocol::conveyance_update(41, protocol::ON_FOOT, None, 0);
    // Her own client is told the hide mask alone (`ride_on`).
    let alone = vec![vec![protocol::hide_mask_update(41, 0)]];
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(1));
    drain(&mut to_bob);
    f.host.think(&mut f.store, client.base + ms(100));
    client.late = ms(100);
    client.begin(&mut f, item, 1, FORM);
    let told = drain(&mut to_alice);
    assert_eq!(blocks(&told), [f6(0x04)], "f6 [2, 2, 2, 2] to her alone");
    assert_eq!(rode(&told), [Some(Val::Bool(true))]);
    let theirs = drain(&mut to_bob);
    assert_eq!((blocks(&theirs).len(), rode(&theirs)), (0, vec![None]));
    // Her next event, a Ping out of its layout, ends the ride, told to both once; her own
    // dismount then, a mount and a glide find her on foot, told to her alone, and the mount's
    // weapon hide stays cleared, told to her alone.
    let ended = client.answer(&mut f, net_event::PING, &[]);
    let relayed = ended.others.iter().flat_map(|(frame, _)| frame);
    assert_eq!(relayed.filter(|told| **told == on_foot).count(), 1);
    assert_eq!(ended.own, alone);
    client.late = ms(200);
    for (event, params) in [
        (net_event::SET_CLIENT_MOUNTED, &mount(0)[..]),
        (net_event::SET_CLIENT_MOUNTED, &mount(1)),
        (net_event::ENABLE_WINGS_MOVEMENT, &[]),
    ] {
        let answer = client.answer(&mut f, event, params);
        assert_eq!((&answer.own, answer.others.len()), (&alone, 0), "{event}");
    }
    let hide = [Param::Int(0), Param::Uint(2), Param::Int(1)];
    let hidden = client.answer(&mut f, net_event::HIDE_EQUIPMENT_SLOT, &hide);
    let cleared = vec![vec![protocol::hide_mask_update(41, 0)]];
    assert_eq!((hidden.own, hidden.others.len()), (cleared, 0));
    let end = [Param::Int64(1), Param::text(Vec::new())];
    client.act(&mut f, net_event::END_OR_QUEUE_INTERACTION, &end);
    // The off press at 2.5 s frees her: f6 four 0s, and her mount rides.
    press(&mut f, &mut client, 2, 2500);
    assert_eq!(blocks(&drain(&mut to_alice)), [f6(0x00)]);
    let rides = client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(1));
    assert_eq!(rides.others.len(), 1);
    // On foot, pressed again at 3 s: no s1 f0; her death ends it.
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(0));
    press(&mut f, &mut client, 3, 3000);
    let told = drain(&mut to_alice);
    assert_eq!((blocks(&told), rode(&told)), (vec![f6(0x04)], vec![None]));
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
        .unwrap();
    f.moved(2, [f.spawn[0] + 2.0, f.spawn[1], f.spawn[2]]);
    let (mut at, mut died) = (client.base + ms(3000), false);
    for _ in 0..50 {
        at += tuning().combat.hit_window;
        f.host
            .strike(&mut f.store, SessionId(2), Strike::Ability, None, at);
        f.host.think(&mut f.store, at);
        let told = drain(&mut to_alice);
        died |= names(&told).contains(&"OnPlayerDeath".to_owned());
        if !blocks(&told).is_empty() {
            assert_eq!((died, blocks(&told)), (true, vec![f6(0x00)]));
            return;
        }
    }
    panic!("f6 not cleared at her death");
}

/// A charged throw or shot fires the tier its hold reached.
#[test]
fn a_charged_throw_or_shot_fires_the_tier_its_hold_reached() {
    use libretrv_content::tables::{
        AbilityUse, CHARGED_THROW_USE, CHARGED_USE, ChargeTier, Charged, EffectDetail, Prefab,
        SLOT_SWAP_COMPONENT, SlotSwap, THROWER_USE, ThrowCharge, ThrowTier, Thrower, UseKind,
        prefab_key,
    };
    use libretrv_entity::{ComponentView, UpdateView, Val, wires::TRANSFORM};
    use libretrv_world::abilities::Prediction;
    const SNARE: &str = "abilities/zq/snare";
    const LOB: &str = "abilities/zq/lob";
    // A, B and C, the tiers' speed, gravity and energy, then D, the 0x72's.
    let nets = ["a", "b", "c", "d"].map(|net| prefab_key(&format!("abilities/zq/net_{net}")));
    let throws = [
        (8.0, -15.0, 0.0),
        (12.0, -20.0, 0.0),
        (16.0, -25.0, 30.0),
        (12.0, -10.0, 0.0),
    ];
    let tier = |at: usize, percent| ThrowTier {
        percent,
        projectile: nets[at].clone(),
        speed: throws[at].0,
        gravity: throws[at].1,
        energy: throws[at].2,
    };
    let charge = ThrowCharge {
        tiers: [(0, tier(0, 0.0)), (1, tier(1, 50.0)), (2, tier(2, 100.0))].into(),
        full: 1.5,
    };
    let thrower = |path: &str, slot_type, kind, charge| AbilityUse {
        path: prefab_key(path),
        components: vec![kind],
        slot_type: Some(slot_type),
        kind: UseKind::Thrower(Thrower {
            bullet: nets[3].clone(),
            speed: 12.0,
            gravity: -10.0,
            consumes: false,
            slow: 1.0,
            cost: 0.0,
            predicted: true,
            cooldown: 4.0,
            fuel: 0.0,
            field_22: false,
            masks: [vec![1], Vec::new()],
            charges: 1,
            charge,
        }),
        ..AbilityUse::default()
    };
    let more = vec![
        thrower(SNARE, 1, CHARGED_THROW_USE, Some(charge)),
        thrower(LOB, 2, THROWER_USE, None),
    ];
    let prefabs = nets.clone().map(|path| Prefab {
        path,
        ..wearing_bullet()
    });
    let (mut f, mut to_alice, _) = bare_picker_kit(more, prefabs.to_vec());
    let mut client = PickerClient::new(&f);
    let (snare, lob) = (bar_id(&f, SNARE), bar_id(&f, LOB));
    // The nets Alice is told of, each's prefab, draw, speed and gravity, and her energy.
    let thrown = |told: &[RawMessage]| {
        let spawns = told
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        let spawns = spawns.filter(|spawn| {
            nets.iter()
                .any(|net| spawn.asset_path.as_ref() == Some(net))
        });
        let thrown = spawns.map(|spawn| {
            let view = UpdateView::parse(&spawn.entity).unwrap();
            let transform = view.component(TRANSFORM).unwrap();
            let (Some(Val::Floats(velocity)), Some(Val::F32(gravity))) =
                (transform.field(1), transform.field(3))
            else {
                panic!("no velocity or gravity");
            };
            let speed = velocity.iter().map(|k| k * k).sum::<f32>().sqrt().round();
            (spawn.asset_path.unwrap(), spawn.unknown_7, speed, gravity)
        });
        thrown.collect::<Vec<_>>()
    };
    let energy = |told: &[RawMessage]| {
        (0..=100).find(|e| told.contains(&protocol::set_combat_energy_local(41, *e)))
    };
    let mut draws = Prediction::new(41);
    let (ms, aim) = (Duration::from_millis, [Param::Vec3f([1.0, 0.0, 0.0])]);
    // Each a begin after a think, which runs the cooldowns as the world's ticks do, then its RPC
    // and End in their order.
    let cases = [
        (1, snare, 0, 200, 200, 380, 0),
        (3, snare, 5000, 6000, 6000, 380, 1),
        (4, snare, 10_000, 12_000, 12_000, 380, 2),
        (5, snare, 20_000, 20_500, 22_000, 380, 0),
        (6, lob, 30_000, 30_000, 30_000, 57, 3),
    ];
    for (counter, item, begin, end, rpc, on, at) in cases {
        client.late = ms(begin);
        f.host.think(&mut f.store, client.base + client.late);
        let path = if item == lob { LOB } else { SNARE };
        client.begin(&mut f, item, counter, path);
        client.late = ms(end.min(rpc));
        if end < rpc {
            client.end(&mut f, counter);
            client.late = ms(rpc);
        }
        client.rpc(&mut f, "SetAimDirectionAndFire", on, item, counter, &aim);
        if end >= rpc {
            client.end(&mut f, counter);
        }
        let told = drain(&mut to_alice);
        let (speed, gravity, spent) = throws[at];
        let draw = Some(draws.next_u64() as i64);
        assert_eq!(thrown(&told), [(nets[at].clone(), draw, speed, gravity)]);
        assert_eq!(energy(&told), (spent > 0.0).then_some(70), "{counter}");
        if counter == 1 {
            // Its cooldown told, and a begin within it cancelled at its deadline.
            assert_eq!(cooldowns_started(&told, 41), [(prefab_key(SNARE), 4.0)]);
            client.late = ms(1000);
            client.begin(&mut f, snare, 2, SNARE);
            f.host.think(&mut f.store, client.base + ms(1300));
            assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 2)));
        }
    }
    // A worn trigger's slot swap over a charging shot releases it, and the free charge the swap
    // lays fires the full tier, spending nothing.
    const PICK: &str = "abilities/zq/charge";
    const SHOT: &str = "abilities/zq/charge_shot";
    const FREE: &str = "abilities/zq/full_charge";
    const LUCKY: &str = "abilities/zq/lucky";
    const PROC: &str = "abilities/zq/lucky_proc";
    const GLOW: &str = "abilities/zq/lucky_glow";
    let bullets = ["abilities/zq/a", "abilities/zq/c"];
    let charged = |full, energy| {
        let tier = |percent, at: usize, speed| ChargeTier {
            percent,
            bullet: prefab_key(bullets[at]),
            speed,
            energy,
        };
        let tiers = [tier(0.0, 0, 20.0), tier(100.0, 1, 150.0)];
        UseKind::Charged(Charged {
            tiers: (0..).zip(tiers).collect(),
            full,
            cast_modifiers: Vec::new(),
            pierces_bodies: false,
            pierces_terrain: false,
            meets_bodies: true,
            cooldown: 0.0,
            cooldown_vfx: String::new(),
            cooldown_sound: String::new(),
        })
    };
    let item = |path: &str, slot, component, kind| AbilityUse {
        path: prefab_key(path),
        components: vec![component],
        slot_type: Some(slot),
        kind,
        ..AbilityUse::default()
    };
    let more = vec![
        bare_pick(PICK, 1, 19),
        item(SHOT, 19, CHARGED_USE, charged(1.0, 40.0)),
        item(FREE, 23, CHARGED_USE, charged(0.0, 0.0)),
        AbilityUse {
            slot_type: Some(15),
            ..wearing(LUCKY, &[PROC])
        },
    ];
    let effect = |path: &str, component, duration, detail| {
        effect_prefab(path, vec![component], duration, detail)
    };
    let proc = EffectDetail::Trigger(trigger(GLOW, 19, 5.0));
    let glow = EffectDetail::SlotSwap(SlotSwap {
        plays: 23,
        picker: 1,
        ends_at_begin: true,
        ends_mid_use: false,
    });
    let mut prefabs = vec![
        effect(PROC, 0x12C, -1.0, proc),
        effect(GLOW, SLOT_SWAP_COMPONENT, 5.0, glow),
    ];
    prefabs.extend(bullets.map(|path| Prefab {
        path: prefab_key(path),
        ..wearing_bullet()
    }));
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, prefabs);
    let mut client = PickerClient::new(&f);
    let (picker, shot, free) = (bar_id(&f, PICK), bar_id(&f, SHOT), bar_id(&f, FREE));
    // The charged bullets Alice is told of, each's prefab, draw and velocity, and her energy.
    let fired = |told: &[RawMessage]| -> Vec<_> {
        let spawns = told
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        let spawns =
            spawns.filter(|spawn| bullets.map(Some).contains(&spawn.asset_path.as_deref()));
        let fired = spawns.map(|spawn| {
            let view = UpdateView::parse(&spawn.entity).unwrap();
            let velocity = view.component(TRANSFORM).unwrap().field(1);
            (spawn.asset_path.unwrap(), spawn.unknown_7, velocity)
        });
        fired.collect()
    };
    let energy = |told: &[RawMessage]| {
        (-75..=100).find(|e| told.contains(&protocol::set_combat_energy_local(41, *e)))
    };
    let mut draws = Prediction::new(41);
    let mut next = |at: usize, speed: f32| {
        let velocity = Some(Val::Floats(vec![speed, 0.0, 0.0]));
        let draw = Some(draws.next_u64() as i64);
        (bullets[at].to_owned(), draw, velocity)
    };
    // The ids `messages` remove from Alice's effect map f0, where a trigger's swap goes.
    let gone = |messages: &[RawMessage]| -> Vec<u64> {
        let bodies = deltas(messages, 41, 0x102).into_iter();
        let patches = bodies.filter_map(|body| {
            let view = ComponentView::parse_delta(0x102, &body).unwrap();
            view.patch(0, 0)
        });
        patches.flat_map(|patch| patch.removed).collect()
    };
    let plays = |slot: u8| vec![vec![(0x144, vec![0x1e, 0x00, slot * 2, 0x1e])]];
    let (ms, ended) = (Duration::from_millis, protocol::end_interaction(41));
    // The charge's begin puts the swap on at the next tick, which cancels nothing.
    client.begin(&mut f, picker, 1, PICK);
    client.verify(&mut f, picker, 1, 19);
    drain(&mut to_alice);
    drain(&mut to_bob);
    f.host.think(&mut f.store, client.base + ms(40));
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    let cancel = protocol::cancel_interaction(41, 1);
    assert_eq!(bar_patches(&told), plays(23));
    assert!(!told.contains(&cancel) && !seen.contains(&cancel));
    // Its shot with no End fires A and spends 40, and Bob is told the use ended.
    client.late = ms(200);
    client.charge(&mut f, shot, 1);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(fired(&told), [next(0, 20.0)]);
    assert!(energy(&told) == Some(60) && seen.contains(&ended));
    // The free charge gives the picker back; the swap goes at the next tick, told to both.
    client.begin(&mut f, picker, 2, PICK);
    client.verify(&mut f, picker, 2, 23);
    assert_eq!(bar_patches(&drain(&mut to_alice)), plays(19));
    drain(&mut to_bob);
    f.host.think(&mut f.store, client.base + ms(240));
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert!(gone(&told).len() == 1 && gone(&seen).len() == 1);
    // Its shot fires C and spends nothing, and Bob is told the use ended.
    client.late = ms(280);
    client.charge(&mut f, free, 2);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(fired(&told), [next(1, 150.0)]);
    assert!(energy(&told).is_none() && seen.contains(&ended));
    // Past the trigger's cooldown, a second swap left unused goes at 5 s, the picker back.
    f.host.think(&mut f.store, client.base + ms(5_960));
    client.late = ms(6_000);
    client.begin(&mut f, picker, 3, PICK);
    client.verify(&mut f, picker, 3, 19);
    f.host.think(&mut f.store, client.base + ms(6_040));
    assert_eq!(bar_patches(&drain(&mut to_alice)), plays(23));
    client.late = ms(6_200);
    client.charge(&mut f, shot, 3);
    assert_eq!(fired(&drain(&mut to_alice)), [next(0, 20.0)]);
    for (at, removed, patched) in [(10_900, 0, vec![]), (11_100, 1, plays(19))] {
        f.host.think(&mut f.store, client.base + ms(at));
        let told = drain(&mut to_alice);
        assert_eq!((gone(&told).len(), bar_patches(&told)), (removed, patched));
    }
}

/// A blast leap pays at its begin and blasts the ground below once, before anything after it.
#[test]
fn a_blast_leap_pays_at_its_begin_and_blasts_the_ground_below_once_before_anything_after_it() {
    use libretrv_content::tables::{
        AbilityUse, BLAST_LEAP_USE, BlastLeap, DamageInfo, EffectDetail, Explosion, MeleeShape,
        Prefab, SLOW_FALL_COMPONENT, UseKind, prefab_key,
    };
    use libretrv_entity::wires::{PREDICTED, TEAM, TRANSFORM};
    use libretrv_entity::{UpdateView, Val};
    use libretrv_world::abilities::Prediction;
    const LEAP: &str = "abilities/zq/leap";
    const BLAST: &str = "abilities/zq/leap_blast";
    const FALL: &str = "abilities/zq/leap_fall";
    const GUN: &str = "abilities/zq/gun";
    let leap = AbilityUse {
        path: prefab_key(LEAP),
        components: vec![BLAST_LEAP_USE],
        slot_type: Some(2),
        kind: UseKind::BlastLeap(BlastLeap {
            explosion: prefab_key(BLAST),
            delay: 0.5,
            cost: 65,
            cast_modifiers: vec![slow(0.5)],
            effects: vec![prefab_key(FALL)],
            ..BlastLeap::default()
        }),
        ..AbilityUse::default()
    };
    let gun = AbilityUse {
        slot_type: Some(19),
        ..engine_shooter(GUN)
    };
    let hit = DamageInfo {
        flat: 10,
        damage_type: 0,
        factor: 6.0,
        ..DamageInfo::DEFAULT
    };
    let explosion = Explosion {
        hit: hit_of(hit),
        shape: Some(MeleeShape::Sphere { radius: 4.0 }),
        offset: [0.0; 3],
        max_targets: 100,
        removes: true,
    };
    let prefabs = vec![
        Prefab {
            path: prefab_key(BLAST),
            components: vec![0x2E, 0xB2],
            explosion: Some(Box::new(explosion)),
            ..Prefab::default()
        },
        effect_prefab(FALL, vec![SLOW_FALL_COMPONENT], 3.25, EffectDetail::Other),
        wearing_bullet(),
    ];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(vec![leap, gun], prefabs);
    let mut client = PickerClient::new(&f);
    let (leap, gun, sword) = (bar_id(&f, LEAP), bar_id(&f, GUN), bar_id(&f, BARE_SWORD));
    // Alice 3 blocks above the ground beside a mob, Bob out of the explosions' reach.
    let alice = f.host.members[&SessionId(1)].account;
    let (mob, at) = f
        .host
        .spawn_objects(alice, mob("fae"), 1, ROLE)
        .unwrap()
        .entities[0];
    let ground = f.spawn[1];
    let above = |up: f32| [at[0] + 1.0, ground + up, at[2]];
    f.moved(1, above(3.0));
    f.moved(2, [at[0] + 11.0, ground + 3.0, at[2]]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // What Alice is told spawns of `path`: each's owner, draw and place. The explosion does not
    // fly: 0x2E f0, 0x0C and 0x28 alone.
    let spawned = |told: &[RawMessage], path: &str| -> Vec<_> {
        let path = prefab_key(path);
        let spawns = told
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        let spawns = spawns.filter(|spawn| spawn.asset_path.as_deref() == Some(&path));
        let spawns = spawns.map(|spawn| {
            let view = UpdateView::parse(&spawn.entity).unwrap();
            let transform = view.component(TRANSFORM).unwrap();
            if path == prefab_key(BLAST) {
                let form = (view.wires().collect::<Vec<_>>(), transform.fields(0));
                assert_eq!(form, (vec![TRANSFORM, TEAM, PREDICTED], vec![0]));
            }
            (spawn.owner_entity_id, spawn.unknown_7, transform.field(0))
        });
        spawns.collect()
    };
    let mut draws = Prediction::new(41);
    let mut next = || Some(draws.next_u64() as i64);
    let landing = Some(Val::Floats(above(0.0).to_vec()));
    let (ms, base) = (Duration::from_millis, client.base);
    // 65 and the slow fall at the begin, the slow off at the End, the blast past 0.5 s.
    client.begin(&mut f, leap, 1, LEAP);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert!(told.contains(&protocol::set_combat_energy_local(41, 35)));
    let (fell, _) = f1_patches(&seen, 41);
    assert!(fell.len() == 1 && fell[0].1 == prefab_key(FALL));
    assert_eq!(deltas(&seen, 41, 0x0E).len(), 1);
    client.late = ms(50);
    client.end(&mut f, 1);
    assert_eq!(deltas(&drain(&mut to_bob), 41, 0x0E).len(), 1);
    f.host.think(&mut f.store, base + ms(480));
    assert!(spawned(&drain(&mut to_alice), BLAST).is_empty());
    f.host.think(&mut f.store, base + ms(520));
    let blast = (Some(41), next(), landing.clone());
    assert_eq!(spawned(&drain(&mut to_alice), BLAST), [blast]);
    f.host.think(&mut f.store, base + ms(560));
    let told = drain(&mut to_alice);
    assert!(told.iter().filter_map(set_health).any(|(id, _)| id == mob));
    // A shooter's begin past 0.5 s, before a tick: the blast first, then its shot's draw.
    client.late = ms(60_000);
    client.begin(&mut f, leap, 2, LEAP);
    client.late += ms(510);
    client.begin(&mut f, gun, 3, GUN);
    let blast = (Some(41), next(), landing.clone());
    assert_eq!(spawned(&drain(&mut to_alice), BLAST), [blast]);
    client.shoot(&mut f, gun, 3);
    let bullet = &spawned(&drain(&mut to_alice), "abilities/zq/wearing_bullet")[0];
    assert_eq!(bullet.1, next());
    // An Other at 0.2 s sets the blast off at once, and the tick past 0.5 s adds none.
    client.late = ms(120_000);
    client.begin(&mut f, leap, 4, LEAP);
    client.late += ms(200);
    client.begin(&mut f, sword, 5, BARE_SWORD);
    let blast = (Some(41), next(), landing);
    assert_eq!(spawned(&drain(&mut to_alice), BLAST), [blast]);
    f.host.think(&mut f.store, base + ms(120_600));
    assert!(spawned(&drain(&mut to_alice), BLAST).is_empty());
    // Bob's strikes kill Alice at 0.2 s, the two before it a hit window apart: no blast; then she
    // lives again.
    let began = protocol::begin_interaction(41, leap as i64);
    let strike = |f: &mut Fixture, at| {
        let at = base + ms(at);
        f.host
            .strike(&mut f.store, SessionId(2), Strike::Ability, None, at);
    };
    f.moved(2, above(3.5));
    strike(&mut f, 179_600);
    strike(&mut f, 179_900);
    client.late = ms(180_000);
    drain(&mut to_bob);
    client.begin(&mut f, leap, 6, LEAP);
    assert!(drain(&mut to_bob).contains(&began));
    strike(&mut f, 180_200);
    f.host.think(&mut f.store, base + ms(180_600));
    assert!(spawned(&drain(&mut to_alice), BLAST).is_empty());
    let gate = base + ms(180_600) + tuning().combat.respawn_delay;
    f.host.think(&mut f.store, gate);
    f.host.respawn(SessionId(1));
    // 60 blocks up, no ground: no blast. Neither drew: the next shot takes the next draw.
    f.moved(1, above(60.0));
    client.late = gate - base + ms(1_000);
    drain(&mut to_bob);
    client.begin(&mut f, leap, 7, LEAP);
    assert!(drain(&mut to_bob).contains(&began));
    f.host.think(&mut f.store, base + client.late + ms(600));
    assert!(spawned(&drain(&mut to_alice), BLAST).is_empty());
    client.late += ms(1_000);
    client.begin(&mut f, gun, 8, GUN);
    client.shoot(&mut f, gun, 8);
    let bullet = &spawned(&drain(&mut to_alice), "abilities/zq/wearing_bullet")[0];
    assert_eq!(bullet.1, next());
}

/// A held channel ticks from its start event until its end and hits what its shape covers.
#[test]
fn a_held_channel_ticks_from_its_start_event_until_its_end_and_hits_what_its_shape_covers() {
    use libretrv_content::tables::{ClassChannels, DamageInfo, FuelDef, FuelDefs, FuelMode};
    const PICK: &str = "abilities/zq/flame_pick";
    const FLAME: &str = "abilities/zq/flame";
    let hit = DamageInfo {
        flat: 10,
        damage_type: 0,
        power: Some(200),
        block_damage: 1,
        fuel_type: 1,
        fuel_amount: 1.0,
        ..DamageInfo::DEFAULT
    };
    let (flame, path) = zq_channel(FLAME, vec![slow(0.6)], hit_of(hit), "zq");
    let more = vec![bare_pick(PICK, 1, 19), flame];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit_with(more, Vec::new(), |c| {
        c.channels = ClassChannels::from_iter([((FLAME.to_owned(), "zq.gsf".to_owned()), path)])
            .with_set("bard", "zq.gsf");
        let dragonpower = FuelDef {
            max: 6.0,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: Vec::new(),
        };
        c.fuels = FuelDefs::from_defs([(1, dragonpower)]);
    });
    let mut client = PickerClient::new(&f);
    let picker = bar_id(&f, PICK);
    // Alice facing +x between a mob 3 behind and one 3 ahead, Bob 11 aside.
    let alice = f.host.members[&SessionId(1)].account;
    let start = f.spawn;
    let (behind, _) = f
        .host
        .spawn_objects(alice, mob("fae"), 1, ROLE)
        .unwrap()
        .entities[0];
    let at = [start[0] + 6.0, start[1], start[2]];
    f.moved(1, at);
    let (ahead, _) = f
        .host
        .spawn_objects(alice, mob("fae"), 1, ROLE)
        .unwrap()
        .entities[0];
    f.moved(2, [at[0], at[1], at[2] + 11.0]);
    f.host.face(SessionId(1), std::f32::consts::FRAC_PI_2);
    drain(&mut to_alice);
    drain(&mut to_bob);
    damaged(&mut f, 1);
    let hits = |told: &[RawMessage], mob: u64| {
        let health = told.iter().filter_map(set_health);
        health.filter(|(id, _)| *id == mob).count()
    };
    let (ms, base) = (Duration::from_millis, client.base);
    client.begin(&mut f, picker, 1, PICK);
    client.verify(&mut f, picker, 1, 19);
    let seen = drain(&mut to_bob);
    assert!(seen.contains(&protocol::begin_interaction(41, picker as i64)));
    assert_eq!(deltas(&seen, 41, 0x0E).len(), 1, "the mod on");
    f.host.think(&mut f.store, base + ms(90));
    assert_eq!(
        hits(&drain(&mut to_alice), ahead),
        0,
        "before its start event"
    );
    // The first tick, before the mob behind can walk into the shape.
    f.host.think(&mut f.store, base + ms(110));
    let mut told = drain(&mut to_alice);
    assert_eq!((hits(&told, ahead), hits(&told, behind)), (1, 0));
    for at in [360, 610] {
        f.host.think(&mut f.store, base + ms(at));
        told.extend(drain(&mut to_alice));
    }
    assert_eq!(hits(&told, ahead), 3);
    client.late = ms(1000);
    client.end(&mut f, 1);
    told.extend(drain(&mut to_alice));
    f.host.think(&mut f.store, base + ms(1500));
    told.extend(drain(&mut to_alice));
    // Each landing fills 1, the mob behind's once it walked into the shape too.
    assert_eq!(hits(&told, ahead), 4);
    let landed = (hits(&told, ahead) + hits(&told, behind)) as f32;
    let mut worn: BTreeMap<[i32; 3], usize> = BTreeMap::new();
    for (pos, ..) in damaged(&mut f, 1) {
        *worn.entry(pos).or_default() += 1;
    }
    // The ground under the shape, each cell once a tick, the one under the mob ahead among them.
    let under = [at[0] as i32 + 3, at[1] as i32 - 1, at[2] as i32];
    assert!(worn.contains_key(&under) && worn.values().all(|&times| times == 4));
    let seen = drain(&mut to_bob);
    assert_eq!(deltas(&seen, 41, 0x0E).len(), 1, "the mod off");
    let ends = seen.iter().filter(|m| **m == protocol::end_interaction(41));
    assert_eq!(ends.count(), 1);
    let pool = fuel_told(&seen)
        .last()
        .map(|&(holder, (kind, _, new), _)| (holder, kind, new));
    assert_eq!(pool, Some((41, 1, landed.min(6.0))));
    // A class switch after the next's first tick ends it: the mod off, no wear after it.
    client.late = ms(5000);
    client.begin(&mut f, picker, 2, PICK);
    client.verify(&mut f, picker, 2, 19);
    f.host.think(&mut f.store, base + ms(5110));
    assert_eq!(damaged(&mut f, 1).len(), worn.len());
    drain(&mut to_bob);
    f.host
        .purchase_class(&mut f.store, SessionId(1), "knight")
        .unwrap();
    assert!(!deltas(&drain(&mut to_bob), 41, 0x0E).is_empty());
    f.host.think(&mut f.store, base + ms(6000));
    assert!(damaged(&mut f, 1).is_empty());
    // Unarmed, in the class again: cancelled to Alice.
    f.host.switch_class(&mut f.store, SessionId(1), 16).unwrap();
    let weapon_slot = 700 + 16 * 6 + 3;
    let unequip = EquipRequest::Unequip;
    f.host
        .equip_request(&mut f.store, SessionId(1), weapon_slot, unequip)
        .unwrap();
    drain(&mut to_alice);
    client.late = ms(60_000);
    client.begin(&mut f, picker, 3, PICK);
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 3)));
}

/// A made-up channel at `path` and slot type 19 {f7 0.25, a capsule r 1 length 5 on the feet,
/// `mods`, `hit`} and the path of its state, `start_fire` 0.1 s into it, of the `model`'s rig.
fn zq_channel(
    path: &str,
    mods: Vec<libretrv_content::tables::Modifier>,
    hit: libretrv_content::tables::DamageParameters,
    model: &str,
) -> (
    libretrv_content::tables::AbilityUse,
    libretrv_content::tables::SwingPath,
) {
    use libretrv_content::tables::{
        AbilityUse, CHANNEL_USE, ChannelUse, MeleeShape, MeleeVolume, SwingPath, UseKind,
        prefab_key,
    };
    let channel = ChannelUse {
        state: "flame_begin".to_owned(),
        volume: Some(MeleeVolume {
            shape: MeleeShape::Lengthwise {
                radius: 1.0,
                length: 5.0,
            },
            bone: None,
        }),
        period: 0.25,
        mods,
        cooldown: 0.0,
        at_event: true,
        most: 50,
        heal: libretrv_content::tables::HealingParameters::default(),
        unread: false,
    };
    let channel = AbilityUse {
        path: prefab_key(path),
        components: vec![CHANNEL_USE],
        slot_type: Some(19),
        kind: UseKind::Channel(channel),
        hits: vec![(CHANNEL_USE, 6, hit)],
        ..AbilityUse::default()
    };
    let state = SwingPath {
        ability: prefab_key(path),
        state: "flame_begin".to_owned(),
        variant: "flame_begin".to_owned(),
        animation: format!("models/{model}@flame_begin.gr2"),
        bone: String::new(),
        duration: 0.667,
        at_attack_speed: false,
        events: vec![(0.1, "start_fire".to_owned())],
        samples: Vec::new(),
    };
    (channel, state)
}

/// The pet skeleton the class of [`bare_picker_kit`] dresses.
const PET_SKELETON: &str = "zq_pet.skeleton.gr2";
/// The transform body the bare picker kit's skin dresses ([`bare_picker_kit_swung`]), and its head.
const TRANSFORM_SKELETON: &str = "zq_transform.skeleton.gr2";
const TRANSFORM_HEAD: &str = "C_P_zq_transform_head";

/// A familiar comes in the switch's frame, and a minion drops its dressed pieces.
#[test]
fn a_familiar_comes_in_the_switchs_frame_and_a_minion_drops_its_dressed_pieces() {
    use libretrv_content::tables::{ATTACHED_COMPONENT, AbilityUse, PartEntry, Prefab, RigPiece};
    use libretrv_content::tables::{UseKind, prefab_key};
    use libretrv_entity::wires::{TAGS, TEAM, TRANSFORM};
    use libretrv_entity::{UpdateView, Val};
    use libretrv_world::Dressed;
    const DRAGON: &str = "abilities/zq/dragon";
    const DRAGON_NPC: &str = "abilities/zq/dragon_npc";
    let familiar = AbilityUse {
        path: prefab_key(DRAGON),
        components: vec![0x9A],
        slot_type: Some(28),
        kind: UseKind::Other(0x9A),
        familiar: Some(prefab_key(DRAGON_NPC)),
        ..AbilityUse::default()
    };
    let npc = Prefab {
        path: prefab_key(DRAGON_NPC),
        kind: 0x4E,
        components: vec![0x2E, 0x50, 0x52, ATTACHED_COMPONENT, 0x178, 0x0C, 0xD4],
        attached: Some("AP_pet".to_owned()),
        rig: Some((PET_SKELETON.to_owned(), "zq_pet.gsf".to_owned())),
        ..Prefab::default()
    };
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(vec![familiar], vec![npc]);
    let alice = SessionId(1);
    let at = [f.spawn[0] + 4.0, f.spawn[1], f.spawn[2]];
    f.moved(1, at);
    f.moved(2, [at[0] + 1.0, at[1], at[2]]);
    f.host.face(alice, std::f32::consts::FRAC_PI_2);
    // Bob's messages of the familiar `id`, and where in them its first spawn, its removal and
    // Alice's bar update come.
    let about = |told: &[RawMessage], id: u64| -> usize {
        let of = |m: &&RawMessage| match wire::WorldSpawnEntity::from_raw(m) {
            Ok(spawn) => spawn.entity_id == Some(id),
            Err(_) => m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(id)),
        };
        told.iter().filter(of).count()
    };
    let first =
        |told: &[RawMessage], pick: &dyn Fn(&RawMessage) -> bool| told.iter().position(pick);
    let bar = |m: &RawMessage| !deltas(std::slice::from_ref(m), 41, 0x194).is_empty();
    let spawned = |m: &RawMessage| {
        wire::WorldSpawnEntity::from_raw(m)
            .is_ok_and(|spawn| spawn.asset_path.as_deref() == Some(DRAGON_NPC))
    };
    f.host.think(&mut f.store, Instant::now());
    let told = drain(&mut to_bob);
    let dragon = told.iter().find(|m| spawned(m)).map(|m| {
        let spawn = wire::WorldSpawnEntity::from_raw(m).unwrap();
        spawn.entity_id.unwrap()
    });
    let dragon = dragon.expect("Alice's familiar at the tick after her join");
    // A switch away: it goes in the switch's frame, before the update.
    f.host
        .purchase_class(&mut f.store, alice, "knight")
        .unwrap();
    let told = drain(&mut to_bob);
    let gone = |m: &RawMessage| {
        m.type_id == wire::WorldEntityPosition::TYPE_ID
            && m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(dragon))
    };
    let (gone, update) = (first(&told, &gone), first(&told, &bar));
    assert!(gone.is_some() && gone < update, "{gone:?} {update:?}");
    // The switch to the class: it comes in form A alone, before the update.
    f.host.switch_class(&mut f.store, alice, 16).unwrap();
    let told = drain(&mut to_bob);
    let (came, update) = (first(&told, &spawned), first(&told, &bar));
    assert!(came.is_some() && came < update, "{came:?} {update:?}");
    let spawn = wire::WorldSpawnEntity::from_raw(&told[came.unwrap()]).unwrap();
    let dragon = spawn.entity_id.unwrap();
    let view = UpdateView::parse(&spawn.entity).unwrap();
    let wires: Vec<u64> = view.wires().collect();
    assert_eq!(wires, [TRANSFORM, 0x50, 0x178, TEAM, TAGS]);
    let transform = view.component(TRANSFORM).unwrap();
    assert_eq!(transform.fields(0), [0]);
    let Some(Val::Floats(place)) = transform.field(0) else {
        panic!("its place");
    };
    let behind = [at[0] - 1.0, at[1], at[2]];
    assert!(
        place.iter().zip(behind).all(|(a, b)| (a - b).abs() < 1e-4),
        "{place:?}"
    );
    let wing = Val::Obj(
        libretrv_entity::Obj::new()
            .with(0, Val::Str("C_P_zq_pet_wing".into()))
            .with(1, Val::Str("AP_wing".into())),
    );
    let attachments = view.component(0x178).unwrap();
    assert_eq!(attachments.get(0, 1), Some(Val::List(vec![wing])));
    let team = view.component(TEAM).unwrap();
    assert_eq!(
        (team.field(0), team.field(1)),
        (Some(Val::I64(41)), Some(Val::I64(1)))
    );
    let tag = Val::List(vec![Val::Str(protocol::ALLY_TAG.into())]);
    assert_eq!(view.component(TAGS).unwrap().field(1), Some(tag));
    // Alice walks 10 blocks: nothing of it.
    f.moved(1, [at[0] + 10.0, at[1], at[2]]);
    f.host.think(&mut f.store, Instant::now());
    assert_eq!(about(&drain(&mut to_bob), dragon), 0);
    // Bob's hits kill her and she lives again: nothing of it.
    f.moved(2, [at[0] + 10.5, at[1], at[2]]);
    let mut hit = Instant::now();
    let mut told = Vec::new();
    for _ in 0..20 {
        hit += tuning().combat.hit_window;
        f.host
            .strike(&mut f.store, SessionId(2), Strike::Ability, None, hit);
        told.extend(drain(&mut to_bob));
        if names(&told).iter().any(|name| name == "OnPlayerDeath") {
            break;
        }
    }
    assert!(names(&told).iter().any(|name| name == "OnPlayerDeath"));
    f.host
        .think(&mut f.store, hit + tuning().combat.respawn_delay);
    f.host.respawn(alice);
    f.host
        .think(&mut f.store, hit + tuning().combat.respawn_delay);
    told.extend(drain(&mut to_bob));
    assert!(names(&told).iter().any(|name| name == "OnPlayerResurrect"));
    assert_eq!(about(&told, dragon), 0);
    drain(&mut to_alice);
    // The pieces: a minion's lost parts drop the pieces its owner's skin dressed it with, and a
    // minion of another skeleton or a mob is told as its prefab's rig has it.
    let (f, _, _) = bare_picker_kit(Vec::new(), Vec::new());
    let part = |attach: &str, piece| PartEntry {
        attach: attach.to_owned(),
        share: 0.5,
        sound: String::new(),
        piece,
    };
    let lost = |wing| vec![(0, part("AP_wing", wing)), (1, part("AP_tail", None))];
    let told = |dressed| {
        let event = WorldEvent::MobPartsLost {
            mob: EntityId(900),
            parts: lost(None),
            entries: 2,
            pieces: 0,
            now: true,
            dressed,
        };
        let frames = f
            .host
            .encode(&event, SessionId(1), &Default::default(), None);
        frames
            .into_iter()
            .flat_map(|(frame, _)| frame)
            .collect::<Vec<_>>()
    };
    let dressed = |skeleton: &str| Dressed {
        owner: EntityId(41),
        skeleton: skeleton.to_owned(),
        off: vec!["AP_wing".to_owned(), "AP_tail".to_owned()],
    };
    let wing = RigPiece {
        key: 0,
        model: "C_P_zq_pet_wing".to_owned(),
    };
    let worn = protocol::parts_lost(900, &lost(Some(wing)), (2, 0), true);
    assert_eq!(told(Some(dressed(PET_SKELETON))), worn);
    let plain = protocol::parts_lost(900, &lost(None), (2, 0), true);
    assert_eq!(told(Some(dressed("zq_other.skeleton.gr2"))), plain);
    assert_eq!(told(None), plain);
}

/// A listed class wears its ready f30 from its join, switch and respawn.
#[test]
fn a_listed_class_wears_its_ready_f30_from_its_join_switch_and_respawn() {
    use libretrv_content::tables::{EffectDetail, TAGS_COMPONENT, Trigger, prefab_key};
    use libretrv_entity::{ComponentView, Val};
    const A: &str = "abilities/zq/class_listener";
    const B: &str = "abilities/zq/class_armor";
    const C: &str = "abilities/zq/class_bare";
    const MARKER: &str = "abilities/zq/class_marker";
    let effect = |path, component, detail| effect_prefab(path, vec![component], -1.0, detail);
    let trigger = |unread| {
        EffectDetail::Trigger(Trigger {
            unread,
            ..trigger(MARKER, 20, 0.0)
        })
    };
    let mut listener = effect(A, 0x12C, trigger(Vec::new()));
    listener.components.push(0x2C);
    let mut bare = effect(C, 0x1D2, EffectDetail::Bare);
    bare.components.push(TAGS_COMPONENT);
    bare.tags = vec!["transient".to_owned()];
    let prefabs = vec![
        listener,
        effect(B, 0x12C, trigger(vec![38])),
        bare,
        effect(MARKER, 0x1D2, EffectDetail::Bare),
    ];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit_with(vec![], prefabs, |content| {
        let f30 = [A, B, C];
        content.abilities = std::mem::take(&mut content.abilities).with_class_worn("bard", f30);
    });
    let alice = SessionId(1);
    let held = |f: &Fixture| -> Vec<String> {
        let instance = f.host.registry().instance(f.hub).unwrap();
        let on = instance.effects().on(libretrv_world::EntityId(41));
        let mut held: Vec<String> = on.map(|effect| effect.prefab.clone()).collect();
        held.sort();
        held
    };
    let worn = [prefab_key(C), prefab_key(A)];
    assert_eq!(held(&f), worn);
    // A switch out: A ends, as the class's other worn effects do.
    let out = f.host.purchase_class(&mut f.store, alice, "knight");
    let out = out.unwrap().unwrap();
    let (told, seen) = (with_own(&out, drain(&mut to_alice)), drain(&mut to_bob));
    let ended = |told: &[RawMessage]| f1_changes(told, 41).1.len();
    assert_eq!((ended(&told), ended(&seen)), (1, 1));
    assert!(held(&f).is_empty(), "{:?}", held(&f));
    // The switch back: A alone is told, s0 {f0 Alice, f1 0}, and 0x0C names her its caster.
    let back = f.host.switch_class(&mut f.store, alice, 16).unwrap();
    let (told, seen) = (with_own(&back, drain(&mut to_alice)), drain(&mut to_bob));
    for messages in [&told, &seen] {
        let (added, _) = f1_patches(messages, 41);
        let [(_, path, overrides)] = &added[..] else {
            panic!("not A alone: {added:?}");
        };
        assert_eq!(path, &prefab_key(A));
        let (kind, body) = &overrides[0];
        let section = ComponentView::parse_delta(*kind, body).unwrap();
        let s0 = (section.get(0, 0), section.get(0, 1));
        assert_eq!(s0, (Some(Val::I64(41)), Some(Val::I64(0))), "{kind:#x}");
        let (_, team) = overrides.iter().find(|(wire, _)| *wire == 0x0C).unwrap();
        let team = ComponentView::parse_delta(0x0C, team).unwrap();
        assert_eq!(team.get(0, 0), Some(Val::I64(41)));
    }
    assert_eq!(held(&f), worn);
    // Bob's hits kill her and she lives again: one A and one C.
    let at = [f.spawn[0] + 4.0, f.spawn[1], f.spawn[2]];
    f.moved(1, at);
    f.moved(2, [at[0] + 0.5, at[1], at[2]]);
    let mut hit = Instant::now();
    let mut told = Vec::new();
    for _ in 0..20 {
        hit += tuning().combat.hit_window;
        f.host
            .strike(&mut f.store, SessionId(2), Strike::Ability, None, hit);
        told.extend(drain(&mut to_bob));
        if names(&told).iter().any(|name| name == "OnPlayerDeath") {
            break;
        }
    }
    assert!(names(&told).iter().any(|name| name == "OnPlayerDeath"));
    f.host
        .think(&mut f.store, hit + tuning().combat.respawn_delay);
    f.host.respawn(alice);
    f.host
        .think(&mut f.store, hit + tuning().combat.respawn_delay);
    assert!(
        names(&drain(&mut to_bob))
            .iter()
            .any(|n| n == "OnPlayerResurrect")
    );
    assert_eq!(held(&f), worn);
    drain(&mut to_alice);
}

/// A switch cools a fuel picker's tiers, and a tier's stats are told as their mods alone.
#[test]
fn a_switch_cools_a_fuel_pickers_tiers_and_a_tiers_stats_are_told_as_their_mods_alone() {
    use libretrv_content::tables::{
        AbilityUse, EffectDetail, FUEL_PICK_USE, FUEL_TIERS_COMPONENT, FuelPick, FuelTiers,
        Modifier, STAT_EFFECT_COMPONENT, StatEffect, UseKind, prefab_key,
    };
    use libretrv_entity::{Change, ComponentView, Val};
    const T: &str = "abilities/zq/stance";
    const S: &str = "abilities/zq/stance_stats";
    const F: &str = "abilities/zq/stance_pick";
    const A: &str = "abilities/zq/stance_a";
    const B: &str = "abilities/zq/stance_b";
    let effect = |path, component, detail| effect_prefab(path, vec![component], -1.0, detail);
    let tiers = EffectDetail::FuelTiers(FuelTiers {
        kind: 2,
        tiers: vec![(0.0, vec![prefab_key(S)])],
        cumulative: false,
        holds_begins: false,
        ends_tiers: true,
    });
    let raise = |stat| Modifier {
        stat,
        op: 1,
        amount: 5.0,
        ..Modifier::read(&Default::default())
    };
    let stats = EffectDetail::Stats(StatEffect {
        modifiers: vec![raise(8), raise(9)],
        holder_is_source: false,
    });
    let prefabs = vec![
        effect(T, FUEL_TIERS_COMPONENT, tiers),
        effect(S, STAT_EFFECT_COMPONENT, stats),
    ];
    let tier = |path: &str, cooldown| {
        let mut ability = AbilityUse {
            slot_type: Some(24),
            ..engine_cast(path)
        };
        if let UseKind::SelfCast(cast) = &mut ability.kind {
            cast.cooldown = cooldown;
        }
        ability
    };
    let pick = FuelPick {
        kind: 2,
        tiers: vec![(0.0, prefab_key(A)), (1.0, prefab_key(B))],
        ..FuelPick::default()
    };
    let more = vec![
        AbilityUse {
            path: prefab_key(F),
            components: vec![FUEL_PICK_USE],
            slot_type: Some(1),
            kind: UseKind::FuelPick(pick),
            ..AbilityUse::default()
        },
        tier(A, 0.0),
        tier(B, 20.0),
    ];
    let (mut f, mut to_alice, _) = bare_picker_kit_with(more, prefabs, |content| {
        content.abilities = std::mem::take(&mut content.abilities).with_class_worn("bard", [T]);
    });
    let alice = SessionId(1);
    f.host
        .purchase_class(&mut f.store, alice, "knight")
        .unwrap();
    drain(&mut to_alice);
    let back = f.host.switch_class(&mut f.store, alice, 16).unwrap();
    let told = with_own(&back, drain(&mut to_alice));
    let instance = f.host.registry().instance(f.hub).unwrap();
    let held = |path: &str| {
        let on = instance.effects().on(libretrv_world::EntityId(41));
        on.map(|effect| (effect.prefab.clone(), effect.id))
            .find(|(prefab, _)| *prefab == prefab_key(path))
            .unwrap()
            .1
    };
    let (stance, stats) = (held(T), held(S));
    let added = |map| map_patches(&told, 41, map).0.into_iter().map(|(id, ..)| id);
    let added: Vec<u64> = added(0).chain(added(1)).collect();
    assert_eq!(added, [stance.0], "T told, S not");
    let sources = deltas(&told, 41, 0x0E).into_iter().flat_map(|body| {
        let view = ComponentView::parse_delta(0x0E, &body).unwrap();
        let entries = view.patch(0, 1).map(|patch| patch.entries);
        entries
            .unwrap_or_default()
            .into_iter()
            .map(|(_, change)| match change {
                Change::Replace(Val::Obj(entry)) => entry.get(0, 4).cloned(),
                _ => None,
            })
    });
    let source = Some(Val::I64(i64::try_from(stats.0).unwrap()));
    assert_eq!(sources.collect::<Vec<_>>(), [source.clone(), source]);
    let cooled = [(F, 4.0), (A, 4.0), (B, 20.0)].map(|(path, s)| (prefab_key(path), s));
    assert_eq!(cooldowns_started(&told, 41), cooled);
}

/// A swing plans every key a 0x278 names, and a base f9 cools its player's path.
#[test]
fn a_swing_plans_every_named_key_and_a_base_f9_cools_its_players_path() {
    use libretrv_content::tables::{
        EffectDetail, NAMED_MODE, PlayAnimation, TAGS_COMPONENT, TextKey, prefab_key,
    };
    const KEYS: &str = "abilities/zq/window_keys";
    const E: &str = "abilities/zq/window_pay";
    const DANCE: &str = "abilities/zq/dance";
    const KEY_CAST: &str = "abilities/zq/window";
    const DANCER: &str = "abilities/zq/dancer";
    let effect = |path: &str, component, duration, detail| {
        effect_prefab(path, vec![component], duration, detail)
    };
    let mut pay = effect(E, 0x1D2, 0.5, EffectDetail::Bare);
    pay.components.push(TAGS_COMPONENT);
    (pay.tags, pay.apply_cooldown) = (vec!["silentcooldown".to_owned()], 2.0);
    let key = TextKey {
        key: BARE_KEY.to_owned(),
        effect: prefab_key(E),
    };
    let play = PlayAnimation {
        mode: NAMED_MODE,
        state: "emote_dance".to_owned(),
    };
    let prefabs = vec![
        pay,
        effect(KEYS, 0x278, -1.0, EffectDetail::Keys(vec![key])),
        effect(DANCE, 0x2BA, -1.0, EffectDetail::Animation(play)),
    ];
    let more = vec![
        free_cast(KEY_CAST, Some(1), &[KEYS]),
        free_cast(DANCER, Some(2), &[DANCE]),
    ];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, prefabs);
    assert!(f.host.registry.content().abilities.engine_ready(DANCER));
    let (alice, mut client) = (SessionId(1), PickerClient::new(&f));
    let t0 = client.base;
    let plan = f.host.swing_plan(alice, BARE_SWORD.as_bytes(), t0).unwrap();
    assert_eq!(plan.variants[0].keys, [(0.3, BARE_KEY.to_owned())]);
    let (window, dancer) = (bar_id(&f, KEY_CAST), bar_id(&f, DANCER));
    client.begin(&mut f, window, 1, KEY_CAST);
    client.end(&mut f, 1);
    drain(&mut to_alice);
    let paid = prefab_key(E);
    let entry = protocol::CooldownEntry {
        path: &paid,
        duration: 2.0,
        vfx: "",
        sound: "",
        remaining: 2.0,
        charges: 0,
        max_charges: 1,
        no_reduction: false,
    };
    let silent = protocol::cooldowns_update(41, &[protocol::CooldownChange::Started(entry)], 1);
    let mut key = |f: &mut Fixture, ms| {
        let at = t0 + Duration::from_millis(ms);
        f.host.think(&mut f.store, at);
        f.host.text_key(&mut f.store, alice, BARE_KEY, at);
        let told = drain(&mut to_alice);
        let (added, _) = map_patches(&told, 41, 0);
        let paid = added.iter().filter(|(_, path, _)| *path == prefab_key(E));
        (paid.count(), told.contains(&silent))
    };
    assert_eq!(key(&mut f, 300), (1, true));
    assert_eq!(key(&mut f, 1_300), (0, false));
    assert_eq!(key(&mut f, 2_400), (1, true));
    // The dance: added, told, and ended at the next tick.
    drain(&mut to_bob);
    client.late = Duration::from_secs(3);
    client.begin(&mut f, dancer, 2, DANCER);
    let (added, _) = f1_changes(&drain(&mut to_bob), 41);
    let danced = added
        .iter()
        .find(|(_, path, ..)| *path == prefab_key(DANCE));
    let (danced, ..) = danced.expect("the dance told");
    f.host
        .think(&mut f.store, t0 + Duration::from_millis(3_100));
    let (_, removed) = f1_changes(&drain(&mut to_bob), 41);
    assert_eq!(removed, [*danced]);
}

/// A breath fires the tier its pool meets at its RPC and ends there.
#[test]
fn a_breath_fires_the_tier_its_pool_meets_at_its_rpc_and_ends_there() {
    use libretrv_content::tables::{
        AbilityUse, BREATH_USE, Breath, BreathTier, EffectDetail, FUEL_CHANGE_COMPONENT, FuelDef,
        FuelDefs, FuelMode, Prefab, UseKind, prefab_key,
    };
    use libretrv_entity::{UpdateView, Val, wires::TRANSFORM};
    use libretrv_world::abilities::Prediction;
    const BREATH: &str = "abilities/zq/breath";
    const CHARGE: &str = "abilities/zq/charge";
    const SHOT: &str = "abilities/zq/breath_shot";
    let tier = |need, shot: &str, speed| BreathTier {
        need,
        shot: shot.to_owned(),
        speed,
    };
    let breath = Breath {
        tiers: [(0, tier(0.0, "", 0.0)), (1, tier(3.0, SHOT, 60.0))].into(),
        bone: String::new(),
        health_cost: 0.0,
        fuel_type: 1,
        spend: -1.0,
    };
    let more = vec![
        AbilityUse {
            path: prefab_key(BREATH),
            components: vec![BREATH_USE],
            slot_type: Some(1),
            kind: UseKind::Breath(breath),
            ..AbilityUse::default()
        },
        free_cast(CHARGE, Some(2), &["zq/charge"]),
    ];
    let detail = EffectDetail::Fuel {
        kind: 1,
        amount: 1.0,
    };
    let prefabs = vec![
        effect_prefab("zq/charge", vec![FUEL_CHANGE_COMPONENT], f32::MIN, detail),
        Prefab {
            path: prefab_key(SHOT),
            ..wearing_bullet()
        },
    ];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit_with(more, prefabs, |c| {
        let dragonpower = FuelDef {
            max: 6.0,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: Vec::new(),
        };
        c.fuels = FuelDefs::from_defs([(1, dragonpower)]);
    });
    let mut client = PickerClient::new(&f);
    let (breath, charge) = (bar_id(&f, BREATH), bar_id(&f, CHARGE));
    let at = [f.spawn[0] + 4.0, f.spawn[1], f.spawn[2]];
    f.moved(1, at);
    f.moved(2, [at[0], at[1], at[2] - 11.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // The breath's bullets Alice is told of: each's draw, place and velocity.
    let fired = |told: &[RawMessage]| {
        let spawns = told
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        let spawns = spawns.filter(|spawn| spawn.asset_path.as_deref() == Some(SHOT));
        let fired = spawns.map(|spawn| {
            let view = UpdateView::parse(&spawn.entity).unwrap();
            let transform = view.component(TRANSFORM).unwrap();
            let (place, velocity) = (transform.field(0), transform.field(1));
            (spawn.unknown_7, place, velocity)
        });
        fired.collect::<Vec<_>>()
    };
    let fill = |f: &mut Fixture, client: &mut PickerClient, counters: std::ops::Range<i64>| {
        for counter in counters {
            client.begin(f, charge, counter, CHARGE);
            client.end(f, counter);
        }
    };
    let press = |f: &mut Fixture, client: &mut PickerClient, counter, origin| {
        client.begin(f, breath, counter, BREATH);
        let fire = [Param::Vec3f(origin), Param::Vec3f([0.0, 0.0, 1.0])];
        let on = net_event::BREATH_COMPONENT;
        client.rpc(f, "SetProjectileOriginAndFire", on, breath, counter, &fire);
    };
    let mut draws = Prediction::new(41);
    let ms = Duration::from_millis;
    let near = [at[0], at[1] + 1.5, at[2]];
    // Pool 0: nothing fired, spent or drawn, and the end told to Bob at the RPC alone.
    press(&mut f, &mut client, 1, near);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert!(fired(&told).is_empty() && fuel_told(&told).is_empty());
    assert!(seen.contains(&protocol::begin_interaction(41, breath as i64)));
    assert!(seen.contains(&protocol::end_interaction(41)));
    client.end(&mut f, 1);
    assert!(drain(&mut to_alice).is_empty() && drain(&mut to_bob).is_empty());
    // Pool 4: S along +z at 60 with the first draw, after the reset; its repeat fires nothing.
    fill(&mut f, &mut client, 10..14);
    drain(&mut to_alice);
    client.late = ms(1000);
    press(&mut f, &mut client, 2, near);
    let told = drain(&mut to_alice);
    let first = (
        Some(draws.next_u64() as i64),
        Some(Val::Floats(near.to_vec())),
        Some(Val::Floats(vec![0.0, 0.0, 60.0])),
    );
    assert_eq!(fired(&told), [first]);
    let reset = fuel_told(&told).last().map(|t| (t.0, t.1));
    assert_eq!(reset, Some((41, (1, 4.0, 0.0))));
    let spawn = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).is_ok();
    let changed = |m: &RawMessage| !fuel_told(std::slice::from_ref(m)).is_empty();
    assert!(told.iter().position(changed) < told.iter().position(spawn));
    let fire = [Param::Vec3f(near), Param::Vec3f([0.0, 0.0, 1.0])];
    let on = net_event::BREATH_COMPONENT;
    client.rpc(&mut f, "SetProjectileOriginAndFire", on, breath, 2, &fire);
    client.end(&mut f, 2);
    assert!(fired(&drain(&mut to_alice)).is_empty());
    // Pool 3, sent from 5 blocks off: S leaves from Alice's place.
    fill(&mut f, &mut client, 20..23);
    client.late = ms(2000);
    press(&mut f, &mut client, 3, [at[0] + 5.0, at[1], at[2]]);
    client.end(&mut f, 3);
    let place = fired(&drain(&mut to_alice))
        .pop()
        .and_then(|(_, place, _)| place);
    assert_eq!(place, Some(Val::Floats(at.to_vec())));
    // A Begin and End with no RPC fire nothing, and the use ends.
    drain(&mut to_bob);
    client.late = ms(3000);
    client.begin(&mut f, breath, 4, BREATH);
    client.end(&mut f, 4);
    assert!(fired(&drain(&mut to_alice)).is_empty());
    let seen = drain(&mut to_bob);
    let ends = seen.iter().filter(|m| **m == protocol::end_interaction(41));
    assert_eq!(ends.count(), 1);
    // An RPC ahead of its begin, which the queue drops, takes its draw and spend as it arrives:
    // the next press's S carries the draw after it.
    fill(&mut f, &mut client, 30..33);
    client.late = ms(4000);
    client.rpc(&mut f, "SetProjectileOriginAndFire", on, breath, 5, &fire);
    let spent = fuel_told(&drain(&mut to_alice)).last().map(|t| t.1);
    assert_eq!(spent, Some((1, 3.0, 0.0)));
    f.host.think(&mut f.store, client.base + client.late);
    fill(&mut f, &mut client, 40..43);
    client.late = ms(5000);
    press(&mut f, &mut client, 6, near);
    // The pool-3 press's draw, then the dropped RPC's.
    let _ = (draws.next_u64(), draws.next_u64());
    let draw = fired(&drain(&mut to_alice))
        .pop()
        .and_then(|(draw, ..)| draw);
    assert_eq!(draw, Some(draws.next_u64() as i64));
}

/// A multishot's one shot fires the row its pool meets, then spends it.
#[test]
fn a_multishots_one_shot_fires_the_row_its_pool_meets_then_spends_it() {
    use libretrv_content::tables::{
        AbilityUse, EffectDetail, FUEL_CHANGE_COMPONENT, FuelDef, FuelDefs, FuelMode,
        MULTISHOT_USE, Multishot, MultishotRow, Prefab, Shooter, UseKind, prefab_key,
    };
    use libretrv_entity::{UpdateView, Val, wires::TRANSFORM};
    use libretrv_world::abilities::Prediction;
    const MULTI: &str = "abilities/zq/multishot";
    const CHARGE: &str = "abilities/zq/charge";
    const SHOT: &str = "abilities/zq/multishot_bullet";
    let row = |spend, threshold, yaws: &[f32]| MultishotRow {
        spend,
        threshold,
        yaws: yaws.to_vec(),
    };
    let multishot = Multishot {
        shooter: Shooter {
            speed: 30.0,
            life: 1.0,
            bullets: vec![prefab_key(SHOT)],
            fuel_type: 9,
            cooldown: 0.5,
            ..Shooter::default()
        },
        rows: vec![
            row(0.0, 0.0, &[0.0]),
            row(1.0, 10.0, &[0.0, 3.0, -3.0]),
            row(5.0, 24.0, &[0.0, 9.0, -9.0, 18.0, -18.0, 27.0, -27.0]),
        ],
        unread: false,
    };
    let more = vec![
        AbilityUse {
            path: prefab_key(MULTI),
            components: vec![MULTISHOT_USE],
            slot_type: Some(1),
            kind: UseKind::Multishot(multishot),
            ..AbilityUse::default()
        },
        free_cast(CHARGE, Some(2), &["zq/charge"]),
    ];
    let fuel = EffectDetail::Fuel {
        kind: 9,
        amount: 12.0,
    };
    let charge = effect_prefab("zq/charge", vec![FUEL_CHANGE_COMPONENT], f32::MIN, fuel);
    let bullet = Prefab {
        path: prefab_key(SHOT),
        ..wearing_bullet()
    };
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit_with(more, vec![charge, bullet], |c| {
        let radiance = FuelDef {
            max: 50.0,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: Vec::new(),
        };
        c.fuels = FuelDefs::from_defs([(9, radiance)]);
    });
    let mut client = PickerClient::new(&f);
    let (multi, charge) = (bar_id(&f, MULTI), bar_id(&f, CHARGE));
    let at = [f.spawn[0] + 4.0, f.spawn[1], f.spawn[2]];
    f.moved(1, at);
    f.moved(2, [at[0], at[1], at[2] - 11.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // The multishot's bullets in `told`, in order: each's draw and heading off +z in degrees.
    let fired = |told: &[RawMessage]| {
        let spawns = told
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        let spawns = spawns.filter(|spawn| spawn.asset_path.as_deref() == Some(SHOT));
        let fired = spawns.map(|spawn| {
            let view = UpdateView::parse(&spawn.entity).unwrap();
            let Some(Val::Floats(velocity)) = view.component(TRANSFORM).unwrap().field(1) else {
                panic!("no velocity");
            };
            let heading = velocity[0].atan2(velocity[2]).to_degrees();
            (spawn.unknown_7, (heading * 10.0).round() / 10.0)
        });
        fired.collect::<Vec<_>>()
    };
    // Its bullets' spawns in `told`, whole.
    let spawns = |told: &[RawMessage]| -> Vec<RawMessage> {
        let shot = |m: &&RawMessage| {
            let spawn = wire::WorldSpawnEntity::from_raw(m).ok();
            spawn.is_some_and(|spawn| spawn.asset_path.as_deref() == Some(SHOT))
        };
        told.iter().filter(shot).cloned().collect()
    };
    let ms = Duration::from_millis;
    let near = [at[0], at[1] + 1.5, at[2]];
    let mut draws = Prediction::new(41);
    let mut to = (to_alice, to_bob);
    // After `charges` presses of the charge, a press of M at `late`: what each is told of it.
    let shoot =
        |f: &mut Fixture, client: &mut PickerClient, to: &mut (_, _), counter, charges, late| {
            client.late = ms(late);
            for n in 0..charges {
                client.begin(f, charge, 10 * counter + n, CHARGE);
                client.end(f, 10 * counter + n);
            }
            drain(&mut to.0);
            client.begin(f, multi, counter, MULTI);
            let aim = [Param::Vec3f(near), Param::Vec3f([0.0, 0.0, 1.0])];
            let on = net_event::MULTISHOT_COMPONENT;
            client.rpc(f, "SetProjectileOrigin", on, multi, counter, &aim);
            client.end(f, counter);
            let (told, seen) = (drain(&mut to.0), drain(&mut to.1));
            assert_eq!(spawns(&seen), spawns(&told));
            told
        };
    // The bullets of `yaws` with the next draws, in order.
    let mut volley = |yaws: &[f32]| -> Vec<_> {
        (yaws.iter())
            .map(|&yaw| (Some(draws.next_u64() as i64), yaw))
            .collect()
    };
    let spent = |told: &[RawMessage]| fuel_told(told).into_iter().map(|t| t.1).collect::<Vec<_>>();
    // Ticks every 40 ms from `from` to `to`, which run the queue and the cooldowns.
    let base = client.base;
    let pass = |f: &mut Fixture, from: u64, to: u64| {
        for at in (from..=to).step_by(40) {
            f.host.think(&mut f.store, base + ms(at));
        }
    };
    pass(&mut f, 0, 0);
    // Pool 0: one bullet, one draw, nothing told of the pool.
    let told = shoot(&mut f, &mut client, &mut to, 1, 0, 0);
    assert_eq!(fired(&told), volley(&[0.0]));
    assert!(spent(&told).is_empty());
    // Pool 12: three, in the row's order, then 12 to 11.
    pass(&mut f, 40, 1_000);
    let told = shoot(&mut f, &mut client, &mut to, 2, 1, 1_000);
    assert_eq!(fired(&told), volley(&[0.0, 3.0, -3.0]));
    assert_eq!(spent(&told), [(9, 12.0, 11.0)]);
    let spawn = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).is_ok();
    let changed = |m: &RawMessage| !fuel_told(std::slice::from_ref(m)).is_empty();
    assert!(told.iter().rposition(spawn) < told.iter().position(changed));
    // Pool 35: seven, then 35 to 30.
    pass(&mut f, 1_040, 2_000);
    let told = shoot(&mut f, &mut client, &mut to, 3, 2, 2_000);
    let seven = [0.0, 9.0, -9.0, 18.0, -18.0, 27.0, -27.0];
    assert_eq!(fired(&told), volley(&seven));
    assert_eq!(spent(&told), [(9, 35.0, 30.0)]);
    // 0.4 s on, within the cooldown: queued with its shot, which fires at the cooldown's end.
    let told = shoot(&mut f, &mut client, &mut to, 4, 0, 2_400);
    assert!(fired(&told).is_empty() && spent(&told).is_empty());
    pass(&mut f, 2_400, 2_600);
    let (told, seen) = (drain(&mut to.0), drain(&mut to.1));
    assert_eq!(fired(&told), volley(&seven));
    assert_eq!(spawns(&seen), spawns(&told));
    assert_eq!(spent(&told), [(9, 30.0, 25.0)]);
    assert!(told.iter().rposition(spawn) < told.iter().position(changed));
    // Within the next cooldown past its deadline: cancelled, nothing fired nor spent.
    let told = shoot(&mut f, &mut client, &mut to, 5, 0, 2_640);
    pass(&mut f, 2_640, 2_880);
    let told = [told, drain(&mut to.0)].concat();
    assert!(told.contains(&protocol::cancel_interaction(41, 5)));
    assert!(fired(&told).is_empty() && spent(&told).is_empty());
    // The pool is still 25, and the next shot draws after the cancelled one's seven.
    let _ = volley(&seven);
    pass(&mut f, 2_920, 4_000);
    let told = shoot(&mut f, &mut client, &mut to, 6, 0, 4_000);
    assert_eq!(fired(&told), volley(&seven));
    assert_eq!(spent(&told), [(9, 25.0, 20.0)]);
}

/// A polymorph tells its rig and set at its start and the class's at its end.
#[test]
fn a_polymorph_tells_its_rig_and_set_at_its_start_and_the_class_s_at_its_end() {
    use libretrv_content::tables::{
        ClassChannels, EffectDetail, POLYMORPH_COMPONENT, Polymorph, SLOT_SWAP_COMPONENT, SlotSwap,
    };
    use libretrv_entity::{ComponentView, Val};
    const AVATAR: &str = "abilities/zq/avatar";
    const BUFFED: &str = "abilities/zq/buffed_flame";
    const FORM: &str = "abilities/zq/avatar_form";
    const SWAP: &str = "abilities/zq/avatar_swap";
    const FORM_SET: &str = "zq_form.gsf";
    let effect = |path, component, detail| effect_prefab(path, vec![component], 15.0, detail);
    let form = Polymorph {
        animations: FORM_SET.to_owned(),
        skeleton: PET_SKELETON.to_owned(),
        costume: PET_SKELETON.to_owned(),
        hides: true,
        footsteps: 3,
        unread: false,
    };
    let swap = SlotSwap {
        plays: 19,
        picker: 17,
        ends_at_begin: false,
        ends_mid_use: true,
    };
    let prefabs = vec![
        effect(FORM, POLYMORPH_COMPONENT, EffectDetail::Polymorph(form)),
        effect(SWAP, SLOT_SWAP_COMPONENT, EffectDetail::SlotSwap(swap)),
    ];
    let (buffed, path) = zq_channel(BUFFED, Vec::new(), ten(), "zq_form");
    let more = vec![free_cast(AVATAR, Some(3), &[FORM, SWAP]), buffed];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit_with(more, prefabs, |c| {
        c.channels = ClassChannels::from_iter([((BUFFED.to_owned(), FORM_SET.to_owned()), path)])
            .with_set("bard", "zq_medium.gsf");
    });
    assert!(f.host.registry.content().abilities.engine_ready(AVATAR));
    let mut client = PickerClient::new(&f);
    let (picker, avatar) = (bar_id(&f, BARE_PICKER), bar_id(&f, AVATAR));
    let alice = f.host.members[&SessionId(1)].account;
    let at = [f.spawn[0] + 6.0, f.spawn[1], f.spawn[2]];
    f.moved(1, at);
    let (ahead, _) = f
        .host
        .spawn_objects(alice, mob("fae"), 1, ROLE)
        .unwrap()
        .entities[0];
    f.moved(2, [at[0], at[1], at[2] + 11.0]);
    f.host.face(SessionId(1), std::f32::consts::FRAC_PI_2);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // The one update of the look each side gets: its set, its rig's skeleton and parts, its steps.
    let look = |told: &[RawMessage]| {
        let of_alice = |message: &&RawMessage| {
            wire::WorldEntityUpdate::from_raw(message)
                .is_ok_and(|update| update.entity_or_container_id == 41)
        };
        let looks: Vec<_> = told
            .iter()
            .filter(of_alice)
            .map(update_components)
            .filter(|parts| parts.iter().any(|(wire, _)| *wire == 0x52))
            .collect();
        assert_eq!(looks.len(), 1, "one update of the look");
        let body = |wire| &looks[0].iter().find(|(own, _)| *own == wire).unwrap().1;
        let set = ComponentView::parse(0x52, body(0x52)).unwrap().field(0);
        let rig = ComponentView::parse(0x50, body(0x50)).unwrap();
        let Some(Val::Map(parts)) = rig.field(1) else {
            panic!("the rig's parts");
        };
        let blueprints = parts.into_iter().filter_map(|(_, part)| match part {
            Val::Obj(part) => part.get(0, 0).cloned(),
            _ => None,
        });
        let steps = ComponentView::parse_delta(0xb8, body(0xb8)).unwrap();
        let steps = steps.fields(0).contains(&0).then(|| steps.field(0));
        (set, rig.field(0), blueprints.collect::<Vec<_>>(), steps)
    };
    let str = |text: &str| Some(Val::Str(text.to_owned()));
    let plays = |slot: u8| vec![vec![(0x144, vec![0x1e, 0x00, slot * 2, 0x1e])]];
    let hides = |mask| [4, 5].map(|slot| protocol::slot_hide_update(41, slot, mask));
    let (ms, base) = (Duration::from_millis, client.base);
    client.begin(&mut f, avatar, 1, AVATAR);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    let wing = vec![Val::Str("C_P_zq_pet_wing".into())];
    let formed = (
        str(FORM_SET),
        str(PET_SKELETON),
        wing,
        Some(Some(Val::Int(3))),
    );
    assert_eq!(look(&seen), formed);
    assert_eq!(look(&told), formed);
    assert!(hides(2).iter().all(|hide| seen.contains(hide)));
    assert_eq!(bar_patches(&told), plays(19));
    // A press plays the channel at 19, posed on the form's set.
    client.late = ms(1000);
    client.begin(&mut f, picker, 2, BARE_PICKER);
    client.verify(&mut f, picker, 2, 19);
    f.host.think(&mut f.store, base + ms(1110));
    let health = |told: &[RawMessage]| {
        told.iter()
            .filter_map(set_health)
            .any(|(id, _)| id == ahead)
    };
    assert!(
        health(&drain(&mut to_alice)),
        "a tick posed on the form's set"
    );
    drain(&mut to_bob);
    // At 15 s, mid-hold.
    f.host.think(&mut f.store, base + ms(15_100));
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    let (set, skeleton, parts, steps) = look(&seen);
    let class = (str("zq_medium.gsf"), str("zq_medium.skeleton.gr2"));
    assert_eq!((set, skeleton), class);
    assert!(
        parts.contains(&Val::Str("C_P_zq_torso".into())),
        "{parts:?}"
    );
    assert_eq!(steps, Some(Some(Val::Int(1))));
    assert!(hides(0).iter().all(|hide| seen.contains(hide)));
    assert_eq!(bar_patches(&told), plays(18));
    let cancel = protocol::cancel_interaction(41, 2);
    assert_eq!(seen.iter().filter(|m| **m == cancel).count(), 1);
    assert!(!seen.contains(&protocol::end_interaction(41)));
    // A switch in the form: its own update, the rig in it once.
    client.late = ms(20_000);
    client.begin(&mut f, avatar, 3, AVATAR);
    drain(&mut to_bob);
    f.host
        .purchase_class(&mut f.store, SessionId(1), "knight")
        .unwrap();
    f.host.think(&mut f.store, base + ms(21_000));
    let seen = drain(&mut to_bob);
    assert_eq!(deltas(&seen, 41, 0x50).len(), 1, "no second rig");
    assert_eq!(deltas(&seen, 41, 0xb8).len(), 1);
}

/// A form's start tells 0x178 whole with the skin's body for its costume key, as the start dresses
/// the player again (FACT `FUN_1407293d0`, `FUN_140729120`, `FUN_14077dc40`, `FUN_14073ee90`), and
/// its end the class's: the Lunar Lancer's transform body on the class's rig with its small head,
/// the Dracolyte's dragon (f15 empty, its skeleton the key) on the dragon's rig.
#[test]
fn a_dracolyte_form_sends_its_body_in_0x178_and_its_end_restores_the_class_body() {
    use libretrv_content::tables::{EffectDetail, POLYMORPH_COMPONENT, Polymorph};
    use libretrv_entity::{Change, ComponentView, Val};
    // The Lunar Lancer's huge head: a form dressed with another body keeps the class's rig and
    // draws the head at that body's scale, with 0x178.
    let (moon, dragon) = ("abilities/zq/moonform", "abilities/zq/dragonform");
    let form = |path: &str, skeleton: &str, costume: &str| {
        let form = EffectDetail::Polymorph(Polymorph {
            animations: "zq_form.gsf".to_owned(),
            skeleton: skeleton.to_owned(),
            costume: costume.to_owned(),
            ..Polymorph::default()
        });
        effect_prefab(
            &format!("{path}_effect"),
            vec![POLYMORPH_COMPONENT],
            2.0,
            form,
        )
    };
    let cast = |path: &str, slot| free_cast(path, Some(slot), &[&format!("{path}_effect")]);
    let prefabs = vec![
        form(moon, "zq_medium.skeleton.gr2", TRANSFORM_SKELETON),
        form(dragon, PET_SKELETON, PET_SKELETON),
    ];
    let more = vec![cast(moon, 3), cast(dragon, 2)];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit_with(more, prefabs, |_| {});
    let mut client = PickerClient::new(&f);
    let (ms, base) = (Duration::from_millis, client.base);
    let (moon_id, dragon_id) = (bar_id(&f, moon), bar_id(&f, dragon));
    drain(&mut to_alice);
    drain(&mut to_bob);
    // Whether the rig's change sets a skeleton, each part's blueprint and scale it puts in, and
    // 0x178's parts' blueprints and head scale.
    let look = |told: &[RawMessage]| {
        let rigs = deltas(told, 41, 0x50);
        assert_eq!(rigs.len(), 1, "one rig change");
        let rig = ComponentView::parse_delta(0x50, &rigs[0]).unwrap();
        let parts = rig.patch(0, 1).into_iter().flat_map(|patch| patch.entries);
        let parts = parts.filter_map(|(_, change)| match change {
            Change::Replace(Val::Obj(part)) => {
                Some((part.get(0, 0)?.clone(), part.get(0, 3).cloned()))
            }
            _ => None,
        });
        let body = deltas(told, 41, 0x178).first().map(|body| {
            let body = ComponentView::parse(0x178, body).unwrap();
            let Some(Val::List(parts)) = body.field(1) else {
                panic!("0x178's parts");
            };
            let parts = parts.into_iter().filter_map(|part| match part {
                Val::Obj(part) => part.get(0, 0).cloned(),
                _ => None,
            });
            (parts.collect::<Vec<_>>(), body.field(2))
        });
        (rig.fields(0).contains(&0), parts.collect::<Vec<_>>(), body)
    };
    let str = |text: &str| Val::Str(text.to_owned());
    let (head, torso) = (str(TRANSFORM_HEAD), str("C_P_zq_transform_torso"));
    client.begin(&mut f, moon_id, 1, moon);
    for told in [drain(&mut to_alice), drain(&mut to_bob)] {
        let (skeleton, parts, body) = look(&told);
        assert!(!skeleton, "the class's rig kept");
        // The torso's 1 is the part's default, left out.
        let drawn = [(head.clone(), Some(Val::F32(0.25))), (torso.clone(), None)];
        assert!(drawn.iter().all(|part| parts.contains(part)), "{parts:?}");
        let transform = vec![head.clone(), torso.clone()];
        assert_eq!(body, Some((transform, Some(Val::F32(0.25)))));
    }
    f.host.think(&mut f.store, base + ms(2_200));
    let (_, parts, body) = look(&drain(&mut to_bob));
    assert!(parts.iter().any(|(part, _)| *part == str("C_P_zq_torso")));
    let (parts, scale) = body.expect("the class's 0x178");
    assert!(parts.contains(&str("C_P_zq_torso")) && scale == Some(Val::F32(0.5)));
    drain(&mut to_alice);
    // The dragon's: its rig, and 0x178 its body, the pet's wing at the default head scale; at
    // its end the class's again.
    client.late = ms(3_000);
    client.begin(&mut f, dragon_id, 2, dragon);
    for told in [drain(&mut to_alice), drain(&mut to_bob)] {
        let (skeleton, _, body) = look(&told);
        assert!(skeleton, "the dragon's rig");
        let wing = vec![str("C_P_zq_pet_wing")];
        assert_eq!(body, Some((wing, Some(Val::F32(1.0)))));
    }
    f.host.think(&mut f.store, base + ms(5_200));
    let (skeleton, _, body) = look(&drain(&mut to_bob));
    let (parts, scale) = body.expect("the class's 0x178");
    assert!(skeleton && parts.contains(&str("C_P_zq_torso")) && scale == Some(Val::F32(0.5)));
}

/// The ids of the items on the bar of player 41, in slot order, as a newcomer sees them.
fn shown_bar(f: &mut Fixture) -> Vec<u64> {
    use libretrv_entity::{EntityView, Val};
    let carol = f.account("Carol");
    let (_, direct) = f.join(3, carol, 43);
    let shown =
        |m: &&RawMessage| reading::parse_player_full_data(m).is_some_and(|p| p.entity == 41);
    let blob = shown_blob(direct.iter().find(shown).unwrap());
    let entity = EntityView::parse(&blob).unwrap();
    let Some(Val::List(slots)) = entity.component(0x194).unwrap().field(0) else {
        panic!("the bar");
    };
    let id = |slot: &Val| match slot {
        Val::Obj(slot) => match slot.get(0, 0) {
            Some(Val::Prefab { id, .. }) => u64::try_from(*id).ok(),
            _ => None,
        },
        _ => None,
    };
    slots.iter().filter_map(id).collect()
}

/// What `messages` tell the player of entity 41 of its Patron, in order: its own 0x00 f26, whether
/// its 0xA6 f8 holds the Patron's entitlement, and the level of each `HandlePatronLevelChange`.
fn patron_told(messages: &[RawMessage]) -> Vec<(&'static str, i64)> {
    use libretrv_entity::{UpdateView, Val};

    let key = protocol::entitlement_key("TROVE_PATRON");
    let mut told = Vec::new();
    for message in messages {
        if let Ok(event) = wire::WorldNetEvent::from_raw(message) {
            let params = net_event::parse_params(&event.params.bytes).unwrap();
            if let ("HandlePatronLevelChange", [Param::Int(level)]) =
                (event.event_name.as_str(), &params[..])
            {
                told.push(("level", *level));
            }
            continue;
        }
        let own = message.type_id == wire::WorldEntityUpdate::TYPE_ID
            && message.field(0).and_then(|f| f.value.as_int()) == Some(41);
        let run = message.field(1).and_then(|f| f.value.as_bytes());
        let Some(run) = run.filter(|_| own) else {
            continue;
        };
        let view = UpdateView::parse(run).unwrap();
        if let Some(Val::Int(level)) = view.component(0x00).and_then(|own| own.get(1, 26)) {
            told.push(("f26", level));
        }
        if let Some(Val::Obj(set)) = view.component(0xa6).and_then(|store| store.get(0, 8)) {
            let Some(Val::Map(held)) = set.get(0, 0) else {
                panic!("{set:?}");
            };
            told.push(("held", i64::from(held.iter().any(|(hash, _)| *hash == key))));
        }
    }
    told
}

/// A bought Patron shows at once and ends with its days.
#[test]
fn a_bought_patron_shows_at_once_and_ends_with_its_days() {
    use crate::world::content::{Catalog, Cost, PlayerBuilder, StoreData};
    use crate::world::shop::{self, Bought};
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_store::Currency;

    const PASS: &[u8] = b"TROVE_PATRON_30_V2";
    // An item, so that the catalogue sells data/store.yaml's rows beside the class page.
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![ItemDef::new("item/zq_ore")]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let players = PlayerBuilder::synthetic();
    let content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog.clone()));
    let start = Instant::now();
    f.host.registry.set_wall_clock(start, 1_793_793_600_000);
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let mut wallets = f.store.wallets();
    let granted = wallets.grant(admin, alice, Currency::Credits, 1675);
    granted.unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);

    let pass = catalog
        .resolve(PASS, &catalog.deals().view(None, 0))
        .unwrap();
    let (currency, paid) = pass.cost(b"TWC").unwrap();
    let cost = Cost::Paid(SessionId(1), currency, paid);
    let given = f.host.grant_product(&mut f.store, alice, pass, cost);
    let given = given.unwrap();
    let (update, settled) = (given.update, given.settled);
    let bought = Bought::Paid {
        paid,
        update,
        settled,
    };
    let frames = shop::purchase_frames(41, PASS, b"TWC", &bought);
    let purchased = names(&frames[0]).remove(0);
    assert_eq!((purchased.as_str(), paid), ("HandlePurchaseUpdate", 1675));
    let began = [("f26", 1), ("held", 1), ("level", 1)];
    assert_eq!(patron_told(&drain(&mut to_alice)), began);

    let day = Duration::from_secs(86_400);
    f.host.think(&mut f.store, start + day * 29);
    assert_eq!(patron_told(&drain(&mut to_alice)), []);
    f.host.think(&mut f.store, start + day * 31);
    let ended = [("f26", 0), ("held", 0), ("level", 0)];
    assert_eq!(patron_told(&drain(&mut to_alice)), ended);
}

/// A Patron's kill gives the row's ExperienceBoost.
#[test]
fn a_patrons_kill_gives_the_rows_experience_boost() {
    use crate::world::content::{Catalog, Cost, PlayerBuilder, StoreData};
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_entity::{Change, UpdateView, Val};

    // An item, so that the catalogue holds data/store.yaml's rows beside the class page; and a
    // made-up base ExperienceBoost, as a base stats file may hold.
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![ItemDef::new("item/zq_ore")]));
    let mut base = BaseStats::of(Data::builtin());
    base.0[libretrv_world::stats::EXPERIENCE_BOOST] = 40.0;
    let players = PlayerBuilder::synthetic().with_stats(base);
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let content = f.host.registry().content();
    let data = StoreData::builtin();
    let catalog = Catalog::load(classes, data, content, &PlayerBuilder::synthetic()).unwrap();
    f.host.set_catalog(Arc::new(catalog.clone()));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let pass = catalog.product("TROVE_PATRON_30").unwrap();
    let admin = Cost::Admin(Actor::Admin { uid: 1, pid: 1 });
    f.host
        .grant_product(&mut f.store, alice, pass, admin)
        .unwrap();
    drain(&mut to_bob);
    // Her own 0x0E's new modifiers: (stat, operation, amount).
    let mut added = Vec::new();
    for message in drain(&mut to_alice) {
        let own = message.type_id == wire::WorldEntityUpdate::TYPE_ID
            && message.field(0).and_then(|f| f.value.as_int()) == Some(41);
        let run = message.field(1).and_then(|f| f.value.as_bytes());
        let Some(view) = run
            .filter(|_| own)
            .map(|run| UpdateView::parse(run).unwrap())
        else {
            continue;
        };
        if let Some(stats) = view.component(0x0E) {
            for (_, change) in stats.patch(0, 1).map(|p| p.entries).unwrap_or_default() {
                let Change::Replace(Val::Obj(modifier)) = change else {
                    continue;
                };
                let (Some(Val::Int(stat)), Some(Val::Int(op)), Some(Val::F32(amount))) =
                    (modifier.get(0, 0), modifier.get(0, 1), modifier.get(0, 2))
                else {
                    continue;
                };
                added.push((*stat, *op, *amount));
            }
        }
    }
    assert!(
        added.contains(&(13, libretrv_world::stats::op::MULTIPLY, 2.0)),
        "{added:?}"
    );

    // Each kills a fae of its own with abilities: the experience of its kill.
    let mut kill = |session: u64, account, to: &mut OutboxReader| -> i64 {
        let mob = fae_beside(&mut f, account);
        f.moved(session, [mob[0] - 1.0, mob[1], mob[2]]);
        drain(to);
        for _ in 0..10 {
            let strike = Strike::Ability;
            f.host.strike(
                &mut f.store,
                SessionId(session),
                strike,
                None,
                Instant::now(),
            );
            for message in drain(to) {
                let Ok(event) = wire::WorldNetEvent::from_raw(&message) else {
                    continue;
                };
                let params = net_event::parse_params(&event.params.bytes).unwrap();
                if let ("GrantExperience", [Param::Int(amount)]) =
                    (event.event_name.as_str(), &params[..])
                {
                    return *amount;
                }
            }
        }
        panic!("no kill within ten abilities");
    };
    let patron = kill(1, alice, &mut to_alice);
    let plain = kill(2, bob, &mut to_bob);
    let factor = 1.0 + f64::from(data.patron.stats["add"]["ExperienceBoost"]) / 100.0;
    let boosted = (plain as f64 * factor).round() as i64;
    assert!(plain > 0);
    assert_eq!(patron, boosted);
}

/// The ids of the Deals tab's book in `frame`, and the ids and seconds left of its expirations.
fn deals_told(frame: &[RawMessage]) -> (Vec<String>, Vec<String>, Vec<f32>) {
    use libretrv_content::binfab::{self, Value};

    assert_eq!(
        names(frame),
        ["HandleDealsExpirations", "HandleProductBookResponse"]
    );
    let blobs = frame.iter().map(|message| {
        let event = wire::WorldNetEvent::from_raw(message).unwrap();
        let params = net_event::parse_params(&event.params.bytes).unwrap();
        let [Param::Text(blob)] = params.as_slice() else {
            panic!("{params:?}");
        };
        blob.expose().clone()
    });
    let [expirations, book] = <[Vec<u8>; 2]>::try_from(blobs.collect::<Vec<_>>()).unwrap();
    let (expirations, book) = (
        binfab::parse_sections(&expirations),
        binfab::parse_sections(&book),
    );
    let (expirations, book) = (expirations.root().unwrap(), book.root().unwrap());
    let products = book.items(1).unwrap().iter().filter_map(Value::as_object);
    let ids = expirations
        .items(0)
        .unwrap()
        .iter()
        .filter_map(Value::as_str);
    let seconds = expirations.items(1).unwrap().iter();
    (
        products
            .map(|product| product.str(0).unwrap().to_owned())
            .collect(),
        ids.map(str::to_owned).collect(),
        seconds.map(|left| left.as_f32().unwrap()).collect(),
    )
}

/// Deals count down above zero, and a bought weekly deal leaves the list until the week turns.
#[test]
fn deals_count_down_above_zero_and_a_bought_deal_leaves_the_list() {
    use crate::world::content::{Catalog, PlayerBuilder, PurchaseRefusal, StoreData};
    use crate::world::shop::Bought;
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_store::Currency;

    // Made-up deals that give credits, so that the placeholder's content sells them: a pack, a
    // once deal, two daily deals and one deal of each other group with turns, the week's ending a
    // day after the clock, the flash turn's 95 hours after.
    const STORE: &str = r#"
class_page: {credits: 500, cubits: 5000, order: reversed, src: made up}
boxes: []
products:
  - {tab: DAILY_DEALS, id: ZQ_PACK, gives_credits: 1, credits: 9, src: made up}
  - {tab: DAILY_DEALS, id: ZQ_ONCE, deal: once, gives_credits: 1, credits: 0, src: made up}
  - {tab: DAILY_DEALS, id: ZQ_FLASH, deal: flash, gives_credits: 1, credits: 9, src: made up}
  - {tab: DAILY_DEALS, id: ZQ_DAILY_EVEN, deal: daily, gives_credits: 1, credits: 9, src: made up}
  - {tab: DAILY_DEALS, id: ZQ_DAILY_ODD, deal: daily, gives_credits: 1, credits: 9, src: made up}
  - {tab: DAILY_DEALS, id: ZQ_WEEKLY, deal: weekly, gives_credits: 1, credits: 9, src: made up}
collectables: {tab: STYLE, tables: {}, observed: {}}
new: []
deals:
  weekly: {from: "2030-01-07T11:00:00Z", every: 168, src: made up}
  flash: {key: zqFlash, from: "2030-01-13T10:00:00Z", every: 96, live: 4, src: made up}
  daily: {key: zqDaily, every: 24, live: 4, src: made up}
  progression: zqProgression
  src: made up
"#;
    const CLOCK_MS: i64 = 1_894_532_400_000; // 2030-01-13T11:00:00Z
    const NO_END: f32 = f32::MAX;
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![ItemDef::new("item/zq_ore")]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let data = StoreData::parse(STORE).unwrap();
    let content = f.host.registry().content();
    let catalog = Catalog::load(classes, &data, content, &PlayerBuilder::synthetic()).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let start = Instant::now();
    f.host.registry.set_wall_clock(start, CLOCK_MS);
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let granted = f
        .store
        .wallets()
        .grant(admin, alice, Currency::Credits, 100);
    granted.unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let hours = |n: u64| start + Duration::from_secs(n * 3600);
    let keys = ["zqDaily", "zqFlash", "zqProgression"];
    let tab = |f: &mut Fixture, at| {
        let (book, ids, seconds) =
            deals_told(&f.host.deals(&mut f.store, SessionId(1), at).unwrap());
        assert_eq!(ids, [&book[..], &keys.map(str::to_owned)].concat());
        assert!(seconds.iter().all(|left| *left > 0.0), "{seconds:?}");
        (book, seconds)
    };

    // The clock's day is the 21,927th from the epoch, an odd one.
    let (book, seconds) = tab(&mut f, start);
    assert_eq!(
        book,
        [
            "ZQ_PACK",
            "ZQ_ONCE",
            "ZQ_FLASH",
            "ZQ_DAILY_ODD",
            "ZQ_WEEKLY"
        ]
    );
    let day = 86_400.0;
    let listed = [NO_END, NO_END, 3.0 * 3600.0, 4.0 * 3600.0, day];
    assert_eq!(
        seconds,
        [&listed[..], &[day, 95.0 * 3600.0, NO_END]].concat()
    );

    let bought = f
        .host
        .buy(&mut f.store, SessionId(1), (b"ZQ_WEEKLY", b"TWC"), start);
    let (_, Bought::Paid { paid, .. }) = bought.unwrap() else {
        panic!("not paid");
    };
    assert_eq!(paid, 9);
    let again = f
        .host
        .buy(&mut f.store, SessionId(1), (b"ZQ_WEEKLY", b"TWC"), start);
    assert_eq!(again.err(), Some(PurchaseRefusal::ProductNotFound));
    let (book, _) = tab(&mut f, start);
    assert_eq!(book, ["ZQ_PACK", "ZQ_ONCE", "ZQ_FLASH", "ZQ_DAILY_ODD"]);

    // At the exact end of the week's and the day's turns, both rolled: the weekly deal is back,
    // and the next day's daily deal is the other.
    let (book, seconds) = tab(&mut f, hours(24));
    assert_eq!(book, ["ZQ_PACK", "ZQ_ONCE", "ZQ_DAILY_EVEN", "ZQ_WEEKLY"]);
    let listed = [NO_END, NO_END, 4.0 * 3600.0, 7.0 * day];
    assert_eq!(
        seconds,
        [&listed[..], &[day, 71.0 * 3600.0, NO_END]].concat()
    );
    // At the exact end of the flash turn: the next one's flash deal, live for its four hours.
    let (book, seconds) = tab(&mut f, hours(95));
    assert_eq!(
        book,
        [
            "ZQ_PACK",
            "ZQ_ONCE",
            "ZQ_FLASH",
            "ZQ_DAILY_ODD",
            "ZQ_WEEKLY"
        ]
    );
    let listed = [NO_END, NO_END, 4.0 * 3600.0, 4.0 * 3600.0, 97.0 * 3600.0];
    assert_eq!(
        seconds,
        [&listed[..], &[day, 96.0 * 3600.0, NO_END]].concat()
    );
}

/// A sale lowers the price shown and paid until it ends.
#[test]
fn a_sale_lowers_the_price_shown_and_paid_until_it_ends() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::shop::{self, Bought, Request};
    use libretrv_content::binfab::{self, Value};
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_store::Currency;

    const STORE: &str = r#"
class_page: {credits: 500, cubits: 5000, order: reversed, src: made up}
boxes: []
products:
  - {tab: MORE, id: ZQ_SALE, gives_credits: 1, credits: 2500, cubits: 9000, src: made up}
  - {tab: MORE, id: ZQ_LATER, gives_credits: 1, credits: 9, from: "2030-01-13T12:00:00Z", src: made up}
collectables: {tab: STYLE, tables: {}, observed: {}}
new: []
"#;
    const FILE: &str = r#"
sales:
  - {products: [ZQ_SALE], percent: 30, from: "2030-01-13T10:00:00Z", until: "2030-01-13T12:00:00Z", src: made up}
"#;
    const CLOCK_MS: i64 = 1_894_532_400_000; // 2030-01-13T11:00:00Z
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![ItemDef::new("item/zq_ore")]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let data = StoreData::parse(STORE).unwrap().with_file(FILE).unwrap();
    let content = f.host.registry().content();
    let catalog = Catalog::load(classes, &data, content, &PlayerBuilder::synthetic()).unwrap();
    let catalog = Arc::new(catalog);
    f.host.set_catalog(Arc::clone(&catalog));
    let start = Instant::now();
    f.host.registry.set_wall_clock(start, CLOCK_MS);
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let granted = f
        .store
        .wallets()
        .grant(admin, alice, Currency::Credits, 2500);
    granted.unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, start);
    drain(&mut to_alice);
    // The More tab as its player is answered at `at`: each product's id and prices, (currency,
    // amount, on sale).
    let more = |f: &Fixture, at| {
        let list = Request::ProductList {
            category: bytes::Bytes::from_static(b"MORE"),
        };
        let answer = shop::answer(&list, &catalog, 41, alice, f.host.registry.wall_ms(at));
        let event = wire::WorldNetEvent::from_raw(&answer[0]).unwrap();
        let params = net_event::parse_params(&event.params.bytes).unwrap();
        let [Param::Text(book)] = params.as_slice() else {
            panic!("{params:?}");
        };
        let book = binfab::parse_sections(book.expose());
        let products = book.root().unwrap().items(1).unwrap().iter();
        let products = products.filter_map(Value::as_object).map(|product| {
            let prices = product
                .items(9)
                .unwrap()
                .iter()
                .filter_map(Value::as_object);
            let prices = prices.map(|price| {
                let int = |field| price.get(field).and_then(Value::as_zigzag).unwrap();
                (price.str(0).unwrap().to_owned(), int(1), int(2) == 1)
            });
            (
                product.str(0).unwrap().to_owned(),
                prices.collect::<Vec<_>>(),
            )
        });
        products.collect::<Vec<_>>()
    };
    let on_sale = |credits, sale| {
        let prices = vec![
            ("TWC".to_owned(), credits, sale),
            ("TWP".to_owned(), 9000, false),
        ];
        ("ZQ_SALE".to_owned(), prices)
    };

    assert_eq!(more(&f, start), [on_sale(1750, true)]);
    let bought = f
        .host
        .buy(&mut f.store, SessionId(1), (b"ZQ_SALE", b"TWC"), start);
    let (_, Bought::Paid { paid, .. }) = bought.unwrap() else {
        panic!("not paid");
    };
    assert_eq!(paid, 1750);
    // The product gives a credit.
    let wallet = f.store.wallets().get(alice).unwrap();
    assert_eq!(wallet.credits, 2500 - 1750 + 1);
    drain(&mut to_alice);

    let end = start + Duration::from_secs(3600);
    f.host.think(&mut f.store, end);
    let told = names(&drain(&mut to_alice));
    let scheduled = told
        .iter()
        .filter(|name| *name == "HandleMTXScheduledEvent");
    assert_eq!(scheduled.count(), 1, "{told:?}");
    let later = ("ZQ_LATER".to_owned(), vec![("TWC".to_owned(), 9, false)]);
    assert_eq!(more(&f, end), [on_sale(2500, false), later]);
}

/// The install's one-day ally book goes once its offline day has run.
#[test]
fn a_one_day_ally_book_goes_once_its_offline_day_has_run() {
    use crate::protocol::{container_wire, empty_slot};
    use libretrv_content::tables::{DECAY_COMPONENT, ItemCatalog, item_def};
    use libretrv_entity::{Change, ComponentView, Val};
    use libretrv_world::ItemStack;

    const BOOK: &str = "item/consumable/xp_10000_1day_ally_books";
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let root = std::path::PathBuf::from(root);
    if !root.join("manifest.txt").is_file() {
        eprintln!("no TRV install at {}: skipped", root.display());
        return;
    }
    let install = libretrv_content::Install::open(&root).expect("the install opens");
    let prefab = install.read(&format!("prefabs/{BOOK}.binfab")).unwrap();
    let book = item_def(BOOK, &prefab).unwrap();
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![book]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let start = Instant::now();
    f.host.registry.set_wall_clock(start, 1_793_793_600_000);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);

    let (starter, stacks) = (f.host.entry.starter_items(), [ItemStack::new(BOOK, 1)]);
    let registry = &mut f.host.registry;
    let before = registry.wall_ms(Instant::now());
    let given = registry.grant_items(&mut f.store, alice, &stacks, &starter);
    let after = registry.wall_ms(Instant::now());
    let given = given.unwrap();
    f.host.route(given.events, None);
    let change = &given.update.changes[0];
    let (wire, at) = (container_wire(change.container), change.slots[0].0 as u64);
    let told = deltas(&drain(&mut to_alice), 41, wire);
    let [body] = told.as_slice() else {
        panic!("{} deltas of the book's container", told.len());
    };
    let view = ComponentView::parse_delta(wire, body).unwrap();
    let entries = view.patch(0, 0).unwrap().entries;
    let [(slot, Change::Update(Val::Obj(filled)))] = entries.as_slice() else {
        panic!("{entries:?}");
    };
    assert_eq!(*slot, at);
    let Some(Val::Prefab { overrides, .. }) = filled.get(0, 0) else {
        panic!("not a prefab reference");
    };
    let decay = overrides.iter().find(|(wire, _)| *wire == DECAY_COMPONENT);
    let decay = ComponentView::parse_delta(DECAY_COMPONENT, &decay.unwrap().1).unwrap();
    let Some(Val::List(statuses)) = decay.get(0, 6) else {
        panic!("no statuses");
    };
    let [Val::Obj(status)] = statuses.as_slice() else {
        panic!("{statuses:?}");
    };
    assert_eq!(status.get(0, 0), Some(&Val::F32(0.0)));
    let Some(Val::I64(stamp)) = status.get(0, 1) else {
        panic!("{status:?}");
    };
    assert!((before..=after).contains(stamp), "{stamp}");
    assert_eq!(status.get(0, 2), Some(&Val::Int(0)));

    let (day, second) = (Duration::from_secs(86_400), Duration::from_secs(1));
    f.host.think(&mut f.store, start + day - second);
    assert!(deltas(&drain(&mut to_alice), 41, wire).is_empty());
    f.host.think(&mut f.store, start + day + second);
    let told = deltas(&drain(&mut to_alice), 41, wire);
    let [body] = told.as_slice() else {
        panic!("{} deltas of the book's container", told.len());
    };
    let view = ComponentView::parse_delta(wire, body).unwrap();
    let emptied = (at, Change::Update(empty_slot()));
    assert_eq!(view.patch(0, 0).unwrap().entries, [emptied]);
}

/// The install's Double Experience Potion doubles a kill's experience for an hour.
#[test]
fn a_double_experience_potion_doubles_a_kills_experience_for_an_hour() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::shop::Bought;
    use libretrv_content::tables::{ItemCatalog, Prefab, Prefabs, item_def};
    use libretrv_store::Currency;

    const POTION: &str = "item/consumable/xp_double";
    const BOOST: &str = "effects/effect_xp_boost";
    const PACK: &[u8] = b"TROVE_EXPERIENCE_POTION_5";
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let root = std::path::PathBuf::from(root);
    if !root.join("manifest.txt").is_file() {
        eprintln!("no TRV install at {}: skipped", root.display());
        return;
    }
    let install = libretrv_content::Install::open(&root).expect("the install opens");
    let read = |path: &str| install.read(&format!("prefabs/{path}.binfab")).unwrap();
    let potion = item_def(POTION, &read(POTION)).unwrap();
    let boost = Prefab::read(BOOST, &read(BOOST)).unwrap();
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([boost]));
    let content = content.with_items(ItemCatalog::from_items(vec![potion]));
    let content = Arc::new(content.with_prefabs(prefabs));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content);
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let granted = f
        .store
        .wallets()
        .grant(admin, alice, Currency::Credits, 1500);
    granted.unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    let buy = |f: &mut Fixture| {
        let at = Instant::now();
        f.host.buy(&mut f.store, SessionId(1), (PACK, b"TWC"), at)
    };
    let bought = buy(&mut f).unwrap().1;
    assert!(
        matches!(bought, Bought::Paid { paid: 750, .. }),
        "{bought:?}"
    );
    // The experience of a kill of a fae beside her.
    let kill = |f: &mut Fixture, to: &mut OutboxReader| -> i64 {
        let mob = fae_beside(f, alice);
        f.moved(1, [mob[0] - 1.0, mob[1], mob[2]]);
        drain(to);
        for _ in 0..10 {
            let (strike, now) = (Strike::Ability, Instant::now());
            f.host.strike(&mut f.store, SessionId(1), strike, None, now);
            for message in drain(to) {
                let Ok(event) = wire::WorldNetEvent::from_raw(&message) else {
                    continue;
                };
                let params = net_event::parse_params(&event.params.bytes).unwrap();
                if let ("GrantExperience", [Param::Int(amount)]) =
                    (event.event_name.as_str(), &params[..])
                {
                    return *amount;
                }
            }
        }
        panic!("no kill within ten abilities");
    };
    let plain = kill(&mut f, &mut to_alice);

    let held = |f: &Fixture| {
        f.host
            .registry
            .inventory(SessionId(1))
            .unwrap()
            .count_of(POTION)
    };
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let potion = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == POTION);
    let item = potion.unwrap().2.item.id.0 as i64;
    assert_eq!(held(&f), 5);
    drain(&mut to_alice);
    let used_at = Instant::now();
    f.host.use_box(&mut f.store, SessionId(1), item, 7);
    let own = drain(&mut to_alice);
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    assert_eq!(
        names(&own)[..3],
        ["ReceiveItemRPC", &update, "CooldownComplete"]
    );
    let reply = wire::WorldNetEvent::from_raw(&own[0]).unwrap();
    let params = net_event::parse_params(&reply.params.bytes).unwrap();
    let consumed = [
        Param::Int64(item),
        Param::text("OnConsumed"),
        Param::Int(398),
    ];
    assert_eq!(params[..3], consumed);
    assert_eq!(held(&f), 4);
    let (added, _) = f1_changes(&own, 41);
    let [(effect, path, ..)] = added.as_slice() else {
        panic!("{} effects added", added.len());
    };
    assert_eq!(path, BOOST);
    assert_eq!(kill(&mut f, &mut to_alice), plain * 2);

    // The refusal's reason, its answer's f3 (`shop::refusal`).
    let refused = buy(&mut f).unwrap_err();
    assert_eq!(refused as i64, 12, "{refused:?}");
    assert_eq!(held(&f), 4);

    let hour = Duration::from_secs(3600);
    drain(&mut to_alice);
    f.host
        .think(&mut f.store, used_at + hour - Duration::from_secs(1));
    assert!(f1_changes(&drain(&mut to_alice), 41).1.is_empty());
    f.host
        .think(&mut f.store, used_at + hour + Duration::from_secs(1));
    assert_eq!(f1_changes(&drain(&mut to_alice), 41).1, [*effect]);
}

/// A Lure used from the bag puts its bait on, with all its uses, a second replacing it, and the
/// bait stays through a world change of the same login; every player owns the Basic Fishing Pole,
/// which stands on the bar's slot 27; the store's MORE tab sells the Lure.
#[test]
fn a_lure_puts_its_bait_on_and_the_starter_pole_is_on_the_bar() {
    use crate::world::content::{
        COLLECTION_KINDS, Catalog, Equippable, PlayerBuilder, PlayerProfile, SYNTHETIC_MARK,
        StoreData,
    };
    use libretrv_content::tables::{
        BAIT_COMPONENT, Bait, Effect, EffectBase, EffectDetail, ItemCatalog, ItemDef, Prefab,
        Prefabs, Unlocks,
    };
    use libretrv_entity::{ComponentView, Val};

    const LURE: &str = "item/fishing/lure";
    const BAIT: &str = "effects/fishingbait/bait_default";
    const POLE: &str = "collections/fishing/basic_pole";
    const LOGIN: Duration = Duration::from_secs(1_800_000_000);
    // The install's Lure and its bait (FACT, 103-457): 7,200 s and 100 uses.
    let lure = ItemDef {
        category: "Items".into(),
        stackable: true,
        spawns: vec![BAIT.into()],
        ..ItemDef::new(LURE)
    };
    let base = EffectBase {
        world_check: true,
        duration: 7_200.0,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let bait = Prefab {
        path: BAIT.into(),
        kind: 0x36,
        components: vec![BAIT_COMPONENT, 0xD4],
        tags: vec!["fishingbait".into()],
        effect: Some(Effect {
            component: BAIT_COMPONENT,
            base,
            detail: EffectDetail::Other,
        }),
        ..Prefab::default()
    };
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([bait]));
    let items: Vec<ItemDef> = content.items.items.iter().cloned().chain([lure]).collect();
    let mut content = content
        .with_items(ItemCatalog::from_items(items))
        .with_prefabs(prefabs);
    let keys = Bait {
        seconds: 7_200.0,
        uses: 100,
        rarity: 0,
        trophy: 0,
        speed: 3,
    };
    content.fishing.baits.insert(BAIT.into(), keys);
    // The synthetic collectables, the Basic Fishing Pole among the poles.
    let collections = COLLECTION_KINDS.iter().map(|kind| {
        let pole = (kind.kind == 11).then(|| POLE.to_owned());
        let paths = (1..=2).map(|n| format!("{}/{SYNTHETIC_MARK}_{n}", kind.dir));
        let slot_type = Some(kind.slot_type);
        paths
            .chain(pole)
            .map(|path| Equippable { path, slot_type })
            .collect()
    });
    let players = PlayerBuilder::synthetic()
        .with_collections(collections.collect())
        .with_unlocks(&Unlocks::default());
    let new = PlayerProfile::new("Zq", 0, [0.0; 3]);
    let body = players.collections_body(&new).unwrap();
    let Some(Val::Obj(poles)) = ComponentView::parse(0x1bc, &body).unwrap().get(0, 12) else {
        panic!("0x1BC field 12 is an object");
    };
    assert_eq!(
        poles.get(0, 0),
        Some(&Val::List(vec![Val::Str(POLE.into())]))
    );
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    let alice = f.account("Alice");
    // A join of the login that began at `started`, as a client's carries it.
    let join = |f: &mut Fixture, started: Duration| {
        let (outbox, reader) = outbox();
        let join = Join {
            world: f.hub,
            session: SessionId(1),
            account: alice,
            entity: EntityId(41),
            outbox,
            map: None,
            seat: Seat::Client,
            embedded: (1..=f.host.entry.embedded_entities() as u64)
                .map(|n| 41_000 + n)
                .collect(),
            shown_name: None,
            clock: None,
            started: Some(std::time::SystemTime::UNIX_EPOCH + started),
        };
        let direct = f.host.join(&mut f.store, join).unwrap();
        f.host.client_loaded(SessionId(1));
        (reader, direct)
    };
    let (mut to_alice, _) = join(&mut f, LOGIN);
    assert_eq!(f.host.bar_slot_type(SessionId(1), POLE), Some(27));

    let stack = [libretrv_world::ItemStack::new(LURE, 2)];
    let granted = f
        .host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test");
    granted.unwrap();
    let held = |f: &Fixture| {
        f.host
            .registry
            .inventory(SessionId(1))
            .unwrap()
            .count_of(LURE)
    };
    let lure_id = |f: &Fixture| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        let lure = inventory
            .items()
            .find(|(.., slot)| slot.item.prefab == LURE);
        lure.unwrap().2.item.id.0 as i64
    };
    let uses_left = |f: &Fixture| {
        let bait = f.host.registry.held_bait(SessionId(1), Instant::now());
        bait.map(|bait| (bait.effect, bait.uses_left))
    };
    drain(&mut to_alice);
    let item = lure_id(&f);
    f.host.use_box(&mut f.store, SessionId(1), item, 7);
    let own = drain(&mut to_alice);
    assert_eq!(held(&f), 1);
    let (added, removed) = f1_changes(&own, 41);
    let [(first, path, ..)] = added.as_slice() else {
        panic!("{} effects added", added.len());
    };
    assert_eq!((path.as_str(), removed.len()), (BAIT, 0));
    assert_eq!(uses_left(&f), Some((BAIT.into(), 100)));

    let item = lure_id(&f);
    f.host.use_box(&mut f.store, SessionId(1), item, 8);
    let own = drain(&mut to_alice);
    assert_eq!(held(&f), 0);
    let (added, removed) = f1_changes(&own, 41);
    assert_eq!(
        (added.len(), removed),
        (1, vec![*first]),
        "replaced, not stacked"
    );
    assert_eq!(uses_left(&f), Some((BAIT.into(), 100)));

    // A world change keeps it; a new login does not.
    f.host.leave(&mut f.store, SessionId(1));
    let (_, direct) = join(&mut f, LOGIN);
    let (added, _) = f1_changes(&direct, 41);
    assert!(added.iter().any(|(_, path, ..)| path == BAIT), "put back");
    assert_eq!(uses_left(&f), Some((BAIT.into(), 100)));
    f.host.leave(&mut f.store, SessionId(1));
    join(&mut f, LOGIN + Duration::from_secs(60));
    assert_eq!(uses_left(&f), None, "a bait lasts until disconnect");

    // The store's MORE tab sells it for credits or cubits.
    let book = catalog.book(b"MORE", alice, 0);
    let doc = libretrv_content::binfab::parse_sections(&book);
    let products = doc.root().unwrap().items(1).unwrap();
    let mut listed = products.iter().filter_map(|product| product.as_object());
    let lure = listed.find(|product| product.str(0) == Some("ITEM_FISHING_LURE_1"));
    let lure = lure.expect("the MORE tab lists the Lure");
    let prices = lure.items(9).into_iter().flatten().filter_map(|price| {
        let price = price.as_object()?;
        Some((price.str(0)?, price.get(1)?.as_zigzag()?))
    });
    assert_eq!(prices.collect::<Vec<_>>(), [("TWC", 10), ("TWP", 100)]);
}

/// A Pureforged item used from the bag runs its slot's vault splitter for its player as it stands:
/// a knight at Brightforge gets `OnConsumed` and the update that takes the item and adds a Radiant
/// 3 melee weapon at loot.yaml's vault stars; an ice mage, whose class wears no melee weapon, gets
/// `OnBlocked (false, "")` and keeps it. A crafted box without 0x31C, whose recipe's field 19 is
/// that splitter, gives the knight the update alone and the ice mage the interaction's cancel.
#[test]
fn a_pureforged_item_gives_its_piece_or_is_blocked_and_kept() {
    use libretrv_content::tables::{
        ApplyEffects, CONSUMABLE_COMPONENT, ClassGear, Condition, DROP_COMPONENT, EffectDetail,
        Equip, Gear, IDENTITY_COMPONENT, ItemCatalog, ItemDef, PickupDrop, Prefab, Prefabs,
        ProfessionTier, Professions, Recipe, RecipeBook, RecipeItem, Requirements, item_rarity,
        item_type, profession, slot_type,
    };
    use libretrv_world::ItemData;

    const PUREFORGED: &str = "item/consumable/gearcrafting/vault/weapon_melee";
    const SWORD: &str = "equipment/zq_sword";
    const SPLITTER: &str = "effects/gearcrafting/vault/weapon_melee_chooser_splitter";
    const LEAF: &str = "effects/zq/vault/weapon_melee/knight/radiant_3";
    // A crafted gearcraft box without 0x31C, as a 0x10E weapon's: its recipe's field 19 is the
    // splitter.
    const BOX: &str = "item/zq_gearcraft_box";
    // The splitter passes at Brightforge, Gearcrafting's fourth tier, as the install's chooser of
    // that tier; its leaf is the knight's (0), a vault one, of Radiant 3.
    let needs = |conditions| {
        Some(Requirements {
            conditions,
            of_controller: false,
        })
    };
    let brightforge = Condition::Profession {
        profession: profession::GEARCRAFTING,
        low: 4.0,
        high: 4.0,
        mode: 2,
    };
    let apply = EffectDetail::Apply(ApplyEffects {
        effects: vec![LEAF.to_owned()],
        ..ApplyEffects::default()
    });
    let splitter = Prefab {
        requirements: needs(vec![brightforge]),
        ..effect_prefab(SPLITTER, vec![0x5C], f32::MIN, apply)
    };
    let drop = EffectDetail::Drop(PickupDrop {
        table: "gearcrafting_vault_weapon_melee_knight".into(),
        item_type: "LootTable_Weapon_Melee".into(),
        ..PickupDrop::default()
    });
    let leaf = Prefab {
        tags: vec!["item_lootbox_gearcrafting_vault_weapon_melee_radiant_3".into()],
        requirements: needs(vec![Condition::ActiveClass(vec![0])]),
        ..effect_prefab(LEAF, vec![DROP_COMPONENT], f32::MIN, drop)
    };
    let pureforged = ItemDef {
        category: "Items".into(),
        components: vec![IDENTITY_COMPONENT, CONSUMABLE_COMPONENT],
        ..ItemDef::new(PUREFORGED)
    };
    let crafted = ItemDef {
        category: "Items".into(),
        components: vec![IDENTITY_COMPONENT],
        ..ItemDef::new(BOX)
    };
    let sword = ItemDef {
        category: "Equipment".into(),
        name_key: "$prefabs_loot_zq_sword".into(),
        item_type: item_type::WEAPON_MELEE,
        equip: Some(Equip {
            slot_type: slot_type::WEAPON,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        ..ItemDef::new(SWORD)
    };
    let wears = |kind| ClassGear {
        item_types: vec![kind],
        ..ClassGear::default()
    };
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let prefabs = content.prefabs.iter().cloned().chain([splitter, leaf]);
    let prefabs = Prefabs::from_prefabs(prefabs);
    let mut content = content
        .with_items(ItemCatalog::from_items(vec![pureforged, crafted, sword]))
        .with_prefabs(prefabs)
        .with_class_gear(BTreeMap::from([
            ("knight".into(), wears(item_type::WEAPON_MELEE)),
            ("icemage".into(), wears(item_type::WEAPON_STAFF)),
        ]));
    // Gearcrafting's tiers at 0, 50, 100, 150 and 200 (FACT, the install's).
    let tier = |skill| ProfessionTier {
        skill,
        ..ProfessionTier::default()
    };
    let mut tiers = vec![Vec::new(); 7];
    tiers[profession::GEARCRAFTING as usize] = [0, 50, 100, 150, 200].map(tier).to_vec();
    content.professions = Professions::from_tiers(tiers);
    content.recipes = RecipeBook::from_recipes([Recipe {
        id: "recipe_zq_gearcraft".into(),
        results: vec![RecipeItem {
            prefab: BOX.into(),
            count: 1,
            ..RecipeItem::default()
        }],
        completion: vec![SPLITTER.into()],
        ..Recipe::default()
    }]);
    let stars = content.data.loot().gear.vault_stars;
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.switch_class(&mut f.store, SessionId(1), 0).unwrap();
    let skill = (profession::GEARCRAFTING, 150);
    let set = f
        .host
        .set_crafting_skill(&mut f.store, Actor::server(), alice, skill);
    assert!(set.unwrap());
    // The id of her item at `path`, one granted.
    let granted = |f: &mut Fixture, path: &str| -> i64 {
        let stack = [libretrv_world::ItemStack::new(path, 1)];
        f.host
            .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
            .unwrap();
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        let held = inventory
            .items()
            .find(|(.., slot)| slot.item.prefab == path);
        held.unwrap().2.item.id.0 as i64
    };
    let reply = |frame: &[RawMessage]| {
        let reply = wire::WorldNetEvent::from_raw(&frame[0]).unwrap();
        net_event::parse_params(&reply.params.bytes).unwrap()
    };

    let item = granted(&mut f, PUREFORGED);
    drain(&mut to_alice);
    f.host.use_box(&mut f.store, SessionId(1), item, 7);
    let own = drain(&mut to_alice);
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    assert_eq!(
        names(&own)[..3],
        ["ReceiveItemRPC", &update, "CooldownComplete"]
    );
    let consumed = [
        Param::Int64(item),
        Param::text("OnConsumed"),
        Param::Int(398),
    ];
    assert_eq!(reply(&own)[..3], consumed);
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(PUREFORGED), 0);
    let made = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == SWORD);
    let Some(ItemData::Gear(piece)) = made.map(|(.., slot)| &slot.item.data) else {
        panic!("no rolled sword");
    };
    assert_eq!((piece.rarity, piece.level), (item_rarity::RADIANT3, stars));
    // The crafted box without 0x31C: the update alone.
    let swords = |f: &Fixture| {
        f.host
            .registry
            .inventory(SessionId(1))
            .unwrap()
            .count_of(SWORD)
    };
    let item = granted(&mut f, BOX);
    drain(&mut to_alice);
    f.host.use_box(&mut f.store, SessionId(1), item, 9);
    let own = names(&drain(&mut to_alice));
    assert!(
        own.contains(&update) && !own.contains(&"ReceiveItemRPC".into()),
        "{own:?}"
    );
    assert_eq!(swords(&f), 2);

    f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    let item = granted(&mut f, PUREFORGED);
    drain(&mut to_alice);
    f.host.use_box(&mut f.store, SessionId(1), item, 8);
    let own = drain(&mut to_alice);
    assert_eq!(names(&own), ["ReceiveItemRPC"]);
    let mut payload = net_event::encode_params(&[Param::Uint(0), Param::text("")]);
    payload.push(0x00);
    let blocked = [
        Param::Int64(item),
        Param::text("OnBlocked"),
        Param::Int(398),
        Param::text(payload),
    ];
    assert_eq!(reply(&own), blocked);
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(PUREFORGED), 1);
    let item = granted(&mut f, BOX);
    drain(&mut to_alice);
    f.host.use_box(&mut f.store, SessionId(1), item, 10);
    assert_eq!(names(&drain(&mut to_alice)), ["CancelInteractionRPC"]);
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!((inventory.count_of(BOX), inventory.count_of(SWORD)), (1, 2));
}

/// An `OnFuelChanged`: its holder, (type, old, new) and field 4.
type FuelTold = (u64, (u64, f32, f32), Option<u32>);

/// Each `OnFuelChanged` of `frame`, in order.
fn fuel_told(frame: &[RawMessage]) -> Vec<FuelTold> {
    let mut told = Vec::new();
    for event in frame.iter().flat_map(wire::WorldNetEvent::from_raw) {
        let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
        if let ("OnFuelChanged", [Param::Uint(kind), Param::F32(old), Param::F32(new)]) =
            (event.event_name.as_str(), &params[..])
        {
            told.push((event.entity_id, (*kind, *old, *new), event.event_constant));
        }
    }
    told
}

/// A fuel pool tells everyone each change, in the goldens' form, and a newcomer its pools.
#[test]
fn a_fuel_pool_tells_everyone_each_change_and_a_newcomer_its_pools() {
    use libretrv_content::tables::{
        AbilityUses, EffectDetail, FUEL_CHANGE_COMPONENT, FuelDef, FuelDefs, FuelMode, Prefabs,
    };
    use libretrv_entity::{EntityView, Val};
    use libretrv_world::abilities::AbilityInput;
    use std::slice;
    // A new player's first two bar items cast a 0x20C {2, +1} and one {2, −1}.
    let bar = new_bar();
    let [(gain, gain_item), (loss, loss_item)] = [bar[0].clone(), bar[1].clone()];
    let fuel = |path, amount| {
        let fuel = EffectDetail::Fuel { kind: 2, amount };
        effect_prefab(path, vec![FUEL_CHANGE_COMPONENT], f32::MIN, fuel)
    };
    let cast = |path: &str, effect| free_cast(path, None, &[effect]);
    let mut content = (*tables::placeholder()).clone();
    let added = [fuel("zq/gain", 1.0), fuel("zq/loss", -1.0)];
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(added));
    let uses = [cast(&gain, "zq/gain"), cast(&loss, "zq/loss")];
    content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
    // Made-up definitions as the install's dragonpower, shuriken and flask.
    let def = |max, mode, rate, flag| FuelDef {
        max,
        mode,
        rate,
        flags: vec![flag],
    };
    let (keep, reset) = (FuelMode::Keep, FuelMode::Reset);
    let defs = [
        def(6.0, keep, 0.0, 1),
        def(3.0, reset, 10.0, 1),
        def(1e5, keep, 0.0, 2),
    ];
    content.fuels = FuelDefs::from_defs((1..).zip(defs));
    let (mut f, mut to_alice, mut to_bob, _) = two_players(synthetic(), None, content);
    let carol = f.account("Carol");
    // The frame of `frames` that tells of fuel.
    let fuel_frame = |frames: Vec<Vec<RawMessage>>| {
        let mut told = frames
            .into_iter()
            .filter(|frame| !fuel_told(frame).is_empty());
        told.next().expect("a frame tells of fuel")
    };
    // The 0x1CC delta after the one `OnFuelChanged` of that frame, which tells `change` of type 2.
    let told = |reader: &mut OutboxReader, change: (f32, f32)| -> Vec<u8> {
        let frame = fuel_frame(drain_frames(reader));
        assert_eq!(
            fuel_told(&frame),
            [(41, (2, change.0, change.1), Some(230))]
        );
        let event = frame
            .iter()
            .position(|m| !fuel_told(slice::from_ref(m)).is_empty());
        let [body] = &deltas(&frame[event.unwrap()..], 41, 0x1CC)[..] else {
            panic!("no pool entry after the event");
        };
        body.clone()
    };

    // Four gains, the last at the maximum, then a spend of one, each to both. The entry opens
    // with `ae01 ce01`, f1's second map, and is the goldens' 25 bytes with its amount or 20 with
    // its time alone (OBSERVED, their shuriken entries).
    let mut at = Instant::now();
    let changes = [(0.0, 1.0), (1.0, 2.0), (2.0, 3.0), (3.0, 3.0), (3.0, 2.0)];
    for (counter, (old, new)) in (1..).zip(changes) {
        let (item, path) = [(gain_item, &gain), (loss_item, &loss)][usize::from(counter > 4)];
        at += Duration::from_millis(100);
        push(&f, begin(item, counter, path), at);
        let path = path.clone();
        push(
            &f,
            libretrv_world::abilities::AbilityInput::End {
                counter,
                path,
                until: None,
            },
            at,
        );
        f.host.drain_inbox(&mut f.store, SessionId(1));
        for reader in [&mut to_alice, &mut to_bob] {
            let body = told(reader, (old, new));
            assert_eq!(body[..4], [0xae, 0x01, 0xce, 0x01]);
            assert_eq!(
                body.len(),
                [25, 20][usize::from(old == new)],
                "{old} to {new}"
            );
        }
    }

    // Carol, who comes now, is shown Alice's pool at 2 in her spawn.
    let (mut to_carol, direct) = f.join(3, carol, 43);
    let shown = direct
        .iter()
        .filter(|m| m.type_id == wire::WorldPlayerFullData::TYPE_ID);
    let blob = shown
        .map(shown_blob)
        .find(|blob| EntityView::parse(blob).unwrap().id() == 41);
    let alice_shown = EntityView::parse(blob.as_deref().unwrap()).unwrap();
    let Some(Val::Obj(pools)) = alice_shown.component(0x1CC).unwrap().field(1) else {
        panic!("no pools");
    };
    let Some(Val::Map(held)) = pools.get(0, 1) else {
        panic!("{pools:?}");
    };
    let [(2, Val::Obj(pool))] = &held[..] else {
        panic!("{held:?}");
    };
    assert_eq!(pool.get(0, 0), Some(&Val::F32(2.0)));
    assert!(matches!(pool.get(0, 1), Some(Val::F64(_))));
    drain(&mut to_carol);

    // Ten seconds after its last change it goes back to 0, for everyone.
    f.host
        .think(&mut f.store, at + Duration::from_millis(9_900));
    assert!(fuel_told(&drain(&mut to_bob)).is_empty());
    f.host
        .think(&mut f.store, at + Duration::from_millis(10_050));
    for reader in [&mut to_alice, &mut to_bob, &mut to_carol] {
        told(reader, (2.0, 0.0));
    }

    // A class switch tells, at 0, each type whose definition's f4 holds 1, then their entries
    // patched in place (op 2), each an empty object, in one frame (OBSERVED, the goldens' 63
    // switch frames).
    f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    let frame = fuel_frame(drain_frames(&mut to_bob));
    let switch = [(1, 0.0, 0.0), (2, 0.0, 0.0)].map(|change| (41, change, Some(230)));
    assert_eq!(fuel_told(&frame), switch);
    let entries = [
        0xae, 0x01, 0xce, 0x01, 0xae, 0x02, 0x14, 0x1e, 0x24, 0x1e, 0x08, 0x1e, 0x1e,
    ];
    assert_eq!(deltas(&frame, 41, 0x1CC), [entries.to_vec()]);
    // A switch tells the reset of a type whose definition's f4 holds 1, drops a pool of the f1 map
    // without it silently, and leaves the f0 map's.
    // A new player's first two bar items cast a 0x20C {4, +3} and one {3, +1}.
    let bar = new_bar();
    let fuel = |path, kind, amount| {
        let fuel = EffectDetail::Fuel { kind, amount };
        effect_prefab(path, vec![FUEL_CHANGE_COMPONENT], f32::MIN, fuel)
    };
    let cast = |(path, _): &(String, u64), effect| free_cast(path, None, &[effect]);
    let mut content = (*tables::placeholder()).clone();
    let added = [fuel("zq/upgrade", 4, 3.0), fuel("zq/flask", 3, 1.0)];
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(added));
    let uses = [cast(&bar[0], "zq/upgrade"), cast(&bar[1], "zq/flask")];
    content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
    // Made-up definitions as the install's dragonpower, flask and upgrade.
    let def = |flags| FuelDef {
        max: 1e5,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags,
    };
    content.fuels = FuelDefs::from_defs([(1, def(vec![1])), (3, def(vec![2])), (4, def(vec![]))]);
    let (mut f, mut to_alice, mut to_bob, _) = two_players(synthetic(), None, content);
    let at = Instant::now();
    for (counter, (path, item)) in (1..).zip(&bar[..2]) {
        push(&f, begin(*item, counter, path), at);
        let path = path.clone();
        push(
            &f,
            AbilityInput::End {
                counter,
                path,
                until: None,
            },
            at,
        );
    }
    f.host.drain_inbox(&mut f.store, SessionId(1));
    drain(&mut to_alice);
    let filled = [(4, 0.0, 3.0), (3, 0.0, 1.0)].map(|change| (41, change, Some(230)));
    assert_eq!(fuel_told(&drain(&mut to_bob)), filled);

    // Only type 1 is told; f1's map patches key 1 (0 to 0, neither field) and key 4 (f0 0),
    // and f0's map, the flask's, is not in the update.
    f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    let entries = [
        0xae, 0x01, 0xce, 0x01, 0xae, 0x02, 0x14, 0x1e, 0x44, 0x04, 0, 0, 0, 0, 0x1e, 0x08, 0x1e,
        0x1e,
    ];
    for reader in [&mut to_alice, &mut to_bob] {
        let frames = drain_frames(reader);
        let mut told = frames.iter().filter(|frame| !fuel_told(frame).is_empty());
        let frame = told.next().expect("a frame tells of fuel");
        assert_eq!(fuel_told(frame), [(41, (1, 0.0, 0.0), Some(230))]);
        assert_eq!(deltas(frame, 41, 0x1CC), [entries.to_vec()]);
        assert!(told.next().is_none());
    }
}

// gardening

/// A seed's body as the install's seeds carry it, `{0: 0, 1: 1.0, 3: its path}`.
fn seed_body(path: &str) -> Vec<u8> {
    use libretrv_content::binfab::{Field, Object, Value, encode_sections};
    let field = |number, value| Field { number, value };
    let (zero, one) = (Value::Varint(0), Value::Fixed32(1f32.to_bits()));
    let text = Value::Bytes(path.as_bytes());
    let fields = vec![field(0, zero), field(1, one), field(3, text)];
    encode_sections(&[Object { fields }])
}

/// The seeds `seeds` as the install's plant items place them.
fn seeds(seeds: &[&str]) -> libretrv_content::tables::Plants {
    let plant = |path: &&str| libretrv_content::tables::PlantItem {
        path: (*path).to_owned(),
        kind: libretrv_content::tables::SPROUT_KIND,
        value: 0,
        refusals: 5,
        body: seed_body(path),
    };
    let items = seeds.iter().map(plant).collect();
    libretrv_content::tables::Plants {
        items,
        ..Default::default()
    }
}

/// A host whose hub is the synthetic entry with a free plot on the lot at `origin`, its ground at
/// 40, whose content places the items of `plants`, the placeholder station and its colour block,
/// its sprouts growing the decorations of `placeable`.
fn garden_fixture(
    plants: libretrv_content::tables::Plants,
    placeable: &libretrv_content::tables::PlaceableItems,
    origin: [i32; 2],
) -> Fixture {
    garden_fixture_with(plants, placeable, origin, Vec::new(), Vec::new(), None)
}

/// [`garden_fixture`] whose content also holds the items `extra` and the prefabs `prefabs`, its
/// hub streaming its columns past the entry's with `settings`.
fn garden_fixture_with(
    plants: libretrv_content::tables::Plants,
    placeable: &libretrv_content::tables::PlaceableItems,
    origin: [i32; 2],
    extra: Vec<libretrv_content::tables::ItemDef>,
    prefabs: Vec<libretrv_content::tables::Prefab>,
    settings: Option<MapStreamSettings>,
) -> Fixture {
    use crate::world::content::CapturedPlot;
    use libretrv_content::tables::{ItemCatalog, ItemDef, Prefabs};

    let item = |path: &str| ItemDef {
        category: "Building".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let paths = plants.items.iter().map(|item| item.path.as_str());
    let items = paths
        .chain([STATION_ITEM, PLAZA_ITEM])
        .map(item)
        .chain(extra);
    let items = ItemCatalog::from_items(items.collect());
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let held = content.prefabs.iter().cloned();
    content.prefabs = Prefabs::from_prefabs(held.chain(prefabs));
    content.blocks = content
        .blocks
        .clone()
        .with_plants(&plants, placeable)
        .unwrap();
    content.plants = plants;
    let (floor, facing, sign, claimed) = (41, 0, None, false);
    let spec = libretrv_world::PlotSpec {
        origin,
        floor,
        facing,
    };
    let plot = CapturedPlot {
        spec,
        sign,
        claimed,
    };
    let (entry, _) = synthetic().with_plots(&[plot]);
    let model = columns::HubModel::from_entry(&columns::tests::sample_entry()).unwrap();
    let block_entities = model.block_entities();
    let terrain = model.terrain(&content.blocks).unwrap();
    let map = Some(MapStream {
        terrain,
        block_entities,
        settings,
        objects: Vec::new(),
    });
    Fixture::start_with_content(map, Arc::new(entry), None, FIRST_ID, Arc::new(content))
}

/// A cell's kind and the body list 4 gives it, by position.
type Planted = ([i32; 3], (u16, Option<Vec<u8>>));

/// What the block changes on `session`'s map-data connection show, by position (the last change
/// of a cell wins).
fn planted(f: &mut Fixture, session: u64) -> BTreeMap<[i32; 3], (u16, Option<Vec<u8>>)> {
    changes(f, session).into_iter().collect()
}

/// What the block changes on `session`'s map-data connection show, in their order.
fn changes(f: &mut Fixture, session: u64) -> Vec<Planted> {
    let mut shown: Vec<Planted> = Vec::new();
    for message in drain(f.maps.get_mut(&session).unwrap()) {
        let Some(([x, y, z], cells)) = reading::parse_block_change(&message) else {
            continue;
        };
        let at = |i: i32| [x + i % 16, y + i / 256, z + i / 16 % 16];
        let first = shown.len();
        for cell in cells {
            shown.push((at(i32::from(cell.cell)), (cell.kind, None)));
        }
        let change = wire::MapdataBlockChange::from_raw(&message).unwrap();
        for value in change.overrides.unknown_4.iter().flatten() {
            let libretrv_codec::RawValue::Struct(entity) = value else {
                panic!("list 4 holds structs");
            };
            let entity = wire::Exe0e356d17::from_raw(entity).unwrap();
            let body = entity.unknown_1.unwrap().expose().clone();
            let pos = at(entity.unknown_0.unwrap());
            let cell = shown[first..]
                .iter_mut()
                .find(|(at, _)| *at == pos)
                .unwrap();
            cell.1.1 = Some(body);
        }
    }
    shown
}

#[test]
fn a_seed_is_planted_in_the_own_lot_given_back_and_kept_with_the_cornerstone() {
    let (qubbage, shroom) = ("item/plantseed/zq_qubbage", "item/plantseed/zq_shroom");
    let mut f = garden_fixture(seeds(&[qubbage, shroom]), &Default::default(), [96, 64]);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let held = [(qubbage, 2), (shroom, 1), (STATION_ITEM, 1)];
    let held = held.map(|(seed, n)| libretrv_world::ItemStack::new(seed, n));
    let (host, store, server) = (&mut f.host, &mut f.store, Actor::server());
    let granted = host.grant_items(store, server, "test", alice, &held, "test");
    granted.unwrap();
    f.step(1, [40.0, 0.0, 0.0]);
    let held = |f: &Fixture, seed| {
        let registry = f.host.registry();
        registry.inventory(SessionId(1)).unwrap().count_of(seed)
    };
    let now = Instant::now();
    let build = |f: &mut Fixture, request| f.host.build(&mut f.store, SessionId(1), request, now);
    let plant = |pos, seed: &str| BuildRequest::Place {
        pos,
        item: seed.as_bytes().to_vec().into(),
    };
    let (cabbage, spore, open) = ([100, 41, 66], [102, 41, 66], [100, 41, 62]);
    // Outside a lot of its own a seed is refused, and the planter gets the cell back.
    build(&mut f, plant(open, qubbage));
    assert_eq!(planted(&mut f, 1)[&open], (0, None));
    assert_eq!(held(&f, qubbage), 2);

    // In its own ready lot each seed is a sprout carrying the seed's body, one seed spent.
    let instance = f.host.registry().instance(f.hub).unwrap();
    let plot = instance.plots().next().unwrap().id;
    let raised = || Instant::now() + Duration::from_secs(30);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host.think(&mut f.store, raised());
    planted(&mut f, 1);
    build(&mut f, plant(cabbage, qubbage));
    build(&mut f, plant(spore, shroom));
    let shown = planted(&mut f, 1);
    assert_eq!(shown[&cabbage], (62, Some(seed_body(qubbage))));
    assert_eq!(shown[&spore], (62, Some(seed_body(shroom))));
    assert_eq!((held(&f, qubbage), held(&f, shroom)), (1, 0));
    let (pos, item, orientation) = ([104, 41, 70], STATION_ITEM.as_bytes().into(), 0);
    let station = BuildRequest::PlaceObject {
        pos,
        item,
        orientation,
    };
    build(&mut f, station);

    // The block tool takes the spore's sprout: its seed comes back, with no cube.
    drain(&mut to_alice);
    build(&mut f, BuildRequest::Destroy { pos: spore });
    assert_eq!(planted(&mut f, 1)[&spore], (0, None));
    assert_eq!(held(&f, shroom), 1);
    let spawn = |m: &RawMessage| m.type_id == wire::WorldSpawnEntity::TYPE_ID;
    assert!(!drain(&mut to_alice).iter().any(spawn));

    // Picked up and claimed again, the cabbage's sprout comes back with its body, in its block
    // change and in the lot's column as its cell's block entity.
    let removed = f.host.remove_cornerstone(&mut f.store, SessionId(1));
    removed.unwrap();
    let (garden, standing) = f.host.registry().garden_of(&mut f.store, alice).unwrap();
    let counted: Vec<_> = garden.iter().map(|entry| entry.counted()).collect();
    assert_eq!((counted, standing), (vec![(qubbage, "sprout")], false));
    planted(&mut f, 1);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host.think(&mut f.store, raised());
    let shown = planted(&mut f, 1);
    assert_eq!(shown[&cabbage], (62, Some(seed_body(qubbage))));
    assert!(!shown.contains_key(&spore));
    let (_, column) = decoded_column(&instance_column(&f, (96, 64), false)).unwrap();
    let (pos, body) = ([4, 9, 2], seed_body(qubbage));
    let record = libretrv_content::kiwi::BlockEntityRecord { pos, body };
    assert_eq!(column.chunks[2].records().unwrap().block_entities, [record]);

    // trvd reads each element of the save's fixtures column as a fixture, which needs
    // a path, a cell and a turn, and drops what is none (`fixtures_of`): it keeps the station
    // and drops the cabbage's sprout.
    let saved = f.store.cornerstones().latest(alice, 0).unwrap().unwrap();
    let elements = saved.fixtures.unwrap();
    let fixture = |element: &serde_json::Value| {
        ["path", "cell", "turn"].map(|key| element.get(key).is_some())
    };
    let read: Vec<_> = elements.as_array().unwrap().iter().map(fixture).collect();
    assert_eq!(read, [[true; 3], [false; 3]]);
}

/// A sprout grows under a roof on the wall clock and catches up at a claim.
#[test]
fn a_sprout_grows_under_a_roof_on_the_wall_clock_and_catches_up_at_a_claim() {
    use libretrv_content::tables::{
        Outcome, PlaceableItem, PlaceableItems, PlacementMaterial, Sprout, profession,
    };
    use libretrv_entity::Val;
    use libretrv_world::adventure::PLANT_BODY;
    const HOUR: i64 = 3_600_000;
    let (spore, mushroom) = ("item/plantseed/zq_spore", "plant/zq_mushroom");
    let (grass, gumdrop) = ("item/plantseed/zq_grass", "item/plantseed/zq_gumdrop");
    let deco = "placeable/block/smalldeco/zq_gumdrop_01";
    // The mushroom is a resource plant (kind 63) carrying a body of its own, growing in the dark;
    // the grass grows a cell, the gumdrop a decoration, in the open.
    let mut plants = seeds(&[spore, mushroom, grass, gumdrop]);
    plants.items[1].kind = 63;
    let sprout = |seed: &str, light, cell, path: &str| Sprout {
        seed: seed.to_owned(),
        seconds: 3_600,
        outcomes: vec![Outcome {
            light,
            cell,
            path: path.to_owned(),
            weight: 1.0,
        }],
    };
    plants.sprouts = vec![
        sprout(spore, [0, 4], Vec::new(), mushroom),
        sprout(grass, [8, 15], vec![8, 0, 3], ""),
        sprout(gumdrop, [8, 15], vec![0, 0, 0], deco),
    ];
    let material = PlacementMaterial {
        block_type: 34,
        flags: 0,
        value: 26,
    };
    let (path, places) = (deco.to_owned(), None);
    let items = vec![PlaceableItem {
        path,
        material,
        places,
    }];
    let mut f = garden_fixture(plants, &PlaceableItems { items }, [96, 64]);
    let start = 1_793_793_600_000;
    let clock = |f: &mut Fixture, ms| f.host.registry.set_wall_clock(Instant::now(), ms);
    clock(&mut f, start);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let held = [(spore, 4), (grass, 1), (gumdrop, 1), (PLAZA_ITEM, 2)];
    let held = held.map(|(item, n)| libretrv_world::ItemStack::new(item, n));
    let (host, store, server) = (&mut f.host, &mut f.store, Actor::server());
    host.grant_items(store, server, "test", alice, &held, "test")
        .unwrap();
    f.step(1, [40.0, 0.0, 0.0]);
    let instance = f.host.registry().instance(f.hub).unwrap();
    let plot = instance.plots().next().unwrap().id;
    let raised = || Instant::now() + Duration::from_secs(30);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host.think(&mut f.store, raised());
    let put = |f: &mut Fixture, pos, item: &str| {
        let item = item.as_bytes().to_vec().into();
        let place = BuildRequest::Place { pos, item };
        f.host
            .build(&mut f.store, SessionId(1), place, Instant::now());
    };
    let (covered, open, later, fresh) =
        ([100, 41, 66], [102, 41, 66], [104, 41, 66], [100, 42, 66]);
    let (tuft, candy) = ([106, 41, 70], [108, 41, 70]);
    put(&mut f, [100, 43, 66], PLAZA_ITEM);
    put(&mut f, [104, 43, 66], PLAZA_ITEM);
    put(&mut f, covered, spore);
    put(&mut f, open, spore);
    put(&mut f, tuft, grass);
    put(&mut f, candy, gumdrop);
    planted(&mut f, 1);

    // An hour on, the covered sprout is the mushroom with its body, the open one still a sprout,
    // and the grass and the gumdrop are model cells carrying the empty body, in the lot's column
    // too.
    let grown = (63, Some(seed_body(mushroom)));
    clock(&mut f, start + HOUR + 10_000);
    f.host.think(&mut f.store, raised());
    let shown = planted(&mut f, 1);
    assert_eq!(
        (shown.get(&covered), shown.get(&open)),
        (Some(&grown), None)
    );
    let model = |kind| (kind, Some(PLANT_BODY.to_vec()));
    assert_eq!((&shown[&tuft], &shown[&candy]), (&model(8), &model(34)));
    let (_, column) = decoded_column(&instance_column(&f, (96, 64), false)).unwrap();
    let records = column.chunks[2].records().unwrap().block_entities;
    for pos in [[10, 9, 6], [12, 9, 6]] {
        let body = PLANT_BODY.to_vec();
        let record = libretrv_content::kiwi::BlockEntityRecord { pos, body };
        assert!(records.contains(&record), "{pos:?}");
    }

    // One planted now, picked up and claimed an hour later, rises grown in its first layer.
    put(&mut f, later, spore);
    f.host
        .remove_cornerstone(&mut f.store, SessionId(1))
        .unwrap();
    clock(&mut f, start + 2 * HOUR + 20_000);
    planted(&mut f, 1);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host.think(&mut f.store, raised());
    let raise = changes(&mut f, 1);
    let of = |pos| -> Vec<_> {
        let at = raise.iter().filter(|(at, _)| *at == pos);
        at.map(|(_, shown)| shown.clone()).collect()
    };
    assert_eq!(of(later), std::slice::from_ref(&grown));
    assert_eq!(of(open), [(62, Some(seed_body(spore)))]);

    // `garden.age` grows a fresh covered sprout at the next sweep; `crafting.skill` is told at
    // once. Both are audited.
    put(&mut f, fresh, spore);
    planted(&mut f, 1);
    let aged = f.host.age_garden(&mut f.store, Actor::server(), alice, 1);
    assert_eq!(aged.unwrap(), 6);
    f.host
        .think(&mut f.store, raised() + Duration::from_secs(2));
    assert_eq!(planted(&mut f, 1).get(&fresh), Some(&grown));
    drain(&mut to_alice);
    let skill = (profession::GARDENING, 150);
    let set = f
        .host
        .set_crafting_skill(&mut f.store, Actor::server(), alice, skill);
    assert!(set.unwrap());
    let skills = Val::List([150, 0, 0, 0, 0, 0, 0].map(Val::Int).to_vec());
    let told = drain(&mut to_alice);
    assert_eq!(crafting_fields(told.last().unwrap()), [(13, skills)]);
    for action in ["garden.age", "crafting.skill"] {
        assert_eq!(f.store.audit().tail(1, Some(action)).unwrap().len(), 1);
    }
}

/// The made-up upkeep interactive of the gardening tests' plants.
const UPKEEP: &str = "plant/meta/zq_upkeep";

/// A garden plant item's body in the install's form: [`UPKEEP`], −1 and no plant, then 0,
/// shared, a time as a double, no tag, 0 and 0.0 extra seconds.
fn plant_template() -> Vec<u8> {
    use libretrv_content::binfab::{Field, Object, Value, encode_sections};
    let field = |number, value| Field { number, value };
    let s0 = vec![
        field(0, Value::Bytes(UPKEEP.as_bytes())),
        field(1, Value::Signed(-1)),
        field(2, Value::Bytes(b"")),
    ];
    let s1 = vec![
        field(0, Value::Varint(0)),
        field(1, Value::Varint(2)),
        field(2, Value::Fixed64(1.7e12_f64.to_bits())),
        field(3, Value::Bytes(b"")),
        field(4, Value::Varint(0)),
        field(5, Value::Fixed32(0)),
    ];
    encode_sections(&[Object { fields: s0 }, Object { fields: s1 }])
}

/// A garden plant's body as trvd shows it, in the goldens' forms: [`UPKEEP`], its entity
/// and plant, then the grow start, shared, the stamp, the tag and count (`tag`) and the extra
/// seconds.
fn plant_body(entity: u64, plant: &str, times: [i64; 2], tag: (&str, u64)) -> Vec<u8> {
    use libretrv_content::binfab::{Field, Object, Value, encode_sections};
    let field = |number, value| Field { number, value };
    let ms = |t: i64| Value::Fixed64(t as u64);
    let (upkeep, plant) = (
        Value::Bytes(UPKEEP.as_bytes()),
        Value::Bytes(plant.as_bytes()),
    );
    let s0 = vec![
        field(0, upkeep),
        field(1, Value::Fixed64(entity)),
        field(2, plant),
    ];
    let s1 = vec![
        field(0, ms(times[0])),
        field(1, Value::Varint(2)),
        field(2, ms(times[1])),
        field(3, Value::Bytes(tag.0.as_bytes())),
        field(4, Value::Varint(tag.1 * 2)),
        field(5, Value::Fixed32(0)),
    ];
    encode_sections(&[Object { fields: s0 }, Object { fields: s1 }])
}

/// What a client's map-data connection shows of a garden.
#[derive(Debug, PartialEq)]
enum Seen {
    /// A cell's kind and data word.
    Cell([i32; 3], u16, u32),
    /// A body list 4 gives.
    Body([i32; 3], Vec<u8>),
    /// `MAPDATA_PLANT_STAGE`.
    Stage([i32; 3], u32),
}

/// What `session`'s map-data connection shows of the block changes and plant stages since, in
/// their order.
fn seen(f: &mut Fixture, session: u64) -> Vec<Seen> {
    seen_in(drain(f.maps.get_mut(&session).unwrap()))
}

/// What `messages` show of block changes and plant stages, in their order.
fn seen_in(messages: Vec<RawMessage>) -> Vec<Seen> {
    let mut seen = Vec::new();
    for message in messages {
        if message.type_id == wire::MapdataPlantStage::TYPE_ID {
            let stage = wire::MapdataPlantStage::from_raw(&message).unwrap();
            let pos = [stage.x, stage.y, stage.z].map(Option::unwrap_or_default);
            seen.push(Seen::Stage(pos, stage.state.unwrap_or(0)));
        }
        let Some(([x, y, z], cells)) = reading::parse_block_change(&message) else {
            continue;
        };
        let at = |i: i32| [x + i % 16, y + i / 256, z + i / 16 % 16];
        let cells = cells
            .iter()
            .map(|c| Seen::Cell(at(i32::from(c.cell)), c.kind, c.data));
        seen.extend(cells);
        let change = wire::MapdataBlockChange::from_raw(&message).unwrap();
        for value in change.overrides.unknown_4.iter().flatten() {
            let libretrv_codec::RawValue::Struct(entity) = value else {
                panic!("list 4 holds structs");
            };
            let entity = wire::Exe0e356d17::from_raw(entity).unwrap();
            let body = entity.unknown_1.unwrap().expose().clone();
            seen.push(Seen::Body(at(entity.unknown_0.unwrap()), body));
        }
    }
    seen
}

/// A garden plant rolls and withers on the wall clock and shows its state everywhere.
#[test]
fn a_garden_plant_rolls_and_withers_on_the_wall_clock_and_shows_its_state_everywhere() {
    use libretrv_content::tables::{GardenPlant, Outcome, Period, Sprout};
    use libretrv_world::{BlockPos, PlotSpec};
    const HOUR: i64 = 3_600_000;
    let (seed, cabbage) = ("item/plantseed/zq_cabbage", "plant/zq_cabbage");
    let (tome, chest) = ("item/plantseed/zq_tome", "plant/zq_chest");
    let mut plants = seeds(&[seed, tome, cabbage, chest]);
    for item in &mut plants.items[2..] {
        item.kind = 64;
        item.body = plant_template();
    }
    let sprout = |(seed, plant): (&str, &str)| Sprout {
        seed: seed.to_owned(),
        seconds: 14_400,
        outcomes: vec![Outcome {
            light: [8, 15],
            cell: Vec::new(),
            path: plant.to_owned(),
            weight: 1.0,
        }],
    };
    plants.sprouts = [(seed, cabbage), (tome, chest)].map(sprout).to_vec();
    let row = |(plant, period, lifetime): (&str, Period, f32)| GardenPlant {
        plant: plant.to_owned(),
        period: Some(period),
        waterings: 2,
        again: 1,
        lifetime,
        harvest: vec![("harvesting_zq".to_owned(), 1.0)],
        single: false,
    };
    let rows = [(cabbage, Period::Daily, 7.0), (chest, Period::TwoDay, 4.0)];
    plants.gardens = rows.map(row).to_vec();
    let origin = [96, 64];
    // The hub streams its columns, as trvd's does: the lot's comes to whoever comes near.
    let settings = Some(MapStreamSettings { radius: 64 });
    let placeable = &Default::default();
    let mut f = garden_fixture_with(plants, placeable, origin, Vec::new(), Vec::new(), settings);
    // 2026-11-08, Unix day 20,765, odd.
    let day = 20_765 * 24 * HOUR;
    let clock = |f: &mut Fixture, ms| f.host.registry.set_wall_clock(Instant::now(), ms);
    clock(&mut f, day + 12 * HOUR);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let held = [(seed, 2), (tome, 1)].map(|(item, n)| libretrv_world::ItemStack::new(item, n));
    let (host, store, server) = (&mut f.host, &mut f.store, Actor::server());
    host.grant_items(store, server, "test", alice, &held, "test")
        .unwrap();
    f.step(1, [40.0, 0.0, 0.0]);
    let plot = f
        .host
        .registry()
        .instance(f.hub)
        .unwrap()
        .plots()
        .next()
        .unwrap()
        .id;
    let raised = || Instant::now() + Duration::from_secs(30);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host.think(&mut f.store, raised());
    let (a, b, c) = ([100, 41, 66], [102, 41, 66], [104, 41, 66]);
    for (pos, item) in [(a, seed), (b, seed), (c, tome)] {
        let item = item.as_bytes().to_vec().into();
        let place = BuildRequest::Place { pos, item };
        f.host
            .build(&mut f.store, SessionId(1), place, Instant::now());
    }
    let (garden, _) = f.host.registry().garden_of(&mut f.store, alice).unwrap();
    let grow = garden[0].planted + 4 * HOUR;
    seen(&mut f, 1);
    drain(&mut to_alice);

    // At 16:00 each is a garden plant, spawned and shown with its upkeep entity's id.
    clock(&mut f, day + 16 * HOUR + 10_000);
    f.host.think(&mut f.store, raised());
    let spawns = drain(&mut to_alice);
    let upkept = |spawns: &[RawMessage], cell| {
        let id = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).ok()?.entity_id;
        let at =
            |m: &&RawMessage| Some(**m == protocol::placed_object_spawn(id(m)?, UPKEEP, cell, 0));
        spawns
            .iter()
            .find(|m| at(m) == Some(true))
            .and_then(id)
            .unwrap()
    };
    let shown = seen(&mut f, 1);
    let stamp = day + 11 * HOUR - 1000;
    let body = plant_body(upkept(&spawns, a), cabbage, [grow, stamp], ("", 0));
    assert!(shown.contains(&Seen::Cell(a, 64, 0x1080_0000)), "{shown:?}");
    assert!(shown.contains(&Seen::Body(a, body)));
    let tome_grow = garden[2].planted + 4 * HOUR;
    let (chest_id, even) = (upkept(&spawns, c), day - 24 * HOUR + 11 * HOUR - 1000);
    let body = plant_body(chest_id, chest, [tome_grow, even], ("", 0));
    assert!(shown.contains(&Seen::Body(c, body)));
    assert!(!shown.iter().any(|seen| matches!(seen, Seen::Stage(..))));

    // Picked up, its upkeep entities go; saved watered at 17:00 and harvested, they rise so.
    let (id_a, id_b) = (upkept(&spawns, a), upkept(&spawns, b));
    let entities = [(a, id_a), (b, id_b), (c, chest_id)];
    f.host
        .remove_cornerstone(&mut f.store, SessionId(1))
        .unwrap();
    let gone = drain(&mut to_alice);
    for (cell, id) in entities {
        let at = protocol::placed_object_position(cell);
        assert!(gone.contains(&protocol::object_despawn(id, at)), "{cell:?}");
    }
    let spec = PlotSpec {
        origin,
        floor: 41,
        facing: 0,
    };
    let lot = |[x, y, z]: [i32; 3]| serde_json::json!(spec.local_of(BlockPos::new(x, y, z)));
    let saved = f.store.cornerstones().latest(alice, 0).unwrap().unwrap();
    let mut elements = saved.fixtures.unwrap();
    for element in elements.as_array_mut().unwrap() {
        let garden = &mut element["garden"];
        if garden["cell"] == lot(a) {
            garden["tending"]["count"] = 2.into();
            garden["tending"]["stamp"] = (day + 17 * HOUR).into();
        } else if garden["cell"] == lot(b) {
            garden["tending"]["again"] = true.into();
        }
    }
    let blob = &saved.voxel_blob;
    let resaved = f
        .store
        .cornerstones()
        .save(alice, 0, None, blob, Some(&elements));
    resaved.unwrap();
    clock(&mut f, day + 18 * HOUR);
    seen(&mut f, 1);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    // The claim's upkeep entities come in one world frame.
    let upkeeps = |told: &[RawMessage]| -> Vec<RawMessage> {
        let path = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).ok()?.asset_path;
        let of = |m: &&RawMessage| path(m).as_deref() == Some(UPKEEP);
        told.iter().filter(of).cloned().collect()
    };
    let framed: Vec<Vec<RawMessage>> = (drain_frames(&mut to_alice).iter())
        .map(|frame| upkeeps(frame))
        .filter(|spawned| !spawned.is_empty())
        .collect();
    assert_eq!(framed.iter().map(Vec::len).collect::<Vec<_>>(), [3]);
    let spawns = framed.concat();
    f.host.think(&mut f.store, raised());
    let shown = seen(&mut f, 1);
    let cell_at = shown
        .iter()
        .position(|s| *s == Seen::Cell(a, 64, 0x1081_0000));
    let stage_at = shown.iter().position(|s| *s == Seen::Stage(a, 1));
    assert!(cell_at.unwrap() < stage_at.unwrap(), "{shown:?}");
    assert!(shown.contains(&Seen::Cell(b, 64, 0x1090_0000)));
    assert!(
        !shown
            .iter()
            .any(|s| matches!(s, Seen::Stage(at, _) if *at == b))
    );

    // At the next 11:00 the watered one rolls: its body alone, with its tag, then stage 2.
    clock(&mut f, day + 35 * HOUR);
    f.host.think(&mut f.store, raised());
    let shown = seen(&mut f, 1);
    assert!(
        !shown.iter().any(|s| matches!(s, Seen::Cell(..))),
        "{shown:?}"
    );
    let Some(Seen::Body(at, rolled)) = shown.first() else {
        panic!("{shown:?}");
    };
    // Its stamp is the sweep's time, half a minute on.
    let doc = libretrv_content::binfab::parse_sections(rolled);
    let Some(libretrv_content::binfab::Value::Fixed64(now)) = doc.sections[1].get(2) else {
        panic!("{doc}");
    };
    assert!((30_000..31_000).contains(&(*now as i64 - day - 35 * HOUR)));
    let (times, tag) = ([grow, *now as i64], ("harvesting_zq", 2));
    let body = plant_body(upkept(&spawns, a), cabbage, times, tag);
    assert_eq!((*at, rolled), (a, &body));
    assert_eq!(shown[1..], [Seen::Stage(a, 2)]);

    // Seven days after they grew both wither; a newcomer gets them so, with their entities.
    clock(&mut f, grow + 7 * 24 * HOUR + 1000);
    f.host.think(&mut f.store, raised());
    let shown = seen(&mut f, 1);
    assert!(shown.contains(&Seen::Stage(a, 3)) && shown.contains(&Seen::Stage(b, 3)));
    let bob = f.account("Bob");
    let (mut to_bob, direct) = f.join(2, bob, 42);
    let mut streamed = Vec::new();
    for _ in 0..3 {
        f.step(2, [40.0, 0.0, 0.0]);
        streamed.extend(drain_frames(f.maps.get_mut(&2).unwrap()));
    }
    assert_eq!(upkeeps(&[direct, drain(&mut to_bob)].concat()), spawns);
    let (columns, _) = columns_and_edits(streamed);
    let lot = columns.iter().find(|(at, _)| *at == (96, 64));
    let data = |pos| column_cell(&lot.unwrap().1, pos).unwrap().data;
    assert_eq!((data(a), data(b)), (0x1083_0000, 0x1093_0000));
}

/// A mount, a can, a golden can and the Insta-Grower tend the own garden.
#[test]
fn a_mount_a_can_a_golden_can_and_the_insta_grower_tend_the_own_garden() {
    use libretrv_content::tables::{
        Filter, Finder, GardenPlant, Gardening, InstaGrower, ItemDef, MeleeShape, Outcome, Period,
        Prefab, Sprout, Upkeep, WateringCan,
    };
    const HOUR: i64 = 3_600_000;
    const WATERER: &str = "abilities/zq/waterer";
    const MOUNT: &str = "collections/mount/zqsynthetic_1";
    let (seed, cabbage) = ("item/plantseed/zq_cabbage", "plant/zq_cabbage");
    let (can, golden) = ("item/gardening/zq_can", "item/gardening/zq_golden");
    let grower = "item/consumable/zq_grower";
    let mut plants = seeds(&[seed, cabbage]);
    plants.items[1].kind = 64;
    plants.items[1].body = plant_template();
    plants.sprouts = vec![Sprout {
        seed: seed.to_owned(),
        seconds: 14_400,
        outcomes: vec![Outcome {
            light: [8, 15],
            cell: Vec::new(),
            path: cabbage.to_owned(),
            weight: 1.0,
        }],
    }];
    plants.gardens = vec![GardenPlant {
        plant: cabbage.to_owned(),
        period: Some(Period::Daily),
        waterings: 2,
        again: 1,
        lifetime: 7.0,
        harvest: vec![("harvesting_zq".to_owned(), 1.0)],
        single: false,
    }];
    plants.upkeep = vec![Upkeep {
        path: UPKEEP.to_owned(),
        waters: vec![(WATERER.to_owned(), 1), (can.to_owned(), 1)],
        fills: vec![golden.to_owned()],
        requirements: Vec::new(),
    }];
    let watering = |hold| WateringCan {
        hold,
        offset: [0.0; 3],
        size: [2.0, 1.0, 2.0],
        used_up: true,
    };
    let held = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let extra = vec![
        ItemDef {
            watering: Some(watering(3.0)),
            ..held(can)
        },
        ItemDef {
            watering: Some(watering(3.0)),
            ..held(golden)
        },
        ItemDef {
            insta_grower: Some(InstaGrower {
                hold: 3.0,
                radius: 9.0,
                kind: 62,
            }),
            ..held(grower)
        },
        ItemDef {
            riding_abilities: vec![WATERER.to_owned()],
            ..ItemDef::new(MOUNT)
        },
    ];
    // The tractor's riding ability: every half second its 2 × 1 × 2.5 box waters (FACT forms).
    let waterer = Prefab {
        path: WATERER.to_owned(),
        gardening: Some(Gardening {
            period: 0.5,
            harvests: false,
        }),
        finder: Some(Box::new(Finder {
            count: -1,
            source: "Chunk".to_owned(),
            shape: Some(MeleeShape::Box {
                size: [2.0, 1.0, 2.5],
            }),
            bone: None,
            offset: [0.0, 0.5, -0.5],
            types: vec![39],
            everywhere: false,
            filter: Filter::default(),
            sort: String::new(),
            sort_types: Vec::new(),
        })),
        ..Prefab::default()
    };
    let origin = [96, 64];
    let prefabs = vec![waterer];
    let mut f = garden_fixture_with(plants, &Default::default(), origin, extra, prefabs, None);
    let day = 20_765 * 24 * HOUR;
    let clock = |f: &mut Fixture, ms| f.host.registry.set_wall_clock(Instant::now(), ms);
    clock(&mut f, day + 12 * HOUR);
    let alice = f.account("Alice");
    let (_to_alice, _) = f.join(1, alice, 41);
    let held = [(seed, 28), (can, 5), (golden, 1), (grower, 1)];
    let held = held.map(|(item, n)| libretrv_world::ItemStack::new(item, n));
    let (host, store, server) = (&mut f.host, &mut f.store, Actor::server());
    host.grant_items(store, server, "test", alice, &held, "test")
        .unwrap();
    f.step(1, [40.0, 0.0, 0.0]);
    let instance = f.host.registry().instance(f.hub).unwrap();
    let plot = instance.plots().next().unwrap().id;
    // Later and later, so that every think runs after the last.
    let later = |ms: u64| Instant::now() + Duration::from_millis(30_000 + ms);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host.think(&mut f.store, later(0));
    // Three 3×3s of the lot, cabbages at 16:00.
    let grid = |x: i32| -> Vec<[i32; 3]> {
        (70..73)
            .flat_map(|z| (x..x + 3).map(move |x| [x, 41, z]))
            .collect()
    };
    let plant = |f: &mut Fixture, pos: [i32; 3]| {
        let item = seed.as_bytes().to_vec().into();
        let place = BuildRequest::Place { pos, item };
        f.host
            .build(&mut f.store, SessionId(1), place, Instant::now());
    };
    f.moved(1, [104.0, 41.0, 72.0]);
    let (a, b, c) = (grid(98), grid(103), grid(107));
    for &pos in a.iter().chain(&b).chain(&c) {
        plant(&mut f, pos);
    }
    clock(&mut f, day + 16 * HOUR);
    f.host.think(&mut f.store, later(1_000));
    seen(&mut f, 1);
    // What the bodies list 4 gave say of each plant's count, and the stages that followed.
    let count = |body: &[u8]| {
        let doc = libretrv_content::binfab::parse_sections(body);
        match doc.sections[1].get(4) {
            Some(libretrv_content::binfab::Value::Varint(n)) => *n / 2,
            other => panic!("{other:?}"),
        }
    };
    let watered = |shown: Vec<Seen>| -> (BTreeMap<[i32; 3], u64>, Vec<Seen>) {
        let (bodies, rest): (Vec<Seen>, Vec<Seen>) =
            (shown.into_iter()).partition(|seen| matches!(seen, Seen::Body(..)));
        let counted = bodies.into_iter().map(|seen| match seen {
            Seen::Body(at, body) => (at, count(&body)),
            _ => unreachable!(),
        });
        (counted.collect(), rest)
    };
    let all = |cells: &[[i32; 3]], n| cells.iter().map(|&at| (at, n)).collect();
    let cells = |at: &[[i32; 3]], word| -> Vec<Seen> {
        at.iter().map(|&at| Seen::Cell(at, 64, word)).collect()
    };

    // Riding across the first 3×3 waters each once, its cell and body; back again, nothing.
    let riding = |slot| crate::world::actions::Riding {
        slot,
        kind: 0,
        shown: slot,
        joins: true,
    };
    f.host.ride(&mut f.store, SessionId(1), riding(Some(12)));
    let ride = |f: &mut Fixture, x: f32, at: Instant| {
        let gate = TickGate::default();
        let mut tick = gate.tick(SessionId(1), &update([x, 41.0, 71.5])).unwrap();
        tick.arrived = at;
        f.host.tick(tick);
    };
    let t = later(2_000);
    ride(&mut f, 96.5, t);
    ride(&mut f, 101.5, t + Duration::from_millis(500));
    f.host.think(&mut f.store, later(3_000));
    assert_eq!(
        watered(seen(&mut f, 1)),
        (all(&a, 1), cells(&a, 0x1080_0000))
    );
    ride(&mut f, 96.5, t + Duration::from_millis(1_000));
    f.host.think(&mut f.store, later(4_000));
    assert_eq!(watered(seen(&mut f, 1)), (BTreeMap::new(), Vec::new()));
    f.host.ride(&mut f.store, SessionId(1), riding(None));

    // A can held standing mid-cell on the second's centre waters all nine; one can goes.
    let id = |f: &Fixture, path: &str| {
        let held = f.host.registry.inventory(SessionId(1)).unwrap();
        let found = held.items().find(|(.., slot)| slot.item.prefab == path);
        found.unwrap().2.item.id.0 as i64
    };
    let cans = |f: &Fixture, path: &str| {
        let held = f.host.registry.inventory(SessionId(1)).unwrap();
        held.count_of(path)
    };
    let hold = |f: &mut Fixture, path: &str, at: [f32; 3], counter: i64, then: u64| {
        f.moved(1, at);
        let item = id(f, path);
        f.host
            .world_interaction(&mut f.store, SessionId(1), item, counter);
        f.host.think(&mut f.store, later(then));
    };
    hold(&mut f, can, [104.5, 41.0, 71.5], 1, 5_000);
    assert_eq!(
        watered(seen(&mut f, 1)),
        (all(&b, 1), cells(&b, 0x1080_0000))
    );
    assert_eq!(cans(&f, can), 4);

    // On a cell corner, the 2×2 about it.
    hold(&mut f, can, [108.0, 41.0, 71.0], 2, 6_000);
    let corner = [[107, 41, 70], [108, 41, 70], [107, 41, 71], [108, 41, 71]];
    let shown = (all(&corner, 1), cells(&corner, 0x1080_0000));
    assert_eq!(watered(seen(&mut f, 1)), shown);
    assert_eq!(cans(&f, can), 3);

    // A hold its client ends before its 3 s waters nothing and keeps the can.
    f.moved(1, [108.5, 41.0, 71.5]);
    let item = id(&f, can);
    f.host
        .world_interaction(&mut f.store, SessionId(1), item, 3);
    f.host.end_key(&mut f.store, SessionId(1), 3);
    f.host.think(&mut f.store, later(7_000));
    assert_eq!(watered(seen(&mut f, 1)), (BTreeMap::new(), Vec::new()));
    assert_eq!(cans(&f, can), 3);

    // The golden can fills the first 3×3 within the period, count 2 of 2, in one map frame: the
    // nine stages 1 first, then one change of their cells and bodies.
    hold(&mut f, golden, [99.5, 41.0, 71.5], 4, 8_000);
    let frames = drain_frames(f.maps.get_mut(&1).unwrap());
    let [frame] = &frames[..] else {
        panic!("{} map frames", frames.len());
    };
    let types: Vec<u32> = frame.iter().map(|message| message.type_id).collect();
    let stage = wire::MapdataPlantStage::TYPE_ID;
    let change = wire::MapdataBlockChange::TYPE_ID;
    assert_eq!(types, [vec![stage; 9], vec![change]].concat());
    let mut shown: Vec<Seen> = a.iter().map(|&at| Seen::Stage(at, 1)).collect();
    shown.extend(cells(&a, 0x1081_0000));
    assert_eq!(watered(seen_in(frame.clone())), (all(&a, 2), shown));
    assert_eq!(cans(&f, golden), 0);

    // The Insta-Grower grows a sprout planted now, at once.
    let sprout = [104, 41, 76];
    f.moved(1, [104.0, 41.0, 72.0]);
    plant(&mut f, sprout);
    seen(&mut f, 1);
    hold(&mut f, grower, [104.5, 41.0, 75.5], 5, 9_000);
    let shown = seen(&mut f, 1);
    assert!(
        shown.contains(&Seen::Cell(sprout, 64, 0x1080_0000)),
        "{shown:?}"
    );
    assert_eq!(cans(&f, grower), 0);
}

/// The loot cubes the spawns among `told` show: each one's item, count, owner, whether it
/// collects itself, and where it appears.
fn cubes(told: &[RawMessage]) -> Vec<(String, i64, u64, bool, Vec<f32>)> {
    use libretrv_content::binfab::{self, Value};
    let cube = |message: &RawMessage| {
        let spawn = message.type_id == wire::WorldSpawnEntity::TYPE_ID;
        let entity = spawn.then(|| message.field(1)?.value.as_bytes())??;
        let entity = binfab::parse_entity(entity).ok()?;
        let own = binfab::parse_sections(entity.component(0x00)?);
        let s1 = own.sections.get(1)?;
        let Some(Value::Fixed64(owner)) = s1.get(2) else {
            return None;
        };
        let at = libretrv_entity::ComponentView::parse(0x2E, entity.component(0x2E)?).ok()?;
        let Some(libretrv_entity::Val::Floats(at)) = at.field(0) else {
            return None;
        };
        let (count, collects) = (s1.get(4)?.as_zigzag()?, s1.get(7)?.as_zigzag()? != 0);
        Some((s1.str(5)?.to_owned(), count, *owner, collects, at))
    };
    told.iter().filter_map(cube).collect()
}

/// A ready plant is harvested by its owner, and a grown mushroom broken gives its loot.
#[test]
fn a_ready_plant_is_harvested_by_its_owner_and_a_grown_mushroom_broken_gives_its_loot() {
    use libretrv_content::tables::{
        Filter, Finder, GardenPlant, Gardening, ItemDef, MeleeShape, Outcome, Param, Period,
        Prefab, Requirement, ResourcePlant, Sprout, Upkeep, WateringCan,
    };
    const HOUR: i64 = 3_600_000;
    const HARVESTER: &str = "abilities/zq/harvester";
    const MOUNT: &str = "collections/mount/zqsynthetic_1";
    // The install's produce, whose rows data/loot_tags.yaml holds.
    const CABBAGE: &str = "item/crafting/gardening/vegetable_cabbage";
    const CHUNK: &str = "item/crafting/mushroomparts";
    let (seed, cabbage) = ("item/plantseed/zq_cabbage", "plant/zq_cabbage");
    let (carrot_seed, carrot) = ("item/plantseed/zq_carrot", "plant/zq_carrot");
    let (spore, mushroom) = ("item/plantseed/zq_spore", "plant/zq_mushroom");
    let (flower_seed, flower) = ("item/plantseed/zq_flower", "plant/zq_flower");
    let (can, golden) = ("item/gardening/zq_can", "item/gardening/zq_golden");
    let mut plants = seeds(&[
        seed,
        carrot_seed,
        spore,
        flower_seed,
        cabbage,
        carrot,
        mushroom,
        flower,
    ]);
    for at in [4, 5, 7] {
        plants.items[at].kind = 64;
        plants.items[at].body = plant_template();
    }
    plants.items[6].kind = 63;
    let sprout = |(seed, plant, light): (&str, &str, [u32; 2])| Sprout {
        seed: seed.to_owned(),
        seconds: 14_400,
        outcomes: vec![Outcome {
            light,
            cell: Vec::new(),
            path: plant.to_owned(),
            weight: 1.0,
        }],
    };
    let grows = [
        (seed, cabbage, [8, 15]),
        (carrot_seed, carrot, [8, 15]),
        (spore, mushroom, [0, 4]),
        (flower_seed, flower, [8, 15]),
    ];
    plants.sprouts = grows.map(sprout).to_vec();
    let row = |(plant, tag, single, waterings): (&str, &str, bool, i64)| GardenPlant {
        plant: plant.to_owned(),
        period: Some(Period::Daily),
        waterings,
        again: if single || waterings == 0 { -1 } else { 1 },
        lifetime: 7.0,
        harvest: vec![(tag.to_owned(), 1.0)],
        single,
    };
    // The flower needs no water, as the install's biome plants.
    let rows = [
        (cabbage, "harvesting_vegetable_plant_cabbage", false, 2),
        (carrot, "harvesting_vegetable_plant_carrot", true, 2),
        (flower, "harvesting_zq_flower", false, 0),
    ];
    plants.gardens = rows.map(row).to_vec();
    plants.plants = vec![ResourcePlant {
        plant: mushroom.to_owned(),
        tag: "harvestingmushroomsmall".to_owned(),
    }];
    // The install's 0x1DE: setany(clubpermission 27, worldtype but Home).
    let node = |kind: &str, fields, children| Requirement {
        kind: kind.to_owned(),
        fields,
        children,
    };
    let club = node("clubpermission", vec![(0, Param::Int(27))], Vec::new());
    let world = node("worldtype", vec![(1, Param::Ints(vec![11]))], Vec::new());
    plants.upkeep = vec![Upkeep {
        path: UPKEEP.to_owned(),
        waters: vec![(can.to_owned(), 1)],
        fills: vec![golden.to_owned()],
        requirements: vec![node("setany", Vec::new(), vec![club, world])],
    }];
    let held = |path: &str| ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let watering = WateringCan {
        hold: 3.0,
        offset: [0.0; 3],
        size: [2.0, 1.0, 2.0],
        used_up: true,
    };
    let mut extra = vec![
        ItemDef {
            watering: Some(watering),
            ..held(can)
        },
        ItemDef {
            watering: Some(watering),
            ..held(golden)
        },
        ItemDef {
            riding_abilities: vec![HARVESTER.to_owned()],
            ..ItemDef::new(MOUNT)
        },
    ];
    let compost = "item/crafting/gardening/compost_material_01";
    let produce = [
        CABBAGE,
        CHUNK,
        compost,
        "placeable/deco/gardening_deco_cabbage",
    ];
    extra.extend(produce.map(held));
    // The Horticultural Harvester's riding ability, the waterer's form harvesting (FACT forms).
    let harvester = Prefab {
        path: HARVESTER.to_owned(),
        gardening: Some(Gardening {
            period: 0.5,
            harvests: true,
        }),
        finder: Some(Box::new(Finder {
            count: -1,
            source: "Chunk".to_owned(),
            shape: Some(MeleeShape::Box {
                size: [2.0, 1.0, 2.5],
            }),
            bone: None,
            offset: [0.0, 0.5, -0.5],
            types: vec![39],
            everywhere: false,
            filter: Filter::default(),
            sort: String::new(),
            sort_types: Vec::new(),
        })),
        ..Prefab::default()
    };
    let origin = [96, 64];
    let prefabs = vec![harvester];
    let mut f = garden_fixture_with(plants, &Default::default(), origin, extra, prefabs, None);
    let day = 20_765 * 24 * HOUR;
    let clock = |f: &mut Fixture, ms| f.host.registry.set_wall_clock(Instant::now(), ms);
    clock(&mut f, day + 12 * HOUR);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let granted = [
        (seed, 2),
        (carrot_seed, 1),
        (spore, 1),
        (flower_seed, 1),
        (can, 1),
        (golden, 1),
    ];
    let granted = granted.map(|(item, n)| libretrv_world::ItemStack::new(item, n));
    let roof = libretrv_world::ItemStack::new(PLAZA_ITEM, 1);
    let (host, store, server) = (&mut f.host, &mut f.store, Actor::server());
    host.grant_items(
        store,
        server,
        "test",
        alice,
        &[&granted[..], &[roof]].concat(),
        "test",
    )
    .unwrap();
    f.step(1, [40.0, 0.0, 0.0]);
    let instance = f.host.registry().instance(f.hub).unwrap();
    let plot = instance.plots().next().unwrap().id;
    let later = |ms: u64| Instant::now() + Duration::from_millis(30_000 + ms);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host.think(&mut f.store, later(0));
    f.moved(1, [104.0, 41.0, 72.0]);
    let put = |f: &mut Fixture, pos, item: &str| {
        let item = item.as_bytes().to_vec().into();
        let place = BuildRequest::Place { pos, item };
        f.host
            .build(&mut f.store, SessionId(1), place, Instant::now());
    };
    let (a, b, c, s) = ([100, 41, 70], [101, 41, 70], [102, 41, 70], [106, 41, 70]);
    let e = [104, 41, 70];
    put(&mut f, [106, 43, 70], PLAZA_ITEM);
    let planted = [(a, seed), (b, seed), (c, carrot_seed), (s, spore)];
    for (pos, item) in planted.into_iter().chain([(e, flower_seed)]) {
        put(&mut f, pos, item);
    }
    let id = |f: &Fixture, path: &str| {
        let held = f.host.registry.inventory(SessionId(1)).unwrap();
        let found = held.items().find(|(.., slot)| slot.item.prefab == path);
        found.unwrap().2.item.id.0 as i64
    };
    let hold = |f: &mut Fixture, path: &str, at: [f32; 3], counter: i64, then: u64| {
        f.moved(1, at);
        let item = id(f, path);
        f.host
            .world_interaction(&mut f.store, SessionId(1), item, counter);
        f.host.think(&mut f.store, later(then));
    };

    // Grown at 16:00, filled by the golden can, ready at the next 11:00: stage 2 each.
    clock(&mut f, day + 16 * HOUR);
    f.host.think(&mut f.store, later(1_000));
    let upkeep = |told: &[RawMessage], cell| {
        let id = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).ok()?.entity_id;
        let spawn = |id| protocol::placed_object_spawn(id, UPKEEP, cell, 0);
        let at = |m: &&RawMessage| id(m).is_some_and(|id| **m == spawn(id));
        told.iter().find(at).and_then(id).unwrap()
    };
    let told = drain(&mut to_alice);
    let (id_a, id_c, id_e) = (upkeep(&told, a), upkeep(&told, c), upkeep(&told, e));
    // The cabbage's grow start, as its body went out.
    let mut bodies = seen(&mut f, 1).into_iter().filter_map(|seen| match seen {
        Seen::Body(at, body) if at == a => Some(body),
        _ => None,
    });
    let grown = bodies.next_back().unwrap();
    let doc = libretrv_content::binfab::parse_sections(&grown);
    let Some(libretrv_content::binfab::Value::Fixed64(grow)) = doc.sections[1].get(0) else {
        panic!("{doc}");
    };
    let grow = *grow as i64;
    hold(&mut f, golden, [101.5, 41.0, 70.5], 1, 5_000);
    clock(&mut f, day + 35 * HOUR);
    f.host.think(&mut f.store, later(6_000));
    let shown = seen(&mut f, 1);
    assert!(
        [a, b, c]
            .iter()
            .all(|&at| shown.contains(&Seen::Stage(at, 2))),
        "{shown:?}"
    );

    // Another player's use of the cabbage's upkeep entity is cancelled; nothing changes.
    let bob = f.account("Bob");
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_bob);
    drain(&mut to_alice);
    f.host
        .world_interaction(&mut f.store, SessionId(2), id_a as i64, 1);
    let cancelled = |told: Vec<RawMessage>| names(&told).contains(&"CancelInteractionRPC".into());
    assert!(cancelled(drain(&mut to_bob)));
    assert_eq!(seen(&mut f, 1), []);

    // The owner's use harvests it: its cell and body, stage 0, and a cabbage flying to it from
    // half a block over the cell's centre.
    f.host
        .world_interaction(&mut f.store, SessionId(1), id_a as i64, 2);
    let stamp = day + 35 * HOUR - 1000;
    let body = plant_body(id_a, cabbage, [grow, stamp], ("", 0));
    let harvested = vec![
        Seen::Cell(a, 64, 0x1090_0000),
        Seen::Body(a, body),
        Seen::Stage(a, 0),
    ];
    assert_eq!(seen(&mut f, 1), harvested);
    // The cubes, their counts left to data/loot_tags.yaml.
    let at = vec![100.5, 41.5, 70.5];
    let uncounted = |told: &[RawMessage]| {
        let cubes = cubes(told).into_iter();
        let cube = |(item, _, owner, collects, at)| (item, owner, collects, at);
        cubes.map(cube).collect::<Vec<_>>()
    };
    let cabbages = |told: &[RawMessage]| {
        let cubes = uncounted(told).into_iter();
        cubes.filter(|cube| cube.0 == CABBAGE).collect::<Vec<_>>()
    };
    let cube = (CABBAGE.to_owned(), 41, true, at);
    assert_eq!(cabbages(&drain(&mut to_alice)), [cube]);
    assert!(!cancelled(drain(&mut to_bob)));

    // A can waters it at once, 1 of 1 (the ready one beside it takes none): its stage, then its
    // cell (the again flag, state 1) and body.
    hold(&mut f, can, [100.5, 41.0, 70.5], 3, 7_000);
    let shown = seen(&mut f, 1);
    let [
        Seen::Stage(staged, 1),
        Seen::Cell(cell, 64, 0x1091_0000),
        Seen::Body(at, body),
    ] = &shown[..]
    else {
        panic!("{shown:?}");
    };
    let doc = libretrv_content::binfab::parse_sections(body);
    let count = doc.sections[1].get(4).and_then(|count| count.as_zigzag());
    assert_eq!((*staged, *cell, *at, count), (a, a, a, Some(1)));

    // The carrot gives its one harvest and withers.
    f.host
        .world_interaction(&mut f.store, SessionId(1), id_c as i64, 4);
    let shown = seen(&mut f, 1);
    assert!(shown.contains(&Seen::Cell(c, 64, 0x1083_0000)), "{shown:?}");
    assert_eq!(shown.last(), Some(&Seen::Stage(c, 3)));

    // The flower, needing no water, is fully watered once harvested (stage 1) and is not ready
    // again at the next sweep, only once the next period starts.
    f.host
        .world_interaction(&mut f.store, SessionId(1), id_e as i64, 5);
    assert_eq!(seen(&mut f, 1).last(), Some(&Seen::Stage(e, 1)));
    f.host.think(&mut f.store, later(8_000));
    let shown = seen(&mut f, 1);
    let again = |seen: &Seen| matches!(seen, Seen::Body(at, _) | Seen::Stage(at, _) if *at == e);
    assert!(!shown.iter().any(again), "{shown:?}");

    // Riding the harvester over the three harvests the ready one alone.
    let riding = crate::world::actions::Riding {
        slot: Some(12),
        kind: 0,
        shown: Some(12),
        joins: true,
    };
    f.host.ride(&mut f.store, SessionId(1), riding);
    drain(&mut to_alice);
    let mut tick = TickGate::default()
        .tick(SessionId(1), &update([101.5, 41.0, 70.5]))
        .unwrap();
    tick.arrived = later(9_000);
    f.host.tick(tick);
    let shown = seen(&mut f, 1);
    assert_eq!(
        shown.first(),
        Some(&Seen::Cell(b, 64, 0x1090_0000)),
        "{shown:?}"
    );
    assert_eq!(shown.last(), Some(&Seen::Stage(b, 0)));
    assert_eq!(cabbages(&drain(&mut to_alice)).len(), 1);

    // The grown mushroom, broken, gives its chunk at its cell's centre.
    let destroy = BuildRequest::Destroy { pos: s };
    f.host
        .build(&mut f.store, SessionId(1), destroy, Instant::now());
    let chunk = (CHUNK.to_owned(), 41, true, vec![106.5, 41.5, 70.5]);
    assert_eq!(uncounted(&drain(&mut to_alice)), [chunk]);
    let held = f.host.registry().inventory(SessionId(1)).unwrap();
    assert!(held.count_of(CHUNK) > 0);
}

/// A heap gives compost, a Bobble Pod breaks for seeds, and alchemy recipe 17 teaches Evolving.
#[test]
fn a_heap_gives_compost_a_bobble_pod_breaks_for_seeds_and_the_last_alchemy_recipe_teaches_evolving()
{
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, AtSpawn, DamageInfo, Effect, EffectBase, EffectDetail, GemTiers,
        HitClamp, InlineEffect, ItemCatalog, ItemDef, Lockbox, Prefab, Prefabs, Projectile,
        RandomEffect, Recipe, RecipeBook, Ring, SpawnPrefabs, Spawner, Thrower, UnlockRule,
        UseKind, lockbox_rule,
    };
    use libretrv_world::abilities::AbilityInput;
    use libretrv_world::ability_entities::ShotHit;
    use libretrv_world::lootbox::{Karma, LootboxBook, LootboxData};
    use libretrv_world::mobs::{CREATURE_KIND, TICK};
    use libretrv_world::{MobKind, Position, Rotation, Strike};
    const HEAP: &str = "item/lootbox/gardening_packed_compost_01";
    const COMPOST: &str = "item/crafting/gardening/concentrated_compost";
    const POD: &str = "item/consumable/gardening_popper_01";
    const BULLET: &str = "abilities/item/gardening_popper_01_projectile";
    const POP: &str = "abilities/item/gardening_popper_01_explosion";
    const DRAW: &str = "abilities/item/gardening_popper_01_spawn_random";
    const SPAWN: &str = "abilities/item/gardening_popper_01_spawn_normal";
    const BOBBLE: &str = "npc/blastflower_gardening_popper_01";
    const SEEDS: &str = "item/plantseed/vegetable_seed_";
    let base = EffectBase {
        world_check: true,
        duration: -1.0,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let effect = |path: &str, component, detail| Prefab {
        path: path.into(),
        components: vec![component],
        effect: Some(Effect {
            component,
            base: base.clone(),
            detail,
        }),
        ..Prefab::default()
    };
    // The bullet's impact is a pop whose birth applies the draw of one spawn of a pod (FACT forms).
    let bullet = Prefab {
        path: BULLET.into(),
        components: vec![0x2E, 0xAE, 0x146],
        projectile: Some(Box::new(Projectile::default())),
        spawner: Some(Box::new(Spawner {
            prefab: POP.into(),
            owned: [true, true],
            ..Spawner::default()
        })),
        ..Prefab::default()
    };
    let pop = Prefab {
        path: POP.into(),
        components: vec![0x2E, 0x140],
        at_spawn: Some(AtSpawn {
            inline: vec![InlineEffect {
                class: "spawneffectseffect".into(),
                effects: vec![DRAW.into()],
                prefab: None,
            }],
            effects: Vec::new(),
        }),
        ..Prefab::default()
    };
    let draw = RandomEffect {
        entries: vec![(SPAWN.into(), 919.0)],
        as_hit: true,
        field_2: true,
        unique: false,
    };
    let ring = Ring {
        radius: 0.0,
        velocity: [0.0; 3],
        offset: [0.0; 3],
    };
    let spawn = SpawnPrefabs {
        spawn_type: 1,
        rank: -1,
        place: "Ring".into(),
        ring: Some(ring),
        prefabs: vec![BOBBLE.into()],
        flags: [true, true, false, false, false, false],
        ..SpawnPrefabs::default()
    };
    // MaxHealth 20, the damage taken factors at 1 and 1 a hit (FACT, the install's pods), its
    // health (0x02) leaving the pod's chain unread, as the install's.
    let mut stats = vec![0.0; 47];
    (stats[2], stats[11], stats[12]) = (20.0, 1.0, 1.0);
    let bobble = Prefab {
        path: BOBBLE.into(),
        components: vec![0x02, 0x0E],
        kind: CREATURE_KIND,
        tags: ["blastflower_gardening_popper_01", "pinata_abuse_prevention"]
            .map(Into::into)
            .into(),
        stats: Some(stats),
        clamp: Some(HitClamp {
            share: -1.0,
            most: 1,
            least: 0,
        }),
        ..Prefab::default()
    };
    let throw = AbilityUse {
        path: POD.into(),
        components: vec![0x72],
        kind: UseKind::Thrower(Thrower {
            bullet: BULLET.into(),
            speed: 5.0,
            gravity: -20.0,
            consumes: true,
            slow: 1.0,
            cost: 0.0,
            predicted: true,
            cooldown: 0.0,
            fuel: 0.0,
            field_22: false,
            masks: [Vec::new(), Vec::new()],
            charges: 1,
            charge: None,
        }),
        ..AbilityUse::default()
    };
    let free = UnlockRule {
        kind: lockbox_rule::FREE,
        tiers: (0, 2),
        costs: Vec::new(),
        step: 0,
        patron: 0,
    };
    let tiers = ["common", "uncommon", "rare"].map(|t| format!("lockbox_gardening_compost_01_{t}"));
    let stack = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let heap = ItemDef {
        lockbox: Some(Lockbox {
            rules: vec![free],
            tiers,
        }),
        ..stack(HEAP, "Items")
    };
    // Seventeen recipe items of the badge's tag, a recipe each, and the badge's recipe.
    let badge = &tuning().gardening;
    let tomes: Vec<String> = (1..=17).map(|n| format!("recipe_zq_tome_{n:02}")).collect();
    let tome = |key: &String| ItemDef {
        tags: vec![badge.badge_tag.clone()],
        teaches: vec![key.clone()],
        ..stack(&format!("item/recipe/{key}"), "Items")
    };
    let vegetables = "cabbage rainbowchard leek eggplant grape potato".split(' ');
    let vegetables = vegetables.map(|seed| stack(&format!("{SEEDS}{seed}"), "Building"));
    let mut items = vec![heap, stack(COMPOST, "Crafting"), stack(POD, "Items")];
    items.extend(vegetables.chain(tomes.iter().map(tome)));
    let items = ItemCatalog::from_items(items);
    let book = LootboxBook::load(&items, &GemTiers::default(), LootboxData::builtin());
    let recipe = |id: &String| Recipe {
        id: id.clone(),
        needs_unlock: true,
        ..Recipe::default()
    };
    let recipes = tomes.iter().chain([&badge.badge_recipe]).map(recipe);
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let prefabs = [
        bullet,
        pop,
        effect(DRAW, 0x226, EffectDetail::Random(draw)),
        effect(SPAWN, 0x11A, EffectDetail::Spawn(spawn)),
        bobble.clone(),
    ];
    // Over the roster's stand-ins.
    content.prefabs =
        Prefabs::from_prefabs(prefabs.into_iter().chain(content.prefabs.iter().cloned()));
    content.abilities = AbilityUses::from_uses([throw]).with_readiness(&content.prefabs);
    // The engine runs the throw as a piñata's (`Instance::bears_pinata`), not as a ready chain.
    assert!(!content.abilities.engine_ready(POD));
    let c = &content;
    let roster = c.data.roster().find(|(_, mob)| mob.prefab == BOBBLE);
    let (id, mob) = roster.unwrap();
    let tables = (&c.attacks, &c.swings, &c.keys, &c.shots);
    let kind = MobKind::of(mob, &bobble, &c.prefabs, tables, &c.data);
    content.mob_kinds.insert(id, kind);
    content.recipes = RecipeBook::from_recipes(recipes);
    let content = content.with_items(items).with_lootboxes(book);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let give = |f: &mut Fixture, path: &str| {
        let stack = [libretrv_world::ItemStack::new(path, 1)];
        let actor = Actor::server();
        f.host
            .grant_items(&mut f.store, actor, "test", alice, &stack, "test")
            .unwrap();
        let held = f.host.registry.inventory(SessionId(1)).unwrap();
        let found = held.items().find(|(.., slot)| slot.item.prefab == path);
        let (bag, _, slot) = found.unwrap();
        (slot.item.id, bag.index())
    };

    // The heap, on the common tier its dice draw.
    let (item, bag) = give(&mut f, HEAP);
    let mut karma = Karma::new();
    let opened = f.host.registry.open_box(
        SessionId(1),
        item.0 as i64,
        bag,
        lockbox_rule::FREE,
        (&mut karma, false),
        1,
    );
    let reward = opened.unwrap().into_iter().find_map(|out| match out.event {
        WorldEvent::LockboxOpened { reward, .. } => Some(reward),
        _ => None,
    });
    let reward = reward.map(|r| (r.prefab, r.count, r.tier));
    assert_eq!(reward, Some((COMPOST.to_owned(), 1, 0)));

    // The pod, thrown at the ground, bears one Bobble Pod.
    let (item, container) = give(&mut f, POD);
    let now = Instant::now();
    let begin = AbilityInput::Begin {
        item: item.0,
        counter: 1,
        path: POD.to_owned(),
        hit: ShotHit::Full,
    };
    let thrown = AbilityInput::Throw {
        item: item.0,
        counter: 1,
        direction: [1.0, -1.0, 0.0],
        container,
    };
    let registry = &mut f.host.registry;
    let mut events = registry.ability_input(SessionId(1), begin, now);
    events.extend(registry.ability_input(SessionId(1), thrown, now));
    for tick in 1..=25 {
        events.extend(registry.tick(now + TICK * tick));
    }
    let born: Vec<_> = (events.iter())
        .filter_map(|out| match &out.event {
            WorldEvent::MobSpawned(view) => Some((view.kind.clone(), view.position)),
            _ => None,
        })
        .collect();
    let [(kind, [x, y, z])] = &born[..] else {
        panic!("not one pod born: {born:?}");
    };
    assert_eq!(kind, "bobble_pod");
    let at = Position::new(x - 1.0, *y, *z);
    registry
        .move_player(SessionId(1), at, Rotation::default(), [0.0; 3])
        .unwrap();
    let blow = DamageInfo {
        flat: 1_000_000,
        ..DamageInfo::DEFAULT
    };
    let mut cubes = Vec::new();
    for hit in 1..=20 {
        let at = now + Duration::from_secs(2) + Duration::from_millis(500 * hit);
        let struck = registry.strike(SessionId(1), Strike::Ability, Some(&blow), at, &|_| true);
        for out in struck.unwrap().events {
            if let WorldEvent::LootCollected(cube) = out.event {
                assert_eq!(hit, 20, "a cube before the 20th hit");
                cubes.push((cube.owner, cube.prefab, cube.count));
            }
        }
    }
    // At least her vegetable seed, and nothing the pod's rows cannot give, whatever the dice.
    let data = LootboxData::builtin();
    let rolls = &data.pinatas.tags["blastflower_gardening_popper_01"];
    let mut rows: Vec<_> = rolls.anyone.iter().chain(&rolls.thrower).collect();
    let mut given = BTreeSet::new();
    while let Some(row) = rows.pop() {
        given.extend(row.item.clone());
        rows.extend(row.table.iter().flat_map(|table| &data.tables[table].rows));
    }
    let seed = |(owner, prefab, count): &(EntityId, String, u32)| {
        (*owner, prefab.starts_with(SEEDS), *count) == (EntityId(41), true, 1)
    };
    assert!(cubes.iter().any(seed), "{cubes:?}");
    assert!(
        cubes.iter().all(|(_, prefab, _)| given.contains(prefab)),
        "{cubes:?}"
    );

    // The alchemy recipe items: the 16th learnt teaches its own, the 17th the badge's too.
    let mut known = |f: &mut Fixture, tome: &str| {
        let (item, _) = give(f, &format!("item/recipe/{tome}"));
        drain(&mut to_alice);
        f.host
            .consume_item(&mut f.store, SessionId(1), item.0 as i64);
        let own = drain(&mut to_alice);
        let updates = own
            .iter()
            .filter(|m| wire::WorldEntityUpdate::from_raw(m).is_ok());
        let updates = updates.filter_map(|m| update_components(m).pop());
        let lists = updates.filter(|(wire, _)| *wire == 0x1bc);
        let mut lists = lists.filter_map(|(_, body)| known_recipes(&body));
        lists.next_back().unwrap()
    };
    for tome in &tomes[..16] {
        let list = known(&mut f, tome);
        assert_eq!(list.last(), Some(tome), "{list:?}");
    }
    let list = known(&mut f, &tomes[16]);
    let evolving = list.contains(&badge.badge_recipe);
    assert!(evolving && list.contains(&tomes[16]), "{list:?}");
}

/// A throw of a creature the world does not bear keeps its item.
#[test]
fn a_throw_of_a_creature_the_world_does_not_bear_keeps_its_item() {
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, AtSpawn, Effect, EffectBase, EffectDetail, InlineEffect,
        ItemCatalog, ItemDef, Prefab, Prefabs, Projectile, Ring, SpawnPrefabs, Spawner, Thrower,
        UseKind,
    };
    use libretrv_world::abilities::AbilityInput;
    use libretrv_world::mobs::CREATURE_KIND;
    const BALL: &str = "item/consumable/zq_flowerball";
    const SHELL: &str = "abilities/item/zq_flowerball_projectile";
    const POP: &str = "abilities/item/zq_flowerball_explosion";
    const SPAWN: &str = "abilities/item/zq_flowerball_spawn";
    const BUG: &str = "npc/zq_flowerbug";
    let shell = Prefab {
        path: SHELL.into(),
        components: vec![0x2E, 0xAE, 0x146],
        projectile: Some(Box::new(Projectile::default())),
        spawner: Some(Box::new(Spawner {
            prefab: POP.into(),
            owned: [true, true],
            ..Spawner::default()
        })),
        ..Prefab::default()
    };
    // Its impact's birth spawns a creature of no piñata's tag, whose health (0x02) leaves the
    // chain unread.
    let pop = Prefab {
        path: POP.into(),
        components: vec![0x2E, 0x140],
        at_spawn: Some(AtSpawn {
            inline: vec![InlineEffect {
                class: "spawneffectseffect".into(),
                effects: vec![SPAWN.into()],
                prefab: None,
            }],
            effects: Vec::new(),
        }),
        ..Prefab::default()
    };
    let ring = Ring {
        radius: 0.0,
        velocity: [0.0; 3],
        offset: [0.0; 3],
    };
    let detail = EffectDetail::Spawn(SpawnPrefabs {
        spawn_type: 1,
        place: "Ring".into(),
        ring: Some(ring),
        prefabs: vec![BUG.into()],
        ..SpawnPrefabs::default()
    });
    let base = EffectBase {
        world_check: true,
        duration: -1.0,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let spawn = Prefab {
        path: SPAWN.into(),
        components: vec![0x11A],
        effect: Some(Effect {
            component: 0x11A,
            base,
            detail,
        }),
        ..Prefab::default()
    };
    let bug = Prefab {
        path: BUG.into(),
        components: vec![0x02, 0x0E],
        kind: CREATURE_KIND,
        ..Prefab::default()
    };
    let throw = AbilityUse {
        path: BALL.into(),
        components: vec![0x72],
        kind: UseKind::Thrower(Thrower {
            bullet: SHELL.into(),
            speed: 5.0,
            gravity: -20.0,
            consumes: true,
            slow: 1.0,
            cost: 0.0,
            predicted: true,
            cooldown: 0.0,
            fuel: 0.0,
            field_22: false,
            masks: [Vec::new(), Vec::new()],
            charges: 1,
            charge: None,
        }),
        ..AbilityUse::default()
    };
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let prefabs = [shell, pop, spawn, bug].into_iter();
    content.prefabs = Prefabs::from_prefabs(prefabs.chain(content.prefabs.iter().cloned()));
    content.abilities = AbilityUses::from_uses([throw]).with_readiness(&content.prefabs);
    assert!(!content.abilities.engine_ready(BALL));
    let ball = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(BALL)
    };
    let content = content.with_items(ItemCatalog::from_items(vec![ball]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let stack = [libretrv_world::ItemStack::new(BALL, 2)];
    f.host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    let (bag, _, slot) = held.items().find(|(.., s)| s.item.prefab == BALL).unwrap();
    let (item, container) = (slot.item.id.0, bag.index());
    drain(&mut to_alice);

    let t0 = Instant::now();
    push(&f, begin(item, 1, BALL), t0);
    let direction = [1.0, -1.0, 0.0];
    let thrown = AbilityInput::Throw {
        item,
        counter: 1,
        direction,
        container,
    };
    push(&f, thrown, t0);
    f.host.drain_inbox(&mut f.store, SessionId(1));
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 1)));
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(held.count_of(BALL), 2);
}

/// A grapple fires at its release, its attach holds, and a miss costs no full cooldown.
#[test]
fn a_grapple_fires_at_its_release_its_attach_holds_and_a_miss_costs_no_cooldown() {
    use libretrv_content::tables::{AbilityUse, AbilityUses, AtSpawn, Effect, EffectBase};
    use libretrv_content::tables::{
        EffectDetail, GRAPPLE_USE, Grapple, GrappleAttach, InlineEffect,
    };
    use libretrv_content::tables::{Prefab, Prefabs, Spawner, UseKind, prefab_key};
    use libretrv_world::abilities::AbilityInput;
    let [hook, attach] = ["hook", "attach"].map(|name| prefab_key(&format!("abilities/zq/{name}")));
    let (mut f, mut to_alice, _to_bob, item, path) = engine_fixture_with(|path, content| {
        let base = EffectBase {
            world_check: true,
            duration: -1.0,
            player_factor: 1.0,
            unique: false,
            immunity: Vec::new(),
            removable: false,
            factor: 1.0,
        };
        let detail = EffectDetail::GrappleAttach(GrappleAttach {
            slot_types: vec![19],
            takes_off: false,
        });
        let effect = Some(Effect {
            component: 0x27E,
            base,
            detail,
        });
        let held = Prefab {
            path: format!("{attach}#0"),
            components: vec![0x27E],
            effect,
            ..Prefab::default()
        };
        let inline = vec![InlineEffect {
            class: "grappleattachedeffect".into(),
            effects: Vec::new(),
            prefab: Some(Box::new(held)),
        }];
        let spawner = Some(Box::new(Spawner {
            prefab: attach.clone(),
            ..Spawner::default()
        }));
        let at_spawn = Some(AtSpawn {
            inline,
            effects: Vec::new(),
        });
        let made = [
            Prefab {
                path: hook.clone(),
                spawner,
                ..wearing_bullet()
            },
            Prefab {
                path: attach.clone(),
                components: vec![0x2E, 0x140, 0x142],
                lifetime: Some(8.0),
                at_spawn,
                ..Prefab::default()
            },
        ];
        content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(made));
        let kind = UseKind::Grapple(Grapple {
            speed: 80.0,
            life: 0.6,
            cost: -8,
            cooldown: 6.0,
            unheld: 1.0,
            pull_speed: 35.0,
            hook: hook.clone(),
            pays_always: true,
            miss_cut: Some(0.0),
            unread: false,
        });
        let grapple = AbilityUse {
            path: prefab_key(path),
            components: vec![GRAPPLE_USE],
            slot_type: Some(19),
            kind,
            ..AbilityUse::default()
        };
        content.abilities = AbilityUses::from_uses([grapple]).with_readiness(&content.prefabs);
    });
    let t0 = Instant::now();
    let origin = [f.spawn[0], f.spawn[1] + 1.0, f.spawn[2]];
    let shot = |counter, direction| AbilityInput::Shot {
        counter,
        origin,
        direction,
    };
    let end = |counter| AbilityInput::End {
        counter,
        path: path.clone(),
        until: None,
    };
    // Each 40 ms tick from `from` to `to` (ms), the inputs of each pushed first, with what Alice
    // was told by it.
    let mut run = |f: &mut Fixture, inputs: &[(u64, AbilityInput)], from: u64, to: u64| {
        let mut told = Vec::new();
        for at in (from..=to).step_by(40) {
            let now = t0 + Duration::from_millis(at);
            for (_, input) in inputs.iter().filter(|(when, _)| *when == at) {
                push(f, input.clone(), now);
                f.host.drain_inbox(&mut f.store, SessionId(1));
            }
            f.host.think(&mut f.store, now);
            told.extend(drain(&mut to_alice).into_iter().map(|m| (at, m)));
        }
        told
    };
    let spawned =
        |told: &[(u64, RawMessage)], prefab: &str| -> Vec<(u64, wire::WorldSpawnEntity)> {
            (told.iter())
                .filter_map(|(at, m)| Some((*at, wire::WorldSpawnEntity::from_raw(m).ok()?)))
                .filter(|(_, spawn)| spawn.asset_path.as_deref() == Some(prefab))
                .collect()
        };
    let gone = |told: &[(u64, RawMessage)], spawn: &wire::WorldSpawnEntity| {
        let mut gone = told
            .iter()
            .filter(|(_, m)| reading::parse_object_despawn(m) == spawn.entity_id);
        gone.next().map(|(at, _)| *at)
    };
    let complete = protocol::cooldown_complete(41, bytes::Bytes::from(path.clone()), "", "");
    let completed = |told: &[(u64, RawMessage)]| -> Vec<u64> {
        (told.iter())
            .filter(|(_, m)| *m == complete)
            .map(|(at, _)| *at)
            .collect()
    };
    // The first: its origin and release together 1.12 s after its begin, at the ground 10 ahead.
    let down = [1.0, -0.1, 0.0];
    let inputs = [
        (0, begin(item, 1, &path)),
        (1_120, shot(1, down)),
        (1_120, end(1)),
    ];
    let told = run(&mut f, &inputs, 0, 7_200);
    let [(1_120, spawn)] = &spawned(&told, &hook)[..] else {
        panic!("not one hook at the release");
    };
    let draw = libretrv_world::abilities::Prediction::new(41).next_u64() as i64;
    assert_eq!(
        (spawn.owner_entity_id, spawn.unknown_7),
        (Some(41), Some(draw))
    );
    let [(held, at)] = &spawned(&told, &attach)[..] else {
        panic!("not one attach");
    };
    assert!((1_120..=1_120 + 125 + 40).contains(held), "{held}");
    let carrier = b"abilities/npc/affixes/affix";
    assert!(at.owner_entity_id.is_none() && at.entity.windows(27).any(|w| w == carrier));
    assert_eq!(gone(&told, spawn), Some(held + 40));
    // Within a tick of 6 s after the release: a start's tick takes its whole step.
    let [done] = completed(&told)[..] else {
        panic!("not one completion");
    };
    assert!((7_080..=7_120).contains(&done), "{done}");
    // A release with no origin: its origin 0.6 s after it fires nothing.
    let inputs = [
        (7_400, begin(item, 2, &path)),
        (7_600, end(2)),
        (8_200, shot(2, down)),
    ];
    let told = run(&mut f, &inputs, 7_240, 8_400);
    assert!(spawned(&told, &hook).is_empty());
    assert_eq!(completed(&told), [8_120]);
    // Into open air: its hook goes at its life, its cooldown at the first tick past 1 s after its
    // fire.
    let up = [0.0, 1.0, 0.0];
    let inputs = [
        (8_800, begin(item, 3, &path)),
        (9_000, shot(3, up)),
        (9_000, end(3)),
    ];
    let told = run(&mut f, &inputs, 8_440, 10_200);
    let [(9_000, spawn)] = &spawned(&told, &hook)[..] else {
        panic!("not one hook at the release");
    };
    assert_eq!(gone(&told, spawn), Some(9_640));
    assert!(spawned(&told, &attach).is_empty());
    assert_eq!(completed(&told), [10_040]);
}

/// A rewards claim that does not fit waits in the window, stored Unclaimed.
#[test]
fn a_rewards_claim_that_does_not_fit_waits_in_the_window() {
    use crate::world::content::{Catalog, Claiming, PlayerBuilder, StoreData};
    use libretrv_content::tables::{Claim, Claims, ItemCatalog, ItemDef};
    use libretrv_entity::{Change, Obj, ObjectBuilder, UpdateView, Val};
    use libretrv_world::inventory::ContainerKind;

    const PINATA: &str = "item/pinata_starbar_notrade";
    const JUNK: &str = "item/equipment/zq_junk";
    let pinata = Obj::new().with(0, Val::Str(PINATA.into()));
    let pinata = Val::List(vec![Val::Obj(pinata.with(1, Val::Int(1)))]);
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    object.set_in(1, 0, pinata).unwrap();
    let template = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(PINATA.into(), 1)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    let item = |path: &str, stackable| ItemDef {
        category: "Items".into(),
        stackable,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![item(PINATA, true), item(JUNK, false)]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    content.claims = Claims::from_claims([("zq_pinata".to_owned(), template)]);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let junk: Vec<_> = (0..150)
        .map(|slot| libretrv_store::ItemRow {
            container: ContainerKind::Adventure.index(),
            slot,
            prefab: JUNK.into(),
            count: 1,
            data: None,
        })
        .collect();
    f.store.items().write(alice, &junk, &[]).unwrap();
    let _alice = f.join(1, alice, 41);

    let keys = ["zq_pinata".to_owned()];
    let gave = f
        .host
        .give_claim(&mut f.store, alice, &keys, Claiming::Items, &[]);
    let gave = gave.unwrap();
    assert!(gave.update.is_none());
    let added = protocol::delta_update(41, &gave.added.unwrap());
    let run = added.field(1).unwrap().value.as_bytes().unwrap();
    let view = UpdateView::parse(run).unwrap();
    let claims = view.component(protocol::CLAIMS_COMPONENT).unwrap();
    let entries = claims.patch(0, 0).unwrap().entries;
    let [(_, Change::Replace(Val::Obj(element)) | Change::Update(Val::Obj(element)))] =
        &entries[..]
    else {
        panic!("not one claim added: {entries:?}");
    };
    let Some(Val::Obj(claim)) = element.get(0, 1) else {
        panic!("no claim in {element:?}");
    };
    let shown = (claim.get(0, 2), claim.get(0, 11));
    assert_eq!(shown, (Some(&Val::Int(0)), Some(&Val::Bool(false))));
    let stored = f.store.claims().list(alice).unwrap();
    let stored: Vec<_> = stored.iter().map(|row| (row.state, row.shown)).collect();
    assert_eq!(stored, [(0, true)]);
    let held = f.store.items().load(alice).unwrap();
    assert!(held.iter().all(|row| row.prefab != PINATA));
}

/// Quest chests fill the Star Bars of everyone in the dungeon: a small chest +6 up to the day's
/// cap of 42, then +2 (OBSERVED, the new-account capture's 10 chests ending at 48), the 11th
/// filling the bar and paying its tier.
#[test]
fn quest_chests_fill_the_star_bars_of_everyone_in_the_dungeon_past_the_daily_cap() {
    use libretrv_content::tables::{Claim, Claims, StarBarTiers};
    use libretrv_entity::{ComponentView, ObjectBuilder, Val};
    use libretrv_world::dungeon_runs::{ChestRole, stand};
    let tiers = (1..=5).map(|n| (format!("zq_bar_{n}"), format!("zq_bar_patron_{n}")));
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    content.star_bar = StarBarTiers {
        tiers: tiers.collect(),
    };
    // The first tier's claim, paid at once: 500 cubits.
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let tier = Claim {
        kind: "ClaimPrefab".into(),
        points: 500,
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    content.claims = Claims::from_claims([("zq_bar_1".to_owned(), tier)]);
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let players = crate::world::content::PlayerBuilder::synthetic();
    let content = f.host.registry().content();
    let store_data = crate::world::content::StoreData::builtin();
    let catalog = crate::world::content::Catalog::load(class_page(), store_data, content, &players);
    f.host.set_catalog(Arc::new(catalog.unwrap()));
    // Wednesday 2026-11-04 12:00 UTC; the day ends on Thursday at 11:00.
    const THURSDAY: i64 = 1_793_876_400_000;
    let start = Instant::now();
    f.host.registry.set_wall_clock(start, 1_793_793_600_000);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let inside = stand(dungeon.spots()[0].1);
    let names = ["Alice", "Bob", "Carol"];
    let mut readers = Vec::new();
    for (n, name) in (1..).zip(names) {
        let account = f.account(name);
        readers.push(f.join(n, account, 40 + n).0);
        let x = if n == 3 { inside[0] + 60.0 } else { inside[0] };
        f.moved(n, [x, inside[1], inside[2]]);
    }
    let alice = f.host.members[&SessionId(1)].account;
    // Each 0x148 update a reader was sent, its fields.
    let bars = |reader: &mut OutboxReader| -> Vec<Vec<(u64, Val)>> {
        let updates = drain(reader)
            .into_iter()
            .flat_map(|m| update_components(&m));
        let bars = updates.filter(|(wire, _)| *wire == protocol::STAR_BAR_COMPONENT);
        bars.map(|(wire, body)| {
            let delta = ComponentView::parse_delta(wire, &body).unwrap();
            let fields = delta.fields(0).into_iter();
            fields
                .map(|num| (num, delta.get(0, num).unwrap()))
                .collect()
        })
        .collect()
    };
    for reader in &mut readers {
        drain(reader);
    }
    let chest = |f: &mut Fixture, role| {
        let broken = WorldEvent::ChestBroken {
            role,
            at: inside,
            biome: None,
        };
        let broken = libretrv_world::Outgoing::new(SessionId(1), broken);
        f.host.route_with_progress(&mut f.store, vec![broken]);
    };
    let stars = |n: i64| vec![(0, Val::Int(n))];
    for _ in 0..10 {
        chest(&mut f, ChestRole::Lair);
    }
    let gains = [6, 12, 18, 24, 30, 36, 42, 44, 46, 48];
    for reader in &mut readers[..2] {
        assert_eq!(bars(reader), gains.map(stars));
    }
    assert_eq!(bars(&mut readers[2]), Vec::<Vec<_>>::new());
    // The 11th reaches 50: the bar fills and shows the second tier next.
    chest(&mut f, ChestRole::Lair);
    let next = Val::Str("zq_bar_2".into());
    let filled = vec![(0, Val::Int(0)), (5, next.clone()), (6, Val::Int(1))];
    for reader in &mut readers[..2] {
        assert_eq!(bars(reader), std::slice::from_ref(&filled));
    }

    f.host.leave(&mut f.store, SessionId(1));
    let (mut to_alice, _) = f.join(4, alice, 44);
    let profile = f.host.own_profile(&mut f.store, SessionId(4)).unwrap();
    let ids = OwnIds {
        entity: 44,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
    let bar = entity.component(protocol::STAR_BAR_COMPONENT).unwrap();
    let entered = [0, 2, 5, 6].map(|num| bar.get(0, num));
    let key = Val::Str("zq_bar_1".into());
    let wanted = [Val::Int(0), Val::Int(50), next, Val::Int(1)];
    assert_eq!(entered, wanted.map(Some));

    drain(&mut to_alice);
    let thursday = start + Duration::from_millis(100);
    f.host.registry.set_wall_clock(thursday, THURSDAY);
    f.host.think(&mut f.store, thursday);
    let anew = vec![(0, Val::Int(0)), (5, key), (6, Val::Int(0))];
    assert_eq!(bars(&mut to_alice), [anew]);
}

/// A full Star Bar pays its tier in one frame.
#[test]
fn a_full_star_bar_pays_its_tier_in_one_frame() {
    use crate::world::content::{Catalog, Cost, PlayerBuilder, StoreData};
    use libretrv_content::tables::{Claim, Claims, ItemCatalog, ItemDef, StarBarTiers};
    use libretrv_entity::{Change, ObjectBuilder, UpdateView, Val};
    use libretrv_world::dungeon_runs::{ChestRole, stand};

    const DRAGONITE: &str = "item/crafting/dragondiamond";
    // A tier's claim, paid at once: its cubits and a Diamond Dragonite.
    let tier = |key: &str, points| {
        let mut object = ObjectBuilder::new("claimprefab").unwrap();
        object.set_in(0, 11, Val::Bool(true)).unwrap();
        let claim = Claim {
            kind: "ClaimPrefab".into(),
            points,
            items: vec![(DRAGONITE.into(), 1)],
            object: object.encode(),
            auto: true,
            ..Claim::default()
        };
        (key.to_owned(), claim)
    };
    let claims = [
        tier("zq_bar_1", 500),
        tier("zq_bar_patron_1", 1_500),
        tier("zq_bar_2", 100),
    ];
    let dragonite = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(DRAGONITE)
    };
    let items = ItemCatalog::from_items(vec![dragonite]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let tiers = (1..=5).map(|n| (format!("zq_bar_{n}"), format!("zq_bar_patron_{n}")));
    content.star_bar = StarBarTiers {
        tiers: tiers.collect(),
    };
    content.claims = Claims::from_claims(claims);
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog.clone()));
    // Wednesday 2026-11-04 12:00 UTC; the day ends on Thursday at 11:00.
    const THURSDAY: i64 = 1_793_876_400_000;
    let wednesday = 1_793_793_600_000;
    f.host.registry.set_wall_clock(Instant::now(), wednesday);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let inside = stand(dungeon.spots()[0].1);
    let mut readers = Vec::new();
    for (n, name) in (1..).zip(["Alice", "Bob", "Carol"]) {
        let account = f.account(name);
        let paid = serde_json::Value::from(THURSDAY);
        if n == 3 {
            let mut profile = f.store.profile();
            profile
                .set_extras(account, &[("daily_claim", &paid)])
                .unwrap();
        }
        readers.push(f.join(n, account, 40 + n).0);
        f.moved(n, inside);
        let stars = DailySet {
            stars: Some(46),
            ..DailySet::default()
        };
        let set = f.host.set_daily(&mut f.store, admin, account, stars);
        set.unwrap();
    }
    let bob = f.host.members[&SessionId(2)].account;
    let pass = catalog.product("TROVE_PATRON_30").unwrap();
    drop(drain(&mut readers[1]));
    let patron = f
        .host
        .grant_product(&mut f.store, bob, pass, Cost::Admin(admin));
    patron.unwrap();
    // Bob's bar shows the Patron's next reward at once.
    let shown: Vec<_> = (drain(&mut readers[1]).iter())
        .filter(|message| message.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .filter_map(|message| {
            parse(message)
                .component(protocol::STAR_BAR_COMPONENT)?
                .get(0, 5)
        })
        .collect();
    assert_eq!(shown, [Val::Str("zq_bar_patron_1".into())]);
    readers.iter_mut().for_each(|reader| drop(drain(reader)));
    let broken = WorldEvent::ChestBroken {
        role: ChestRole::Large,
        at: inside,
        biome: None,
    };
    let broken = libretrv_world::Outgoing::new(SessionId(1), broken);
    f.host.route_with_progress(&mut f.store, vec![broken]);

    fn parse(message: &RawMessage) -> UpdateView<'_> {
        UpdateView::parse(message.field(1).unwrap().value.as_bytes().unwrap()).unwrap()
    }
    // A reader's own frames, which must be one, beside the other players' bag updates its world
    // sees: its event, the goods' cubits, then the last update's 0x148 fields and the key and
    // state of each claim it adds.
    let told = |reader: &mut OutboxReader, own: u64| {
        let frames = drain_frames(reader);
        let own = Some(i128::from(own));
        let is_own = |message: &RawMessage| message.field(0).and_then(|f| f.value.as_int()) == own;
        let mut mine = frames.iter().filter(|frame| frame.iter().any(is_own));
        let [event, goods, last] = &mine.next()?[..] else {
            return None;
        };
        assert!(mine.next().is_none(), "one own frame");
        let event = wire::WorldNetEvent::from_raw(event).unwrap().event_name;
        let cubits = parse(goods).component(protocol::STORE_COMPONENT)?.get(0, 1);
        let (last, bar) = (parse(last), protocol::STAR_BAR_COMPONENT);
        let bar = last.component(bar)?;
        let bar: Vec<_> = (bar.fields(0).into_iter())
            .map(|num| (num, bar.get(0, num)))
            .collect();
        let claims = last
            .component(protocol::CLAIMS_COMPONENT)?
            .patch(0, 0)?
            .entries;
        let claims = claims.into_iter().filter_map(|(_, change)| match change {
            Change::Replace(Val::Obj(element)) => match element.get(0, 1)? {
                Val::Obj(claim) => Some((claim.get(0, 10)?.clone(), claim.get(0, 2)?.clone())),
                _ => None,
            },
            _ => None,
        });
        Some((event, cubits, bar, claims.collect::<Vec<_>>()))
    };
    let key = |key: &str| Val::Str(key.into());
    let wanted = [
        (500, "zq_bar_2", 1, "zq_bar_1"),
        (1_500, "zq_bar_patron_2", 1, "zq_bar_patron_1"),
        (100, "zq_bar_3", 2, "zq_bar_2"),
    ];
    for ((reader, own), (cubits, next, fills, paid)) in readers.iter_mut().zip(41..).zip(wanted) {
        let bar = [(0, Val::Int(6)), (5, key(next)), (6, Val::Int(fills))];
        let filled = (
            "GrantStarBarRewards".to_owned(),
            Some(Val::Int(cubits)),
            bar.map(|(num, value)| (num, Some(value))).into(),
            vec![(key(paid), Val::Int(2))],
        );
        assert_eq!(told(reader, own), Some(filled));
    }
}

/// A quest chest charges the tome on the bar beside the Star Bar.
#[test]
fn a_quest_chest_charges_the_tome_on_the_bar_beside_the_star_bar() {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_content::tables::{Claim, Claims, ItemCatalog, ItemDef, TomeDef};
    use libretrv_entity::{ComponentView, Val};
    use libretrv_world::dungeon_runs::{ChestRole, stand};

    let tome = |n: u32, reward: &str| ItemDef {
        tome: Some(TomeDef {
            cap: 20_000,
            legendary: false,
            reward: reward.into(),
        }),
        ..ItemDef::new(&format!("collections/tome/{SYNTHETIC_MARK}_{n}"))
    };
    let items = ItemCatalog::from_items(vec![tome(1, "zq_tome_flux"), tome(2, "zq_tome_pinata")]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    content.claims = Claims::from_claims([("zq_tome_flux".to_owned(), Claim::default())]);
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    // Wednesday 2026-11-04 12:00 UTC, in the week from Monday 2026-11-02 11:00 UTC.
    const WEEK: i64 = 1_793_617_200_000;
    f.host
        .registry
        .set_wall_clock(Instant::now(), 1_793_793_600_000);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let inside = stand(dungeon.spots()[0].1);
    let alice = f.account("Alice");
    f.own_all(alice);
    let stored = serde_json::json!({
        "charge": 100, "auto": 0, "week": WEEK - 7 * 86_400_000,
        "cooling": [format!("collections/tome/{SYNTHETIC_MARK}_old")],
    });
    let mut profile = f.store.profile();
    profile.set_extras(alice, &[("tomes", &stored)]).unwrap();
    let mut readers = vec![f.join(1, alice, 41).0];
    let bob = f.account("Bob");
    f.own_all(bob);
    readers.push(f.join(2, bob, 42).0);
    let second = format!("collections/tome/{SYNTHETIC_MARK}_2");
    f.host
        .equip(&mut f.store, SessionId(2), 8, &second)
        .unwrap();
    for n in 1..=2 {
        f.moved(n, inside);
    }

    let profile = f.host.own_profile(&mut f.store, SessionId(1)).unwrap();
    let ids = OwnIds {
        entity: 41,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
    let bars = entity.component(protocol::TOMES_COMPONENT).unwrap();
    let entered = [0, 2, 3].map(|num| bars.get(0, num));
    let wanted = [Val::Int(100), Val::I64(WEEK), Val::List(Vec::new())];
    assert_eq!(entered, wanted.map(Some));

    for reader in &mut readers {
        drain(reader);
    }
    let broken = WorldEvent::ChestBroken {
        role: ChestRole::Large,
        at: inside,
        biome: None,
    };
    let broken = libretrv_world::Outgoing::new(SessionId(1), broken);
    f.host.route_with_progress(&mut f.store, vec![broken]);
    // Each entity update a reader was sent, the 0x148 and 0x66 fields in it.
    let bars = |reader: &mut OutboxReader| -> Vec<Vec<(u64, u64, Val)>> {
        let updates = drain(reader).into_iter();
        let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
        let bars = updates.map(|m| {
            let wanted = [protocol::STAR_BAR_COMPONENT, protocol::TOMES_COMPONENT];
            let parts = update_components(&m).into_iter();
            let parts = parts.filter(|(wire, _)| wanted.contains(wire));
            let fields = parts.flat_map(|(wire, body)| {
                let delta = ComponentView::parse_delta(wire, &body).unwrap();
                let nums = delta.fields(0).into_iter();
                nums.map(|num| (wire, num, delta.get(0, num).unwrap()))
                    .collect::<Vec<_>>()
            });
            fields.collect::<Vec<_>>()
        });
        bars.filter(|fields| !fields.is_empty()).collect()
    };
    let stars = (protocol::STAR_BAR_COMPONENT, 0, Val::Int(10));
    let charge = (protocol::TOMES_COMPONENT, 0, Val::Int(2_147));
    assert_eq!(bars(&mut readers[0]), [vec![stars.clone(), charge]]);
    assert_eq!(bars(&mut readers[1]), [vec![stars]]);
}

/// A full tome pays its claim, and a legendary one sleeps until the week turns.
#[test]
fn a_full_tome_pays_its_claim_and_a_legendary_one_sleeps_until_the_week_turns() {
    use crate::world::content::{Catalog, PlayerBuilder, SYNTHETIC_MARK, StoreData};
    use libretrv_content::tables::{Claim, Claims, ItemCatalog, ItemDef, TomeDef};
    use libretrv_entity::{Change, ObjectBuilder, UpdateView, Val};
    use libretrv_world::dungeon_runs::{ChestRole, stand};

    const COINS: &str = "item/currency/coin_bomb_legacy";
    let path = format!("collections/tome/{SYNTHETIC_MARK}_1");
    let tome = ItemDef {
        tome: Some(TomeDef {
            cap: 20_000,
            legendary: true,
            reward: "zq_tome_coin".into(),
        }),
        ..ItemDef::new(&path)
    };
    let coins = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(COINS)
    };
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let claim = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(COINS.into(), 25)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    let items = ItemCatalog::from_items(vec![tome, coins]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    content.claims = Claims::from_claims([("zq_tome_coin".to_owned(), claim)]);
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    // Wednesday 2026-11-04 12:00 UTC; the week turns on Monday 2026-11-09 at 11:00.
    const MONDAY: i64 = 1_794_222_000_000;
    f.host
        .registry
        .set_wall_clock(Instant::now(), 1_793_793_600_000);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let inside = stand(dungeon.spots()[0].1);
    let alice = f.account("Alice");
    f.own_all(alice);
    let (mut reader, _) = f.join(1, alice, 41);
    f.moved(1, inside);
    let set = TomeSet {
        charge: Some(19_000),
        ..TomeSet::default()
    };
    f.host.set_tome(&mut f.store, admin, alice, set).unwrap();
    drain(&mut reader);
    let chest = |f: &mut Fixture| {
        let broken = WorldEvent::ChestBroken {
            role: ChestRole::Large,
            at: inside,
            biome: None,
        };
        let broken = libretrv_world::Outgoing::new(SessionId(1), broken);
        f.host.route_with_progress(&mut f.store, vec![broken]);
    };
    fn parse(message: &RawMessage) -> UpdateView<'_> {
        UpdateView::parse(message.field(1).unwrap().value.as_bytes().unwrap()).unwrap()
    }
    // Alice's own frames: each one's event, its params and its field 4, then its last update's
    // 0x66 fields and the key and state of each claim it adds.
    let told = |reader: &mut OutboxReader| {
        let frames = drain_frames(reader);
        let is_own = |message: &RawMessage| {
            message.field(0).and_then(|field| field.value.as_int()) == Some(41)
        };
        let mine = frames.into_iter().filter(|frame| frame.iter().any(is_own));
        let mine = mine.map(|frame| {
            let event = wire::WorldNetEvent::from_raw(&frame[0]).unwrap();
            let params = net_event::parse_params(&event.params.bytes).unwrap();
            let last = parse(frame.last().unwrap());
            let tomes = last.component(protocol::TOMES_COMPONENT).map(|bars| {
                let nums = bars.fields(0).into_iter();
                nums.map(|num| (num, bars.get(0, num).unwrap()))
                    .collect::<Vec<_>>()
            });
            let claims = last.component(protocol::CLAIMS_COMPONENT);
            let claims = claims.and_then(|claims| claims.patch(0, 0)).into_iter();
            let claims = claims
                .flat_map(|patch| patch.entries)
                .filter_map(|(_, change)| {
                    let Change::Replace(Val::Obj(element)) = change else {
                        return None;
                    };
                    let Some(Val::Obj(claim)) = element.get(0, 1) else {
                        return None;
                    };
                    Some((claim.get(0, 10)?.clone(), claim.get(0, 2)?.clone()))
                });
            (
                event.event_name,
                params,
                event.event_constant,
                frame.len(),
                tomes,
                claims.collect(),
            )
        });
        mine.collect::<Vec<(String, Vec<Param>, Option<u32>, usize, Option<_>, Vec<_>)>>()
    };

    chest(&mut f);
    // Field 4 of both tome events: the own 0x66's, 51.
    let component = Some(51);
    let asleep = Val::List(vec![Val::Str(path)]);
    let filled = (
        "ApplyLootEffects".to_owned(),
        vec![Param::Uint(0)],
        component,
        3,
        Some(vec![(0, Val::Int(1_047)), (3, asleep)]),
        vec![(Val::Str("zq_tome_coin".into()), Val::Int(2))],
    );
    assert_eq!(told(&mut reader), [filled]);
    let held = f.store.items().load(alice).unwrap();
    let held: u32 = (held.iter().filter(|row| row.prefab == COINS))
        .map(|row| row.count)
        .sum();
    assert_eq!(held, 25);

    chest(&mut f);
    let nagged = (
        "TomeXPNag".to_owned(),
        Vec::new(),
        component,
        2,
        None,
        Vec::new(),
    );
    assert_eq!(told(&mut reader), [nagged]);

    f.host.leave(&mut f.store, SessionId(1));
    f.host
        .registry
        .set_wall_clock(Instant::now(), MONDAY + 3_600_000);
    let _ = f.join(2, alice, 42);
    let profile = f.host.own_profile(&mut f.store, SessionId(2)).unwrap();
    let ids = OwnIds {
        entity: 42,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
    let bars = entity.component(protocol::TOMES_COMPONENT).unwrap();
    let entered = [0, 2, 3].map(|num| bars.get(0, num));
    let wanted = [Val::Int(1_047), Val::I64(MONDAY), Val::List(Vec::new())];
    assert_eq!(entered, wanted.map(Some));
}

/// A full leaflet is used up for a claim that waits a day.
#[test]
fn a_full_leaflet_is_used_up_for_a_claim_that_waits_a_day() {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_content::tables::{
        Claim, Claims, Equip, ItemCatalog, ItemDef, TomeDef, slot_type,
    };
    use libretrv_entity::{Change, ObjectBuilder, UpdateView, Val};
    use libretrv_world::dungeon_runs::{ChestRole, stand};
    use libretrv_world::inventory::{ContainerKind, global_slot};

    let leaflet = format!("item/crafting/runecrafting/leaflets/{SYNTHETIC_MARK}_1");
    let equip = Equip {
        slot_type: slot_type::EDIBLE,
        modifiers: Vec::new(),
        power_rank_key: 0,
        class: -1,
    };
    let reward = "zq_leaflet_coral".to_owned();
    let worn = ItemDef {
        category: "Items".into(),
        stackable: true,
        equip: Some(equip),
        tome: Some(TomeDef {
            cap: 20_000,
            legendary: false,
            reward: reward.clone(),
        }),
        ..ItemDef::new(&leaflet)
    };
    let claim = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![("item/crafting/zq_coral".into(), 10)],
        object: ObjectBuilder::new("claimprefab").unwrap().encode(),
        expires_in: 86_400,
        ..Claim::default()
    };
    let items = ItemCatalog::from_items(vec![worn]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    content.claims = Claims::from_claims([(reward.clone(), claim)]);
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let inside = stand(dungeon.spots()[0].1);
    let alice = f.account("Alice");
    let (mut reader, _) = f.join(1, alice, 41);
    f.moved(1, inside);
    let stacks = [libretrv_world::ItemStack::new(&leaflet, 2)];
    let granted = f
        .host
        .grant_items(&mut f.store, admin, "test", alice, &stacks, "");
    granted.unwrap();
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let mut held = inventory
        .items()
        .filter(|(_, _, slot)| slot.item.prefab == leaflet);
    let global = held.next().and_then(|(kind, at, _)| global_slot(kind, at));
    drop(held);
    f.host
        .registry
        .equip(SessionId(1), global.unwrap())
        .unwrap();
    let set = TomeSet {
        auto: Some(19_500),
        ..TomeSet::default()
    };
    f.host.set_tome(&mut f.store, admin, alice, set).unwrap();
    drain(&mut reader);
    // Alice's own frame after a large chest.
    let chest = |f: &mut Fixture, reader: &mut OutboxReader| {
        let broken = WorldEvent::ChestBroken {
            role: ChestRole::Large,
            at: inside,
            biome: None,
        };
        let broken = libretrv_world::Outgoing::new(SessionId(1), broken);
        f.host.route_with_progress(&mut f.store, vec![broken]);
        let is_own = |m: &RawMessage| m.field(0).and_then(|f| f.value.as_int()) == Some(41);
        let mut mine = drain_frames(reader).into_iter();
        let frame = mine.find(|frame| frame.iter().any(is_own)).unwrap();
        assert!(mine.next().is_none());
        frame
    };
    fn parse(message: &RawMessage) -> UpdateView<'_> {
        UpdateView::parse(message.field(1).unwrap().value.as_bytes().unwrap()).unwrap()
    }

    let frame = chest(&mut f, &mut reader);
    let [filled, slot, last] = &frame[..] else {
        panic!("three messages, not {}", frame.len());
    };
    let event = wire::WorldNetEvent::from_raw(filled).unwrap();
    let params = net_event::parse_params(&event.params.bytes).unwrap();
    let filled = (event.event_name, params, event.event_constant);
    assert_eq!(
        filled,
        ("ApplyLootEffects".into(), vec![Param::Uint(1)], Some(51))
    );
    // The food slot, one leaflet down, before the bars.
    let class = protocol::container_wire(ContainerKind::Class);
    assert!(parse(slot).component(class).is_some());
    let last = parse(last);
    let bars = last.component(protocol::TOMES_COMPONENT).unwrap();
    assert_eq!(
        (bars.fields(0), bars.get(0, 4)),
        (vec![4], Some(Val::Int(1_547)))
    );
    let added = last.component(protocol::CLAIMS_COMPONENT).unwrap();
    let added = added.patch(0, 0).unwrap().entries;
    let [(_, Change::Replace(Val::Obj(element)))] = &added[..] else {
        panic!("one claim added: {added:?}");
    };
    let Some(Val::Obj(claim)) = element.get(0, 1) else {
        panic!("no claim object");
    };
    let at = |num| match claim.get(0, num) {
        Some(Val::Obj(time)) => match time.get(0, 0) {
            Some(Val::I64(ms)) => Some(*ms),
            _ => None,
        },
        _ => None,
    };
    let ends = at(8).zip(at(9)).map(|(ends, given)| ends - given);
    let shown = (claim.get(0, 10), claim.get(0, 2), ends);
    let wanted = (
        Some(&Val::Str(reward)),
        Some(&Val::Int(0)),
        Some(86_400_000),
    );
    assert_eq!(shown, wanted);
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(&leaflet), 1);
    assert!(
        f.host
            .registry
            .worn(SessionId(1), slot_type::EDIBLE)
            .is_none()
    );

    let frame = chest(&mut f, &mut reader);
    let last = parse(frame.last().unwrap());
    assert!(last.component(protocol::TOMES_COMPONENT).is_none());
}

/// A world entry shows the day's bonus, turning at 11:00 UTC, and a Patron gets it twice.
#[test]
fn a_world_entry_shows_the_days_bonus_and_a_patron_gets_it_twice() {
    use crate::world::content::{Catalog, Cost, EntryContext, PlayerBuilder, StoreData};
    use libretrv_content::tables::{DailyBonuses, ItemCatalog, ItemDef, Modifier};
    use libretrv_entity::{Body, Change, EntityBuilder, EntityView, Obj, UpdateView, Val};

    let row = |stat, amount| Modifier {
        stat,
        op: libretrv_world::stats::op::ADD,
        amount,
        label: String::new(),
        flags: 51,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let items = ItemCatalog::from_items(vec![ItemDef::new("item/zq_ore")]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let days = [(2, vec![row(33, 10.0)]), (3, vec![row(34, 50.0)])];
    content.daily_bonus = DailyBonuses {
        stats: days.into(),
        ..DailyBonuses::default()
    };
    // The captured service, on Sunday, with three Patron levels at 2.0.
    const SERVICE: u64 = 7;
    let level = Val::Obj(Obj::new().with(0, Val::F32(2.0)));
    let mut captured = Body::new(protocol::DAILY_BONUS_SERVICE).unwrap();
    captured.set(0, Val::Int(6)).unwrap();
    captured.set(4, Val::List(vec![level; 3])).unwrap();
    let mut service = EntityBuilder::new(0x36, 7);
    service.push_raw(protocol::DAILY_BONUS_SERVICE, captured.encode());
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = entry.with_sent_service(SERVICE, service.assemble().into());
    let content = Arc::new(content);
    let mut f = Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, content);
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog.clone()));
    // Wednesday 2026-11-04 12:00 UTC.
    const WEDNESDAY: i64 = 1_793_793_600_000;
    f.host.registry.set_wall_clock(Instant::now(), WEDNESDAY);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);

    let profile = f.host.own_profile(&mut f.store, SessionId(1)).unwrap();
    let mut at = EntryContext::new(f.hub.0, "hub", WorldKind::Hub, alice.0, 9, 41, [0; 3]);
    at = at.with_profile(profile, Vec::new());
    at.weekday = Some(f.host.weekday());
    let loaded = f.host.entry.player_loaded_messages(&at);
    let service = wire::WorldServiceState::from_raw(&loaded[0]).unwrap();
    let service = EntityView::parse(&service.entity).unwrap();
    let day = service.component(protocol::DAILY_BONUS_SERVICE).unwrap();
    assert_eq!(day.get(0, 0), Some(Val::Int(2)));
    assert!(matches!(day.get(0, 4), Some(Val::List(levels)) if levels.len() == 3));
    let own = loaded
        .iter()
        .position(|message| message.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID);
    let bonus = wire::WorldNetEvent::from_raw(&loaded[own.unwrap() + 1]).unwrap();
    let bonus = (
        bonus.event_name.as_str(),
        bonus.event_constant,
        bonus.entity_id,
    );
    assert_eq!(bonus, ("OnLoginBonus", Some(109), 41));
    // The day's rows, (stat, amount), labelled `dailybonusstats`.
    let rows = |entries: Vec<Val>| -> Vec<(i64, f32)> {
        let rows = entries.into_iter().filter_map(|entry| match entry {
            Val::Obj(row) => Some(row),
            _ => None,
        });
        let rows = rows.filter(|row| row.get(0, 3) == Some(&Val::Str("dailybonusstats".into())));
        let rows = rows.filter_map(|row| match (row.get(0, 0), row.get(0, 2)) {
            (Some(Val::Int(stat)), Some(Val::F32(amount))) => Some((*stat, *amount)),
            _ => None,
        });
        rows.collect()
    };
    let blob = loaded[own.unwrap()]
        .field(2)
        .unwrap()
        .value
        .as_bytes()
        .unwrap();
    let stats = EntityView::parse(blob).unwrap();
    let Some(Val::Map(entries)) = stats.component(0x0E).unwrap().get(0, 1) else {
        panic!("no modifiers");
    };
    assert_eq!(
        rows(entries.into_iter().map(|(_, row)| row).collect()),
        [(33, 10.0)]
    );

    // Her own 0x0E's rows as her updates add them.
    let told = |reader: &mut OutboxReader| {
        let updates = drain(reader).into_iter();
        let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
        let added = updates.flat_map(|message| {
            let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
            let view = UpdateView::parse(&run).unwrap();
            let stats = view.component(0x0E).and_then(|stats| stats.patch(0, 1));
            let entries = stats.map(|patch| patch.entries).unwrap_or_default();
            let added = entries.into_iter().filter_map(|(_, change)| match change {
                Change::Replace(row) => Some(row),
                _ => None,
            });
            added.collect::<Vec<_>>()
        });
        rows(added.collect())
    };
    let pass = catalog.product("TROVE_PATRON_30").unwrap();
    let admin = Cost::Admin(Actor::Admin { uid: 1, pid: 1 });
    f.host
        .grant_product(&mut f.store, alice, pass, admin)
        .unwrap();
    assert_eq!(told(&mut to_alice), [(33, 20.0)]);

    // Thursday 10:00 is still Wednesday's game day; 11:00 is Thursday's.
    let later = |f: &mut Fixture, hours: i64| {
        let now = Instant::now();
        f.host
            .registry
            .set_wall_clock(now, WEDNESDAY + hours * 3_600_000);
        f.host.think(&mut f.store, now);
        f.host.weekday()
    };
    assert_eq!(later(&mut f, 22), 2);
    assert_eq!(told(&mut to_alice), []);
    assert_eq!(later(&mut f, 23), 3);
    assert_eq!(told(&mut to_alice), [(34, 100.0)]);
}

/// A new player's first day waits at the entry and pays when its window opens.
#[test]
fn a_new_players_first_day_waits_at_the_entry_and_pays_when_its_window_opens() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use libretrv_content::tables::{Claim, Claims, LoginSchedule};
    use libretrv_entity::{Change, EntityView, ObjectBuilder, UpdateView, Val};

    let mut object = ObjectBuilder::new("claimpoints").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let day = Claim {
        kind: "ClaimPoints".into(),
        points: 1_000,
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    content.claims = Claims::from_claims([("zq_day_1".to_owned(), day)]);
    content.new_player = Some(LoginSchedule {
        enabled: true,
        id: 0,
        days: (1..=7).map(|n| format!("zq_day_{n}")).collect(),
        patron: (1..=7).map(|n| format!("zq_day_patron_{n}")).collect(),
    });
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    // Wednesday 2026-11-04 12:00 UTC.
    const WEDNESDAY: i64 = 1_793_793_600_000;
    f.host.registry.set_wall_clock(Instant::now(), WEDNESDAY);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);

    // The entry's one schedule entry, fields 0 to 3: unlocked, seen, claimed, the schedule.
    let fields = |days: Option<Val>| -> Option<Vec<Val>> {
        let Some(Val::List(entries)) = days else {
            return None;
        };
        let [Val::Obj(entry)] = &entries[..] else {
            return None;
        };
        (0..4).map(|num| entry.get(0, num).cloned()).collect()
    };
    let profile = f.host.own_profile(&mut f.store, SessionId(1)).unwrap();
    let ids = OwnIds {
        entity: 41,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = EntityView::parse(&blob).unwrap();
    let days = entity.component(protocol::LOGIN_REWARDS_COMPONENT).unwrap();
    let wanted = [0, -1, -1, 0].map(Val::Int);
    assert_eq!(fields(days.get(0, 0)), Some(wanted.to_vec()));
    assert_eq!(days.get(0, 1), Some(Val::Bool(true)));

    fn parse(message: &RawMessage) -> UpdateView<'_> {
        UpdateView::parse(message.field(1).unwrap().value.as_bytes().unwrap()).unwrap()
    }
    drain(&mut to_alice);
    f.host.login_rewards(&mut f.store, SessionId(1), true);
    let frames = drain_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("one frame, not {}", frames.len());
    };
    let [goods, last] = &frame[..] else {
        panic!("the goods and the days");
    };
    let goods = parse(goods);
    let cubits = goods.component(protocol::STORE_COMPONENT).unwrap();
    assert_eq!(cubits.get(0, 1), Some(Val::Int(1_000)));
    let last = parse(last);
    let days = last.component(protocol::LOGIN_REWARDS_COMPONENT).unwrap();
    let wanted = [0, 0, 0, 0].map(Val::Int);
    assert_eq!(fields(days.get(0, 0)), Some(wanted.to_vec()));
    let claims = last.component(protocol::CLAIMS_COMPONENT).unwrap();
    let added = claims.patch(0, 0).unwrap().entries;
    let added: Vec<_> = (added.into_iter())
        .filter_map(|(_, change)| match change {
            Change::Replace(Val::Obj(element)) => match element.get(0, 1)? {
                Val::Obj(claim) => Some((claim.get(0, 10)?.clone(), claim.get(0, 2)?.clone())),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(added, [(Val::Str("zq_day_1".into()), Val::Int(2))]);

    // Thursday 11:00 UTC: a new game day, and day 2 unlocks.
    let thursday = WEDNESDAY + 23 * 3_600_000;
    f.host.registry.set_wall_clock(Instant::now(), thursday);
    f.host.login_rewards(&mut f.store, SessionId(1), false);
    let told = drain(&mut to_alice);
    let days = told.iter().find_map(|message| {
        let update = parse(message);
        fields(
            update
                .component(protocol::LOGIN_REWARDS_COMPONENT)?
                .get(0, 0),
        )
    });
    assert_eq!(days, Some([1, 0, 0, 0].map(Val::Int).to_vec()));
}

/// The synthetic compost heap of [`heap_fixture`], a lockbox that opens free.
const HEAP: &str = "item/lootbox/gardening_packed_compost_01";

/// A fixture whose content holds [`HEAP`] and its compost (the built-in lootboxes.yaml).
fn heap_fixture() -> Fixture {
    heap_fixture_with(synthetic(), Vec::new(), |_| {})
}

/// [`heap_fixture`] with `entry`, the items `more` and the content as `set` leaves it.
fn heap_fixture_with(
    entry: Arc<HubEntry>,
    more: Vec<libretrv_content::tables::ItemDef>,
    set: impl FnOnce(&mut libretrv_world::WorldContent),
) -> Fixture {
    use libretrv_content::tables::{
        GemTiers, ItemCatalog, ItemDef, Lockbox, UnlockRule, lockbox_rule,
    };
    use libretrv_world::lootbox::{LootboxBook, LootboxData};
    let free = UnlockRule {
        kind: lockbox_rule::FREE,
        tiers: (0, 2),
        costs: Vec::new(),
        step: 0,
        patron: 0,
    };
    let tiers = ["common", "uncommon", "rare"].map(|t| format!("lockbox_gardening_compost_01_{t}"));
    let stack = |path: &str| ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let heap = ItemDef {
        lockbox: Some(Lockbox {
            rules: vec![free],
            tiers,
        }),
        ..stack(HEAP)
    };
    let compost = stack("item/crafting/gardening/concentrated_compost");
    let items = ItemCatalog::from_items([heap, compost].into_iter().chain(more).collect());
    let book = LootboxBook::load(&items, &GemTiers::default(), LootboxData::builtin());
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let mut content = content.with_items(items).with_lootboxes(book);
    set(&mut content);
    Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content))
}

/// `session`'s player opens the [`HEAP`] it is given.
fn open_heap(f: &mut Fixture, account: AccountId, session: u64) {
    use libretrv_content::tables::lockbox_rule;
    let heap = [libretrv_world::ItemStack::new(HEAP, 1)];
    let (store, actor) = (&mut f.store, Actor::server());
    let granted = f
        .host
        .grant_items(store, actor, "test", account, &heap, "test");
    granted.unwrap();
    let held = f.host.registry.inventory(SessionId(session)).unwrap();
    let found = held.items().find(|(.., slot)| slot.item.prefab == HEAP);
    let (bag, _, slot) = found.unwrap();
    let (item, bag) = (slot.item.id.0 as i64, bag.index());
    let opened = f.host.open_box(
        &mut f.store,
        SessionId(session),
        item,
        bag,
        lockbox_rule::FREE,
    );
    opened.unwrap();
}

/// A player's kills and box opens are counted in memory and written every 15 s (data/metrics.yaml),
/// and at its leave.
#[test]
fn counters_are_written_every_15_s_and_at_the_leave() {
    let mut f = heap_fixture();
    let alice = f.account("Alice");
    let (_to_alice, _) = f.join(1, alice, 41);
    let start = Instant::now();
    let at = |s| start + Duration::from_secs(s);
    f.host.flush_due(&mut f.store, start);
    let mut batch = start;
    // Faes beside Alice, `count` at a time, struck by her class ability until none is hit.
    let mut kill = |f: &mut Fixture, mut count: usize| {
        while count > 0 {
            f.step(1, [0.0; 3]);
            let spawned = f.host.spawn_objects(alice, mob("fae"), count.min(5), ROLE);
            count -= spawned.unwrap().entities.len();
            f.step(1, [2.5, 0.0, 0.0]);
            let strike = |f: &mut Fixture| {
                f.host
                    .strike(&mut f.store, SessionId(1), Strike::Ability, None, batch)
            };
            let strikes = (0..10).take_while(|_| strike(f) > 0).count();
            assert!(strikes < 10, "faes still alive");
            batch += Duration::from_secs(1);
            f.host.think(&mut f.store, batch);
        }
    };
    // EnemyKills (1) and BoxesOpened (12); the entry's game day was written at once.
    let stored = |f: &mut Fixture| {
        let rows = f.store.metrics().load(alice).unwrap().into_iter();
        rows.filter(|(metric, _)| [1, 12].contains(metric))
            .collect::<Vec<_>>()
    };
    kill(&mut f, 100);
    open_heap(&mut f, alice, 1);
    f.host.flush_due(&mut f.store, at(14));
    assert_eq!(stored(&mut f), []);
    f.host.flush_due(&mut f.store, at(15));
    assert_eq!(stored(&mut f), [(1, 100), (12, 1)]);
    kill(&mut f, 2);
    f.host.leave(&mut f.store, SessionId(1));
    assert_eq!(stored(&mut f), [(1, 102), (12, 1)]);
}

/// A game day counts once at the entry and across 11:00 UTC.
#[test]
fn a_game_day_counts_once_at_the_entry_and_across_eleven_utc() {
    use libretrv_entity::{Change, EntityView, UpdateView, Val};
    const DAYS: [usize; 3] = [13, 14, 15];
    let mut f = heap_fixture();
    // Wednesday 2026-11-04 12:00 UTC.
    const WEDNESDAY: i64 = 1_793_793_600_000;
    f.host.registry.set_wall_clock(Instant::now(), WEDNESDAY);
    let alice = f.account("Alice");
    // DaysLoggedIn, ConsecutiveDaysLoggedIn and MaxConsecutiveDaysLoggedIn at an entry.
    let shown = |f: &mut Fixture, session: u64, entity: u64| -> Vec<Val> {
        let profile = f
            .host
            .own_profile(&mut f.store, SessionId(session))
            .unwrap();
        let embedded = Vec::new();
        let blob = f
            .host
            .entry
            .players()
            .own(&profile, &OwnIds { entity, embedded }, 7);
        let blob = blob.unwrap();
        let entity = EntityView::parse(&blob).unwrap();
        let metrics = entity.component(protocol::METRICS_COMPONENT).unwrap();
        let Some(Val::List(values)) = metrics.get(0, 0) else {
            panic!("no counters");
        };
        DAYS.map(|m| values[m].clone()).to_vec()
    };
    // The 0x1F2 deltas told, each `(index, value)`.
    let told = |to: &mut OutboxReader| -> Vec<Vec<(u64, Val)>> {
        let updates = drain(to).into_iter();
        let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
        let deltas = updates.filter_map(|message| {
            let run = message.field(1)?.value.as_bytes()?.to_vec();
            let update = UpdateView::parse(&run).ok()?;
            let patch = update.component(protocol::METRICS_COMPONENT)?.patch(0, 0)?;
            let set = patch
                .entries
                .into_iter()
                .map(|(index, change)| match change {
                    Change::Update(value) | Change::Replace(value) => (index, value),
                });
            Some(set.collect())
        });
        deltas.collect()
    };
    let (_, _) = f.join(1, alice, 41);
    assert_eq!(shown(&mut f, 1, 41), [1, 1, 1].map(Val::Int));
    f.host.leave(&mut f.store, SessionId(1));
    let (mut to_alice, _) = f.join(2, alice, 42);
    assert_eq!(shown(&mut f, 2, 42), [1, 1, 1].map(Val::Int));

    // In the world from before 11:00 UTC on Thursday to after it.
    let start = Instant::now();
    f.host.think(&mut f.store, start);
    drain(&mut to_alice);
    let thursday = WEDNESDAY + 23 * 3_600_000;
    f.host.registry.set_wall_clock(Instant::now(), thursday);
    f.host.think(&mut f.store, start + Duration::from_secs(2));
    let deltas = told(&mut to_alice);
    let [delta] = &deltas[..] else {
        panic!("one 0x1F2 delta, not {}", deltas.len());
    };
    for metric in DAYS {
        assert!(delta.contains(&(metric as u64, Val::Int(2))), "{delta:?}");
    }
    f.host.leave(&mut f.store, SessionId(2));
    let (mut to_alice, _) = f.join(3, alice, 43);
    assert_eq!(shown(&mut f, 3, 43), [2, 2, 2].map(Val::Int));

    // BoxesOpened (12).
    drain(&mut to_alice);
    open_heap(&mut f, alice, 3);
    f.host.think(&mut f.store, start + Duration::from_secs(4));
    assert_eq!(told(&mut to_alice), [vec![(12, Val::Int(1))]]);
}

/// A badge tier pays once, or waits once in the claims.
#[test]
fn a_badge_tier_pays_once_or_waits_once_in_the_claims() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::net_event::{Param, parse_params};
    use libretrv_content::tables::{BadgeGroup, BadgeTable, BadgeTier, Claim, Claims, Collectable};
    use libretrv_content::tables::{Goal, ItemDef, MasteryTable};
    use libretrv_store::claims::{CLAIMED as PAID, UNCLAIMED as WAITS};

    const BRONZE: &str = "collections/badge/boxesopened_bronze";
    const WATER: &str = "collections/badge/garden_water_bronze";
    const JUNK: &str = "item/equipment/zq_junk";
    // Each reward id, its claim key, what it gives and its class; each group's tier of rank 0.
    let rewards = [
        ("boxesopened_bronze", BRONZE, 0, "claimcollectable"),
        ("cubits_25", "", 25, "claimpoints"),
        ("garden_water_bronze", WATER, 0, "claimcollectable"),
        ("junk", JUNK, 1, "claimprefab"),
    ];
    let claims = rewards.map(|(id, gives, n, class)| {
        let mut object = libretrv_entity::ObjectBuilder::new(class).unwrap();
        object
            .set_in(0, 11, libretrv_entity::Val::Bool(true))
            .unwrap();
        let (object, auto) = (object.encode(), true);
        let mut claim = Claim {
            kind: class.into(),
            object,
            auto,
            ..Claim::default()
        };
        match n {
            0 => {
                claim.collectables = vec![Collectable {
                    kind: 14,
                    key: gives.into(),
                }]
            }
            1 => claim.items = vec![(gives.into(), 1)],
            _ => claim.points = n,
        }
        (format!("badge_{id}"), claim)
    });
    let tier = |metric, target, rewards: [&str; 2]| BadgeTier {
        rank: 0,
        rewards: rewards.map(str::to_owned).to_vec(),
        class: "metric".into(),
        goal: Goal::Metric { metric, target },
    };
    let groups = [
        (
            "boxesopened_badge",
            tier(12, 50, ["boxesopened_bronze", "cubits_25"]),
            BRONZE,
        ),
        (
            "garden_water_badge",
            tier(102, 10, ["garden_water_bronze", "junk"]),
            WATER,
        ),
    ];
    let ids = rewards.map(|(id, ..)| (id.to_owned(), format!("badge_{id}")));
    let prefabs = groups
        .clone()
        .map(|(g, _, path)| ((g.to_owned(), 0), path.to_owned()));
    let groups = groups.map(|(id, tier, _)| BadgeGroup {
        id: id.into(),
        tiers: vec![tier],
    });
    let badges = BadgeTable::from_parts(groups.to_vec(), ids, prefabs.clone());
    let items = prefabs.map(|((group, _), path)| ItemDef {
        badge: Some((group, 0)),
        ..ItemDef::new(&path)
    });
    let junk = ItemDef {
        category: "Items".into(),
        ..ItemDef::new(JUNK)
    };
    let keys = vec![BRONZE.to_owned(), WATER.to_owned()];
    // The builder knows the badges' groups, so that the all-collections switch leaves them earned.
    let catalog = libretrv_content::tables::ItemCatalog::from_items(items.to_vec());
    let players =
        (PlayerBuilder::synthetic().with_items(Arc::new(catalog))).with_owned_only(14, keys);
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let mut f = heap_fixture_with(entry, [items.to_vec(), vec![junk]].concat(), |content| {
        content.claims = Claims::from_claims(claims);
        content.badges = badges;
        let deltas = vec![0, 0, 100];
        content.mastery = MasteryTable {
            deltas,
            level_rewards: vec![Vec::new(); 3],
            // The source Badge's points (FACT, the 103-457 track).
            points: BTreeMap::from([(20, 20)]),
            ..MasteryTable::default()
        };
    });
    let classes = class_page();
    let content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let (alice, actor) = (f.account("Alice"), Actor::server());
    let (start, mut at) = (Instant::now(), 0);
    let holds = |m: &RawMessage, key: &str| {
        let run = m.field(1).and_then(|f| f.value.as_bytes());
        let held = run.is_some_and(|run| run.windows(key.len()).any(|w| w == key.as_bytes()));
        m.type_id == wire::WorldEntityUpdate::TYPE_ID && held
    };
    // After a think, each frame told with `OnCompletedBadge`: its events and whether an update of
    // it holds `key`.
    let mut badge_frames = |f: &mut Fixture, reader: &mut OutboxReader, key: &str| {
        at += 1;
        f.host.think(&mut f.store, start + Duration::from_secs(at));
        let frames = drain_frames(reader).into_iter().map(|frame| {
            let events = frame
                .iter()
                .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok());
            let events = events.map(|e| (e.event_name, parse_params(&e.params.bytes).unwrap()));
            (
                events.collect::<Vec<_>>(),
                frame.iter().any(|m| holds(m, key)),
            )
        });
        frames
            .filter(|(events, _)| events.iter().any(|(name, _)| name == "OnCompletedBadge"))
            .collect::<Vec<_>>()
    };
    let text = |s: &str| Param::text(s.as_bytes().to_vec());
    let rows = |f: &mut Fixture| -> Vec<(String, i64)> {
        let rows = f.store.claims().list(alice).unwrap().into_iter();
        rows.map(|row| (row.template.unwrap(), row.state)).collect()
    };
    let set = |f: &mut Fixture, account, metric| {
        f.host
            .set_metric(&mut f.store, actor, account, metric)
            .unwrap();
    };

    let (mut to_alice, _) = f.join(1, alice, 41);
    set(&mut f, alice, (12, 49));
    open_heap(&mut f, alice, 1);
    let shown = badge_frames(&mut f, &mut to_alice, BRONZE);
    let [(events, true)] = &shown[..] else {
        panic!("not one badge frame with the bronze key: {shown:?}");
    };
    let mastery = vec![Param::Int(20), Param::Int(20), Param::Int(14), text(BRONZE)];
    let badge = vec![text("boxesopened_badge"), Param::Int(0)];
    let wanted = [
        ("GrantExperience".into(), mastery),
        ("OnCompletedBadge".into(), badge),
    ];
    assert_eq!(events[..2], wanted);
    assert_eq!(f.store.wallets().get(alice).unwrap().cubits, 25);
    let paid = [
        ("badge_boxesopened_bronze".into(), PAID),
        ("badge_cubits_25".into(), PAID),
    ];
    assert_eq!(rows(&mut f), paid);
    open_heap(&mut f, alice, 1);
    assert!(badge_frames(&mut f, &mut to_alice, BRONZE).is_empty());

    // The bag full: the tier waits, once, and its badge claimed shows.
    let junk = [libretrv_world::ItemStack::new(JUNK, 1)];
    let mut full = || {
        f.host
            .grant_items(&mut f.store, actor, "test", alice, &junk, "")
            .is_err()
    };
    assert!((0..200).any(|_| full()));
    set(&mut f, alice, (102, 10));
    let shown = badge_frames(&mut f, &mut to_alice, WATER);
    let [(events, false)] = &shown[..] else {
        panic!("not one badge frame without the water key: {shown:?}");
    };
    assert_eq!(events[1].1, [text("garden_water_badge"), Param::Int(0)]);
    let waits = [
        ("badge_garden_water_bronze".into(), WAITS),
        ("badge_junk".into(), WAITS),
    ];
    assert_eq!(rows(&mut f)[2..], waits);
    set(&mut f, alice, (102, 11));
    assert!(badge_frames(&mut f, &mut to_alice, WATER).is_empty());
    f.host.leave(&mut f.store, SessionId(1));
    let (mut to_alice, _) = f.join(2, alice, 42);
    assert!(badge_frames(&mut f, &mut to_alice, WATER).is_empty());
    assert_eq!(rows(&mut f).len(), 4);
    let row = f.store.claims().list(alice).unwrap().swap_remove(2);
    f.host
        .claim(&mut f.store, SessionId(2), &row.id, Instant::now());
    assert!(drain(&mut to_alice).iter().any(|m| holds(m, WATER)));

    // An admin's removal of an earned badge deletes its row; under the all-collections switch a
    // badge is still earned, and pays.
    let gone = [(14, BRONZE.to_owned())];
    f.host
        .change_collections(&mut f.store, actor, alice, &gone, false)
        .unwrap();
    let held = f
        .store
        .profile()
        .collection_keys(alice, libretrv_store::BADGE_COLLECTION);
    assert_eq!(held.unwrap(), [WATER]);
    let bob = f.account("Bob");
    f.host
        .switch_collections(&mut f.store, actor, bob, true)
        .unwrap();
    let (mut to_bob, _) = f.join(3, bob, 43);
    set(&mut f, bob, (12, 49));
    open_heap(&mut f, bob, 3);
    let shown = badge_frames(&mut f, &mut to_bob, BRONZE);
    assert!(matches!(shown[..], [(_, true)]), "{shown:?}");
}

/// Souls, boss clears and known recipes pay their badges.
#[test]
fn souls_boss_clears_and_known_recipes_pay_their_badges() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::net_event::{Param, parse_params};
    use libretrv_content::tables::{BadgeGroup, BadgeTable, BadgeTier, Claim, Claims, Collectable};
    use libretrv_content::tables::{Goal, ItemDef, Recipe, RecipeBook};
    use libretrv_entity::{EntityView, Obj, Val};
    use libretrv_world::tower::Difficulty;

    const NEON: &str = "collections/badge/dragon_neon_bronze";
    const RECIPES: &str = "collections/badge/garden_recipe";
    const SOUL: &str = "item/dragon/soul_zq";
    const TOME: &str = "recipe_zq_tome";
    // Each badge's claim, both auto, and each group's one tier.
    let claim = |key: &str| {
        let mut object = libretrv_entity::ObjectBuilder::new("claimcollectable").unwrap();
        object.set_in(0, 11, Val::Bool(true)).unwrap();
        let collectables = vec![Collectable {
            kind: 14,
            key: key.into(),
        }];
        let (object, auto) = (object.encode(), true);
        let kind = "claimcollectable".into();
        let claim = Claim {
            kind,
            object,
            auto,
            collectables,
            ..Claim::default()
        };
        (format!("badge_{}", &key[18..]), claim)
    };
    let tier = |rank, goal| BadgeTier {
        rank,
        rewards: vec![
            if rank == 0 {
                &NEON[18..]
            } else {
                &RECIPES[18..]
            }
            .to_owned(),
        ],
        class: "made-up".into(),
        goal,
    };
    let groups = [
        (
            "dragon_neon_badge",
            tier(
                0,
                Goal::DragonSouls {
                    dragon: 4,
                    souls: 1,
                },
            ),
        ),
        ("garden_recipe_badge", tier(2, Goal::None)),
    ];
    let groups = groups.map(|(id, tier)| BadgeGroup {
        id: id.into(),
        tiers: vec![tier],
    });
    let ids = [NEON, RECIPES].map(|key| (key[18..].to_owned(), format!("badge_{}", &key[18..])));
    let prefabs = [
        ("dragon_neon_badge", 0, NEON),
        ("garden_recipe_badge", 2, RECIPES),
    ];
    let prefabs = prefabs.map(|(g, rank, path)| ((g.to_owned(), rank), path.to_owned()));
    let badges = BadgeTable::from_parts(groups.to_vec(), ids, prefabs.clone());
    let items = prefabs.map(|((group, rank), path)| ItemDef {
        badge: Some((group, rank)),
        ..ItemDef::new(&path)
    });
    let soul = ItemDef {
        category: "Items".into(),
        stackable: true,
        dragon_soul: Some((4, 1)),
        ..ItemDef::new(SOUL)
    };
    // The one recipe item of the gardening badge's tag (data/tuning.yaml).
    let tome = ItemDef {
        tags: vec!["recipe_crafting_seed_tome_gardening".into()],
        teaches: vec![TOME.into()],
        ..ItemDef::new("item/recipe/zq_tome")
    };
    let players = PlayerBuilder::synthetic().with_owned_only(14, vec![NEON.into(), RECIPES.into()]);
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let more = [items.to_vec(), vec![soul, tome]].concat();
    let mut f = heap_fixture_with(entry, more, |content| {
        content.claims = Claims::from_claims([claim(NEON), claim(RECIPES)]);
        content.badges = badges;
        let tome = Recipe {
            id: TOME.into(),
            needs_unlock: true,
            ..Recipe::default()
        };
        content.recipes = RecipeBook::from_recipes([tome]);
    });
    let classes = class_page();
    let content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let mut profile = f.store.profile();
    let known = profile.grant_collection_local(alice, libretrv_store::RECIPE_COLLECTION, TOME);
    known.unwrap();
    let (start, mut at) = (Instant::now(), 0);
    // The frames told at a think.
    let mut think = |f: &mut Fixture, reader: &mut OutboxReader| {
        at += 1;
        f.host.think(&mut f.store, start + Duration::from_secs(at));
        drain_frames(reader)
    };
    let events = |frame: &[RawMessage]| {
        let events = frame
            .iter()
            .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok());
        let events = events.map(|e| (e.event_name, parse_params(&e.params.bytes).unwrap()));
        events.collect::<Vec<_>>()
    };
    // Each frame with `OnCompletedBadge`: its events and whether it holds `key`.
    let badges = |frames: &[Vec<RawMessage>], key: &str| {
        let held = |m: &RawMessage| {
            let run = m.field(1).and_then(|f| f.value.as_bytes());
            run.is_some_and(|run| run.windows(key.len()).any(|w| w == key.as_bytes()))
        };
        let frames = frames
            .iter()
            .map(|frame| (events(frame), frame.iter().any(held)));
        let badge = |(events, _): &(Vec<(String, Vec<Param>)>, bool)| {
            events.iter().any(|(name, _)| name == "OnCompletedBadge")
        };
        frames.filter(badge).collect::<Vec<_>>()
    };
    let text = |s: &str| Param::text(s.as_bytes().to_vec());
    let completed = |group: &str, rank| {
        let badge = (
            "OnCompletedBadge".to_owned(),
            vec![text(group), Param::Int(rank)],
        );
        (vec![badge], true)
    };

    // Known recipes pay at the join.
    let (mut to_alice, _) = f.join(1, alice, 41);
    let shown = think(&mut f, &mut to_alice);
    assert_eq!(
        badges(&shown, RECIPES),
        [completed("garden_recipe_badge", 2)]
    );
    // A soul used up: 0x258 in its frame, then its tier.
    let stack = [libretrv_world::ItemStack::new(SOUL, 1)];
    let given = f
        .host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "");
    given.unwrap();
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    let id = held
        .items()
        .find(|(.., slot)| slot.item.prefab == SOUL)
        .unwrap()
        .2
        .item
        .id;
    drain(&mut to_alice);
    f.host
        .consume_soul_item(&mut f.store, SessionId(1), id.0 as i64);
    let shown = think(&mut f, &mut to_alice);
    let consumed = shown
        .iter()
        .find(|frame| events(frame).iter().any(|e| e.0 == "ReceiveItemRPC"));
    let updates = consumed.unwrap().iter();
    let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
    let updates = updates.flat_map(update_components);
    assert_eq!(updates.map(|c| c.0).collect::<Vec<_>>(), [0x258]);
    assert_eq!(badges(&shown, NEON), [completed("dragon_neon_badge", 0)]);
    // A relog shows the souls, and pays nothing again.
    f.host.leave(&mut f.store, SessionId(1));
    let (mut to_alice, _) = f.join(2, alice, 42);
    let profile = f.host.own_profile(&mut f.store, SessionId(2)).unwrap();
    let ids = OwnIds {
        entity: 42,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let souls = EntityView::parse(&blob)
        .unwrap()
        .component(0x258)
        .unwrap()
        .get(0, 0);
    let dragon = Obj::new().with(0, Val::Int(1));
    assert_eq!(souls, Some(Val::Map(vec![(4, Val::Obj(dragon))])));
    assert!(badges(&think(&mut f, &mut to_alice), NEON).is_empty());

    // A Hard Hydrakken clear (the built-in tower's floor 4) counts for both players of the run.
    let (_to_bob, _) = f.join(3, bob, 43);
    let cleared = [2, 3].map(|n| Outgoing {
        to: SessionId(n),
        event: WorldEvent::FloorCleared {
            floor: 4,
            difficulty: Difficulty::Hard,
            seconds: None,
        },
    });
    f.host
        .route_engine(&mut f.store, cleared.to_vec(), Instant::now());
    f.host.write_tallies(&mut f.store, None);
    for account in [alice, bob] {
        let rows = f.store.metrics().load(account).unwrap();
        assert!(rows.contains(&(61, 1)), "{rows:?}");
    }
}

/// A board ranks the kills, and a fifth request inside a second is throttled.
#[test]
fn a_board_ranks_the_kills_and_throttles_a_fifth_request() {
    use libretrv_content::tables::{Board, BoardSource, LeaderboardTable, player_metric};
    use libretrv_world::progress::{MAX_LEVEL, PARAGON_XP, ProgressChange};
    let board = |id, reset, tracking, metric| Board {
        id,
        name: String::new(),
        reset,
        contest_only: false,
        tracking,
        source: BoardSource::PlayerMetric { metric },
    };
    let paragon = player_metric("TotalPrestigeLevels").unwrap();
    let boards = [
        board(3, 0, 0, 1),
        board(21003, 2, 1, 1),
        board(21004, 2, 1, paragon),
    ];
    let mut f = heap_fixture_with(synthetic(), Vec::new(), |content| {
        content.leaderboards = LeaderboardTable {
            boards: boards.into_iter().map(|b| (b.id, b)).collect(),
        };
    });
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    let start = Instant::now();
    f.host.flush_due(&mut f.store, start);
    let mut batch = start;
    // Faes beside the player of `session`, all struck by its class ability.
    let mut kill = |f: &mut Fixture, session: u64, account, count| {
        f.step(session, [0.0; 3]);
        let spawned = f.host.spawn_objects(account, mob("fae"), count, ROLE);
        assert_eq!(spawned.unwrap().entities.len(), count);
        f.step(session, [2.5, 0.0, 0.0]);
        let strike = |f: &mut Fixture| {
            let session = SessionId(session);
            (f.host).strike(&mut f.store, session, Strike::Ability, None, batch)
        };
        assert!(
            (0..10).take_while(|_| strike(f) > 0).count() < 10,
            "faes alive"
        );
        batch += Duration::from_secs(1);
        f.host.think(&mut f.store, batch);
    };
    kill(&mut f, 1, alice, 3);
    kill(&mut f, 2, bob, 5);
    // Bob's kills written, Alice's still in her world only.
    f.host.leave(&mut f.store, SessionId(2));
    let now = start + Duration::from_secs(10);
    drain(&mut to_alice);
    let mut ask = |f: &mut Fixture, board, ask, request| {
        let asked = net_event::BoardRequest {
            board,
            ask,
            request,
        };
        f.host.board(&mut f.store, SessionId(1), asked, now);
        let answers = drain(&mut to_alice).into_iter();
        let answers = answers.filter(|m| m.type_id == wire::WorldLeaderboardEntries::TYPE_ID);
        let [answer] = &answers.collect::<Vec<_>>()[..] else {
            panic!("not one answer");
        };
        wire::WorldLeaderboardEntries::from_raw(answer).unwrap()
    };
    let zigzag = |id: AccountId| u8::try_from(id.0 * 2).unwrap();
    let mut records = vec![
        2,
        0,
        0,
        0,
        zigzag(bob),
        0,
        0,
        0,
        0,
        0,
        0,
        0x14,
        0x40,
        2,
        2,
        3,
    ];
    records.extend(b"Bob");
    records.extend([zigzag(alice), 0, 0, 0, 0, 0, 0, 0x08, 0x40, 4, 4, 5]);
    records.extend(b"Alice");
    for (board, request) in [(3, 300), (21003, 302)] {
        let answer = ask(&mut f, board, net_event::BoardAsk::Page(1, 10), request);
        let head = (answer.unknown_1, answer.unknown_3, answer.unknown_4);
        assert_eq!(head, (Some(request), Some(board), Some(2)));
        assert_eq!(answer.records.expose(), &records);
        let own = (
            answer.unknown_6.map(libretrv_codec::F64Bits::to_f64),
            answer.unknown_7,
        );
        assert_eq!((own, answer.unknown_8), ((Some(3.0), Some(2)), Some(2)));
        assert_eq!(answer.unknown_9, Some(protocol::BOARD_OK));
    }
    let params = [Param::Int64(-1), Param::Int(50), Param::Int64(301)];
    let params = net_event::parse_params(&net_event::encode_params(&params)).unwrap();
    let asked = net_event::board_request(net_event::GET_LEADERBOARD_RADIUS, &params).unwrap();
    let answer = ask(&mut f, asked.board, asked.ask, asked.request);
    let head = (answer.unknown_1, answer.unknown_3, answer.unknown_4);
    assert_eq!(head, (Some(301), Some(-1), Some(0)));
    assert_eq!(answer.records.expose(), &vec![0; 4]);
    assert_eq!((answer.unknown_7, answer.unknown_9), (Some(-1), Some(0)));
    let answer = ask(&mut f, 3, net_event::BoardAsk::Radius(50), 303);
    assert_eq!(answer.unknown_9, Some(protocol::BOARD_OK));
    let answer = ask(&mut f, 3, net_event::BoardAsk::Radius(50), 304);
    assert_eq!(answer.unknown_9, Some(protocol::BOARD_THROTTLED));

    // Carol's Paragon levels, gained before her join, are no gain of the week.
    let carol = f.account("Carol");
    let (_, _) = f.join(3, carol, 43);
    f.host.leave(&mut f.store, SessionId(3));
    let admin = Actor::Admin { uid: 1, pid: 1 };
    for change in [
        ProgressChange::SetLevel(MAX_LEVEL),
        ProgressChange::Gain(2 * PARAGON_XP),
    ] {
        let made = f
            .host
            .change_progress(&mut f.store, admin, "xp.grant", carol, None, change);
        made.unwrap();
    }
    let (mut to_carol, _) = f.join(4, carol, 44);
    drain(&mut to_carol);
    let asked = net_event::BoardRequest {
        board: 21004,
        ask: net_event::BoardAsk::Page(1, 10),
        request: 305,
    };
    f.host.board(&mut f.store, SessionId(4), asked, now);
    let answers = drain(&mut to_carol).into_iter();
    let answer = answers
        .filter(|m| m.type_id == wire::WorldLeaderboardEntries::TYPE_ID)
        .map(|m| wire::WorldLeaderboardEntries::from_raw(&m).unwrap());
    let heads = answer.map(|a| (a.unknown_4, a.unknown_7, a.unknown_9));
    let heads = heads.collect::<Vec<_>>();
    assert_eq!(heads, [(Some(0), Some(-1), Some(protocol::BOARD_OK))]);
}

/// Stored values rank, the tower times go lowest first, and a composite sums.
#[test]
fn stored_values_rank_the_tower_times_go_lowest_first_and_a_composite_sums() {
    use libretrv_content::tables::{Board, BoardSource, LeaderboardTable};
    use libretrv_world::tower::Difficulty;
    let board = |id, reset, source| Board {
        id,
        name: String::new(),
        reset,
        contest_only: false,
        tracking: 0,
        source,
    };
    let ranks = (0..18).map(|class| board(1000 + class, 0, BoardSource::PowerRankClass { class }));
    let mut boards: Vec<Board> = ranks.collect();
    boards.extend([
        board(1, 0, BoardSource::MetaExperience),
        board(
            -1,
            2,
            BoardSource::Tower {
                set: 0,
                difficulty: 0,
            },
        ),
        board(
            999,
            0,
            BoardSource::Composite {
                boards: (1000..1018).collect(),
                how: 0,
            },
        ),
    ]);
    let mut f = heap_fixture_with(synthetic(), Vec::new(), |content| {
        content.leaderboards = LeaderboardTable {
            boards: boards.into_iter().map(|b| (b.id, b)).collect(),
        };
    });
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let mastery = serde_json::json!({"level": 0, "xp": 0, "total": 1234});
    let kept = f
        .host
        .store_extra(&mut f.store, alice, progress::MASTERY_KEY, &mastery);
    kept.unwrap();
    let active = f.host.registry.stored_class(&mut f.store, alice).unwrap();
    let active = f.host.classes.wire(active).unwrap();
    let others = [(active + 1) % 18, (active + 2) % 18];
    let stored = others.into_iter().zip([300.0, 500.0]);
    let stored = stored.map(|(class, score)| libretrv_store::Score {
        board: 1000 + class,
        period_ends: 0,
        score,
        at: 1,
    });
    f.store
        .metrics()
        .upsert(&[], &[(alice, stored.collect())])
        .unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    let now = Instant::now();
    let mut ask = |f: &mut Fixture, board, request| {
        drain(&mut to_alice);
        let ask = net_event::BoardAsk::Page(1, 10);
        let asked = net_event::BoardRequest {
            board,
            ask,
            request,
        };
        f.host.board(&mut f.store, SessionId(1), asked, now);
        let answers = drain(&mut to_alice).into_iter();
        let answers = answers.filter(|m| m.type_id == wire::WorldLeaderboardEntries::TYPE_ID);
        let [answer] = &answers.collect::<Vec<_>>()[..] else {
            panic!("not one answer");
        };
        let answer = wire::WorldLeaderboardEntries::from_raw(answer).unwrap();
        let own = answer.unknown_6.map(libretrv_codec::F64Bits::to_f64);
        (
            answer.unknown_4,
            own,
            answer.unknown_7,
            answer.records.expose().clone(),
        )
    };
    let row = |id: AccountId, score: f64, at: u8, name: &str| {
        let mut row = vec![u8::try_from(id.0 * 2).unwrap()];
        row.extend(score.to_le_bytes());
        row.extend([at * 2, at * 2, u8::try_from(name.len()).unwrap()]);
        row.extend(name.as_bytes());
        row
    };
    let records = |rows: &[Vec<u8>]| {
        let mut records = u32::try_from(rows.len()).unwrap().to_le_bytes().to_vec();
        rows.iter().for_each(|row| records.extend(row));
        records
    };
    let mastery = records(&[row(alice, 1234.0, 1, "Alice")]);
    assert_eq!(
        ask(&mut f, 1, 400),
        (Some(1), Some(1234.0), Some(1), mastery)
    );

    let cleared = [(1, 95.0), (2, 80.0), (1, 100.0)].map(|(n, seconds)| Outgoing {
        to: SessionId(n),
        event: WorldEvent::FloorCleared {
            floor: 1,
            difficulty: Difficulty::Normal,
            seconds: Some(seconds),
        },
    });
    f.host
        .route_engine(&mut f.store, cleared.to_vec(), Instant::now());
    let times = records(&[row(bob, 80.0, 1, "Bob"), row(alice, 95.0, 2, "Alice")]);
    assert_eq!(ask(&mut f, -1, 401), (Some(2), Some(95.0), Some(2), times));

    let live = f.host.registry.power_rank(SessionId(1)).unwrap() as f64;
    let (size, own, at, _) = ask(&mut f, 999, 402);
    // Bob is listed at his live rank alone.
    assert_eq!((size, own, at), (Some(2), Some(800.0 + live), Some(1)));
}

/// Friends rank among themselves, and a favourite stays after a relog.
#[test]
fn friends_rank_among_themselves_and_a_favourite_stays_after_a_relog() {
    use libretrv_content::tables::{Board, BoardSource, LeaderboardTable};
    use libretrv_entity::{EntityView, Val};
    use libretrv_world::tower::Difficulty;
    let tower = Board {
        id: -1,
        name: String::new(),
        reset: 2,
        contest_only: false,
        tracking: 0,
        source: BoardSource::Tower {
            set: 0,
            difficulty: 0,
        },
    };
    let mastery = Board {
        id: 1,
        reset: 0,
        source: BoardSource::MetaExperience,
        ..tower.clone()
    };
    let mut f = heap_fixture_with(synthetic(), Vec::new(), |content| {
        content.leaderboards = LeaderboardTable {
            boards: [(-1, tower), (1, mastery)].into(),
        };
    });
    let [alice, bob, carol] = ["Alice", "Bob", "Carol"].map(|name| f.account(name));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    let (_to_carol, _) = f.join(3, carol, 43);
    let cleared = [(1, 95.0), (2, 80.0), (3, 120.0)].map(|(n, seconds)| Outgoing {
        to: SessionId(n),
        event: WorldEvent::FloorCleared {
            floor: 1,
            difficulty: Difficulty::Normal,
            seconds: Some(seconds),
        },
    });
    f.host
        .route_engine(&mut f.store, cleared.to_vec(), Instant::now());
    let now = Instant::now();
    let mut ask = |f: &mut Fixture, name, params: &[Param]| {
        drain(&mut to_alice);
        let params = net_event::parse_params(&net_event::encode_params(params)).unwrap();
        let asked = net_event::board_request(name, &params).unwrap();
        f.host.board(&mut f.store, SessionId(1), asked, now);
        let answers = drain(&mut to_alice).into_iter();
        let answers = answers.filter(|m| m.type_id == wire::WorldLeaderboardEntries::TYPE_ID);
        let [answer] = &answers.collect::<Vec<_>>()[..] else {
            panic!("not one answer");
        };
        let answer = wire::WorldLeaderboardEntries::from_raw(answer).unwrap();
        (
            answer.unknown_4,
            answer.unknown_7,
            answer.records.expose().clone(),
        )
    };
    let records = |rows: &[(AccountId, f64, &str)]| {
        let mut records = u32::try_from(rows.len()).unwrap().to_le_bytes().to_vec();
        for (at, &(id, score, name)) in (1u8..).zip(rows) {
            records.push(u8::try_from(id.0 * 2).unwrap());
            records.extend(score.to_le_bytes());
            records.extend([at * 2, at * 2, u8::try_from(name.len()).unwrap()]);
            records.extend(name.as_bytes());
        }
        records
    };
    let page = [
        Param::Int64(-1),
        Param::Int(1),
        Param::Int(100),
        Param::Int64(500),
    ];
    let all = [
        (bob, 80.0, "Bob"),
        (alice, 95.0, "Alice"),
        (carol, 120.0, "Carol"),
    ];
    assert_eq!(
        ask(&mut f, net_event::GET_LEADERBOARD, &page),
        (Some(3), Some(2), records(&all))
    );
    let friends = [
        Param::Int64(-1),
        Param::List(vec![Param::Int64(carol.0)]),
        Param::Int64(501),
    ];
    let among = [(alice, 95.0, "Alice"), (carol, 120.0, "Carol")];
    assert_eq!(
        ask(&mut f, net_event::GET_LEADERBOARD_FRIENDS, &friends),
        (Some(2), Some(1), records(&among))
    );

    // A favourite told at once, then held across a relog, and gone after its untick.
    let favorites = |f: &mut Fixture, session| {
        let profile = f
            .host
            .own_profile(&mut f.store, SessionId(session))
            .unwrap();
        let ids = OwnIds {
            entity: 44,
            embedded: Vec::new(),
        };
        let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
        let view = EntityView::parse(&blob).unwrap();
        view.component(0x2d4).unwrap().get(0, 1)
    };
    drain(&mut to_alice);
    f.host.favorite(&mut f.store, SessionId(1), (9, true), now);
    let told = drain(&mut to_alice);
    let told = told.iter().flat_map(update_components).map(|c| c.0);
    assert_eq!(told.collect::<Vec<_>>(), [0x2d4]);
    f.host.leave(&mut f.store, SessionId(1));
    let _ = f.join(4, alice, 44);
    assert_eq!(favorites(&mut f, 4), Some(Val::List(vec![Val::I64(9)])));
    f.host.favorite(&mut f.store, SessionId(4), (9, false), now);
    f.host.leave(&mut f.store, SessionId(4));
    let _ = f.join(5, alice, 44);
    assert_eq!(favorites(&mut f, 5), Some(Val::List(Vec::new())));

    // boards.clear of Bob's time this week.
    let (ends, wall) = f.host.board_period(-1, false, true).unwrap();
    f.host.clear_board(-1, ends, Some(bob));
    let admin = Actor::Admin { uid: 1, pid: 1 };
    f.store
        .metrics()
        .clear(admin, (-1, ends), Some(bob))
        .unwrap();
    let rows = f.host.ranked(&mut f.store, -1, wall).unwrap();
    let ids = rows.iter().map(|row| AccountId(row.id));
    assert_eq!(ids.collect::<Vec<_>>(), [alice, carol]);
    assert!(f.host.board_period(1, false, true).is_err());

    // Last week's stored row stands, though Alice's slot holds this week.
    let (before, inside) = f.host.board_period(-1, true, false).unwrap();
    let score = libretrv_store::Score {
        board: -1,
        period_ends: before,
        score: 70.0,
        at: inside,
    };
    f.store
        .metrics()
        .upsert(&[], &[(alice, vec![score])])
        .unwrap();
    let rows = f.host.ranked(&mut f.store, -1, inside).unwrap();
    let rows = rows.iter().map(|row| (AccountId(row.id), row.score));
    assert_eq!(rows.collect::<Vec<_>>(), [(alice, 70.0)]);
}

/// A contest pays its tiers once after the week, and never for the weeks before.
#[test]
fn a_contest_pays_its_tiers_once_after_the_week_and_never_back() {
    use crate::world::content::{Catalog, EntryContext, PlayerBuilder, StoreData};
    use libretrv_content::tables::{Board, BoardSource, Claim, Claims, ItemDef, LeaderboardTable};
    use libretrv_entity::{
        Body, Change, EntityBuilder, EntityView, ObjectBuilder, UpdateView, Val,
    };
    use libretrv_world::progress::ProgressChange;
    const COINS: &str = "item/currency/coin_bomb_legacy";
    const WEDNESDAY: i64 = 1_793_793_600_000;
    const MONDAY: i64 = 1_794_222_000_000;
    const XP: &str = "$Leaderboard_XPAllClasses_Weekly";
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let claim = |n| Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(COINS.into(), n)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    let keys = ["empowered_4", "booster5_mystic_1", "lootbox_dailychest_1"];
    let claims = keys.into_iter().zip([1, 10, 100]);
    let claims = claims.map(|(key, n)| (format!("contest_{key}"), claim(n)));
    let metric = libretrv_content::tables::player_metric("TotalPrestigeLevels").unwrap();
    let paragon = BoardSource::PlayerMetric { metric };
    let board = |id, contest_only, name: &str, source| Board {
        id,
        name: name.into(),
        reset: 2,
        contest_only,
        tracking: 1,
        source,
    };
    let boards = [
        board(10019, true, XP, BoardSource::XpAllClasses),
        board(50000, false, "", paragon),
    ];
    let coins = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(COINS)
    };
    let mut f = heap_fixture_with(synthetic(), vec![coins], |content| {
        content.leaderboards = LeaderboardTable {
            boards: boards.into_iter().map(|b| (b.id, b)).collect(),
        };
        content.claims = Claims::from_claims(claims);
    });
    let classes = class_page();
    let content = Arc::clone(f.host.registry().content());
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), &content, &players);
    f.host.set_catalog(Arc::new(catalog.unwrap()));
    f.host.registry.set_wall_clock(Instant::now(), WEDNESDAY);
    let contests = Contests::load(&content.leaderboards, &content.claims, |_| None);
    f.host.set_contests(&mut f.store, Some(Arc::new(contests)));
    let alice = f.account("Alice");
    let week = 7 * 86_400_000;
    let past = [MONDAY - week, MONDAY - 2 * week].map(|period_ends| libretrv_store::Score {
        board: 50000,
        period_ends,
        score: 100.0,
        at: period_ends - 1,
    });
    let past = [(alice, past.to_vec())];
    f.store.metrics().upsert(&[], &past).unwrap();
    // A captured contests service, its 0x2E6 empty.
    let mut service = EntityBuilder::new(0x36, 7);
    let captured = Body::new(protocol::CONTESTS_COMPONENT).unwrap();
    service.push_raw(protocol::CONTESTS_COMPONENT, captured.encode());
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = entry.with_sent_service(7, service.assemble().into());
    // Per period of the entry's 0x2E6, its contests' boards; and the periods' ends.
    let listed = |f: &Fixture| {
        let mut at = EntryContext::new(f.hub.0, "hub", WorldKind::Hub, alice.0, 9, 41, [0; 3]);
        at.contests = f.host.contests_body(Instant::now());
        let loaded = entry.player_loaded_messages(&at);
        let service = wire::WorldServiceState::from_raw(&loaded[0]).unwrap();
        let service = EntityView::parse(&service.entity).unwrap();
        let view = service.component(protocol::CONTESTS_COMPONENT).unwrap();
        let list = |value: Option<Val>| match value {
            Some(Val::List(list)) => list,
            other => panic!("{other:?}"),
        };
        let field = |value: &Val, num| match value {
            Val::Obj(object) => object.get(0, num).cloned(),
            _ => None,
        };
        let boards = list(view.get(0, 3)).into_iter().map(|period| {
            let contests = list(field(&period, 0));
            contests.iter().map(|contest| field(contest, 1)).collect()
        });
        let ends = list(view.get(0, 4)).into_iter().map(|end| field(&end, 0));
        (boards.collect::<Vec<Vec<_>>>(), ends.collect::<Vec<_>>())
    };
    // Thursday 11:00 UTC ends the day.
    let ends = [0, WEDNESDAY + 23 * 3_600_000, MONDAY];
    let ends = ends.map(|ms| Some(Val::I64(ms)));
    let both = vec![Some(Val::I64(50000)), Some(Val::I64(10019))];
    assert_eq!(listed(&f), (vec![vec![], vec![], both], ends.to_vec()));
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, Instant::now());
    assert!(f.store.claims().list(alice).unwrap().is_empty());

    let admin = Actor::Admin { uid: 1, pid: 1 };
    let gain = ProgressChange::Gain(25_000);
    let made = f
        .host
        .change_progress(&mut f.store, admin, "xp.grant", alice, None, gain);
    made.unwrap();
    // The week ends; its pay waits a grace.
    let at = |f: &mut Fixture, ms| {
        f.host.registry.set_wall_clock(Instant::now(), ms);
        f.host.think(&mut f.store, Instant::now());
    };
    at(&mut f, MONDAY + 1_000);
    drain(&mut to_alice);
    at(&mut f, MONDAY + 62_000);
    let claims = |m: &RawMessage| {
        let update = m.type_id == wire::WorldEntityUpdate::TYPE_ID;
        update
            && update_components(m)
                .iter()
                .any(|c| c.0 == protocol::CLAIMS_COMPONENT)
    };
    let frames = drain_frames(&mut to_alice).into_iter();
    let frames = frames.filter(|frame| frame.iter().any(claims));
    let [frame] = &frames.collect::<Vec<_>>()[..] else {
        panic!("not one frame of claims");
    };
    let update = frame.last().and_then(|m| m.field(1)?.value.as_bytes());
    let update = UpdateView::parse(update.unwrap()).unwrap();
    let added = update.component(protocol::CLAIMS_COMPONENT).unwrap();
    let added = added.patch(0, 0).unwrap().entries.into_iter();
    let added = added.map(|(_, change)| match change {
        Change::Replace(Val::Obj(element)) => match element.get(0, 1) {
            Some(Val::Obj(claim)) => (claim.get(0, 10).cloned(), claim.get(0, 4).cloned()),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    });
    let text = ["$Claims_ContestDescription", XP, "1", "25000"];
    let text = Some(Val::List(text.map(|s| Val::Str(s.into())).to_vec()));
    let key = |key: &str| Some(Val::Str(key.into()));
    let paid = vec![
        (key("contest_booster5_mystic_1"), text.clone()),
        (key("contest_lootbox_dailychest_1"), text),
    ];
    assert_eq!(added.collect::<Vec<_>>(), paid);
    let coins = |f: &mut Fixture| {
        let held = f.store.items().load(alice).unwrap().into_iter();
        let held = held.filter(|row| row.prefab == COINS);
        held.map(|row| row.count).sum::<u32>()
    };
    assert_eq!(coins(&mut f), 110);
    at(&mut f, MONDAY + 63_000);
    f.host.leave(&mut f.store, SessionId(1));
    let _ = f.join(2, alice, 42);
    at(&mut f, MONDAY + 64_000);
    let claimed = f.store.claims().list(alice).unwrap().len();
    assert_eq!((claimed, coins(&mut f)), (2, 110));

    // Off: no contest listed, and the experience board is not tracked.
    f.host.leave(&mut f.store, SessionId(2));
    f.host.set_contests(&mut f.store, None);
    let next = [MONDAY + 86_400_000, MONDAY + week].map(|ms| Some(Val::I64(ms)));
    let none = vec![Some(Val::I64(0)), next[0].clone(), next[1].clone()];
    assert_eq!(listed(&f), (vec![vec![]; 3], none));
    let bob = f.account("Bob");
    let _ = f.join(3, bob, 43);
    let made = f
        .host
        .change_progress(&mut f.store, admin, "xp.grant", bob, None, gain);
    made.unwrap();
    f.host.leave(&mut f.store, SessionId(3));
    let scores = f.store.metrics().scores(bob, MONDAY + 64_000).unwrap();
    assert!(scores.iter().all(|s| s.board != 10019), "{scores:?}");
}

// the flask

/// The vials of the flask tests, made up as the install's: a consuming self-cast at slot type 7
/// beside its charges (fuel 3, MaxFlasks) and a worn 0x322 of 5 s, `vial_basic` giving MaxFlasks
/// +8 and `vial_balanced` +5.
const VIAL_BASIC: &str = "collections/flask/vial_basic";
const VIAL_BALANCED: &str = "collections/flask/vial_balanced";
const FLASK_FIVE: &str = "abilities/equipment/equip_flask_cooldown_5";

/// A host whose content holds the two vials ([`VIAL_BASIC`]) and a Rejuvenation Station at
/// [`STATION`].
fn flask_fixture() -> Fixture {
    use crate::world::content::{COLLECTION_KINDS, Equippable, PlayerBuilder};
    use libretrv_content::tables::{
        AbilityUses, EffectDetail, Equip, FuelDef, FuelDefs, FuelMode, HealingParameters,
        ITEM_CHARGES_COMPONENT, ITEM_EFFECTS_USE, ItemCatalog, ItemCharges, ItemDef, ItemEffects,
        Modifier, Prefabs, Refiller, SELF_CAST_USE, SlotCooldown, Station, StationBook, UseKind,
        prefab_key,
    };
    const DRINK: &str = "abilities/equipment/use_flask_health_40";
    let vial = |path: &str| {
        let mut vial = free_cast(path, Some(7), &[DRINK]);
        vial.components = vec![SELF_CAST_USE, ITEM_CHARGES_COMPONENT, ITEM_EFFECTS_USE];
        if let UseKind::SelfCast(cast) = &mut vial.kind {
            (cast.state, cast.consumes) = ("drink".into(), true);
        }
        vial.charges = Some(ItemCharges {
            capacity: 1,
            capacity_stat: 16,
            removed_at_empty: false,
            full: String::new(),
            empty: String::new(),
            fuel: 3,
        });
        vial.worn_list = Some(ItemEffects {
            effects: vec![prefab_key(FLASK_FIVE)],
            casts: false,
        });
        vial
    };
    let mut content = (*tables::placeholder()).clone();
    let heal = EffectDetail::Heal {
        heal: HealingParameters {
            health_share: 0.4,
            ..HealingParameters::default()
        },
        resets_save: false,
    };
    let five = EffectDetail::SlotCooldown(SlotCooldown {
        seconds: 5.0,
        slots: vec![7],
    });
    let added = [
        effect_prefab(DRINK, vec![0x1D6], f32::MIN, heal),
        effect_prefab(FLASK_FIVE, vec![0x322], f32::MIN, five),
    ];
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(added));
    content.abilities = AbilityUses::from_uses([vial(VIAL_BASIC), vial(VIAL_BALANCED)])
        .with_readiness(&content.prefabs);
    assert!(content.abilities.drinkable(VIAL_BASIC) && content.abilities.drinkable(VIAL_BALANCED));
    let flask = FuelDef {
        max: 1e5,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: vec![2],
    };
    content.fuels = FuelDefs::from_defs([(3, flask)]);
    let max_flasks = |amount| Modifier {
        stat: 16,
        op: 1,
        amount,
        label: String::new(),
        flags: Modifier::DEFAULT_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let def = |path, amount| ItemDef {
        equip: Some(Equip {
            slot_type: 7,
            modifiers: vec![max_flasks(amount)],
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new(path)
    };
    let mut items: Vec<ItemDef> = content.items.items.clone();
    items.extend([def(VIAL_BASIC, 8.0), def(VIAL_BALANCED, 5.0)]);
    content.items = Arc::new(ItemCatalog::from_items(items));
    let station = Station {
        refiller: Some(Refiller {
            slot_types: vec![7],
            health: true,
            energy: false,
        }),
        ..Station::default()
    };
    content.stations = StationBook::from_stations([(STATION.to_owned(), station)]);
    let vials = [VIAL_BASIC, VIAL_BALANCED].map(|path| Equippable {
        path: path.to_owned(),
        slot_type: Some(7),
    });
    let collections = COLLECTION_KINDS
        .iter()
        .map(|kind| {
            if kind.kind == 6 {
                vials.to_vec()
            } else {
                Vec::new()
            }
        })
        .collect();
    let players = PlayerBuilder::synthetic()
        .with_collections(collections)
        .with_charges(&content.abilities);
    let hub = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    Fixture::start_with_content(None, hub, None, FIRST_ID, Arc::new(content))
}

/// `session`'s player's Q on its basic vial at `at`, as the client sends a drink: the begin and the
/// end of `counter`, drained.
fn drink(f: &mut Fixture, session: u64, counter: i64, at: Instant) {
    use libretrv_world::abilities::AbilityInput;
    let bar = f.host.usable_bar(SessionId(session)).unwrap();
    let item = bar
        .into_iter()
        .find(|(held, _)| held == VIAL_BASIC)
        .unwrap()
        .1;
    push(f, begin(item, counter, VIAL_BASIC), at);
    let (path, until) = (VIAL_BASIC.to_owned(), None);
    push(
        f,
        AbilityInput::End {
            counter,
            path,
            until,
        },
        at,
    );
    f.host.drain_inbox(&mut f.store, SessionId(session));
}

/// Q drinks the chosen flask, quick presses each drink, the count is kept over a rejoin and a
/// station fills it; another vial's choice greys Q for its 5 s, and so does a class switch
/// ([`flask_fixture`]).
#[test]
fn a_flask_drinks_on_q_keeps_its_charges_and_fills_at_a_station() {
    use libretrv_content::tables::ITEM_CHARGES_COMPONENT;
    use libretrv_entity::{Body, Change, ComponentView, Val};

    const BALANCED: &str = VIAL_BALANCED;
    let mut f = flask_fixture();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.own_all(alice);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let pool = |f: &Fixture| {
        let pools = f.host.registry().fuel(SessionId(1));
        pools
            .into_iter()
            .find(|(kind, _)| *kind == 3)
            .unwrap()
            .1
            .amount
    };
    // A new player's flask is full: MaxFlasks 8, the chosen vial's.
    assert!((pool(&f) - 8.0).abs() < f32::EPSILON);
    let charges = |shown: i64| {
        let mut body = Body::new(ITEM_CHARGES_COMPONENT).unwrap();
        body.set(0, Val::Int(shown)).unwrap();
        vec![(ITEM_CHARGES_COMPONENT, body.encode())]
    };
    let cancelled =
        |messages: &[RawMessage]| names(messages).contains(&"CancelInteractionRPC".into());
    let q = |f: &mut Fixture, counter: i64, at: Instant| drink(f, 1, counter, at);

    // Q: one charge, told to everyone with the bottle's count in the same update; not cancelled.
    let t0 = Instant::now();
    q(&mut f, 1, t0);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(fuel_told(&told), [(41, (3, 8.0, 7.0), Some(230))]);
    assert_eq!(fuel_told(&seen), [(41, (3, 8.0, 7.0), Some(230))]);
    assert_eq!(bar_patches(&told), [charges(7)]);
    assert!(!cancelled(&told) && !cancelled(&seen));
    // A second press 0.4 s later, the first's drink still playing, drinks too.
    q(&mut f, 2, t0 + Duration::from_millis(400));
    let told = drain(&mut to_alice);
    assert_eq!(fuel_told(&told), [(41, (3, 7.0, 6.0), Some(230))]);
    assert!(!cancelled(&told));

    // Out and in again: the count is kept, and Bob's view of her bottle shows it.
    f.host.leave(&mut f.store, SessionId(1));
    let (mut to_alice, _) = f.join(1, alice, 41);
    assert!((pool(&f) - 6.0).abs() < f32::EPSILON);
    let full = |m: &RawMessage| m.type_id == wire::WorldPlayerFullData::TYPE_ID;
    let arrival = drain(&mut to_bob).into_iter().find(full).unwrap();
    // The override as a prefab's carries it: its wire, its length, its body.
    let (wire, body) = charges(6).remove(0);
    let mut shown = Vec::new();
    libretrv_content::varint::write_uleb(wire, &mut shown);
    libretrv_content::varint::write_uleb(body.len() as u64, &mut shown);
    shown.extend(body);
    assert!(
        shown_blob(&arrival)
            .windows(shown.len())
            .any(|w| w == shown)
    );

    // The Rejuvenation Station fills it, not cancelled.
    f.step(1, [40.0, 0.0, 0.0]);
    let cell = [f.spawn[0] as i32 + 41, 85, f.spawn[2] as i32];
    let hub = f.hub;
    f.host
        .place_object_for_admin(&mut f.store, Actor::server(), hub, STATION_ITEM, cell, 0)
        .unwrap();
    let station = objects_in(&drain(&mut to_alice)).0[0].entity;
    drain(&mut to_bob);
    f.host
        .world_interaction(&mut f.store, SessionId(1), station as i64, 7);
    let told = drain(&mut to_alice);
    assert_eq!(fuel_told(&told), [(41, (3, 6.0, 8.0), Some(230))]);
    assert_eq!(bar_patches(&told), [charges(8)]);
    assert!(!cancelled(&told));

    // Another vial greys Q for its own 5 s, the 0x322 it wears; so does a class switch, with the
    // switch's empty strings.
    let started = |messages: &[RawMessage]| {
        let patch = |body: Vec<u8>| {
            ComponentView::parse_delta(0x112, &body)
                .ok()?
                .named_patch(0, 2)
        };
        let entries = deltas(messages, 41, 0x112).into_iter().filter_map(patch);
        let entries = entries.flat_map(|patch| patch.entries);
        let started = entries.filter_map(|(path, change)| match change {
            Change::Replace(Val::Obj(entry)) => {
                let sound = match entry.get(0, 4) {
                    Some(Val::Str(sound)) => sound.clone(),
                    _ => String::new(),
                };
                Some((path, entry.get(0, 2).cloned(), sound))
            }
            _ => None,
        });
        started.collect::<Vec<_>>()
    };
    f.host
        .equip(&mut f.store, SessionId(1), 6, BALANCED)
        .unwrap();
    let five = Some(Val::F64(5.0));
    let sound = "$SFX_COOLDOWN".to_owned();
    assert_eq!(
        started(&drain(&mut to_alice)),
        [(BALANCED.to_owned(), five.clone(), sound)]
    );
    f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    let told = started(&drain(&mut to_alice));
    assert!(
        told.contains(&(BALANCED.to_owned(), five, String::new())),
        "{told:?}"
    );
}

/// A world change keeps the flask's charges: the leave stores the count, and the next entry's own
/// entity shows it, its pool 3 in 0x1CC and its vial's 0x174 f0, as every official own entry
/// did (OBSERVED, na 10 of 10 and aw 16 of 16 entries equal to the count before them).
#[test]
fn a_world_change_keeps_the_flasks_charges_in_the_store_and_on_the_own_entity() {
    use crate::world::content::OwnIds;
    use libretrv_content::tables::ITEM_CHARGES_COMPONENT;
    use libretrv_entity::{Body, EntityView, Val};

    let mut f = flask_fixture();
    let alice = f.account("Alice");
    f.own_all(alice);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    // Two drinks: 8 to 6.
    let t0 = Instant::now();
    drink(&mut f, 1, 1, t0);
    drink(&mut f, 1, 2, t0 + Duration::from_millis(400));
    assert_eq!(fuel_told(&drain(&mut to_alice)).len(), 2);

    // It leaves its world: the store keeps 6.
    f.host.leave(&mut f.store, SessionId(1));
    let profile = f.store.profile().load(alice).unwrap();
    let extra = profile.meta.and_then(|row| row.value.extra).unwrap();
    assert_eq!(extra[super::flask::FLASK_KEY]["charges"], 6);

    // It enters the next: its own entity, as the connection builds it, shows 6 in its pool and
    // on its vial.
    f.join(2, alice, 43);
    let own = f.host.own_profile(&mut f.store, SessionId(2)).unwrap();
    let ids = OwnIds {
        entity: 43,
        embedded: f.host.own_ids(EntityId(43)).embedded,
    };
    let blob = f.host.entry.players().own(&own, &ids, 7).unwrap();
    let entity = EntityView::parse(&blob).unwrap();
    let Some(Val::Obj(pools)) = entity.component(0x1CC).and_then(|c| c.field(1)) else {
        panic!("the own entity holds no pools");
    };
    let flask = [0, 1].into_iter().find_map(|map| match pools.get(0, map) {
        Some(Val::Map(held)) => held.iter().find(|(kind, _)| *kind == 3).cloned(),
        _ => None,
    });
    let Some((_, Val::Obj(pool))) = flask else {
        panic!("no flask pool in {pools:?}");
    };
    assert_eq!(pool.get(0, 0), Some(&Val::F32(6.0)));
    // The vial's override as a prefab's carries it: its wire, its length, its body.
    let mut charges = Body::new(ITEM_CHARGES_COMPONENT).unwrap();
    charges.set(0, Val::Int(6)).unwrap();
    let charges = charges.encode();
    let mut shown = Vec::new();
    libretrv_content::varint::write_uleb(ITEM_CHARGES_COMPONENT, &mut shown);
    libretrv_content::varint::write_uleb(charges.len() as u64, &mut shown);
    shown.extend(charges);
    let bar = entity.component(0x194).unwrap().body();
    assert!(bar.windows(shown.len()).any(|w| w == shown));
}

// the emblems in the flask

/// An emblem goes into the flask by 0x22E's `Equip (key, index)`: kept, shown on the bar and in
/// 0x22E, counted for power rank, and the vial greys for its 5 s; the checks refuse a key in the
/// other slot and a vial's key under the all-collections switch; one newly earned fills the
/// empty slot; `Unequip (index)` takes it out in place, and a rejoin finds the pair and the
/// charges as they were. One taken away stops working: the all-collections switch turned off,
/// its listener no longer hears a drink. The vial and emblems are made up as the install's: each
/// emblem wears a listener and the 0x322 of 5 s, the Bountiful one a charge back on a drink that
/// the engine runs, the other one it does not run here.
#[test]
fn an_emblem_put_in_the_flask_is_kept_shown_and_counted() {
    use super::flask::{FLASK_KEY, Kept};
    use crate::world::content::{
        COLLECTION_KINDS, EMBLEM_KIND, Equippable, FLASK_USER, PlayerBuilder,
    };
    use libretrv_content::tables::{
        AbilityUses, Applies, EffectDetail, Equip, FuelDef, FuelDefs, FuelMode, HealingParameters,
        ITEM_CHARGES_COMPONENT, ITEM_EFFECTS_USE, ItemCatalog, ItemCharges, ItemDef, ItemEffects,
        Modifier, PowerRankTable, Prefabs, SELF_CAST_USE, SlotCooldown, USE_TRIGGER_COMPONENT,
        UseKind, UseTrigger, prefab_key,
    };
    use libretrv_entity::{Body, Change, ComponentView, Obj, Val};
    use libretrv_world::abilities::AbilityInput;

    const BASIC: &str = "collections/flask/vial_basic";
    const CRIT: &str = "collections/flask/effect_crit";
    const NOCONSUME: &str = "collections/flask/effect_noconsume";
    const DRINK: &str = "abilities/equipment/use_flask_health_40";
    const FIVE: &str = "abilities/equipment/equip_flask_cooldown_5";
    const REFUND: &str = "abilities/equipment/use_flask_restorecharge";
    const REFUND_EFFECT: &str = "abilities/equipment/use_flask_restorecharge_effect";
    let mut vial = free_cast(BASIC, Some(7), &[DRINK]);
    vial.components = vec![SELF_CAST_USE, ITEM_CHARGES_COMPONENT, ITEM_EFFECTS_USE];
    if let UseKind::SelfCast(cast) = &mut vial.kind {
        (cast.state, cast.consumes) = ("drink".into(), true);
    }
    vial.charges = Some(ItemCharges {
        capacity: 1,
        capacity_stat: 16,
        removed_at_empty: false,
        full: String::new(),
        empty: String::new(),
        fuel: 3,
    });
    vial.worn_list = Some(ItemEffects {
        effects: vec![prefab_key(FIVE)],
        casts: false,
    });
    let emblem = |path: &str, listener: &str| {
        let mut emblem = wearing(path, &[listener, FIVE]);
        emblem.slot_type = Some(30);
        emblem
    };
    let mut content = (*tables::placeholder()).clone();
    let heal = EffectDetail::Heal {
        heal: HealingParameters {
            health_share: 0.4,
            ..HealingParameters::default()
        },
        resets_save: false,
    };
    let five = EffectDetail::SlotCooldown(SlotCooldown {
        seconds: 5.0,
        slots: vec![7],
    });
    let refund = EffectDetail::UseTrigger(UseTrigger {
        applies: Applies {
            effect: prefab_key(REFUND_EFFECT),
            by_holder: true,
            transient: false,
            removed_at_end: true,
        },
        cooldown: 0.0,
        chance: 1.0,
        on_consume: true,
        item_type: 7,
    });
    let charge_back = EffectDetail::Fuel {
        kind: 3,
        amount: 1.0,
    };
    let added = [
        effect_prefab(DRINK, vec![0x1D6], f32::MIN, heal),
        effect_prefab(FIVE, vec![0x322], f32::MIN, five),
        effect_prefab(REFUND, vec![USE_TRIGGER_COMPONENT], f32::MIN, refund),
        effect_prefab(REFUND_EFFECT, vec![0x20C], 0.0, charge_back),
    ];
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(added));
    let uses = [
        vial,
        emblem(CRIT, "abilities/equipment/use_flask_criticalhit"),
        emblem(NOCONSUME, REFUND),
    ];
    content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
    content.fuels = FuelDefs::from_defs([(
        3,
        FuelDef {
            max: 1e5,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: vec![2],
        },
    )]);
    let max_flasks = Modifier {
        stat: 16,
        op: 1,
        amount: 8.0,
        label: String::new(),
        flags: Modifier::DEFAULT_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let def = |path, slot_type, modifiers: Vec<Modifier>, power_rank_key| ItemDef {
        equip: Some(Equip {
            slot_type,
            modifiers,
            power_rank_key,
            class: -1,
        }),
        ..ItemDef::new(path)
    };
    let mut items: Vec<ItemDef> = content.items.items.clone();
    items.extend([
        def(BASIC, 7, vec![max_flasks], 0),
        def(CRIT, 30, Vec::new(), 310),
        def(NOCONSUME, 30, Vec::new(), 310),
    ]);
    content.items = Arc::new(ItemCatalog::from_items(items));
    content.power_ranks = PowerRankTable {
        rows: [(310, 50)].into(),
    };
    let held = |paths: &[&str], slot_type| {
        let held = paths.iter().map(|path| Equippable {
            path: (*path).to_owned(),
            slot_type: Some(slot_type),
        });
        held.collect::<Vec<_>>()
    };
    let collections = COLLECTION_KINDS
        .iter()
        .map(|kind| match kind.kind {
            6 => held(&[BASIC], 7),
            EMBLEM_KIND => held(&[CRIT, NOCONSUME], kind.slot_type),
            _ => Vec::new(),
        })
        .collect();
    let players = PlayerBuilder::synthetic()
        .with_collections(collections)
        .with_charges(&content.abilities);
    let hub = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with_content(None, hub, None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.own_all(alice);
    let kept = Kept {
        charges: Some(5),
        emblems: Default::default(),
    };
    (f.host)
        .store_extra(&mut f.store, alice, FLASK_KEY, &kept)
        .unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let alice_session = SessionId(1);
    let flask_user = |pair: [&str; 2]| {
        let pair = Val::List(pair.map(|key| Val::Str(key.into())).to_vec());
        let mut body = Body::new(FLASK_USER).unwrap();
        body.set(0, Val::List(vec![Val::Obj(Obj::new().with(0, pair)); 18]))
            .unwrap();
        body.encode()
    };
    let entries = |body: &[u8], wire| {
        let view = ComponentView::parse_delta(wire, body).unwrap();
        view.patch(0, 0).unwrap().entries
    };
    let flask_effect = |f: &Fixture, label: &str| {
        let stats = f.host.registry().stats(alice_session).unwrap();
        let mods = stats.modifiers().values();
        let mods = mods.filter(|m| m.label == label && m.stat == 25);
        mods.map(|m| m.amount).sum::<f32>()
    };
    let rank = f.host.registry().power_rank(alice_session).unwrap();

    // Index 1: one update holds the slot whole with its 0x82 f0 31, the binding and 0x22E whole
    // with the key at [class].f0[1] of all 18 classes; +50 under `FlaskEffect2`; the vial's 5 s.
    f.host
        .place_emblem(&mut f.store, alice_session, 1, Some(NOCONSUME))
        .unwrap();
    let told = drain(&mut to_alice);
    let update = told
        .iter()
        .find(|m| update_components(m).iter().any(|c| c.0 == FLASK_USER));
    let components = update_components(update.expect("an update with 0x22E"));
    let wires: Vec<u64> = components.iter().map(|c| c.0).collect();
    let at = |wire| wires.iter().position(|w| *w == wire).unwrap();
    assert!(
        wires.contains(&0x194) && wires.contains(&0x84),
        "{wires:x?}"
    );
    assert!(
        !wires.contains(&0x1bc),
        "the emblem's choice is not 0x1BC's"
    );
    assert_eq!(components[at(FLASK_USER)].1, flask_user(["", NOCONSUME]));
    let mut slot_31 = Body::new(0x82).unwrap();
    slot_31.set(0, Val::Int(31)).unwrap();
    let placed = entries(&components[at(0x194)].1, 0x194);
    let [(_, Change::Update(Val::Obj(slot)))] = &placed[..] else {
        panic!("{placed:?}");
    };
    match slot.get(0, 0) {
        Some(Val::Prefab {
            path, overrides, ..
        }) => {
            assert_eq!(path, NOCONSUME);
            assert!(
                overrides.contains(&(0x82, slot_31.encode())),
                "{overrides:?}"
            );
        }
        other => panic!("{other:?}"),
    }
    let bound = entries(&components[at(0x84)].1, 0x84);
    let bar_slot =
        |(t, c): &(u64, Change)| *t == 31 && matches!(c, Change::Update(Val::Int(n)) if *n >= 0);
    assert!(bound.iter().any(bar_slot), "{bound:?}");
    assert_eq!(flask_effect(&f, "FlaskEffect2"), 50.0);
    assert_eq!(f.host.registry().power_rank(alice_session), Some(rank + 50));
    let cooled = deltas(&told, 41, 0x112).into_iter().any(|body| {
        let patch = ComponentView::parse_delta(0x112, &body)
            .ok()
            .and_then(|v| v.named_patch(0, 2));
        patch.is_some_and(|patch| {
            patch.entries.iter().any(|(path, change)| match change {
                Change::Replace(Val::Obj(entry)) => {
                    path == BASIC && entry.get(0, 2) == Some(&Val::F64(5.0))
                }
                _ => false,
            })
        })
    });
    assert!(cooled, "the vial's 5 s");
    // Bob sees the slot and its binding, not 0x22E.
    let seen = drain(&mut to_bob);
    assert!(!deltas(&seen, 41, 0x194).is_empty() && !deltas(&seen, 41, 0x84).is_empty());
    assert!(deltas(&seen, 41, FLASK_USER).is_empty());

    // Refused: the same key at index 0, an index past 1, and a vial's key, which the switch
    // owns; nothing is told.
    for (index, key) in [(0, NOCONSUME), (2, CRIT), (0, BASIC)] {
        let refused = f
            .host
            .place_emblem(&mut f.store, alice_session, index, Some(key));
        assert!(refused.is_err(), "{index} {key}");
    }
    assert!(deltas(&drain(&mut to_alice), 41, FLASK_USER).is_empty());

    // Earned, a new emblem goes into the empty slot 0.
    f.collect(alice, &[(EMBLEM_KIND, CRIT.to_owned())]);
    let told = drain(&mut to_alice);
    assert_eq!(
        deltas(&told, 41, FLASK_USER),
        [flask_user([CRIT, NOCONSUME])]
    );
    assert_eq!(flask_effect(&f, "FlaskEffect1"), 50.0);

    // `Unequip (1)` empties slot 31 in place: the binding −1, the modifier gone.
    f.host
        .place_emblem(&mut f.store, alice_session, 1, None)
        .unwrap();
    let told = drain(&mut to_alice);
    assert_eq!(deltas(&told, 41, FLASK_USER), [flask_user([CRIT, ""])]);
    let bound = deltas(&told, 41, 0x84);
    let unbound = (31, Change::Update(Val::Int(-1)));
    assert!(entries(&bound[0], 0x84).contains(&unbound));
    assert_eq!(flask_effect(&f, "FlaskEffect2"), 0.0);

    // The store kept the charges beside the pair, and a rejoin finds both.
    let stored: Kept = f.host.stored_extra(&mut f.store, alice, FLASK_KEY);
    assert_eq!(stored.charges, Some(5));
    f.host.leave(&mut f.store, alice_session);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let profile = f.host.player_profile(&mut f.store, alice_session).unwrap();
    let shown = f.host.entry.players().emblems(&profile);
    assert_eq!(shown, [CRIT.to_owned(), String::new()]);
    let pools = f.host.registry().fuel(alice_session);
    let pool = pools.iter().find(|(kind, _)| *kind == 3).unwrap().1.amount;
    assert!((pool - 5.0).abs() < f32::EPSILON);
    assert_eq!(flask_effect(&f, "FlaskEffect1"), 50.0);

    // The Bountiful emblem, placed under the switch, gives its charge back on a drink past the
    // 5 s; the switch off takes it away, and the next drink, of the vial she earned, spends its
    // charge alone.
    let q = |f: &mut Fixture, to: &mut OutboxReader, counter: i64, at: Instant| {
        // A tick at `at` first, which runs the vial's 5 s out.
        f.host.think(&mut f.store, at);
        drain(to);
        let bar = f.host.usable_bar(alice_session).unwrap();
        let item = bar.into_iter().find(|(held, _)| held == BASIC).unwrap().1;
        push(f, begin(item, counter, BASIC), at);
        let (path, until) = (BASIC.to_owned(), None);
        let end = AbilityInput::End {
            counter,
            path,
            until,
        };
        push(f, end, at);
        f.host.drain_inbox(&mut f.store, alice_session);
        fuel_told(&drain(to))
    };
    f.host
        .place_emblem(&mut f.store, alice_session, 1, Some(NOCONSUME))
        .unwrap();
    let t0 = Instant::now();
    f.host.think(&mut f.store, t0);
    let spend = |from: f32| (41, (3, from, from - 1.0), Some(230));
    let back = |to: f32| (41, (3, to - 1.0, to), Some(230));
    let told = q(&mut f, &mut to_alice, 1, t0 + Duration::from_secs(6));
    assert_eq!(told, [spend(5.0), back(5.0)]);
    f.collect(alice, &[(6, BASIC.to_owned())]);
    f.host
        .switch_collections(&mut f.store, Actor::server(), alice, false)
        .unwrap();
    let told = q(&mut f, &mut to_alice, 2, t0 + Duration::from_secs(12));
    assert_eq!(told, [spend(5.0)]);
}

/// The entity of the `challengeservice` the challenge tests' entry sends.
const CHALLENGE_SERVICE: u64 = 7;

/// 2026-11-24, a Tuesday, at 14:00 UTC: away from the 11:00 game-day roll.
const TUESDAY_14: i64 = 1_795_528_800_000;

/// The Dragon Coin and the Lesser Dragon Cache of the challenge tests' claims.
const DRAGON_COIN: &str = "item/crafting/dragoncoin";
const DRAGON_CACHE: &str = "item/lootbox/dragon/generic_lesser2";

/// The challenge tests' host: an entry whose `challengeservice` is [`CHALLENGE_SERVICE`], the one
/// challenge `highlands_quest` of three tiers and its claims as the install's (5 Dragon Coins a
/// day, then 1 coin, a cache, a cache), doubled on Fridays, a mastery track to level 11, a store
/// catalog, and the players in a zone-8 adventure world.
fn challenge_fixture() -> Fixture {
    challenge_fixture_with(&[])
}

/// [`challenge_fixture`] with the dungeon challenges `more`, `(key, biome path)`, in its table.
fn challenge_fixture_with(more: &[(&str, &str)]) -> Fixture {
    challenge_fixture_of(more, &[5, 40, 99])
}

/// [`challenge_fixture_with`], each challenge's levels of the `goals`.
fn challenge_fixture_of(more: &[(&str, &str)], goals: &[i64]) -> Fixture {
    use crate::protocol::challenges::{CHALLENGE_SERVICE_COMPONENT, service_body};

    use crate::world::content::{Catalog, ChallengesData, PlayerBuilder, Schedule, StoreData};
    use libretrv_content::tables::{
        Challenge, ChallengeGoal, ChallengeLevel, ChallengeShow, Challenges, Claim, Claims,
        ItemCatalog, ItemDef, MasteryTable,
    };
    use libretrv_entity::{EntityBuilder, ObjectBuilder, Val};
    let mut service = EntityBuilder::new(0x36, CHALLENGE_SERVICE.cast_signed());
    service.push_raw(CHALLENGE_SERVICE_COMPONENT, service_body(None));
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = entry.with_sent_service(CHALLENGE_SERVICE, service.assemble().into());
    let levels = (goals.iter().copied())
        .zip(1..)
        .map(|(goal, level)| ChallengeLevel {
            name: "$zq_highlands".to_owned(),
            goal,
            claim: format!("challenge_level_{level}"),
            ..ChallengeLevel::default()
        });
    let levels: Vec<ChallengeLevel> = levels.collect();
    let quest = |(key, path): &(&str, &str)| Challenge {
        key: (*key).to_owned(),
        levels: levels.clone(),
        goal: ChallengeGoal::Quest {
            biomes: vec![(*path).to_owned()],
        },
        show: ChallengeShow::None,
    };
    let quests = [("highlands_quest", "biome/highlands01")]
        .iter()
        .chain(more);
    let claim = |item: &str, count| {
        let mut object = ObjectBuilder::new("claimprefab").unwrap();
        object.set_in(0, 11, Val::Bool(true)).unwrap();
        Claim {
            kind: "ClaimPrefab".into(),
            items: vec![(item.into(), count)],
            object: object.encode(),
            auto: true,
            ..Claim::default()
        }
    };
    let claims = [
        ("challenge_daily", claim(DRAGON_COIN, 5)),
        ("challenge_level_1", claim(DRAGON_COIN, 1)),
        ("challenge_level_2", claim(DRAGON_CACHE, 1)),
        ("challenge_level_3", claim(DRAGON_CACHE, 1)),
        ("challenge_level_4", claim(DRAGON_CACHE, 1)),
    ];
    let claims = Claims::from_claims(claims.map(|(key, claim)| (key.to_owned(), claim)));
    let item = |prefab: &str, name: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        name_key: name.into(),
        ..ItemDef::new(prefab)
    };
    let items = vec![
        item(DRAGON_COIN, "$zq_coin"),
        item(DRAGON_CACHE, "$zq_cache"),
    ];
    let mut content =
        Arc::unwrap_or_clone(tables::placeholder()).with_items(ItemCatalog::from_items(items));
    let names = [
        (
            libretrv_world::CHALLENGE_REWARD,
            "Challenge completed! You earned {0}: {1} ({2})",
        ),
        ("$zq_coin", "Dragon Coin"),
        ("$zq_highlands", "Medieval Highlands"),
    ];
    (content.names).extend(names.map(|(key, text)| (key.to_owned(), text.to_owned())));
    content.challenges = Challenges {
        list: quests.map(quest).collect(),
        daily: "challenge_daily".to_owned(),
        ..Challenges::default()
    };
    // Friday (4) doubles the four claims (FACT, as dailybonus.binfab's eight `claim` effects).
    let doubled = [
        "challenge_daily",
        "challenge_level_1",
        "challenge_level_2",
        "challenge_level_3",
    ];
    content.daily_bonus.claims = [(4, doubled.map(|key| (key.to_owned(), 2.0)).to_vec())].into();
    content.mastery = MasteryTable {
        deltas: vec![0; 12],
        level_rewards: vec![Vec::new(); 12],
        ..MasteryTable::default()
    };
    let schedule = Schedule::new(
        ChallengesData::builtin(),
        &content.challenges,
        &claims,
        &|_| false,
    );
    content.claims = claims;
    let content = Arc::new(content);
    let mut f = Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, content);
    f.host.set_schedule(Arc::new(schedule));
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let tier = ZoneLevel::new(8).unwrap();
    let world = f
        .host
        .create_tier_world(&mut f.store, admin, tier, Some(42));
    f.hub = world.unwrap().world.id;
    f
}

/// `account` at TRV mastery `level`, as the store keeps it.
fn master(f: &mut Fixture, account: AccountId, level: u32) {
    let mastery = serde_json::json!({"level": level, "xp": 0, "total": 0});
    let kept = f
        .host
        .store_extra(&mut f.store, account, progress::MASTERY_KEY, &mastery);
    kept.unwrap();
}

/// `account`'s challenge record as the store keeps it, `None` before any write.
fn stored_challenges(f: &mut Fixture, account: AccountId) -> Option<serde_json::Value> {
    let profile = f.store.profile().load(account).unwrap();
    let extra = profile.meta.and_then(|row| row.value.extra)?;
    extra.get(challenges::CHALLENGES_KEY).cloned()
}

/// `session`'s entry of its world now: the `challengeservice`'s 0x24E and its own 0x250.
fn challenge_entry(f: &mut Fixture, session: u64, account: AccountId) -> (Vec<u8>, Vec<u8>) {
    use crate::world::content::EntryContext;
    use libretrv_entity::EntityView;
    let profile = f
        .host
        .own_profile(&mut f.store, SessionId(session))
        .unwrap();
    let entity = 40 + session;
    let at = EntryContext::new(
        f.hub.0,
        "w",
        WorldKind::Adventure,
        account.0,
        9,
        entity,
        [0; 3],
    );
    let mut at = at.with_profile(profile, Vec::new());
    at.challenge = f.host.challenge_service(SessionId(session));
    let loaded = f.host.entry.player_loaded_messages(&at);
    let wire = protocol::challenges::CHALLENGE_SERVICE_COMPONENT;
    let service = wire::WorldServiceState::from_raw(&loaded[0]).unwrap();
    let service = EntityView::parse(&service.entity).unwrap();
    let service = service.component(wire).unwrap().body().to_vec();
    let own = loaded
        .iter()
        .find(|message| message.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID);
    let blob = own.unwrap().field(2).unwrap().value.as_bytes().unwrap();
    let own = EntityView::parse(blob).unwrap();
    let own = own.component(protocol::challenges::CHALLENGES_COMPONENT);
    (service, own.unwrap().body().to_vec())
}

/// The frames of `reader` that update the own 0x250 or the challenge service, each as its
/// updates' `(entity, component, body)`.
fn challenge_frames(reader: &mut OutboxReader) -> Vec<Vec<(u64, u64, Vec<u8>)>> {
    let wires = [
        protocol::challenges::CHALLENGES_COMPONENT,
        protocol::challenges::CHALLENGE_SERVICE_COMPONENT,
    ];
    let updates = |frame: Vec<RawMessage>| -> Vec<(u64, u64, Vec<u8>)> {
        let updates = frame.into_iter().filter(|message| {
            message.type_id == wire::WorldEntityUpdate::TYPE_ID
                && update_components(message)
                    .iter()
                    .any(|(c, _)| wires.contains(c))
        });
        let updates = updates.flat_map(|message| {
            let entity = message.field(0).and_then(|f| f.value.as_int()).unwrap() as u64;
            let components = update_components(&message).into_iter();
            components.map(move |(component, body)| (entity, component, body))
        });
        updates.collect()
    };
    let frames = drain_frames(reader).into_iter().map(updates);
    frames.filter(|frame| !frame.is_empty()).collect()
}

/// The run a 0x24E body shows: its duration, key and id, `(-1.0, "", -1)` idle.
fn service_run(body: &[u8]) -> (f32, String, i64) {
    use libretrv_entity::{ComponentView, Val};
    let wire = protocol::challenges::CHALLENGE_SERVICE_COMPONENT;
    let view = ComponentView::parse(wire, body).unwrap();
    let Some(Val::Obj(run)) = view.get(0, 2) else {
        panic!("no f2");
    };
    match (run.get(0, 1), run.get(0, 2), run.get(0, 5)) {
        (Some(Val::F32(lasts)), Some(Val::Str(key)), Some(Val::I64(id))) => {
            (*lasts, key.clone(), *id)
        }
        other => panic!("{other:?}"),
    }
}

/// A run starts at 14:00 and ends at 14:20, told to each player in the world
/// as its entry shows it, and neither writes anything.
#[test]
fn a_challenge_starts_and_ends_on_the_clock() {
    use libretrv_entity::{Change, ComponentView, Val};
    const KEY: &str = "highlands_quest";
    let at = |f: &mut Fixture, ms| {
        f.host.registry.set_wall_clock(Instant::now(), ms);
        f.host.think(&mut f.store, Instant::now());
    };
    let mut f = challenge_fixture();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    master(&mut f, alice, 10);
    f.host
        .registry
        .set_wall_clock(Instant::now(), TUESDAY_14 - 10_000);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let (service, own) = challenge_entry(&mut f, 1, alice);
    assert_eq!(service_run(&service), (-1.0, String::new(), -1));
    let wire = protocol::challenges::CHALLENGES_COMPONENT;
    assert_eq!(ComponentView::parse(wire, &own).unwrap().field(3), None);
    at(&mut f, TUESDAY_14 - 5_000);
    drain(&mut to_alice);
    drain(&mut to_bob);

    // 14:00: Alice's own delta, then the service; Bob, below mastery 10, the service alone.
    at(&mut f, TUESDAY_14);
    let frames = challenge_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {frames:?}");
    };
    let [(41, 0x250, delta), (CHALLENGE_SERVICE, 0x24e, running)] = &frame[..] else {
        panic!("{frame:?}");
    };
    assert_eq!(service_run(running), (1200.0, KEY.to_owned(), TUESDAY_14));
    let delta = ComponentView::parse_delta(wire, delta).unwrap();
    assert_eq!(delta.field(3), Some(Val::Str(KEY.to_owned())));
    assert_eq!(delta.field(4), Some(Val::I64(TUESDAY_14)));
    assert_eq!(delta.patch(0, 1).unwrap().count, 2);
    let statuses = delta.patch(0, 0).unwrap();
    let [(0, Change::Update(Val::Obj(record)))] = &statuses.entries[..] else {
        panic!("{statuses:?}");
    };
    let Some(Val::Obj(status)) = record.get(0, 1) else {
        panic!("{record:?}");
    };
    let level = (status.get(0, 0), status.get(0, 2));
    assert_eq!(level, (Some(&Val::Str(KEY.to_owned())), Some(&Val::Int(1))));
    let frames = challenge_frames(&mut to_bob);
    let [frame] = &frames[..] else {
        panic!("not one frame: {frames:?}");
    };
    assert!(
        matches!(&frame[..], [(CHALLENGE_SERVICE, 0x24e, _)]),
        "{frame:?}"
    );
    assert_eq!(stored_challenges(&mut f, alice), None);

    // 14:10: a rejoin enters the run, and the world's players get no second start.
    at(&mut f, TUESDAY_14 + 600_000);
    f.host.leave(&mut f.store, SessionId(1));
    let (mut to_alice, _) = f.join(3, alice, 43);
    let (service, own) = challenge_entry(&mut f, 3, alice);
    assert_eq!(service_run(&service), (1200.0, KEY.to_owned(), TUESDAY_14));
    let own = ComponentView::parse(wire, &own).unwrap();
    assert_eq!(own.field(3), Some(Val::Str(KEY.to_owned())));
    at(&mut f, TUESDAY_14 + 601_000);
    assert!(challenge_frames(&mut to_alice).is_empty());
    assert!(challenge_frames(&mut to_bob).is_empty());

    // 14:20: the end clears what Alice played; Bob gets the idle service alone.
    at(&mut f, TUESDAY_14 + 1_200_000);
    let frames = challenge_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {frames:?}");
    };
    let [(43, 0x250, cleared), (CHALLENGE_SERVICE, 0x24e, idle)] = &frame[..] else {
        panic!("{frame:?}");
    };
    assert_eq!(service_run(idle), (-1.0, String::new(), -1));
    let cleared = ComponentView::parse_delta(wire, cleared).unwrap();
    let fields = [3, 4, 6].map(|num| cleared.field(num));
    let empty = Some(Val::Str(String::new()));
    assert_eq!(fields, [empty.clone(), Some(Val::I64(0)), empty]);
    assert_eq!(cleared.patch(0, 1).unwrap().count, 0);
    let frames = challenge_frames(&mut to_bob);
    assert!(
        matches!(&frames[..], [frame] if matches!(&frame[..], [(CHALLENGE_SERVICE, 0x24e, _)]))
    );
    assert_eq!(stored_challenges(&mut f, alice), None);
}

/// The client's first ack of a run's alert sets f6 to the run's key, stored
/// and told; the next gets nothing (FACT, `FUN_140639670`).
#[test]
fn the_alert_ack_sets_f6_once() {
    use libretrv_entity::{ComponentView, Val};
    let mut f = challenge_fixture();
    let alice = f.account("Alice");
    master(&mut f, alice, 10);
    f.host
        .registry
        .set_wall_clock(Instant::now(), TUESDAY_14 + 60_000);
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, Instant::now());
    drain(&mut to_alice);
    f.host.challenge_alert_seen(&mut f.store, SessionId(1));
    let frames = challenge_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {frames:?}");
    };
    let [(41, 0x250, seen)] = &frame[..] else {
        panic!("{frame:?}");
    };
    let seen = ComponentView::parse_delta(protocol::challenges::CHALLENGES_COMPONENT, seen);
    let key = Some(Val::Str("highlands_quest".to_owned()));
    assert_eq!(seen.unwrap().field(6), key);
    let stored = stored_challenges(&mut f, alice).unwrap();
    assert_eq!(stored["seen"], "highlands_quest");
    f.host.challenge_alert_seen(&mut f.store, SessionId(1));
    assert!(challenge_frames(&mut to_alice).is_empty());
}

/// A lair chest of `biome` that `session`'s player broke, routed as the tick routes it.
fn challenge_chest(f: &mut Fixture, session: u64, biome: libretrv_world::worlds::Biome) {
    let broken = WorldEvent::ChestBroken {
        role: libretrv_world::dungeon_runs::ChestRole::Lair,
        at: [0.0; 3],
        biome: Some(biome),
    };
    let broken = libretrv_world::Outgoing::new(SessionId(session), broken);
    f.host.route_with_progress(&mut f.store, vec![broken]);
}

/// `session`'s player's status of its one challenge in its own 0x250 deltas of `frame`: `(level,
/// progress)`, with f5 when the delta holds it.
fn challenge_status(frame: &[RawMessage]) -> Vec<((i64, i64), Option<i64>)> {
    use libretrv_entity::{Change, ComponentView, Val};
    let wire = protocol::challenges::CHALLENGES_COMPONENT;
    let deltas = (frame.iter())
        .filter(|message| message.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .flat_map(update_components)
        .filter(|(component, _)| *component == wire);
    let shown = deltas.map(|(_, body)| {
        let delta = ComponentView::parse_delta(wire, &body).unwrap();
        let statuses = delta.patch(0, 0).unwrap();
        let [(0, Change::Update(Val::Obj(record)))] = &statuses.entries[..] else {
            panic!("{statuses:?}");
        };
        let Some(Val::Obj(status)) = record.get(0, 1) else {
            panic!("{record:?}");
        };
        let int = |num| match status.get(0, num) {
            Some(Val::Int(n)) => *n,
            other => panic!("{other:?}"),
        };
        let daily = match delta.field(5) {
            Some(Val::Int(n)) => Some(n),
            _ => None,
        };
        ((int(2), int(1)), daily)
    });
    shown.collect()
}

/// The frames of `reader` that tell the own challenges: a 0x250 update or a 0x250 net event (the
/// chest's own rewards of play come in frames of their own).
fn challenge_told(reader: &mut OutboxReader) -> Vec<Vec<RawMessage>> {
    let wire = protocol::challenges::CHALLENGES_COMPONENT;
    let tells = |message: &RawMessage| match wire::WorldNetEvent::from_raw(message) {
        Ok(event) => event.event_constant == Some(net_event::CHALLENGES_COMPONENT_ID),
        Err(_) => {
            message.type_id == wire::WorldEntityUpdate::TYPE_ID
                && update_components(message).iter().any(|(c, _)| *c == wire)
        }
    };
    let frames = drain_frames(reader).into_iter();
    frames.filter(|frame| frame.iter().any(tells)).collect()
}

/// The claim keys a frame's 0x2E8 deltas add to the window.
fn receipts(frame: &[RawMessage]) -> Vec<String> {
    use libretrv_entity::{Change, UpdateView, Val};
    let updates =
        (frame.iter()).filter(|message| message.type_id == wire::WorldEntityUpdate::TYPE_ID);
    let added = updates.flat_map(|message| {
        let update =
            UpdateView::parse(message.field(1).unwrap().value.as_bytes().unwrap()).unwrap();
        let claims = update.component(protocol::CLAIMS_COMPONENT);
        let entries = claims
            .and_then(|claims| claims.patch(0, 0))
            .map(|patch| patch.entries);
        entries.into_iter().flatten().filter_map(|(_, change)| {
            let Change::Replace(Val::Obj(element)) = change else {
                return None;
            };
            match element.get(0, 1)? {
                Val::Obj(claim) => match claim.get(0, 10)? {
                    Val::Str(key) => Some(key.clone()),
                    _ => None,
                },
                _ => None,
            }
        })
    });
    added.collect()
}

/// The count of `prefab` in `account`'s bag, as the store keeps it.
fn held(f: &mut Fixture, account: AccountId, prefab: &str) -> u32 {
    let rows = f.store.items().load(account).unwrap();
    rows.iter()
        .filter(|row| row.prefab == prefab)
        .map(|row| row.count)
        .sum()
}

/// Highlands lairs in a zone-8 world during the Highlands hour score the table's 3 points (9 in a
/// bonus class); the first tier pays its coin and the day's 5 in one frame, the next no daily
/// claim; another biome and a chest after 14:20 score nothing.
#[test]
fn a_dungeon_in_the_hours_biome_pays_each_tier_once() {
    use libretrv_codec::Secret;
    use libretrv_content::tables::player_metric;
    use libretrv_entity::{ComponentView, Val};
    use libretrv_world::worlds::Biome;
    const KEY: &str = "highlands_quest";
    let mut f = challenge_fixture();
    let alice = f.account("Alice");
    master(&mut f, alice, 10);
    f.host
        .registry
        .set_wall_clock(Instant::now(), TUESDAY_14 + 60_000);
    let (mut to_alice, _) = f.join(1, alice, 41);
    // The bonus classes she drew, as her entry shows them; she starts in a class not among them.
    let (_, own) = challenge_entry(&mut f, 1, alice);
    let own = ComponentView::parse(protocol::challenges::CHALLENGES_COMPONENT, &own).unwrap();
    let Some(Val::List(bonus)) = own.field(1) else {
        panic!("no bonus classes");
    };
    let bonus: Vec<i64> = (bonus.iter())
        .map(|class| match class {
            Val::Int(class) => *class,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(bonus.len(), 2);
    let class = |f: &Fixture| {
        let class = f.host.active_class(SessionId(1)).unwrap();
        f.host.classes.wire(class).unwrap()
    };
    if bonus.contains(&class(&f)) {
        let other = f
            .host
            .classes
            .iter()
            .map(|(wire, _)| wire)
            .find(|w| !bonus.contains(w));
        f.host
            .switch_class(&mut f.store, SessionId(1), other.unwrap())
            .unwrap();
    }
    f.host.think(&mut f.store, Instant::now());
    drain(&mut to_alice);
    let stored_progress = |f: &mut Fixture| {
        let stored = stored_challenges(f, alice).unwrap();
        let status = &stored["statuses"][0];
        (status["level"].as_i64(), status["progress"].as_i64())
    };

    challenge_chest(&mut f, 1, Biome::Highlands);
    let frames = challenge_told(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {}", frames.len());
    };
    assert_eq!(challenge_status(frame), [((1, 3), None)]);
    assert_eq!(stored_progress(&mut f), (Some(1), Some(3)));

    // The first tier: the event, the day's bonus told, the goods, the receipts, the status, then
    // one line a claim.
    challenge_chest(&mut f, 1, Biome::Highlands);
    let frames = challenge_told(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {}", frames.len());
    };
    let events: Vec<(String, Vec<Param>, Option<u32>)> = (frame.iter())
        .filter_map(|message| wire::WorldNetEvent::from_raw(message).ok())
        .map(|event| {
            let params = net_event::parse_params(&event.params.bytes).unwrap();
            (event.event_name, params, event.event_constant)
        })
        .collect();
    let key = Param::Text(Secret::new(KEY.as_bytes().to_vec()));
    let wanted = [
        (
            "OnLevelCompleted".to_owned(),
            vec![key, Param::Int(1)],
            Some(296),
        ),
        ("OnDailyBonusGranted".to_owned(), Vec::new(), Some(296)),
    ];
    assert_eq!(events, wanted);
    assert_eq!(receipts(frame), ["challenge_daily", "challenge_level_1"]);
    assert_eq!(challenge_status(frame), [((2, 1), Some(0))]);
    let line = |count| {
        let text =
            format!("Challenge completed! You earned Dragon Coin: {count} (Medieval Highlands)");
        protocol::world_line(&text)
    };
    assert_eq!(frame[frame.len() - 2..], [line(5), line(1)]);
    assert_eq!(
        frame.len(),
        7,
        "event, granted, goods, receipts, status, two lines"
    );
    assert_eq!(held(&mut f, alice, DRAGON_COIN), 6);
    assert_eq!(stored_progress(&mut f), (Some(2), Some(1)));
    let completed = player_metric("ChallengesCompleted").unwrap() as usize;
    let tally = |f: &Fixture| {
        f.host.members[&SessionId(1)]
            .tally
            .as_ref()
            .unwrap()
            .values()[completed]
    };
    assert_eq!(tally(&f), 1);

    // Another biome's lair scores nothing.
    challenge_chest(&mut f, 1, Biome::Tundra);
    assert!(challenge_told(&mut to_alice).is_empty());

    // In a bonus class a lair gives 9; the next tier pays its cache and no daily claim.
    f.host
        .switch_class(&mut f.store, SessionId(1), bonus[0])
        .unwrap();
    drain(&mut to_alice);
    challenge_chest(&mut f, 1, Biome::Highlands);
    let frames = challenge_told(&mut to_alice);
    assert_eq!(challenge_status(&frames.concat()), [((2, 10), None)]);
    for _ in 0..3 {
        challenge_chest(&mut f, 1, Biome::Highlands);
    }
    drain(&mut to_alice);
    challenge_chest(&mut f, 1, Biome::Highlands);
    let frames = challenge_told(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {}", frames.len());
    };
    assert_eq!(receipts(frame), ["challenge_level_2"]);
    assert_eq!(challenge_status(frame), [((3, 6), Some(0))]);
    assert_eq!(held(&mut f, alice, DRAGON_CACHE), 1);
    assert_eq!(tally(&f), 2);

    // After 14:20, nothing.
    f.host
        .registry
        .set_wall_clock(Instant::now(), TUESDAY_14 + 1_200_000);
    f.host.think(&mut f.store, Instant::now());
    drain(&mut to_alice);
    challenge_chest(&mut f, 1, Biome::Highlands);
    assert!(challenge_status(&challenge_told(&mut to_alice).concat()).is_empty());
    assert_eq!(stored_progress(&mut f), (Some(3), Some(6)));
}

/// A coin game's end with a score of 131 over thresholds of 25, 50, 100 and 130 (made up) pays its
/// four levels in one frame: `OnLevelCompleted` 1, the day's bonus, `OnLevelCompleted` 2 to 4,
/// then one own update, the status before the five receipts, and no chat line (OBSERVED aw,
/// notes/aw/coin.md section 6).
#[test]
fn a_coin_game_score_of_131_pays_four_levels_in_one_frame_with_no_chat_line() {
    use libretrv_codec::Secret;
    const KEY: &str = "highlands_quest";
    let mut f = challenge_fixture_of(&[], &[1, 1, 1, 1]);
    let alice = f.account("Alice");
    master(&mut f, alice, 10);
    f.host
        .registry
        .set_wall_clock(Instant::now(), TUESDAY_14 + 60_000);
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, Instant::now());
    drain(&mut to_alice);

    let run = crate::world::content::Run {
        key: KEY.to_owned(),
        starts_ms: TUESDAY_14,
        ends_ms: TUESDAY_14 + 1_200_000,
    };
    let reached = crate::world::content::levels_reached(&[25.0, 50.0, 100.0, 130.0], 131);
    f.host
        .pay_minigame(&mut f.store, SessionId(1), &run, reached);
    let frames = challenge_told(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {}", frames.len());
    };
    let key = || Param::Text(Secret::new(KEY.as_bytes().to_vec()));
    let level = |n| ("OnLevelCompleted".to_owned(), vec![key(), Param::Int(n)]);
    let events: Vec<(String, Vec<Param>)> = (frame.iter())
        .filter_map(|message| wire::WorldNetEvent::from_raw(message).ok())
        .map(|event| {
            let params = net_event::parse_params(&event.params.bytes).unwrap();
            (event.event_name, params)
        })
        .collect();
    let granted = ("OnDailyBonusGranted".to_owned(), Vec::new());
    assert_eq!(events, [level(1), granted, level(2), level(3), level(4)]);
    let own = &frame[5];
    let components: Vec<u64> = update_components(own).into_iter().map(|(c, _)| c).collect();
    let wanted = [
        protocol::challenges::CHALLENGES_COMPONENT,
        protocol::CLAIMS_COMPONENT,
    ];
    assert_eq!(components, wanted);
    let levels = (1..=4).map(|n| format!("challenge_level_{n}"));
    let paid: Vec<String> = std::iter::once("challenge_daily".to_owned())
        .chain(levels)
        .collect();
    assert_eq!(receipts(std::slice::from_ref(own)), paid);
    assert_eq!(challenge_status(frame), [((5, 0), Some(0))]);
    let line = protocol::world_line("").type_id;
    assert!(
        frame.iter().all(|message| message.type_id != line),
        "{frame:?}"
    );
}

/// On a Friday each claim of the first tier is paid twice (2 + 10 Dragon Coins), three times for a
/// Patron (FACT, dailybonus.binfab's factor 2.0 and "3x for a Patron").
#[test]
fn friday_doubles_the_challenge_claims_and_a_patron_triples_them() {
    use crate::world::content::Cost;
    use libretrv_world::worlds::Biome;
    // 2026-11-27, a Friday, at 14:00 UTC: the game's Friday began at 11:00.
    const FRIDAY_14: i64 = TUESDAY_14 + 3 * 86_400_000;
    let mut f = challenge_fixture();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    master(&mut f, alice, 10);
    master(&mut f, bob, 10);
    f.host
        .registry
        .set_wall_clock(Instant::now(), FRIDAY_14 + 60_000);
    let (_to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let catalog = f.host.catalog.clone().unwrap();
    let pass = catalog.product("TROVE_PATRON_30").unwrap();
    f.host
        .grant_product(&mut f.store, bob, pass, Cost::Admin(admin))
        .unwrap();
    f.host.think(&mut f.store, Instant::now());
    for session in [1, 2] {
        // Two lairs reach the first tier, at 3 or 9 points, and no second.
        challenge_chest(&mut f, session, Biome::Highlands);
        challenge_chest(&mut f, session, Biome::Highlands);
    }
    let receipts = |f: &mut Fixture, account| {
        let rows = f.store.claims().list(account).unwrap();
        let count = |key: &str| {
            (rows.iter())
                .filter(|row| row.template.as_deref() == Some(key))
                .count()
        };
        (count("challenge_daily"), count("challenge_level_1"))
    };
    assert_eq!(receipts(&mut f, alice), (2, 2));
    assert_eq!(held(&mut f, alice, DRAGON_COIN), 12);
    assert_eq!(receipts(&mut f, bob), (3, 3));
    assert_eq!(held(&mut f, bob, DRAGON_COIN), 18);
}

/// At 14:30, between runs, an admin starts `candy_quest` for 5 minutes. The
/// world's players get its start at the next tick, a world made after it shows it at the entry,
/// and `challenge.show` names it; the stop ends it in both, and at 14:36 none is on.
#[test]
fn an_admin_start_runs_a_challenge_now_and_stop_ends_it() {
    const KEY: &str = "candy_quest";
    const AT_1430: i64 = TUESDAY_14 + 1_800_000;
    let at = |f: &mut Fixture, ms| {
        f.host.registry.set_wall_clock(Instant::now(), ms);
        f.host.think(&mut f.store, Instant::now());
    };
    let mut f = challenge_fixture_with(&[(KEY, "biome/candy01")]);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    master(&mut f, alice, 10);
    f.host.registry.set_wall_clock(Instant::now(), AT_1430);
    let (mut to_alice, _) = f.join(1, alice, 41);
    at(&mut f, AT_1430 + 1_000);
    drain(&mut to_alice);
    assert!(f.host.challenge_report().runs.is_empty());
    let refused = f
        .host
        .start_challenge(&mut f.store, admin, "neon_quest", None);
    assert!(matches!(refused, Err(ChallengeRefusal::UnknownKey(_))));
    let refused = f.host.start_challenge(&mut f.store, admin, KEY, Some(121));
    assert_eq!(refused.unwrap_err(), ChallengeRefusal::Minutes);

    let shown = f.host.start_challenge(&mut f.store, admin, KEY, Some(5));
    let shown = shown.unwrap();
    let [run] = &shown.runs[..] else {
        panic!("{shown:?}");
    };
    // Now, as the host's wall clock runs on from 14:30:01.
    let starts = run.starts;
    assert!((AT_1430 + 1_000..AT_1430 + 2_000).contains(&starts));
    assert_eq!((run.key.as_str(), run.ends), (KEY, starts + 300_000));
    assert!(shown.forced && run.hub && run.zone_levels.len() == 16);
    at(&mut f, AT_1430 + 2_000);
    let frames = challenge_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {frames:?}");
    };
    let [(41, 0x250, _), (CHALLENGE_SERVICE, 0x24e, running)] = &frame[..] else {
        panic!("{frame:?}");
    };
    assert_eq!(service_run(running), (300.0, KEY.to_owned(), starts));

    // A world made after the start shows the run at its entry.
    let tier = ZoneLevel::new(10).unwrap();
    let later = f.host.create_tier_world(&mut f.store, admin, tier, Some(7));
    f.hub = later.unwrap().world.id;
    let (mut to_bob, _) = f.join(2, bob, 42);
    let (service, _) = challenge_entry(&mut f, 2, bob);
    assert_eq!(service_run(&service), (300.0, KEY.to_owned(), starts));
    let names: Vec<String> = f
        .host
        .challenge_report()
        .runs
        .into_iter()
        .map(|r| r.key)
        .collect();
    assert_eq!(names, [KEY]);

    // The stop ends it in both worlds at the next tick, Alice's played run with it.
    at(&mut f, AT_1430 + 3_000);
    drain(&mut to_bob);
    let stopped = f.host.stop_challenge(&mut f.store, admin);
    assert!(stopped.runs.is_empty() && !stopped.forced && stopped.stopped_until.is_none());
    at(&mut f, AT_1430 + 4_000);
    let frames = challenge_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {frames:?}");
    };
    let [(41, 0x250, _), (CHALLENGE_SERVICE, 0x24e, idle)] = &frame[..] else {
        panic!("{frame:?}");
    };
    assert_eq!(service_run(idle), (-1.0, String::new(), -1));
    let frames = challenge_frames(&mut to_bob);
    let [frame] = &frames[..] else {
        panic!("not one frame: {frames:?}");
    };
    let [(CHALLENGE_SERVICE, 0x24e, idle)] = &frame[..] else {
        panic!("{frame:?}");
    };
    assert_eq!(service_run(idle), (-1.0, String::new(), -1));

    at(&mut f, AT_1430 + 360_000);
    assert!(challenge_frames(&mut to_alice).is_empty());
    assert!(f.host.challenge_report().runs.is_empty());
    let audited = f.store.audit().tail(5, Some("challenge.")).unwrap();
    assert_eq!(audited.len(), 2);
}

/// A used Dragon Coin Boost of 8 coins doubles a claim's 5 coins to 10 and
/// counts 5, gives only the 3 left of the next one and ends with them, and the claim after it pays
/// its own 5; every receipt is the template's.
#[test]
fn a_dragon_coin_doubler_doubles_claimed_coins_until_its_count_runs_out() {
    use crate::world::content::{Catalog, Claiming, PlayerBuilder, StoreData};
    use libretrv_content::tables::{
        CLAIM_MODIFIER_COMPONENT, Claim, ClaimModifier, Claims, EffectDetail, ItemCatalog, ItemDef,
        Prefabs,
    };
    use libretrv_entity::{ObjectBuilder, Val};

    const DOUBLER: &str = "item/consumable/zq_doubler";
    const BOOST: &str = "effects/zq_doubler";
    let modifier = ClaimModifier {
        items: vec![(DRAGON_COIN.to_owned(), 2.0)],
        coins: 8,
    };
    let detail = EffectDetail::ClaimModifier(modifier);
    let boost = effect_prefab(BOOST, vec![CLAIM_MODIFIER_COMPONENT], 2_592_000.0, detail);
    let items = vec![
        ItemDef {
            category: "Items".into(),
            stackable: true,
            ..ItemDef::new(DRAGON_COIN)
        },
        ItemDef {
            category: "Items".into(),
            spawns: vec![BOOST.to_owned()],
            ..ItemDef::new(DOUBLER)
        },
    ];
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let coins = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(DRAGON_COIN.into(), 5)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([boost]));
    let mut content = content
        .with_items(ItemCatalog::from_items(items))
        .with_prefabs(prefabs);
    content.claims = Claims::from_claims([("zq_coins".to_owned(), coins)]);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let stack = [libretrv_world::ItemStack::new(DOUBLER, 1)];
    f.host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let used = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == DOUBLER);
    let used = used.unwrap().2.item.id.0 as i64;
    drain(&mut to_alice);
    f.host.use_box(&mut f.store, SessionId(1), used, 7);
    let (added, _) = f1_changes(&drain(&mut to_alice), 41);
    let [(effect, path, ..)] = added.as_slice() else {
        panic!("{} effects added", added.len());
    };
    assert_eq!(path, BOOST);

    // Each claim: the coins held after it, its receipts, and the counts told, each an effect RPC
    // of the effect on the own entity after the give's update (0x39A's index 461, the float and
    // the closing 00).
    let claim = |f: &mut Fixture, to: &mut OutboxReader| {
        let key = ["zq_coins".to_owned()];
        let gave = (f.host).give_claim(&mut f.store, alice, &key, Claiming::Items, &[]);
        f.host.tell_gave(alice, gave.unwrap());
        let told = drain(to);
        let rpcs = (told.iter().enumerate())
            .filter_map(|(at, message)| Some((at, wire::WorldNetEvent::from_raw(message).ok()?)))
            .filter(|(_, event)| event.event_name == "ReceiveEffectRPC");
        let counts: Vec<(u64, Vec<Param>)> = rpcs
            .map(|(at, event)| {
                assert!(at > 0, "the count goes after the give's update");
                assert_eq!((event.entity_id, event.event_constant), (41, Some(129)));
                let params = net_event::parse_params(&event.params.bytes).unwrap();
                let [
                    Param::Int64(effect),
                    rpc,
                    Param::Int(461),
                    Param::Text(payload),
                ] = params.as_slice()
                else {
                    panic!("{params:?}");
                };
                assert_eq!(rpc, &Param::text("SetQuantityGained"));
                let (last, list) = payload.expose().split_last().unwrap();
                assert_eq!(*last, 0x00);
                (*effect as u64, net_event::parse_params(list).unwrap())
            })
            .collect();
        let ended = f1_changes(&told, 41).1;
        (held(f, alice, DRAGON_COIN), receipts(&told), counts, ended)
    };
    let kept = |f: &mut Fixture, key: &str| {
        let profile = f.store.profile().load(alice).unwrap();
        let extra = profile.meta.and_then(|row| row.value.extra).unwrap();
        extra[key].clone()
    };
    let receipt = vec!["zq_coins".to_owned()];
    let told = |n: f32| vec![(*effect, vec![Param::F32(n)])];
    assert_eq!(
        claim(&mut f, &mut to_alice),
        (10, receipt.clone(), told(5.0), vec![])
    );
    assert_eq!(kept(&mut f, "coin_doublers"), serde_json::json!({BOOST: 5}));
    assert_eq!(
        claim(&mut f, &mut to_alice),
        (18, receipt.clone(), told(8.0), vec![*effect])
    );
    assert_eq!(kept(&mut f, "coin_doublers"), serde_json::json!({}));
    assert_eq!(kept(&mut f, "boosts"), serde_json::json!({}));
    assert_eq!(claim(&mut f, &mut to_alice), (23, receipt, vec![], vec![]));
}

/// A trade at a placed trading post, as the client reads it: both players listed with
/// `PendingPlayerAdded` ahead of the post's delta, the post kept while in use, the trade's
/// insertion naming both at state 0, an offer the partner sees in the giver's Escrow, the swap
/// ended with `TradeTerminated (key, 0)` to both and the bags swapped; then a leave mid-trade ends
/// it on the partner's client, reason 1, before the leaver's despawn, its offer back in its stored
/// bag.
#[test]
fn a_trade_at_a_post_is_told_as_the_client_reads_it() {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_entity::{Change, ComponentView, Val};
    use libretrv_world::trade::TRADING_POST;

    use crate::world::inventory::EscrowMove;

    const STONE: &str = "item/zq_stone";
    const FLUX: &str = "item/crafting/flux";
    const POST_ITEM: &str = "placeable/tradingpost";
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = [
        (STONE, "Items"),
        (FLUX, "Crafting"),
        (POST_ITEM, "Building"),
    ];
    let items = ItemCatalog::from_items(items.map(|(path, category)| item(path, category)).into());
    let pairs = (tables::PLACEHOLDER_OBJECTS.iter().copied())
        .chain([(POST_ITEM, TRADING_POST)])
        .map(|(item, spawn)| (item.to_owned(), spawn.to_owned()));
    let content = Arc::unwrap_or_clone(tables::placeholder())
        .with_items(items)
        .with_objects(libretrv_world::ObjectCatalog::from_pairs(pairs));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    f.step(2, [40.0, 0.0, 2.0]);
    let now = Instant::now();
    let cell = [f.spawn[0] as i32 + 41, 85, f.spawn[2] as i32];
    let gifts = [
        (alice, ItemStack::new(POST_ITEM, 1)),
        (alice, ItemStack::new(STONE, 1)),
        (bob, ItemStack::new(FLUX, 500)),
    ];
    for (account, stack) in gifts {
        let grant = "inventory.grant";
        (f.host)
            .grant_items(
                &mut f.store,
                Actor::server(),
                grant,
                account,
                &[stack],
                "test",
            )
            .unwrap();
    }
    drain(&mut to_alice);
    (f.host).build(
        &mut f.store,
        SessionId(1),
        place_object(POST_ITEM, cell, 0),
        now,
    );
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    assert_eq!(spawns[0].asset_path.as_deref(), Some(TRADING_POST));
    let post = spawns[0].entity;
    drain(&mut to_bob);

    // The post's net events, field 4 30, by name.
    let on_post = |messages: &[RawMessage], name: &str| -> Vec<Vec<Param>> {
        let events = messages
            .iter()
            .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok());
        events
            .filter(|e| e.entity_id == post && e.event_name == name && e.event_constant == Some(30))
            .map(|e| net_event::parse_params(&e.params.bytes).unwrap())
            .collect()
    };
    // The post's 0x3C deltas of s1 `num`, entry by entry.
    let entries = |messages: &[RawMessage], num: u64| -> Vec<(u64, Change)> {
        let updates = messages.iter().filter(|m| {
            m.type_id == wire::WorldEntityUpdate::TYPE_ID
                && m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(post))
        });
        let bodies = updates
            .flat_map(update_components)
            .filter(|(w, _)| *w == 0x3C);
        let patches = bodies.filter_map(|(_, body)| {
            ComponentView::parse_delta(0x3C, &body)
                .unwrap()
                .patch(1, num)
        });
        patches.flat_map(|patch| patch.entries).collect()
    };
    let sides = |change: &Change| -> Vec<(Option<Val>, Option<Val>)> {
        let Change::Replace(Val::Obj(trade)) = change else {
            panic!("an insertion: {change:?}");
        };
        let Some(Val::List(sides)) = trade.get(0, 0) else {
            panic!("its sides");
        };
        let side = |side: &Val| match side {
            Val::Obj(side) => (side.get(0, 0).cloned(), side.get(0, 2).cloned()),
            _ => panic!("a side"),
        };
        sides.iter().map(side).collect()
    };
    let slot_of = |f: &Fixture, session: u64, prefab: &str| {
        let held = f.host.registry().inventory(SessionId(session)).unwrap();
        let mut items = held.items();
        let (kind, at, _) = items
            .find(|(_, _, slot)| slot.item.prefab == prefab)
            .unwrap();
        (kind, at)
    };
    let terminated = |messages: &[RawMessage]| on_post(messages, net_event::TRADE_TERMINATED);

    // Both use the post: each listing reaches both, PendingPlayerAdded ahead of its delta, and
    // no interaction is cancelled.
    let subject = i64::try_from(post).unwrap();
    f.host
        .world_interaction(&mut f.store, SessionId(1), subject, 7);
    f.host
        .world_interaction(&mut f.store, SessionId(2), subject, 8);
    let seen = drain(&mut to_bob);
    let added = on_post(&seen, net_event::PENDING_PLAYER_ADDED);
    assert_eq!(added, [vec![Param::Int64(41)], vec![Param::Int64(42)]]);
    assert_eq!(entries(&seen, 0).len(), 2);
    assert!(
        !names(&seen)
            .iter()
            .any(|name| name == "CancelInteractionRPC")
    );
    drain(&mut to_alice);

    // Its owner's pick-up is refused while players are at it.
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: cell },
        now,
    );
    assert!(objects_in(&drain(&mut to_bob)).1.is_empty());
    assert!(f.host.registry().post_in_use(EntityId(post)));
    drain(&mut to_alice);

    // Alice picks Bob: both leave the list, and the trade's insertion names both at state 0.
    f.host
        .initiate_trade(SessionId(1), Some(EntityId(post)), EntityId(42), now);
    let seen = drain(&mut to_bob);
    assert_eq!(on_post(&seen, net_event::PENDING_PLAYER_REMOVED).len(), 2);
    let started = entries(&seen, 1);
    assert_eq!(started.len(), 1);
    let both_open = vec![
        (Some(Val::I64(41)), Some(Val::Int(0))),
        (Some(Val::I64(42)), Some(Val::Int(0))),
    ];
    assert_eq!(sides(&started[0].1), both_open);
    let key = started[0].0;
    drain(&mut to_alice);

    // Each offers; Bob sees Alice's stone in her Escrow (0xE2), as the client's window reads it.
    let (from, at) = slot_of(&f, 1, STONE);
    let offer = EscrowMove::In { from, at, count: 1 };
    f.host.escrow_move(SessionId(1), offer, now).unwrap();
    let escrow_of = |messages: &[RawMessage], entity: u64| {
        messages
            .iter()
            .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
            .filter(|m| m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(entity)))
            .flat_map(update_components)
            .any(|(wire, _)| wire == 0xE2)
    };
    assert!(escrow_of(&drain(&mut to_bob), 41));
    let (from, at) = slot_of(&f, 2, FLUX);
    let offer = EscrowMove::In {
        from,
        at,
        count: 500,
    };
    f.host.escrow_move(SessionId(2), offer, now).unwrap();
    for session in [1, 2] {
        f.host.lock_trade(SessionId(session));
    }
    let later = now + Duration::from_secs(2);
    // trvctl's `trade list`: both accounts, locked in, one stack offered each.
    let report = f.host.trades_report(later);
    let [post_shown] = report.as_slice() else {
        panic!("{report:?}");
    };
    assert_eq!((post_shown.post, post_shown.pending), (post, 0));
    let sides: Vec<(u64, &str, u32)> = (post_shown.trades.iter())
        .flat_map(|trade| &trade.sides)
        .map(|side| (side.account.0, side.state.as_str(), side.offered))
        .collect();
    let id = |account: AccountId| u64::try_from(account.0).unwrap();
    assert_eq!(
        sides,
        [(id(alice), "locked_in", 1), (id(bob), "locked_in", 1)]
    );
    f.host
        .accept_trade(&mut f.store, SessionId(1), later)
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    f.host
        .accept_trade(&mut f.store, SessionId(2), later)
        .unwrap();
    let done = vec![vec![Param::Int(i64::try_from(key).unwrap()), Param::Int(0)]];
    assert_eq!(terminated(&drain(&mut to_alice)), done);
    assert_eq!(terminated(&drain(&mut to_bob)), done);
    let held = |f: &Fixture, session: u64, prefab: &str| {
        f.host
            .registry()
            .inventory(SessionId(session))
            .unwrap()
            .count_of(prefab)
    };
    assert_eq!((held(&f, 1, FLUX), held(&f, 1, STONE)), (500, 0));
    assert_eq!((held(&f, 2, STONE), held(&f, 2, FLUX)), (1, 0));
    assert!(!f.host.registry().post_in_use(EntityId(post)));

    // A second trade, Bob offering the stone; Bob leaves mid-trade. Alice is told the end,
    // reason 1, in a frame before Bob's despawn, and Bob's stored bag holds the stone again.
    f.host
        .world_interaction(&mut f.store, SessionId(1), subject, 9);
    f.host
        .world_interaction(&mut f.store, SessionId(2), subject, 10);
    f.host.initiate_trade(SessionId(1), None, EntityId(42), now);
    let (from, at) = slot_of(&f, 2, STONE);
    let offer = EscrowMove::In { from, at, count: 1 };
    f.host.escrow_move(SessionId(2), offer, now).unwrap();
    drain(&mut to_alice);
    f.host.leave(&mut f.store, SessionId(2));
    let frames = drain_frames(&mut to_alice);
    let ended = frames
        .iter()
        .position(|frame| !terminated(frame).is_empty());
    let removed = protocol::player_removed(42);
    let gone = frames.iter().position(|frame| frame.contains(&removed));
    let (Some(ended), Some(gone)) = (ended, gone) else {
        panic!("the end and the despawn: {ended:?} {gone:?}");
    };
    assert!(
        ended < gone,
        "the end at frame {ended}, the despawn at {gone}"
    );
    let reason = terminated(&frames[ended]).concat();
    assert_eq!(reason.get(1), Some(&Param::Int(1)));
    let rows = f.store.items().load(bob).unwrap();
    let escrow = libretrv_world::inventory::ContainerKind::Escrow.index();
    assert!(
        rows.iter()
            .any(|row| row.prefab == STONE && row.container != escrow)
    );
    assert!(rows.iter().all(|row| row.container != escrow));
}

/// A trading post the hub entry spawns as a whole entity (form B, the October hub's, OBSERVED),
/// its prefab in its own 0x0 f0 with the capture's `!`, is a post: its use lists the player.
#[test]
fn a_whole_entity_post_of_the_entry_lists_its_user() {
    use libretrv_entity::{Body, EntityBuilder, Val};
    use libretrv_world::trade::TRADING_POST;

    const POST: u64 = 900_077;
    let mut own = Body::new(0x00).unwrap();
    own.set_in(0, 0, Val::Str(format!("!{TRADING_POST}")))
        .unwrap();
    let mut entity = EntityBuilder::new(0x36, i64::try_from(POST).unwrap());
    entity.push(&own);
    let post = wire::WorldSpawnEntity {
        entity_id: Some(POST),
        entity: entity.assemble().into(),
        ..wire::WorldSpawnEntity::default()
    };
    let entry = HubEntry::synthetic(None).unwrap().with_spawn(post);
    let mut f = Fixture::with_hub_entry(Arc::new(entry), None, FIRST_ID);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let subject = i64::try_from(POST).unwrap();
    f.host
        .world_interaction(&mut f.store, SessionId(1), subject, 7);
    let report = f.host.trades_report(Instant::now());
    let listed: Vec<(u64, u32)> = report.iter().map(|p| (p.post, p.pending)).collect();
    assert_eq!(listed, [(POST, 1)]);
    assert!(!names(&drain(&mut to_alice)).contains(&"CancelInteractionRPC".to_owned()));
}

/// The entry's own 0x290 says f2 true beside the listing slots for a player of the Marketplace's
/// mastery (OBSERVED: the official server sent f2 at every entry); below it, where no slot can
/// hold a sale for f2's notice, the own 0x290 keeps the client's defaults.
#[test]
fn the_entry_own_0x290_says_f2_true() {
    use libretrv_entity::{ComponentView, Val};

    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    content.mastery = libretrv_content::tables::MasteryTable {
        deltas: vec![10; 21],
        level_rewards: vec![Vec::new(); 21],
        ..Default::default()
    };
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    master(&mut f, alice, 20);
    let own_market = |direct: &[RawMessage], own: u64| -> Vec<(Vec<u64>, Option<Val>)> {
        let updates = direct.iter().filter(|m| {
            m.type_id == wire::WorldEntityUpdate::TYPE_ID
                && m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(own))
        });
        let bodies = updates
            .flat_map(update_components)
            .filter(|(w, _)| *w == 0x290);
        let read = |(_, body): (u64, Vec<u8>)| {
            let view = ComponentView::parse_delta(0x290, &body).unwrap();
            (view.fields(0), view.get(0, 2))
        };
        bodies.map(read).collect()
    };
    let (_, direct) = f.join(1, alice, 41);
    assert_eq!(
        own_market(&direct, 41),
        [(vec![0, 2], Some(Val::Bool(true)))]
    );
    let (_, direct) = f.join(2, bob, 42);
    assert!(own_market(&direct, 42).is_empty());
}

/// A listing on the Marketplace: its fee taken and its slot told to its seller; another player's
/// search finds it only once it has stood a minute, not under an Item Type it is not of, and under
/// its own with no item named; each answer names the asker's account value, as its entry's
/// `WORLD_PERMISSION_STATE` f0 does.
#[test]
fn a_listing_shows_to_others_after_a_minute() {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_entity::{ComponentView, ObjectBuilder, Val};

    use crate::world::net_event::AddListing;

    const STONE: &str = "item/zq_stone";
    const FLUX: &str = "item/crafting/flux";
    const START: i64 = 1_793_793_600_000;
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![item(STONE, "Items"), item(FLUX, "Crafting")]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    content.auction.currencies = vec![FLUX.to_owned()];
    content.auction.categories = (vec![2, 4], vec![0, 1, 2, 3, 4]);
    // A mastery track up to 20, the Marketplace's need.
    content.mastery = libretrv_content::tables::MasteryTable {
        deltas: vec![10; 21],
        level_rewards: vec![Vec::new(); 21],
        ..Default::default()
    };
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    master(&mut f, alice, 20);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    for stack in [ItemStack::new(STONE, 3), ItemStack::new(FLUX, 100)] {
        let grant = "inventory.grant";
        (f.host)
            .grant_items(
                &mut f.store,
                Actor::server(),
                grant,
                alice,
                &[stack],
                "test",
            )
            .unwrap();
    }
    f.host.registry.set_wall_clock(Instant::now(), START);
    drain(&mut to_alice);
    drain(&mut to_bob);

    // Alice lists two stones for 1,000 flux: the fee of the client's curve, 25, is taken, and
    // her slot 0 holds the listing her answer names.
    let held = |f: &Fixture, prefab: &str| {
        let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
        inventory.count_of(prefab)
    };
    let (from, at) = {
        let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
        let mut found = inventory.items().filter(|(_, _, s)| s.item.prefab == STONE);
        let (kind, at, _) = found.next().unwrap();
        (kind, at)
    };
    let asked = AddListing {
        request: 5,
        slot: 0,
        container: i64::from(from.index()),
        item_slot: i64::try_from(at).unwrap(),
        count: 2,
        currency: FLUX.to_owned(),
        price: 1_000,
    };
    (f.host)
        .add_listing(&mut f.store, SessionId(1), &asked, Instant::now())
        .unwrap();
    assert_eq!((held(&f, STONE), held(&f, FLUX)), (1, 75));
    let told = drain(&mut to_alice);
    let success = told
        .iter()
        .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok())
        .find(|event| event.event_name == "OnAddListingSuccess")
        .unwrap();
    let params = net_event::parse_params(&success.params.bytes).unwrap();
    let [Param::Int64(5), Param::Text(id), Param::Text(item)] = &params[..] else {
        panic!("OnAddListingSuccess (req, id, item): {params:?}");
    };
    let id = String::from_utf8(id.expose().clone()).unwrap();
    assert_eq!((id.len(), item.expose().as_slice()), (36, STONE.as_bytes()));
    let slot_0 = told
        .iter()
        .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .filter(|m| m.field(0).and_then(|f| f.value.as_int()) == Some(41))
        .flat_map(update_components)
        .filter(|(wire, _)| *wire == 0x290)
        .find_map(|(_, body)| {
            let Some(Val::List(slots)) = ComponentView::parse_delta(0x290, &body).ok()?.get(0, 0)
            else {
                return None;
            };
            match slots.first() {
                Some(Val::Obj(slot)) => slot.get(0, 0).cloned(),
                _ => None,
            }
        });
    assert_eq!(slot_0, Some(Val::Str(id.clone())));

    // Bob's searches: the filter's f2 the currency, f1 the Item Type, f3 the text, f8 the items.
    let mut search = |f: &mut Fixture, at: i64, category: &str, text: &str, items: &[&str]| {
        f.host.registry.set_wall_clock(Instant::now(), START + at);
        let mut filter = ObjectBuilder::new("class_14054a0f0").unwrap();
        filter.set(1, Val::Str(category.to_owned())).unwrap();
        filter.set(3, Val::Str(text.to_owned())).unwrap();
        filter.set(2, Val::Str(FLUX.to_owned())).unwrap();
        let items = items
            .iter()
            .map(|item| Val::Str((*item).to_owned()))
            .collect();
        filter.set(8, Val::List(items)).unwrap();
        (f.host).search(
            &mut f.store,
            SessionId(2),
            9,
            &filter.encode(),
            Instant::now(),
        );
        let answers: Vec<_> = (drain(&mut to_bob).iter())
            .filter_map(|m| wire::WorldMarketListings::from_raw(m).ok())
            .collect();
        let [answer] = &answers[..] else {
            panic!("one answer: {answers:?}");
        };
        assert_eq!(
            (answer.unknown_0, answer.account_id),
            (Some(9), Some(bob.0))
        );
        let blob: &[u8] = &answer.listings;
        let count = u32::from_le_bytes(blob[..4].try_into().unwrap());
        let found = blob.windows(id.len()).any(|w| w == id.as_bytes());
        (count, found)
    };
    assert_eq!(search(&mut f, 30_000, "", "", &[STONE]), (0, false));
    assert_eq!(search(&mut f, 61_000, "", "", &[STONE]), (1, true));
    assert_eq!(search(&mut f, 61_000, "Building", "", &[STONE]), (0, false));
    assert_eq!(search(&mut f, 61_000, "Items", "", &[]), (1, true));
    // Text the client found items for finds them; text that named none finds nothing.
    assert_eq!(search(&mut f, 61_000, "", "stone", &[STONE]), (1, true));
    assert_eq!(search(&mut f, 61_000, "", "libre", &[]), (0, false));
    assert_eq!(search(&mut f, 61_000, "Items", "libre", &[]), (0, false));
}

/// A sale on the Marketplace, in the harness's one world (it holds no second): the buyer's flux
/// falls by the price and it holds the stack, both in the store at once, so that a host gone
/// without a flush loses and doubles nothing; a second buy of it is refused; the seller is told in
/// one frame, its slot sold; its claim pays the price less the cut plus the fee, once; a bought
/// Credit Pouch is its credits in the wallet, in the same commit, and no pouch in the bag.
#[test]
fn a_sale_moves_the_flux_and_the_item_once() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, StoreItem};
    use libretrv_entity::{ComponentView, Val};

    use super::market::Sold;

    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::net_event::{AddListing, PurchaseListing, SlotAsk};
    use libretrv_store::market::ListingState;
    use libretrv_world::market::MarketRefusal;

    const STONE: &str = "item/zq_stone";
    const FLUX: &str = "item/crafting/flux";
    const POUCH: &str = "item/consumable/credits250";
    const START: i64 = 1_793_793_600_000;
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let pouch = ItemDef {
        tradable: false,
        store_item: Some(StoreItem::Unlocker {
            category: "PATRON".into(),
            product: "TRADABLE_CREDITS_250_CONVEYANCE".into(),
        }),
        ..item(POUCH, "Items")
    };
    let items = vec![item(STONE, "Items"), item(FLUX, "Crafting"), pouch];
    let mut content =
        Arc::unwrap_or_clone(tables::placeholder()).with_items(ItemCatalog::from_items(items));
    content.auction.currencies = vec![FLUX.to_owned()];
    content.auction.whitelist = vec![POUCH.to_owned()];
    content.mastery = libretrv_content::tables::MasteryTable {
        deltas: vec![10; 21],
        level_rewards: vec![Vec::new(); 21],
        ..Default::default()
    };
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(
        classes,
        StoreData::builtin(),
        f.host.registry().content(),
        &players,
    );
    f.host.set_catalog(Arc::new(catalog.unwrap()));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    master(&mut f, alice, 20);
    master(&mut f, bob, 20);
    // A second listing slot, bought.
    let bought = serde_json::json!(1);
    let key = libretrv_world::market::BOUGHT_SLOTS_KEY;
    f.host
        .store_extra(&mut f.store, alice, key, &bought)
        .unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let gifts = [
        (alice, ItemStack::new(STONE, 3)),
        (alice, ItemStack::new(POUCH, 1)),
        (alice, ItemStack::new(FLUX, 100)),
        (bob, ItemStack::new(FLUX, 2_000)),
    ];
    for (account, stack) in gifts {
        let grant = "inventory.grant";
        (f.host)
            .grant_items(
                &mut f.store,
                Actor::server(),
                grant,
                account,
                &[stack],
                "test",
            )
            .unwrap();
    }
    f.host.registry.set_wall_clock(Instant::now(), START);
    let credits = f.store.wallets().get(bob).unwrap().credits;
    drain(&mut to_alice);
    drain(&mut to_bob);

    let held = |f: &Fixture, session: u64, prefab: &str| {
        let inventory = f.host.registry().inventory(SessionId(session)).unwrap();
        inventory.count_of(prefab)
    };
    // What the store holds, which a host gone without a flush would load again.
    let stored = |f: &mut Fixture, account: AccountId, prefab: &str| -> u64 {
        let rows = f.store.items().load(account).unwrap();
        let rows = rows.into_iter().filter(|row| row.prefab == prefab);
        rows.map(|row| u64::from(row.count)).sum()
    };
    let answer = |told: &[RawMessage], name: &str| {
        let event = (told.iter())
            .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok())
            .find(|event| event.event_name == name);
        net_event::parse_params(&event.unwrap().params.bytes).unwrap()
    };
    let text = |param: &Param| match param {
        Param::Text(text) => String::from_utf8(text.expose().clone()).unwrap(),
        other => panic!("a text: {other:?}"),
    };
    let list = |f: &mut Fixture, to_alice: &mut OutboxReader, slot, prefab: &str, count, price| {
        let (from, at) = {
            let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
            let mut found = inventory
                .items()
                .filter(|(_, _, s)| s.item.prefab == prefab);
            let (kind, at, _) = found.next().unwrap();
            (kind, at)
        };
        let asked = AddListing {
            request: 5,
            slot,
            container: i64::from(from.index()),
            item_slot: i64::try_from(at).unwrap(),
            count,
            currency: FLUX.to_owned(),
            price,
        };
        (f.host)
            .add_listing(&mut f.store, SessionId(1), &asked, Instant::now())
            .unwrap();
        text(&answer(&drain(to_alice), "OnAddListingSuccess")[1])
    };
    let stone = list(&mut f, &mut to_alice, 0, STONE, 2, 1_000);
    let pouch = list(&mut f, &mut to_alice, 1, POUCH, 1, 500);
    // Each listing's fee of the client's curve, 25.
    assert_eq!(held(&f, 1, FLUX), 50);
    f.host
        .registry
        .set_wall_clock(Instant::now(), START + 61_000);

    // Bob buys the stones: 1,000 flux off, the two stones on, in the store as in play.
    let buy = |f: &mut Fixture, id: &str, item: &str, count, price| {
        let asked = PurchaseListing {
            request: 8,
            id: id.to_owned(),
            currency: FLUX.to_owned(),
            price,
            item: item.to_owned(),
            count,
        };
        (f.host).buy_listing(&mut f.store, SessionId(2), &asked, Instant::now())
    };
    let sold = buy(&mut f, &stone, STONE, 2, 1_000).unwrap();
    assert_eq!(
        sold,
        Some(Sold {
            seller: alice,
            id: stone.clone()
        })
    );
    let told = drain(&mut to_bob);
    let bought = answer(&told, "OnPurchaseListingSuccess");
    assert_eq!(
        (&bought[0], text(&bought[1])),
        (&Param::Int64(8), stone.clone())
    );
    assert_eq!((held(&f, 2, STONE), held(&f, 2, FLUX)), (2, 1_000));
    assert_eq!(
        (stored(&mut f, bob, STONE), stored(&mut f, bob, FLUX)),
        (2, 1_000)
    );
    assert_eq!(
        (stored(&mut f, alice, STONE), stored(&mut f, alice, FLUX)),
        (1, 50)
    );
    let listing = f.store.market().get(&stone).unwrap().unwrap();
    // Owed: the price, less the 10 % cut, plus the fee back.
    assert_eq!((listing.state, listing.owed), (ListingState::Sold, 925));
    // A second buy of it moves nothing.
    let again = buy(&mut f, &stone, STONE, 2, 1_000);
    assert_eq!(again, Err(MarketRefusal::Unavailable));
    assert_eq!(
        (stored(&mut f, bob, STONE), stored(&mut f, bob, FLUX)),
        (2, 1_000)
    );
    drain(&mut to_bob);
    drain(&mut to_alice);

    // Alice is told in one frame: her slot 0 sold, and OnListingPurchased.
    f.host.listing_sold(&mut f.store, alice, &stone);
    let frames = drain_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("one frame: {frames:?}");
    };
    assert_eq!(text(&answer(frame, "OnListingPurchased")[0]), stone);
    let slot_0 = frame
        .iter()
        .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .flat_map(update_components)
        .filter(|(wire, _)| *wire == 0x290)
        .find_map(|(_, body)| {
            let Some(Val::List(slots)) = ComponentView::parse_delta(0x290, &body).ok()?.get(0, 0)
            else {
                return None;
            };
            match slots.first() {
                Some(Val::Obj(slot)) => Some((slot.get(0, 6).cloned(), slot.get(0, 11).cloned())),
                _ => None,
            }
        });
    assert_eq!(slot_0, Some((Some(Val::Bool(true)), Some(Val::Int(925)))));

    // Her claim pays the 925 once, and frees the slot.
    let claim = (SlotAsk::Claim, 7, 0);
    (f.host)
        .listing_slot(&mut f.store, SessionId(1), claim, Instant::now())
        .unwrap();
    let claimed = answer(&drain(&mut to_alice), "OnClaimListingSuccess");
    assert_eq!(claimed[2], Param::Int(925));
    assert_eq!((held(&f, 1, FLUX), stored(&mut f, alice, FLUX)), (975, 975));
    assert_eq!(f.store.market().get(&stone).unwrap(), None);
    let twice = (f.host).listing_slot(&mut f.store, SessionId(1), claim, Instant::now());
    assert_eq!(twice, Err(MarketRefusal::BadSlot));
    assert_eq!(stored(&mut f, alice, FLUX), 975);

    // The Credit Pouch: 250 credits in Bob's wallet, its 0xA6 with the answer, no pouch.
    buy(&mut f, &pouch, POUCH, 1, 500).unwrap();
    let frames = drain_frames(&mut to_bob);
    let answered = frames.iter().find(|frame| {
        (frame.iter()).any(|m| {
            wire::WorldNetEvent::from_raw(m)
                .is_ok_and(|event| event.event_name == "OnPurchaseListingSuccess")
        })
    });
    let wallet_told = answered.unwrap().iter().any(|m| {
        m.type_id == wire::WorldEntityUpdate::TYPE_ID
            && update_components(m).iter().any(|(wire, _)| *wire == 0xA6)
    });
    assert!(wallet_told);
    assert_eq!(f.store.wallets().get(bob).unwrap().credits, credits + 250);
    assert_eq!((held(&f, 2, POUCH), stored(&mut f, bob, POUCH)), (0, 0));
    assert_eq!((held(&f, 2, FLUX), stored(&mut f, bob, FLUX)), (500, 500));
}

/// An empty host rests: it is busy while a member is here, then rests till its boards' period
/// end, and on its thread it is thought only before a job on its worlds, not before a chore.
#[tokio::test]
async fn an_empty_host_rests_and_a_job_wakes_it_with_a_think() {
    use crate::store_actor::{StoreActor, WorldHandle};
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let now = Instant::now();
    f.host.think(&mut f.store, now);
    assert!(matches!(f.host.rest(now), Rest::Until(Some(_))));
    let (_to_alice, _) = f.join(1, alice, 41);
    assert_eq!(f.host.rest(now), Rest::Busy);
    f.host.leave(&mut f.store, SessionId(1));
    f.host.think(&mut f.store, now);
    let Rest::Until(Some(due)) = f.host.rest(now) else {
        panic!("an empty host rests till a due");
    };
    assert!(
        due > now + Duration::from_secs(60),
        "the boards' period end"
    );

    let Fixture { store, host, .. } = f;
    let actor = StoreActor::spawn(store).unwrap();
    let handle = actor.handle();
    handle
        .start_worlds(move |_| Ok::<_, ()>((host, ())))
        .await
        .unwrap()
        .unwrap();
    let thinks = |handle: &crate::store_actor::StoreHandle| handle.metrics().store.think.count;
    tokio::time::sleep(Duration::from_millis(400)).await;
    // The first think after the install, then none (a busy host thinks 10 times in that time).
    assert_eq!(thinks(&handle), 1);
    let world = WorldHandle::from(handle.clone());
    world.call_chore(|_, _| ()).await.unwrap();
    assert_eq!(thinks(&handle), 1, "a chore wakes no think");
    world.call_world(|_, _| ()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(thinks(&handle), 2, "a job on the worlds has a think first");
    actor.shutdown().await;
}

/// A join that stopped half-way, the player in its world but not yet the host's member (a panic
/// in the join job), is undone by the leave its connection posts: no player stays behind.
#[test]
fn a_leave_takes_out_a_player_whose_join_stopped_half_way() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let seed = PlayerSeed::new(alice).with_entity(EntityId(41));
    (f.host.registry)
        .join(&mut f.store, f.hub, SessionId(1), seed)
        .unwrap();
    assert_eq!(f.host.player_count(f.hub), 1);
    f.host.leave(&mut f.store, SessionId(1));
    assert_eq!(f.host.player_count(f.hub), 0);
}

/// A host whose content holds one stackable item, `item/zq_stone`, with Alice in the hub; her
/// outbox; and an admin's ad-hoc gift of one stone to her, which her window lists at once.
fn gifting() -> (
    Fixture,
    AccountId,
    OutboxReader,
    impl Fn(&mut Fixture, AccountId),
) {
    use libretrv_content::tables::{ItemCatalog, ItemDef};

    use super::claims::{AdHoc, Gift};

    const STONE: &str = "item/zq_stone";
    let stone = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(STONE)
    };
    let items = ItemCatalog::from_items(vec![stone]);
    let content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let gift = |f: &mut Fixture, account: AccountId| {
        let adhoc = AdHoc {
            items: vec![(STONE.to_owned(), 1)],
            text: "$AdHocClaim_Enjoy".to_owned(),
        };
        let given = f
            .host
            .give_gift(&mut f.store, Actor::server(), account, Gift::AdHoc(adhoc));
        assert!(given.unwrap());
    };
    (f, alice, to_alice, gift)
}

/// The claims' answers in `messages`: each event's name and its id.
fn claim_answers(messages: &[RawMessage]) -> Vec<(String, Vec<Param>)> {
    let events = messages
        .iter()
        .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok());
    let answers = events.filter(|e| e.event_name.starts_with("Claim"));
    let answers = answers.map(|e| {
        (
            e.event_name,
            net_event::parse_params(&e.params.bytes).unwrap(),
        )
    });
    answers.collect()
}

/// A CLAIM 50 ms after the last is refused, `ClaimFailed (id, 0)`, its claim left waiting;
/// 100 ms after it, the client's own spacing, it is paid.
#[test]
fn presses_50_ms_apart_refuse_the_second() {
    use libretrv_store::claims::{CLAIMED, UNCLAIMED};

    let (mut f, alice, mut to_alice, gift) = gifting();
    gift(&mut f, alice);
    gift(&mut f, alice);
    drain(&mut to_alice);
    let ids = f.store.claims().list(alice).unwrap();
    let ids: Vec<String> = ids.into_iter().map(|row| row.id).collect();
    let text = |id: &str| Param::text(id.as_bytes().to_vec());
    let t0 = Instant::now();
    let presses = [
        (&ids[0], t0, net_event::CLAIM_SUCCEEDED),
        (
            &ids[1],
            t0 + Duration::from_millis(50),
            net_event::CLAIM_FAILED,
        ),
        (
            &ids[1],
            t0 + Duration::from_millis(150),
            net_event::CLAIM_SUCCEEDED,
        ),
    ];
    let mut states = Vec::new();
    for (id, at, answer) in presses {
        f.host.claim(&mut f.store, SessionId(1), id, at);
        let answers = claim_answers(&drain(&mut to_alice));
        let [(name, params)] = &answers[..] else {
            panic!("not one answer: {answers:?}");
        };
        assert_eq!((name.as_str(), &params[0]), (answer, &text(id)));
        let rows = f.store.claims().list(alice).unwrap();
        states.push(rows.iter().map(|row| row.state).collect::<Vec<_>>());
    }
    let expected = [
        vec![CLAIMED, UNCLAIMED],
        vec![CLAIMED, UNCLAIMED],
        vec![CLAIMED, CLAIMED],
    ];
    assert_eq!(states, expected);
}

/// The window lists at most 350 claims (FACT): the 351st gift's update adds it, removes the
/// oldest and gives the map's count as 350.
#[test]
fn the_351st_claim_removes_the_oldest() {
    use libretrv_entity::ComponentView;

    let (mut f, alice, mut to_alice, gift) = gifting();
    for _ in 0..350 {
        gift(&mut f, alice);
        drain(&mut to_alice);
    }
    gift(&mut f, alice);
    let told = drain(&mut to_alice);
    let bodies = told
        .iter()
        .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .flat_map(update_components)
        .filter(|(wire, _)| *wire == protocol::CLAIMS_COMPONENT);
    let patches: Vec<_> = bodies
        .map(|(wire, body)| {
            ComponentView::parse_delta(wire, &body)
                .unwrap()
                .patch(0, 0)
                .unwrap()
        })
        .collect();
    let [patch] = &patches[..] else {
        panic!("not one claims delta: {patches:?}");
    };
    let added: Vec<u64> = patch.entries.iter().map(|(key, _)| *key).collect();
    assert_eq!(
        (added, &patch.removed[..], patch.count),
        (vec![351], &[1][..], 350)
    );
    // The next entry lists the 350 the store keeps waiting, the oldest first.
    let listed = f.host.listed_claims(&mut f.store, alice, None);
    let keys: Vec<u64> = listed.iter().map(|claim| claim.key).collect();
    assert_eq!((keys.len(), keys[0]), (350, 1));
}

mod adventures;
mod barbershop;
mod clubs;
mod fishing;
mod golden_thread;
mod new_start;
mod progression;
mod riding;
mod store;
mod unsaved;
