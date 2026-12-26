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
/// the ids the tests give players. So the items a new player holds ([`Fixture::starters`]), then
/// a mob, a placed object or a class switch's new entities get 100, 101 and so on.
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
        let radius = Some(libretrv_world::provisional::DEFAULT_INTEREST_RADIUS);
        Self::start_within(radius, (map, entry, starter, first), world_content, grounds)
    }

    /// A host that tells every player of every other, however far, as trvd's do
    /// ([`HostRecipe::build`]).
    fn far_sighted() -> Self {
        let parts = (None, synthetic(), None, FIRST_ID);
        Self::start_within(
            None,
            parts,
            tables::placeholder(),
            AdventureGrounds::blank(),
        )
    }

    /// [`Fixture::start_with_grounds`] with players in range of one another within `radius`.
    fn start_within(
        radius: Option<f32>,
        (map, entry, starter, first): (Option<MapStream>, Arc<HubEntry>, Option<i64>, u64),
        world_content: Arc<libretrv_world::WorldContent>,
        grounds: AdventureGrounds,
    ) -> Self {
        let mut store = Store::open_in_memory().unwrap();
        let classes = ClassNumbering::observed(&world_content.classes);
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
        let joined = self.join_unloaded(session, account, entity, seat);
        // Its client has loaded the world, as `game.rs` tells the host at its first
        // `MovementUpdate`; until then no mob fights it.
        self.host.client_loaded(&mut self.store, SessionId(session));
        joined
    }

    /// [`Fixture::join_seat`], its client still on the loading screen.
    fn join_unloaded(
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

fn drain(reader: &mut OutboxReader) -> Vec<RawMessage> {
    drain_frames(reader).into_iter().flatten().collect()
}

fn drain_frames(reader: &mut OutboxReader) -> Vec<Vec<RawMessage>> {
    let mut out = Vec::new();
    while let Some(frame) = reader.try_recv() {
        out.push(frame);
    }
    out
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

/// A fae spawned beside Alice (session 1, entity 41) and where it stands: the world's first
/// entity of its own, so its id is [`FIRST_ID`].
fn fae_beside(f: &mut Fixture, alice: AccountId) -> [f32; 3] {
    let fae = mob("fae");
    f.host.spawn_objects(alice, fae, 1, ROLE).unwrap().entities[0].1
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
        .map(|num| {
            (
                num,
                delta.get(0, num).unwrap_or_else(|| vectors(&body, num)),
            )
        })
        .collect()
}

/// Field `num` of the delta `body` when it is an object of vector deltas, which the view does
/// not read: each vector's count and changed elements, a text or an integer.
fn vectors(body: &[u8], num: u64) -> libretrv_entity::Val {
    use libretrv_content::binfab::{self, Value};
    use libretrv_entity::{Obj, Val};
    let doc = binfab::parse_sections_delta(body);
    let Some(Value::Object(object)) = doc.root().and_then(|root| root.get(num)) else {
        panic!("field {num}: no object");
    };
    let element = |value: &Value<'_>| match value.as_str() {
        Some(text) => Val::Str(text.into()),
        None => Val::Int(value.as_zigzag().unwrap()),
    };
    let mut vectors = Obj::new();
    for field in &object.fields {
        let Value::VectorDelta { count, entries, .. } = &field.value else {
            panic!("field {num}.{}: no vector delta", field.number);
        };
        let items = entries.iter().map(|(at, value)| (*at, element(value)));
        let items = items.collect();
        vectors = vectors.with(
            field.number,
            Val::Elements {
                count: *count,
                items,
            },
        );
    }
    Val::Obj(vectors)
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

// block edits

/// The placeholder palette's colour block, as a held item names it.
const PLAZA_ITEM: &str = "placeable/block/color/placeholder_plaza";

fn place(pos: [i32; 3]) -> BuildRequest {
    BuildRequest::Place {
        pos,
        item: bytes::Bytes::from_static(PLAZA_ITEM.as_bytes()),
        to: None,
        tool: 0,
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

/// What one hit of the block tool does for the players trvd builds: 100 at stat 14 of 1,000.
fn tool_damage() -> i32 {
    let base = BaseStats::of(Data::builtin());
    i32::try_from(build::hit_damage(base.0[build::MINING_STAT])).unwrap()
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

// placed objects

/// The placeholder's crafting station item, the prefab its object is spawned from, and its
/// decoration item, spawned from itself.
const STATION_ITEM: &str = tables::PLACEHOLDER_OBJECTS[0].0;
const STATION: &str = tables::PLACEHOLDER_OBJECTS[0].1;

fn place_object(item: &'static str, pos: [i32; 3], orientation: i64) -> BuildRequest {
    BuildRequest::PlaceObject {
        pos,
        item: bytes::Bytes::from_static(item.as_bytes()),
        orientation,
        tilt: 0,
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

/// The synthetic entry with the plaza column of [`columns::tests::plaza_message`] at the
/// spawn's (48, 64): owned by 1, kind 23 and bit 30 on its ground layer.
fn plaza_entry() -> Vec<RawMessage> {
    let mut entry = columns::tests::sample_entry();
    entry[2] = columns::tests::plaza_message(48, 64);
    entry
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

/// A one-room lair kit for every biome: a 9 * 9 floor, its boss in the middle.
pub(crate) fn one_room_kits() -> libretrv_world::dungeons::Kits {
    let (kit, source) = one_room("room", 4);
    let biomes = libretrv_world::worlds::Biome::ALL.to_vec();
    libretrv_world::dungeons::Kits::with_biomes(vec![(kit, biomes)], Arc::new(source))
}

/// A one-room lair kit `name`, its pieces' cells: a 9 * 9 floor, its boss's tag `boss` (4, or 3)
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
/// and Bob (session 2) in the hub. Both own every collectable (`Fixture::own_all`), their outboxes
/// drained. Returns the fixture, the outboxes and what each join sent its own player directly.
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
/// (-1 none) among them, at most once in `cooldown` s, and hears nothing else.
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
        on_ally_death: false,
        on_aggro: false,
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

/// A made-up thrower of [`wearing_bullet`] at 12 blocks a second under gravity -10, consumed,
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

/// The variants [`picker_fixture`]'s bar holds beside its pickers. The basic picker's bow (slot
/// type 18, a shooter) and blade (19, a melee of 300 + 2 x the stat, its picker's strike 250 + 2
/// x). The boomerang picker's bow (23, a fan of three yaws) and the bomb picker's (51, a thrower).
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
/// a bow (type 5) and a blade (type 14) choose. They can buy the knight, with a picker of its own.
/// Alice (session 1, entity 41) and Bob are in the hub, their outboxes drained.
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
            engine: EngineAbilities::of(abilities, prefabs, items)
                .with_forms(&content.forms, abilities),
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
            loot_tags: libretrv_world::loot_tags::LootTags::builtin(),
            engine: &self.engine,
            component,
            catalog: None,
            kind: libretrv_store::WorldKind::Hub,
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
        if let Some(mounted) = answer.ride_blocked {
            f.host
                .ride_while_blocked(&mut f.store, SessionId(1), mounted);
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

/// A host whose hub is the synthetic entry with a free plot on the lot at `origin`, its ground
/// at 40. Its content places the items of `plants`, the placeholder station and its colour
/// block. Its sprouts grow the decorations of `placeable`.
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
    let (entry, map) = plotted_hub(origin, &content.blocks, settings);
    Fixture::start_with_content(Some(map), entry, None, FIRST_ID, Arc::new(content))
}

/// The synthetic entry with a free plot on the lot at `origin`, and its hub's map, the ground at
/// 40, streaming with `settings`.
fn plotted_hub(
    origin: [i32; 2],
    blocks: &libretrv_world::BlockCatalog,
    settings: Option<MapStreamSettings>,
) -> (Arc<HubEntry>, MapStream) {
    use crate::world::content::CapturedPlot;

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
    let terrain = model.terrain(blocks).unwrap();
    let map = MapStream {
        terrain,
        block_entities,
        settings,
        objects: Vec::new(),
    };
    (Arc::new(entry), map)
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

/// The made-up upkeep interactive of the gardening tests' plants.
const UPKEEP: &str = "plant/meta/zq_upkeep";

/// A garden plant item's body in the install's form: [`UPKEEP`], -1 and no plant, then 0,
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

/// The synthetic compost heap of [`heap_fixture`], a lockbox that opens free.
const HEAP: &str = "item/lootbox/gardening_packed_compost_01";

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
        lockbox: Some(Box::new(Lockbox {
            rules: vec![free],
            tiers,
        })),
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

/// `account` at TRV mastery `level`, as the store keeps it.
fn master(f: &mut Fixture, account: AccountId, level: u32) {
    let mastery = serde_json::json!({"level": level, "xp": 0, "total": 0});
    let kept = f
        .host
        .store_extra(&mut f.store, account, progress::MASTERY_KEY, &mastery);
    kept.unwrap();
}

/// A quest that ended leaving a chest of `role`, credited to every player present, routed as the
/// tick routes it (`libretrv_world::WorldEvent::QuestCompleted`; its stars come at its end).
fn quest_ended(f: &mut Fixture, role: libretrv_world::dungeon_runs::ChestRole) {
    let members = f.host.members.iter();
    let ended = members.map(|(&session, member)| {
        let done = WorldEvent::QuestCompleted {
            player: member.entity,
            name: None,
            chest: Some(role),
        };
        libretrv_world::Outgoing::new(session, done)
    });
    let ended = ended.collect();
    f.host.route_with_progress(&mut f.store, ended);
}

/// The count of `prefab` in `account`'s bag, as the store keeps it.
fn held(f: &mut Fixture, account: AccountId, prefab: &str) -> u32 {
    let rows = f.store.items().load(account).unwrap();
    rows.iter()
        .filter(|row| row.prefab == prefab)
        .map(|row| row.count)
        .sum()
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

mod ability_spawns;
mod admin_commands;
mod adventures;
mod appearance;
mod attacks;
mod badges;
mod barbershop;
mod bare_pickers;
mod block_edits;
mod boards;
mod breaths_and_forms;
mod building;
mod calendar;
mod chaos_factor;
mod charged_uses;
mod claims;
mod class_gems;
mod class_switch;
mod club_garden;
mod clubs;
mod codes;
mod coin_game;
mod collectables;
mod collections;
mod combat;
mod community_chest;
mod consumables;
mod contests;
mod conveyance;
mod counters;
mod crafting;
mod daily_bonus;
mod deals;
mod delve_devices;
mod delve_records;
mod delve_rules;
mod delve_run;
mod delves;
mod delves_e2e;
mod delves_public;
mod drowned_e2e;
mod dungeon_map;
mod engine;
mod entity_updates;
mod fishing;
mod flask;
mod forms;
mod fuel_pools;
mod garden;
mod gateways;
mod geode_behaviours;
mod geode_care;
mod geode_companion;
mod geode_drain;
mod geode_e2e;
mod geode_explorer;
mod geode_gather;
mod geode_ground;
mod geode_guild;
mod geode_hazards;
mod geode_loadout;
mod geode_ncharge;
mod geode_reveal;
mod geode_skeleton;
mod geode_spawners;
mod geode_stations;
mod geode_timed_loot;
mod geode_tools;
mod geode_travel;
mod golden_thread;
mod hub_dressing;
mod inventory;
mod leveling;
mod loot_and_rooms;
mod map_stream;
mod market;
mod mastery;
mod merchants;
mod mob_spawns;
mod movement;
mod new_start;
mod outboxes;
mod paragon;
mod patron;
mod pickers;
mod placed_objects;
mod prefs;
mod progression;
mod protection;
mod quest_ledger;
mod rested;
mod riding;
mod sessions;
mod signals;
mod skylands_e2e;
mod slot_swaps;
mod star_bars;
mod star_chart;
mod store;
mod subclasses;
mod swings;
mod throws;
mod timed_challenges;
mod titles;
mod tomes;
mod traders;
mod trading;
mod trial;
mod two_players;
mod unsaved;
mod visibility;
mod walk;
mod welcome_back;
mod world_quests;
