//! The golden thread through the world host: a new player's hub arrival, Qubesly 01's begin and
//! the completion frames that hold each next step.

use super::*;
use libretrv_content::binfab::{self, DeltaEntry, Value};
use libretrv_content::tables::{Activities, Activity, NpcBrains, Objective};
use libretrv_entity::{Body, EntityBuilder, Val};

pub(super) const HUB_STEP: &str = "golden_thread_adventureworld_hub";
pub(super) const QUBESLY_STEP: &str = "golden_thread_00_interact";
pub(super) const HIGHLANDS_STEP: &str = "golden_thread_01_requestworld";
pub(super) const QUBESLY: &str = "npc/hub/qubesly_scriptable_01";
pub(super) const QUBESLY_ID: u64 = 900_045;

/// A form-B hub spawn of Qubesly 01.
pub(super) fn qubesly_spawn() -> wire::WorldSpawnEntity {
    let mut own = Body::new(0x00).unwrap();
    own.set_in(0, 0, Val::Str(QUBESLY.into())).unwrap();
    let mut entity = EntityBuilder::new(0x58, i64::try_from(QUBESLY_ID).unwrap());
    entity.push(&own);
    wire::WorldSpawnEntity {
        entity_id: Some(QUBESLY_ID),
        entity: entity.assemble().into(),
        ..wire::WorldSpawnEntity::default()
    }
}

/// The golden thread's hub part, its tutorial's last step first, as the install writes it, with
/// Qubesly 01 a `scriptable` NPC.
pub(super) fn content() -> libretrv_world::WorldContent {
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let step = |id: &str, kind: &str, claim: &str, objective: Objective| Activity {
        id: id.into(),
        category: 1,
        claim: claim.into(),
        objective: Objective {
            kind: kind.into(),
            count: 1,
            ..objective
        },
        ..Activity::default()
    };
    let world = |name: &str, zone| Objective {
        world: Some(name.into()),
        zone: Some(zone),
        own: vec![vec![(0, [&[0x08, 3][..], b"Hub"].concat())]],
        ..Objective::default()
    };
    let talk = Objective {
        targets: vec![QUBESLY.into()],
        own: vec![vec![(3, vec![0x30, 0x02])]],
        ..Objective::default()
    };
    let style = "golden_thread_adventureworld_apply_style";
    let mut book = Activities::default();
    for activity in [
        step(style, "equipped", style, Objective::default()),
        step(HUB_STEP, "requestWorld", HUB_STEP, world("Hub", -1)),
        step(QUBESLY_STEP, "interacted", "", talk),
        step(
            HIGHLANDS_STEP,
            "requestWorld",
            "flux",
            world("Adventure", 0),
        ),
    ] {
        book.by_id
            .insert(activity.id.to_ascii_lowercase(), activity);
    }
    let order = [style, HUB_STEP, QUBESLY_STEP, HIGHLANDS_STEP];
    let order = order.iter().map(|id| (*id).to_owned()).collect();
    book.threads.insert("golden_thread".into(), order);
    content.activities = Arc::new(book);
    content.npc_brains = Arc::new(NpcBrains::from_brains([(QUBESLY, "scriptable")]));
    content
}

/// A host over [`content`] whose hub entry holds Qubesly 01, and a new-start account.
pub(super) fn new_player() -> (Fixture, AccountId) {
    new_player_in(content())
}

