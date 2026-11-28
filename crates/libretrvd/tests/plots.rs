//! The hub's plots on the wire (`libretrv_world::cornerstone`): a raw client enters a hub whose
//! shared entry holds two captured plots, form-B spawns with their own 0x92, beside their lots'
//! columns, each owned by its captured plot id. trvd spawns the plots itself, free, with its own
//! ids, and gives each lot column that id; the lot the capture holds a cornerstone on comes
//! without its build. The block tool's hit on a free lot is refused, with no damage message, with
//! the hub's protection off too. A plot past the entry comes from the map-column file, as the walk
//! captured it. A claim gets the official reply, and a second player who holds the plot sees it
//! and the move to the other plot. A player's own entity shows its cornerstone slots, and a player
//! who comes later sees the cornerstone standing on its owner. The slot events are answered on the
//! own 0x96, a switch replaces the lot, and the next entry shows what they changed. A hut file an
//! admin imports into a slot rises on the slot's next claim. The entry, its columns, its plots,
//! the saved build, the slots and the hut file are made up here.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use libretrv_admin::results::{AuditEntry, CornerstoneImported, WorldProtectionReport};
use libretrv_admin::{
    AccountRef, AdminError, AuditTailParams, CornerstoneImportParams, DisplayName, Request,
    WorldName, WorldProtectionParams, WorldRef,
};
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Blob, Message, RawMessage};
use libretrv_content::kiwi::{self, Cell, ChunkCells, KiwiColumn};
use libretrv_entity::{Body, Change, EntityBuilder, EntityView, Obj, UpdateView, Val};
use libretrv_store::{AccountId, Actor, ProfileMeta, Store};
use libretrv_world::cornerstone_file::{CornerstoneFile, Fixture, LotCell};
use libretrv_world::{Block, EncodedColumn, LOT_DIMS, PlotSpec};
use libretrvd::world::net_event::{self, Param};
use libretrvd::world::tables;
use libretrvd::{CapturedColumns, MapBeyond, MapStreamSettings};
use libretrvd::{protocol, reading};
use serde_json::json;

use support::columns::{ground_column, write_shared_entry_spawns};
use support::*;

/// The ground's top layer, grass; a plot's floor is the layer above it.
const GROUND: usize = 40;
/// The sign the captured plots show.
const SIGN: &str = "deco/made_up_sign_01";
/// The captured ids of the two plots, and of the player whose cornerstone stood on the second.
const CAPTURED: [u64; 2] = [5_000_001, 5_000_002];
const CAPTURED_OWNER: u64 = 5_000_099;
/// The free lot, then the claimed one: east of the hub's protected centre.
const LOTS: [PlotSpec; 2] = [
    PlotSpec {
        origin: [96, 64],
        floor: GROUND as i32 + 1,
        facing: 1,
    },
    PlotSpec {
        origin: [96, 80],
        floor: GROUND as i32 + 1,
        facing: 3,
    },
];
/// The column the hub's spawn stands on, and a plain one beside the lots.
const SPAWN_COLUMN: [i32; 2] = [48, 64];
const PLAIN: [i32; 2] = [96, 48];
/// A block of the cornerstone the capture holds on the second lot, 2 over its floor.
const BUILT: [usize; 3] = [4, GROUND + 3, 5];

/// The column at `origin`, as captured: owned by `owner`, applied, the ground's blob with `built`
/// holding a colour block.
fn column(origin: [i32; 2], owner: Option<u64>, built: Option<[usize; 3]>) -> RawMessage {
    let mut ground = ground_column(GROUND);
    if let Some([x, y, z]) = built {
        let chunk = ground.chunks[y / kiwi::CHUNK_EDGE]
            .cells
            .get_or_insert_with(|| ChunkCells::filled(Cell::default()));
        let cell = Cell {
            kind: 24,
            data: 0x80_8080,
            light: 0,
        };
        chunk.set(ChunkCells::index(x, y % kiwi::CHUNK_EDGE, z).unwrap(), cell);
    }
    let blob = kiwi::deflate_column(&ground.encode().unwrap()).unwrap();
    protocol::encoded_column(&EncodedColumn {
        x: origin[0],
        z: origin[1],
        column: Arc::from(blob),
        owner,
        apply_owner: owner.is_some(),
    })
}

/// The official form-B spawn of the plot `id` on `lot`, with an owner's cornerstone on it when
/// `owner` names one.
fn captured_plot(id: u64, lot: PlotSpec, owner: Option<u64>) -> RawMessage {
    let mut transform = Body::new(0x2E).unwrap();
    transform.set(0, Val::Floats(lot.stand().to_vec())).unwrap();
    let info = Obj::new()
        .with(0, Val::I64(id as i64))
        .with(
            1,
            Val::Ints(vec![lot.origin[0].into(), 0, lot.origin[1].into()]),
        )
        .with(2, Val::Int(lot.floor.into()))
        .with(3, Val::Int(lot.facing.into()))
        .with(5, Val::I64(owner.map_or(0, |owner| owner as i64)));
    let mut plot = Body::new(0x92).unwrap();
    plot.set(0, Val::Obj(info)).unwrap();
    plot.set(1, Val::Int(if owner.is_some() { 1 } else { 0 }))
        .unwrap();
    let mut sign = Body::new(0x4A).unwrap();
    sign.set(0, Val::Str(SIGN.to_owned())).unwrap();
    let mut entity = EntityBuilder::new(0x4E, id as i64);
    entity.push(&transform).push(&plot).push(&sign);
    wire::WorldSpawnEntity {
        entity_id: Some(id),
        entity: entity.assemble().into(),
        ..Default::default()
    }
    .to_raw()
}

/// A hub of the entry above, its columns as captured past them.
async fn hub() -> Harness {
    hub_with(None).await
}

