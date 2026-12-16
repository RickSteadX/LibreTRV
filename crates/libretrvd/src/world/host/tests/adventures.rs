//! The adventures through the world host: a hub giver's dialog left to the client, an accept, a
//! track, kills that meet the goal and the completion's payout, the day's cap, and the entry after.

use super::*;
use crate::world::content::{Catalog, PlayerBuilder, StoreData};
use libretrv_content::tables::{
    Activities, Activity, AdventureSource, Claim, Claims, ItemCatalog, ItemDef, Objective,
};
use libretrv_entity::{Body, EntityBuilder, EntityView, ObjectBuilder, Val};
use libretrv_world::adventures::Event;

const ADVENTURINE: &str = "item/currency/adventurine_01";
const AUTO: &str = "item/consumable/donation/auto_adventure_complete_geodian_hub";
const GIVER: &str = "npc/pebble_gabbro_aide";
pub(super) const ID: &str = "adv_geode_gabbro_interact_critter";
const CLAIM: &str = "crystal_lesser_xp_geodeadventure";
const OTHER: &str = "adv_geode_thlan_collect_organic";

/// A form-B hub spawn of the giver, its 0x336 s1.0 the adventure on offer.
fn giver_spawn(id: u64) -> wire::WorldSpawnEntity {
    let mut own = Body::new(0x00).unwrap();
    own.set_in(0, 0, Val::Str(GIVER.into())).unwrap();
    let mut source = Body::new(0x336).unwrap();
    source.set_in(1, 0, Val::Str(ID.into())).unwrap();
    let mut entity = EntityBuilder::new(0x58, i64::try_from(id).unwrap());
    entity.push(&own).push(&source);
    wire::WorldSpawnEntity {
        entity_id: Some(id),
        entity: entity.assemble().into(),
        ..wire::WorldSpawnEntity::default()
    }
}

pub(super) fn content() -> libretrv_world::WorldContent {
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = vec![
        item(ADVENTURINE, "Crafting"),
        ItemDef {
            used_on_grant: true,
            ..item(AUTO, "Items")
        },
        item(STRONGBOX_KEY, "Items"),
    ];
    let mut content =
        Arc::unwrap_or_clone(tables::placeholder()).with_items(ItemCatalog::from_items(items));
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let claim = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(ADVENTURINE.into(), 350), (AUTO.into(), 1)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    content.claims = Claims::from_claims([(CLAIM.to_owned(), claim)]);
    let adventure = |id: &str, count| Activity {
        id: id.into(),
        category: 6,
        claim: CLAIM.into(),
        duration: 64_800.0,
        objective: Objective {
            kind: "npckilled".into(),
            count,
            tags: vec!["cavecritter".into()],
            own: vec![vec![(1, vec![0x10, u8::try_from(count * 2).unwrap()])]],
            ..Objective::default()
        },
        ..Activity::default()
    };
    let mut book = Activities::default();
    for activity in [adventure(ID, 2), adventure(OTHER, 75)] {
        book.by_id.insert(activity.id.clone(), activity);
    }
    book.active_limits = [(6, 1)].into();
    book.daily_caps = [(6, 5)].into();
    let pool = AdventureSource {
        pool: vec![(ID.into(), 1.0)],
        ..AdventureSource::default()
    };
    book.sources.insert(GIVER.into(), pool);
    content.activities = Arc::new(book);
    content
}

/// A pebble's adventure from its giver to its payout: the giver's interaction stands, the
/// accept answers f6 op 1, a second accept and another Guild adventure are refused (each with
/// the client's own text), the track f9, each tagged kill a step, the met goal completes at the tick with
/// `OnCompletedObjective`, the 350 Adventurine (the auto item left out) and one update of 0x23A and
/// the claim's receipt, and the next entry shows the completion and the day's count.
#[test]
fn a_pebble_adventure_runs_from_its_giver_to_its_payout_and_the_next_entry() {
    use crate::world::content::EntryContext;
    use libretrv_store::WorldKind;
    let giver = 900_010_u64;
    let entry = HubEntry::synthetic(None)
        .unwrap()
        .with_spawn(giver_spawn(giver));
    let mut f =
        Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, Arc::new(content()));
    let classes = super::class_page();
    let players = PlayerBuilder::synthetic();
    let world_content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), world_content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let session = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);

    // The giver's begin stands for the client's dialog; another subject's is cancelled.
    let subject = i64::try_from(giver).unwrap();
    f.host.world_interaction(&mut f.store, session, subject, 5);
    assert!(drain(&mut to_alice).is_empty());
    f.host.world_interaction(&mut f.store, session, 900_011, 6);
    assert_eq!(drain(&mut to_alice), [protocol::cancel_interaction(41, 6)]);

    let objectives =
        |frame: &[RawMessage]| deltas(frame, 41, protocol::objectives::OBJECTIVES_COMPONENT);
    f.host.request_adventure(&mut f.store, session, ID, subject);
    let frames = drain_frames(&mut to_alice);
    let [accept] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    let body = &objectives(accept)[0];
    let doc = libretrv_content::binfab::parse_sections_delta(body);
    assert!(doc.is_complete(), "{doc}");
    assert!(body.windows(ID.len()).any(|w| w == ID.as_bytes()));
    // Held already; the Guild's one at a time; a giver that does not offer it.
    f.host.request_adventure(&mut f.store, session, ID, subject);
    f.host
        .request_adventure(&mut f.store, session, OTHER, subject);
    let line = |key: &str| protocol::keyed_world_line(key, &[]);
    let not_offered =
        libretrv_world::adventures::AdventuresData::builtin().refusal_line("NotOffered");
    assert_eq!(
        drain(&mut to_alice),
        [line("$AdventureActive"), protocol::world_line(not_offered)]
    );
    f.host.track_objective(&mut f.store, session, ID);
    assert_eq!(objectives(&drain(&mut to_alice))[0], {
        let mut body = vec![0x98, 0x01, u8::try_from(ID.len()).unwrap()];
        body.extend_from_slice(ID.as_bytes());
        body.push(0x1e);
        body
    });

    // Kills: an untagged one moves nothing, each tagged one a step.
    let tags = ["cavecritter".to_owned()];
    let bat = ["bat".to_owned()];
    let kill = |tags| Event::Killed {
        prefab: "npc/critter",
        tags,
    };
    f.host.adventure_event(session, &kill(&bat));
    assert!(drain(&mut to_alice).is_empty());
    f.host.adventure_event(session, &kill(&tags));
    f.host.adventure_event(session, &kill(&tags));
    assert_eq!(objectives(&drain(&mut to_alice)).len(), 2);

    // The tick completes it: the event first, the goods, then 0x23A with the receipt.
    f.host.follow_adventures(&mut f.store);
    let frames = drain_frames(&mut to_alice);
    let [done] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    assert_eq!(names(done)[0], "OnCompletedObjective");
    let last = done.last().unwrap();
    let components: Vec<u64> = update_components(last)
        .into_iter()
        .map(|(c, _)| c)
        .collect();
    assert_eq!(
        components,
        [
            protocol::objectives::OBJECTIVES_COMPONENT,
            protocol::CLAIMS_COMPONENT
        ]
    );
    let inventory = f.host.registry().inventory(session).unwrap();
    assert_eq!(inventory.crafting_count(ADVENTURINE), 350);
    assert_eq!(inventory.crafting_count(AUTO), 0);
    // Done today: a new accept is refused.
    f.host.request_adventure(&mut f.store, session, ID, subject);
    assert_eq!(drain(&mut to_alice), [line("$DailyActivityCompleted")]);

    // A relog: the entry's 0x23A holds the completion beside trvd's own and the Guild's count.
    f.host.leave(&mut f.store, session);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let profile = f.host.own_profile(&mut f.store, session).unwrap();
    let at = EntryContext::new(f.hub.0, "hub", WorldKind::Hub, alice.0, 9, 41, [0; 3]);
    let loaded = f
        .host
        .entry
        .player_loaded_messages(&at.with_profile(profile, Vec::new()));
    let own = loaded
        .iter()
        .find(|m| m.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID)
        .unwrap();
    let blob = own.field(2).unwrap().value.as_bytes().unwrap();
    let entity = EntityView::parse(blob).unwrap();
    let objectives = entity
        .component(protocol::objectives::OBJECTIVES_COMPONENT)
        .unwrap();
    let body = objectives.body();
    let doc = libretrv_content::binfab::parse_sections(body);
    let root = doc.root().unwrap();
    let Some(libretrv_content::binfab::Value::StringMap { entries, .. }) = root.get(8) else {
        panic!("f8");
    };
    let done: Vec<&[u8]> = entries.iter().map(|(key, _)| *key).collect();
    assert!(done.contains(&ID.as_bytes()));
    let today = root.items(11).unwrap();
    assert_eq!(today[6].as_zigzag(), Some(1));
}

/// A host over [`content`] whose hub holds the pebble's giver `giver`, its claims payable, and
/// Alice joined as session 1, entity 41.
pub(super) fn pebble_host(
    giver: u64,
    content: libretrv_world::WorldContent,
) -> (Fixture, OutboxReader) {
    let entry = HubEntry::synthetic(None)
        .unwrap()
        .with_spawn(giver_spawn(giver));
    let mut f =
        Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, Arc::new(content));
    let (classes, players) = (super::class_page(), PlayerBuilder::synthetic());
    let world_content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), world_content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    (f, to_alice)
}

/// An f6 entry of a 0x23A delta: its key, its op and its own int fields, `(field, value)`.
type ObjectiveEntry = (String, u8, Vec<(u64, i64)>);

/// The 0x23A deltas among `frames` and each of their f6 entries ([`ObjectiveEntry`]): an entry's
/// own fields are those of its first section after its base, f1.
fn objective_entries(frames: &[RawMessage]) -> Vec<ObjectiveEntry> {
    use libretrv_content::binfab::{self, Value};
    let mut found = Vec::new();
    for body in deltas(frames, 41, protocol::objectives::OBJECTIVES_COMPONENT) {
        let doc = binfab::parse_sections_delta(&body);
        assert!(doc.is_complete(), "{doc}");
        let Some(Value::StringMapDelta { entries, .. }) = doc.root().unwrap().get(6) else {
            continue;
        };
        for (key, entry) in entries {
            let section = match &entry {
                libretrv_content::binfab::DeltaEntry::Replace(value)
                | libretrv_content::binfab::DeltaEntry::Update(value) => match value {
                    Value::Sections(sections) => sections.first().cloned(),
                    Value::Object(object) => Some(object.clone()),
                    _ => None,
                },
                libretrv_content::binfab::DeltaEntry::Remove => None,
            };
            let own = section.map_or_else(Vec::new, |object| {
                let after = object.fields.iter().skip_while(|field| field.number != 1);
                let own = after
                    .skip(1)
                    .filter_map(|f| Some((f.number, f.value.as_zigzag()?)));
                own.collect()
            });
            found.push((String::from_utf8_lossy(key).into_owned(), entry.op(), own));
        }
    }
    found
}

