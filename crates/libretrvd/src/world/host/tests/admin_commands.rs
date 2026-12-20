//! Admin commands: levels, experience, dungeons, objects and staff.

use super::*;

/// The fixture of `a_level_up_unlocks_its_ability_as_a_new_item_and_keeps_every_other_id`: every
/// class the fixture's knight with a fourth ability (slot type 18) from level 4.
fn fourth_ability_fixture() -> Fixture {
    use crate::world::classes::CLASS_NUMBERS;
    use crate::world::content::PlayerBuilder;
    use crate::world::content::testing::{built, entry};

    let mut knight = built::knight();
    knight
        .abilities
        .push((4, built::item("abilities/zq/fourth", Some(18))));
    let classes = CLASS_NUMBERS
        .iter()
        .map(|(number, _)| (*number, knight.clone()))
        .collect();
    let players = PlayerBuilder::from_parts(
        classes,
        vec![built::item("ability_dodge", Some(20))],
        Vec::new(),
        BaseStats::of(Data::builtin()),
    );
    Fixture::with_hub_entry(Arc::new(entry::hub(players, None)), None, 500)
}

#[test]
fn level_set_shown_in_place() {
    use libretrv_world::progress::ProgressChange;

    let mut f = fourth_ability_fixture();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    let wires = |message: &RawMessage| -> Vec<u64> {
        update_components(message)
            .iter()
            .map(|(wire, _)| *wire)
            .collect()
    };
    let before = f.host.own_ids(EntityId(41)).embedded;
    // Up to level 4: the experience it takes, the level up, the fourth ability unlocked under a
    // fresh id, then the stats; Bob sees the level up and the ability.
    let made = f
        .host
        .change_progress(
            &mut f.store,
            admin,
            "level.set",
            alice,
            None,
            ProgressChange::SetLevel(4),
        )
        .unwrap();
    assert!(made.online && made.active);
    assert_eq!(
        (made.before.level, made.after.level, made.gained),
        (1, 4, 180)
    );
    let own = drain_frames(&mut to_alice);
    let seen = drain_frames(&mut to_bob);
    assert_eq!(
        names(&own[0]),
        ["GrantExperience", "ApplyLevelUpEffects", update.as_str()]
    );
    assert_eq!(wires(&own[0][2]), [0x194, 0x84, 0x14]);
    assert_eq!(names(&seen[0]), ["ApplyLevelUpEffects", update.as_str()]);
    assert_eq!(wires(&seen[0][1]), [0x194, 0x84]);
    for frames in [&own, &seen] {
        assert_eq!(frames.len(), 2);
        assert_eq!(wires(&frames[1][0]), [0x0e]);
    }
    let after = f.host.own_ids(EntityId(41)).embedded;
    let changed: Vec<usize> = (0..before.len())
        .filter(|&r| before[r] != after[r])
        .collect();
    assert_eq!(changed, [2]);
    assert_eq!(f.host.registry().power_rank(SessionId(1)), Some(60));
    // Back down to 2: no experience, no level up, the ability locked again under a fresh id.
    let made = f
        .host
        .change_progress(
            &mut f.store,
            admin,
            "level.set",
            alice,
            None,
            ProgressChange::SetLevel(2),
        )
        .unwrap();
    assert_eq!((made.after.level, made.gained), (2, 0));
    let own = drain_frames(&mut to_alice);
    let seen = drain_frames(&mut to_bob);
    assert_eq!(names(&own[0]), [update.as_str()]);
    assert_eq!(wires(&own[0][0]), [0x194, 0x84, 0x14]);
    assert_eq!(names(&seen[0]), [update.as_str()]);
    assert_eq!(wires(&seen[0][0]), [0x194, 0x84]);
    let again = f.host.own_ids(EntityId(41)).embedded;
    assert_ne!(again[2], after[2]);
    assert_eq!(again[..2], after[..2]);
    assert_eq!(again[3..], after[3..]);
    assert_eq!(f.host.registry().power_rank(SessionId(1)), Some(30));
    let stored: Vec<(u32, i64)> = f
        .store
        .profile()
        .load(alice)
        .unwrap()
        .characters
        .into_iter()
        .map(|row| (row.value.level, row.value.xp))
        .collect();
    assert_eq!(stored, [(2, 0)]);
    let audit = f.store.audit().tail(2, Some("level.")).unwrap();
    assert_eq!(audit.len(), 2);
    assert_eq!(
        audit[1].target.as_deref(),
        Some(format!("account:{}", alice.0).as_str())
    );
}

