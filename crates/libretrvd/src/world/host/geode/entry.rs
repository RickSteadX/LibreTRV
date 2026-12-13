//! A cave world's entry (G1; entry.md §2-7, gap-2-6), every value from data/geode/world.yaml:
//!
//! - `WORLD_DATA` of [`definition`]: f1 19, f4 the seed, f13 true, f14 0, f15 the respawn point,
//!   f25 0, f28 the empty rating record written whole; the scenario `First Scenario` with the
//!   cave's one zone (its f7, `$Cave_X` again, left out: the schema's zone has no f7); f9 the
//!   clock, stamped as the entry goes out (noon, day 0, for a made cave);
//! - the geode hub's `WORLD_ZONE_STATE`, notices, permission state, privilege and its 26
//!   services in its order, three replaced ([`entry`]): respawn_controller
//!   (`respawn_geode`, 0x18E {f0 2, f3 the respawn point}), LinkedPortalService (0x29C cleared)
//!   and portalservice (0xAC cleared); CommunityLeaderboardService's 0x804 empty in a made cave
//!   ([`Form::Fresh`]) and filled from world 30.6 s on ([`fill_steps`]), the geode hub's in a
//!   joined one;
//! - Pell (`npc/pebble_pell`, entity 41, cell (16, 208, 32)) the one spawn before `WORLD_READY`,
//!   at y 217.0 in a made cave and 217.001007 in a joined one; sent in the prefab form, the
//!   client building it from its own prefab (ours: the official 2447 B snapshot is not built);
//! - the map manifest: the first 64 cells of the official square spiral around the arrival's
//!   column ([`manifest`]);
//! - in the frame after `WORLD_LOCAL_PLAYER_LOADED`, the own update 0x36 {f1 true}, with 0x2F0
//!   {f0 the made worlds, f1 {f2 0.21-0.24 s before, f3 the level}} for the player the cave was
//!   made for ([`touch`]).

use std::time::Duration;

use libretrv_codec::RawMessage;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_content::binfab::{self, Element, Field, Object, Value};
use libretrv_content::varint::zigzag;
use libretrv_entity::{Body, Delta, EntityView, ObjectBuilder, UpdateBuilder, Val};
use libretrv_store::{Store, WorldId};
use libretrv_world::geode::visits::{CaveRow, WorldData};
use tracing::error;

use super::super::{Delivery, HostedWorld, WorldHost};
use crate::protocol::{self, WORLD_DEFINITION_CLASS};
use crate::world::content::HubEntry;

/// Why a body here is never refused: its fields are the schema's, of their types.
const IN_SCHEMA: &str = "the cave entry's fields are in the component schema, of their types";

/// The world definition's field of the rating record (FACT, gap-1-12 §2.1).
const RECORD_FIELD: u64 = 28;

/// The scenario services' paths, their 0x0 f0 before the service's own name (OBSERVED).
const SERVICES_PATH: &str = "/kiwi/bin/server_data/scenario/services/";

/// The service holding the respawn rule (OBSERVED).
const RESPAWN_SERVICE: &str = "respawn_controller";

/// The respawn rule's component (FACT, index 199).
const RESPAWN_RULE: u64 = 0x18E;

/// LinkedPortalService's component (OBSERVED).
const LINKED_PORTALS: u64 = 0x29C;

/// CommunityLeaderboardService's component (FACT, index 1026).
const LEADERBOARD: u64 = 0x804;

/// The respawn gate, own 0x36 (FACT, index 27).
const RESPAWN_GATE: u64 = 0x36;

/// The world-creation throttle and made-worlds list, own 0x2F0 (FACT, index 376).
const THROTTLE: u64 = 0x2F0;

/// The service entity's 0x0 f2 (OBSERVED, every service's 2).
const SERVICE_F2: i64 = 2;

/// The geode hub's leaderboard service by name (OBSERVED).
const LEADERBOARD_SERVICE: &str = "CommunityLeaderboardService";

/// The entry's form: a made cave's, or a joined one's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// The cave was made for this entry: 0x804 empty, Pell at y 217.0.
    Fresh,
    /// The cave stood before: 0x804 the geode hub's, Pell settled.
    Joined,
}