/// The tracked adventure completes with nothing in its place: its completion's 0x23A delta says
/// the tracker is empty (f9 ""), as the official's did, for the client to pick the next one
/// itself; an op 2 alone leaves the client tracking a done adventure, its tracker empty until
/// its next entry (FACT `FUN_140896f70`, `FUN_1403c2df0`, `FUN_1403c24f0`). A completion of one
/// it does not track leaves f9 alone.
#[test]
fn a_tracked_adventure_completed_empties_the_tracker_in_its_completion() {
    use libretrv_content::binfab::{self, Value};
    let giver = 900_010_u64;
    let (mut f, mut to_alice) = pebble_host(giver, content());
    let session = SessionId(1);
    let subject = i64::try_from(giver).unwrap();
    f.host.request_adventure(&mut f.store, session, ID, subject);
    f.host.track_objective(&mut f.store, session, ID);
    drain(&mut to_alice);
    let tags = ["cavecritter".to_owned()];
    let kill = Event::Killed {
        prefab: "npc/critter",
        tags: &tags,
    };
    f.host.adventure_event(session, &kill);
    f.host.adventure_event(session, &kill);
    drain(&mut to_alice);

    f.host.follow_adventures(&mut f.store);
    let told = drain(&mut to_alice);
    let tracked: Vec<Option<String>> =
        deltas(&told, 41, protocol::objectives::OBJECTIVES_COMPONENT)
            .iter()
            .map(|body| {
                let doc = binfab::parse_sections_delta(body);
                let root = doc.root().unwrap();
                match root.get(9) {
                    Some(Value::Bytes(id)) => Some(String::from_utf8_lossy(id).into_owned()),
                    _ => None,
                }
            })
            .collect();
    assert_eq!(tracked, [Some(String::new())]);
    let record = f.host.members[&session].quests.as_ref().unwrap().record();
    assert!(record.tracked.is_empty() && record.reached(ID));

    // Untracked, the next day's run of it completes without a word of the tracker.
    let member = f.host.members.get_mut(&session).unwrap();
    let record = member.quests.as_mut().unwrap().record_mut();
    record.completed.clear();
    record.held.clear();
    record.today = vec![0; record.today.len()];
    f.host.request_adventure(&mut f.store, session, ID, subject);
    f.host.adventure_event(session, &kill);
    f.host.adventure_event(session, &kill);
    drain(&mut to_alice);
    f.host.follow_adventures(&mut f.store);
    let told = drain(&mut to_alice);
    let bodies = deltas(&told, 41, protocol::objectives::OBJECTIVES_COMPONENT);
    let doc = binfab::parse_sections_delta(&bodies[0]);
    assert!(doc.root().unwrap().get(9).is_none());
}

/// What the client counts from: a completion carries the progress at the goal in the type's
/// progress field (OBSERVED, every official completion of such a type), a one-shot's too, which
/// no step told; a `metric` held at a counter of 0 says its 0, since the client's metric state
/// starts at -1 and counts nothing below 0 (FACT `FUN_14070c900`, `FUN_140714040`); a type
/// without a progress field gets no step.
#[test]
fn a_completion_says_its_progress_and_a_metric_its_counter_at_the_hold() {
    const ONCE: &str = "adv_neon_lumin_kill_rampage_01";
    const DUNGEONS: &str = "adv_delves_unique_01";
    const RANK: &str = "expertise_gearcrafting_02_maxskill";
    let mut content = content();
    let mut book = Activities::clone(&content.activities);
    let once = Activity {
        id: ONCE.into(),
        category: 5,
        claim: CLAIM.into(),
        objective: Objective {
            kind: "npckilled".into(),
            count: 1,
            tags: vec!["cavecritter".into()],
            // Its own section, as every install npckilled writes one.
            own: vec![Vec::new()],
            ..Objective::default()
        },
        ..Activity::default()
    };
    let metric = libretrv_content::tables::player_metric("QuestsCompleted").unwrap();
    let dungeons = Activity {
        id: DUNGEONS.into(),
        category: 2,
        objective: Objective {
            kind: "metric".into(),
            metric: Some(metric),
            count: 3,
            own: vec![vec![
                (0, vec![0x00, 0x0e]),
                (1, vec![0x10, 0x06]),
                (2, vec![0x20, 0x01]),
            ]],
            ..Objective::default()
        },
        ..Activity::default()
    };
    let rank = Activity {
        id: RANK.into(),
        category: 1,
        objective: Objective {
            kind: "professionRank".into(),
            count: 250,
            targets: vec!["Gearcrafting".into()],
            ..Objective::default()
        },
        ..Activity::default()
    };
    for activity in [once, dungeons, rank] {
        book.by_id.insert(activity.id.clone(), activity);
    }
    book.active_limits.clear();
    content.activities = Arc::new(book);
    let giver = 900_010_u64;
    let (mut f, mut to_alice) = pebble_host(giver, content);
    let session = SessionId(1);
    for id in [ID, ONCE, DUNGEONS, RANK] {
        f.host
            .accept_adventure(&mut f.store, session, id, (0, true))
            .unwrap();
    }
    let accepted = objective_entries(&drain(&mut to_alice));
    let baseline = accepted.iter().find(|(key, ..)| key == DUNGEONS).unwrap();
    // The counter at the hold, 0, in place of the file's -1.
    assert_eq!(baseline.2, [(0, 7), (1, 3), (2, 0)]);

    // Kills: the pebble's two are steps; the one-shot's is not; a rank moves no field.
    let tags = ["cavecritter".to_owned()];
    let kill = Event::Killed {
        prefab: "npc/critter",
        tags: &tags,
    };
    f.host.adventure_event(session, &kill);
    f.host.adventure_event(session, &kill);
    let rank_event = Event::ProfessionRank {
        profession: "Gearcrafting",
        rank: 3,
    };
    f.host.adventure_event(session, &rank_event);
    let steps = objective_entries(&drain(&mut to_alice));
    let stepped: Vec<(&str, Vec<(u64, i64)>)> = (steps.iter())
        .map(|(key, _, own)| (key.as_str(), own.clone()))
        .collect();
    assert_eq!(stepped, [(ID, vec![(2, 1)]), (ID, vec![(2, 2)])]);

    // The tick completes both kills' adventures, each with its progress at its goal.
    f.host.follow_adventures(&mut f.store);
    let completed = objective_entries(&drain(&mut to_alice));
    let mut completed: Vec<(String, Vec<(u64, i64)>)> = completed
        .into_iter()
        .filter(|(_, op, _)| *op == 2)
        .map(|(key, _, own)| (key, own))
        .collect();
    completed.sort();
    assert_eq!(
        completed,
        [
            (ID.to_owned(), vec![(2, 2)]),
            (ONCE.to_owned(), vec![(2, 1)])
        ]
    );
}

/// The Friday challenge's crystal: its use from the bag gets no answer, as the client asks the
/// player; a NO sends nothing and leaves no adventure held. The YES, `RequestAdventure` with the
/// crystal as giver, accepts its 24-hour adventure and takes the crystal; a second use, the crystal
/// gone, is cancelled. A challenge level reached (the coin game's tier) completes the adventure at
/// the next tick.
#[test]
fn the_challenge_crystal_adds_its_adventure_and_a_challenge_completes_it() {
    const CRYSTAL: &str = "item/consumable/adventurecrystal/auto_24h_challenge_01";
    const CHALLENGE: &str = "adv_auto_24hour_challenge_01";
    let mut content = content();
    let crystal = ItemDef {
        category: "Items".into(),
        adventure: Some(AdventureSource {
            pool: vec![(CHALLENGE.into(), 1.0)],
            ..AdventureSource::default()
        }),
        ..ItemDef::new(CRYSTAL)
    };
    let mut items = content.items.items.clone();
    items.push(crystal);
    content = content.with_items(ItemCatalog::from_items(items));
    let metric = libretrv_content::tables::player_metric("ChallengesCompleted").unwrap();
    let mut book = Activities::clone(&content.activities);
    let challenge = Activity {
        id: CHALLENGE.into(),
        category: libretrv_content::tables::activity_category::AUTO,
        claim: CLAIM.into(),
        duration: 86_400.0,
        objective: Objective {
            kind: "metric".into(),
            metric: Some(metric),
            count: 1,
            ..Objective::default()
        },
        ..Activity::default()
    };
    book.by_id.insert(CHALLENGE.into(), challenge);
    content.activities = Arc::new(book);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (classes, players) = (super::class_page(), PlayerBuilder::synthetic());
    let world_content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), world_content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let held = libretrv_store::ItemRow {
        container: ContainerKind::Adventure.index(),
        slot: 0,
        prefab: CRYSTAL.into(),
        count: 1,
        data: None,
    };
    f.store.items().write(alice, &[held], &[]).unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let session = SessionId(1);
    let inventory = f.host.registry().inventory(session).unwrap();
    let found = (inventory.items()).find(|(.., slot)| slot.item.prefab == CRYSTAL);
    let item = i64::try_from(found.unwrap().2.item.id.0).unwrap();
    assert_eq!(
        f.host.registry().adventure_item(session, item).as_deref(),
        Some(CHALLENGE)
    );

    // The use, and a NO: nothing told, nothing held, the crystal kept.
    f.host.use_box(&mut f.store, session, item, 7);
    assert!(drain(&mut to_alice).is_empty());
    let member = f.host.members.get(&session).unwrap();
    assert!(member.quests.as_ref().unwrap().record().held.is_empty());
    assert_eq!(
        f.host
            .registry()
            .inventory(session)
            .unwrap()
            .count_of(CRYSTAL),
        1
    );

    // The YES: the accept, its giver the crystal, then the crystal taken.
    f.host
        .request_adventure(&mut f.store, session, CHALLENGE, item);
    let told = drain(&mut to_alice);
    let accepted = deltas(&told, 41, protocol::objectives::OBJECTIVES_COMPONENT);
    let [accept] = &accepted[..] else {
        panic!("{} 0x23A deltas", accepted.len());
    };
    assert!(
        accept
            .windows(CHALLENGE.len())
            .any(|w| w == CHALLENGE.as_bytes())
    );
    assert!(accept.windows(8).any(|w| w == item.to_le_bytes()));
    let left = f.host.registry().inventory(session).unwrap();
    assert_eq!(left.count_of(CRYSTAL), 0);
    f.host.use_box(&mut f.store, session, item, 8);
    assert_eq!(drain(&mut to_alice), [protocol::cancel_interaction(41, 8)]);

    // A coin game's tier reached: the adventure completes at the tick.
    f.host.follow_adventures(&mut f.store);
    assert!(drain(&mut to_alice).is_empty());
    f.host.count_challenge(session);
    f.host.follow_adventures(&mut f.store);
    let frames = drain_frames(&mut to_alice);
    let completed = frames
        .iter()
        .find(|frame| names(frame).contains(&"OnCompletedObjective".to_owned()));
    assert!(completed.is_some(), "{frames:?}");
    let record = f
        .host
        .members
        .get(&session)
        .unwrap()
        .quests
        .as_ref()
        .unwrap()
        .record();
    assert!(record.reached(CHALLENGE));
}

/// A made-up spawn pad: a floor of stone under its walking floor, its plug, and the outpost's
/// adventure giver and Adventurine merchant on the floor, as the archive's pads hold them, with a
/// store trvd has no catalog for.
fn shrine_pads() -> libretrv_world::adventure::shrines::ShrinePads {
    shrine_pads_of(&[
        ([3, 8, 2], OUTPOST),
        ([-3, 8, 0], OUTPOST_MERCHANT),
        ([0, 8, -3], UNSERVED_STORE),
    ])
}

/// [`shrine_pads`] standing `objects`, each a prefab at a pad cell.
pub(super) fn shrine_pads_of(
    objects: &[([i32; 3], &str)],
) -> libretrv_world::adventure::shrines::ShrinePads {
    use libretrv_content::blueprint::{BlueprintEntity, Colour, Voxel};
    use libretrv_content::dungeon::{Kit, KitKind, KitPiece, PLUG, piece_cells, piece_shape};
    use libretrv_world::data::KitData;
    use libretrv_world::dungeons::MemoryPieces;
    let voxel = |pos, block_type| Voxel {
        pos,
        block_type,
        colour: Colour { r: 0, g: 0, b: 0 },
        flags: 0,
    };
    let floor = (-6..=6).flat_map(|x| (-6..=6).flat_map(move |z| (0..8).map(move |y| (x, y, z))));
    let mut voxels: Vec<Voxel> = floor.map(|(x, y, z)| voxel([x, y, z], 21)).collect();
    voxels.push(voxel([0, 5, 0], PLUG));
    let mut entities = Vec::new();
    for &(pos, prefab) in objects {
        voxels.push(voxel(pos, 5));
        let mut data = vec![0x08, u8::try_from(prefab.len()).unwrap()];
        data.extend_from_slice(prefab.as_bytes());
        data.push(0x1e);
        entities.push(BlueprintEntity { pos, data });
    }
    let blueprint = libretrv_content::blueprint::Blueprint::from_voxels(voxels, entities);
    let path = std::path::PathBuf::from("spawn_pad_01.blueprint");
    let shape = piece_shape("spawn_pad_01", &path, &blueprint).unwrap();
    let mut source = MemoryPieces::new();
    source.insert(path, piece_cells(&blueprint));
    let kit = Arc::new(Kit {
        name: "spawn_pad_01".into(),
        kind: KitKind::Lair,
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: true,
    });
    let data = KitData::builtin().spawn_shrines.clone();
    let pad = "shrine/highlands/spawn_pad_01".to_owned();
    libretrv_world::adventure::shrines::ShrinePads::new([(pad, kit)], Arc::new(source), data)
}