#[test]
fn experience_reaches_offline_class() {
    use libretrv_world::progress::ProgressChange;

    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let catalog = f.host.registry().content().classes.clone();
    let active = f
        .host
        .registry()
        .world_of(SessionId(1))
        .and_then(|world| f.host.registry().instance(world)?.player(SessionId(1)))
        .unwrap()
        .class;
    let other = catalog
        .iter()
        .find(|entry| entry.id != active && f.host.classes().wire(entry.id).is_some())
        .unwrap()
        .key
        .clone();
    // Another class than the active one: its progress shows in the class progression alone.
    let made = f
        .host
        .change_progress(
            &mut f.store,
            admin,
            "xp.grant",
            alice,
            Some(&other),
            ProgressChange::Gain(65),
        )
        .unwrap();
    assert!(!made.active);
    assert_eq!((made.after.level, made.after.xp, made.gained), (3, 5, 65));
    let own = drain_frames(&mut to_alice);
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    assert_eq!(own.len(), 1);
    assert_eq!(names(&own[0]), [update.as_str()]);
    // The active class: GrantExperience and its progression, no level up below 20.
    f.host
        .change_progress(
            &mut f.store,
            admin,
            "xp.grant",
            alice,
            None,
            ProgressChange::Gain(7),
        )
        .unwrap();
    let own = drain_frames(&mut to_alice);
    assert_eq!(names(&own[0]), ["GrantExperience", update.as_str()]);
    // An unknown class is refused; an account in no world has its progress stored.
    assert!(matches!(
        f.host.change_progress(
            &mut f.store,
            admin,
            "xp.grant",
            alice,
            Some("nosuchclass"),
            ProgressChange::Gain(1),
        ),
        Err(ProgressRefusal::UnknownClass(_))
    ));
    f.host.leave(&mut f.store, SessionId(1));
    let made = f
        .host
        .change_progress(
            &mut f.store,
            admin,
            "xp.grant",
            alice,
            Some(&other),
            ProgressChange::Gain(120),
        )
        .unwrap();
    assert!(!made.online);
    assert_eq!((made.before.level, made.before.xp), (3, 5));
    assert_eq!((made.after.level, made.after.xp), (4, 5));
    let (_, _) = f.join(1, alice, 41);
    let wire_other = f
        .host
        .classes()
        .wire(catalog.by_key(&other).unwrap().id)
        .unwrap();
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert_eq!(
        profile.progress_of(wire_other),
        libretrv_world::Progress::at(4, 5)
    );
}

#[test]
fn admin_places_dungeon_and_world() {
    use libretrv_world::worlds::ZoneLevel;
    let mut store = Store::open_in_memory().unwrap();
    let content = tables::placeholder();
    let classes = ClassNumbering::observed(&content.classes);
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let (mut host, _) = WorldHost::start(
        &mut store,
        content,
        synthetic(),
        classes,
        None,
        None,
        grounds,
        None,
        EntityIds::new(FIRST_ID),
    )
    .unwrap();
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = ZoneLevel::new(1).unwrap();
    let hosted = host
        .create_tier_world(&mut store, admin, adept, Some(42))
        .unwrap();
    let world = hosted.world.id;
    assert!(hosted.dungeon_map.is_some());
    // An unknown kit is refused; the lair placed near the spawn stands, stored and on the map.
    assert!(matches!(
        host.place_dungeon(&mut store, admin, world, "nothing", None),
        Err(WorldError::InvalidConfig(_))
    ));
    let (placed, dungeon, ground) = host
        .place_dungeon(&mut store, admin, world, "lair", None)
        .unwrap();
    assert_eq!(dungeon.kit.name, "room");
    assert_eq!(ground.placed_kits().len(), 1);
    assert!(placed.dungeon_map.is_some());
    assert!(
        ground
            .mapped_dungeons()
            .iter()
            .any(|(_, mapped)| mapped.origin == dungeon.origin)
    );
    assert_eq!(store.worlds().placed_dungeons(world).unwrap().len(), 1);
    // Made anew: its seed changes and the placed lair goes.
    let (anew, discarded) = host.regen_world(&mut store, admin, world, 7).unwrap();
    assert_eq!(anew.world.seed, Some(7));
    assert_eq!(discarded, 0);
    assert!(store.worlds().placed_dungeons(world).unwrap().is_empty());
    assert!(anew.spawn.is_some());
}

