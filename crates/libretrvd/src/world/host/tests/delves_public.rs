//! The Public Delve Queue (plan D8): the sign's join and leave frames, the launch into one public
//! delve and its start, and every way out of the queue and every refusal.

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message as _, RawMessage};
use libretrv_content::binfab::{self, Value};
use libretrv_content::tables::{EffectDetail, Prefabs};
use libretrv_entity::{ComponentView, EntityView, Val};
use libretrv_frame::FramingKeys;
use libretrv_store::{AccountId, Actor, Store, WorldKind};
use libretrv_world::delves::rating::RatingData;
use libretrv_world::{EntityId, SessionId};
use tokio::sync::mpsc;

use super::super::{Join, OutboxReader, Seat, WorldHost, outbox};
use super::{drain_frames, effect_prefab, map_patches};
use crate::RunningServer;
use crate::delves::Ask;
use crate::protocol::delves::queue::{GENERATING, QUEUED, REMOVED};
use crate::server::Shared;
use crate::sessions::{AccountInfo, Assignment, Session};
use crate::world::Instance;
use crate::world::net_event::Param;

/// The sign's entity in the test hub.
const SIGN: u64 = 900_201;

/// The queue effect's component (FACT, the prefab's 0x3C6).
const QUEUE_EFFECT: u64 = 0x3C6;

/// A spawn of `prefab` with entity `id` at `at`, as the hub's entry holds a sign.
fn placed(id: u64, prefab: &str, at: [f32; 3]) -> wire::WorldSpawnEntity {
    let transform = crate::protocol::transform_component(at, None, Some(0.0));
    let message = crate::protocol::object_spawn(id, prefab, transform, at);
    wire::WorldSpawnEntity::from_raw(&message).unwrap()
}

/// A logged-in player in the hub: its session, its world outbox and its AS lines.
struct Player {
    session: Arc<Session>,
    account: AccountId,
    entity: u64,
    outbox: OutboxReader,
    lines: mpsc::Receiver<RawMessage>,
    _as: Box<dyn std::any::Any + Send>,
    _world: Box<dyn std::any::Any + Send>,
}

impl Player {
    fn id(&self) -> SessionId {
        SessionId(self.session.id)
    }

