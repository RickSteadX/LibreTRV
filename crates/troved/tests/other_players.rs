//! Other players end to end (docs/showcase.md, P4): with the generic profile, two trove-client
//! sessions each receive the other's full entity in `WORLD_PLAYER_FULL_DATA`, rendered from a
//! synthetic profile template and stub file, with the other's entity id, name, class, position,
//! facing, health and the ability ids its own entity got; the entity is deflated at level 1,
//! never finished, and every component parses with trove-content's binfab parser. A class switch
//! reaches the other as an update of the ability bar and the class. Without a template the
//! minimal entity stays. Every value is made up.

mod support;

use std::sync::Arc;
use std::time::Duration;

use trove_client::{Event, Movement, NetEvent, NetParam, Vec3};
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::typed::Message;
use trove_store::{Actor, ProfileMeta, Store};
use troved::ClassNumbering;
use troved::world::content::{
    AssembledEntryContent, CapturedEntryContent, ComponentStubs, ProfileTemplate,
};
use troved::world::tables;

use support::e2e::*;
use support::profile::*;
use support::*;

const GLYPH_A: u64 = 900_000_000_000_711;
const GLYPH_B: u64 = 900_000_000_000_712;
const ALPHA: &str = "Zq Alpha";
const BETA: &str = "Zq Beta";
/// A class other than the starter: icemage.
const OTHER: i64 = 6;
const TEMPLATE_MARKER: &[u8] = b"zq.template.marker.others";
const STUB_MARKER: &[u8] = b"zq.stub.marker.others";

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

/// Logs `glyph` in through a tap of its own; returns the session, the own entity its
/// `WORLD_LOCAL_PLAYER_LOADED` carried, and the tap.
async fn enter(harness: &Harness, glyph: u64) -> (trove_client::Session, OwnEntity, Tap) {
    let tap = Tap::start(harness, untouched()).await;
    let session = login_with(tap.as_addr(), client_config(glyph)).await;
    let loaded = tap
        .first(
            Leg::World,
            Dir::ToClient,
            wire::WorldLocalPlayerLoaded::TYPE_ID,
        )
        .expect("a WORLD_LOCAL_PLAYER_LOADED");
    (session, own_entity(&loaded), tap)
}