const OUTPOST: &str = "npc/outpost/highlands_adventure";
const OUTPOST_MERCHANT: &str = "npc/outpost/adventurine_merchant";
/// A store prefab with no catalog of its own nor in data/merchants.yaml.
const UNSERVED_STORE: &str = "npc/depths/merchant_adventureworld";
const STRONGBOX_KEY: &str = "item/key/adventurine";

/// A Novice world with the made-up spawn pads ([`shrine_pads`]), its outpost giver's pool `pool`,
/// joined by Alice (session 1, entity 41).
fn shrine_world(pool: Vec<(String, f32)>) -> ShrineWorld {
    use libretrv_world::worlds::ZoneLevel;
    let mut content = content();
    let mut book = Activities::clone(&content.activities);
    let pool = AdventureSource {
        pool,
        ..AdventureSource::default()
    };
    book.sources.insert(OUTPOST.into(), pool);
    content.activities = Arc::new(book);
    let brains = [(OUTPOST, "immobile"), (OUTPOST_MERCHANT, "wanderer")];
    content.npc_brains = Arc::new(libretrv_content::tables::NpcBrains::from_brains(brains));
    let stores = [(OUTPOST_MERCHANT, 0), (UNSERVED_STORE, 0)];
    content.npc_stores = Arc::new(libretrv_content::tables::NpcStores::from_stores(stores));
    let grounds = AdventureGrounds {
        shrines: Some(Arc::new(shrine_pads())),
        ..AdventureGrounds::blank()
    };
    let entry = synthetic();
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, entry, None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, ZoneLevel::NOVICE, Some(42));
    f.hub = hosted.unwrap().world.id;
    let alice = f.account("Alice");
    let (mut to_alice, mut joined) = f.join(1, alice, 41);
    joined.extend(drain(&mut to_alice));
    let instance = f.host.registry().instance(f.hub).unwrap();
    // One of each a starting hex; those near the arrival have their entities.
    let placed = |path: &str| {
        let objects: Vec<_> = instance.objects().filter(|o| o.path == path).collect();
        let near = objects.iter().filter_map(|object| object.entity);
        let ids: Vec<i64> = near.filter_map(|id| i64::try_from(id.0).ok()).collect();
        (objects.len(), ids)
    };
    let (givers, merchants) = (placed(OUTPOST), placed(OUTPOST_MERCHANT));
    let unserved = placed(UNSERVED_STORE).1;
    ShrineWorld {
        f,
        to_alice,
        joined,
        givers,
        merchants,
        unserved,
    }
}

/// What [`shrine_world`] made: the fixture, Alice's outbox and what her join sent, and the giver's
/// and the merchant's placed objects, each the count in the world and the entity ids of those near
/// the arrival, and the ids of the unserved store's near it.
struct ShrineWorld {
    f: Fixture,
    to_alice: OutboxReader,
    joined: Vec<RawMessage>,
    givers: (usize, Vec<i64>),
    merchants: (usize, Vec<i64>),
    unserved: Vec<i64>,
}

/// The spawn of `id` among `messages`.
fn spawn_in(messages: &[RawMessage], id: i64) -> wire::WorldSpawnEntity {
    let id = u64::try_from(id).unwrap();
    let spawn = messages.iter().find_map(|message| {
        let spawn = wire::WorldSpawnEntity::from_raw(message).ok()?;
        (spawn.entity_id == Some(id)).then_some(spawn)
    });
    spawn.unwrap_or_else(|| panic!("no spawn of {id}"))
}

/// A Novice world's spawn shrines stand their NPCs as the world's objects, one of each a starting
/// hex: the adventure giver's begin stands for the client's dialog and its `RequestAdventure` is
/// accepted.
#[test]
fn a_spawn_shrines_giver_gives_its_adventure() {
    let ShrineWorld {
        mut f,
        mut to_alice,
        givers: (all, givers),
        ..
    } = shrine_world(vec![(ID.into(), 1.0)]);
    let session = SessionId(1);
    // The official Novice world's eight starting hexes.
    assert_eq!(all, 8);
    let giver = givers[0];

    f.host.world_interaction(&mut f.store, session, giver, 5);
    assert!(drain(&mut to_alice).is_empty());
    f.host.request_adventure(&mut f.store, session, ID, giver);
    let frames = drain_frames(&mut to_alice);
    let [accept] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    let body = &deltas(accept, 41, protocol::objectives::OBJECTIVES_COMPONENT)[0];
    assert!(body.windows(ID.len()).any(|w| w == ID.as_bytes()));
}

/// A shrine's NPCs are born as the client interacts with them: each running its brain, its
/// behaviour host's f1 the component that runs it, there with the brain's states (OBSERVED, c1's
/// outpost giver and merchant; else an NPC store's begin ends the game, FACT `FUN_1406fe2a0`), and
/// the giver with the adventure it offers in its 0x336 s1.0, drawn from its prefab's pool, without
/// which the client shows it no prompt (FACT `FUN_1405f5da0`). The giver's draw stands for the
/// next player, and its `RequestAdventure` takes the adventure it shows, not the pool's other one.
#[test]
fn a_shrines_npcs_are_born_running_their_brains_and_the_giver_offering_what_it_accepts() {
    let ShrineWorld {
        mut f,
        mut to_alice,
        joined,
        givers: (_, givers),
        merchants: (_, merchants),
        ..
    } = shrine_world(vec![(ID.into(), 1.0), (OTHER.into(), 1.0)]);
    let offer_in = |messages: &[RawMessage], id: i64| {
        let spawn = spawn_in(messages, id);
        let overrides = libretrv_entity::UpdateView::parse_lenient(&spawn.entity).unwrap();
        let source = overrides.component(protocol::objectives::SOURCE_COMPONENT)?;
        match source.get(1, 0) {
            Some(Val::Str(offer)) => Some(offer),
            other => panic!("0x336 s1.0 {other:?}"),
        }
    };
    let offers: Vec<String> = givers
        .iter()
        .map(|&id| offer_in(&joined, id).unwrap())
        .collect();
    assert!(offers.iter().all(|offer| offer == ID || offer == OTHER));
    let giver = givers[0];
    assert_eq!(
        spawn_in(&joined, giver).asset_path.as_deref(),
        Some(OUTPOST)
    );
    assert_eq!(offer_in(&joined, merchants[0]), None);
    let brain_in = |id: i64| {
        let spawn = spawn_in(&joined, id);
        let overrides = libretrv_entity::UpdateView::parse_lenient(&spawn.entity).unwrap();
        let host = overrides
            .component(libretrv_entity::wires::BEHAVIOUR_HOST)
            .unwrap();
        let Some(Val::Int(runner)) = host.get(0, 1) else {
            panic!("0xDE f1");
        };
        let states = overrides
            .component(u64::try_from(runner).unwrap() * 2)
            .unwrap();
        let states = states.patch(1, 0).unwrap().entries;
        (
            runner,
            states.iter().map(|(key, _)| *key).collect::<Vec<u64>>(),
        )
    };
    assert_eq!(brain_in(giver), (59, vec![1, 8]));
    assert_eq!(brain_in(merchants[0]), (269, vec![1, 7, 8]));
    let bob = f.account("Bob");
    let (mut to_bob, mut shown) = f.join(2, bob, 42);
    shown.extend(drain(&mut to_bob));
    assert_eq!(offer_in(&shown, giver).as_ref(), Some(&offers[0]));
    drain(&mut to_alice);

    let session = SessionId(1);
    let offer = &offers[0];
    let other = if offer == ID { OTHER } else { ID };
    f.host
        .request_adventure(&mut f.store, session, other, giver);
    let not_offered =
        libretrv_world::adventures::AdventuresData::builtin().refusal_line("NotOffered");
    assert_eq!(drain(&mut to_alice), [protocol::world_line(not_offered)]);
    f.host
        .request_adventure(&mut f.store, session, offer, giver);
    let frames = drain_frames(&mut to_alice);
    let [accept] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    let body = &deltas(accept, 41, protocol::objectives::OBJECTIVES_COMPONENT)[0];
    assert!(body.windows(offer.len()).any(|w| w == offer.as_bytes()));
}

/// A shrine's Outpost Merchant is born with the official catalog in its 0x218 s1 f0 (the client's
/// window reads the first catalog unchecked, FACT `FUN_1403537b0`), its begin stands for that
/// window, a purchase of the Strongbox Key takes 500 Adventurine and gives the key, one it cannot
/// pay for is refused alone and changes nothing, and a store trvd has no catalog for is not shown.
#[test]
fn a_spawn_shrines_merchant_sells_its_catalog_for_adventurine() {
    let ShrineWorld {
        mut f,
        mut to_alice,
        joined,
        merchants: (_, merchants),
        unserved,
        ..
    } = shrine_world(vec![(ID.into(), 1.0)]);
    let (session, merchant) = (SessionId(1), merchants[0]);
    let spawn = spawn_in(&joined, merchant);
    let overrides = libretrv_entity::UpdateView::parse_lenient(&spawn.entity).unwrap();
    let store = overrides.component(0x218).expect("the spawn's 0x218");
    let Some(Val::List(catalogs)) = store.get(1, 0) else {
        panic!("0x218 s1 f0");
    };
    let [Val::Obj(catalog)] = &catalogs[..] else {
        panic!("{} catalogs", catalogs.len());
    };
    let Some(Val::List(offers)) = catalog.get(0, 0) else {
        panic!("the catalog's offers");
    };
    let fields = |offer: &Val, num| match offer {
        Val::Obj(offer) => offer.get(0, num).cloned(),
        _ => None,
    };
    let text = |text: &str| Some(Val::Str(text.into()));
    assert_eq!(offers.len(), 3);
    assert_eq!(fields(&offers[0], 0), text(STRONGBOX_KEY));
    assert_eq!(fields(&offers[0], 2), text(ADVENTURINE));
    assert_eq!(fields(&offers[0], 3), Some(Val::Int(500)));
    let shown = |id: i64| {
        let id = u64::try_from(id).unwrap();
        let spawns = joined
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        spawns.into_iter().any(|spawn| spawn.entity_id == Some(id))
    };
    assert!(!unserved.is_empty() && !unserved.iter().any(|&id| shown(id)));

    let alice = f.account("Alice");
    let stack = [libretrv_world::ItemStack::new(ADVENTURINE, 600)];
    f.host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    drain(&mut to_alice);
    f.host.world_interaction(&mut f.store, session, merchant, 6);
    assert!(drain(&mut to_alice).is_empty());
    let held = |f: &Fixture| {
        let inventory = f.host.registry().inventory(session).unwrap();
        (
            inventory.count_of(ADVENTURINE),
            inventory.count_of(STRONGBOX_KEY),
        )
    };
    f.host.purchase(&mut f.store, session, 0, 0);
    let frames = drain_frames(&mut to_alice);
    let [bought] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    assert_eq!(
        bought.first(),
        Some(&protocol::purchase_completed_official(41, 0))
    );
    assert_eq!(held(&f), (100, 1));
    f.host.purchase(&mut f.store, session, 0, 0);
    let refused = protocol::purchase_completed(41, 0, false);
    assert_eq!(drain(&mut to_alice), [refused]);
    assert_eq!(held(&f), (100, 1));
}

