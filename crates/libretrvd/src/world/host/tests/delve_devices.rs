//! A delve's devices on the wire over their life, on the install's content (the owner's 103-475
//! report: an invisible checkpoint, deltaliths at twice their size, monoliths that do nothing).
//! A full-form send is the device's whole prefab (gap-1-2 §2-3; FACT the client builds such an
//! entity from its bytes alone), which holds what the client draws (0x50, 0x4A, the prefab's 0x2E
//! scale) and the 0x68 its `BeginOrQueueInteraction` needs (FACT `FUN_1408cc970` sends none for an
//! entity without it).
//!
//! Install-gated: `TRV_INSTALL=<a 103-457 install> cargo test -p libretrvd --lib delve_devices`;
//! without it the test prints that it skipped.

use std::path::PathBuf;

use libretrv_entity::{ComponentView, EntityView, Val};
use libretrv_world::delves::devices::DeviceKind;
use libretrv_world::delves::events::{CommonPart, Part};
use libretrv_world::delves::types::{SpawnForm, SpawnRecord};
use libretrv_world::delves::{DelveData, DelveOrder};

use super::*;
use crate::protocol::delves::{forms, full};
use crate::world::actions::Actions;

/// The checkpoint's components in the capture's full-form sends, in order (OBSERVED gap-1-2 §5
/// D2, 25 of 25).
const CHECKPOINT: [u64; 9] = [0x00, 0x2E, 0x60, 0x3BC, 0x68, 0x50, 0x52, 0x1DE, 0xCE];
/// The monolith's (D3, 24 of 24).
const MONOLITH: [u64; 10] = [0x00, 0x2E, 0x60, 0x3C0, 0x68, 0x50, 0x52, 0x1DE, 0x2C, 0xCE];
/// A deltalith's (D1, 198 of 200; `deltalith_speedblocks` has no 0x2C).
const DELTALITH: [u64; 6] = [0x00, 0x2E, 0x60, 0x4A, 0xCE, 0x2C];
/// Trigger #1's: its prefab and 0x33C (C2, 10 of 10).
const TRIGGER: [u64; 14] = [
    0x00, 0x2E, 0x60, 0x68, 0x166, 0x0E, 0x02, 0x40, 0x0A, 0x50, 0x52, 0xCE, 0x2A, 0x33C,
];
/// A use's reply on the monolith, 0x3C0 s1 {f0 true} + 0x2C {f0 ""} (OBSERVED conn 6, its bytes,
/// in the frame of its pack's asset spawns).
const WOKEN: [u8; 12] = [
    0xc0, 0x07, 0x04, 0x1e, 0x00, 0x02, 0x1e, 0x2c, 0x03, 0x08, 0x00, 0x1e,
];

/// The install, or `None` (the test skipped) without it.
fn install() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("TRV_INSTALL")?);
    root.join("manifest.txt").is_file().then_some(root)
}

/// The full or asset spawns of `id` among `frames`, in order: each one's prefab path (the asset
/// form's) and its entity bytes.
fn spawns_of(frames: &[Vec<RawMessage>], id: EntityId) -> Vec<(Option<String>, Vec<u8>)> {
    let spawns = frames.iter().flatten();
    let spawns = spawns.filter_map(|message| wire::WorldSpawnEntity::from_raw(message).ok());
    (spawns.filter(|spawn| spawn.entity_id == Some(id.0)))
        .map(|spawn| (spawn.asset_path, spawn.entity.to_vec()))
        .collect()
}

/// A full-form send's kind byte and component wires.
fn shape(entity: &[u8]) -> (u8, Vec<u64>) {
    let view = EntityView::parse(entity).unwrap();
    (view.kind(), view.wires().collect())
}

/// Field `num` of section `section` of component `wire` of the full-form `entity`.
fn field(entity: &[u8], wire: u64, section: usize, num: u64) -> Option<Val> {
    EntityView::parse(entity)
        .ok()?
        .component(wire)?
        .get(section, num)
}

