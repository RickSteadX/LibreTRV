//! Other players end to end, built by troved into the harness's synthetic entry: two trove-client
//! sessions each receive the other's entity in `WORLD_PLAYER_FULL_DATA`, its own entity less what
//! only its owner gets (docs/refactor.md steps 2.4 and 2.5): the 130 components in the official
//! order, with the other's entity id, name, class, position, facing, current health and the
//! ability ids its own entity got, deflated at level 1, never finished, every component parsing
//! with trove-content's binfab parser. A class switch reaches the other as the switch's
//! components in the official update's order, the ability bar first and the class progression
//! after the class inventory, the animation, the rig and the equipment, naming the abilities the
//! switcher's own update names. Every value is made up.

mod support;

use std::time::Duration;

use trove_client::{Event, Movement, NetEvent, NetParam, Vec3};
use trove_codec::RawMessage;
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::typed::Message;
use trove_entity::{ComponentView, EntityView, UpdateView, Val};
use trove_store::{Actor, ProfileMeta, Store};
use trove_world::data::Data;
use troved::ClassNumbering;
use troved::world::content::{BaseStats, OWN_COMPONENTS};
use troved::world::tables;

use support::e2e::*;
use support::entry::shown_entity;
use support::*;

const GLYPH_A: u64 = 900_000_000_000_711;
const GLYPH_B: u64 = 900_000_000_000_712;
const ALPHA: &str = "Zq Alpha";
const BETA: &str = "Zq Beta";
/// A fresh account's class: the adventurer.
const ADVENTURER: i64 = 9;
/// Another class: the ice mage.
const ICEMAGE: i64 = 6;
/// The components a class switch rewrites, in the official update's order: the ability bar, the
/// animation set, the rig, the equipment, the class progression, then the head's scale. The
/// class inventory stays as it is: every class's gear is held at once.
const SWITCH_ORDER: [u64; 6] = [0x194, 0x52, 0x50, 0x84, 0x14, 0x178];

fn admin_actor() -> Actor {
    Actor::Admin { uid: 0, pid: 1 }
}

/// Allows `glyph` as `name` and skips its import, straight in the store; returns its id.
fn allow(store: &mut Store, glyph: u64, name: &str) -> trove_store::AccountId {
    let id = store
        .accounts()
        .allow(admin_actor(), &glyph.to_string(), Some(name))
        .unwrap()
        .id;
    store.import().skip(admin_actor(), id).unwrap();
    id
}