/// [`new_player`] over `content`.
fn new_player_in(content: libretrv_world::WorldContent) -> (Fixture, AccountId) {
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

/// The op-1 (inserted) and op-2 (patched) keys of a 0x23A delta's f6, and its f9.
pub(super) fn thread_delta(body: &[u8]) -> (Vec<String>, Vec<String>, Option<String>) {
    let doc = binfab::parse_sections_delta(body);
    assert!(doc.is_complete(), "{doc}");
    let root = doc.root().unwrap();
    let (mut inserted, mut patched) = (Vec::new(), Vec::new());
    if let Some(Value::StringMapDelta { entries, .. }) = root.get(6) {
        for (key, entry) in entries {
            let key = String::from_utf8_lossy(key).into_owned();
            match entry {
                DeltaEntry::Update(_) => patched.push(key),
                _ => inserted.push(key),
            }
        }
    }
    (inserted, patched, root.str(9).map(str::to_owned))
}

/// A new player arrives in the hub holding the hub step: its first move there completes it and
/// holds Qubesly 01's step, tracked, in the completion's own delta.
#[test]
fn new_player_finishes_qubesly_01() {
    let (mut f, alice) = new_player();
    let session = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let objectives =
        |frame: &[RawMessage]| deltas(frame, 41, protocol::objectives::OBJECTIVES_COMPONENT);

    // The join's first move (`Fixture::join`) met the hub step; the tick completes it.
    f.host.follow_adventures(&mut f.store);
    let frames = drain_frames(&mut to_alice);
    let [hub] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    assert_eq!(names(hub)[0], "OnCompletedObjective");
    let (inserted, patched, tracked) = thread_delta(&objectives(hub)[0]);
    assert_eq!(
        (inserted, patched),
        (vec![QUBESLY_STEP.to_owned()], vec![HUB_STEP.to_owned()])
    );
    assert_eq!(tracked.as_deref(), Some(QUBESLY_STEP));

    // Qubesly 01's begin stands; the tick pays the step.
    let subject = i64::try_from(QUBESLY_ID).unwrap();
    f.host.world_interaction(&mut f.store, session, subject, 7);
    assert!(drain(&mut to_alice).is_empty());
    f.host.follow_adventures(&mut f.store);
    let sent: Vec<RawMessage> = drain(&mut to_alice);
    let named = names(&sent);
    let at = |name: &str| named.iter().position(|of| of == name);
    assert!(
        at("GrantExperience") < at("OnCompletedObjective"),
        "{named:?}"
    );
    assert!(at("GrantExperience").is_some() && at("CancelInteractionRPC").is_none());
    let (inserted, patched, tracked) = thread_delta(objectives(&sent).last().unwrap());
    assert_eq!(
        (inserted, patched),
        (
            vec![HIGHLANDS_STEP.to_owned()],
            vec![QUBESLY_STEP.to_owned()]
        )
    );
    assert_eq!(tracked.as_deref(), Some(HIGHLANDS_STEP));
    let member = f.host.members.get(&session).unwrap();
    let adventurer = member.quests.as_ref().unwrap().record();
    assert_eq!(adventurer.tracked, HIGHLANDS_STEP);
    assert!(adventurer.reached(QUBESLY_STEP));
}

/// The keys of the f6 and f8 maps of a whole 0x23A, and its f9.
fn entry_objectives(body: &[u8]) -> (Vec<String>, Vec<String>, Option<String>) {
    let doc = binfab::parse_sections(body);
    assert!(doc.is_complete(), "{doc}");
    let root = doc.root().unwrap();
    let keys = |at| match root.get(at) {
        Some(Value::StringMap { entries, .. }) => entries
            .iter()
            .map(|(key, _)| String::from_utf8_lossy(key).into_owned())
            .collect(),
        _ => Vec::new(),
    };
    (keys(6), keys(8), root.str(9).map(str::to_owned))
}

/// A new-start account enters holding the hub step tracked, the tutorial's steps done; an older
/// account enters with the whole thread done and nothing held.
#[test]
fn admin_moves_new_thread() {
    use crate::world::host::GoldenThreadChange;
    let (mut f, alice) = new_player();
    let bob = f.account("Bob");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    // Before the join's first move: the entry shows the state given.
    let (mut to_alice, _) = f.join_seat(1, alice, 41, Seat::Puppet { visible: true });
    let (mut to_bob, _) = f.join_seat(2, bob, 42, Seat::Puppet { visible: true });
    let shown = |f: &Fixture, session| f.host.objectives_shown(SessionId(session)).unwrap();
    let (held, done, tracked) = entry_objectives(&shown(&f, 1));
    assert_eq!(
        (held, tracked.as_deref()),
        (vec![HUB_STEP.to_owned()], Some(HUB_STEP))
    );
    assert_eq!(done, ["golden_thread_adventureworld_apply_style"]);
    let (held, done, tracked) = entry_objectives(&shown(&f, 2));
    assert!(held.is_empty() && tracked.is_none());
    assert_eq!(done.len(), 4);
    drain(&mut to_alice);
    drain(&mut to_bob);

    let set = GoldenThreadChange::Past("00");
    f.host
        .change_golden_thread(&mut f.store, admin, bob, set)
        .unwrap();
    let sent = drain(&mut to_bob);
    let objectives = deltas(&sent, 42, protocol::objectives::OBJECTIVES_COMPONENT);
    let [delta] = &objectives[..] else {
        panic!("{} deltas", objectives.len());
    };
    let (inserted, _, tracked) = thread_delta(delta);
    assert_eq!(inserted, [HIGHLANDS_STEP]);
    assert_eq!(tracked.as_deref(), Some(HIGHLANDS_STEP));
    let report = |f: &mut Fixture, account| {
        let label = libretrv_admin::results::AccountLabel {
            id: crate::admin::admin_account(account),
            label: None,
        };
        f.host.golden_thread_report(&mut f.store, account, label)
    };
    let shown = report(&mut f, bob);
    assert_eq!(
        (shown.held.as_deref(), shown.done),
        (Some(HIGHLANDS_STEP), 3)
    );
    let stored: libretrv_world::adventures::Adventurer = f
        .host
        .read_extra(&mut f.store, bob, super::super::adventures::ADVENTURES_KEY)
        .unwrap();
    assert_eq!(stored.tracked, HIGHLANDS_STEP);
    assert!(
        f.host
            .change_golden_thread(&mut f.store, admin, bob, GoldenThreadChange::Past("99"))
            .is_err()
    );

    // Alice's reset in the hub: the hub step held again and met by the hub she stands in.
    let reset = GoldenThreadChange::Reset;
    f.host
        .change_golden_thread(&mut f.store, admin, alice, reset)
        .unwrap();
    f.host.follow_adventures(&mut f.store);
    let named = names(&drain(&mut to_alice));
    assert!(
        named.contains(&"OnCompletedObjective".to_owned()),
        "{named:?}"
    );
    assert_eq!(report(&mut f, alice).held.as_deref(), Some(QUBESLY_STEP));
}

/// Leaving the tutorial: a new account's tutorial is pending while it holds the hub step; a
/// Novice world's entry does not complete that step, the hub's does, holding Qubesly 01's step,
/// after which its tutorial is done. An older account's is never pending.
#[test]
fn hub_arrival_ends_tutorial() {
    use crate::world::host::golden_thread::tutorial_pending;
    use libretrv_world::worlds::ZoneLevel;
    let (mut f, alice) = new_player();
    let bob = f.account("Bob");
    assert!(tutorial_pending(&mut f.store, alice));
    assert!(!tutorial_pending(&mut f.store, bob));

    let hub = f.hub;
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let novice = f
        .host
        .create_tier_world(&mut f.store, admin, ZoneLevel::NOVICE, Some(42))
        .unwrap();
    f.hub = novice.world.id;
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.follow_adventures(&mut f.store);
    assert!(!names(&drain(&mut to_alice)).contains(&"OnCompletedObjective".to_owned()));
    assert!(tutorial_pending(&mut f.store, alice));
    f.host.leave(&mut f.store, SessionId(1));

    f.hub = hub;
    let (mut to_alice, _) = f.join(2, alice, 43);
    drain(&mut to_alice);
    f.host.follow_adventures(&mut f.store);
    let frames = drain_frames(&mut to_alice);
    assert_eq!(names(&frames[0])[0], "OnCompletedObjective");
    assert!(!tutorial_pending(&mut f.store, alice));
    let member = f.host.members.get(&SessionId(2)).unwrap();
    assert_eq!(
        member.quests.as_ref().unwrap().record().tracked,
        QUBESLY_STEP
    );
}

/// Each state of a whole 0x23A's f6: its id and its base f1, 0 when left out.
fn base_f1(body: &[u8]) -> Vec<(String, i64)> {
    let doc = binfab::parse_sections(body);
    assert!(doc.is_complete(), "{doc}");
    let root = doc.root().unwrap();
    let Some(Value::StringMap { entries, .. }) = root.get(6) else {
        panic!("f6: {:?}", root.get(6));
    };
    let flag = |state: &Value| {
        let first = state.as_sections().and_then(<[_]>::first);
        let base = first.and_then(|state| state.get(1)?.as_object());
        base.and_then(|base| base.get(1)?.as_zigzag()).unwrap_or(0)
    };
    let states = entries.iter();
    states
        .map(|(key, state)| (String::from_utf8_lossy(key).into_owned(), flag(state)))
        .collect()
}

/// A hidden badge tip's step, as the install writes it, holds no name, no description and no
/// place in the Quests window. A new player's entry shows it with base f1 = 1 beside the hub step
/// without it. So the client draws no card for it and never tracks it (`FUN_1401ac750`,
/// `FUN_1402dd740`).
#[test]
fn hidden_thread_stays_hidden() {
    const SHOES: &str = "golden_thread_hidden_craft_shoes";
    let mut content = content();
    let mut book = Arc::unwrap_or_clone(content.activities);
    let shoes = Activity {
        id: SHOES.into(),
        category: 1,
        claim: SHOES.into(),
        objective: Objective {
            kind: "craftingComplete".into(),
            count: 1,
            ..Objective::default()
        },
        ..Activity::default()
    };
    book.by_id.insert(SHOES.into(), shoes);
    book.threads.insert(SHOES.into(), vec![SHOES.into()]);
    content.activities = Arc::new(book);
    let (mut f, alice) = new_player_in(content);

    let (mut to_alice, _) = f.join_seat(1, alice, 41, Seat::Puppet { visible: true });
    let shown = f.host.objectives_shown(SessionId(1)).unwrap();
    let mut flags = base_f1(&shown);
    flags.sort();
    assert_eq!(flags, [(HUB_STEP.to_owned(), 0), (SHOES.to_owned(), 1)]);
    assert_eq!(entry_objectives(&shown).2.as_deref(), Some(HUB_STEP));

    f.host.track_objective(&mut f.store, SessionId(1), SHOES);
    drain(&mut to_alice);
    let member = f.host.members.get_mut(&SessionId(1)).unwrap();
    let record = member.quests.as_mut().unwrap().record_mut();
    assert!(record.tracked.is_empty());
    record.tracked = SHOES.into();
    f.host.leave(&mut f.store, SessionId(1));
    f.join_seat(2, alice, 43, Seat::Puppet { visible: true });
    let shown = f.host.objectives_shown(SessionId(2)).unwrap();
    assert_eq!(entry_objectives(&shown).2.as_deref(), Some(HUB_STEP));
}

/// Doing an expertise thread's first objective moves it to step 2 and shows the step-gated NPC.
#[test]
fn expertise_thread_gates_step_2() {
    use libretrv_content::tables::{Param, Requirement};
    const GATE: &str = "expertise_mysticism_00_adventurecompleted";
    const FIRST: &str = "expertise_mysticism_01";
    const SECOND: &str = "expertise_mysticism_02";
    const MERCHANT: &str = "npc/hub/merchant_mysticism";
    const MERCHANT_ID: u64 = 900_046;
    let mut content = content();
    let mut book = Arc::unwrap_or_clone(Arc::clone(&content.activities));
    let step = |id: &str, kind: &str, name: &str, targets: &[&str]| Activity {
        id: id.into(),
        name: name.into(),
        category: 1,
        objective: Objective {
            kind: kind.into(),
            count: 1,
            targets: targets.iter().map(|of| (*of).to_owned()).collect(),
            ..Objective::default()
        },
        ..Activity::default()
    };
    let steps = [
        step(GATE, "adventurecompleted", "", &[QUBESLY_STEP]),
        step(FIRST, "interacted", "$first", &[MERCHANT]),
        step(
            SECOND,
            "interacted",
            "$second",
            &["placeable/crafting/workbench"],
        ),
    ];
    for activity in steps {
        book.by_id.insert(activity.id.clone(), activity);
    }
    let thread = [GATE, FIRST, SECOND].map(str::to_owned).to_vec();
    book.threads.insert("expertise_mysticism".into(), thread);
    content.activities = Arc::new(book);
    content.npc_brains = Arc::new(NpcBrains::from_brains([
        (QUBESLY, "scriptable"),
        (MERCHANT, "scriptable"),
    ]));
    let mut merchant = qubesly_spawn();
    let mut own = Body::new(0x00).unwrap();
    own.set_in(0, 0, Val::Str(MERCHANT.into())).unwrap();
    let mut entity = EntityBuilder::new(0x58, i64::try_from(MERCHANT_ID).unwrap());
    entity.push(&own);
    merchant.entity_id = Some(MERCHANT_ID);
    merchant.entity = entity.assemble().into();
    let entry = HubEntry::synthetic(None)
        .unwrap()
        .with_spawn(qubesly_spawn())
        .with_spawn(merchant);
    let mut f =
        Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, Arc::new(content));
    let bob = f.account("Bob");
    let session = SessionId(1);
    let (mut to_bob, _) = f.join(1, bob, 41);
    drain(&mut to_bob);
    let objectives =
        |frame: &[RawMessage]| deltas(frame, 41, protocol::objectives::OBJECTIVES_COMPONENT);
    // The hub NPC's gate: shown once step 1 is done, until the thread's last step is.
    let objective = |id: &str| Requirement {
        kind: "personalobjective".into(),
        fields: vec![(0, Param::Text(id.into()))],
        children: Vec::new(),
    };
    let gated = [Requirement {
        kind: "setall".into(),
        fields: Vec::new(),
        children: vec![
            objective(FIRST),
            Requirement {
                kind: "setnone".into(),
                fields: Vec::new(),
                children: vec![objective(SECOND)],
            },
        ],
    }];
    let shown = |f: &Fixture| {
        let member = f.host.members.get(&session).unwrap();
        let completed = |id: &str| crate::world::host::golden_thread::completed(member, id);
        let tests: libretrv_world::crafting::RequirementTests<'_> =
            (&|_| None, &completed, &|_| false);
        f.host.registry.meets(session, &gated, tests, 0)
    };

    // The gate, hidden, met at the first tick by the golden thread done before: step 1 held.
    let (held, done, _) = entry_objectives(&f.host.objectives_shown(session).unwrap());
    assert_eq!(held, [GATE]);
    assert!(done.contains(&QUBESLY_STEP.to_owned()));
    f.host.follow_adventures(&mut f.store);
    let (inserted, patched, _) = thread_delta(&objectives(&drain(&mut to_bob))[0]);
    assert_eq!(
        (inserted, patched),
        (vec![FIRST.to_owned()], vec![GATE.to_owned()])
    );
    assert!(!shown(&f));

    // Step 1 done by its NPC's begin: step 2 held, step 1 listed done, the gated NPC shown.
    let subject = i64::try_from(MERCHANT_ID).unwrap();
    f.host.world_interaction(&mut f.store, session, subject, 7);
    f.host.follow_adventures(&mut f.store);
    let sent = drain(&mut to_bob);
    assert!(names(&sent).contains(&"OnCompletedObjective".to_owned()));
    let (inserted, patched, _) = thread_delta(objectives(&sent).last().unwrap());
    assert_eq!(
        (inserted, patched),
        (vec![SECOND.to_owned()], vec![FIRST.to_owned()])
    );
    let (states, done, _) = entry_objectives(&f.host.objectives_shown(session).unwrap());
    assert!(states.contains(&SECOND.to_owned()) && done.contains(&FIRST.to_owned()));
    let record = f
        .host
        .members
        .get(&session)
        .unwrap()
        .quests
        .as_ref()
        .unwrap()
        .record();
    assert!(record.get(SECOND).is_some_and(|held| !held.done) && !record.reached(SECOND));
    assert!(shown(&f));
}

