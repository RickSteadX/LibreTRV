//! The private Delve Gateways on the hub (`delves::gateway`). A t2 stepper is placed in its
//! owner's lot, its depth stepped, and made Ready and Rushed with the official answers and their
//! bytes. A Stable Gateway's Loot as Ready, then Rush. Then the group's joins and leaves, its
//! cap, the one index, a class change, the launch, the lot's reload, the refund and the throttle.

use super::*;
use libretrv_content::binfab::{self, Value};
use libretrv_content::tables::{
    ItemCatalog, ItemDef, PlaceableItem, PlaceableItems, PlacementMaterial,
};
use libretrv_world::delves::ForcedEntry;
use libretrv_world::delves::rating::{Pair, RatingData};
use libretrv_world::delves::store::DelveRecord;
use libretrv_world::{DelveKind, ItemStack, ObjectCatalog};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::delves::private::{GatewayKind, GatewayKinds};
use crate::delves::{Ask, Desk, Queue};
use crate::protocol::delves::gateway as gw;

const PRIVATE: &str = "placeable/matchmaker/t2/private";
const PRIVATE_PLACED: &str = "placeable/matchmaker/t2/private_interactable";
const STABLE: &str = "placeable/matchmaker/depth_t05";
const STABLE_PLACED: &str = "placeable/matchmaker_delve_custom_interactive";
/// A made-up t2 stepper deeper than any rating here.
const DEEP: &str = "placeable/matchmaker/t2/zq_deep";

/// The lot's origin and two cells in it, within reach of the step the tests take.
const ORIGIN: [i32; 2] = [96, 64];
const CELL: [i32; 3] = [100, 41, 66];
const OTHER: [i32; 3] = [102, 41, 66];

/// Run 2's private pair: Σ about 6319, depths 23 to 126.
const RATED: Pair = Pair::new(5880.5615, 5955.0957);

fn t2_tag() -> Vec<ForcedEntry> {
    vec![ForcedEntry {
        name: "delve_matchmaker_t2".into(),
        location: 13,
        frequency: 2,
    }]
}

fn kinds() -> GatewayKinds {
    let kind = |item: &str, min_depth, forced, tier, selector| GatewayKind {
        kind: if tier == 2 { "t2" } else { "stable" }.into(),
        item: item.into(),
        min_depth,
        forced,
        tier,
        cap: 77,
        selector,
    };
    GatewayKinds::from_kinds([
        kind(PRIVATE, 23, t2_tag(), 2, true),
        kind(STABLE, 48, Vec::new(), 0, false),
        kind(DEEP, 200, t2_tag(), 2, true),
    ])
}

/// A hub of one lot whose bag items are the gateways, its desk on: the fixture, the desk and what
/// the desk is asked.
fn gateways() -> (Fixture, Desk, UnboundedReceiver<Ask>) {
    use crate::world::content::CapturedPlot;
    let item = |path: &str| ItemDef {
        category: "Building".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items([PRIVATE, STABLE, DEEP].map(item).into());
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    // Each places block kind 177 naming its interactable (the install's 0x64).
    let placeable = |path: &str, places: &str| PlaceableItem {
        path: path.into(),
        material: PlacementMaterial {
            block_type: 177,
            flags: 0,
            value: 0,
        },
        places: Some(places.into()),
        record: Vec::new(),
    };
    let placeable = PlaceableItems {
        items: vec![
            placeable(PRIVATE, PRIVATE_PLACED),
            placeable(STABLE, STABLE_PLACED),
            placeable(DEEP, PRIVATE_PLACED),
        ],
    };
    content.objects = ObjectCatalog::from_items(&placeable, &content.blocks, |_| true);
    let spec = libretrv_world::PlotSpec {
        origin: ORIGIN,
        floor: 41,
        facing: 0,
    };
    let plot = CapturedPlot {
        spec,
        sign: None,
        claimed: false,
    };
    let (entry, _) = synthetic().with_plots(&[plot]);
    let model = columns::HubModel::from_entry(&columns::tests::sample_entry()).unwrap();
    let block_entities = model.block_entities();
    let terrain = model.terrain(&content.blocks).unwrap();
    let map = Some(MapStream {
        terrain,
        block_entities,
        settings: None,
        objects: Vec::new(),
    });
    let mut f =
        Fixture::start_with_content(map, Arc::new(entry), None, FIRST_ID, Arc::new(content));
    let (desk, asked) = Desk::new(true, Arc::new(kinds()));
    f.host.set_delves(desk.link());
    (f, desk, asked)
}

/// `account` (session 1, entity 41) in the hub with the gateway items, rated `pair`, its lot
/// claimed; its outbox.
fn owner(f: &mut Fixture, account: AccountId, pair: Pair) -> OutboxReader {
    let (mut to, _) = f.join(1, account, 41);
    let held = [(PRIVATE, 3), (STABLE, 1), (DEEP, 1)].map(|(item, n)| ItemStack::new(item, n));
    let granted = (f.host).grant_items(
        &mut f.store,
        Actor::server(),
        "test",
        account,
        &held,
        "test",
    );
    granted.unwrap();
    let mut record = DelveRecord::load(&mut f.store, account).unwrap();
    record.set_pair(DelveKind::Private, -1, pair);
    record.save(&mut f.store, account).unwrap();
    f.step(1, [40.0, 0.0, 0.0]);
    claim(f);
    drain(&mut to);
    to
}

fn claim(f: &mut Fixture) {
    let plot = f
        .host
        .registry()
        .instance(f.hub)
        .unwrap()
        .plots()
        .next()
        .unwrap()
        .id;
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_secs(30));
}