    /// The next frame holding a matchmaker notice: its key and its messages.
    async fn notice(&mut self) -> (String, Vec<RawMessage>) {
        let until = Instant::now() + Duration::from_secs(20);
        while Instant::now() < until {
            for frame in drain_frames(&mut self.outbox) {
                let key = frame.iter().find_map(|message| {
                    let notice = wire::WorldLocNotification::from_raw(message).ok()?;
                    Some(notice.key)
                });
                if let Some(key) = key {
                    return (key, frame);
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no notice");
    }

    /// The next `OnRequestDenied` it was sent: its entity and parameters.
    async fn denied(&mut self) -> (u64, Vec<Param>) {
        let until = Instant::now() + Duration::from_secs(20);
        while Instant::now() < until {
            for message in drain_frames(&mut self.outbox).into_iter().flatten() {
                let Ok(event) = wire::WorldNetEvent::from_raw(&message) else {
                    continue;
                };
                if event.event_name == crate::world::net_event::ON_REQUEST_DENIED {
                    let params = crate::world::net_event::parse_params(&event.params.bytes);
                    return (event.entity_id, params.unwrap());
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no OnRequestDenied");
    }

    /// Whether no notice came within `wait`.
    async fn no_notice(&mut self, wait: Duration) -> bool {
        tokio::time::sleep(wait).await;
        !drain_frames(&mut self.outbox)
            .iter()
            .flatten()
            .any(|message| wire::WorldLocNotification::from_raw(message).is_ok())
    }

    /// The queue effect's id the frame adds on the player and the 0x7D6 f1 it sets; the ids it
    /// removes.
    fn queue_changes(&self, frame: &[RawMessage]) -> (Vec<u64>, Vec<u64>, Option<Val>) {
        let (added, removed) = map_patches(frame, self.entity, 2);
        let mut ids = Vec::new();
        for (id, prefab, overrides) in added {
            assert_eq!(prefab, "abilities/delve/player_queued");
            let (wire, body) = &overrides[0];
            assert_eq!((*wire, overrides.len()), (QUEUE_EFFECT, 1));
            let effect = ComponentView::parse(QUEUE_EFFECT, body).unwrap();
            assert_eq!(effect.get(0, 0), Some(Val::I64(self.entity as i64)));
            assert!(matches!(effect.get(0, 5), Some(Val::F64(_))));
            assert_eq!(effect.fields(0), [0, 5]);
            ids.push(id);
        }
        let flags = super::deltas(frame, self.entity, 0x7D6);
        let flag = flags
            .last()
            .and_then(|body| ComponentView::parse_delta(0x7D6, body).ok()?.get(0, 1));
        (ids, removed, flag)
    }
}

/// A server with `world.delves`, the sign in its hub and the queue effect in its content.
async fn server(accounts: &[&str]) -> (RunningServer, Vec<AccountId>) {
    let mut store = Store::open_in_memory().unwrap();
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let accounts: Vec<AccountId> = (accounts.iter())
        .map(|glyph| store.accounts().allow(admin, glyph, None).unwrap().id)
        .collect();
    let mut content = Arc::unwrap_or_clone(crate::world::tables::placeholder());
    let effect = effect_prefab(
        "abilities/delve/player_queued",
        vec![QUEUE_EFFECT],
        3600.0,
        EffectDetail::Bare,
    );
    content.prefabs = Prefabs::from_prefabs([effect]);
    let entry = crate::HubEntry::synthetic(None).unwrap().with_spawn(placed(
        SIGN,
        "placeable/matchmaker_delve_public_interactive",
        [20.5, 85.0, 20.5],
    ));
    let mut builder = crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
        .store(store)
        .hub_entry(Arc::new(entry))
        .world_content(Arc::new(content));
    builder.delves = true;
    (builder.start().await.unwrap(), accounts)
}

/// `account` logged in and in the hub as entity `entity` (`n` its glyph's tail).
async fn enter(shared: &Arc<Shared>, hub: &Arc<Instance>, account: AccountId, n: u64) -> Player {
    let glyph = 918_273_645_100 + n;
    let claim = shared.registry.begin_login(glyph, 1).unwrap();
    let info = AccountInfo {
        id: account,
        label: None,
        ticket: None,
    };
    let assignment = Assignment {
        world: hub.world.id,
        world_name: hub.world.name.clone(),
    };
    let (session, as_guard, resp1) = shared
        .registry
        .complete_login(claim, info, assignment)
        .unwrap();
    let lines = session.take_lines().unwrap();
    let _ = session.take_travel();
    let in_hub = (shared.registry)
        .world_login(glyph, hub.world.id, *resp1, 1, 1, None)
        .unwrap();
    session.set_loaded(true);
    let entity = shared.next_entity_id();
    let (sent, outbox_reader) = outbox();
    let (world, id) = (hub.world.id, SessionId(session.id));
    hub.host
        .call_world(move |store, host| {
            let join = Join {
                world,
                session: id,
                account,
                entity: EntityId(entity),
                outbox: sent,
                map: None,
                seat: Seat::Client,
                embedded: Vec::new(),
                shown_name: None,
                clock: None,
                started: None,
            };
            host.join(store, join).map(|_| ()).unwrap();
        })
        .await
        .unwrap();
    shared.worlds.entered(id, account, hub);
    Player {
        session,
        account,
        entity,
        outbox: outbox_reader,
        lines,
        _as: Box::new(as_guard),
        _world: Box::new(in_hub),
    }
}

/// `player`'s Loot on the sign, its interaction `counter`.
async fn use_sign(hub: &Arc<Instance>, player: &Player, counter: i64) {
    let session = player.id();
    let used = move |store: &mut Store, host: &mut WorldHost| {
        host.world_interaction(store, session, SIGN as i64, counter);
    };
    hub.host.call_world(used).await.unwrap();
}

/// Waits until `done` holds, at most 20 s.
async fn until(done: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < until, "waited 20 s");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A notice frame's key is `key`.
fn keyed(notice: &(String, Vec<RawMessage>), key: &str) -> bool {
    notice.0 == key
}

/// A joins and gets the queued frame 316 ms after its Loot, B joins, leaves and joins again, each
/// in one frame: the notice, then the update with the queue effect (0x3C6 {f0 its entity, f5}) and
/// 0x7D6 f1. The 90 s launch, on a test clock: each member's `$Delve_WorldGenerating`, its removal
/// frame, then both in one delve of kind 17, public (0x3AC f12 0, f8 false), f28 the group's: f2 0,
/// a row per member {class, 3, 0, 0, power rank}, f0 the default pairs' score less 500 and one
/// depth unit per offset depth (2 for two), f4 their share, f5 A, f8 −1, f9 the hub. A third
/// player's way in is refused `PublicRestriction`, told by its key.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_public_queue_takes_its_group_into_one_public_delve() {
    let (server, accounts) = server(&["test-glyph-a", "test-glyph-b", "test-glyph-c"]).await;
    let shared = Arc::clone(&server.shared);
    let hub = shared.worlds.hub().unwrap();
    let mut a = enter(&shared, &hub, accounts[0], 1).await;
    let mut b = enter(&shared, &hub, accounts[1], 2).await;
    let mut c = enter(&shared, &hub, accounts[2], 3).await;

    let loot = Instant::now();
    use_sign(&hub, &a, 4).await;
    let joined = a.notice().await;
    assert!(loot.elapsed() >= Duration::from_millis(316));
    assert!(keyed(&joined, QUEUED));
    // The matchmaker's form: f0 true, the system line's kind, no arguments; the update after it.
    let notices = joined.1.iter().map(wire::WorldLocNotification::from_raw);
    let (at, notice) = notices
        .enumerate()
        .find_map(|(at, n)| Some((at, n.ok()?)))
        .unwrap();
    let form = (notice.unknown_0, notice.unknown_3, notice.unknown_4);
    assert_eq!(form, (Some(true), Some(-65_536), Some(Vec::new())));
    let (added, removed, flag) = a.queue_changes(&joined.1[at + 1..]);
    assert_eq!(
        (added.len(), removed.len(), flag),
        (1, 0, Some(Val::Bool(true)))
    );
    // The begin stands: no cancel.
    let cancelled = super::names(&joined.1).contains(&"CancelInteractionRPC".to_owned());
    assert!(!cancelled);

    use_sign(&hub, &b, 5).await;
    let joined = b.notice().await;
    let (first, ..) = b.queue_changes(&joined.1);
    use_sign(&hub, &b, 6).await;
    let left = b.notice().await;
    assert!(keyed(&left, REMOVED));
    let (added, removed, flag) = b.queue_changes(&left.1);
    assert_eq!(
        (added, removed, flag),
        (vec![], first, Some(Val::Bool(false)))
    );
    use_sign(&hub, &b, 7).await;
    assert!(keyed(&b.notice().await, QUEUED));

    // The launch, the oldest having waited 90 s on the test clock.
    let now = Instant::now() + Duration::from_secs(91);
    assert!(shared.delves.ask(Ask::PublicTick { now }));
    for player in [&mut a, &mut b] {
        let removal = player.notice().await;
        assert!(keyed(&removal, REMOVED));
        let (_, removed, flag) = player.queue_changes(&removal.1);
        assert_eq!((removed.len(), flag), (1, Some(Val::Bool(false))));
        assert!(generating(&mut player.lines));
    }
    let in_delve = |player: &Player| {
        let world = player.session.assignment().world;
        shared
            .worlds
            .get(world)
            .is_some_and(|i| i.world.kind == WorldKind::Delve)
    };
    until(|| in_delve(&a) && in_delve(&b)).await;
    let world = a.session.assignment().world;
    assert_eq!(b.session.assignment().world, world);
    let delve = shared.worlds.get(world).unwrap();

    // f28: the group's start (two default pairs: their score 1900, less 500 and 2 depths).
    let entry = delve.current_entry();
    let definition = entry.descriptor().unwrap().world.to_vec();
    let doc = binfab::parse_sections(&definition);
    let Some(Value::Object(record)) = doc.sections[0].get(28) else {
        panic!("no f28");
    };
    let rating = RatingData::builtin();
    let pairs = [rating.default_pair(); 2];
    let start = rating.public_start(&pairs, 2).unwrap();
    assert!((start - 1300.0).abs() < 0.01);
    let get = |num| record.get(num).cloned().unwrap();
    assert_eq!(get(0), Value::Fixed32(start.to_bits()));
    assert_eq!(get(2), Value::Varint(0));
    let share = rating.group_share(&pairs).unwrap();
    assert_eq!(get(4), Value::Fixed32(share.to_bits()));
    let int64s = [5, 8, 9].map(|num| match get(num) {
        Value::Fixed64(value) => value.cast_signed(),
        other => panic!("f{num} {other:?}"),
    });
    assert_eq!(int64s, [a.account.0, -1, hub.wire_world_id()]);
    let Value::IntMap { entries, .. } = get(3) else {
        panic!("no f3 map");
    };
    let keys: Vec<i64> = (entries.iter())
        .map(|(key, _)| decode_zigzag(*key))
        .collect();
    assert_eq!(keys, [a.account.0, b.account.0]);
    let Value::Object(row) = &entries[0].1 else {
        panic!("no row");
    };
    // {class, DPD f9 = 0 + 3, f5 0, f6 0, power rank}: f1 travels unzigzagged (3 reads -2).
    let id = a.id();
    let class = hub.host.call_world(move |_, host| {
        let world = host.registry().world_of(id)?;
        let view = host.registry().instance(world)?.player(id)?;
        host.classes().wire(view.class)
    });
    let class = class.await.unwrap().unwrap();
    let numbers: Vec<u64> = (row.fields.iter()).map(|field| field.number).collect();
    assert_eq!(numbers, [0, 1, 2, 3, 0]);
    let values: Vec<&Value> = row.fields[..4].iter().map(|field| &field.value).collect();
    let zigzag = libretrv_content::varint::zigzag;
    let expected = [
        Value::Varint(zigzag(class)),
        Value::Signed(-2),
        Value::Varint(0),
        Value::Varint(0),
    ];
    assert_eq!(values, expected.iter().collect::<Vec<_>>());
    let service = (entry.services())
        .find(|service| service.name.as_deref() == Some("delve_service"))
        .unwrap();
    let service = EntityView::parse(&service.entity).unwrap();
    let state = service.component(0x3AC).unwrap();
    assert_eq!(state.field(8), Some(Val::Bool(false)));
    assert_eq!(state.field(12), Some(Val::Int(0)));
    // Its start depth, f28.f0's floor over 50.
    assert_eq!(
        state.field(7),
        Some(Val::Int(i64::from(rating.depth(start))))
    );

    // The third player is refused, told by `OnRequestDenied (4, false)` on its own entity
    // (`$EnterWorldFail_ClosedDelve`, FACT the client's table).
    let to = crate::travel::Destination::Delve(world);
    let refused = crate::travel::change_world(&shared, &c.session, to).await;
    assert_eq!(refused, Err(crate::protocol::WORLD_ACCESS_DENIED));
    assert_eq!(
        c.denied().await,
        (c.entity, vec![Param::Int(4), Param::Uint(0)])
    );
    server.shutdown().await;
}

/// Whether `lines` held the launch's `$Delve_WorldGenerating`.
fn generating(lines: &mut mpsc::Receiver<RawMessage>) -> bool {
    let mut held = std::iter::from_fn(|| lines.try_recv().ok());
    held.any(|line| crate::reading::parse_system_line(&line).as_deref() == Some(GENERATING))
}

/// The plain varint of a binfab map key, read back as the account it was written from.
fn decode_zigzag(key: u64) -> i64 {
    (key >> 1).cast_signed() ^ -((key & 1).cast_signed())
}

/// A class switch takes a queued player out with the removal frame; a logout and a leave of the
/// hub take it out silently; its PvP is refused, and a PvP with it; a depth change is refused; a
/// player in a private group is refused the public queue; the queue effect's end takes a player
/// out with the removal frame, unlaunched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_public_queue_lets_go_and_refuses() {
    let (server, accounts) = server(&["test-glyph-d", "test-glyph-e", "test-glyph-f"]).await;
    let shared = Arc::clone(&server.shared);
    let hub = shared.worlds.hub().unwrap();
    let mut a = enter(&shared, &hub, accounts[0], 4).await;
    let mut b = enter(&shared, &hub, accounts[1], 5).await;
    let mut c = enter(&shared, &hub, accounts[2], 6).await;
    let queued = |player: &Player| shared.delves.queued(player.account).is_some();

    // A class switch: out, told.
    use_sign(&hub, &a, 1).await;
    assert!(keyed(&a.notice().await, QUEUED));
    let session = a.id();
    let switch = move |store: &mut Store, host: &mut WorldHost| {
        host.switch_class(store, session, 6)
            .ok()
            .map(|switch| switch.changed)
    };
    assert_eq!(hub.host.call_world(switch).await.unwrap(), Some(true));
    let removed = a.notice().await;
    assert!(keyed(&removed, REMOVED));
    assert_eq!(a.queue_changes(&removed.1).1.len(), 1);
    assert!(!queued(&a));

    // A logout: out, silently.
    use_sign(&hub, &a, 2).await;
    assert!(keyed(&a.notice().await, QUEUED));
    crate::delves::public::logged_out(&shared, &a.session);
    until(|| !queued(&a)).await;
    assert!(a.no_notice(Duration::from_millis(400)).await);

    // PvP while queued, both ways; a depth change refused.
    use_sign(&hub, &a, 3).await;
    assert!(keyed(&a.notice().await, QUEUED));
    assert!(crate::delves::public::pvp_refused(&shared, a.account, None));
    assert!(keyed(
        &a.notice().await,
        "$Delve_YouCannotPvPWhileDelveQueued"
    ));
    assert!(crate::delves::public::pvp_refused(
        &shared,
        c.account,
        Some(a.account)
    ));
    assert!(keyed(
        &c.notice().await,
        "$Delve_TargetCannotPvPWhileDelveQueued"
    ));
    assert!(!crate::delves::public::pvp_refused(
        &shared,
        c.account,
        Some(b.account)
    ));
    let gateway = EntityId(77);
    let session = a.id();
    let step = move |_: &mut Store, host: &mut WorldHost| {
        let params = [Param::Int64(77), Param::Int(40)];
        host.gateway_event(
            session,
            crate::world::net_event::UPDATE_DEPTH,
            &params,
            Instant::now(),
        );
    };
    hub.host.call_world(step).await.unwrap();
    assert!(keyed(
        &a.notice().await,
        "$Matchmaker_UpdateQueue_Failure_Public"
    ));

    // A private group's member is refused the public queue.
    let private = Ask::JoinPrivate {
        account: c.account,
        gateway,
    };
    assert!(shared.delves.ask(private));
    until(|| queued(&c)).await;
    use_sign(&hub, &c, 1).await;
    assert!(keyed(&c.notice().await, "$Matchmaker_Delve_AlreadyQueued"));

    // The effect's end: out, told, no delve.
    let now = Instant::now() + Duration::from_secs(3601);
    assert!(shared.delves.ask(Ask::PublicTick { now }));
    assert!(keyed(&a.notice().await, REMOVED));
    assert!(!queued(&a));
    assert!(!generating(&mut a.lines));

    // A leave of the hub: out, silently.
    use_sign(&hub, &b, 1).await;
    assert!(keyed(&b.notice().await, QUEUED));
    let session = b.id();
    let leave = move |store: &mut Store, host: &mut WorldHost| host.leave(store, session);
    hub.host.call_world(leave).await.unwrap();
    until(|| !queued(&b)).await;
    server.shutdown().await;
}
