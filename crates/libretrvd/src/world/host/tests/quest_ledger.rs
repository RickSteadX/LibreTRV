//! A player's quest record through its one owner (`quest_ledger`): what a completion raises
//! applied to the record it completes on, the record written by its checkpoint and kept through a
//! leave that cannot write, repaired at a join, a count of 0 counting 1, a claim the catalog
//! refuses waiting while its step completes, and a refused request answered.

use std::time::Duration;

use libretrv_content::tables::{Activity, Objective};
use libretrv_store::claims::UNCLAIMED;
use libretrv_world::adventures::{Adventurer, AdventuresData, Event};

use super::adventures::{ID, content as pebbles};
use super::golden_thread::{HUB_STEP, QUBESLY_ID, content as threads, qubesly_spawn};
use super::unsaved::{Blocked, host_on, join};
use super::*;
use crate::world::host::adventures::ADVENTURES_KEY;

/// A host over `content` whose hub entry holds Qubesly 01, and a new-start account.
fn new_player(content: libretrv_world::WorldContent) -> (Fixture, AccountId) {
    let entry = HubEntry::synthetic(None)
        .unwrap()
        .with_spawn(qubesly_spawn());
    let content = Arc::new(content);
    let mut f = Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, content);
    let alice = f.account("Alice");
    let marker = serde_json::json!("103-473");
    let extras = [(libretrv_world::new_start::START_KEY, &marker)];
    f.store.profile().set_extras(alice, &extras).unwrap();
    (f, alice)
}