/// The data file's.
pub(crate) fn data() -> &'static WorldData {
    WorldData::builtin()
}

/// The arrival's column origin: the column a made cave's first player stands in.
pub(crate) fn arrival_column() -> [i32; 2] {
    let [x, _, z] = data().arrival.fresh.at;
    libretrv_world::column_origin(x.floor() as i32, z.floor() as i32)
}

/// The map manifest's column origins: the first `map.manifest_cells` of the official square
/// spiral around the arrival's column (OBSERVED, the six entries).
pub(crate) fn manifest() -> Vec<[i32; 2]> {
    let [cx, cz] = arrival_column();
    let offsets = libretrv_world::stream::spiral_offsets(192);
    (offsets.into_iter())
        .take(data().map.manifest_cells)
        .map(|[dx, dz]| [cx + 16 * dx, cz + 16 * dz])
        .collect()
}

/// A binfab field.
fn field(number: u64, value: Value<'_>) -> Field<'_> {
    Field { number, value }
}

/// WORLD_DATA f28 of a cave: the empty rating record, its eleven fields written whole
/// (entry.md §3.1), f1 an empty vector and f3 an empty bigmap in the official forms.
fn record(data: &WorldData) -> Vec<u8> {
    let row = &data.world_data.record;
    let int = |n: u64, v: i64| field(n, Value::Varint(zigzag(v)));
    let int64 = |n: u64, v: i64| field(n, Value::Fixed64(v.cast_unsigned()));
    let record = Object {
        fields: vec![
            field(0, Value::Fixed32(row.f0.to_bits())),
            field(
                1,
                Value::Vector {
                    items: Vec::new(),
                    element: Element::Composite(2),
                    header_extra: 0,
                },
            ),
            int(2, row.f2),
            field(
                3,
                Value::IntMap {
                    entries: Vec::new(),
                    element: Element::Composite(2),
                    header_extra: [0, 0],
                },
            ),
            field(4, Value::Fixed32(row.f4.to_bits())),
            int64(5, row.f5),
            int64(6, row.f6),
            int64(7, row.f7),
            int64(8, row.f8),
            int64(9, row.f9),
            int(10, row.f10),
        ],
    };
    binfab::encode_sections(&[record])
}

/// The scenario, definition f8 (entry.md §3.2), of cave `row`.
fn scenario(data: &WorldData, row: &CaveRow) -> Val {
    let scenario_row = &data.scenario;
    let strings = |list: &[String]| Val::List(list.iter().cloned().map(Val::Str).collect());
    let mut service = ObjectBuilder::new("ScenarioService").expect(IN_SCHEMA);
    service
        .set(0, Val::Str(RESPAWN_SERVICE.to_owned()))
        .and_then(|service| {
            service.set(
                1,
                Val::Str(format!("{SERVICES_PATH}{}", scenario_row.respawn)),
            )
        })
        .expect(IN_SCHEMA);
    let mut scenario = ObjectBuilder::new("Scenario").expect(IN_SCHEMA);
    let fields = [
        (0, Val::Str(scenario_row.name.clone())),
        (1, strings(&scenario_row.loot)),
        (2, Val::List(vec![zone(data, row)])),
        (3, Val::Bool(scenario_row.f3)),
        (5, Val::Floats(scenario_row.hex.to_vec())),
        (6, Val::List(vec![service.into_val()])),
        (7, Val::Floats(scenario_row.f7.to_vec())),
        (9, Val::Int(scenario_row.f9)),
        (10, Val::Int(data.wire.world_type)),
        (12, Val::F32(scenario_row.f12)),
        (19, Val::Str(row.title.clone())),
        (22, Val::Int(scenario_row.f22)),
        (23, Val::Bool(scenario_row.f23)),
        (24, strings(&scenario_row.tiers)),
        (26, Val::Floats(scenario_row.f26.to_vec())),
        (27, Val::Floats(scenario_row.f27.to_vec())),
    ];
    for (num, value) in fields {
        scenario.set(num, value).expect(IN_SCHEMA);
    }
    scenario.into_val()
}

/// The scenario's one zone (entry.md §3.2.1), of cave `row`.
fn zone(data: &WorldData, row: &CaveRow) -> Val {
    let shared = &data.zone;
    let strings = |list: &[String]| Val::List(list.iter().cloned().map(Val::Str).collect());
    let mut zone = ObjectBuilder::new("ScenarioObjective").expect(IN_SCHEMA);
    let fields = [
        (0, Val::Str(row.title.clone())),
        (1, Val::Str(row.biome.clone())),
        (3, Val::Ints(shared.f3.to_vec())),
        (4, Val::Int(shared.f4)),
        (5, Val::Str(row.music.clone())),
        (6, Val::Str(row.lighting.clone())),
        (9, strings(&row.layers)),
        (10, strings(&shared.loot)),
        (11, Val::Color(shared.colour)),
        (13, Val::Int(shared.sprite)),
        (14, Val::Bool(shared.on_map)),
        (15, Val::Str(row.fx.clone())),
        (18, Val::Str(shared.clouds.clone())),
        (19, Val::Int(shared.f19)),
        (22, Val::Int(shared.f22)),
        (24, Val::Str(row.adventure.clone())),
    ];
    for (num, value) in fields {
        zone.set(num, value).expect(IN_SCHEMA);
    }
    zone.into_val()
}

/// The world definition of cave `letter`'s world `id` on the wire, of `seed`, WORLD_DATA f1
/// (entry.md §3.1); `None` for a letter the data has no row of. The clock (f9) is the entry's
/// to stamp as it goes out.
pub(crate) fn definition(id: i64, seed: u32, letter: char) -> Option<Vec<u8>> {
    let data = data();
    let row = data.cave(letter)?;
    let own = &data.world_data;
    let mut world = ObjectBuilder::new(WORLD_DEFINITION_CLASS).expect(IN_SCHEMA);
    let fields = [
        (0, Val::I64(id)),
        (1, Val::Int(own.f1)),
        (4, Val::Int(i64::from(seed.cast_signed()))),
        (8, scenario(data, row)),
        (13, Val::Bool(own.f13)),
        (14, Val::Int(own.f14)),
        (
            15,
            Val::Ints(data.respawn_point.iter().copied().map(i64::from).collect()),
        ),
        (25, Val::Int(own.f25)),
    ];
    for (num, value) in fields {
        world.set(num, value).expect(IN_SCHEMA);
    }
    let encoded = world.encode();
    let mut doc = binfab::parse_sections(&encoded);
    let record = record(data);
    let record = binfab::parse_sections(&record);
    if let (Some(section), Some(record)) = (doc.sections.first_mut(), record.sections.first()) {
        section.fields.push(Field {
            number: RECORD_FIELD,
            value: Value::Object(record.clone()),
        });
    }
    Some(binfab::encode_document(&doc))
}

/// respawn_controller's 0x0 in a cave: {f0 the services' path and `respawn_geode`, f2 2}.
fn respawn_own(data: &WorldData) -> Vec<u8> {
    let path = format!("{SERVICES_PATH}{}", data.scenario.respawn);
    let own = Object {
        fields: vec![
            field(0, Value::Bytes(path.as_bytes())),
            field(2, Value::Varint(zigzag(SERVICE_F2))),
        ],
    };
    binfab::encode_sections(&[own])
}

/// respawn_controller's 0x18E in a cave: {f0 the rule, f3 the respawn point as floats}.
fn respawn_rule(data: &WorldData) -> Vec<u8> {
    let point = data.respawn_point.map(|v| v as f32);
    let mut body = Body::new(RESPAWN_RULE).expect(IN_SCHEMA);
    body.set(0, Val::Int(data.services.respawn_rule))
        .and_then(|body| body.set(3, Val::Floats(point.to_vec())))
        .expect(IN_SCHEMA);
    body.encode()
}

/// LinkedPortalService's 0x29C in a cave: f0 a cleared map.
fn linked_cleared() -> Vec<u8> {
    let map = Value::Map {
        entries: Vec::new(),
        element: Element::Composite(2),
        header_extra: 0,
    };
    binfab::encode_sections(&[Object {
        fields: vec![field(0, map)],
    }])
}

/// The leaderboard service's 0x804 as the geode hub's entry holds it.
struct HubLeaderboard {
    /// The service's entity id.
    id: u64,
    /// The body's fields, read.
    fields: Vec<(u64, Val)>,
    /// The body as captured.
    body: Vec<u8>,
}

/// The geode hub's leaderboard ([`HubLeaderboard`]); `None` when its entry holds none.
fn hub_leaderboard(base: &HubEntry) -> Option<HubLeaderboard> {
    let service = base
        .services()
        .find(|service| service.name.as_deref() == Some(LEADERBOARD_SERVICE))?;
    let view = EntityView::parse_lenient(&service.entity).ok()?;
    let body = view.component(LEADERBOARD)?;
    let fields = (body.fields(0).into_iter())
        .filter_map(|num| Some((num, body.get(0, num)?)))
        .collect();
    Some(HubLeaderboard {
        id: service.id,
        fields,
        body: body.body().to_vec(),
    })
}

/// 0x804 of a made cave: the geode hub's `body` with f1 and f3 empty and f2 false, f0 as captured
/// (OBSERVED: f1 [], f2 false, f3 []; the rest byte for byte the hub's). Edited in its binfab
/// tree, not rebuilt through the schema: the hub's f0 holds lists where the schema's classes name
/// objects, so a typed rebuild refuses it.
fn leaderboard_fresh(body: &[u8]) -> Option<Vec<u8>> {
    let mut doc = binfab::parse_sections(body);
    if !doc.is_complete() {
        return None;
    }
    for field in &mut doc.sections.first_mut()?.fields {
        match (field.number, &mut field.value) {
            (1 | 3, Value::Vector { items, .. }) => items.clear(),
            (2, value) => *value = Value::Varint(zigzag(0)),
            _ => {}
        }
    }
    Some(binfab::encode_document(&doc))
}

/// The entry of cave `letter`'s world `id` on the wire, of `seed`, made from `base`, the geode
/// hub's entry (module docs), in `form`; `None` for a letter the data has no row of.
pub(crate) fn entry(
    base: &HubEntry,
    id: i64,
    seed: u32,
    letter: char,
    form: Form,
) -> Option<HubEntry> {
    let data = data();
    let row = data.cave(letter)?;
    let descriptor = wire::WorldData {
        world_id: Some(id),
        world: definition(id, seed, letter)?.into(),
        ..Default::default()
    };
    let services = &data.services;
    let mut entry = base
        .adventure(descriptor, &manifest())
        .with_service_component(RESPAWN_SERVICE, 0, &respawn_own(data))
        .with_service_component(RESPAWN_SERVICE, RESPAWN_RULE, &respawn_rule(data))
        .with_service_component(&services.linked_portals, LINKED_PORTALS, &linked_cleared())
        .with_service_component(
            &services.portals,
            crate::protocol::delves::station::PORTALS,
            &crate::protocol::delves::station::portals_entry(&[]),
        );
    if form == Form::Fresh {
        match hub_leaderboard(base).and_then(|board| leaderboard_fresh(&board.body)) {
            Some(empty) => {
                entry = entry.with_service_component(LEADERBOARD_SERVICE, LEADERBOARD, &empty);
            }
            None => error!("the geode hub's entry holds no leaderboard; a made cave shows its own"),
        }
    }
    let pell = &data.pell;
    let y = match form {
        Form::Fresh => pell.at[1],
        Form::Joined => pell.settled_y,
    };
    let at = [pell.at[0], y, row.pell_z];
    let overrides = protocol::transform_component(at, None, None);
    let spawn = protocol::object_spawn(pell.id, &pell.prefab, overrides, at);
    Some(entry.with_first_spawn(&spawn))
}

/// The own update of the frame after `WORLD_LOCAL_PLAYER_LOADED` in a cave: 0x36 {f1 true}, and
/// for the player the cave was made for 0x2F0 {f0 `made`, the made worlds on the wire, f1 {f2
/// `at`, a FILETIME, f3 `level`}} (gap-2-6 §11 step 5).
pub(crate) fn touch(own: u64, made: Option<(&[i64], i64, f32)>) -> RawMessage {
    let mut gate = Delta::new(RESPAWN_GATE).expect(IN_SCHEMA);
    gate.set(1, Val::Bool(true)).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&gate);
    if let Some((worlds, at, level)) = made {
        let mut delta = Delta::new(THROTTLE).expect(IN_SCHEMA);
        let bucket = libretrv_entity::Obj::new()
            .with(2, Val::I64(at))
            .with(3, Val::F32(level));
        delta
            .set(0, Val::List(worlds.iter().copied().map(Val::I64).collect()))
            .and_then(|delta| delta.set(1, Val::Obj(bucket)))
            .expect(IN_SCHEMA);
        run.push_delta(&delta);
    }
    protocol::entity_update(own, &[run.bytes()])
}