/// `world.place_object`: an admin places a community chest, by its item or its object, as the
/// server's, shown to the player and audited; an occupied cell and an unknown prefab are refused.
#[test]
fn admin_places_refused_object() {
    let entry = Arc::new(HubEntry::synthetic(None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, tables::placeholder());
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    drain(&mut to_alice);
    let (item, object) = tables::PLACEHOLDER_OBJECTS[2];
    let cell = [f.spawn[0] as i32 + 41, 85, f.spawn[2] as i32];
    let hub = f.hub;
    let placed = f
        .host
        .place_object_for_admin(&mut f.store, Actor::server(), hub, item, cell, 1)
        .unwrap();
    assert_eq!(
        (placed.path.as_str(), placed.cell.to_array()),
        (object, cell)
    );
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    assert_eq!(spawns.len(), 1, "the player sees it");
    // The object itself names it too, on another cell; the same cell is taken.
    let next = [cell[0] + 2, cell[1], cell[2]];
    assert!(
        f.host
            .place_object_for_admin(&mut f.store, Actor::server(), hub, object, next, 0)
            .is_ok()
    );
    assert!(matches!(
        f.host
            .place_object_for_admin(&mut f.store, Actor::server(), hub, item, cell, 0),
        Err(super::super::admin::PlaceRefusal::Refused)
    ));
    assert!(matches!(
        f.host.place_object_for_admin(
            &mut f.store,
            Actor::server(),
            hub,
            "placeable/zq_nothing",
            next,
            0
        ),
        Err(super::super::admin::PlaceRefusal::UnknownObject)
    ));
    let audit = world_audit(&mut f.store);
    let placements: Vec<_> = audit
        .iter()
        .filter(|(action, _)| action == "world.place_objects")
        .collect();
    assert_eq!(placements.len(), 3, "{audit:?}");
    assert!(placements[0].1.contains(object), "{:?}", placements[0]);
}

/// An admin's `account.privilege` makes a player staff at once and for its next entry.
#[test]
fn staff_grant_is_immediate() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let online = f
        .host
        .change_privilege(&mut f.store, Actor::server(), alice, STAFF_PRIVILEGE)
        .unwrap();
    assert!(online);
    let told: Vec<(u64, Vec<Param>)> = drain(&mut to_alice)
        .iter()
        .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok())
        .filter(|event| event.event_name == "SetEffectivePrivilegeLevel")
        .map(|event| {
            (
                event.entity_id,
                net_event::parse_params(&event.params.bytes).unwrap(),
            )
        })
        .collect();
    assert_eq!(told, [(41, vec![Param::Int(400)])]);
    let stored: i64 =
        f.host
            .stored_extra(&mut f.store, alice, super::super::progress::PRIVILEGE_KEY);
    assert_eq!(stored, 400);
    assert_eq!(
        f.host
            .player_profile(&mut f.store, SessionId(1))
            .map(|profile| profile.privilege),
        Some(400)
    );
    let audit = f.store.audit().tail(1, Some("account.privilege")).unwrap();
    assert_eq!(audit.len(), 1);
    f.host
        .change_privilege(&mut f.store, Actor::server(), alice, PLAYER_PRIVILEGE)
        .unwrap();
    let stored: i64 =
        f.host
            .stored_extra(&mut f.store, alice, super::super::progress::PRIVILEGE_KEY);
    assert_eq!(stored, 100);
}
