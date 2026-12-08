//! Fishing through the game actions, the inbox and the world host on a stepped clock: a cast with
//! the Basic Fishing Pole into placed water, its resets and its catch, a cast into flowed water
//! and a pool fished until it empties.

use super::*;

const POLE: &str = "collections/fishing/basic_pole";
const PROJECTILE: &str = "collections/fishing/basic_bobber_projectile";
const EXPLOSION: &str = "collections/fishing/basic_bobber_explosion";
const BOBBER: &str = "collections/fishing/basic_bobber";
const LURE: &str = "item/fishing/lure";
const BAIT: &str = "effects/fishingbait/bait_default";
const WATER: &str = "placeable/block/gameplay/water";
const FISH: &str = "item/fish/water/common_01";
const SOURCE: &str = "placeable/block/source/water";
const POOL: &str = "placeable/fishingpools/water/normal_shark_rare";
const SHARK: &str = "item/fish/water/rare_shark";
const POLE_MODEL: &str = "basic_pole.blueprint";

/// The placeholder content with water and the Face of Flow in its palette, the shark pool as a
/// placeable item, the Basic Fishing Pole's chain, the Lure and its bait, a water fish, the pool's
/// shark, and the book of their fields, each as the 103-457 install holds it (FACT, the dump:
/// speed 36, gravity −46, the projectile's 5 s life, mask 0x40F and group 0x40, the bait's 7,200
/// s, 100 uses and speed key 3, speed rows 0 and 3, the shark pool's 3 to 5 catches in water at
/// rarity row 8, always rare; `common_01` an uncommon rarity of 1 here, so that its sound is not
/// the boot's 0; the pool's body a stand-in, [`POOL_BODY`]).
fn fishing_content() -> libretrv_world::WorldContent {
    use libretrv_content::tables::{
        BAIT_COMPONENT, Bait, Effect, EffectBase, EffectDetail, ItemCatalog, ItemDef,
        LURE_CHECK_COMPONENT, PlacementMaterial, Pole, Prefab, Prefabs, Projectile, Spawner,
    };
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let keys = tables::PLACEHOLDER_BLOCKS
        .iter()
        .zip(tables::PLACEHOLDER_MATERIALS);
    let keys = keys.map(|(path, (block_type, flags, value))| {
        let material = PlacementMaterial {
            block_type,
            flags,
            value,
        };
        libretrv_world::BlockKey::with_material(*path, material)
    });
    let water = PlacementMaterial {
        block_type: 19,
        flags: 0,
        value: 0,
    };
    let water = libretrv_world::BlockKey::with_material(WATER, water);
    let source = PlacementMaterial {
        block_type: 66,
        ..water.material().unwrap()
    };
    let source = libretrv_world::BlockKey::with_material(SOURCE, source);
    let pool = libretrv_content::tables::PlaceableItem {
        path: POOL.into(),
        material: PlacementMaterial {
            block_type: 179,
            flags: 0,
            value: 0,
        },
        places: None,
    };
    let placeable = libretrv_content::tables::PlaceableItems { items: vec![pool] };
    let blocks = libretrv_world::BlockCatalog::from_keys(keys.chain([water, source])).unwrap();
    let bodied = [(POOL, &POOL_BODY[..])];
    content.blocks = blocks.with_bodies(bodied, &placeable).unwrap();
    let projectile = Prefab {
        path: PROJECTILE.into(),
        components: vec![0x2E, 0xAE, 0x146],
        projectile: Some(Box::new(Projectile {
            life: 5.0,
            mask: 0x40F,
            group: 0x40,
            ..Projectile::default()
        })),
        spawner: Some(Box::new(Spawner {
            prefab: EXPLOSION.into(),
            ..Spawner::default()
        })),
        gravity: Some(-10.0),
        ..Prefab::default()
    };
    let explosion = Prefab {
        path: EXPLOSION.into(),
        components: vec![0x2E, LURE_CHECK_COMPONENT, 0x146],
        spawner: Some(Box::new(Spawner {
            prefab: BOBBER.into(),
            ..Spawner::default()
        })),
        ..Prefab::default()
    };
    let bobber = Prefab {
        path: BOBBER.into(),
        components: vec![0x2E, 0x206],
        ..Prefab::default()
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
    // Given by hand here; on the install's content the world roots the chain itself (libretrv-world's
    // `fishing` integration test).
    let chain = [projectile, explosion, bobber, bait];
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(chain));
    let lure = ItemDef {
        category: "Items".into(),
        stackable: true,
        spawns: vec![BAIT.into()],
        ..ItemDef::new(LURE)
    };
    let fish = ItemDef {
        category: "Items".into(),
        item_type: libretrv_content::tables::item_type::FISH,
        rarity: 1,
        components: vec![0x26e],
        ..ItemDef::new(FISH)
    };
    let shark = ItemDef {
        category: "Items".into(),
        item_type: libretrv_content::tables::item_type::FISH,
        rarity: 2,
        components: vec![0x26e],
        ..ItemDef::new(SHARK)
    };
    let items = content
        .items
        .items
        .iter()
        .cloned()
        .chain([lure, fish, shark]);
    let items: Vec<ItemDef> = items.collect();
    content = content.with_items(ItemCatalog::from_items(items));
    let book = &mut content.fishing;
    book.poles.insert(
        POLE.into(),
        Pole {
            liquids: vec!["water".into()],
            projectile: PROJECTILE.into(),
            cost: 0.0,
            speed: 36.0,
            gravity: -46.0,
            explosion: EXPLOSION.into(),
            bobber: BOBBER.into(),
            bobber_fields: ([i64::from(i32::MAX); 2], [18.0, 32.0]),
            blueprint: POLE_MODEL.into(),
        },
    );
    let lure = Bait {
        seconds: 7_200.0,
        uses: 100,
        rarity: 0,
        trophy: 0,
        speed: 3,
    };
    book.baits.insert(BAIT.into(), lure);
    book.speeds.insert(0, [12.0, 20.0]);
    book.speeds.insert(3, [8.0, 13.0]);
    let fish = libretrv_content::tables::Fish {
        rarity: 1,
        tags: vec!["common_01".into()],
        ..Default::default()
    };
    book.fish.insert(FISH.into(), fish);
    book.open.insert("water".into(), vec![FISH.into()]);
    let shark = libretrv_content::tables::Fish {
        rarity: 2,
        tags: ["rarefish", "pools_water_rare", "pool_water", "pool_shark"]
            .map(String::from)
            .into(),
        ..Default::default()
    };
    book.fish.insert(SHARK.into(), shark);
    book.pooled.insert("water".into(), vec![SHARK.into()]);
    let pool = libretrv_content::tables::Pool {
        catches: [3, 5],
        table: "water_normal_shark".into(),
        liquid: 19,
        rarity: 8,
        body: POOL_BODY.to_vec(),
    };
    book.pools.insert(POOL.into(), pool);
    book.rarities.insert(8, vec![0.0, 0.0, 1.0]);
    book.weights.insert(0, [1.0, 20.0]);
    content
}

