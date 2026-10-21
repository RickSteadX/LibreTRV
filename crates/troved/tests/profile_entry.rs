//! The generic profile end to end (docs/showcase.md, P3): a synthetic shared hub entry
//! (`troveps-world-entry/2`) and profile template loaded into troved; two trove-client sessions
//! each receive their own entity rendered for them, with their own entity id, name, class and
//! ability ids; the starter class is owned from the first join; `account.reset_profile` is
//! refused while the account is online, wipes it afterwards, and the next login starts from the
//! starter again. Every value is made up.

mod support;

use std::sync::Arc;
use std::time::Duration;

use trove_admin::results::ProfileResetReport;
use trove_admin::{AccountRef, AccountResetProfileParams, AdminError, ClientError, Request};
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::typed::Message;
use trove_store::{Actor, ProfileMeta, RESET_ACTION, Store};
use troved::ClassNumbering;
use troved::world::content::{AssembledEntryContent, CapturedEntryContent, ProfileTemplate};
use troved::world::tables;

use support::e2e::*;
use support::profile::*;
use support::*;

const GLYPH_A: u64 = 900_000_000_000_611;
const GLYPH_B: u64 = 900_000_000_000_612;
const ALPHA: &str = "Zq Alpha";
const BETA: &str = "Zq Beta";
/// A class other than the starter: icemage.
const OTHER: i64 = 6;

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

/// Logs `glyph` in through a tap of its own; returns the session and the own entity its
/// `WORLD_LOCAL_PLAYER_LOADED` carried.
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

async fn reset(
    harness: &Harness,
    account: u64,
    confirm: bool,
) -> Result<ProfileResetReport, ClientError> {
    harness
        .admin()
        .await
        .call_as(&Request::AccountResetProfile(AccountResetProfileParams {
            account: AccountRef(trove_admin::AccountId(account)),
            confirm,
        }))
        .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_player_gets_its_own_entity_and_a_reset_starts_over() {
    let dir = tempfile::tempdir().unwrap();
    let (shared_path, template_path) = write_pair(dir.path(), b"zq.template.marker.e2e", true);
    let shared = Arc::new(CapturedEntryContent::load(&shared_path).unwrap());
    let template = Arc::new(ProfileTemplate::load(&template_path).unwrap());
    let content = AssembledEntryContent::new(shared, template).unwrap();

    // Beta played before: it owns the starter and icemage, and was last an ice mage.
    let classes = ClassNumbering::observed(&tables::placeholder().classes);
    let icemage = classes.class(OTHER).unwrap();
    let ids = Arc::new(std::sync::Mutex::new(None));
    let prepared = Arc::clone(&ids);
    let mut harness = Harness::start_with(Options {
        content: Some(Arc::new(content)),
        prepare: Some(Box::new(move |store: &mut Store| {
            let alpha = allow(store, GLYPH_A, ALPHA);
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
            *prepared.lock().unwrap() = Some((alpha, beta));
        })),
        ..Options::default()
    })
    .await;
    let (alpha, beta) = ids.lock().unwrap().unwrap();

    let (mut session_a, own_a, _tap_a) = enter(&harness, GLYPH_A).await;
    let (session_b, own_b, _tap_b) = enter(&harness, GLYPH_B).await;

    // Each own entity is the player's: its id, name and class.
    assert_eq!(
        own_a.id,
        i64::try_from(session_a.own_entity_id().unwrap()).unwrap()
    );
    assert_eq!(
        own_b.id,
        i64::try_from(session_b.own_entity_id().unwrap()).unwrap()
    );
    assert_ne!(own_a.id, own_b.id);
    assert!(u64::try_from(own_a.id).unwrap() > CAPTURED_OWN);
    assert_eq!((own_a.name.as_str(), own_a.class), (ALPHA, STARTER));
    assert_eq!((own_b.name.as_str(), own_b.class), (BETA, OTHER));
    // The client reads its position from the own entity's transform: troved's spawn, not the
    // template's zeros.
    let position = session_a
        .own_position()
        .expect("a position in the own entity");
    assert!(position.y > 0.0, "{position:?}");

    // Fresh ability ids for each: none of the template's, none shared, none a player's.
    assert_eq!(own_a.embedded.len(), 3);
    assert_eq!(own_b.embedded.len(), 3);
    let mut all: Vec<i64> = own_a
        .embedded
        .iter()
        .chain(&own_b.embedded)
        .copied()
        .collect();
    all.extend([own_a.id, own_b.id]);
    let distinct: std::collections::HashSet<i64> = all.iter().copied().collect();
    assert_eq!(distinct.len(), all.len(), "{all:?}");
    assert!(all.iter().all(|id| !ABILITY_IDS.contains(id)), "{all:?}");

    // Alpha cannot switch to a class it does not own; the starter is owned since its first join.
    session_a.switch_class(OTHER).await.unwrap();
    let events = drain_until(
        &mut session_a,
        tokio::time::Instant::now() + Duration::from_millis(300),
    )
    .await;
    assert!(
        !events.iter().any(|event| matches!(
            event,
            trove_client::Event::ClassChanged {
                is_self: true,
                class: Some(OTHER),
                ..
            }
        )),
        "{events:?}"
    );

    // The wipe: refused without confirm and while the account is online.
    let refused = reset(&harness, beta.0 as u64, false).await.unwrap_err();
    assert!(
        matches!(&refused, ClientError::Rpc(error) if error.code == AdminError::INVALID_PARAMS),
        "{refused}"
    );
    let refused = reset(&harness, beta.0 as u64, true).await.unwrap_err();
    let ClientError::Rpc(error) = &refused else {
        panic!("{refused}");
    };
    assert_eq!(error.code, AdminError::INVALID_STATE, "{error}");
    assert!(error.message.contains("online"), "{error}");
    assert!(!error.message.contains(BETA), "{error}");

    // Once Beta logged out, it works; its next login starts from the starter.
    session_b.close().await;
    harness.wait_for_sessions(1).await;
    let report = reset(&harness, beta.0 as u64, true).await.unwrap();
    assert_eq!(report.account.id, trove_admin::AccountId(beta.0 as u64));
    assert_eq!(report.removed.get("collections"), Some(&2));
    assert_eq!(report.removed.get("profile_meta"), Some(&1));
    let (session_b, own_b, _tap_b) = enter(&harness, GLYPH_B).await;
    assert_eq!((own_b.name.as_str(), own_b.class), (BETA, STARTER));

    session_a.close().await;
    session_b.close().await;
    harness.wait_for_sessions(0).await;
    harness.stop().await;

    // The store: the starter seeded at each first join, the snapshot and the audit row.
    let mut store = Store::open(&harness.db_path).unwrap();
    assert_eq!(
        store.profile().owned_classes(alpha).unwrap(),
        ["gunslinger"]
    );
    assert_eq!(store.profile().owned_classes(beta).unwrap(), ["gunslinger"]);
    let snapshots = store.profile().snapshots(beta).unwrap();
    let snapshot = snapshots.last().unwrap();
    assert_eq!(snapshot.id, report.snapshot);
    assert!(snapshot.snapshot_json.contains("icemage"));
    let rows = store.audit().tail(100, Some(RESET_ACTION)).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].target.as_deref(),
        Some(format!("account:{}", beta.0).as_str())
    );
    assert!(rows[0].actor.is_admin());
}
