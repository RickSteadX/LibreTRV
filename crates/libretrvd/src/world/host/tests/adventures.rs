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
const ID: &str = "adv_geode_gabbro_interact_critter";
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

fn content() -> libretrv_world::WorldContent {
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = vec![
        item(ADVENTURINE, "Crafting"),
        item(AUTO, "Items"),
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
            own: vec![(1, vec![0x10, u8::try_from(count * 2).unwrap()])],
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
/// accept answers f6 op 1, a second accept and another Guild adventure are refused (nothing
/// answers), the track f9, each tagged kill a step, the met goal completes at the tick with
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
    assert!(drain(&mut to_alice).is_empty());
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
    assert!(drain(&mut to_alice).is_empty());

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
    assert!(member.adventurer.as_ref().unwrap().held.is_empty());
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
        .adventurer
        .as_ref()
        .unwrap();
    assert!(record.reached(CHALLENGE));
}

/// A made-up spawn pad: a floor of stone under its walking floor, its plug, and the outpost's
/// adventure giver and Adventurine merchant on the floor, as the archive's pads hold them, with a
/// store trvd has no catalog for.
fn shrine_pads() -> libretrv_world::adventure::shrines::ShrinePads {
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
    let objects = [
        ([3, 8, 2], OUTPOST),
        ([-3, 8, 0], OUTPOST_MERCHANT),
        ([0, 8, -3], UNSERVED_STORE),
    ];
    for (pos, prefab) in objects {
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
const UNSERVED_STORE: &str = "npc/giantlands/merchant_startingzone_buffs";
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
    assert!(drain(&mut to_alice).is_empty());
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
        bought.last(),
        Some(&protocol::purchase_completed(41, 0, true))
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
