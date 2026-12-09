//! The Delves' world (plan D0a): an admin's `/delve` takes the player into a world of kind 17 with
//! the delve's entry, and out again to the hub; a closed delve takes nobody.

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_codec::Message as _;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_content::binfab::{self, Value};
use libretrv_entity::{EntityView, Val};
use libretrv_frame::FramingKeys;
use libretrv_store::{Actor, Store, WorldKind};
use libretrv_world::delves::{DelveData, Refusal};

use crate::protocol::{self, WorldTime};
use crate::sessions::{AccountInfo, Assignment};
use crate::travel::{self, Destination};

/// `/delve 23` of an admin in the hub: the transfer `{0: 3, 3: 10, 4: 17, 6: "geode_delve"}` and
/// `NM_WORLD_INFO {4: 17, 5: 3, 7: 8}`, no f6 (O 4/4); f28 of run 1's values (gap-1-12); the 0x3AC
/// entry state (gap-2-11 §0); the clock at W 6.2758; the way out 17 → 10, 161-226 ms after the
/// ask; a closed delve refused `Closed`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admins_delve_takes_the_player_into_a_world_of_kind_17_and_out() {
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

    // WORLD_DATA f28: f0 50·23, f2 1 (private), f4 0.5, f5 the creator, f6 −1, f7 77, f8 no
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

    // Out to the hub: 17 → 10, its key the hub's, 161-226 ms after the ask.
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