/// The updates of `id` among `frames`, each with its frame's index and its component run.
fn updates_of(frames: &[Vec<RawMessage>], id: EntityId) -> Vec<(usize, Vec<u8>)> {
    let mut out = Vec::new();
    for (at, frame) in frames.iter().enumerate() {
        for message in frame {
            let Ok(update) = wire::WorldEntityUpdate::from_raw(message) else {
                continue;
            };
            if update.entity_or_container_id == id.0.cast_signed() {
                out.push((at, update.state.to_vec()));
            }
        }
    }
    out
}

/// Field `num` of section `section` of the delta of component `wire` in the run `state`.
fn delta_field(state: &[u8], wire: u64, section: usize, num: u64) -> Option<Val> {
    let components = full::components(state)?;
    let (_, body) = components.iter().find(|(have, _)| *have == wire)?;
    ComponentView::parse_delta(wire, body)
        .ok()?
        .get(section, num)
}

/// The devices of `kind` of tier 0 in `world`, and where.
fn devices(f: &Fixture, world: WorldId, kind: DeviceKind) -> Vec<(EntityId, [f32; 3])> {
    let instance = f.host.registry.instance(world).unwrap();
    (instance.devices())
        .filter(|(_, device)| device.kind == kind && device.tier == 0)
        .filter_map(|(id, _)| Some((id, instance.delve_device(id)?.1)))
        .collect()
}

/// Alice in the delve: the host, her outbox, the frames she was sent, the host's clock and her
/// client's game actions.
struct Run {
    f: Fixture,
    alice: AccountId,
    out: OutboxReader,
    frames: Vec<Vec<RawMessage>>,
    clock: Instant,
    actions: Actions,
    game: Game,
}

impl Run {
    /// The host's thinks over the next `ms`, a tick's 40 ms apart: the frames she was sent.
    fn think(&mut self, ms: u64) -> Vec<Vec<RawMessage>> {
        let mut frames = drain_frames(&mut self.out);
        let end = self.clock.max(Instant::now()) + Duration::from_millis(ms);
        while self.clock < end {
            self.clock = self.clock.max(Instant::now()) + Duration::from_millis(40);
            self.f.host.think(&mut self.f.store, self.clock);
            frames.extend(drain_frames(&mut self.out));
        }
        self.frames.extend(frames.iter().cloned());
        frames
    }

    /// Her move to beside `at` (an admin's teleport), her client's `FinishTeleport`, and a column
    /// view's pass after: the frames she was sent.
    fn go(&mut self, at: [f32; 3]) -> Vec<Vec<RawMessage>> {
        let beside = [at[0] + 1.5, at[1], at[2] + 0.5];
        assert!(self.f.host.teleport(self.alice, beside));
        self.f.moved(1, beside);
        self.f.host.delve_teleport_finished(SessionId(1));
        self.think(700)
    }

    /// Her client's `BeginOrQueueInteraction (subject, counter, "")` on a world entity, as the
    /// game connection routes it: the actions' answer, its interaction handed to the world host.
    fn begin(&mut self, subject: EntityId, counter: i64) {
        let params = [
            Param::Int64(subject.0.cast_signed()),
            Param::Int64(counter),
            Param::text(Vec::new()),
        ];
        let now = tokio::time::Instant::now();
        let context = self.game.context(now, None);
        let event = net_event::BEGIN_OR_QUEUE_INTERACTION;
        let answer = self.actions.on_event(&context, event, &params).unwrap();
        let (subject, counter) = answer.interactive.expect("a world interactive");
        (self.f.host).world_interaction(&mut self.f.store, SessionId(1), subject, counter);
    }

    /// The first send of the device `id`, `at`, going to it if she was not sent it yet: the full
    /// form's entity.
    fn seen(&mut self, (id, at): (EntityId, [f32; 3])) -> Vec<u8> {
        if spawns_of(&self.frames, id).is_empty() {
            self.go(at);
        }
        let first = spawns_of(&self.frames, id).into_iter().next();
        let (asset, entity) = first.unwrap_or_else(|| panic!("{id:?} unsent"));
        assert_eq!(asset, None, "{id:?}: the full form");
        entity
    }
}