/// Session 1 places `item` on `cell`; the gateway's entity, if one stands there.
fn place(f: &mut Fixture, item: &str, cell: [i32; 3]) -> Option<EntityId> {
    let request = BuildRequest::PlaceObject {
        pos: cell,
        item: item.as_bytes().to_vec().into(),
        orientation: 1,
        tilt: 0,
    };
    f.host
        .build(&mut f.store, SessionId(1), request, Instant::now());
    let instance = f.host.registry().instance(f.hub).unwrap();
    instance
        .object_at(build::block_pos(cell))
        .and_then(|object| object.entity)
}

/// The host's tick `ms` after `from`.
fn tick(f: &mut Fixture, from: Instant, ms: u64) {
    f.host.think(&mut f.store, from + Duration::from_millis(ms));
}

/// The world notices among `messages`: f0, the key, the arguments.
fn notices(messages: &[RawMessage]) -> Vec<(Option<bool>, String, Vec<String>)> {
    let notice = |m: &RawMessage| wire::WorldLocNotification::from_raw(m).ok();
    let notices = messages.iter().filter_map(notice);
    notices
        .map(|n| (n.unknown_0, n.key, n.unknown_4.unwrap_or_default()))
        .collect()
}

fn keys(messages: &[RawMessage]) -> Vec<String> {
    notices(messages)
        .into_iter()
        .map(|(_, key, _)| key)
        .collect()
}

/// The body of own 0x7d6 {1: `queued`}.
fn flag(queued: bool) -> Vec<u8> {
    let message = gw::queue_flag(41, queued);
    update_components(&message).remove(0).1
}

fn gateway_event(f: &mut Fixture, session: u64, name: &str, params: &[Param], at: Instant) {
    f.host.gateway_event(SessionId(session), name, params, at);
}

fn hex(text: &str) -> Vec<u8> {
    let digits: String = text.split_whitespace().collect();
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).unwrap())
        .collect()
}

