//! The official tutorial for new accounts (`world.tutorial`): a brand-new account names itself at
//! its first login and is sent to a tutorial world, `$Tutorial`, world kind 0, until its tutorial
//! is done; an account made before goes where it always went.

mod support;

use std::sync::Arc;

use libretrv_admin::{AccountAllowParams, GlyphAccountId, ImportSkipParams, Request};
use libretrv_admin::{AccountRef, results::AccountSummary, results::ImportStatus};
use libretrv_client::{ClientConfig, Event, TestIdentity};
use libretrv_store::auth::{CodeKind, NewCode, digest};
use libretrv_store::{Actor, Store};
use libretrv_world::new_start::NewStart;

use support::e2e::{client_config, config_for, login_with};
use support::web::post;
use support::*;

/// The synthetic hub entry with the new-account start and the tutorial on, as trvd.yaml's
/// `world.new_account_start` and `world.tutorial` make it.
fn tutorial_entry() -> Arc<libretrvd::HubEntry> {
    let mut start = NewStart::builtin().clone();
    start.tutorial = true;
    let items = &libretrvd::world::tables::placeholder().items;
    let entry = libretrvd::HubEntry::synthetic(None).unwrap();
    Arc::new(entry.with_new_start(start, items))
}

/// Allows `glyph` without a display name, as a sign-up makes an account, and skips its import;
/// returns its local id.
async fn allow_unnamed(harness: &Harness, glyph: u64) -> u64 {
    let mut admin = harness.admin().await;
    let account: AccountSummary = admin
        .call_as(&Request::AccountAllow(AccountAllowParams {
            glyph_account_id: GlyphAccountId::new(glyph.to_string()).unwrap(),
            display_name: None,
        }))
        .await
        .unwrap();
    let _: ImportStatus = admin
        .call_as(&Request::ImportSkip(ImportSkipParams {
            account: AccountRef::Id(account.id),
            confirm: true,
        }))
        .await
        .unwrap();
    account.id.0
}

const TICKET_KEY: [u8; libretrv_codec::SIGNING_KEY_LEN] = [9; libretrv_codec::SIGNING_KEY_LEN];

/// The events the session holds now.
async fn held(player: &mut libretrv_client::Session) -> Vec<Event> {
    let mut events = Vec::new();
    while let Ok(Some(event)) = player.poll_event(tokio::time::Instant::now()).await {
        events.push(event);
    }
    events
}