/// The hub's own 0x2F0 at a cave portal's begin: f1 {f2 `at`, a FILETIME, f3 `level` when it
/// changed} (hub-flow §3).
pub(crate) fn settled(own: u64, at: i64, level: Option<f32>) -> RawMessage {
    let mut bucket = libretrv_entity::Obj::new().with(2, Val::I64(at));
    if let Some(level) = level {
        bucket = bucket.with(3, Val::F32(level));
    }
    let mut delta = Delta::new(THROTTLE).expect(IN_SCHEMA);
    delta.set(1, Val::Obj(bucket)).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&delta);
    protocol::entity_update(own, &[run.bytes()])
}

/// The made cave's leaderboard fill on the service's entity (gap-2-6 §5): f1 reset to its first
/// vote, then its others `ranks_after_ms` later, then {f2 true, f3 reset to all} `open_after_ms`
/// after those; each step with its delay after the one before. Empty when `base` holds no
/// leaderboard.
pub(crate) fn fill_steps(base: &HubEntry, roll: u64) -> Vec<(Duration, RawMessage)> {
    let data = data();
    let Some(HubLeaderboard {
        id: entity, fields, ..
    }) = hub_leaderboard(base)
    else {
        return Vec::new();
    };
    let list = |num: u64| match fields.iter().find(|(n, _)| *n == num) {
        Some((_, Val::List(items))) => items.clone(),
        _ => Vec::new(),
    };
    let (votes, valid) = (list(1), list(3));
    let entity = data.leaderboard.entity.max(entity);
    let update = |delta: &Delta| {
        let mut run = UpdateBuilder::new();
        run.push_delta(delta);
        protocol::entity_update(entity, &[run.bytes()])
    };
    let mut steps = Vec::new();
    let mut first = Delta::new(LEADERBOARD).expect(IN_SCHEMA);
    first
        .set(1, Val::List(votes.iter().take(1).cloned().collect()))
        .expect(IN_SCHEMA);
    steps.push((Duration::ZERO, update(&first)));
    if votes.len() > 1 {
        let mut ranks = Delta::new(LEADERBOARD).expect(IN_SCHEMA);
        let count = votes.len() as u64;
        for (index, vote) in votes.iter().enumerate().skip(1) {
            let set = ranks.set_index(1, count, index as u64, vote.clone());
            if set.is_err() {
                return Vec::new();
            }
        }
        let after = libretrv_world::geode::visits::within(data.leaderboard.ranks_after_ms, roll);
        steps.push((Duration::from_millis(after), update(&ranks)));
    }
    let mut open = Delta::new(LEADERBOARD).expect(IN_SCHEMA);
    open.set(2, Val::Bool(true))
        .and_then(|open| open.set(3, Val::List(valid)))
        .expect(IN_SCHEMA);
    let after = libretrv_world::geode::visits::within(data.leaderboard.open_after_ms, roll >> 16);
    steps.push((Duration::from_millis(after), update(&open)));
    steps
}