/// A stand-in for a pool's body: the empty object.
const POOL_BODY: [u8; 1] = [0x1E];

/// The synthetic players, the Basic Fishing Pole among the poles and owned by default.
fn fishing_players() -> crate::world::content::PlayerBuilder {
    use crate::world::content::{COLLECTION_KINDS, Equippable, PlayerBuilder, SYNTHETIC_MARK};
    let collections = COLLECTION_KINDS.iter().map(|kind| {
        let mut paths: Vec<String> = (1..=2)
            .map(|n| format!("{}/{SYNTHETIC_MARK}_{n}", kind.dir))
            .collect();
        if kind.kind == 11 {
            paths.push(POLE.into());
        }
        let slot_type = Some(kind.slot_type);
        let equippable = |path| Equippable { path, slot_type };
        paths.into_iter().map(equippable).collect()
    });
    PlayerBuilder::synthetic()
        .with_collections(collections.collect())
        .with_unlocks(&libretrv_content::tables::Unlocks::default())
}

/// The fishing state 0x202 f0 of the updates of the player entity 41 among `messages`, in order.
fn states(messages: &[RawMessage]) -> Vec<i64> {
    let state = |message: &RawMessage| {
        let run = message.field(1)?.value.as_bytes()?;
        let update = libretrv_entity::UpdateView::parse(run).ok()?;
        let fishing = update.component(protocol::FISHING_STATE_COMPONENT)?;
        match fishing.get(0, 0)? {
            libretrv_entity::Val::Int(state) => Some(state),
            _ => None,
        }
    };
    let own = |message: &&RawMessage| {
        message.type_id == wire::WorldEntityUpdate::TYPE_ID
            && message.field(0).and_then(|f| f.value.as_int()) == Some(41)
    };
    messages.iter().filter(own).filter_map(state).collect()
}