/// A host over the pebbles' content (`super::adventures`) with no catalog, and its account.
fn uncatalogued(content: libretrv_world::WorldContent) -> (Fixture, AccountId) {
    let entry = Arc::new(HubEntry::synthetic(None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    (f, alice)
}

/// `account`'s stored record, `None` when it does not read.
fn stored(host: &WorldHost, store: &mut Store, account: AccountId) -> Option<Adventurer> {
    host.read_extra::<Adventurer>(store, account, ADVENTURES_KEY)
}

/// D3: the class experience of Qubesly 01's step levels the player past 2 inside its completion;
/// the `classlevel` step held at its level at the join moves with it and completes in the same
/// change, where the completion's own record used to put it back.
#[test]
fn a_completions_level_up_moves_and_completes_the_step_it_reaches() {
    const STEP: &str = "expertise_martialarts_reach";
    let mut content = threads();
    let mut book = Arc::unwrap_or_clone(Arc::clone(&content.activities));
    let step = Activity {
        id: STEP.into(),
        name: "$reach".into(),
        category: 1,
        objective: Objective {
            kind: "classlevel".into(),
            count: 2,
            ..Objective::default()
        },
        ..Activity::default()
    };
    book.by_id.insert(STEP.into(), step);
    book.threads
        .insert("expertise_martialarts".into(), vec![STEP.to_owned()]);
    content.activities = Arc::new(book);
    let (mut f, alice) = new_player(content);
    let session = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let held = |f: &Fixture| f.host.quest_record(session).unwrap().get(STEP).cloned();
    let level = f.host.highest_level(session);
    assert!(level < 2);
    assert_eq!(
        held(&f).map(|held| held.progress),
        Some(level),
        "held at its level"
    );
    f.host.follow_adventures(&mut f.store);
    let subject = i64::try_from(QUBESLY_ID).unwrap();
    f.host.world_interaction(&mut f.store, session, subject, 7);
    f.host.follow_adventures(&mut f.store);
    drain(&mut to_alice);
    assert!(
        f.host.highest_level(session) >= 2,
        "the steps' experience levelled"
    );
    let record = f.host.quest_record(session).unwrap();
    assert!(record.reached(STEP), "{:?}", held(&f));
    let written = stored(&f.host, &mut f.store, alice).unwrap();
    assert!(written.reached(STEP), "written with its change");
}

/// L4: a step that waits in memory is written by its 30 s checkpoint, so a host dropped without
/// a leave keeps it; a leave that cannot write hands the record over with the account's seat,
/// which goes back once the store thread wrote it.
#[test]
fn a_record_outlives_a_dropped_host_and_a_leave_that_cannot_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let (mut a_store, mut a, hub) = host_on(&path, true);
    let (mut s_store, mut s, _) = host_on(&path, false);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let alice = s_store
        .accounts()
        .allow(admin, "test-glyph-alice", Some("Alice"));
    let alice = alice.unwrap().id;
    join(&mut a, &mut a_store, hub.unwrap(), 1, alice);
    let mark = |host: &mut WorldHost, id: &str| {
        let member = host.members.get_mut(&SessionId(1)).unwrap();
        let record = member.quests.as_mut().unwrap().record_mut();
        record.completed.insert(id.to_owned(), 1);
    };
    let kept = |host: &WorldHost, store: &mut Store, id: &str| {
        stored(host, store, alice).is_some_and(|record| record.reached(id))
    };

    mark(&mut a, "qf2_step");
    a.flush_due(&mut a_store, Instant::now());
    assert!(
        !kept(&s, &mut s_store, "qf2_step"),
        "a step waits for its checkpoint"
    );
    a.flush_due(&mut a_store, Instant::now() + Duration::from_secs(31));
    assert!(
        kept(&s, &mut s_store, "qf2_step"),
        "the checkpoint wrote it"
    );

    mark(&mut a, "qf2_leave");
    let blocked = Blocked::new(&path);
    a.leave(&mut a_store, SessionId(1));
    let unsaved = a
        .hand_over(alice)
        .expect("the leave left the record unsaved");
    let seats = Arc::new(tokio::sync::Mutex::new(()));
    let seat = Arc::clone(&seats).try_lock_owned().unwrap();
    s.carry(&mut s_store, unsaved, Some(seat));
    assert!(seats.try_lock().is_err(), "the seat waits for the record");
    drop(blocked);
    s.flush_due(&mut s_store, Instant::now());
    assert!(seats.try_lock().is_ok(), "written, the seat goes back");
    assert!(kept(&s, &mut s_store, "qf2_leave"));
}

/// L5, L6: a stored record that does not read is kept aside and what reads of it taken; its held
/// step the book lacks goes, and the golden thread, holding nothing, holds its next step again.
#[test]
fn a_join_keeps_an_unread_record_aside_and_repairs_its_threads() {
    let (mut f, alice) = new_player(threads());
    let session = SessionId(1);
    f.join(1, alice, 41);
    assert!(
        f.host
            .quest_record(session)
            .unwrap()
            .get(HUB_STEP)
            .is_some()
    );
    f.host.leave(&mut f.store, session);
    let record = stored(&f.host, &mut f.store, alice).unwrap();
    let mut value = serde_json::to_value(&record).unwrap();
    value["held"] = serde_json::json!([{"id": "qf2_gone_step"}, {"id": 5}]);
    let extras = [(ADVENTURES_KEY, &value)];
    f.store.profile().set_extras(alice, &extras).unwrap();

    f.join(1, alice, 41);
    let record = f.host.quest_record(session).unwrap();
    let held: Vec<&str> = record.held.iter().map(|held| held.id.as_str()).collect();
    assert!(
        held.contains(&HUB_STEP) && !held.contains(&"qf2_gone_step"),
        "{held:?}"
    );
    assert_eq!(record.tracked, HUB_STEP);
    let profile = f.store.profile().load(alice).unwrap();
    let extra = profile.meta.and_then(|row| row.value.extra).unwrap();
    let aside = extra.as_object().unwrap().iter();
    let aside: Vec<_> = aside
        .filter(|(key, _)| key.starts_with("adventures_unread_"))
        .collect();
    assert_eq!(aside.len(), 1, "kept aside once");
    assert_eq!(aside[0].1["held"][0]["id"], "qf2_gone_step");
}

/// F8: a set's part of count 0 counts 1 (Corrupted Memories' memento): not met when held, met by
/// its first kill.
#[test]
fn a_part_of_count_0_waits_for_one() {
    const SET: &str = "qf2_memento";
    let mut content = pebbles();
    let mut book = Arc::unwrap_or_clone(Arc::clone(&content.activities));
    let part = Objective {
        kind: "npckilled".into(),
        count: 0,
        tags: vec!["cavecritter".into()],
        ..Objective::default()
    };
    let set = Activity {
        id: SET.into(),
        category: 7,
        duration: 64_800.0,
        objective: Objective {
            kind: "objectivesetany".into(),
            count: 1,
            any: vec![("memento".into(), part)],
            ..Objective::default()
        },
        ..Activity::default()
    };
    book.by_id.insert(SET.into(), set);
    content.activities = Arc::new(book);
    let (mut f, alice) = uncatalogued(content);
    let session = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let taken = f
        .host
        .accept_adventure(&mut f.store, session, SET, (0, true));
    assert_eq!(taken, Ok(()));
    let done = |f: &Fixture| f.host.quest_record(session).unwrap().reached(SET);
    f.host.follow_adventures(&mut f.store);
    assert!(!done(&f), "not met when held");
    let tags = ["cavecritter".to_owned()];
    let kill = Event::Killed {
        prefab: "npc/critter",
        tags: &tags,
    };
    f.host.adventure_event(session, &kill);
    f.host.follow_adventures(&mut f.store);
    drain(&mut to_alice);
    assert!(done(&f), "met by one");
}

/// W2: a completion whose claim the catalog refuses (none is loaded) completes; its claim waits
/// in the Claims window, the record its mark.
#[test]
fn an_unpaid_claim_waits_and_its_adventure_completes() {
    let content = pebbles();
    let claim = content.activities.get(ID).unwrap().claim.clone();
    let (mut f, alice) = uncatalogued(content);
    let session = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host
        .accept_adventure(&mut f.store, session, ID, (0, true))
        .unwrap();
    let tags = ["cavecritter".to_owned()];
    let kill = Event::Killed {
        prefab: "npc/critter",
        tags: &tags,
    };
    f.host.adventure_event(session, &kill);
    f.host.adventure_event(session, &kill);
    f.host.follow_adventures(&mut f.store);
    let frames = drain_frames(&mut to_alice);
    assert!(
        frames
            .iter()
            .any(|frame| names(frame)[0] == "OnCompletedObjective")
    );
    assert!(f.host.quest_record(session).unwrap().reached(ID));
    let rows = f.store.claims().list(alice).unwrap();
    let waits = |row: &libretrv_store::ClaimRow| {
        row.template.as_deref() == Some(claim.as_str()) && row.state == UNCLAIMED
    };
    assert_eq!(rows.iter().filter(|row| waits(row)).count(), 1, "{rows:?}");
    assert!(stored(&f.host, &mut f.store, alice).unwrap().reached(ID));
}

/// G4: a request of nothing the book defines is answered with a line the player sees.
#[test]
fn a_refused_request_is_answered() {
    let (mut f, alice) = uncatalogued(pebbles());
    let session = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    f.host
        .request_adventure(&mut f.store, session, "qf2_nothing", 0);
    let line = AdventuresData::builtin().refusal_line("Unknown");
    assert_eq!(drain(&mut to_alice), [protocol::world_line(line)]);
}