/// The ids of the entities the slots of an ability bar or a class inventory build from their
/// prefabs, in slot order.
fn prefab_ids(component: &ComponentView<'_>) -> Vec<i64> {
    let Some(Val::List(slots)) = component.get(0, 0) else {
        return Vec::new();
    };
    slots
        .iter()
        .filter_map(|slot| match slot {
            Val::Obj(obj) => match obj.get(0, 0) {
                Some(Val::Prefab { id, .. }) => Some(*id),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// A player's own entity as its `WORLD_LOCAL_PLAYER_LOADED` carried it: its id and the ids of
/// the abilities its bar builds.
struct Own {
    id: i64,
    abilities: Vec<i64>,
}

/// Logs `glyph` in through a tap of its own; returns the session, its own entity and the tap.
async fn enter(harness: &Harness, glyph: u64) -> (trove_client::Session, Own, Tap) {
    let tap = Tap::start(harness, untouched()).await;
    let session = login_with(tap.as_addr(), client_config(glyph)).await;
    let loaded = tap
        .first(
            Leg::World,
            Dir::ToClient,
            wire::WorldLocalPlayerLoaded::TYPE_ID,
        )
        .expect("a WORLD_LOCAL_PLAYER_LOADED");
    let blob = loaded.field(2).unwrap().value.as_bytes().unwrap();
    assert_eq!(trove_entity::rules::check_own_player(blob), []);
    let entity = EntityView::parse(blob).unwrap();
    let own = Own {
        id: entity.id(),
        abilities: prefab_ids(entity.component(0x194).unwrap()),
    };
    (session, own, tap)
}

/// Waits until `session` is shown player `entity`; returns the event and the message the tap saw.
async fn arrival(
    session: &mut trove_client::Session,
    tap: &Tap,
    entity: u64,
) -> (Event, RawMessage) {
    let event = session
        .wait_for_event(
            TIMEOUT,
            |event| matches!(event, Event::PlayerArrived { entity_id, .. } if *entity_id == entity),
        )
        .await
        .unwrap_or_else(|error| panic!("no arrival of {entity}: {error}"));
    let full = tap
        .messages(Leg::World, Dir::ToClient)
        .into_iter()
        .find(|message| {
            message.type_id == wire::WorldPlayerFullData::TYPE_ID
                && message.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(entity))
        })
        .expect("the tap saw the arrival");
    (event, full)
}

/// The entity of a `WORLD_PLAYER_FULL_DATA`, inflated.
fn inflated(full: &RawMessage) -> Vec<u8> {
    troved::reading::read_zlib_unfinished(full.field(1).unwrap().value.as_bytes().unwrap()).unwrap()
}

/// `SetInput` with `yaw` as its second parameter, as the client sends it every 0.25 s.
fn set_input(yaw: f32) -> NetEvent {
    NetEvent {
        name: "SetInput".to_owned(),
        params: vec![
            NetParam::F32(0.0),
            NetParam::F32(yaw),
            NetParam::Int(1),
            NetParam::F32(1.0),
            NetParam::F32(0.0),
        ],
        constant: Some(18),
    }
}

/// `session` turns to yaw 1 and walks `to`; then a little wait for the world host to take both.
async fn turn_and_walk(session: &mut trove_client::Session, to: Vec3) {
    session.send_net_event(&set_input(1.0)).await.unwrap();
    session
        .send_movement(&Movement {
            position: to,
            velocity: Vec3::new(0.0, 0.0, 0.0),
        })
        .await
        .unwrap();
    drain_until(
        session,
        tokio::time::Instant::now() + Duration::from_millis(300),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_built_players_receive_each_others_projected_entity() {
    // Beta was last an ice mage; Alpha is new, an adventurer.
    let classes = ClassNumbering::observed(&tables::placeholder().classes);
    let icemage = classes.class(ICEMAGE).unwrap();
    let mut harness = Harness::start_with(Options {
        prepare: Some(Box::new(move |store: &mut Store| {
            allow(store, GLYPH_A, ALPHA);
            let beta = allow(store, GLYPH_B, BETA);
            store
                .profile()
                .upsert_profile_meta_local(
                    beta,
                    &ProfileMeta {
                        active_class_id: Some(icemage.0),
                        extra: None,
                    },
                )
                .unwrap();
        })),
        ..Options::default()
    })
    .await;

    // Alpha enters, walks and turns before Beta comes.
    let (mut a, own_a, tap_a) = enter(&harness, GLYPH_A).await;
    let entity_a = a.own_entity_id().unwrap();
    let at_a = Vec3::new(61.5, 85.0, 62.25);
    turn_and_walk(&mut a, at_a).await;
    let (mut b, own_b, tap_b) = enter(&harness, GLYPH_B).await;
    let entity_b = b.own_entity_id().unwrap();

    // Beta is shown Alpha: her id, name, class, where she stands and faces, her health, and the
    // ability ids her own entity got, in all 130 components of the official order.
    let (event, full) = arrival(&mut b, &tap_b, entity_a).await;
    let shown = shown_entity(&full);
    assert!(shown.parses, "every component parses: {shown:?}");
    assert_eq!(shown.id, own_a.id);
    let order: Vec<u64> = OWN_COMPONENTS.iter().map(|(wire, _)| *wire).collect();
    assert_eq!(shown.components, order);
    assert_eq!(shown.name.as_deref(), Some(ALPHA));
    assert_eq!(shown.class, Some(ADVENTURER));
    assert_eq!(shown.position, Some([at_a.x, at_a.y, at_a.z]));
    assert!((shown.yaw.unwrap() - 1.0).abs() < 1e-5, "{shown:?}");
    assert_eq!(
        shown.health,
        Some(f64::from(BaseStats::of(Data::builtin()).max_health())),
        "full health"
    );
    // trove-client reads the position from it too.
    assert!(matches!(
        event,
        Event::PlayerArrived { position: Some(p), is_self: false, .. } if p == at_a
    ));
    // What only Alpha gets is not in it: the levels and owned classes of 0x14, the energy of
    // 0x02, the blocks of 0x192. The abilities are those of her own entity.
    let blob = inflated(&full);
    let others = EntityView::parse(&blob).unwrap();
    assert_eq!(others.component(0x14).unwrap().fields(0), [2]);
    assert_eq!(others.component(0x02).unwrap().fields(0), [22]);
    assert_eq!(others.component(0x192).unwrap().body(), [0x1e]);
    let abilities = prefab_ids(others.component(0x194).unwrap());
    assert!(!abilities.is_empty());
    assert_eq!(abilities, own_a.abilities);

    // Alpha is shown Beta, an ice mage on the spawn, the abilities his own entity got.
    let (_, full) = arrival(&mut a, &tap_a, entity_b).await;
    let shown = shown_entity(&full);
    assert!(shown.parses);
    assert_eq!(shown.id, own_b.id);
    assert_eq!(shown.components, order);
    assert_eq!(shown.name.as_deref(), Some(BETA));
    assert_eq!(shown.class, Some(ICEMAGE));
    assert_eq!(shown.position, Some([63.5, 85.0, 64.5]));
    assert_eq!(shown.yaw, Some(0.0));
    let blob = inflated(&full);
    let others = EntityView::parse(&blob).unwrap();
    assert_eq!(
        prefab_ids(others.component(0x194).unwrap()),
        own_b.abilities
    );
    assert_ne!(own_a.abilities, own_b.abilities);

    drop((a, b));
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_class_switch_leads_with_the_bar_then_the_class() {
    let harness = Harness::start().await;
    harness.allow_and_skip(GLYPH_A, ALPHA).await;
    harness.allow_and_skip(GLYPH_B, BETA).await;
    let (mut a, _, tap_a) = enter(&harness, GLYPH_A).await;
    let (mut b, own_b, tap_b) = enter(&harness, GLYPH_B).await;
    let entity_b = b.own_entity_id().unwrap();
    arrival(&mut a, &tap_a, entity_b).await;

    // Beta switches to the ice mage; Alpha learns of it from an update of Beta's entity, and
    // trove-client reads the class in the official form.
    b.switch_class(ICEMAGE).await.unwrap();
    let changed = a
        .wait_for_event(TIMEOUT, |event| {
            matches!(event, Event::ClassChanged { entity_id, .. } if *entity_id == entity_b)
        })
        .await
        .unwrap();
    assert!(matches!(
        changed,
        Event::ClassChanged {
            class: Some(ICEMAGE),
            is_self: false,
            ..
        }
    ));
    let update_of = |tap: &Tap| {
        tap.messages(Leg::World, Dir::ToClient)
            .into_iter()
            .rev()
            .find(|message| {
                troved::reading::parse_class_update(message).map(|(entity, _)| entity)
                    == Some(entity_b)
            })
            .expect("the class switch's update")
    };
    let seen = update_of(&tap_a);
    assert_eq!(
        troved::reading::parse_class_update(&seen),
        Some((entity_b, ICEMAGE))
    );
    let run = seen.field(1).unwrap().value.as_bytes().unwrap();
    let seen = UpdateView::parse(run).unwrap();
    assert_eq!(seen.wires().collect::<Vec<_>>(), SWITCH_ORDER);
    let class = seen.component(0x14).unwrap();
    assert_eq!(
        (class.fields(0), class.field(2)),
        (vec![2], Some(Val::Int(ICEMAGE)))
    );

    // Beta's own update comes in the same order, with the whole class progression, and both
    // name the same new abilities, none of those his entry gave him.
    wait_for_record(&tap_b, "Beta's own update", |_| {
        tap_b
            .messages(Leg::World, Dir::ToClient)
            .iter()
            .any(|message| troved::reading::parse_class_update(message).is_some())
    })
    .await;
    let own = update_of(&tap_b);
    let run = own.field(1).unwrap().value.as_bytes().unwrap();
    let own = UpdateView::parse(run).unwrap();
    assert_eq!(own.wires().collect::<Vec<_>>(), SWITCH_ORDER);
    assert!(own.component(0x14).unwrap().fields(0).len() > 1);
    let abilities = prefab_ids(own.component(0x194).unwrap());
    assert_eq!(abilities, prefab_ids(seen.component(0x194).unwrap()));
    assert!(abilities.iter().all(|id| !own_b.abilities.contains(id)));

    drop((a, b));
    harness.wait_for_sessions(0).await;
}