/// The world host's ticks from `now` until `until`, `now` at the last.
fn think(f: &mut Fixture, now: &mut Instant, until: Instant) {
    while *now < until {
        *now += libretrv_world::mobs::TICK;
        f.host.think(&mut f.store, *now);
    }
}

/// The ids of the entities of `prefab` spawned among `messages`.
fn spawned(messages: &[RawMessage], prefab: &str) -> Vec<u64> {
    let spawn = |message: &RawMessage| reading::parse_object_spawn(message);
    let spawns = messages.iter().filter_map(spawn);
    let of = spawns.filter(|object| object.asset_path.as_deref() == Some(prefab));
    of.map(|object| object.entity).collect()
}

/// The bobber of `SpawnedLure`s among `messages`.
fn lures(messages: &[RawMessage]) -> Vec<i64> {
    let lure = |message: &RawMessage| {
        let event = wire::WorldNetEvent::from_raw(message).ok()?;
        (event.event_name == net_event::SPAWNED_LURE).then_some(())?;
        match net_event::parse_params(&event.params.bytes).ok()?[..] {
            [Param::Int64(bobber)] => Some(bobber),
            _ => None,
        }
    };
    messages.iter().filter_map(lure).collect()
}

/// The fishing updates of the player entity 41 among `messages`, in order: each one's state, what
/// its rig's delta does with the pole ("in" an entry of its model, "out" an entry removed, "" no
/// delta) and its weapon's hide element.
fn looks(messages: &[RawMessage]) -> Vec<(i64, &'static str, Option<i64>)> {
    let shown = |message: &RawMessage| {
        let run = message.field(1)?.value.as_bytes()?;
        let update = libretrv_entity::UpdateView::parse(run).ok()?;
        let fishing = update.component(protocol::FISHING_STATE_COMPONENT)?;
        let libretrv_entity::Val::Int(state) = fishing.get(0, 0)? else {
            return None;
        };
        let hide = update.component(0x84).and_then(|equipment| {
            match equipment.patch(0, 2)?.entries.first()? {
                (0, libretrv_entity::Change::Update(libretrv_entity::Val::Int(hide))) => {
                    Some(*hide)
                }
                _ => None,
            }
        });
        let parts = update.component(0x50).and_then(|rig| rig.patch(0, 1));
        let rig = match parts {
            Some(parts) if format!("{:?}", parts.entries).contains(POLE_MODEL) => "in",
            Some(parts) if !parts.removed.is_empty() => "out",
            _ => "",
        };
        Some((state, rig, hide))
    };
    let own = |message: &&RawMessage| {
        message.type_id == wire::WorldEntityUpdate::TYPE_ID
            && message.field(0).and_then(|f| f.value.as_int()) == Some(41)
    };
    messages.iter().filter(own).filter_map(shown).collect()
}