/// [`hub`] with its store prepared by `prepare`.
async fn hub_with(prepare: Option<Prepare>) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.jsonl");
    let columns = [
        column(SPAWN_COLUMN, None, None),
        column(LOTS[0].origin, Some(CAPTURED[0]), None),
        column(LOTS[1].origin, Some(CAPTURED[1]), Some(BUILT)),
        column(PLAIN, None, None),
    ];
    let spawns = [
        captured_plot(CAPTURED[0], LOTS[0], None),
        captured_plot(CAPTURED[1], LOTS[1], Some(CAPTURED_OWNER)),
    ];
    write_shared_entry_spawns(&path, &columns, &spawns);
    Harness::start_with(Options {
        content: Some(support::entry::built(&path)),
        map_beyond: Some(MapBeyond::Captured),
        prepare,
        ..Options::default()
    })
    .await
}

/// The entry's columns past the first, which [`enter`] read: origin, owner (field 4), whether it
/// applies (field 5) and the column.
async fn entry_columns(player: &mut Player) -> Vec<([i32; 2], Option<u64>, bool, KiwiColumn)> {
    let mut columns = Vec::new();
    for _ in 1..4 {
        let message = player.mapdata.expect(wire::WorldMapData::TYPE_ID).await;
        let owner = message
            .field(4)
            .and_then(|field| field.value.as_int())
            .map(|owner| u64::try_from(owner).unwrap());
        let applies = message.field(5).is_some();
        let blob = message.field(2).and_then(|f| f.value.as_bytes()).unwrap();
        let cells = KiwiColumn::decode(&kiwi::inflate_column(blob).unwrap()).unwrap();
        let origin = [0, 1].map(|num| {
            message
                .field(num)
                .and_then(|field| field.value.as_int())
                .map_or(0, |v| i32::try_from(v).unwrap())
        });
        columns.push((origin, owner, applies, cells));
    }
    columns
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn entering_the_hub_shows_its_plots_free_and_their_lots_owned_by_them() {
    let harness = hub().await;
    harness.allow_and_skip(900_000_000_000_701, "Visitor").await;
    let mut player = enter(&harness, 900_000_000_000_701, "visitor@example.invalid", 61).await;
    let columns = entry_columns(&mut player).await;

    // trvd's spawns of the two plots, free, each over the client's prefab where its lot puts it.
    let mut plots = Vec::new();
    while plots.len() < 2 {
        let message = player.world.next().await;
        if let Some(shown) = reading::parse_object_spawn(&message) {
            assert_eq!(shown.asset_path.as_deref(), Some(protocol::PLOT_PREFAB));
            let lot = LOTS[plots.len()];
            assert_eq!(shown.position, Some(lot.stand()));
            let spawn = wire::WorldSpawnEntity::from_raw(&message).unwrap();
            let overrides = UpdateView::parse_lenient(&spawn.entity).unwrap();
            let plot = overrides.component(protocol::PLOT_COMPONENT).unwrap();
            assert_eq!(plot.get(1, 1), Some(Val::Int(0)), "free");
            let Some(Val::Obj(info)) = plot.get(1, 0) else {
                panic!("no CornerstoneInfo");
            };
            assert_eq!(info.get(0, 0), Some(&Val::I64(shown.entity as i64)));
            let origin = vec![lot.origin[0].into(), 0, lot.origin[1].into()];
            assert_eq!(info.get(0, 1), Some(&Val::Ints(origin)));
            assert_eq!(info.get(0, 2), Some(&Val::Int(lot.floor.into())));
            assert_eq!(info.get(0, 3), Some(&Val::Int(lot.facing.into())));
            assert_eq!(info.get(0, 5), Some(&Val::I64(0)), "no owner");
            assert_eq!(info.get(0, 7), Some(&Val::List(Vec::new())), "no owners");
            let sign = overrides.component(protocol::SIGN_COMPONENT).unwrap();
            assert_eq!(sign.get(0, 0), Some(Val::Str(SIGN.to_owned())));
            assert!(!CAPTURED.contains(&shown.entity));
            plots.push(shown.entity);
        }
    }

    // Each lot's column is owned by its plot, applied; the plain column by nobody.
    let owner_of = |origin| columns.iter().find(|column| column.0 == origin).unwrap();
    for (lot, plot) in LOTS.iter().zip(&plots) {
        let (_, owner, applies, _) = owner_of(lot.origin);
        assert_eq!((*owner, *applies), (Some(*plot), true));
    }
    assert_eq!(owner_of(PLAIN).1, None);
    // The claimed lot comes without its build, an empty lot: the cornerstone base under its
    // floor, where the capture's ground was, and air over it.
    let [x, y, z] = BUILT;
    let claimed = &owner_of(LOTS[1].origin).3;
    assert_eq!(claimed.cell(x, y, z).unwrap().kind, 0);
    assert_eq!(claimed.cell(x, GROUND, z).unwrap().kind, 6);
    // So does the free lot, whatever a cornerstone left in it.
    let free = &owner_of(LOTS[0].origin).3;
    assert_eq!(free.cell(x, GROUND, z).unwrap().kind, 6);
    assert_eq!(free.cell(x, 0, z).unwrap().kind, 6);
}

/// A lot past the entry's columns, and the captured id of its plot.
const FAR: PlotSpec = PlotSpec {
    origin: [128, 64],
    floor: GROUND as i32 + 1,
    facing: 0,
};
const FAR_CAPTURED: u64 = 5_000_003;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plot_past_the_entry_comes_from_the_map_column_file() {
    // The entry holds no plot; the walk's map-column file holds the far lot and its plot.
    let dir = tempfile::tempdir().unwrap();
    let entry = dir.path().join("entry.jsonl");
    let columns = [column(SPAWN_COLUMN, None, None), column(PLAIN, None, None)];
    write_shared_entry_spawns(&entry, &columns, &[]);
    let lot = column(FAR.origin, Some(FAR_CAPTURED), None);
    let plot = captured_plot(FAR_CAPTURED, FAR, None);
    let [x, z] = FAR.origin;
    let lines = [
        r#"{"type":"meta","format":"trv-map-columns/1"}"#.to_owned(),
        format!(
            r#"{{"type":"column","x":{x},"z":{z},"bytes":"{}"}}"#,
            base64(&lot.encode().unwrap())
        ),
        format!(
            r#"{{"type":"plot","bytes":"{}"}}"#,
            base64(&plot.encode().unwrap())
        ),
        r#"{"type":"end","columns":1,"bytes":0,"plots":1}"#.to_owned(),
    ];
    let file = dir.path().join("hub.map-columns.jsonl");
    support::entry::write_lines(&file, &lines);
    let harness = Harness::start_with(Options {
        content: Some(support::entry::built(&entry)),
        map_stream: Some(MapStreamSettings { radius: 96 }),
        map_columns: Some(Arc::new(CapturedColumns::load(&file).unwrap())),
        map_beyond: Some(MapBeyond::Captured),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(900_000_000_000_706, "Walker").await;
    let mut player = enter(&harness, 900_000_000_000_706, "walker@example.invalid", 66).await;
    let actor = player.entity;
    let near = [110.5, 41.0, 70.5];
    player.world.send(&movement_update(actor, near, 1.0)).await;

    // The lot's column streams in, owned by trvd's plot, which follows.
    let owner = loop {
        let message = player.mapdata.expect(wire::WorldMapData::TYPE_ID).await;
        let at = [0, 1].map(|num| message.field(num).and_then(|f| f.value.as_int()));
        if at == [Some(x.into()), Some(z.into())] {
            break message.field(4).and_then(|field| field.value.as_int());
        }
    };
    let shown = loop {
        let message = player.world.next().await;
        if let Some(shown) = reading::parse_object_spawn(&message) {
            break shown;
        }
    };
    assert_eq!(shown.asset_path.as_deref(), Some(protocol::PLOT_PREFAB));
    assert_eq!(shown.position, Some(FAR.stand()));
    assert_eq!(owner, Some(shown.entity.into()));
    assert_ne!(shown.entity, FAR_CAPTURED);
}

/// `WORLD_NET_EVENT` `name` as the real client sends it, field 4 the handling component.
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

/// The block tool's `DamageBlocks` on `pos`, on the interaction `counter` (container 202,
/// component 69).
fn hit(actor: u64, counter: i64, pos: [i64; 3]) -> RawMessage {
    let mut payload = net_event::encode_params(&[Param::List(vec![Param::Vec3(pos)])]);
    payload.push(0x00);
    let params = [
        Param::Int64(77_001),
        Param::Text(b"DamageBlocks".to_vec().into()),
        Param::Int(69),
        Param::Int64(counter),
        Param::Text(payload.into()),
    ];
    client_event(
        actor,
        net_event::RECEIVE_ITEM_RPC_FROM_CLIENT,
        &params,
        Some(202),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_block_tool_does_not_hit_a_free_lot() {
    // The protection off releases every column's owner but not a plot's policy.
    let harness = hub().await;
    let report: WorldProtectionReport = harness
        .admin()
        .await
        .call_as(&Request::WorldProtection(WorldProtectionParams {
            world: WorldRef::Name(WorldName::new("hub").unwrap()),
            enabled: false,
        }))
        .await
        .unwrap();
    assert!(report.changed);
    harness.allow_and_skip(900_000_000_000_702, "Miner").await;
    let mut player = enter(&harness, 900_000_000_000_702, "miner@example.invalid", 62).await;
    entry_columns(&mut player).await;
    let begin = [
        Param::Int64(77_001),
        Param::Int64(1),
        Param::Text(net_event::DELETE_BLOCK_ITEM.as_bytes().to_vec().into()),
    ];
    let actor = player.entity;
    player
        .world
        .send(&client_event(
            actor,
            net_event::BEGIN_OR_QUEUE_INTERACTION,
            &begin,
            None,
        ))
        .await;

    // The free lot's base first, then the plain column's grass: only the second is hit.
    let ground = GROUND as i64;
    player.world.send(&hit(actor, 1, [97, ground, 70])).await;
    player.world.send(&hit(actor, 1, [97, ground, 50])).await;
    let message = player
        .mapdata
        .expect(wire::MapdataBlockDamage::TYPE_ID)
        .await;
    let damage = wire::MapdataBlockDamage::from_raw(&message).unwrap();
    let at = [damage.x, damage.y, damage.z].map(|v| v.unwrap_or(0));
    assert_eq!((at, damage.actor_entity_id), ([97, 40, 50], Some(actor)));
}

/// The builder, whose saved cornerstone holds two glass blocks.
const BUILDER: u64 = 900_000_000_000_703;
/// The saved build's blocks in the lot's frame (the floor at y 50): one on the floor, one 2 over
/// it; on the first lot, which faces 1, at (5, 10) of its column.
const SAVED: [[u32; 3]; 2] = [[5, 50, 5], [5, 52, 5]];
/// A glass block saved in slot 1, 1 over the floor; on the first lot at (3, 7) of its column.
const SLOT_1: [u32; 3] = [8, 51, 3];
/// Where a claimant stands: beside each plot, outside its lot.
const NEAR: [[f32; 3]; 2] = [[94.5, 41.0, 72.5], [113.5, 41.0, 88.5]];

/// [`builder_with_a_build`], its slot 2 named, selected and damageable.
fn builder_with_slots(store: &mut Store) {
    let account = builder_with_a_build(store);
    let mut cornerstones = store.cornerstones();
    cornerstones.set_name(account, 2, Some("Zq Hut")).unwrap();
    let extra = json!({ "cornerstone": { "slot": 2, "damageable": true } });
    let meta = ProfileMeta {
        active_class_id: None,
        extra: Some(extra),
    };
    store
        .profile()
        .upsert_profile_meta_local(account, &meta)
        .unwrap();
}

/// The builder allowed, with its build saved as its cornerstone's first revision; its account.
fn builder_with_a_build(store: &mut Store) -> AccountId {
    let admin = Actor::Admin { uid: 0, pid: 1 };
    let account = store
        .accounts()
        .allow(admin, &BUILDER.to_string(), Some("Builder"))
        .unwrap()
        .id;
    store.import().skip(admin, account).unwrap();
    save_glass(store, account, 0, &SAVED);
    account
}

/// [`builder_with_a_build`], with [`SLOT_1`] saved in its slot 1.
fn builder_with_two_slots(store: &mut Store) {
    let account = builder_with_a_build(store);
    save_glass(store, account, 1, &[SLOT_1]);
}

/// Saves glass on `cells` of the lot's frame as the first revision of `account`'s `slot`.
fn save_glass(store: &mut Store, account: AccountId, slot: u8, cells: &[[u32; 3]]) {
    let blocks = &tables::placeholder().blocks;
    let glass = Block::Palette(blocks.ids_of_path(tables::PLACEHOLDER_BLOCKS[2])[0]);
    // x fastest, then z, then y (libretrv_world::voxels).
    let index = |[x, y, z]: [u32; 3]| x + 16 * z + 256 * y;
    let voxels: BTreeMap<u32, Block> = cells.iter().map(|&cell| (index(cell), glass)).collect();
    let blob = libretrv_world::voxels::encode(LOT_DIMS, &voxels, blocks).unwrap();
    store
        .cornerstones()
        .save(account, slot, None, &blob, None)
        .unwrap();
}

/// The entry's columns and the two plots' spawns: their ids, in lot order.
async fn entered(player: &mut Player) -> [u64; 2] {
    entry_columns(player).await;
    let mut plots = Vec::new();
    while plots.len() < 2 {
        let message = player.world.next().await;
        if let Some(shown) = reading::parse_object_spawn(&message)
            .filter(|shown| shown.asset_path.as_deref() == Some(protocol::PLOT_PREFAB))
        {
            plots.push(shown.entity);
        }
    }
    [plots[0], plots[1]]
}

/// Moves `player` to `at` and reads up to the `Confirm`.
async fn move_to(player: &mut Player, at: [f32; 3], time: f64) {
    let actor = player.entity;
    player.world.send(&movement_update(actor, at, time)).await;
    while !named(&player.world.next().await, net_event::CONFIRM) {}
}

/// The claim of `plot`: `BeginOrQueueInteraction (plot, counter, "")`, as the real client sends it.
fn claim(actor: u64, plot: u64, counter: i64) -> RawMessage {
    let params = [
        Param::Int64(plot as i64),
        Param::Int64(counter),
        Param::Text(Vec::new().into()),
    ];
    client_event(actor, net_event::BEGIN_OR_QUEUE_INTERACTION, &params, None)
}

/// Whether `message` is the net event `name`.
fn named(message: &RawMessage, name: &str) -> bool {
    wire::WorldNetEvent::from_raw(message).is_ok_and(|event| event.event_name == name)
}

/// The next frame that opens with `name` on `conn`: that event and the `rest` messages after it.
async fn frame_from(conn: &mut Client, name: &str, rest: usize) -> Vec<RawMessage> {
    let mut first = conn.next().await;
    while !named(&first, name) {
        first = conn.next().await;
    }
    let mut frame = vec![first];
    for _ in 0..rest {
        frame.push(conn.next().await);
    }
    frame
}

/// A plot's net event on its 0x92: its name and parameters.
fn plot_event(message: &RawMessage, plot: u64) -> (String, Vec<Param>) {
    let (actor, name, params) = server_event(message);
    let event = wire::WorldNetEvent::from_raw(message).unwrap();
    assert_eq!((actor, event.event_constant), (plot, Some(73)));
    (name, params)
}

/// The entity and the run of components of a `WORLD_ENTITY_UPDATE`.
fn update(message: &RawMessage) -> (u64, Vec<u8>) {
    let entity = message.field(0).and_then(|field| field.value.as_int());
    let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
    (u64::try_from(entity.unwrap()).unwrap(), run)
}

/// The claim's frame on `lot` as one who holds it reads it: `PlayClaimEffect`, the lights on,
/// off, off, the owner's update (its lot's centre, then 0x96 with `plot` in and `gone` out) and
/// the plot's (the owner's, state 2, the sign).
fn check_claim(frame: &[RawMessage], plot: u64, lot: PlotSpec, owner: u64, gone: Option<u64>) {
    let events: Vec<(String, Vec<Param>)> =
        frame[..4].iter().map(|m| plot_event(m, plot)).collect();
    // True is 2 on the wire, false 0.
    let lights = |on| ("SetLightingEnabled".to_owned(), vec![Param::Uint(on)]);
    assert_eq!(
        events,
        [
            ("PlayClaimEffect".to_owned(), vec![]),
            lights(2),
            lights(0),
            lights(0)
        ]
    );

    let (entity, run) = update(&frame[4]);
    assert_eq!(entity, owner);
    let own = UpdateView::parse(&run).unwrap();
    assert_eq!(
        own.wires().collect::<Vec<_>>(),
        [0, protocol::CORNERSTONES_COMPONENT]
    );
    let [x, z] = lot.origin.map(i64::from);
    let floor = i64::from(lot.floor);
    let fields = own.component(0).unwrap();
    assert_eq!(fields.get(1, 0), Some(Val::Ints(vec![x + 8, floor, z + 8])));
    assert_eq!(fields.get(1, 1), Some(Val::Bool(true)));
    let held = own.component(protocol::CORNERSTONES_COMPONENT).unwrap();
    let held = held.patch(0, 0).unwrap();
    assert_eq!((held.count, held.removed), (1, gone.into_iter().collect()));
    let [(key, Change::Replace(Val::Obj(info)))] = &held.entries[..] else {
        panic!("{} entries, not one", held.entries.len());
    };
    assert_eq!(*key, plot);
    assert_eq!(info.get(0, 0), Some(&Val::I64(plot as i64)));
    assert_eq!(info.get(0, 1), Some(&Val::Ints(vec![x, 0, z])));
    assert_eq!(info.get(0, 2), Some(&Val::Int(floor)));
    assert_eq!(info.get(0, 3), Some(&Val::Int(lot.facing.into())));
    assert_eq!(info.get(0, 5), Some(&Val::I64(owner as i64)));
    assert_eq!(
        info.get(0, 7),
        Some(&Val::List(vec![Val::I64(owner as i64)]))
    );

    let (entity, run) = update(&frame[5]);
    assert_eq!(entity, plot);
    let shown = UpdateView::parse(&run).unwrap();
    let cornerstone = shown.component(protocol::PLOT_COMPONENT).unwrap();
    assert_eq!(
        cornerstone.get(1, 1),
        Some(Val::Int(2)),
        "under construction"
    );
    let Some(Val::Obj(info)) = cornerstone.get(1, 0) else {
        panic!("no owner");
    };
    assert_eq!(info.get(0, 5), Some(&Val::I64(owner as i64)));
    // f9 false: a bool, which the untyped object reads back as an integer.
    assert_eq!(info.get(0, 9), Some(&Val::Int(0)));
    let sign = shown.component(protocol::SIGN_COMPONENT).unwrap();
    assert_eq!(sign.get(0, 0), Some(Val::Str(SIGN.to_owned())));
}

/// The ready plot's tail on `conn`: `UpdateLighting (true, 0)`, the lights on and its 0x92 state
/// 1 in one frame, then `UpdateLighting (false, n)` for its 16 chunks.
async fn check_tail(conn: &mut Client, plot: u64) {
    let frame = frame_from(conn, "UpdateLighting", 2).await;
    assert_eq!(
        plot_event(&frame[0], plot).1,
        [Param::Uint(2), Param::Int(0)]
    );
    assert_eq!(plot_event(&frame[1], plot).1, [Param::Uint(2)]);
    let (entity, run) = update(&frame[2]);
    let ready = UpdateView::parse(&run).unwrap();
    let cornerstone = ready.component(protocol::PLOT_COMPONENT).unwrap();
    assert_eq!((entity, cornerstone.get(1, 1)), (plot, Some(Val::Int(1))));
    for chunk in 0..16 {
        let lit = frame_from(conn, "UpdateLighting", 0).await;
        assert_eq!(
            plot_event(&lit[0], plot).1,
            [Param::Uint(0), Param::Int(chunk)]
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_claim_gets_its_frame_then_the_build_layer_by_layer_then_ready_and_the_lights() {
    let harness = hub_with(Some(Box::new(|store: &mut Store| {
        builder_with_a_build(store);
    })))
    .await;
    let mut player = enter(&harness, BUILDER, "builder@example.invalid", 63).await;
    let plots = entered(&mut player).await;
    move_to(&mut player, NEAR[0], 1.0).await;
    player.world.send(&claim(player.entity, plots[0], 1)).await;

    // The claim's frame in the official order comes first, with nothing before it.
    let mut frame = Vec::new();
    for _ in 0..6 {
        frame.push(player.world.next().await);
    }
    check_claim(&frame, plots[0], LOTS[0], player.entity, None);

    // The build rises: the floor's layer, then two layers up (the empty one between keeps its
    // time); the lot faces 1, so the saved (5, 5) stands at (5, 10) of its column.
    let [x, z] = LOTS[0].origin;
    let floor = LOTS[0].floor;
    for dy in [0, 2] {
        let message = player
            .mapdata
            .expect(wire::MapdataBlockChange::TYPE_ID)
            .await;
        let (corner, cells) = reading::parse_block_change(&message).unwrap();
        let changed: Vec<[i32; 3]> = cells
            .iter()
            .map(|cell| i32::from(cell.cell))
            .map(|i| {
                [
                    corner[0] + i % 16,
                    corner[1] + i / 256,
                    corner[2] + i / 16 % 16,
                ]
            })
            .collect();
        assert_eq!(changed, [[x + 5, floor + dy, z + 10]]);
    }

    // Then the plot turns ready, and 17 UpdateLighting in all.
    check_tail(&mut player.world, plots[0]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_player_who_holds_the_plot_sees_the_claim_its_tail_and_the_move() {
    let harness = hub().await;
    harness.allow_and_skip(900_000_000_000_704, "Watcher").await;
    harness.allow_and_skip(900_000_000_000_705, "Owner").await;
    let mut watcher = enter(&harness, 900_000_000_000_704, "watcher@example.invalid", 64).await;
    let plots = entered(&mut watcher).await;
    let mut owner = enter(&harness, 900_000_000_000_705, "owner@example.invalid", 65).await;
    entered(&mut owner).await;
    move_to(&mut owner, NEAR[0], 1.0).await;
    owner.world.send(&claim(owner.entity, plots[0], 1)).await;

    // Both get the claim's frame and, once it is ready, its tail.
    let claimant = owner.entity;
    for player in [&mut owner, &mut watcher] {
        let frame = frame_from(&mut player.world, "PlayClaimEffect", 5).await;
        check_claim(&frame, plots[0], LOTS[0], claimant, None);
        check_tail(&mut player.world, plots[0]).await;
    }

    // A claim of the second plot from beside the first is out of reach: no answer.
    owner.world.send(&claim(owner.entity, plots[1], 2)).await;
    owner
        .world
        .send(&movement_update(owner.entity, NEAR[1], 2.0))
        .await;
    assert!(named(&owner.world.next().await, net_event::CONFIRM));

    // From beside it, the claim moves the cornerstone: the watcher sees the first plot free,
    // then the second's claim, whose 0x96 takes the first plot out and puts the second in.
    owner.world.send(&claim(owner.entity, plots[1], 3)).await;
    let freed = loop {
        let message = watcher.world.next().await;
        if message.type_id == wire::WorldEntityUpdate::TYPE_ID && update(&message).0 == plots[0] {
            break message;
        }
    };
    let run = update(&freed).1;
    let freed = UpdateView::parse(&run).unwrap();
    let cornerstone = freed.component(protocol::PLOT_COMPONENT).unwrap();
    assert_eq!(cornerstone.get(1, 1), Some(Val::Int(0)), "free");
    let Some(Val::Obj(info)) = cornerstone.get(1, 0) else {
        panic!("no owner fields");
    };
    assert_eq!(info.get(0, 5), Some(&Val::I64(0)));
    let frame = frame_from(&mut watcher.world, "PlayClaimEffect", 5).await;
    check_claim(&frame, plots[1], LOTS[1], owner.entity, Some(plots[0]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_own_entity_shows_the_slots_and_a_newcomer_the_cornerstone_on_its_owner() {
    let harness = hub_with(Some(Box::new(builder_with_slots))).await;
    let mut builder = enter(&harness, BUILDER, "builder@example.invalid", 67).await;

    // Its own 0x96: no cornerstone standing yet, its 4 slots by number with the one name and the
    // default's key, slot 2 selected, all 4 enabled, switching allowed, damageable.
    let blob = builder.loaded.field(2).unwrap().value.as_bytes().unwrap();
    let own = EntityView::parse(blob).unwrap();
    let held = own.component(protocol::CORNERSTONES_COMPONENT).unwrap();
    assert_eq!(held.get(0, 0), Some(Val::Map(Vec::new())));
    let Some(Val::Map(slots)) = held.get(0, 1) else {
        panic!("no slots");
    };
    let names: Vec<(u64, Option<&Val>, Option<&Val>)> = slots
        .iter()
        .map(|(slot, storage)| match storage {
            Val::Obj(storage) => (*slot, storage.get(0, 0), storage.get(0, 5)),
            _ => panic!("slot {slot} is no object"),
        })
        .collect();
    let named = Val::Str("Zq Hut".to_owned());
    let default = Val::Str(protocol::DEFAULT_SLOT_NAME.to_owned());
    let slot = [0, 1, 2, 3].map(Val::I64);
    assert_eq!(
        names,
        [
            (0, Some(&slot[0]), Some(&default)),
            (1, Some(&slot[1]), Some(&default)),
            (2, Some(&slot[2]), Some(&named)),
            (3, Some(&slot[3]), Some(&default))
        ]
    );
    assert_eq!(held.get(0, 2), Some(Val::Int(2)));
    assert_eq!(held.get(0, 3), Some(Val::List(vec![Val::Int(1); 4])));
    assert_eq!(held.get(0, 4), Some(Val::Bool(true)));
    assert_eq!(held.get(0, 5), Some(Val::Bool(true)));

    // It claims the first plot; a player who comes later gets it with that cornerstone in its
    // 0x96, and none of its slots.
    let plots = entered(&mut builder).await;
    move_to(&mut builder, NEAR[0], 1.0).await;
    builder
        .world
        .send(&claim(builder.entity, plots[0], 1))
        .await;
    frame_from(&mut builder.world, "PlayClaimEffect", 5).await;
    harness
        .allow_and_skip(900_000_000_000_707, "Newcomer")
        .await;
    let mut newcomer = enter(
        &harness,
        900_000_000_000_707,
        "newcomer@example.invalid",
        68,
    )
    .await;
    let full = newcomer
        .world
        .expect(wire::WorldPlayerFullData::TYPE_ID)
        .await;
    let blob =
        reading::read_zlib_unfinished(full.field(1).unwrap().value.as_bytes().unwrap()).unwrap();
    let seen = EntityView::parse_lenient(&blob).unwrap();
    let held = seen.component(protocol::CORNERSTONES_COMPONENT).unwrap();
    let Some(Val::Map(placed)) = held.get(0, 0) else {
        panic!("no cornerstones");
    };
    let [(key, Val::Obj(info))] = &placed[..] else {
        panic!("{} cornerstones, not one", placed.len());
    };
    let [x, z] = LOTS[0].origin.map(i64::from);
    assert_eq!(*key, plots[0]);
    assert_eq!(info.get(0, 1), Some(&Val::Ints(vec![x, 0, z])));
    assert_eq!(info.get(0, 3), Some(&Val::Int(LOTS[0].facing.into())));
    assert_eq!(info.get(0, 5), Some(&Val::I64(builder.entity as i64)));
    assert_eq!((held.get(0, 1), held.get(0, 2)), (None, None), "owner only");
}

/// The cells of the next `MAPDATA_BLOCK_CHANGE` on `mapdata`, each with its kind.
async fn next_change(mapdata: &mut Client) -> Vec<([i32; 3], u16)> {
    let message = mapdata.expect(wire::MapdataBlockChange::TYPE_ID).await;
    let ([x, y, z], cells) = reading::parse_block_change(&message).unwrap();
    let at = |i: i32| [x + i % 16, y + i / 256, z + i / 16 % 16];
    let cells = cells
        .iter()
        .map(|cell| (at(i32::from(cell.cell)), cell.kind));
    cells.collect()
}

/// The run of the next `WORLD_ENTITY_UPDATE` of `entity` on `conn` whose `component` passes
/// `wanted`.
async fn update_where(
    conn: &mut Client,
    entity: u64,
    component: u64,
    wanted: impl Fn(&libretrv_entity::ComponentView<'_>) -> bool,
) -> Vec<u8> {
    loop {
        let message = conn.next().await;
        if message.type_id != wire::WorldEntityUpdate::TYPE_ID || update(&message).0 != entity {
            continue;
        }
        let run = update(&message).1;
        let shown = UpdateView::parse(&run).unwrap();
        if shown.component(component).is_some_and(&wanted) {
            return run;
        }
    }
}

/// The 0x96 an update's `run` carries.
fn held_of(run: &[u8]) -> libretrv_entity::ComponentView<'_> {
    let shown = UpdateView::parse(run).unwrap();
    let held = shown.component(protocol::CORNERSTONES_COMPONENT);
    held.cloned().unwrap()
}

/// The run of the next answer to a slot event on `conn`: an update of `owner`'s 0x96 that leaves
/// its cornerstones (f0) alone.
async fn answer(conn: &mut Client, owner: u64) -> Vec<u8> {
    let slots = protocol::CORNERSTONES_COMPONENT;
    update_where(conn, owner, slots, |held| held.patch(0, 0).is_none()).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_slot_events_are_answered_a_switch_replaces_the_lot_and_the_next_entry_shows_them() {
    let harness = hub_with(Some(Box::new(builder_with_two_slots))).await;
    let mut builder = enter(&harness, BUILDER, "builder@example.invalid", 69).await;
    let plots = entered(&mut builder).await;
    move_to(&mut builder, NEAR[0], 1.0).await;
    let actor = builder.entity;
    builder.world.send(&claim(actor, plots[0], 1)).await;
    // Slot 0's two glass blocks rise, on the lot's floor and 2 over it.
    let [x, z] = LOTS[0].origin;
    let floor = LOTS[0].floor;
    let glass = [[x + 5, floor, z + 10], [x + 5, floor + 2, z + 10]];
    for cell in glass {
        let [(at, _)] = next_change(&mut builder.mapdata).await[..] else {
            panic!("not one cell");
        };
        assert_eq!(at, cell);
    }
    let event = |name, params: &[Param]| client_event(actor, name, params, None);

    // Slot 1 renamed: its entry in f1 takes the name, of the 4.
    let den = Param::Text(b"Zq Den".to_vec().into());
    let rename = event("SetCornerstoneName", &[Param::Int(1), den]);
    builder.world.send(&rename).await;
    let run = answer(&mut builder.world, actor).await;
    let named = held_of(&run).patch(0, 1).unwrap();
    let [(1, Change::Update(Val::Obj(storage)))] = &named.entries[..] else {
        panic!("not slot 1's name");
    };
    assert_eq!(named.count, 4);
    assert_eq!(storage.get(0, 5), Some(&Val::Str("Zq Den".to_owned())));

    // Damageable: the builder's 0x96 entry of the plot and the plot's 0x92 take f9, then f5.
    builder
        .world
        .send(&event("SetCanDamage", &[Param::Uint(2)]))
        .await;
    let cornerstones = protocol::CORNERSTONES_COMPONENT;
    let run = update_where(&mut builder.world, actor, cornerstones, |held| {
        held.patch(0, 0).is_some()
    })
    .await;
    let entry = held_of(&run).patch(0, 0).unwrap();
    let [(key, Change::Update(Val::Obj(info)))] = &entry.entries[..] else {
        panic!("not the plot's entry");
    };
    assert_eq!((*key, info.get(0, 9)), (plots[0], Some(&Val::Bool(true))));
    let run = update_where(
        &mut builder.world,
        plots[0],
        protocol::PLOT_COMPONENT,
        |_| true,
    )
    .await;
    let shown = UpdateView::parse(&run).unwrap();
    let Some(Val::Obj(info)) = shown.component(protocol::PLOT_COMPONENT).unwrap().get(1, 0) else {
        panic!("no CornerstoneInfo");
    };
    assert_eq!(info.get(0, 9), Some(&Val::Int(1)));
    let run = answer(&mut builder.world, actor).await;
    assert_eq!(held_of(&run).get(0, 5), Some(Val::Bool(true)));

    // Slot 1 chosen: the glass goes, the plot is claimed again, f2 and f4 answer, and slot 1's
    // glass rises.
    builder
        .world
        .send(&event("SetCurrentSlot", &[Param::Uint(1)]))
        .await;
    assert_eq!(
        next_change(&mut builder.mapdata).await,
        glass.map(|cell| (cell, 0))
    );
    frame_from(&mut builder.world, "PlayClaimEffect", 5).await;
    let run = answer(&mut builder.world, actor).await;
    let held = held_of(&run);
    assert_eq!(
        (held.get(0, 2), held.get(0, 4)),
        (Some(Val::Int(1)), Some(Val::Bool(true)))
    );
    let [(at, kind)] = next_change(&mut builder.mapdata).await[..] else {
        panic!("not one cell");
    };
    assert_eq!((at, kind != 0), ([x + 3, floor + 1, z + 7], true));

    // Slot 0 cleared: its entry back to the default's name.
    builder
        .world
        .send(&event("ClearCornerstone", &[Param::Int(0)]))
        .await;
    let run = answer(&mut builder.world, actor).await;
    let cleared = held_of(&run).patch(0, 1).unwrap();
    let [(0, Change::Replace(Val::Obj(storage)))] = &cleared.entries[..] else {
        panic!("not slot 0 reset");
    };
    let default = Val::Str(protocol::DEFAULT_SLOT_NAME.to_owned());
    assert_eq!(storage.get(0, 5), Some(&default));

    // The next entry: slot 1 named and selected, and damageable.
    drop(builder);
    harness.wait_for_sessions(0).await;
    let again = enter(&harness, BUILDER, "builder@example.invalid", 70).await;
    let blob = again.loaded.field(2).unwrap().value.as_bytes().unwrap();
    let own = EntityView::parse(blob).unwrap();
    let held = own.component(protocol::CORNERSTONES_COMPONENT).unwrap();
    let Some(Val::Map(slots)) = held.get(0, 1) else {
        panic!("no slots");
    };
    let names: Vec<Option<&Val>> = slots
        .iter()
        .map(|(_, storage)| match storage {
            Val::Obj(storage) => storage.get(0, 5),
            _ => panic!("a slot is no object"),
        })
        .collect();
    let den = Val::Str("Zq Den".to_owned());
    let default = Val::Str(protocol::DEFAULT_SLOT_NAME.to_owned());
    assert_eq!(
        names,
        [Some(&default), Some(&den), Some(&default), Some(&default)]
    );
    assert_eq!(
        (held.get(0, 2), held.get(0, 5)),
        (Some(Val::Int(1)), Some(Val::Bool(true)))
    );
}

/// The text of a hut file in the lot's frame: glass on the floor at (2, 3), a block of kind 21,
/// which has no blocks of its own, over it, air for the grass under the floor at (9, 9), and the
/// placeholder station on the floor at (6, 6), turned 1, without its item; with `unknown`, a
/// station no item places.
fn hut_file(unknown: bool) -> String {
    let cell = |cell, kind, data| LotCell { cell, kind, data };
    let station = match unknown {
        true => "placeable/crafting/zq_unknown_interactive",
        false => tables::PLACEHOLDER_OBJECTS[0].1,
    };
    let file = CornerstoneFile {
        about: serde_json::Map::new(),
        cells: vec![
            cell([2, 50, 3], 18, 3 << 24 | 0x2d_3b92),
            cell([2, 51, 3], 21, 0x12_3456),
            cell([9, 49, 9], 0, 0),
            cell([6, 50, 6], 0, 0),
        ],
        fixtures: vec![Fixture {
            path: station.to_owned(),
            cell: [6, 50, 6],
            turn: 1,
            item: None,
        }],
    };
    let mut written = Vec::new();
    file.write(&mut written).unwrap();
    String::from_utf8(written).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_imported_hut_rises_on_its_slots_next_claim_and_is_refused_while_it_stands() {
    let harness = hub_with(Some(Box::new(|store: &mut Store| {
        builder_with_a_build(store);
    })))
    .await;
    let import = |text, slot| {
        Request::CornerstoneImport(CornerstoneImportParams {
            account: AccountRef::Name(DisplayName::new("Builder").unwrap()),
            name: "hut.jsonl".to_owned(),
            text,
            slot,
        })
    };
    let mut admin = harness.admin().await;

    // A station no item places is refused.
    let unknown = admin.call(&import(hut_file(true), None)).await;
    let refused = unknown.unwrap_err().rpc().unwrap().clone();
    assert!(refused.message.contains("no item places"), "{refused}");

    // The hut goes into the selected slot, 0, as its revision 2, audited: four cells, the one of
    // kind 21 a stand-in, colours off by 236 at most among the test's few blocks, and the
    // station, its item found in the install.
    let hut = hut_file(false);
    let imported: CornerstoneImported = admin.call_as(&import(hut.clone(), None)).await.unwrap();
    let counts = (imported.cells, imported.stand_ins, imported.items_found);
    assert_eq!(
        (imported.slot, imported.revision, counts),
        (0, 2, (4, 1, 1))
    );
    assert_eq!(imported.farthest_colour, 236);
    let tail = AuditTailParams {
        n: 1,
        action_prefix: None,
    };
    let audit: Vec<AuditEntry> = admin
        .call_as(&Request::AuditTail(tail.clone()))
        .await
        .unwrap();
    assert_eq!(audit[0].action, "cornerstone.import");
    assert_eq!(
        audit[0].note.as_deref(),
        Some("slot 0, revision 2; from hut.jsonl")
    );

    // The next claim stands the station on the floor at (6, 9) of the first lot's column, which
    // faces 1, and raises the hut: the glass and the grass under it gone, then the stand-in, a
    // colour block. The build saved before it shows nowhere.
    let mut player = enter(&harness, BUILDER, "builder@example.invalid", 71).await;
    let plots = entered(&mut player).await;
    move_to(&mut player, NEAR[0], 1.0).await;
    player.world.send(&claim(player.entity, plots[0], 1)).await;
    let [x, z] = LOTS[0].origin;
    let floor = LOTS[0].floor;
    let station = loop {
        let message = player.world.next().await;
        if let Some(shown) = reading::parse_object_spawn(&message)
            .filter(|shown| shown.asset_path.as_deref() == Some(tables::PLACEHOLDER_OBJECTS[0].1))
        {
            break shown;
        }
    };
    let on_floor = protocol::placed_object_position([x + 6, floor, z + 9]);
    assert_eq!(station.position, Some(on_floor));
    let mut first = next_change(&mut player.mapdata).await;
    first.sort_unstable();
    let glass = ([x + 3, floor, z + 13], 18);
    assert_eq!(first, [glass, ([x + 9, floor - 1, z + 6], 0)]);
    let second = next_change(&mut player.mapdata).await;
    assert_eq!(second, [([x + 3, floor + 1, z + 13], 24)]);

    // While it stands, the slot takes no import; slot 1 does, as the account's revision 3.
    let standing = admin.call(&import(hut.clone(), None)).await.unwrap_err();
    let refused = standing.rpc().unwrap();
    assert_eq!(refused.code, AdminError::INVALID_STATE);
    assert!(refused.message.contains("pick it up first"), "{refused}");
    let other: CornerstoneImported = admin.call_as(&import(hut, Some(1))).await.unwrap();
    assert_eq!((other.slot, other.revision), (1, 3));
    let audit: Vec<AuditEntry> = admin.call_as(&Request::AuditTail(tail)).await.unwrap();
    assert_eq!(
        audit[0].note.as_deref(),
        Some("slot 1, revision 3; from hut.jsonl")
    );
}