/// Waits until `session` is shown player `entity`; returns the event and the message the tap saw.
async fn arrival(
    session: &mut trove_client::Session,
    tap: &Tap,
    entity: u64,
) -> (Event, trove_codec::RawMessage) {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_players_receive_each_others_full_entity() {
    let dir = tempfile::tempdir().unwrap();
    let (shared_path, template_path) = write_pair(dir.path(), TEMPLATE_MARKER, true);
    let stubs_path = write_stubs(dir.path(), STUB_MARKER);
    let shared = Arc::new(CapturedEntryContent::load(&shared_path).unwrap());
    let template = Arc::new(ProfileTemplate::load(&template_path).unwrap());
    let stubs = ComponentStubs::load(&stubs_path).unwrap();
    let content = AssembledEntryContent::new(shared, template)
        .unwrap()
        .with_stubs(&stubs)
        .unwrap();
    let summary = content.others().summary().clone();
    assert_eq!((summary.components, summary.from_stubs), (7, 2));

    // Beta owns the starter and icemage, and was last an ice mage.
    let classes = ClassNumbering::observed(&tables::placeholder().classes);
    let icemage = classes.class(OTHER).unwrap();
    let mut harness = Harness::start_with(Options {
        content: Some(Arc::new(content)),
        prepare: Some(Box::new(move |store: &mut Store| {
            allow(store, GLYPH_A, ALPHA);
            let beta = allow(store, GLYPH_B, BETA);
            for key in ["gunslinger", "icemage"] {
                store.profile().grant_class_local(beta, key).unwrap();
            }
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
    // ability ids her own entity got; the private components are the strangers' stubs.
    let (event, full) = arrival(&mut b, &tap_b, entity_a).await;
    let shown = shown_entity(&full);
    assert!(shown.parses, "every component parses: {shown:?}");
    assert_eq!(shown.id, own_a.id);
    assert_eq!(
        shown.components,
        [0x00, 0x02, 0x14, 0x2e, 0x194, 0x30, 0x84]
    );
    assert_eq!(shown.name.as_deref(), Some(ALPHA));
    assert_eq!(shown.class, Some(STARTER));
    assert_eq!(shown.position, Some([at_a.x, at_a.y, at_a.z]));
    assert!((shown.yaw.unwrap() - 1.0).abs() < 1e-5, "{shown:?}");
    assert_eq!(shown.health, Some(HEALTH));
    assert_eq!(shown.embedded, own_a.embedded);
    assert_eq!(shown.embedded.len(), 3);
    // trove-client reads the position from it too.
    assert!(matches!(
        event,
        Event::PlayerArrived { position: Some(p), is_self: false, .. } if p == at_a
    ));
    let blob =
        troved::protocol::read_zlib_unfinished(full.field(1).unwrap().value.as_bytes().unwrap())
            .unwrap();
    let has = |needle: &[u8]| blob.windows(needle.len()).any(|w| w == needle);
    assert!(has(STUB_MARKER), "the stub of 0x84");
    assert!(
        !has(TEMPLATE_MARKER),
        "the template's 0x84 is not sent to others"
    );
    assert!(!has(&CAPTURED_OWN.to_le_bytes()), "no captured own id");

    // Alpha is shown Beta, an ice mage on the spawn.
    let (_, full) = arrival(&mut a, &tap_a, entity_b).await;
    let shown = shown_entity(&full);
    assert!(shown.parses);
    assert_eq!(shown.id, own_b.id);
    assert_eq!(shown.name.as_deref(), Some(BETA));
    assert_eq!(shown.class, Some(OTHER));
    assert_eq!(shown.position, Some([63.5, 85.0, 64.5]));
    assert_eq!(shown.yaw, Some(0.0));
    assert_eq!(shown.embedded, own_b.embedded);
    assert_ne!(own_a.embedded, own_b.embedded);

    // Beta switches to the starter: Alpha gets an update of Beta's ability bar (Beta's ids) and
    // class, and trove-client reads the class in the official form.
    b.switch_class(STARTER).await.unwrap();
    let changed = a
        .wait_for_event(TIMEOUT, |event| {
            matches!(event, Event::ClassChanged { entity_id, .. } if *entity_id == entity_b)
        })
        .await
        .unwrap();
    assert!(matches!(
        changed,
        Event::ClassChanged {
            class: Some(STARTER),
            is_self: false,
            ..
        }
    ));
    let update = tap_a
        .messages(Leg::World, Dir::ToClient)
        .into_iter()
        .rev()
        .find(|message| troved::protocol::parse_class_update(message).is_some())
        .expect("the class update");
    assert_eq!(
        troved::protocol::parse_class_update(&update),
        Some((entity_b, STARTER))
    );
    let run = update.field(1).unwrap().value.as_bytes().unwrap();
    assert_eq!(&run[..2], [0x94, 0x03], "the ability bar first");

    drop((a, b));
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_profile_template_players_see_the_minimal_entity() {
    let harness = Harness::start().await;
    harness.allow_and_skip(GLYPH_A, "Alpha").await;
    harness.allow_and_skip(GLYPH_B, "Bravo").await;
    let tap_a = Tap::start(&harness, untouched()).await;
    let mut a = login_with(tap_a.as_addr(), client_config(GLYPH_A)).await;
    let b = login(&harness, GLYPH_B).await;
    let entity_b = b.own_entity_id().unwrap();
    let (_, full) = arrival(&mut a, &tap_a, entity_b).await;
    let shown = shown_entity(&full);
    assert!(shown.parses, "{shown:?}");
    // Transform and class only: no name, no health, no abilities.
    assert_eq!(shown.components, [0x2e, 0x14]);
    assert_eq!(shown.position, Some([63.5, 85.0, 64.5]));
    assert_eq!(shown.yaw, Some(0.0));
    assert!(shown.name.is_none() && shown.health.is_none() && shown.embedded.is_empty());
    drop((a, b));
    harness.wait_for_sessions(0).await;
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