/// The x and z of the pond's cells ([`Pond::new`]).
const POND_X: std::ops::Range<i32> = 104..110;
const POND_Z: std::ops::Range<i32> = 62..67;

/// Places at `pos` the palette's block of `kind` (value 0) as Alice's edit, or the pool's for 179,
/// the others told.
fn place(f: &mut Fixture, [x, y, z]: [i32; 3], kind: i64) {
    let blocks = &f.host.registry.content().blocks;
    let id = match kind {
        179 => blocks.item_block(POOL),
        _ => blocks.palette_block(kind, 0, 0),
    };
    let block = libretrv_world::Block::Palette(id.unwrap());
    let pos = libretrv_world::BlockPos::new(x, y, z);
    let placed = f
        .host
        .registry
        .edit_block(SessionId(1), pos, block)
        .unwrap();
    assert!(placed.change.is_some());
    f.host.route_joined(placed.events);
}

/// A pond for Alice (41) to fish with a Lure on, Bob (42) beside her: the fixture, their
/// outboxes, Alice's account and client, the clock's start and now, and her pole's id.
struct Pond {
    f: Fixture,
    alice: AccountId,
    to_alice: OutboxReader,
    to_bob: OutboxReader,
    client: PickerClient,
    start: Instant,
    now: Instant,
    pole: u64,
}

impl Pond {
    /// A pond of placed water one deep on the ground ahead, its cells [`POND_X`] by [`POND_Z`].
    fn new() -> Self {
        Self::with(|f| {
            for x in POND_X {
                for z in POND_Z {
                    place(f, [x, 85, z], 19);
                }
            }
        })
    }