/// Gemsly, whom a hub entry lacks, stands in it (data/golden_thread.yaml `hub_npcs`). The
/// player's own entry of him is told as the client tests his gate (the install's: `setall
/// [personalobjective golden_thread_22_quest, setnone [personalobjective
/// expertise_gems_01b_objectivesetany]]`, both with field 3 set). It is hidden before the Delve
/// step is done, shown once it is (the day after too), and hidden again once his talk is done.
#[test]
fn gemsly_shows_from_delve_step() {
    use libretrv_content::tables::{
        Param, Requirement, VISIBILITY_FLAG_COMPONENT, VisibilityGates,
    };
    const GEMSLY: &str = "npc/hub/gemsly_scriptable_01";
    const DELVE: &str = "golden_thread_22_quest";
    const TALK: &str = "expertise_gems_01b_objectivesetany";
    const DAY_MS: i64 = 86_400_000;
    let node = |kind: &str, fields, children| Requirement {
        kind: kind.into(),
        fields,
        children,
    };
    let objective = |id: &str| {
        let fields = vec![
            (0, Param::Text(id.into())),
            (1, Param::Text(String::new())),
            (2, Param::Int(0)),
            (3, Param::Int(1)),
        ];
        node("personalobjective", fields, Vec::new())
    };
    let talked = node("setnone", Vec::new(), vec![objective(TALK)]);
    let gate = node("setall", Vec::new(), vec![objective(DELVE), talked]);
    let mut content = content();
    content.visibility = Arc::new(VisibilityGates::from_gates([(GEMSLY, vec![gate])]));
    let npcs = &libretrv_world::golden_thread::ThreadData::builtin().hub_npcs;
    let entry = HubEntry::synthetic(None)
        .unwrap()
        .with_spawn(qubesly_spawn());
    let (entry, _) = entry.with_npcs(npcs, crate::world::content::as_placed);
    let gemsly = (entry.spawn_burst())
        .find(|spawn| crate::world::content::spawn_prefab(spawn).as_deref() == Some(GEMSLY))
        .and_then(|spawn| spawn.entity_id)
        .expect("Gemsly stands in the hub");
    let content = Arc::new(content);
    let mut f = Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, content);
    let alice = f.account("Alice");
    let marker = serde_json::json!("103-473");
    let extras = [(libretrv_world::new_start::START_KEY, &marker)];
    f.store.profile().set_extras(alice, &extras).unwrap();
    // Her own entry: op 1 told first, op 2 in place; false 0, true 2.
    let entry = |op: u8, sees: u8| vec![op, 0x52, 0x00, sees, 0x1e];
    let told = |sent: &[RawMessage], entry: Vec<u8>| {
        let flags = deltas(sent, gemsly, VISIBILITY_FLAG_COMPONENT);
        flags
            .iter()
            .any(|body| body.windows(5).any(|at| at == entry))
    };
    let (mut to_alice, _) = f.join(1, alice, 41);
    assert!(told(&drain(&mut to_alice), entry(1, 0)));
    let complete = |f: &mut Fixture, id: &str, at: i64| {
        let member = f.host.members.get_mut(&SessionId(1)).unwrap();
        let adventurer = member.quests.as_mut().unwrap().record_mut();
        adventurer.completed.insert(id.into(), at);
    };
    let wall = f.host.registry.wall_ms(Instant::now());
    complete(&mut f, DELVE, wall - DAY_MS);
    let now = Instant::now();
    f.host.think(&mut f.store, now + Duration::from_secs(2));
    assert!(told(&drain(&mut to_alice), entry(2, 2)));
    complete(&mut f, TALK, wall);
    f.host.think(&mut f.store, now + Duration::from_secs(4));
    assert!(told(&drain(&mut to_alice), entry(2, 0)));
}