/// A Novice world's Good Karma monkeys stand in its highlands hexes as their prefab's givers
/// (`libretrv_world::npcs::good_karma`): a monkey's begin stands for the client's dialog, and its
/// `RequestAdventure` takes its adventure with the monkey as the giver.
#[test]
fn a_good_karma_monkey_gives_its_adventure() {
    use libretrv_world::worlds::ZoneLevel;
    const MONKEY: &str = "npc/goodkarma/monkey_martialarts_ore_common";
    const KARMA: &str = "adv_good_karma_ore_common";
    let mut content = content();
    let mut book = Activities::clone(&content.activities);
    let karma = Activity {
        id: KARMA.into(),
        category: libretrv_content::tables::activity_category::QUESTS,
        claim: CLAIM.into(),
        objective: Objective {
            kind: "itemacquired".into(),
            targets: vec!["item/crafting/ore_common".into()],
            count: 250,
            ..Objective::default()
        },
        ..Activity::default()
    };
    book.by_id.insert(KARMA.into(), karma);
    let pool = AdventureSource {
        pool: vec![(KARMA.into(), 1.0)],
        ..AdventureSource::default()
    };
    book.sources.insert(MONKEY.into(), pool);
    content.activities = Arc::new(book);
    let brains = [(MONKEY, "wanderer")];
    content.npc_brains = Arc::new(libretrv_content::tables::NpcBrains::from_brains(brains));
    let (entry, content) = (synthetic(), Arc::new(content));
    let grounds = AdventureGrounds::blank();
    let mut f = Fixture::start_with_grounds(None, entry, None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let world = f
        .host
        .create_tier_world(&mut f.store, admin, ZoneLevel::NOVICE, Some(42));
    f.hub = world.unwrap().world.id;
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let instance = f.host.registry().instance(f.hub).unwrap();
    let monkeys: Vec<_> = (instance.objects())
        .filter(|object| object.path == MONKEY)
        .map(|object| object.id)
        .collect();
    assert!(!monkeys.is_empty(), "no monkey in the Novice world");
    let monkey = f.host.registry.object_entity(f.hub, monkeys[0]).unwrap();
    let subject = i64::try_from(monkey.0).unwrap();

    let session = SessionId(1);
    f.host.world_interaction(&mut f.store, session, subject, 5);
    assert!(drain(&mut to_alice).is_empty(), "the begin stands");
    f.host
        .request_adventure(&mut f.store, session, KARMA, subject);
    let told = drain(&mut to_alice);
    let accepted = deltas(&told, 41, protocol::objectives::OBJECTIVES_COMPONENT);
    let [accept] = &accepted[..] else {
        panic!("{} 0x23A deltas", accepted.len());
    };
    assert!(accept.windows(KARMA.len()).any(|w| w == KARMA.as_bytes()));
    assert!(accept.windows(8).any(|w| w == monkey.0.to_le_bytes()));
}

/// The owner's report: mined Formicite never counted toward its Agency adventure, whose `metric`
/// step watches FormiciteMined (38), a counter nothing fed. Each Formicite ore broken by the block
/// tool, its cube flying into the bag, now raises it, told in the next 0x1F2 delta for the client
/// to count from (its progress the counter less the hold's f2); the second one meets the goal at
/// the same tick, which completes the adventure and raises AdventuresCompleted (70) in the same
/// delta.
#[test]
fn mined_formicite_counts_toward_its_adventure_and_the_completion_counts_too() {
    use libretrv_content::kiwi::{self, ChunkCells};
    use libretrv_content::tables::{activity_category, player_metric};
    use libretrv_entity::{Change, UpdateView, Val};
    const FORMICITE: &str = "adventure_candoria_formicite_01";
    const ORE: &str = "item/crafting/ore_uncommon";
    let (mined, completed) = (
        player_metric("FormiciteMined"),
        player_metric("AdventuresCompleted"),
    );
    let (mined, completed) = (mined.unwrap(), completed.unwrap());

    // Two Formicite ores (value 1) in the grass of a column past the hub's plaza.
    let ores = [[88, 40, 64], [89, 40, 64]];
    let mut column = columns::tests::synthetic_column(40, 0);
    for [x, y, z] in ores {
        let chunk = &mut column.chunks[y as usize / kiwi::CHUNK_EDGE];
        let at = ChunkCells::index(
            x as usize - 80,
            y as usize % kiwi::CHUNK_EDGE,
            z as usize - 64,
        );
        let ore = Cell {
            kind: libretrv_world::adventure::ORE_KIND,
            data: 1,
            light: 0,
        };
        chunk.cells.as_mut().unwrap().set(at.unwrap(), ore);
    }
    let mut entry = columns::tests::sample_entry();
    entry.push(columns::tests::entry_column(80, 64, &column));

    let mut content = content();
    let mut items = content.items.items.clone();
    items.push(ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(ORE)
    });
    content = content.with_items(ItemCatalog::from_items(items));
    let mut book = Activities::clone(&content.activities);
    let adventure = Activity {
        id: FORMICITE.into(),
        category: activity_category::AGENCY,
        claim: CLAIM.into(),
        duration: 64_800.0,
        objective: Objective {
            kind: "metric".into(),
            metric: Some(mined),
            count: 2,
            ..Objective::default()
        },
        ..Activity::default()
    };
    book.by_id.insert(FORMICITE.into(), adventure);
    content.activities = Arc::new(book);
    let model = columns::HubModel::from_entry(&entry).unwrap();
    let block_entities = model.block_entities();
    let map = MapStream {
        terrain: model.terrain(&content.blocks).unwrap(),
        block_entities,
        settings: None,
        objects: Vec::new(),
    };
    let mut f =
        Fixture::start_with_content(Some(map), synthetic(), None, FIRST_ID, Arc::new(content));
    let (classes, players) = (super::class_page(), PlayerBuilder::synthetic());
    let world_content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), world_content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let session = SessionId(1);
    f.host
        .accept_adventure(&mut f.store, session, FORMICITE, (0, true))
        .unwrap();
    f.moved(1, [88.5, 41.0, 66.5]);
    let start = Instant::now();
    f.host.think(&mut f.store, start);
    drain(&mut to_alice);

    // The 0x1F2 deltas told among `frames`, each `(index, value)`.
    let told = |frames: &[Vec<RawMessage>]| -> Vec<Vec<(u64, Val)>> {
        let updates = frames.iter().flatten();
        let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
        let deltas = updates.filter_map(|message| {
            let run = message.field(1)?.value.as_bytes()?.to_vec();
            let update = UpdateView::parse(&run).ok()?;
            let patch = update.component(protocol::METRICS_COMPONENT)?.patch(0, 0)?;
            let set = patch
                .entries
                .into_iter()
                .map(|(index, change)| match change {
                    Change::Update(value) | Change::Replace(value) => (index, value),
                });
            Some(set.collect())
        });
        deltas.collect()
    };
    let completion = |frames: &[Vec<RawMessage>]| {
        (frames.iter()).any(|frame| names(frame).contains(&"OnCompletedObjective".to_owned()))
    };
    let mut mine = |f: &mut Fixture, pos: [i32; 3], at: Instant| {
        f.host
            .build(&mut f.store, session, BuildRequest::Destroy { pos }, at);
        f.host.think(&mut f.store, at);
        drain_frames(&mut to_alice)
    };

    let frames = mine(&mut f, ores[0], start + Duration::from_secs(2));
    let bag = f.host.registry().inventory(session).unwrap();
    assert_eq!(bag.count_of(ORE), 1, "the ore's cube collects itself");
    let destroyed = player_metric("BlocksDestroyed").unwrap() as u64;
    let both = vec![(destroyed, Val::Int(1)), (mined as u64, Val::Int(1))];
    assert_eq!(told(&frames), [both]);
    assert!(!completion(&frames));
    let frames = mine(&mut f, ores[1], start + Duration::from_secs(4));
    assert!(completion(&frames), "the goal met at the tick");
    let [delta] = &told(&frames)[..] else {
        panic!("one 0x1F2 delta");
    };
    assert!(delta.contains(&(mined as u64, Val::Int(2))), "{delta:?}");
    assert!(
        delta.contains(&(completed as u64, Val::Int(1))),
        "{delta:?}"
    );
    let record = f.host.members[&session].quests.as_ref().unwrap().record();
    assert!(record.reached(FORMICITE));
}

/// During an event its daily adventure is offered and completing it pays its claim: in Snowfest
/// (data/adventures.yaml `events`) the player's completions hold the givers' gate, the hub stands
/// the Candoria giver as the server's object with its adventure in its 0x336, the request takes
/// it, two snowmen complete it and its 25 Pristine Snow are paid; once Snowfest ended the gate and
/// the giver go.
#[test]
fn during_an_event_its_daily_adventure_is_offered_and_completing_it_pays_its_claim() {
    use crate::world::content::calendar_testing::at;
    use crate::world::content::{Calendar, CalendarData};
    const EVENT_GIVER: &str = "npc/events/2024/december_hub_quest_candy";
    const DAILY: &str = "dec_2024_daily_candy";
    const DAILY_CLAIM: &str = "dec_2024_daily";
    const SNOW: &str = "item/crafting/events/december2024_pristine_snow";
    const SNOWMAN: &str = "npc/events/2024/december_adv_biped_snowman";
    const GATE: &str = "event_december2026_10";
    const HOUR: i64 = 3_600_000;
    let mut content = content();
    let mut items = content.items.items.clone();
    items.push(ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(SNOW)
    });
    content = content.with_items(ItemCatalog::from_items(items));
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let claim = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(SNOW.into(), 25)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    content.claims = Claims::from_claims([(DAILY_CLAIM.to_owned(), claim)]);
    let mut book = Activities::clone(&content.activities);
    let daily = Activity {
        id: DAILY.into(),
        category: libretrv_content::tables::activity_category::AUTO,
        claim: DAILY_CLAIM.into(),
        duration: 64_800.0,
        objective: Objective {
            kind: "npckilled".into(),
            count: 2,
            targets: vec![SNOWMAN.into()],
            ..Objective::default()
        },
        ..Activity::default()
    };
    book.by_id.insert(DAILY.into(), daily);
    let pool = AdventureSource {
        pool: vec![(DAILY.into(), 1.0)],
        ..AdventureSource::default()
    };
    book.sources.insert(EVENT_GIVER.into(), pool);
    content.activities = Arc::new(book);
    let calendar = Calendar::new(
        CalendarData::builtin(),
        true,
        Vec::new(),
        Default::default(),
    );
    let grounds = AdventureGrounds {
        calendar: Arc::new(calendar),
        ..AdventureGrounds::blank()
    };
    let entry = Arc::new(HubEntry::synthetic(None).unwrap());
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, entry, None, FIRST_ID, content, grounds);
    // Wednesday 2026-12-16 12:00 UTC: Snowfest runs from the 15th to the 29th.
    f.host
        .registry
        .set_wall_clock(Instant::now(), at(2026, 12, 16) + HOUR);
    let (classes, players) = (super::class_page(), PlayerBuilder::synthetic());
    let world_content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), world_content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let session = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let gated = |f: &Fixture| {
        let member = &f.host.members[&session];
        member
            .quests
            .as_ref()
            .unwrap()
            .record()
            .completed
            .contains_key(GATE)
    };
    assert!(gated(&f));

    // The tick stands the giver, shown with its offer.
    f.host.follow_adventures(&mut f.store);
    let instance = f.host.registry().instance(f.hub).unwrap();
    let giver = instance.objects().find(|object| object.path == EVENT_GIVER);
    let giver = i64::try_from(giver.unwrap().entity.unwrap().0).unwrap();
    let spawned = drain(&mut to_alice);
    let spawn = spawn_in(&spawned, giver);
    assert!(
        spawn
            .entity
            .windows(DAILY.len())
            .any(|w| w == DAILY.as_bytes())
    );

    // Its request takes the adventure; two snowmen meet it; the tick pays the claim.
    f.host
        .request_adventure(&mut f.store, session, DAILY, giver);
    let frames = drain_frames(&mut to_alice);
    let [accept] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    let body = &deltas(accept, 41, protocol::objectives::OBJECTIVES_COMPONENT)[0];
    assert!(body.windows(DAILY.len()).any(|w| w == DAILY.as_bytes()));
    let kill = Event::Killed {
        prefab: SNOWMAN,
        tags: &[],
    };
    f.host.adventure_event(session, &kill);
    f.host.adventure_event(session, &kill);
    drain(&mut to_alice);
    f.host.follow_adventures(&mut f.store);
    let frames = drain_frames(&mut to_alice);
    let [done] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    assert_eq!(names(done)[0], "OnCompletedObjective");
    let inventory = f.host.registry().inventory(session).unwrap();
    assert_eq!(inventory.crafting_count(SNOW), 25);

    // The day after Snowfest: the gate goes, the giver with it.
    f.host
        .registry
        .set_wall_clock(Instant::now(), at(2026, 12, 30) + HOUR);
    f.host.think(&mut f.store, Instant::now());
    f.host.think(&mut f.store, Instant::now());
    assert!(!gated(&f));
    let instance = f.host.registry().instance(f.hub).unwrap();
    assert!(instance.objects().all(|object| object.path != EVENT_GIVER));
}