/// The made cave world `instance`'s entry (cave `letter`, `seed`), of the geode hub's entry or,
/// without one, the hub's: the made form now; from world `fill_at_world_s` on the joined form,
/// and its players then are sent the leaderboard's fill ([`fill_steps`]).
pub(crate) fn install(
    shared: &std::sync::Arc<crate::server::Shared>,
    instance: &std::sync::Arc<crate::world::Instance>,
    letter: char,
    seed: u32,
) {
    let base =
        (shared.geode_entry.clone()).unwrap_or_else(|| std::sync::Arc::clone(&shared.hub_entry));
    let id = instance.wire_world_id();
    let (Some(fresh), Some(joined)) = (
        entry(&base, id, seed, letter, Form::Fresh),
        entry(&base, id, seed, letter, Form::Joined),
    ) else {
        error!(%letter, "no cave of that letter in data/geode/world.yaml; the cave has the hub's entry");
        return;
    };
    instance.set_entry(fresh);
    let steps = fill_steps(&base, u64::from(seed));
    let fill_at = data().leaderboard.fill_at_world_s;
    let age = instance.clock.time_at(std::time::Instant::now()).age;
    let wait = Duration::from_secs_f64((fill_at - age).max(0.0));
    let (served, world) = (std::sync::Arc::clone(instance), instance.world.id);
    let shutdown = shared.shutdown.clone();
    shared.tracker.spawn(async move {
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = shutdown.cancelled() => return,
        }
        served.set_entry(joined);
        for (after, message) in steps {
            tokio::time::sleep(after).await;
            let tell = move |_: &mut Store, host: &mut WorldHost| host.tell_cave(world, &[message]);
            if served.host.call_world(tell).await.is_err() {
                return;
            }
        }
    });
}