/// A `personalobjective` with field 3 asks for a completion the objective's category does not
/// make available again (build 475 `0x1407569a0`). A repeating one (category 8, or 5 with a
/// duration) is available again from the game day after its completion. Any other never is. So
/// a one-shot step done yesterday still holds mode 0 and fails mode 2.
#[test]
fn repeating_objective_resets_daily() {
    use crate::world::host::golden_thread::objective_node;
    use libretrv_content::tables::{Param, Requirement};
    const DAY_MS: i64 = 86_400_000;
    let (mut f, alice) = new_player();
    let (_to_alice, _) = f.join(1, alice, 41);
    let mut book = Activities::default();
    let objectives = [
        ("daily", 8, 0.0),
        ("quest", 1, 0.0),
        ("agency_timed", 5, 0.0),
        ("agency_endless", 5, -1.0),
    ];
    for (id, category, duration) in objectives {
        let activity = Activity {
            id: id.into(),
            category,
            duration,
            ..Activity::default()
        };
        book.by_id.insert(id.into(), activity);
    }
    let wall = f.host.registry.wall_ms(Instant::now());
    let member = f.host.members.get_mut(&SessionId(1)).unwrap();
    let completed = &mut member.quests.as_mut().unwrap().record_mut().completed;
    completed.insert("daily_today".into(), wall);
    for (id, ..) in objectives {
        completed.insert(id.into(), wall - DAY_MS);
    }
    book.by_id
        .insert("daily_today".into(), book.by_id["daily"].clone());
    let member = f.host.members.get(&SessionId(1)).unwrap();
    // Modes 0 and 2, both with field 3.
    let holds = |id: &str| {
        [0, 2].map(|mode| {
            let fields = vec![
                (0, Param::Text(id.into())),
                (2, Param::Int(mode)),
                (3, Param::Int(1)),
            ];
            let node = Requirement {
                kind: "personalobjective".into(),
                fields,
                children: Vec::new(),
            };
            objective_node(member, &book, &node, wall)
        })
    };
    let again = [Some(false), Some(true)];
    let done = [Some(true), Some(false)];
    assert_eq!(holds("daily"), again);
    assert_eq!(holds("agency_timed"), again);
    assert_eq!(holds("daily_today"), done);
    assert_eq!(holds("quest"), done);
    assert_eq!(holds("agency_endless"), done);
    assert_eq!(holds("never_done"), again);
}