/// The hub's givers as the client is told them once in play and at each turn (QF4, G5, G10): a
/// giver of a pool shows the offer drawn for its id and its rotation's turn, over the capture's
/// s1.0, and only that one is taken; at the next turn whose draw differs the tick tells the new
/// one, and nothing within a turn; a yearly event's giver off its event and a giver of an event
/// daily no event names stand with an empty s1.0 and refuse their adventure.
#[test]
fn a_givers_offer_turns_with_its_rotation_and_one_off_its_event_offers_nothing() {
    const EVENT_GIVER: &str = "npc/events/2024/december_hub_quest_candy";
    const EVENT_DAILY: &str = "dec_2024_daily_candy";
    const LOOSE_GIVER: &str = "npc/events/hub_capybara";
    const LOOSE_DAILY: &str = "feb_2025_daily_capybara";
    const ROTATION_MS: i64 = 54_000_000;
    let spawn_of = |id: u64, prefab: &str| {
        let mut own = Body::new(0x00).unwrap();
        own.set_in(0, 0, Val::Str(prefab.into())).unwrap();
        let mut source = Body::new(0x336).unwrap();
        source.set_in(1, 0, Val::Str(ID.into())).unwrap();
        let mut entity = EntityBuilder::new(0x58, i64::try_from(id).unwrap());
        entity.push(&own).push(&source);
        wire::WorldSpawnEntity {
            entity_id: Some(id),
            entity: entity.assemble().into(),
            ..wire::WorldSpawnEntity::default()
        }
    };
    let mut content = content();
    let mut book = Activities::clone(&content.activities);
    for daily in [EVENT_DAILY, LOOSE_DAILY] {
        let activity = Activity {
            id: daily.into(),
            category: libretrv_content::tables::activity_category::AUTO,
            claim: CLAIM.into(),
            duration: 64_800.0,
            ..Activity::default()
        };
        book.by_id.insert(daily.into(), activity);
    }
    // The pool's giver turns at the outposts' 54,000 s; the others never.
    let source = |pool: Vec<(String, f32)>, rotation| AdventureSource {
        pool,
        rotation,
        ..AdventureSource::default()
    };
    let pool = vec![(ID.into(), 1.0), (OTHER.into(), 1.0)];
    book.sources.insert(GIVER.into(), source(pool, 54_000.0));
    for (giver, daily) in [(EVENT_GIVER, EVENT_DAILY), (LOOSE_GIVER, LOOSE_DAILY)] {
        book.sources
            .insert(giver.into(), source(vec![(daily.into(), 1.0)], 0.0));
    }
    let giver_source = book.sources[GIVER].clone();
    content.activities = Arc::new(book);
    let (giver, event_giver, loose_giver) = (900_010_u64, 900_011_u64, 900_012_u64);
    let entry = HubEntry::synthetic(None)
        .unwrap()
        .with_spawn(spawn_of(giver, GIVER))
        .with_spawn(spawn_of(event_giver, EVENT_GIVER))
        .with_spawn(spawn_of(loose_giver, LOOSE_GIVER));
    let mut f =
        Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, Arc::new(content));
    let (classes, players) = (super::class_page(), PlayerBuilder::synthetic());
    let world_content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), world_content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    // A turn's first second, mid 2026.
    let start = ROTATION_MS * 33_000 + 1_000;
    let clock = |f: &mut Fixture, ms| f.host.registry.set_wall_clock(Instant::now(), ms);
    clock(&mut f, start);
    let offer_at = |ms| {
        let entity = libretrv_world::EntityId(giver);
        super::super::adventures::placed_offer(&giver_source, entity, ms).unwrap()
    };
    let told = |id: u64, offer: &str| {
        protocol::entity_update(id, &[protocol::objectives::offer_component(offer)])
    };
    let alice = f.account("Alice");
    let session = SessionId(1);
    let (mut to_alice, mut joined) = f.join(1, alice, 41);
    joined.extend(drain(&mut to_alice));
    let first = offer_at(start);
    assert!(joined.contains(&told(giver, first)), "{first}");
    assert!(joined.contains(&told(event_giver, "")));
    assert!(joined.contains(&told(loose_giver, "")));
    // A request to a giver that offers nothing is refused with a line the player sees, no accept
    // (`quest_ledger`).
    let subject = |id: u64| i64::try_from(id).unwrap();
    let refused = protocol::world_line(
        libretrv_world::adventures::AdventuresData::builtin().refusal_line("NotOffered"),
    );
    for (daily, id) in [(EVENT_DAILY, event_giver), (LOOSE_DAILY, loose_giver)] {
        f.host
            .request_adventure(&mut f.store, session, daily, subject(id));
        assert_eq!(
            drain(&mut to_alice),
            std::slice::from_ref(&refused),
            "{daily}"
        );
    }

    // Within the turn the tick tells nothing; the first turn of another draw tells it.
    f.host.follow_givers();
    clock(&mut f, start + ROTATION_MS - 2_000);
    f.host.follow_givers();
    assert!(drain(&mut to_alice).is_empty());
    let turns = (1..64).map(|turn| start + turn * ROTATION_MS);
    let next = turns.clone().find(|&ms| offer_at(ms) != first).unwrap();
    clock(&mut f, next);
    f.host.follow_givers();
    let second = offer_at(next);
    assert_eq!(
        drain(&mut to_alice),
        [told(giver, second)],
        "{first} then {second}"
    );
    // The old draw is refused; the days the clock moved are told first (f11, the ledger's change).
    f.host
        .request_adventure(&mut f.store, session, first, subject(giver));
    let answer = drain(&mut to_alice);
    assert_eq!(answer.last(), Some(&refused), "{answer:?}");
    assert!(answer.len() <= 2, "{answer:?}");
    f.host
        .request_adventure(&mut f.store, session, second, subject(giver));
    let frames = drain_frames(&mut to_alice);
    let [accept] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    let body = &deltas(accept, 41, protocol::objectives::OBJECTIVES_COMPONENT)[0];
    assert!(body.windows(second.len()).any(|w| w == second.as_bytes()));
}

/// With the calendar on, a game day's first entry pays the weekday's crystal's claim (a
/// Wednesday's, the gem upgrades), whose crystal is used on grant: its 24-hour adventure held and
/// no bag holding it, both in the entry; a second entry that day holds nothing more, and the next
/// Wednesday's start, the player still in, tells them in one frame, the crystal in the claim's
/// receipt (0x2E8) and in no bag add (OBSERVED).
#[test]
fn the_days_first_entry_holds_its_24_hour_adventure_and_pays_its_crystal() {
    use crate::world::content::calendar_testing::at;
    use crate::world::content::{Calendar, CalendarData};
    const ADVENTURE: &str = "adv_auto_24hour_gemupgrades_01";
    const BONUS: &str = "adventurecrystal_adv_auto_24h_gemupgrades_01_bonus_login";
    const CRYSTAL: &str = "item/consumable/adventurecrystal/auto_24h_gemupgrades_01";
    let mut content = content();
    let crystal = ItemDef {
        category: "Items".into(),
        adventure: Some(AdventureSource {
            pool: vec![(ADVENTURE.into(), 1.0)],
            ..AdventureSource::default()
        }),
        used_on_grant: true,
        ..ItemDef::new(CRYSTAL)
    };
    let mut items = content.items.items.clone();
    items.push(crystal);
    content = content.with_items(ItemCatalog::from_items(items));
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let claim = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(CRYSTAL.into(), 1)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    content.claims = Claims::from_claims([(BONUS.to_owned(), claim)]);
    let mut book = Activities::clone(&content.activities);
    let adventure = Activity {
        id: ADVENTURE.into(),
        category: libretrv_content::tables::activity_category::AUTO,
        duration: 86_400.0,
        objective: Objective {
            kind: "metric".into(),
            metric: Some(30),
            count: 1,
            ..Objective::default()
        },
        ..Activity::default()
    };
    book.by_id.insert(ADVENTURE.into(), adventure);
    content.activities = Arc::new(book);
    let calendar = Calendar::new(
        CalendarData::builtin(),
        true,
        Vec::new(),
        Default::default(),
    );
    let grounds = AdventureGrounds {
        calendar: Arc::new(calendar),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    // Wednesday 2026-12-02 12:00 UTC, between November's event and December's.
    let noon = at(2026, 12, 2) + 3_600_000;
    f.host.registry.set_wall_clock(Instant::now(), noon);
    let (classes, players) = (super::class_page(), PlayerBuilder::synthetic());
    let world_content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), world_content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let session = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let crystals = |f: &Fixture| (f.host.registry().inventory(session).unwrap()).count_of(CRYSTAL);
    assert_eq!(crystals(&f), 0);
    let member = &f.host.members[&session];
    let ends = member
        .quests
        .as_ref()
        .unwrap()
        .record()
        .get(ADVENTURE)
        .unwrap()
        .ends;
    let lasts = ends.unwrap() - noon - 86_400_000;
    assert!((0..60_000).contains(&lasts), "{lasts}");
    let shown = f.host.objectives_shown(session).unwrap();
    assert!(
        shown
            .windows(ADVENTURE.len())
            .any(|w| w == ADVENTURE.as_bytes())
    );

    // Another entry that day: nothing more.
    f.host.leave(&mut f.store, session);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    f.host.follow_adventures(&mut f.store);
    assert!(drain(&mut to_alice).is_empty());
    assert_eq!(crystals(&f), 0);

    // The next Wednesday's start, Alice still in: told in one frame, the last.
    let week = noon + 7 * 86_400_000;
    f.host.registry.set_wall_clock(Instant::now(), week);
    f.host.follow_adventures(&mut f.store);
    let frames = drain_frames(&mut to_alice);
    let held = deltas(
        frames.last().unwrap(),
        41,
        protocol::objectives::OBJECTIVES_COMPONENT,
    );
    assert!(
        held[0]
            .windows(ADVENTURE.len())
            .any(|w| w == ADVENTURE.as_bytes())
    );
    assert_eq!(crystals(&f), 0);
    assert_eq!(
        told_of(&frames, CRYSTAL),
        (true, false),
        "a receipt, no bag add"
    );
}

/// Whether `frames` hold a claim receipt (0x2E8), and whether any entity update in them names
/// `item` (a bag add would): the made-up claims' receipts name no item.
fn told_of(frames: &[Vec<RawMessage>], item: &str) -> (bool, bool) {
    let components: Vec<(u64, Vec<u8>)> = (frames.iter().flatten())
        .filter(|message| wire::WorldEntityUpdate::from_raw(message).is_ok())
        .flat_map(update_components)
        .collect();
    let receipt = (components.iter()).any(|(kind, _)| *kind == protocol::CLAIMS_COMPONENT);
    let named =
        (components.iter()).any(|(_, body)| body.windows(item.len()).any(|w| w == item.as_bytes()));
    (receipt, named)
}