#[test]
fn t2_stepper_matches_official() {
    let (mut f, _desk, mut asked) = gateways();
    let alice = f.account("Alice");
    let mut to_alice = owner(&mut f, alice, RATED);
    let rating = RatingData::builtin();
    let sigma = rating.score(RATED);
    let top = i64::from(rating.depth(sigma));
    let name = f.host.shown_owner(alice).unwrap().1;

    // Placed in the own lot: its spawn's 0x3b4 off the prefab's defaults in field order (O, the
    // placement keys), own 0x2f0 f1 {now, 0.0}; the item spent.
    let gateway = place(&mut f, PRIVATE, CELL).unwrap();
    let placed = drain(&mut to_alice);
    let state = deltas(&placed, gateway.0, gw::GATEWAY_COMPONENT);
    assert_eq!(state.len(), 1);
    let fields = f.host.gateway_fields(gateway).unwrap().clone();
    assert_eq!(fields.placed(), [1, 2, 4, 5, 6, 7, 10, 11, 12, 15, 16, 17]);
    assert_eq!(
        (fields.owner, fields.members.clone()),
        (alice.0, vec![alice.0])
    );
    assert_eq!(
        (fields.score, fields.max, fields.depth),
        (sigma, sigma, top)
    );
    assert_eq!(
        (fields.min_depth, fields.min, fields.permission),
        (23, 1150.0, 0)
    );
    assert_eq!(
        (fields.tier, fields.sign.clone()),
        (2, vec!["$SD_Recipes_delve_t2_loottag".to_owned()])
    );
    let body = &state[0];
    assert_eq!(body[..2], [0x1e, 0x16]);
    for keyed in ["60 2e", "c001 04", "8402 00c08f44 9002 00 1e"] {
        assert!(
            body.windows(hex(keyed).len()).any(|w| w == hex(keyed)),
            "{keyed}"
        );
    }
    assert_eq!(deltas(&placed, 41, gw::THROTTLE_COMPONENT).len(), 1);
    let held = |f: &Fixture, item| {
        f.host
            .registry()
            .inventory(SessionId(1))
            .unwrap()
            .count_of(item)
    };
    assert_eq!(held(&f, PRIVATE), 2);
    // The cell: kind 177, not used yet.
    let cell = |f: &Fixture, pos| {
        let instance = f.host.registry().instance(f.hub).unwrap();
        instance.cell_at(build::block_pos(pos), true).unwrap()
    };
    // The used bit (`objects::ANCHOR_USED`).
    let used = 1_u32 << 29;
    assert_eq!((cell(&f, CELL).kind, cell(&f, CELL).data & used), (177, 0));

    // 159-283 ms on: Queued (f0 true) and own 0x7d6 {1: true}.
    let at = Instant::now();
    tick(&mut f, at, 100);
    assert!(drain(&mut to_alice).is_empty());
    tick(&mut f, at, 300);
    let queued = drain(&mut to_alice);
    assert_eq!(
        notices(&queued),
        [(Some(true), gw::QUEUED.to_owned(), vec![])]
    );
    assert_eq!(deltas(&queued, 41, gw::QUEUE_COMPONENT), [flag(true)]);

    // UpdateDepth 23 shows at the matchmaker's tick as run 1's bytes, then Success.
    let id = Param::Int64(gateway.0 as i64);
    let at = Instant::now();
    gateway_event(
        &mut f,
        1,
        net_event::UPDATE_DEPTH,
        &[id.clone(), Param::Int(23)],
        at,
    );
    tick(&mut f, at, 400);
    assert!(drain(&mut to_alice).is_empty());
    tick(&mut f, at, 500);
    let shown = drain(&mut to_alice);
    assert_eq!(
        deltas(&shown, gateway.0, gw::GATEWAY_COMPONENT),
        [hex("1e 24 00c08f44 70 2e 1e")]
    );
    tick(&mut f, at, 750);
    assert_eq!(keys(&drain(&mut to_alice)), [gw::UPDATE_SUCCESS]);
    // The same depth: no answer at all; out of [23, top]: the failure at once.
    let at = Instant::now();
    gateway_event(
        &mut f,
        1,
        net_event::UPDATE_DEPTH,
        &[id.clone(), Param::Int(23)],
        at,
    );
    tick(&mut f, at, 1000);
    assert!(drain(&mut to_alice).is_empty());
    gateway_event(
        &mut f,
        1,
        net_event::UPDATE_DEPTH,
        &[id.clone(), Param::Int(top + 1)],
        at,
    );
    assert_eq!(
        keys(&drain(&mut to_alice)),
        ["$Matchmaker_UpdateQueue_Failure"]
    );

    // UpdateDepth 63 and OnReady before the tick: one update as run 2's bytes, GetReady without
    // f0 to the group, then Success; the tick adds nothing.
    let at = Instant::now();
    gateway_event(
        &mut f,
        1,
        net_event::UPDATE_DEPTH,
        &[id.clone(), Param::Int(63)],
        at,
    );
    gateway_event(
        &mut f,
        1,
        net_event::ON_READY,
        &[id.clone(), Param::Int(63)],
        at,
    );
    tick(&mut f, at, 100);
    assert!(drain(&mut to_alice).is_empty());
    tick(&mut f, at, 130);
    let ready = drain(&mut to_alice);
    let merged = hex("1e 24 00e04445 30 02 70 7e 1e");
    assert_eq!(deltas(&ready, gateway.0, gw::GATEWAY_COMPONENT), [merged]);
    let get_ready = (
        None,
        gw::GET_READY.to_owned(),
        vec![name.clone(), "1".to_owned()],
    );
    assert_eq!(notices(&ready), [get_ready]);
    tick(&mut f, at, 330);
    assert_eq!(keys(&drain(&mut to_alice)), [gw::UPDATE_SUCCESS]);
    tick(&mut f, at, 900);
    assert!(drain(&mut to_alice).is_empty());

    // OnRush: {s4 [], s14} at 92-173 ms; the desk's rush at 192-297; at 241-377 {s8}, the used
    // cell, RemovedFromQueue and ForcedQueueSuccessful, own 0x7d6 {1: false}.
    let at = Instant::now();
    gateway_event(&mut f, 1, net_event::ON_RUSH, std::slice::from_ref(&id), at);
    tick(&mut f, at, 140);
    let rushed = drain(&mut to_alice);
    assert_eq!(deltas(&rushed, gateway.0, gw::GATEWAY_COMPONENT).len(), 1);
    assert!(asked.try_recv().is_err());
    assert!(f.host.gateway_fields(gateway).unwrap().members.is_empty());
    tick(&mut f, at, 250);
    let Ok(Ask::Rush(rush)) = asked.try_recv() else {
        panic!("no rush asked");
    };
    let order = rush.order.clone();
    assert_eq!(
        (order.mode, order.depth, order.score, order.cap),
        (DelveKind::Private, 63, 3150.0, 77)
    );
    assert_eq!(
        (order.gateway, order.hub, order.creator),
        (Some(gateway), Some(f.hub), Some(alice))
    );
    assert_eq!(
        (order.members.clone(), order.forced.clone()),
        (vec![alice], t2_tag())
    );
    let transfer = rush.transfer_at.into_std().duration_since(at).as_millis();
    assert!((2000..=2360).contains(&transfer), "{transfer}");
    tick(&mut f, at, 320);
    let removed = drain(&mut to_alice);
    let launched = deltas(&removed, gateway.0, gw::GATEWAY_COMPONENT);
    assert_eq!(launched, [hex("1e 8001 02 1e")]);
    assert_eq!(keys(&removed), [gw::REMOVED, gw::FORCED]);
    assert_eq!(deltas(&removed, 41, gw::QUEUE_COMPONENT), [flag(false)]);
    assert_eq!(cell(&f, CELL).data & used, used);
    // Every rush asks its group's interaction nothing more.
    let now = Instant::now();
    assert!(
        f.host
            .gateway_interaction(&mut f.store, SessionId(1), gateway, now)
    );
    assert!(drain(&mut to_alice).is_empty());

    // The order's delve: a world of kind 17 whose f28 carries f0 3150, the forced entry, the
    // gateway (the entry's record of it).
    let hosted = (f.host)
        .serve_delve(&mut f.store, &order, 7, crate::tower::now_ms())
        .unwrap();
    assert_eq!(hosted.world.kind, WorldKind::Delve);
    let record =
        crate::protocol::delves::entry::matchmaking(super::super::delves::data(), &order, None);
    let doc = binfab::parse_sections(&record);
    let f28 = &doc.sections[0];
    assert_eq!(f28.get(0), Some(&Value::Fixed32(3150.0_f32.to_bits())));
    let forced = f28.items(1).unwrap();
    assert_eq!(forced.len(), 1);
    assert_eq!(
        forced[0].as_object().unwrap().str(0),
        Some("delve_matchmaker_t2")
    );
    assert_eq!(f28.get(8), Some(&Value::Fixed64(gateway.0)));

    // A Stable Gateway: no selector, its depth its item's (48); Loot is Ready, then Rush.
    let stable = place(&mut f, STABLE, OTHER).unwrap();
    let fields = f.host.gateway_fields(stable).unwrap().clone();
    assert_eq!(
        (fields.min_depth, fields.depth, fields.score, fields.tier),
        (48, 48, 2400.0, 0)
    );
    assert_eq!(fields.placed(), [1, 2, 4, 5, 6, 7, 15, 16, 17]);
    let at = Instant::now();
    tick(&mut f, at, 300);
    drain(&mut to_alice);
    assert!(
        f.host
            .gateway_interaction(&mut f.store, SessionId(1), stable, at)
    );
    tick(&mut f, at, 130);
    let ready = drain(&mut to_alice);
    assert_eq!(
        deltas(&ready, stable.0, gw::GATEWAY_COMPONENT),
        [hex("1e 30 02 1e")]
    );
    assert_eq!(keys(&ready), [gw::GET_READY]);
    let at = Instant::now();
    assert!(
        f.host
            .gateway_interaction(&mut f.store, SessionId(1), stable, at)
    );
    tick(&mut f, at, 250);
    let Ok(Ask::Rush(rush)) = asked.try_recv() else {
        panic!("no rush asked");
    };
    assert_eq!(
        (rush.order.depth, rush.order.score, rush.order.gateway),
        (48, 2400.0, Some(stable))
    );
}