/// A made thread (data/golden_thread.yaml `made_threads`, the Corruxion intro) runs as an
/// install's. It is held at the join from its first step, and its next step is held at each
/// completion. A cyclic objective (`cyclic`, the Celestial's) is held at the join with its cycle
/// in 0x23A f13. It stays done for the rest of its cycle and is held again in the next.
#[test]
fn cyclic_objective_returns_yearly() {
    use libretrv_world::adventures::Event;
    use libretrv_world::golden_thread::ThreadData;

    const PIZZA: &str = "npc/hub/pizza_scriptable_01";
    const CORRUXION: &str = "npc/merchant_dragonchaos";
    const CELESTIAL: &str = "npc/chloromancer_progression_hub";
    const CYCLIC: &str = "event_celestial_cyclic";
    let mut content = content();
    let mut book = Activities::clone(&content.activities);
    let step = |id: &str, kind: &str, target: &str| Activity {
        id: id.into(),
        category: 1,
        objective: Objective {
            kind: kind.into(),
            count: 1,
            targets: vec![target.into()],
            ..Objective::default()
        },
        ..Activity::default()
    };
    for activity in [
        step("event_corruption_00", "adventurecompleted", HIGHLANDS_STEP),
        step("event_corruption_01", "interacted", PIZZA),
        step("event_corruption_02", "interacted", CORRUXION),
        step(CYCLIC, "interacted", CELESTIAL),
    ] {
        book.by_id.insert(activity.id.clone(), activity);
    }
    content.activities = Arc::new(ThreadData::builtin().with_made_threads(book));
    let (mut f, alice) = new_player_in(content);
    // 2026-12-06 10:00 UTC.
    let december = 1_796_551_200_000;
    f.host.registry.set_wall_clock(Instant::now(), december);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let session = SessionId(1);
    let holds = |f: &Fixture, id: &str| {
        let adventurer = f.host.members[&session].quests.as_ref().unwrap().record();
        adventurer.get(id).is_some_and(|held| !held.done)
    };
    assert!(holds(&f, "event_corruption_00"));
    assert!(holds(&f, CYCLIC));
    let adventurer = f.host.members[&session].quests.as_ref().unwrap().record();
    assert_eq!(adventurer.cycles.get(CYCLIC), Some(&2026));
    let shown = f.host.objectives_shown(session).unwrap();
    let doc = binfab::parse_sections_delta(&shown);
    assert!(doc.is_complete(), "{doc}");
    assert!(doc.root().unwrap().get(13).is_some() && doc.root().unwrap().get(14).is_some());

    let completed = Event::Completed {
        id: HIGHLANDS_STEP,
        category: 1,
    };
    f.host.adventure_event(session, &completed);
    f.host.follow_adventures(&mut f.store);
    assert!(holds(&f, "event_corruption_01"));
    for prefab in [PIZZA, CORRUXION, CELESTIAL] {
        f.host
            .adventure_event(session, &Event::Interacted { prefab });
        f.host.follow_adventures(&mut f.store);
    }
    let adventurer = f.host.members[&session].quests.as_ref().unwrap().record();
    assert!(adventurer.reached("event_corruption_02") && adventurer.reached(CYCLIC));

    // The same year: still done. The next year: held again.
    f.host.leave(&mut f.store, session);
    let (_to_alice, _) = f.join(1, alice, 41);
    assert!(!holds(&f, CYCLIC));
    f.host.leave(&mut f.store, session);
    let next_year = december + 40 * 86_400_000;
    f.host.registry.set_wall_clock(Instant::now(), next_year);
    let (_to_alice, _) = f.join(1, alice, 41);
    assert!(holds(&f, CYCLIC));
    let adventurer = f.host.members[&session].quests.as_ref().unwrap().record();
    assert_eq!(adventurer.cycles.get(CYCLIC), Some(&2027));
}