/// With the install `TRV_INSTALL` names: every event giver of data/adventures.yaml offers one
/// adventure the book holds, with a claim, and every day's 24-hour adventure and crystal claim
/// are the install's.
#[test]
fn the_installs_event_givers_and_login_crystals_are_whole() {
    use libretrv_world::adventures::AdventuresData;
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let root = std::path::PathBuf::from(root);
    if !root.join("manifest.txt").is_file() {
        eprintln!("no TRV install at {}: skipped", root.display());
        return;
    }
    let content = tables::from_install(&root).expect("the content loads");
    let (book, claims) = (&content.activities, &content.claims);
    let data = AdventuresData::builtin();
    for giver in data.events.values().flat_map(|row| &row.givers) {
        let source = book.source(&giver.prefab);
        let pool = source.map_or(&[][..], |source| &source.pool[..]);
        let [(offer, _)] = pool else {
            panic!("{}: pool {pool:?}", giver.prefab);
        };
        let claim = &book.get(offer).unwrap().claim;
        assert!(claims.get(claim).is_some(), "{offer}: {claim}");
    }
    for row in &data.login_crystal {
        assert!(book.get(&row.adventure).is_some(), "{}", row.adventure);
        assert!(claims.get(&row.claim).is_some(), "{}", row.claim);
    }
}

/// The delve's adventures (D10). Its cannot-advance NPC, born in a delve's world, is a giver:
/// its spawn carries its offer in 0x336, its begin stands for the dialog, and its
/// `RequestAdventure` for adv_daily_delve_findgeodian is taken; an interaction with it then moves
/// that adventure, which the tick completes. A boss's death credits its tier's quest
/// (`delve_boss_<boss>`) to the delve's zone: adv_daily_delve_bosses steps 1/2 and completes on
/// the third in the death's frame, after the kill's GrantExperience, with its own experience
/// before its `OnCompletedObjective` (OBSERVED run 4 T115), the lair's QuestRewardsGranted after
/// them all (OBSERVED conn 18), and Welcome Back's delve step, which
/// names the quest, with it; neither golden-thread delve row completes at once any longer. With
/// the install `TRV_INSTALL` names, the definitions mirrored here are its own.
#[test]
fn a_delves_giver_npc_and_boss_deaths_move_its_adventures() {
    use libretrv_world::adventures::AdventuresData;
    use libretrv_world::delves::births::DelveBirth;
    use libretrv_world::delves::events::{DelveEvent, Part};
    use libretrv_world::delves::lair::{self, LairPart};
    use libretrv_world::delves::types::SpawnForm;
    use libretrv_world::delves::{DelveData, DelveOrder};
    use libretrv_world::golden_thread::ThreadData;
    const BOSSES: &str = "adv_daily_delve_bosses";
    const FIND: &str = "adv_daily_delve_findgeodian";
    const WELCOME: &str = "welcome_back_delve";
    const CANNOT: &str = "npc/delve/adventure_caverns_cannotadvance";
    const DISCOVERY: &str = "npc/delve/discovery_caverns";
    let folded = |of: &Objective| of.kind.to_ascii_lowercase();
    if let Some(root) = std::env::var_os("TRV_INSTALL")
        .map(std::path::PathBuf::from)
        .filter(|root| root.join("manifest.txt").is_file())
    {
        let content = tables::from_install(&root).expect("the content loads");
        let book = &content.activities;
        let bosses = &book.get(BOSSES).unwrap().objective;
        assert_eq!((folded(bosses).as_str(), bosses.count), ("quest", 3));
        assert_eq!(bosses.zones, ["Delve Objective"]);
        assert!(bosses.targets.is_empty());
        let floor = &book.get("golden_thread_22_quest").unwrap().objective;
        assert_eq!(folded(floor), "quest");
        assert_eq!(floor.zones, ["Delve Objective"]);
        let welcome = &book.get(WELCOME).unwrap().objective;
        assert_eq!((folded(welcome).as_str(), welcome.count), ("quest", 3));
        assert!(
            welcome
                .targets
                .iter()
                .all(|of| of.starts_with("delve_boss_"))
        );
        let find = &book.get(FIND).unwrap().objective;
        assert_eq!(folded(find), "interacted");
        for prefab in [CANNOT, DISCOVERY] {
            assert!(find.targets.iter().any(|of| of == prefab), "{prefab}");
        }
        assert!(book.source(CANNOT).unwrap().offers(FIND));
    } else {
        eprintln!("TRV_INSTALL is not set or holds no install: its definitions not checked");
    }
    let data = ThreadData::builtin();
    assert!(!data.completes_at_once("golden_thread_22_quest", |_| false));
    assert!(!data.completes_at_once(WELCOME, |_| false));
    assert_eq!(data.experience_of(BOSSES), 15_888);
    assert!(AdventuresData::builtin().zone_names("Delve Objective", "delve"));

    // The book: the install's definitions, its claims the pebble's.
    let mut content = content();
    let mut book = Activities::clone(&content.activities);
    let adventure = |id: &str, kind: &str, objective: Objective| Activity {
        id: id.into(),
        category: 6,
        claim: CLAIM.into(),
        objective: Objective {
            kind: kind.into(),
            ..objective
        },
        ..Activity::default()
    };
    let named = |list: &[&str]| list.iter().map(|of| (*of).to_owned()).collect::<Vec<_>>();
    let bosses = Objective {
        count: 3,
        zones: named(&["Delve Objective"]),
        ..Objective::default()
    };
    let find = Objective {
        count: 1,
        targets: named(&[DISCOVERY, CANNOT]),
        ..Objective::default()
    };
    let welcome = Objective {
        count: 3,
        ..Objective::default()
    };
    const CACHE: &str = "adv_daily_delve_opencache";
    let cache = Objective {
        count: 1,
        targets: named(&["item/lootbox/delve_cache"]),
        ..Objective::default()
    };
    for activity in [
        adventure(BOSSES, "quest", bosses),
        adventure(FIND, "interacted", find),
        adventure(WELCOME, "quest", welcome),
        adventure(CACHE, "interacted", cache),
    ] {
        book.by_id.insert(activity.id.clone(), activity);
    }
    book.active_limits.clear();
    let pool = AdventureSource {
        pool: vec![(FIND.into(), 1.0)],
        ..AdventureSource::default()
    };
    book.sources.insert(CANNOT.into(), pool);
    // The delve's own giver, whose adventures the discovery NPC gives (`giver_as`).
    let cave = AdventureSource {
        pool: vec![(CACHE.into(), 1.0)],
        ..AdventureSource::default()
    };
    let giver = AdventuresData::builtin().giver_of(DISCOVERY);
    assert_eq!(giver, "npc/delve/adventure_caverns");
    book.sources.insert(giver.into(), cave);
    content.activities = Arc::new(book);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (classes, players) = (super::class_page(), PlayerBuilder::synthetic());
    let world_content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), world_content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let order = DelveOrder::private(&DelveData::builtin().world, 23, vec![alice]);
    let world = f.host.serve_delve(&mut f.store, &order, 7, 1_000);
    let world = world.unwrap().world.id;
    f.hub = world;
    let (mut to_alice, _) = f.join(1, alice, 41);
    let session = SessionId(1);
    // Tier 0 begins: its lair stands.
    let _ = f.host.registry.delve_tier_start(world, 0, Instant::now());
    let instance = f.host.registry.instance(world).unwrap();
    let controller = lair::controller_of(instance, 0).expect("tier 0's lair stands");
    // Welcome Back's step names the quest of tier 0's boss, and another's.
    let plans = f.host.registry.delve_mut(world).unwrap().plans_mut();
    let quest = plans.made(0).unwrap().lair_entry();
    let mut content = libretrv_world::WorldContent::clone(f.host.registry.content());
    let mut book = Activities::clone(&content.activities);
    let targets = vec![quest.to_lowercase(), "delve_boss_prophet_other".into()];
    book.by_id.get_mut(WELCOME).unwrap().objective.targets = targets;
    content.activities = Arc::new(book);
    f.host.registry.set_content(Arc::new(content));
    drain(&mut to_alice);

    // The giver, born where she stands: its spawn's offer, its begin left for the dialog.
    let data = &f.host.registry.content().data;
    let mut seed = libretrv_world::MobSeed::new(CANNOT, data, 100.0);
    seed.walks = false;
    seed.delve = Some(Box::new(DelveBirth {
        form: SpawnForm::Asset,
        tier: 0,
        dark: 0.0,
        context: 0,
        effects: Vec::new(),
    }));
    let born = f.host.registry.spawn_mobs(session, seed, 1, Instant::now());
    let npc = born.unwrap().mobs.remove(0);
    let offer = f.host.delve_giver_offer(&npc).expect("a giver's offer");
    assert_eq!(offer, protocol::objectives::offer_component(FIND));
    let subject = i64::try_from(npc.entity.0).unwrap();
    f.host.world_interaction(&mut f.store, session, subject, 5);
    assert!(drain(&mut to_alice).is_empty());
    f.host
        .request_adventure(&mut f.store, session, FIND, subject);
    let accepted = objective_entries(&drain(&mut to_alice));
    assert!(accepted.iter().any(|(key, ..)| key == FIND), "{accepted:?}");

    // Its interaction meets the Geodian's adventure; the tick completes it.
    f.host.world_interaction(&mut f.store, session, subject, 6);
    drain(&mut to_alice);
    f.host.follow_adventures(&mut f.store);
    let done = drain_frames(&mut to_alice);
    assert_eq!(names(&done[0])[0], "OnCompletedObjective");
    let record = f.host.members[&session].quests.as_ref().unwrap().record();
    assert!(record.reached(FIND));

    // The discovery NPC offers the delve giver's adventure, sent whole, and its request is taken.
    let data = &f.host.registry.content().data;
    let mut seed = libretrv_world::MobSeed::new(DISCOVERY, data, 100.0);
    seed.walks = false;
    seed.delve = Some(Box::new(DelveBirth {
        form: SpawnForm::Asset,
        tier: 0,
        dark: 0.0,
        context: 0,
        effects: Vec::new(),
    }));
    let born = f.host.registry.spawn_mobs(session, seed, 1, Instant::now());
    let discovery = born.unwrap().mobs.remove(0);
    let offer = f
        .host
        .delve_giver_offer(&discovery)
        .expect("a giver's offer");
    assert_eq!(offer, protocol::objectives::offer_component(CACHE));
    let subject = i64::try_from(discovery.entity.0).unwrap();
    drain(&mut to_alice);
    f.host
        .request_adventure(&mut f.store, session, CACHE, subject);
    let accepted = objective_entries(&drain(&mut to_alice));
    assert!(
        accepted.iter().any(|(key, ..)| key == CACHE),
        "{accepted:?}"
    );

    // Three boss deaths, each with its kill's experience in the same engine pass.
    for id in [BOSSES, WELCOME] {
        let taken = f
            .host
            .accept_adventure(&mut f.store, session, id, (0, true));
        taken.unwrap();
    }
    drain(&mut to_alice);
    let completed = |id: &str| protocol::objectives::completed_event(41, id);
    for kill in 1..=3 {
        let mut events = f.host.registry.grant_experience(session, 40.0);
        let amount = events.iter().find_map(|out| match out.event {
            WorldEvent::ExperienceGained { amount, .. } => Some(amount),
            _ => None,
        });
        let granted = protocol::grant_experience(41, amount.unwrap());
        let rewards = DelveEvent::Net {
            entity: controller,
            part: Part::Lair(LairPart::Rewards([0.0; 3])),
        };
        events.push(Outgoing::new(session, WorldEvent::Delve(rewards)));
        f.host.route_engine(&mut f.store, events, Instant::now());
        let frames = drain_frames(&mut to_alice);
        let messages: Vec<RawMessage> = frames.concat();
        let steps = objective_entries(&messages);
        let at = |id: &str| {
            steps
                .iter()
                .find(|(key, ..)| key == id)
                .map(|(_, op, _)| *op)
        };
        // Its QuestRewardsGranted after the kill's GrantExperience and any completion (OBSERVED
        // conn 18).
        let all = names(&messages);
        let rewards = all.iter().position(|name| name == "QuestRewardsGranted");
        let ends = all
            .iter()
            .rposition(|name| name == "GrantExperience" || name == "OnCompletedObjective");
        assert!(rewards > ends && ends.is_some(), "kill {kill}: {all:?}");
        if kill < 3 {
            assert!(!messages.contains(&completed(BOSSES)), "kill {kill}");
            assert_eq!((at(BOSSES), at(WELCOME)), (Some(2), Some(2)), "kill {kill}");
            continue;
        }
        let frame = frames
            .iter()
            .find(|frame| frame.contains(&completed(BOSSES)));
        let frame = frame.expect("the completion in the death's frame");
        let place = |wanted: &RawMessage| frame.iter().position(|m| m == wanted).unwrap();
        let (kill, done) = (place(&granted), place(&completed(BOSSES)));
        let names = names(frame);
        let own = (kill + 1..done).filter(|&at| names[at] == "GrantExperience");
        assert_eq!(own.count(), 1, "{names:?}");
        assert!(frames.concat().contains(&completed(WELCOME)));
    }
    let record = f.host.members[&session].quests.as_ref().unwrap().record();
    assert!(record.reached(BOSSES) && record.reached(WELCOME));
}

