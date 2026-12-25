//! The Delves' world: an admin's `/delve` takes the player into a world of kind 17 with
//! the delve's entry, and out again to the hub; a closed delve takes nobody.

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_codec::Message as _;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_content::binfab::{self, Value};
use libretrv_entity::{EntityView, Val};
use libretrv_frame::FramingKeys;
use libretrv_store::{AccountId, Actor, NewWorld, Store, WorldId, WorldKind};
use libretrv_world::Outgoing;
use libretrv_world::delves::events::DelveEvent;
use libretrv_world::delves::{DelveData, DelveOrder, Refusal};

use crate::protocol::{self, WorldTime};
use crate::sessions::{AccountInfo, Assignment};
use crate::travel::{self, Destination};
use crate::world::Instance;
use crate::world::host::WorldHost;

use super::delves_public::{enter, server, until};

/// `/delve 23` of an admin in the hub. The transfer is `{0: 3, 3: 10, 4: 17, 6: "geode_delve"}`
/// and `NM_WORLD_INFO {4: 17, 5: 3, 7: 8}`, with no f6 (O 4/4). f28 is of run 1's values. Then
/// come the 0x3AC entry state and the clock at W 6.2758. The way out is 17 -> 10, 161-226 ms
/// after the ask. A closed delve is refused `Closed`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_delve_round_trip() {
    let mut store = Store::open_in_memory().unwrap();
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let delver = store.accounts().allow(admin, "test-glyph-delver", None);
    let delver = delver.unwrap().id;
    let server = crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
        .store(store)
        .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
        .chat_accounts(vec![delver])
        .start()
        .await
        .unwrap();
    let shared = Arc::clone(&server.shared);
    let hub = shared.worlds.hub().unwrap();
    let glyph = 918_273_645_017;
    let claim = shared.registry.begin_login(glyph, 1).unwrap();
    let account = AccountInfo {
        id: delver,
        label: None,
        ticket: None,
    };
    let assignment = Assignment {
        world: hub.world.id,
        world_name: hub.world.name.clone(),
    };
    let completed = shared.registry.complete_login(claim, account, assignment);
    let (session, _as_guard, resp1) = completed.unwrap();
    let mut travel = session.take_travel().unwrap();
    let in_hub = (shared.registry)
        .world_login(glyph, hub.world.id, *resp1, 1, 1, None)
        .unwrap();
    session.set_loaded(true);

    let command = wire::SlashCommand {
        command: Some("delve".to_owned().into()),
        arguments: Some("23".to_owned().into()),
        ..Default::default()
    };
    assert!(
        crate::slash::run(&shared, &session, &hub, &command)
            .await
            .is_empty()
    );
    let world = session.assignment().world;
    let delve = shared.worlds.get(world).unwrap();
    assert_eq!(delve.world.kind, WorldKind::Delve);
    let transfer = in_hub.departure.wait().await.unwrap();
    let transfer = wire::WorldTransfer::from_raw(&transfer).unwrap();
    let fields = (transfer.unknown_0, transfer.unknown_1, transfer.unknown_2);
    assert_eq!(fields, (Some(3), None, None));
    assert_eq!(
        (transfer.from_world_kind, transfer.to_world_kind),
        (Some(10), Some(17))
    );
    assert_eq!(transfer.portal_key, "geode_delve");
    let frames = [travel.recv().await.unwrap(), travel.recv().await.unwrap()];
    let nm = wire::NetNm::from_raw(frames[1].last().unwrap()).unwrap();
    let Ok(wire::NetNmInner::NmWorldInfo(info)) = nm.inner() else {
        panic!("no NM_WORLD_INFO");
    };
    assert_eq!(info.world_id, Some(delve.wire_world_id()));
    let info = (
        info.world_kind,
        info.unknown_5,
        info.unknown_6,
        info.unknown_7,
    );
    assert_eq!(info, (Some(17), Some(3), None, Some(8)));

    // WORLD_DATA f28: f0 50 * 23, f2 1 (private), f4 0.5, f5 the creator, f6 -1, f7 77, f8 no
    // gateway, f9 the hub, f10 0 (the f3 bytes: `entry`'s test).
    let entry = delve.current_entry();
    let definition = entry.descriptor().unwrap().world.to_vec();
    let doc = binfab::parse_sections(&definition);
    let Some(Value::Object(record)) = doc.sections[0].get(28) else {
        panic!("no f28");
    };
    let get = |num| record.get(num).cloned().unwrap();
    assert_eq!(get(0), Value::Fixed32(1150.0_f32.to_bits()));
    assert_eq!(get(2), Value::Varint(2));
    assert_eq!(get(4), Value::Fixed32(0.5_f32.to_bits()));
    let int64s = [5, 6, 7, 8, 9].map(|num| match get(num) {
        Value::Fixed64(value) => value.cast_signed(),
        other => panic!("f{num} {other:?}"),
    });
    assert_eq!(int64s, [delver.0, -1, 77, -1, hub.wire_world_id()]);
    assert_eq!(get(10), Value::Varint(0));

    // delve_service's 0x3AC: closes 3150 s after the path's end, the f4 placeholder 165 s past
    // it, private.
    let service = (entry.services())
        .find(|service| service.name.as_deref() == Some("delve_service"))
        .unwrap();
    let service = EntityView::parse(&service.entity).unwrap();
    let state = service.component(0x3AC).unwrap();
    let f64_of = |num| match state.field(num) {
        Some(Val::F64(value)) => value,
        other => panic!("f{num} {other:?}"),
    };
    assert!((f64_of(13) - f64_of(14) - 3150.0).abs() < 1e-6);
    assert!((f64_of(4) - f64_of(14) - 165.0).abs() < 1e-6);
    assert_eq!(state.field(8), Some(Val::Bool(true)));
    assert_eq!(state.field(12), Some(Val::Int(1)));
    // The own 0x2F0 of the entry, the delve's alone.
    assert!(crate::delves::entry_touch(&shared, &delve, delver, 1, None).is_some());
    assert!(crate::delves::entry_touch(&shared, &hub, delver, 1, None).is_none());

    // The clock at W 6.2758: hour (12 + W/20) mod 24, day 0, the hub's clock's.
    let clock = &DelveData::builtin().world.clock;
    let at = WorldTime { age: 6.2758 };
    let hour = (clock.base_hour + at.age / clock.s_per_hour).rem_euclid(24.0);
    assert!((at.hour() - hour).abs() < 1e-9 && (hour - 12.313_79).abs() < 1e-9);
    assert_eq!(at.day(), 0);

    // Out to the hub: 17 -> 10, its key the hub's, 161-226 ms after the ask.
    let in_delve = (shared.registry)
        .world_login(glyph, world, *resp1, 1, 1, None)
        .unwrap();
    session.set_loaded(true);
    let asked = Instant::now();
    travel::change_world(&shared, &session, Destination::Hub)
        .await
        .unwrap();
    assert!(asked.elapsed() >= Duration::from_millis(161));
    let transfer = in_delve.departure.wait().await.unwrap();
    let transfer = wire::WorldTransfer::from_raw(&transfer).unwrap();
    assert_eq!(
        (transfer.from_world_kind, transfer.to_world_kind),
        (Some(17), Some(10))
    );
    // The hub's own key, its WORLD_DATA f10 (`hub` on the captured entry; none on this one).
    assert_eq!(transfer.portal_key, hub.portal_key);

    // Closed, it refuses its own member.
    let _back = (shared.registry)
        .world_login(glyph, hub.world.id, *resp1, 1, 1, None)
        .unwrap();
    let close = move |_: &mut Store, host: &mut crate::world::host::WorldHost| {
        host.close_delve(world);
        host.delve_seat(world, delver)
    };
    assert_eq!(
        delve.host.call_world(close).await.unwrap(),
        Err(Refusal::Closed)
    );
    let refused = travel::change_world(&shared, &session, Destination::Delve(world)).await;
    assert_eq!(refused, Err(protocol::WORLD_ACCESS_DENIED));
    server.shutdown().await;
}