impl WorldHost {
    /// A cave world of cave `letter` and `seed`, made and loaded
    /// ([`libretrv_world::Registry::open_cave`]).
    pub(crate) fn serve_cave(
        &mut self,
        store: &mut Store,
        letter: char,
        seed: u32,
    ) -> Result<HostedWorld, libretrv_world::WorldError> {
        let id = self.registry.open_cave(store, letter, i64::from(seed))?;
        self.hosted(store, id)
    }

    /// Ends the empty caves made `window` or longer before `now`, but those of `in_use`
    /// ([`libretrv_world::Registry::end_idle_caves`]).
    pub(crate) fn end_idle_caves(
        &mut self,
        store: &mut Store,
        now: std::time::Instant,
        window: Duration,
        in_use: &std::collections::BTreeSet<WorldId>,
    ) -> Vec<WorldId> {
        self.registry.end_idle_caves(store, now, window, in_use)
    }

    /// `messages` to every player of `world`, in one frame each.
    pub(crate) fn tell_cave(&mut self, world: WorldId, messages: &[RawMessage]) {
        let players: Vec<_> = (self.registry.instance(world).into_iter())
            .flat_map(|instance| instance.players().map(|(session, _)| session))
            .collect();
        for session in players {
            self.deliver_frame(session, messages.to_vec(), Delivery::Reliable);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A vector of `items` objects, each `{0: n}`.
    fn objects(items: i64) -> Value<'static> {
        Value::Vector {
            items: (0..items)
                .map(|n| {
                    Value::Object(Object {
                        fields: vec![field(0, Value::Varint(zigzag(n)))],
                    })
                })
                .collect(),
            element: Element::Composite(2),
            header_extra: 0,
        }
    }

    #[test]
    fn a_made_caves_leaderboard_empties_the_hubs_and_keeps_its_f0_as_captured() {
        // f0 {0: [{2: {1: a list}}]}: a list where the schema names an object, as in the geode
        // hub's.
        let inner = Object {
            fields: vec![field(1, objects(2))],
        };
        let row = Value::Object(Object {
            fields: vec![field(2, Value::Object(inner))],
        });
        let rows = Value::Vector {
            items: vec![row],
            element: Element::Composite(2),
            header_extra: 0,
        };
        let f0 = Object {
            fields: vec![field(0, rows)],
        };
        let hub = binfab::encode_sections(&[Object {
            fields: vec![
                field(0, Value::Object(f0.clone())),
                field(1, objects(3)),
                field(2, Value::Varint(zigzag(1))),
                field(3, objects(3)),
            ],
        }]);
        let mut typed = Body::new(LEADERBOARD).expect(IN_SCHEMA);
        let view = libretrv_entity::ComponentView::parse(LEADERBOARD, &hub).expect("framed");
        assert!(
            (view.get(0, 0)).is_some_and(|f0| typed.set(0, f0).is_err()),
            "the schema refuses the hub's f0, so a typed rebuild cannot make the made form"
        );
        let fresh = leaderboard_fresh(&hub).expect("the made form");
        let want = binfab::encode_sections(&[Object {
            fields: vec![
                field(0, Value::Object(f0)),
                field(1, objects(0)),
                field(2, Value::Varint(0)),
                field(3, objects(0)),
            ],
        }]);
        assert_eq!(fresh, want);
    }
}