    /// Alice and Bob in the hub, she on the flat ground (top at y 84) outside the protected plaza
    /// (x 47 to 79) facing +x, with what `lay` places there and a Lure on.
    fn with(lay: impl FnOnce(&mut Fixture)) -> Self {
        let entry = Arc::new(HubEntry::synthetic_with(fishing_players(), None).unwrap());
        let content = Arc::new(fishing_content());
        let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, content);
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (mut to_alice, _) = f.join(1, alice, 41);
        let (mut to_bob, _) = f.join(2, bob, 42);
        f.step(1, [40.0, 0.0, 0.0]);
        let client = PickerClient::new(&f);
        let start = client.base;
        lay(&mut f);
        // A Lure on, with its speed row's 8 to 13 s.
        let stack = [libretrv_world::ItemStack::new(LURE, 1)];
        let granted =
            f.host
                .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test");
        granted.unwrap();
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        let lure = inventory
            .items()
            .find(|(.., slot)| slot.item.prefab == LURE);
        let lure = lure.unwrap().2.item.id.0 as i64;
        f.host.use_box(&mut f.store, SessionId(1), lure, 7);
        let bar = f.host.usable_bar(SessionId(1)).unwrap();
        let (_, pole) = bar.into_iter().find(|(path, _)| path == POLE).unwrap();
        let mut now = start;
        think(&mut f, &mut now, start + Duration::from_secs(1));
        drain(&mut to_alice);
        drain(&mut to_bob);
        Self {
            f,
            alice,
            to_alice,
            to_bob,
            client,
            start,
            now,
            pole,
        }
    }

    /// Alice's client's item RPC `name (payload)` on her pole, at the clock's now.
    fn pole_rpc(&mut self, name: &str, payload: Param) {
        self.client.late = self.now.duration_since(self.start);
        let part = i64::from(net_event::POLE_COMPONENT);
        let pole = self.pole;
        self.client
            .rpc(&mut self.f, name, part, pole, 0, &[payload]);
    }

    /// Alice's client's begin of her pole as `counter`, at the clock's now.
    fn begin(&mut self, counter: i64) {
        self.client.late = self.now.duration_since(self.start);
        self.client.begin(&mut self.f, self.pole, counter, POLE);
    }

    /// Alice's client's end of `counter`, at the clock's now.
    fn end(&mut self, counter: i64) {
        self.client.late = self.now.duration_since(self.start);
        self.client.end(&mut self.f, counter);
    }

    /// A cast as Alice's client makes it, as `counter`, toward the water.
    fn cast(&mut self, counter: i64) {
        self.begin(counter);
        self.pole_rpc(net_event::SET_CLIENT_CASTING, Param::Uint(1));
        let aim = Param::Vec3f([1.0, -1.0, 0.0]);
        self.pole_rpc(net_event::SET_AIM_DIRECTION, aim);
        self.end(counter);
    }

    /// The host's ticks for `secs` from now.
    fn think_for(&mut self, secs: f64) {
        let until = self.now + Duration::from_secs_f64(secs);
        think(&mut self.f, &mut self.now, until);
    }
}
#[test]
fn a_cast_left_alone_or_left_by_the_client_ends_with_cancel_fishing_and_no_catch() {
    let mut p = Pond::new();
    // Monday 2026-12-07 12:00 UTC: Tuesday's Gathering Day halves the bite range (data/fishing.yaml).
    p.f.host
        .registry
        .set_wall_clock(Instant::now(), 1_796_644_800_000);

    // The cast: the projectile, its explosion and the bobber for both, and SpawnedLure of the
    // bobber to them, whose bite clock the cast keeps. Bob sees the pole in Alice's hand and her
    // weapon hidden.
    p.cast(1);
    p.think_for(2.0);
    let (mine, seen) = (drain(&mut p.to_alice), drain(&mut p.to_bob));
    let bobber = spawned(&mine, BOBBER);
    assert_eq!(bobber.len(), 1, "one bobber");
    for messages in [&mine, &seen] {
        assert_eq!(spawned(messages, PROJECTILE).len(), 1);
        assert_eq!(spawned(messages, EXPLOSION).len(), 1);
        assert_eq!(spawned(messages, BOBBER), bobber);
    }
    assert_eq!(lures(&mine), [bobber[0] as i64]);
    assert_eq!(lures(&seen), [bobber[0] as i64]);
    assert_eq!(looks(&seen), [(1, "in", Some(4)), (2, "", None)]);
    assert!(states(&mine).is_empty(), "the owner skips its own state");
    let cast_now = p.f.host.registry.cast(SessionId(1)).unwrap();
    let (bite, end) = cast_now.window.unwrap();
    let landed = cast_now.t0.unwrap();
    let wait = bite.duration_since(landed).as_secs_f64();
    assert!((8.0..=13.0).contains(&wait), "{wait} s to the bite");

    // Left alone: at the window's end CancelFishing to Alice, then the bobber's removal in the
    // same frame; the others see state 0 with the pole gone and the weapon back. No catch.
    think(&mut p.f, &mut p.now, end + Duration::from_millis(100));
    let frames = drain_frames(&mut p.to_alice);
    let frame = frames
        .iter()
        .find(|frame| names(frame).contains(&"CancelFishing".to_owned()));
    let frame = frame.expect("CancelFishing at the window's end");
    let cancel = names(frame).iter().position(|name| name == "CancelFishing");
    let gone = frame
        .iter()
        .position(|m| reading::parse_object_despawn(m) == Some(bobber[0]));
    assert!(cancel < gone && gone.is_some(), "{:?}", names(frame));
    assert_eq!(looks(&drain(&mut p.to_bob)), [(0, "out", Some(0))]);
    let every = frames.concat();
    assert!(!names(&every).contains(&"SpawnedLoot".to_owned()));
    assert!(p.f.host.registry.cast(SessionId(1)).is_none());

    // Again; then, as after its client's own cancel on a small move, a new cast's begin and
    // SetClientCasting (true) while the bobber floats: the begin reels, the true is a mismatch,
    // and the server resets with CancelFishing ahead of the removals and no catch.
    p.cast(2);
    p.think_for(2.0);
    let mine = drain(&mut p.to_alice);
    let bobber = spawned(&mine, BOBBER);
    assert_eq!(lures(&mine), [bobber[0] as i64]);
    p.begin(3);
    p.pole_rpc(net_event::SET_CLIENT_CASTING, Param::Uint(1));
    p.think_for(2.0);
    let every = drain(&mut p.to_alice);
    let cancel = names(&every)
        .iter()
        .position(|name| name == "CancelFishing");
    let gone = every
        .iter()
        .position(|m| reading::parse_object_despawn(m) == Some(bobber[0]));
    assert!(cancel.is_some() && cancel < gone, "{:?}", names(&every));
    assert!(!names(&every).contains(&"SpawnedLoot".to_owned()));
    assert_eq!(states(&drain(&mut p.to_bob)), [1, 2, 3, 0]);
    assert!(p.f.host.registry.cast(SessionId(1)).is_none());
}