/// `glyph`'s client, typing `names` in turn at the name prompt.
fn naming(glyph: u64, names: &[&str]) -> ClientConfig {
    let mut config = client_config(glyph);
    config.names = names.iter().map(|name| (*name).to_owned()).collect();
    config
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_account_begins_in_the_tutorial_and_an_older_one_in_the_hub() {
    let (newcomer, veteran) = (900_000_000_000_901, 900_000_000_000_902);
    // The veteran was made before the tutorial: it holds an item, so it is no fresh account.
    let prepare: Prepare = Box::new(move |store: &mut Store| {
        let admin = Actor::Admin { uid: 1, pid: 1 };
        let account = store
            .accounts()
            .allow(admin, &veteran.to_string(), Some("Veteran"))
            .unwrap();
        store.import().skip(admin, account.id).unwrap();
        let block = libretrv_store::ItemRow {
            container: 3,
            slot: 0,
            prefab: "placeable/block/primal/grey".to_owned(),
            count: 1,
            data: None,
        };
        store.items().write(account.id, &[block], &[]).unwrap();
    });
    let harness = Harness::start_with(Options {
        content: Some(tutorial_entry()),
        prepare: Some(prepare),
        ..Options::default()
    })
    .await;

    // The newcomer holds nothing: its login goes to a tutorial world, no kind on the assignment,
    // kind 0 (OBSERVED).
    allow_unnamed(&harness, newcomer).await;
    let player = login_with(harness.as_addr(), naming(newcomer, &["Newbie"])).await;
    assert_eq!(player.world_kind(), None, "a tutorial world");
    let tutorials: Vec<_> = (harness.server().worlds().into_iter())
        .filter(|world| world.kind == libretrv_store::WorldKind::Tutorial)
        .collect();
    assert_eq!(tutorials.len(), 1, "one tutorial world, made for the login");
    assert_eq!(
        player.world_id(),
        Some(libretrvd::protocol::wire_world_id(tutorials[0].id))
    );
    player.close().await;

    // Its tutorial still pending, its next login goes back there.
    let again = login_with(harness.as_addr(), client_config(newcomer)).await;
    assert_eq!(again.world_kind(), None, "the tutorial again");
    again.close().await;

    // The veteran keeps its name and goes to the hub, as before.
    let hub = login_with(harness.as_addr(), client_config(veteran)).await;
    assert_eq!(hub.world_kind(), Some(10), "the hub");
    hub.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_account_names_itself_and_enters_the_tutorial() {
    let newcomer = 900_000_000_000_903;
    let prepare: Prepare = Box::new(|store: &mut Store| {
        let admin = Actor::Admin { uid: 1, pid: 1 };
        let account = store
            .accounts()
            .allow(admin, "900000000000904", Some("Veteran"));
        store.import().skip(admin, account.unwrap().id).unwrap();
    });
    let harness = Harness::start_with(Options {
        content: Some(tutorial_entry()),
        prepare: Some(prepare),
        ..Options::default()
    })
    .await;

    // A name another account holds is refused, letter case aside; the next is taken, and the login
    // goes on to the tutorial world (OBSERVED: the name prompt before the world assignment).
    let id = allow_unnamed(&harness, newcomer).await;
    let mut player = login_with(harness.as_addr(), naming(newcomer, &["veteran", "Newbie"])).await;
    let events = held(&mut player).await;
    let refused = events
        .iter()
        .position(|e| matches!(e, Event::NameRefused { code: 1 }));
    let taken = events.iter().position(|e| *e == Event::NameAccepted);
    assert!(refused.is_some() && taken > refused, "{events:?}");
    assert_eq!(player.world_kind(), None, "a tutorial world");
    let mut store = Store::open(&harness.db_path).unwrap();
    let named = store.accounts().get(libretrv_store::AccountId(id as i64));
    assert_eq!(
        named.unwrap().unwrap().display_name.as_deref(),
        Some("Newbie")
    );
    player.close().await;

    // Named now, it is not asked again.
    let mut again = login_with(harness.as_addr(), client_config(newcomer)).await;
    assert!(!held(&mut again).await.contains(&Event::NameAccepted));
    again.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_first_login_takes_its_code_in_the_name_box_then_its_name() {
    // An invite, and a Glyph-era account with a setup code that holds an item (no fresh account).
    let veteran = 900_000_000_000_905;
    let prepare: Prepare = Box::new(move |store: &mut Store| {
        let admin = Actor::Admin { uid: 1, pid: 1 };
        let code = |kind, text, account| NewCode {
            kind,
            code: digest(text),
            account,
            uses: 1,
            expires_at: None,
            note: None,
            inviter: None,
            claim: None,
        };
        let invite = code(CodeKind::Invite, "ABCDE23456", None);
        store.auth().create_code(admin, &invite).unwrap();
        let account = store
            .accounts()
            .allow(admin, &veteran.to_string(), Some("Veteran"))
            .unwrap();
        store.import().skip(admin, account.id).unwrap();
        let block = libretrv_store::ItemRow {
            container: 3,
            slot: 0,
            prefab: "placeable/block/primal/grey".to_owned(),
            count: 1,
            data: None,
        };
        store.items().write(account.id, &[block], &[]).unwrap();
        let setup = code(CodeKind::Setup, "WXYZ234567", Some(account.id));
        store.auth().create_code(admin, &setup).unwrap();
    });
    let harness = Harness::start_with(Options {
        content: Some(tutorial_entry()),
        auth: Some(libretrvd::AuthSettings::libre(&TICKET_KEY)),
        prepare: Some(prepare),
        ..Options::default()
    })
    .await;
    let endpoint = harness.auth_addr();
    let first_login = |name: &str, entries: &[&str]| {
        let body = format!("username={name}&password=correct+horse&channel=131");
        let entries: Vec<String> = entries.iter().map(|entry| (*entry).to_owned()).collect();
        async move {
            let asked = post(endpoint, "/auth/v1_2", &body).await;
            assert_eq!(asked.status, 200, "a new name begins a sign-up");
            let mut config = config_for(TestIdentity::issued(&asked.body).unwrap());
            config.names = entries;
            config
        }
    };

    // The box opens with its text; a wrong code is told; the invite is taken and the box asks for
    // the name, and the login goes on to the tutorial. The test client types its next entry at
    // the prompt and at every text, so it runs one entry ahead of the answers.
    let config = first_login("Newbie", &["NOPE", "abcde23456", "Newbie", "spare"]).await;
    let mut player = login_with(harness.as_addr(), config).await;
    let events = held(&mut player).await;
    let named = (events.into_iter())
        .filter(|e| matches!(e, Event::NameRefused { .. } | Event::NameAccepted));
    let refused = Event::NameRefused { code: 1 };
    assert_eq!(
        named.collect::<Vec<_>>(),
        [
            refused.clone(),
            refused.clone(),
            refused,
            Event::NameAccepted
        ],
        "the opening text, the wrong code, the invite taken, the name taken"
    );
    assert_eq!(player.world_kind(), None, "a tutorial world");
    let mut store = Store::open(&harness.db_path).unwrap();
    let login = store.auth().login("Newbie").unwrap().unwrap();
    assert!(!login.is_provisional());
    let named = store.accounts().get(login.account).unwrap().unwrap();
    assert_eq!(named.display_name.as_deref(), Some("Newbie"));
    player.close().await;

    // A setup code in the box moves a new login onto the veteran, which keeps its name and
    // profile and goes to the hub; the sign-up's own account is gone.
    let config = first_login("OldHand", &["wxyz234567", "spare"]).await;
    let begun = store.auth().login("OldHand").unwrap().unwrap().account;
    let mut player = login_with(harness.as_addr(), config).await;
    assert!(held(&mut player).await.contains(&Event::NameAccepted));
    assert_eq!(player.world_kind(), Some(10), "the hub");
    let login = store.auth().login("OldHand").unwrap().unwrap();
    assert_eq!(login.wire_id, veteran);
    assert!(store.accounts().get(begun).unwrap().is_none());
    player.close().await;
}