/// The base f1 an op-2 entry of `id` among `frames`' 0x23A deltas sets, when one does.
fn hidden_set(frames: &[RawMessage], id: &str) -> Option<i64> {
    use libretrv_content::binfab::{self, DeltaEntry, Value};
    for body in deltas(frames, 41, protocol::objectives::OBJECTIVES_COMPONENT) {
        let doc = binfab::parse_sections_delta(&body);
        let Some(Value::StringMapDelta { entries, .. }) = doc.root().unwrap().get(6) else {
            continue;
        };
        for (key, entry) in entries {
            let (DeltaEntry::Update(Value::Sections(sections)), true) =
                (entry, *key == id.as_bytes())
            else {
                continue;
            };
            let base = sections.first().and_then(|section| section.get(1));
            let Some(Value::Object(base)) = base else {
                continue;
            };
            return base.get(1).and_then(Value::as_zigzag);
        }
    }
    None
}

/// The tracked id among `frames`' 0x23A deltas' f9s.
fn tracked_told(frames: &[RawMessage]) -> Vec<String> {
    use libretrv_content::binfab::{self, Value};
    let bodies = deltas(frames, 41, protocol::objectives::OBJECTIVES_COMPONENT);
    let tracked =
        bodies.iter().filter_map(
            |body| match binfab::parse_sections_delta(body).root()?.get(9) {
                Some(Value::Bytes(id)) => Some(String::from_utf8_lossy(id).into_owned()),
                _ => None,
            },
        );
    tracked.collect()
}

/// `SetHidden` sets the held state's base f1 (f6 op 2), kept with the record; a hidden step's
/// `TrackObjective` gets f9 "" as a done one's does (OBSERVED the reject), shown again it is
/// tracked; a give-up answers f6 op 3 with f9 "" for the tracked one, and a thread's step is not
/// given up.
#[test]
fn a_hidden_step_refuses_its_track_and_a_give_up_removes_it() {
    const STEP: &str = "a_thread_step";
    let mut content = content();
    let mut book = Activities::clone(&content.activities);
    let step = Activity {
        id: STEP.into(),
        category: 1,
        ..Activity::default()
    };
    book.by_id.insert(STEP.into(), step);
    book.threads
        .insert("expertise_test".into(), vec![STEP.into()]);
    content.activities = Arc::new(book);
    let giver = 900_010_u64;
    let (mut f, mut to_alice) = pebble_host(giver, content);
    let session = SessionId(1);
    let subject = i64::try_from(giver).unwrap();
    f.host.request_adventure(&mut f.store, session, ID, subject);
    drain(&mut to_alice);

    f.host.set_objective_hidden(&mut f.store, session, ID, true);
    assert_eq!(hidden_set(&drain(&mut to_alice), ID), Some(1));
    let record = f.host.members[&session].quests.as_ref().unwrap().record();
    assert_eq!(record.get(ID).unwrap().hidden, Some(true));
    f.host.track_objective(&mut f.store, session, ID);
    assert_eq!(tracked_told(&drain(&mut to_alice)), [""]);
    f.host
        .set_objective_hidden(&mut f.store, session, ID, false);
    assert_eq!(hidden_set(&drain(&mut to_alice), ID), Some(0));
    f.host.track_objective(&mut f.store, session, ID);
    assert_eq!(tracked_told(&drain(&mut to_alice)), [ID]);
    // Nothing answers a SetHidden of a state not held.
    f.host
        .set_objective_hidden(&mut f.store, session, OTHER, true);
    assert!(drain(&mut to_alice).is_empty());

    f.host.remove_objective(&mut f.store, session, ID);
    let told = drain(&mut to_alice);
    assert!(objective_entries(&told).contains(&(ID.to_owned(), 3, Vec::new())));
    assert_eq!(tracked_told(&told), [""]);
    let record = f.host.members[&session].quests.as_ref().unwrap().record();
    assert!(record.get(ID).is_none() && record.tracked.is_empty());

    // A thread's step stays: its thread holds the next only after it completes.
    let member = f.host.members.get_mut(&session).unwrap();
    let record = member.quests.as_mut().unwrap().record_mut();
    record.held.push(libretrv_world::adventures::Held {
        id: STEP.into(),
        category: 1,
        ..libretrv_world::adventures::Held::default()
    });
    f.host.remove_objective(&mut f.store, session, STEP);
    assert!(drain(&mut to_alice).is_empty());
    assert!(
        f.host.members[&session]
            .quests
            .as_ref()
            .unwrap()
            .record()
            .get(STEP)
            .is_some()
    );
}

/// The tick inside a session: a game day's end tells f11 whole, every count 0, and an adventure
/// past its seconds goes as f6 op 3, f9 "" with it when it was tracked (ours: no capture holds
/// either in a session).
#[test]
fn the_tick_starts_a_new_day_and_takes_away_an_ended_adventure() {
    use libretrv_content::binfab::{self, Value};
    let giver = 900_010_u64;
    let (mut f, mut to_alice) = pebble_host(giver, content());
    let session = SessionId(1);
    let subject = i64::try_from(giver).unwrap();
    f.host.request_adventure(&mut f.store, session, ID, subject);
    f.host.track_objective(&mut f.store, session, ID);
    drain(&mut to_alice);
    let member = f.host.members.get_mut(&session).unwrap();
    let record = member.quests.as_mut().unwrap().record_mut();
    record.held[0].ends = Some(1);
    (record.day_ends, record.today[6]) = (1, 4);

    f.host.follow_adventures(&mut f.store);
    let told = drain(&mut to_alice);
    assert!(objective_entries(&told).contains(&(ID.to_owned(), 3, Vec::new())));
    assert_eq!(tracked_told(&told), [""]);
    let bodies = deltas(&told, 41, protocol::objectives::OBJECTIVES_COMPONENT);
    let counts = bodies.iter().find_map(|body| {
        let doc = binfab::parse_sections_delta(body);
        let Some(Value::VectorDelta { entries, .. }) = doc.root()?.get(11) else {
            return None;
        };
        Some(
            entries
                .iter()
                .map(|(_, n)| n.as_zigzag())
                .collect::<Vec<_>>(),
        )
    });
    assert_eq!(counts, Some(vec![Some(0); 12]));
    let record = f.host.members[&session].quests.as_ref().unwrap().record();
    assert!(record.held.is_empty() && record.day_ends > 1);
}

/// The tutorial popups' events move their steps (FACT, the authority's shared slots 30 and 29):
/// the story's popup its `tutorialstory` step alone, which the tick completes.
#[test]
fn a_tutorial_popup_moves_its_step() {
    let mut content = content();
    let mut book = Activities::clone(&content.activities);
    for (id, kind) in [("story", "tutorialstory"), ("royale", "bomberroyale")] {
        let activity = Activity {
            id: id.into(),
            category: 1,
            objective: Objective {
                kind: kind.into(),
                count: 1,
                ..Objective::default()
            },
            ..Activity::default()
        };
        book.by_id.insert(id.into(), activity);
    }
    content.activities = Arc::new(book);
    let (mut f, mut to_alice) = pebble_host(900_010, content);
    let session = SessionId(1);
    let member = f.host.members.get_mut(&session).unwrap();
    let record = member.quests.as_mut().unwrap().record_mut();
    for id in ["story", "royale"] {
        record.held.push(libretrv_world::adventures::Held {
            id: id.into(),
            category: 1,
            ..libretrv_world::adventures::Held::default()
        });
    }
    f.host.tutorial_popup_shown(session, true);
    f.host.follow_adventures(&mut f.store);
    let frames = drain_frames(&mut to_alice);
    assert_eq!(frames.len(), 1);
    assert_eq!(names(&frames[0])[0], "OnCompletedObjective");
    let record = f.host.members[&session].quests.as_ref().unwrap().record();
    assert!(record.reached("story") && !record.reached("royale"));
    f.host.tutorial_popup_shown(session, false);
    let record = f.host.members[&session].quests.as_ref().unwrap().record();
    assert_eq!(record.get("royale").unwrap().progress, 1);
}

/// A craft's step moves a `craftingComplete` that names stations by its station's prefab, here a
/// hub entry's spawn (form B, its own 0x0 f0), and none made away from it.
#[test]
fn a_craft_at_a_named_station_moves_its_step() {
    use libretrv_world::crafting::CraftProgress;
    const DONATE: &str = "adv_donate_at_the_aide";
    let mut content = content();
    let mut book = Activities::clone(&content.activities);
    let activity = Activity {
        id: DONATE.into(),
        category: 5,
        duration: 64_800.0,
        objective: Objective {
            kind: "craftingComplete".into(),
            count: 2,
            targets: vec![GIVER.into()],
            own: vec![Vec::new()],
            ..Objective::default()
        },
        ..Activity::default()
    };
    book.by_id.insert(DONATE.into(), activity);
    content.activities = Arc::new(book);
    let giver = 900_010_u64;
    let (mut f, mut to_alice) = pebble_host(giver, content);
    let session = SessionId(1);
    f.host
        .accept_adventure(&mut f.store, session, DONATE, (0, true))
        .unwrap();
    drain(&mut to_alice);
    let progress = |station| CraftProgress {
        recipe: "recipe_donation".into(),
        made: 1,
        count: 1,
        done: 1,
        skills: None,
        histories: std::collections::BTreeMap::new(),
        tiers: Vec::new(),
        all_time: None,
        end: None,
        station,
    };
    let held = |f: &Fixture| {
        let record = f.host.members[&session].quests.as_ref().unwrap().record();
        record.get(DONATE).unwrap().progress
    };
    f.host.crafted_objectives(session, &progress(None));
    assert_eq!(held(&f), 0);
    f.host
        .crafted_objectives(session, &progress(Some(libretrv_world::EntityId(giver))));
    assert_eq!(held(&f), 1);
    assert_eq!(
        objective_entries(&drain(&mut to_alice)),
        [(DONATE.into(), 2, vec![(2, 1)])]
    );
}