/// Qubesly 01 standing as a placed object, as the archive's hub has him, spawns with no
/// interaction requirement. Another NPC keeps its prefab's.
#[test]
fn placed_stand_in_has_no_requirement() {
    use libretrv_content::tables::INTERACTION_REQUIREMENT_COMPONENT;
    use libretrv_entity::{UpdateView, Val};
    const OTHER: &str = "npc/hub/qubesly_scriptable_02";
    let objects = [([-3, 8, 0], QUBESLY), ([3, 8, 2], OTHER)];
    let grounds = AdventureGrounds {
        shrines: Some(Arc::new(super::adventures::shrine_pads_of(&objects))),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content());
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let novice = libretrv_world::worlds::ZoneLevel::NOVICE;
    let hosted = (f.host).create_tier_world(&mut f.store, admin, novice, Some(42));
    f.hub = hosted.unwrap().world.id;
    let alice = f.account("Alice");
    let (mut to_alice, mut sent) = f.join(1, alice, 41);
    sent.extend(drain(&mut to_alice));
    let requirement = |prefab: &str| {
        let mut spawns = (sent.iter()).filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        let spawn = spawns.find(|spawn| spawn.asset_path.as_deref() == Some(prefab));
        let spawn = spawn.expect(prefab);
        let update = UpdateView::parse_lenient(&spawn.entity).unwrap();
        let held = update.component(INTERACTION_REQUIREMENT_COMPONENT);
        held.map(|held| (held.get(0, 0), held.get(0, 1)))
    };
    let none = || Some(Val::List(Vec::new()));
    assert_eq!(requirement(QUBESLY), Some((none(), none())));
    assert_eq!(requirement(OTHER), None);
}