/// On the install's content: every prefab a delve stands a device or prop as is in the content
/// and its file kept, and its full form is the whole prefab (0x33C after trigger #1's). In a
/// served delve, each send of the checkpoint, a monolith and the start room's deltaliths is the
/// capture's full form: its components in prefab order, 0x68 on the two the client uses, the
/// deltalith at its prefab's half size (0x2E f4 0.5, 0x4A f1 1/6), the monolith's beam at
/// (0, 1.5, 0). Its life: the checkpoint's use before a clear tells `NotSet`; the monolith's use
/// through the client's route wakes it in one frame, its pack's asset spawns and then the
/// capture's reply bytes; the pack's death clears the room, which activates the checkpoint
/// (0x3BC f0 true), whose next use moves her (`TeleportTo`); the woken monolith's later sends
/// are its whole prefab still, 0x3C0 f0 true, the awake one in her arrival column with 0x00 f1
/// and 0x52 f2, the woken one once its column slept without them (OBSERVED, every send of each
/// form). The fields of these sends equal the capture's sends of the same prefab and form but
/// those of the device's state (0x3BC, 0x3C0, the beam's f0). (The lair's signs' full form:
/// `delves::mods`' test.)
#[test]
fn a_delve_device_is_sent_as_its_whole_prefab_over_its_life() {
    let Some(root) = install() else {
        println!("skipped: TRV_INSTALL names no install");
        return;
    };
    let content = tables::from_install(&root).unwrap();

    // Every device prefab: in the content, its file kept, its full form the whole prefab.
    let missing: Vec<String> = (DelveData::builtin().device_prefabs().into_iter())
        .filter(|path| content.prefabs.get(path).is_none() || full::raw(path).is_none())
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
    for path in DelveData::builtin().device_prefabs() {
        let kind = (path == "quest_assault_trigger_delve").then_some(DeviceKind::Trigger1);
        let record = SpawnRecord {
            kind,
            prefab: path.clone(),
            tier: 0,
            at: [1.5, 2.0, 3.5],
            yaw: None,
            form: SpawnForm::Full { kind: 39 },
            parts: vec![Part::Common(CommonPart::Entity { path: path.clone() })],
        };
        let message = forms::spawn(EntityId(500), &record, None);
        let spawn = wire::WorldSpawnEntity::from_raw(&message).unwrap();
        assert_eq!(spawn.asset_path, None, "{path}");
        let prefab = EntityView::parse(full::raw(&path).unwrap()).unwrap();
        let mut wires: Vec<u64> = prefab.wires().collect();
        if kind.is_some() {
            wires.push(full::THREAT);
        }
        assert_eq!(shape(&spawn.entity), (prefab.kind(), wires), "{path}");
        if kind.is_some() {
            assert_eq!(shape(&spawn.entity).1, TRIGGER);
        }
    }

    // A private delve at 23 whose first tier, begun, is a monolith tier with start-room
    // deltaliths; she joins it.
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content);
    let alice = f.account("Alice");
    let order = DelveOrder::private(&DelveData::builtin().world, 23, vec![alice]);
    let mut counts = Vec::new();
    let world = (1..=48).find_map(|seed| {
        let hosted = f
            .host
            .serve_delve(&mut f.store, &order, seed, 1_000)
            .unwrap();
        let world = hosted.world.id;
        f.host.delve_started(world, 0.0, 1_000);
        let count = |kind| devices(&f, world, kind).len();
        let (monoliths, signs) = (count(DeviceKind::Monolith), count(DeviceKind::Deltalith));
        counts.push((seed, monoliths, signs));
        (monoliths > 0 && signs > 0).then_some(world)
    });
    let world = world.unwrap_or_else(|| panic!("no monolith tier with signs: {counts:?}"));
    f.hub = world;
    let (out, joined) = f.join(1, alice, 41);
    let devices = |f: &Fixture, kind| devices(f, world, kind);
    let checkpoint = devices(&f, DeviceKind::Checkpoint)[0];
    let monolith = devices(&f, DeviceKind::Monolith)[0];
    let signs = devices(&f, DeviceKind::Deltalith);
    let mut actions = Actions::default();
    actions.follow_rides(f.host.inbox(SessionId(1)));
    let game = Game::new(&f, Instant::now());
    let mut run = Run {
        f,
        alice,
        out,
        frames: vec![joined],
        clock: Instant::now(),
        actions,
        game,
    };
    run.think(100);

    // Each device as it comes into her view.
    let sent = run.seen(checkpoint);
    assert_eq!(shape(&sent), (39 << 1, CHECKPOINT.to_vec()));
    let view = EntityView::parse(&sent).unwrap();
    let rig = view.component(0x50).unwrap().body();
    assert!(rig.windows(18).any(|w| w == b"darkheart.skeleton"));
    let sent = run.seen(monolith);
    assert_eq!(shape(&sent), (39 << 1, MONOLITH.to_vec()));
    assert_eq!(
        field(&sent, 0x2C, 0, 3),
        Some(Val::Floats(vec![0.0, 1.5, 0.0]))
    );
    assert_eq!(field(&sent, 0x2C, 0, 8), Some(Val::F32(1.0)));
    for &sign in &signs {
        let sent = run.seen(sign);
        let (kind, wires) = shape(&sent);
        let observed = DELTALITH.starts_with(&wires) && wires.len() >= 5;
        assert!(kind == 39 << 1 && observed, "{wires:x?}");
        assert_eq!(field(&sent, 0x2E, 0, 4), Some(Val::F32(0.5)));
        assert_eq!(field(&sent, 0x4A, 0, 1), Some(Val::F32(0.166_666)));
    }

    // The checkpoint's use before any clear: `$DelveCheckpoint_NotSet`.
    run.go(checkpoint.1);
    run.begin(checkpoint.0, 1);
    let lines: Vec<String> = (run.think(100).iter().flatten())
        .filter_map(|m| wire::WorldLocNotification::from_raw(m).ok())
        .map(|notice| notice.key)
        .collect();
    assert_eq!(lines, ["$DelveCheckpoint_NotSet"]);

    // The monolith's use: its pack and the reply in one frame, 85-129 ms later.
    run.go(monolith.1);
    run.begin(monolith.0, 2);
    let woke = run.think(300);
    let replies = updates_of(&woke, monolith.0);
    let [(at, reply)] = replies.as_slice() else {
        panic!("{replies:x?}")
    };
    assert_eq!(reply.as_slice(), WOKEN);
    let pack = (woke[*at].iter())
        .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok())
        .filter(|spawn| spawn.asset_path.is_some())
        .count();
    assert!(pack > 0);

    // Its pack's death clears the room; the checkpoint activates 0.24-1.25 s later; its use then
    // moves her.
    run.f.host.kill_mobs(alice, 64.0, false).unwrap();
    let mut after = run.think(2_000);
    let delve = run.f.host.registry.delve(world).unwrap();
    assert!(delve.service().state().scalars.rooms_cleared >= 1);
    // Told by an update where she still sees it, else by its next send.
    after.extend(run.go(checkpoint.1));
    let updated = updates_of(&after, checkpoint.0)
        .iter()
        .any(|(_, state)| delta_field(state, 0x3BC, 1, 0) == Some(Val::Bool(true)));
    let resent = spawns_of(&after, checkpoint.0)
        .iter()
        .any(|(asset, entity)| {
            asset.is_none() && field(entity, 0x3BC, 1, 0) == Some(Val::Bool(true))
        });
    assert!(updated || resent);
    run.begin(checkpoint.0, 3);
    let teleported = (run.think(300).iter().flatten())
        .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok())
        .any(|event| event.entity_id == 41 && event.event_name == net_event::TELEPORT_TO);
    assert!(teleported);

    // The woken monolith out of her view and back, awake in her arrival column, then once its
    // column slept, woken in a column beside hers: its whole prefab each time, 0x3C0 f0 true; the
    // woken one without 0x00 f1 and 0x52 f2.
    let [x, y, z] = monolith.1;
    for slept in [false, true] {
        run.go([x + 400.0, y, z]);
        if slept {
            run.think(6_000);
        }
        let back = run.go([x + 48.0 * f32::from(u8::from(slept)), y, z]);
        let resent = spawns_of(&back, monolith.0);
        let Some((None, sent)) = resent.last() else {
            panic!("{:?}", resent.len())
        };
        assert_eq!(shape(sent), (39 << 1, MONOLITH.to_vec()));
        assert_eq!(field(sent, 0x3C0, 1, 0), Some(Val::Bool(true)));
        let awake = (
            field(sent, 0x00, 0, 1).is_some(),
            field(sent, 0x52, 0, 2).is_some(),
        );
        assert_eq!(awake, (!slept, !slept));
    }
}