/// Whether `message` spawns a loot cube of `prefab`.
fn drops(message: &RawMessage, prefab: &str) -> bool {
    let Some(blob) = message.field(1).and_then(|field| field.value.as_bytes()) else {
        return false;
    };
    let cube = libretrv_content::binfab::parse_entity(blob)
        .is_ok_and(|entity| entity.kind == protocol::LOOT_KIND_BYTE);
    message.type_id == wire::WorldSpawnEntity::TYPE_ID
        && cube
        && blob.windows(prefab.len()).any(|at| at == prefab.as_bytes())
}

/// The rarities of `SpawnedLoot`s among `messages`.
fn sounds(messages: &[RawMessage]) -> Vec<i64> {
    let sound = |message: &RawMessage| {
        let event = wire::WorldNetEvent::from_raw(message).ok()?;
        (event.event_name == net_event::SPAWNED_LOOT).then_some(())?;
        match net_event::parse_params(&event.params.bytes).ok()?[..] {
            [Param::Int(rarity)] => Some(rarity),
            _ => None,
        }
    };
    messages.iter().filter_map(sound).collect()
}

/// A reel in the bite window lands a catch: the reel's
/// begin, `SetClientCasting (false)` and its end bring Bob states 3 and then 0 with the pole gone,
/// the bobber goes after that update, and Alice gets the water fish as loot and then
/// `SpawnedLoot` of its rarity with no `CancelFishing`. The Lure loses a use and her
/// `ItemsFished` counts 1.
#[test]
fn a_cast_and_a_reel_in_the_window_land_a_fish() {
    let mut p = Pond::new();
    p.cast(1);
    p.think_for(2.0);
    let bobber = spawned(&drain(&mut p.to_alice), BOBBER);
    drain(&mut p.to_bob);
    let (bite, end) =
        p.f.host
            .registry
            .cast(SessionId(1))
            .unwrap()
            .window
            .unwrap();
    think(&mut p.f, &mut p.now, bite + (end - bite) / 2);
    drain(&mut p.to_alice);
    drain(&mut p.to_bob);

    p.begin(2);
    p.pole_rpc(net_event::SET_CLIENT_CASTING, Param::Uint(0));
    p.end(2);
    p.think_for(0.2);
    let (mine, seen) = (drain(&mut p.to_alice), drain(&mut p.to_bob));
    assert_eq!(looks(&seen), [(3, "", None), (0, "out", Some(0))]);
    let reset = seen.iter().position(|m| {
        looks(std::slice::from_ref(m))
            .first()
            .is_some_and(|look| look.0 == 0)
    });
    let gone = |messages: &[RawMessage]| {
        messages
            .iter()
            .position(|m| reading::parse_object_despawn(m) == Some(bobber[0]))
    };
    assert!(
        reset.is_some() && reset < gone(&seen),
        "the update, then the removal"
    );
    let dropped = mine.iter().position(|m| drops(m, FISH));
    let sound = names(&mine).iter().position(|name| name == "SpawnedLoot");
    assert!(
        gone(&mine) < dropped && dropped.is_some(),
        "the removal, then the drop"
    );
    assert!(dropped < sound, "the drop, then the sound");
    assert_eq!(sounds(&mine), [1], "the fish's own rarity");
    assert!(!names(&mine).contains(&"CancelFishing".to_owned()));
    let inventory = p.f.host.registry.inventory(SessionId(1)).unwrap();
    let caught = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == FISH);
    let caught = &caught.expect("the fish in the bag").2.item;
    assert!(matches!(&caught.data, libretrv_world::ItemData::Fish(fish) if fish.version == 1));
    let bait = p.f.host.registry.held_bait(SessionId(1), p.now).unwrap();
    assert_eq!(bait.uses_left, 99);
    p.f.host.write_tallies(&mut p.f.store, None);
    let fished = libretrv_content::tables::player_metric("ItemsFished").unwrap();
    let rows = p.f.store.metrics().load(p.alice).unwrap();
    assert!(rows.contains(&(fished, 1)), "{rows:?}");
}