/// A private delve of `account` alone, entered from the world `from`, served.
async fn private(
    shared: &Arc<crate::server::Shared>,
    account: AccountId,
    from: WorldId,
) -> Arc<Instance> {
    let data = &DelveData::builtin().world;
    let order = DelveOrder {
        hub: Some(from),
        ..DelveOrder::private(data, 23, vec![account])
    };
    travel::serve_delve(shared, order).await.unwrap()
}

/// A member whose connection ended without a logout, or whose session still stands in the delve,
/// logs in back into it while it is open: at its entry, or at the start of the last tier that
/// began. The delve waits for it a fresh linger. Closed, the login goes to the hub.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_goes_back_into_open_delve() {
    let (server, accounts) = server(&["test-glyph-back"]).await;
    let shared = Arc::clone(&server.shared);
    let account = accounts[0];
    let hub = shared.worlds.hub().unwrap();
    let delve = private(&shared, account, hub.world.id).await;
    let world = delve.world.id;
    let player = enter(&shared, &delve, account, 7).await;
    let placed = async || {
        let login = shared.assigned(account).await.unwrap();
        (login.instance.world.id, login.arrival)
    };
    assert_eq!(placed().await, (world, None), "still in it");
    shared.worlds.left(player.id());
    shared.left_world(&player.session, &delve.world, Some([1.0; 3]));
    assert_eq!(placed().await, (world, None), "left it");
    // The last second of the linger: the login's own begins.
    let session = player.id();
    let waits = move |store: &mut Store, host: &mut WorldHost| {
        let (now, linger) = (Instant::now(), Duration::from_secs(120));
        host.leave(store, session);
        assert!(host.end_idle_delves(store, now, linger).is_empty());
        assert_eq!(host.login_back(world, account, None), Ok(None));
        assert!(host.end_idle_delves(store, now + linger, linger).is_empty());
        let _ = host.registry.delve_tier_start(world, 1, now);
    };
    delve.host.call_world(waits).await.unwrap();
    shared.left_world(&player.session, &delve.world, Some([1.0; 3]));
    let start = Some([864.5, 224.0, 32.5]);
    assert_eq!(placed().await, (world, start), "in its second tier");
    let close = move |_: &mut Store, host: &mut WorldHost| host.close_delve(world);
    assert!(delve.host.call_world(close).await.unwrap());
    shared.left_world(&player.session, &delve.world, Some([1.0; 3]));
    assert_eq!(placed().await, (hub.world.id, None), "closed");
    server.shutdown().await;
}