/// A completion's claim counts toward the step its thread holds after it, whose op 1 in the
/// completion's own update carries the progress (OBSERVED g1021 c18: expertise_fluxion_04 held at
/// 3 of 10 dragon coins as expertise_fluxion_03 completed, its claim 3 dragon coins); fluxion 03,
/// whose counter nothing feeds, completes as soon as held (data/golden_thread.yaml). An adventure's
/// donation in the claim is used on grant: counted too, in the receipt (0x2E8) and in no bag,
/// before and after its use (OBSERVED, data/used_on_grant.yaml).
#[test]
fn a_completions_claim_counts_toward_the_next_steps_itemacquired() {
    const COIN: &str = "item/crafting/dragoncoin";
    const DONATION: &str = "item/consumable/donation/auto_adventure_complete_geodian_topside";
    const VOTE: &str = "expertise_fluxion_03";
    const COINS: &str = "expertise_fluxion_04";
    const PAYS: &str = "fluxion_expertise_thread_dragoncoin";
    let content = content();
    let mut items: Vec<ItemDef> = content.items.under("").cloned().collect();
    items.push(ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(COIN)
    });
    items.push(ItemDef {
        category: "Items".into(),
        used_on_grant: true,
        ..ItemDef::new(DONATION)
    });
    let mut content = content.with_items(ItemCatalog::from_items(items));
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let pays = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(COIN.into(), 3), (DONATION.into(), 1)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    content.claims = Claims::from_claims([(PAYS.to_owned(), pays)]);
    let mut book = Activities::clone(&content.activities);
    let step = |id: &str, objective| Activity {
        id: id.into(),
        name: format!("{id}_name"),
        category: 1,
        claim: PAYS.into(),
        duration: -1.0,
        objective,
        ..Activity::default()
    };
    let vote = Objective {
        kind: "metric".into(),
        metric: Some(131),
        count: 1,
        own: vec![Vec::new()],
        ..Objective::default()
    };
    let coins = Objective {
        kind: "itemacquired".into(),
        count: 10,
        targets: vec![COIN.into(), DONATION.into()],
        own: vec![Vec::new()],
        ..Objective::default()
    };
    for activity in [step(VOTE, vote), step(COINS, coins)] {
        book.by_id.insert(activity.id.clone(), activity);
    }
    book.threads
        .insert("expertise_fluxion".into(), vec![VOTE.into(), COINS.into()]);
    content.activities = Arc::new(book);
    let (mut f, mut to_alice) = pebble_host(900_010, content);
    let session = SessionId(1);
    let member = f.host.members.get_mut(&session).unwrap();
    let record = member.quests.as_mut().unwrap().record_mut();
    record.threads.insert("expertise_fluxion".into());
    record.held.push(libretrv_world::adventures::Held {
        id: VOTE.into(),
        category: 1,
        ..libretrv_world::adventures::Held::default()
    });

    f.host.follow_adventures(&mut f.store);
    let frames = drain_frames(&mut to_alice);
    let done = frames
        .iter()
        .find(|frame| names(frame).first().map(String::as_str) == Some("OnCompletedObjective"))
        .expect("the completion's frame");
    let entries = objective_entries(done);
    assert!(
        entries.contains(&(COINS.to_owned(), 1, vec![(2, 4)])),
        "{entries:?}"
    );
    assert_eq!(
        told_of(&frames, DONATION),
        (true, false),
        "a receipt, no bag add"
    );
    // The store thread's report after the tick uses it.
    f.host
        .bag_moved(&mut f.store, crate::world::host::BagCause::Play);
    let inventory = f.host.registry().inventory(session).unwrap();
    assert_eq!(inventory.crafting_count(COIN), 3);
    assert_eq!(inventory.count_of(DONATION), 0);
    let record = f.host.members[&session].quests.as_ref().unwrap().record();
    assert!(record.reached(VOTE));
    assert_eq!(record.get(COINS).unwrap().progress, 4);
}

/// With the install `TRV_INSTALL` names: every non-event objective of the install (each step of a
/// thread and each adventure of a non-event file, its set's parts too; Crystallogy, which the
/// client refuses, and the test file left out) asks for what trvd moves or what is blocked: its
/// type a `progress` hook, its counter fed (data/metrics.yaml), its `requestWorld` a world trvd
/// serves, a `quest` step a quest a world produces, or else data/adventures.yaml `blocked` (or
/// data/world_quests.yaml's for a quest). Blockers track serving: no blocker is raised by what it
/// says is not (a hooked type, a fed counter, a served world), each is still asked for, and each
/// golden_thread.yaml `auto_complete` step waits as its row says (`blocked` exactly when one of
/// its parts is).
#[test]
fn the_installs_non_event_objectives_map_to_a_hook_or_a_blocker() {
    use libretrv_content::tables::PLAYER_METRICS;
    use libretrv_store::WorldKind;
    use libretrv_world::adventures::AdventuresData;
    use libretrv_world::golden_thread::{ThreadData, Waits};
    use std::collections::BTreeSet;
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let root = std::path::PathBuf::from(root);
    if !root.join("manifest.txt").is_file() {
        eprintln!("no TRV install at {}: skipped", root.display());
        return;
    }
    let content = tables::from_install(&root).expect("the content loads");
    let book = &content.activities;
    let data = AdventuresData::builtin();
    let blocked = &data.blocked;
    let folded = |keys: &mut dyn Iterator<Item = &String>| -> BTreeSet<String> {
        keys.map(|key| key.to_ascii_lowercase()).collect()
    };
    let hooks = folded(&mut data.progress.keys());
    let blocked_types = folded(&mut blocked.types.keys());
    let blocks_world = |world: &str, place: Option<&str>| {
        let keys = std::iter::once(world.to_owned()).chain(place.map(|p| format!("{world} {p}")));
        keys.into_iter()
            .any(|key| (blocked.worlds.keys()).any(|of| of.eq_ignore_ascii_case(&key)))
    };
    // Each served world as the world identity table names it (`identity`), the caves' each.
    let mut served = super::signals::served_worlds();
    let cave = served
        .iter()
        .find(|(row, _)| row.kind == WorldKind::GeodeCave);
    let cave = cave.unwrap().0.clone();
    served.extend(['b', 'c'].map(|letter| {
        let name = format!("geode_cave_{letter}-1");
        (
            libretrv_store::World {
                name,
                ..cave.clone()
            },
            None,
        )
    }));
    let identities: Vec<_> = (served.iter())
        .map(|(row, delve)| crate::world::host::world_identity(row, *delve))
        .collect();
    let named: Vec<(&str, Option<&str>)> = (identities.iter())
        .map(|identity| (identity.world, identity.place.as_deref()))
        .collect();
    let serves = |world: &str, place: Option<&str>| {
        named.iter().any(|(kind, at)| {
            kind.eq_ignore_ascii_case(world)
                && place.is_none_or(|place| at.is_some_and(|at| at.eq_ignore_ascii_case(place)))
        })
    };
    let (produced, blocked_quests) = (
        super::world_quests::produced_quests(),
        super::world_quests::blocked_quests(),
    );

    // No blocker is raised by what it says is not.
    let mut raised: Vec<String> = (blocked_types.intersection(&hooks))
        .map(|kind| format!("type {kind}: a progress hook"))
        .collect();
    for name in blocked.metrics.keys() {
        let at = PLAYER_METRICS.iter().position(|of| of == name);
        if at.is_some_and(super::super::tally::fed) {
            raised.push(format!("counter {name}: fed"));
        }
    }
    for key in blocked.worlds.keys() {
        let (world, place) = key
            .split_once(' ')
            .map_or((key.as_str(), None), |(w, p)| (w, Some(p)));
        if serves(world, place) {
            raised.push(format!("world {key}: served"));
        }
    }
    assert!(raised.is_empty(), "blocked, but raised: {raised:#?}");

    let non_event = |activity: &&Activity| crate::reach::non_event(book, activity);
    let (mut gaps, mut asked, mut checked) = (BTreeSet::new(), BTreeSet::new(), 0);
    // The objectives one of whose parts is blocked.
    let mut waiting: BTreeSet<&str> = BTreeSet::new();
    for activity in book.by_id.values().filter(non_event) {
        checked += 1;
        let objective = &activity.objective;
        let parts = std::iter::once(objective).chain(objective.any.iter().map(|(_, part)| part));
        for part in parts {
            let (id, kind) = (&activity.id, part.kind_folded());
            asked.insert(kind.clone());
            let mut blocks = blocked_types.contains(&kind);
            if !hooks.contains(&kind) && !blocks {
                gaps.insert(format!("{id}: type {kind}"));
            }
            if let Some(metric) = part.metric.and_then(|at| usize::try_from(at).ok()) {
                let name = PLAYER_METRICS.get(metric).copied().unwrap_or_default();
                asked.insert(name.to_owned());
                blocks |= blocked.metrics.contains_key(name);
                if !super::super::tally::fed(metric) && !blocked.metrics.contains_key(name) {
                    gaps.insert(format!("{id}: counter {metric} {name}"));
                }
            }
            if kind == "requestworld" {
                let (world, place) = (
                    part.world.as_deref().unwrap_or_default(),
                    part.place.as_deref(),
                );
                asked.insert(world.to_owned());
                asked.extend(place.map(|place| format!("{world} {place}")));
                blocks |= blocks_world(world, place);
                if !serves(world, place) && !blocks_world(world, place) {
                    gaps.insert(format!("{id}: world {world} {place:?}"));
                }
            }
            if kind == "quest" && !part.targets.is_empty() {
                let targets = || part.targets.iter().map(|quest| quest.to_ascii_lowercase());
                let all_blocked = targets().all(|quest| blocked_quests.contains(&quest));
                blocks |= all_blocked;
                if !targets().any(|quest| produced.contains(&quest)) && !all_blocked {
                    gaps.insert(format!("{id}: quests {:?}", part.targets));
                }
            }
            if blocks {
                waiting.insert(id.as_str());
            }
        }
    }
    assert!(checked > 400, "only {checked} non-event objectives");
    assert!(gaps.is_empty(), "{gaps:#?}");
    let keys = (blocked.types.keys().map(|k| k.to_ascii_lowercase()))
        .chain(blocked.metrics.keys().cloned())
        .chain(blocked.worlds.keys().cloned());
    let stale: Vec<String> = keys.filter(|key| !asked.contains(key)).collect();
    assert!(stale.is_empty(), "blockers nothing asks for: {stale:?}");

    // Each `auto_complete` step waits as its row says: `blocked` exactly when a part of it is.
    let mut wrong = Vec::new();
    for row in &ThreadData::builtin().auto_complete {
        let step = row.step.as_str();
        assert!(book.get(step).is_some(), "{step}: no such step");
        match (row.waits, waiting.contains(step)) {
            (Waits::Blocked, false) => wrong.push(format!("{step}: `blocked`, but it moves")),
            (Waits::Unreached | Waits::Switch(_), true) => {
                wrong.push(format!(
                    "{step}: {:?}, but a part of it is blocked",
                    row.waits
                ));
            }
            _ => {}
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// An agency adventure's completion pays class experience by data/adventures.yaml `experience`:
/// 2 × its field 11 lair clears at the zone the player counts, here the hub's (a level 1 class's
/// Novice: tuning.yaml `xp.lair[0]`), slowed by `xp.slowdown`; a club adventure (category 2), whose
/// field 11 is club experience, pays none.
#[test]
fn an_agency_adventure_pays_lair_clears_of_class_experience() {
    const AGENCY: &str = "adventure_highlands_any_dungeons_01";
    const CLUB: &str = "adv_club_any_dungeons_01";
    let mut content = content();
    let mut book = Activities::clone(&content.activities);
    for (id, category) in [(AGENCY, 5), (CLUB, 2)] {
        let activity = Activity {
            id: id.into(),
            category,
            experience: 5.0,
            objective: Objective {
                kind: "quest".into(),
                count: 1,
                ..Objective::default()
            },
            ..Activity::default()
        };
        book.by_id.insert(activity.id.clone(), activity);
    }
    book.active_limits.clear();
    content.activities = Arc::new(book);
    let (mut f, mut to_alice) = pebble_host(900_012, content);
    let session = SessionId(1);
    let alice = f.host.members[&session].account;
    let xp = |f: &Fixture| {
        let progress = f.host.registry().player_progress(session).unwrap();
        progress.values().map(|class| class.total()).sum::<u64>()
    };
    let tuning = &libretrv_world::data::Data::builtin().tuning().xp;
    let official = 2.0 * 5.0 * f64::from(tuning.lair[0]);
    let paid = u64::from(tuning.slowed(official));
    assert!(paid > 0);
    for (id, gained) in [(AGENCY, paid), (CLUB, 0)] {
        let before = xp(&f);
        f.host
            .accept_adventure(&mut f.store, session, id, (0, true))
            .unwrap();
        f.host
            .finish_adventure(&mut f.store, libretrv_store::Actor::server(), alice, id)
            .unwrap();
        assert_eq!(xp(&f) - before, gained, "{id}");
    }
    drain(&mut to_alice);
}