/// Where Alice's cast lands, the arc meeting the water's top one deep on the ground: a cell of the
/// pond ([`Pond::new`]).
const LANDING: [i32; 3] = [104, 85, 64];

impl Pond {
    /// A cast as `counter`, then a reel in the middle of its bite window as `counter` + 1: the
    /// cell the bobber floated on, and what Alice got from the reel on.
    fn reel_in(&mut self, counter: i64) -> (libretrv_content::kiwi::Cell, Vec<RawMessage>) {
        self.cast(counter);
        self.think_for(2.0);
        let mine = drain(&mut self.to_alice);
        assert_eq!(lures(&mine).len(), 1, "a bobber floats");
        let cast = self.f.host.registry.cast(SessionId(1)).unwrap();
        let ((_, fished), (bite, end)) = (cast.fished.unwrap(), cast.window.unwrap());
        think(&mut self.f, &mut self.now, bite + (end - bite) / 2);
        drain(&mut self.to_alice);
        self.begin(counter + 1);
        self.pole_rpc(net_event::SET_CLIENT_CASTING, Param::Uint(0));
        self.end(counter + 1);
        self.think_for(0.2);
        (fished, drain(&mut self.to_alice))
    }
}

/// A cast into flowed water fishes it, and a pool gives its rares until its count runs out and
/// it is water. On the real client a cast at a pool is unsettled (UNKNOWN): its cast list has
/// no 179.
#[test]
fn a_cast_into_flowed_water_and_a_pool_until_it_empties() {
    // A Face of Flow four cells short of the landing pours a sheet that is level 5 there; a cast
    // floats on it and a reel lands a water fish.
    let mut p = Pond::with(|f| place(f, [LANDING[0] - 4, 85, LANDING[2]], 66));
    p.think_for(3.0);
    let (fished, mine) = p.reel_in(1);
    assert_eq!((fished.kind, fished.data), (65, 5), "a level-5 flowed cell");
    assert!(mine.iter().any(|m| drops(m, FISH)), "{:?}", names(&mine));

    // The shark pool in the pond's top, water beneath it, which Bob is shown with its body.
    let mut p = Pond::new();
    place(&mut p.f, [LANDING[0], 84, LANDING[2]], 19);
    place(&mut p.f, LANDING, 179);
    let shown = planted(&mut p.f, 2);
    assert_eq!(shown[&LANDING], (179, Some(POOL_BODY.to_vec())));
    // Rares alone, until its drawn count (3 to 5) of catches: then the cell is water for all.
    let mut caught = 0;
    let emptied = loop {
        let (fished, mine) = p.reel_in(10 * caught + 1);
        caught += 1;
        assert_eq!(fished.kind, 179, "catch {caught} on the pool");
        assert!(mine.iter().any(|m| drops(m, SHARK)), "{:?}", names(&mine));
        assert_eq!(sounds(&mine), [2], "a rare");
        let shown = planted(&mut p.f, 2);
        if let Some(cell) = shown.get(&LANDING) {
            break cell.clone();
        }
        assert!(caught < 5, "the pool outlasts its count");
    };
    assert!((3..=5).contains(&caught), "{caught} catches");
    assert_eq!(emptied, (19, None), "the pool became water");
    // The next cast there fishes open water.
    let (fished, mine) = p.reel_in(100);
    assert_eq!(fished.kind, 19);
    assert!(mine.iter().any(|m| drops(m, FISH)), "{:?}", names(&mine));
}

