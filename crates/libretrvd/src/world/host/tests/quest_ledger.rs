//! A player's quest record through its one owner (`quest_ledger`). What a completion raises is
//! applied to the record it completes on. The record is written by its checkpoint, kept through a
//! leave that cannot write, and repaired at a join. A count of 0 counts 1, and a claim the
//! catalog refuses waits while its step completes. A refused request is answered.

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

/// `account`'s stored record, `None` when it doesn't read.
fn stored(host: &WorldHost, store: &mut Store, account: AccountId) -> Option<Adventurer> {
    host.read_extra::<Adventurer>(store, account, ADVENTURES_KEY)
}

/// The class experience of Qubesly 01's step levels the player past 2 inside its completion.
/// The `classlevel` step held at its level at the join moves with it and completes in the same
/// change. The completion's own record does not put it back.
#[test]
fn completion_level_up_moves_step() {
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

/// The steps of a skill and of the mastery level move by every way these rise: a craft's item, an
/// admin's change, and, at the next join, what changed while the player was away. The skill step
/// counts the skill itself, a set's part alike.
#[test]
fn skill_and_mastery_move_held_steps() {
    use libretrv_content::tables::{MasteryTable, ProfessionTier, Professions, profession};
    use libretrv_world::crafting::CraftProgress;
    use libretrv_world::progress::{ProgressChange, Track};
    const SKILL: &str = "expertise_gearcrafting_02_maxskill";
    const BOTH: &str = "expertise_prestige_level_30";
    const MASTERY: &str = "expertise_fluxion_01";
    const RECIPE: &str = "recipe_gearcrafting_hat_00";
    let mut content = pebbles();
    let part = |kind: &str, count| Objective {
        kind: kind.into(),
        count,
        targets: vec!["Gearcrafting".into()],
        ..Objective::default()
    };
    let both = Objective {
        kind: "objectivesetall".into(),
        count: 1,
        any: vec![
            ("level".into(), part("classlevel", 30)),
            ("skill".into(), part("professionRank", 250)),
        ],
        ..Objective::default()
    };
    let mut book = Arc::unwrap_or_clone(Arc::clone(&content.activities));
    for (id, objective) in [
        (SKILL, part("professionRank", 250)),
        (BOTH, both),
        (MASTERY, part("mastery", 5)),
    ] {
        let step = Activity {
            id: id.into(),
            category: 1,
            objective,
            ..Activity::default()
        };
        book.by_id.insert(id.into(), step);
    }
    content.activities = Arc::new(book);
    let gear = usize::try_from(profession::GEARCRAFTING).unwrap();
    let mut tiers = vec![Vec::new(); gear + 1];
    tiers[gear] = vec![ProfessionTier {
        recipes: vec![RECIPE.into()],
        ..ProfessionTier::default()
    }];
    content.professions = Professions::from_tiers(tiers);
    content.mastery = MasteryTable {
        deltas: vec![0, 0, 10, 10, 10, 10],
        level_rewards: vec![Vec::new(); 6],
        ..MasteryTable::default()
    };
    let (mut f, alice) = uncatalogued(content);
    let (session, admin) = (SessionId(1), Actor::Admin { uid: 1, pid: 1 });
    f.join(1, alice, 41);
    for id in [SKILL, BOTH, MASTERY] {
        let taken = (f.host).accept_adventure(&mut f.store, session, id, (0, true));
        assert_eq!(taken, Ok(()));
    }
    let progress = |f: &Fixture| {
        let record = f.host.quest_record(session).unwrap();
        let part = record.get(BOTH).unwrap().parts.get("skill").copied();
        let of = |id| record.get(id).unwrap().progress;
        (of(SKILL), part.unwrap_or(0), of(MASTERY))
    };
    assert_eq!(progress(&f), (0, 0, 1));
    let skill = |f: &mut Fixture, skill| {
        let set = (profession::GEARCRAFTING, skill);
        f.host
            .set_crafting_skill(&mut f.store, admin, alice, set)
            .unwrap();
    };
    let mastery = |f: &mut Fixture, level| {
        let (what, to) = (("mastery.set", Track::Trv), ProgressChange::SetLevel(level));
        f.host
            .change_mastery(&mut f.store, admin, what, alice, to)
            .unwrap();
    };
    skill(&mut f, 60);
    mastery(&mut f, 2);
    assert_eq!(progress(&f), (60, 60, 2), "changed while it plays");
    f.host.leave(&mut f.store, session);
    skill(&mut f, 249);
    mastery(&mut f, 5);
    f.join(1, alice, 41);
    assert_eq!(progress(&f), (249, 249, 5), "changed while it was away");
    let mut skills = [0; libretrv_world::crafting::PROFESSIONS];
    skills[gear] = 250;
    let made = CraftProgress {
        recipe: RECIPE.into(),
        made: 1,
        count: 1,
        done: 1,
        skills: Some(skills),
        histories: BTreeMap::new(),
        tiers: Vec::new(),
        all_time: None,
        end: None,
        station: None,
    };
    f.host.crafted_objectives(session, &made);
    assert_eq!(progress(&f), (250, 250, 5), "an item made");
    f.host.follow_adventures(&mut f.store);
    let record = f.host.quest_record(session).unwrap();
    assert!(record.reached(SKILL) && record.reached(MASTERY));
    assert!(!record.reached(BOTH), "its class level lacks");
}

/// "Get a Shadow (Or Better!) Item" waits for gear of that rarity: neither the gem dust its
/// thread's step before pays nor a Resplendent piece completes it.
#[test]
fn shadow_step_waits_for_shadow_gear() {
    use libretrv_content::tables::{Gear, ItemCatalog, ItemDef, item_rarity};
    use libretrv_world::ItemStack;
    use libretrv_world::inventory::{GearData, ItemData};
    const STEP: &str = "expertise_gems_39";
    const DUST: &str = "item/crafting/gemdust_red";
    const FACE: &str = "equipment/zq_face";
    let content = pebbles();
    let mut items = content.items.items.clone();
    items.push(ItemDef {
        category: "Crafting".into(),
        stackable: true,
        rarity: item_rarity::SHADOW1,
        ..ItemDef::new(DUST)
    });
    let gear = Gear {
        level_requirement: 0,
        upgrades: 0,
        level: 0,
        rolls: Vec::new(),
        effects: String::new(),
        bound: true,
    };
    items.push(ItemDef {
        category: "Equipment".into(),
        gear: Some(gear),
        ..ItemDef::new(FACE)
    });
    let mut content = content.with_items(ItemCatalog::from_items(items));
    let mut book = Arc::unwrap_or_clone(Arc::clone(&content.activities));
    let step = Activity {
        id: STEP.into(),
        category: 1,
        objective: Objective {
            kind: "itemacquired".into(),
            count: 1,
            least_rarity: Some(item_rarity::SHADOW1),
            ..Objective::default()
        },
        ..Activity::default()
    };
    book.by_id.insert(STEP.into(), step);
    content.activities = Arc::new(book);
    let (mut f, alice) = uncatalogued(content);
    let session = SessionId(1);
    f.join(1, alice, 41);
    let taken = (f.host).accept_adventure(&mut f.store, session, STEP, (0, true));
    assert_eq!(taken, Ok(()));
    let face = |rarity| {
        let gear = GearData {
            rarity,
            ..GearData::default()
        };
        ItemStack::new(FACE, 1).with_data(ItemData::Gear(gear))
    };
    let mut done_by = |stack| {
        let (world, now) = (f.hub, Instant::now());
        let given = (f.host.registry).credit_loot(world, session, vec![stack], now);
        assert!(given.unwrap().left.is_empty());
        f.host.think(&mut f.store, now);
        f.host.quest_record(session).unwrap().reached(STEP)
    };
    assert!(!done_by(ItemStack::new(DUST, 500)));
    assert!(!done_by(face(item_rarity::RESPLENDENT)));
    assert!(done_by(face(item_rarity::RADIANT1)));
}

/// L4: a step that waits in memory is written by its 30 s checkpoint, so a host dropped without
/// a leave keeps it. A leave that cannot write hands the record over with the account's seat.
/// The seat goes back once the store thread wrote it.
#[test]
fn record_outlives_dropped_host() {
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
fn join_repairs_unread_record() {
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
fn zero_count_part_waits() {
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

/// A completion whose claim the catalog refuses (none is loaded) completes; its claim waits
/// in the Claims window, the record its mark.
#[test]
fn unpaid_claim_waits() {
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

/// A request of nothing the book defines is answered with a line the player sees.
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