#[test]
fn gateway_group_and_refund_rules() {
    let (mut f, desk, _asked) = gateways();
    let alice = f.account("Alice");
    let mut to_alice = owner(&mut f, alice, RATED);
    let solo = RatingData::builtin().score(RATED);
    let gateway = place(&mut f, PRIVATE, CELL).unwrap();
    tick(&mut f, Instant::now(), 300);
    drain(&mut to_alice);
    let fields = |f: &Fixture| f.host.gateway_fields(gateway).unwrap().clone();
    let now = Instant::now;

    // Bob's Loot joins (Queued, 0x7d6), the group's Σ its s15; again, he leaves.
    let bob = f.account("Bob");
    let (mut to_bob, _) = f.join(2, bob, 42);
    assert!(
        f.host
            .gateway_interaction(&mut f.store, SessionId(2), gateway, now())
    );
    let joined = drain(&mut to_bob);
    assert_eq!(keys(&joined), [gw::QUEUED]);
    assert_eq!(deltas(&joined, 42, gw::QUEUE_COMPONENT).len(), 1);
    assert_eq!(fields(&f).members, [alice.0, bob.0]);
    assert!(fields(&f).max != solo);
    assert!(!deltas(&drain(&mut to_alice), gateway.0, gw::GATEWAY_COMPONENT).is_empty());
    assert!(
        f.host
            .gateway_interaction(&mut f.store, SessionId(2), gateway, now())
    );
    assert_eq!(keys(&drain(&mut to_bob)), [gw::REMOVED]);
    assert_eq!((fields(&f).members, fields(&f).max), (vec![alice.0], solo));
    assert!(
        f.host
            .gateway_interaction(&mut f.store, SessionId(2), gateway, now())
    );
    // A class change keeps him queued.
    f.host.switch_class(&mut f.store, SessionId(2), 6).unwrap();
    assert!(!keys(&drain(&mut to_bob)).contains(&gw::REMOVED.to_owned()));
    assert_eq!(fields(&f).members, [alice.0, bob.0]);

    // One queued publicly is refused: the desk's one index.
    let carol = f.account("Carol");
    let (mut to_carol, _) = f.join(3, carol, 43);
    desk.link().join(carol, Queue::Public).unwrap();
    assert!(
        f.host
            .gateway_interaction(&mut f.store, SessionId(3), gateway, now())
    );
    assert_eq!(
        keys(&drain(&mut to_carol)),
        ["$Matchmaker_Delve_AlreadyQueued"]
    );
    // Eight is full; the ninth is refused.
    for n in 4..=10_u64 {
        let account = f.account(&format!("Delver{n}"));
        let (mut to, _) = f.join(n, account, 40 + n);
        assert!(
            f.host
                .gateway_interaction(&mut f.store, SessionId(n), gateway, now())
        );
        let answered = keys(&drain(&mut to));
        let expected = if n < 10 {
            gw::QUEUED
        } else {
            "$Matchmaker_Delve_MatchmakerFull"
        };
        assert_eq!(answered, [expected], "{n}");
    }
    let group = fields(&f).members;
    assert_eq!(group.len(), 8);

    // The rush takes the eight; each leaves the index and takes +1 on its throttle.
    let id = Param::Int64(gateway.0 as i64);
    let at = now();
    gateway_event(
        &mut f,
        1,
        net_event::ON_READY,
        &[id.clone(), Param::Int(30)],
        at,
    );
    tick(&mut f, at, 130);
    let at = now();
    gateway_event(&mut f, 1, net_event::ON_RUSH, &[id], at);
    tick(&mut f, at, 400);
    assert_eq!(keys(&drain(&mut to_bob)), [gw::GET_READY, gw::REMOVED]);
    let link = desk.link();
    for member in group {
        let member = AccountId(member);
        assert_eq!(link.queue_of(member), None);
        let record = DelveRecord::load(&mut f.store, member).unwrap();
        assert!((record.throttle.level - 1.0).abs() < 0.01, "{member}");
    }
    assert!(fields(&f).launched);

    // The lot picked up and claimed again: the used gateway is gone, never saved.
    f.host
        .remove_cornerstone(&mut f.store, SessionId(1))
        .unwrap();
    tick(&mut f, now(), 0);
    assert!(f.host.gateway_fields(gateway).is_none());
    claim(&mut f);
    let instance = f.host.registry().instance(f.hub).unwrap();
    assert!(instance.object_at(build::block_pos(CELL)).is_none());
    let saved = f.store.cornerstones().latest(alice, 0).unwrap().unwrap();
    assert!(
        !saved
            .fixtures
            .is_some_and(|fixtures| fixtures.to_string().contains(PRIVATE_PLACED))
    );
    drain(&mut to_alice);

    // Past the placer's depth: the refund's line, the item kept, nothing placed.
    assert_eq!(place(&mut f, DEEP, CELL), None);
    assert_eq!(
        keys(&drain(&mut to_alice)),
        ["$SD_Recipes_delve_gateway_t2_refund"]
    );
    let held = f
        .host
        .registry()
        .inventory(SessionId(1))
        .unwrap()
        .count_of(DEEP);
    assert_eq!(held, 1);

    // A full throttle: the gateway stands bricked (s8, s17 1), nobody queued, its owner told the
    // minutes: (35 + 1 - 35)/(35/6000) s = 171 s, 3 minutes.
    let mut record = DelveRecord::load(&mut f.store, alice).unwrap();
    record.throttle.at_ms = crate::tower::now_ms();
    record.throttle.level = 35.0;
    record.save(&mut f.store, alice).unwrap();
    let bricked = place(&mut f, PRIVATE, CELL).unwrap();
    let shown = f.host.gateway_fields(bricked).unwrap().clone();
    assert_eq!(
        (shown.permission, shown.launched, shown.members.len()),
        (1, true, 0)
    );
    let name = f.host.shown_owner(alice).unwrap().1;
    let throttled = (
        Some(true),
        "$WorldAccessDenied_Throttled_DelveMatchmaker".to_owned(),
        vec![name, "3".to_owned()],
    );
    assert_eq!(notices(&drain(&mut to_alice)), [throttled]);
    tick(&mut f, now(), 400);
    assert!(keys(&drain(&mut to_alice)).is_empty());
}