/// A stand-in (data/golden_thread.yaml `stand_ins`). Qubesly 01, hidden by his own gate once the
/// thread is past him, is shown to a player holding step 17. His talk completes it, the talk
/// with Qubesly 04 it asks. Once it is done he is hidden again.
#[test]
fn qubesly_01_replaces_04() {
    use crate::world::host::GoldenThreadChange;
    use libretrv_content::tables::{
        Param, Requirement, VISIBILITY_FLAG_COMPONENT, VisibilityGates,
    };
    const STEP: &str = "golden_thread_17_interact";
    let mut content = content();
    let mut book = Arc::unwrap_or_clone(Arc::clone(&content.activities));
    let talk = Objective {
        targets: vec!["npc/hub/qubesly_scriptable_04".into()],
        ..Objective::default()
    };
    let objective = Objective {
        kind: "interacted".into(),
        count: 1,
        ..talk
    };
    let seventeen = Activity {
        id: STEP.into(),
        category: 1,
        objective,
        ..Activity::default()
    };
    book.by_id.insert(STEP.into(), seventeen);
    book.threads
        .get_mut("golden_thread")
        .unwrap()
        .push(STEP.into());
    content.activities = Arc::new(book);
    // His own gate: shown until the first step is done, which a new account's is.
    let done = |id: &str| Requirement {
        kind: "personalobjective".into(),
        fields: vec![(0, Param::Text(id.into())), (2, Param::Int(0))],
        children: Vec::new(),
    };
    let gate = Requirement {
        kind: "setnone".into(),
        fields: Vec::new(),
        children: vec![done("golden_thread_adventureworld_apply_style")],
    };
    content.visibility = Arc::new(VisibilityGates::from_gates([(QUBESLY, vec![gate])]));
    // Qubesly 01 sent with the world data, as a hub entry's spawns are.
    let spawn = libretrv_codec::typed::Message::to_raw(&qubesly_spawn());
    let entry = HubEntry::synthetic(None).unwrap().with_first_spawn(&spawn);
    let content = Arc::new(content);
    let mut f = Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, content);
    let alice = f.account("Alice");
    let marker = serde_json::json!("103-473");
    let extras = [(libretrv_world::new_start::START_KEY, &marker)];
    f.store.profile().set_extras(alice, &extras).unwrap();
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let set = GoldenThreadChange::Past(HIGHLANDS_STEP);
    f.host
        .change_golden_thread(&mut f.store, admin, alice, set)
        .unwrap();
    drain(&mut to_alice);
    // Her own entry, patched in place: false 0, true 2.
    let told = |sent: &[RawMessage], sees: u8| {
        let entry = [2, 0x52, 0x00, sees, 0x1e];
        let flags = deltas(sent, QUBESLY_ID, VISIBILITY_FLAG_COMPONENT);
        flags
            .iter()
            .any(|body| body.windows(5).any(|at| at == entry))
    };
    let now = Instant::now();
    f.host.think(&mut f.store, now + Duration::from_secs(2));
    assert!(told(&drain(&mut to_alice), 2), "shown at step 17");
    let id = i64::try_from(QUBESLY_ID).unwrap();
    f.host.world_interaction(&mut f.store, SessionId(1), id, 1);
    f.host.follow_adventures(&mut f.store);
    let member = f.host.members.get(&SessionId(1)).unwrap();
    assert!(member.quests.as_ref().unwrap().record().reached(STEP));
    f.host.think(&mut f.store, now + Duration::from_secs(4));
    assert!(told(&drain(&mut to_alice), 0), "hidden once it is done");
}