/// A delve that closes with the world its player came from ended sends the player to the hub.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closed_delve_sends_home_to_hub() {
    let (server, accounts) = server(&["test-glyph-home"]).await;
    let shared = Arc::clone(&server.shared);
    let hub = shared.worlds.hub().unwrap().world.id;
    let delve = private(&shared, accounts[0], WorldId(9_999)).await;
    let player = enter(&shared, &delve, accounts[0], 8).await;
    let to = player.id();
    let home = move |_: &mut Store, host: &mut WorldHost| {
        let event = libretrv_world::WorldEvent::Delve(DelveEvent::Transfer { to: None });
        host.route(vec![Outgoing { to, event }], None);
    };
    delve.host.call_world(home).await.unwrap();
    until(|| player.session.assignment().world == hub).await;
    server.shutdown().await;
}

/// The worlds of delves and caves that a stop left in the store go at the next start, no port kept
/// for them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn leftover_delves_go_at_start() {
    let mut store = Store::open_in_memory().unwrap();
    let left = [
        ("delve-23", WorldKind::Delve),
        ("cave-a", WorldKind::GeodeCave),
    ];
    for (name, kind) in left {
        let world = NewWorld::new(name, kind);
        store.worlds().create(Actor::server(), &world).unwrap();
    }
    let server = crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
        .store(store)
        .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
        .start()
        .await
        .unwrap();
    let kept = (server.shared.store).call(|store| store.worlds().list().unwrap());
    let kinds: Vec<WorldKind> = (kept.await.unwrap().iter())
        .map(|world| world.kind)
        .collect();
    assert_eq!(kinds, [WorldKind::Hub]);
    server.shutdown().await;
}