/// A gateway's item comes back when it goes before its rush went out: with its lot as its owner
/// leaves or picks the lot up, or broken by hand. Once the desk has the rush, it does not.
#[test]
fn unlaunched_gateway_gives_its_item_back() {
    let (mut f, desk, mut asked) = gateways();
    let alice = f.account("Alice");
    let _to = owner(&mut f, alice, RATED);
    let held = |f: &Fixture| {
        let bag = f.host.registry().inventory(SessionId(1)).unwrap();
        bag.count_of(PRIVATE)
    };
    place(&mut f, PRIVATE, CELL).unwrap();
    assert_eq!(held(&f), 2);
    f.host.leave(&mut f.store, SessionId(1));
    let _to = f.join(1, alice, 41);
    assert_eq!(held(&f), 3);

    f.step(1, [40.0, 0.0, 0.0]);
    claim(&mut f);
    place(&mut f, PRIVATE, CELL).unwrap();
    f.host
        .remove_cornerstone(&mut f.store, SessionId(1))
        .unwrap();
    assert_eq!(held(&f), 3);

    // Broken `ms` after the rush, which goes to the desk at 244 ms.
    claim(&mut f);
    let mut broken_after = |ms| {
        let gateway = place(&mut f, PRIVATE, CELL).unwrap();
        let id = Param::Int64(gateway.0 as i64);
        let at = Instant::now();
        gateway_event(
            &mut f,
            1,
            net_event::ON_READY,
            &[id.clone(), Param::Int(63)],
            at,
        );
        tick(&mut f, at, 130);
        let at = Instant::now();
        gateway_event(&mut f, 1, net_event::ON_RUSH, &[id], at);
        tick(&mut f, at, ms);
        let destroy = BuildRequest::Destroy { pos: CELL };
        f.host.build(&mut f.store, SessionId(1), destroy, at);
        tick(&mut f, at, 400);
        assert!(f.host.gateway_fields(gateway).is_none());
        assert_eq!(desk.link().queue_of(alice), None);
        let record = DelveRecord::load(&mut f.store, alice).unwrap();
        let rushed = matches!(asked.try_recv(), Ok(Ask::Rush(_)));
        (rushed, record.throttle.level > 0.5, held(&f))
    };
    assert_eq!(broken_after(140), (false, false, 3));
    assert_eq!(broken_after(250), (true, true, 2));
}