/// The bobber's seeds and bite range, 0x206 f8 to f11, of the first bobber spawned among
/// `messages`.
fn bobber_fields(messages: &[RawMessage]) -> Option<(i32, i32, f32, f32)> {
    use libretrv_entity::{UpdateView, Val};
    messages.iter().find_map(|message| {
        let spawn = wire::WorldSpawnEntity::from_raw(message).ok()?;
        (spawn.asset_path.as_deref() == Some(BOBBER)).then_some(())?;
        let overrides = UpdateView::parse_lenient(&spawn.entity).ok()?;
        let bobber = overrides.component(0x206)?;
        let int = |num| match bobber.get(0, num)? {
            Val::Int(seed) => i32::try_from(seed).ok(),
            _ => None,
        };
        let real = |num| match bobber.get(0, num)? {
            Val::F32(secs) => Some(secs),
            _ => None,
        };
        Some((int(8)?, int(9)?, real(10)?, real(11)?))
    })
}

/// A Patron's cast on a Tuesday, Gathering Day: its bobber's bite range a third of the Lure's 8
/// to 13 s (FACT the exe's day and Patron rule, `FUN_140663b80`; data/fishing.yaml's `bite`),
/// sent in its spawn and judged by the same, so a reel at the dip the client shows is caught.
#[test]
fn a_patrons_bite_window_is_scaled_and_judged_the_same() {
    use crate::world::content::{Catalog, Cost, PlayerBuilder, StoreData};

    let mut p = Pond::new();
    // Tuesday 2026-11-03 12:00 UTC.
    p.f.host
        .registry
        .set_wall_clock(Instant::now(), 1_793_707_200_000);
    assert_eq!(p.f.host.weekday(), 1);
    let content = p.f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), content, &players).unwrap();
    p.f.host.set_catalog(Arc::new(catalog.clone()));
    let pass = catalog.product("TROVE_PATRON_30").unwrap();
    let admin = Cost::Admin(Actor::Admin { uid: 1, pid: 1 });
    let alice = p.alice;
    p.f.host
        .grant_product(&mut p.f.store, alice, pass, admin)
        .unwrap();
    drain(&mut p.to_alice);

    p.cast(1);
    p.think_for(2.0);
    let mine = drain(&mut p.to_alice);
    let (f8, f9, f10, f11) = bobber_fields(&mine).expect("the bobber's fields");
    assert_eq!((f10, f11), (8.0 / 3.0, 13.0 / 3.0), "a third of the Lure's");
    let cast = p.f.host.registry.cast(SessionId(1)).unwrap();
    let (t0, (bite, end)) = (cast.t0.unwrap(), cast.window.unwrap());
    let (dip, _) = libretrv_world::fishing::bite_window(0.0, f8, f9, f10, f11);
    let judged = bite.duration_since(t0).as_secs_f64();
    assert!(
        (judged - dip).abs() < 1e-3,
        "{judged} s against the client's {dip} s"
    );
    assert!(dip < 13.0 / 3.0 + 1e-3, "{dip} s");

    // The reel a tick after the dip.
    think(&mut p.f, &mut p.now, bite + libretrv_world::mobs::TICK);
    assert!(p.now < end);
    drain(&mut p.to_alice);
    p.begin(2);
    p.pole_rpc(net_event::SET_CLIENT_CASTING, Param::Uint(0));
    p.end(2);
    p.think_for(0.2);
    let mine = drain(&mut p.to_alice);
    assert!(mine.iter().any(|m| drops(m, FISH)), "caught");
}
