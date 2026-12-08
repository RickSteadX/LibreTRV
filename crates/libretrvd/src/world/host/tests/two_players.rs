//! Two-player features through the world host: a tether group made by invite, its kill credit
//! and its end (`tether`), a private PvP matchmaker pairing two players (`duel`), and a team
//! match seating PvP team mates together (`pvp`).

use libretrv_world::Act;

use super::adventures::{ID, content, pebble_host};
use super::*;

/// The params of the net events named `name` on `entity`'s 0x33A among `messages`.
fn on_tether(messages: &[RawMessage], entity: u64, name: &str) -> Vec<Vec<Param>> {
    (messages.iter())
        .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok())
        .filter(|e| e.entity_id == entity && e.event_name == name)
        .filter(|e| e.event_constant == Some(net_event::TETHER_COMPONENT_ID))
        .map(|e| net_event::parse_params(&e.params.bytes).unwrap())
        .collect()
}

/// Alice invites Bob within reach, Bob accepts: a group led by Alice, each 0x33A shown. A kill of
/// Alice's moves Bob's adventure while he stands near, not once he is far. Carol, declining twice,
/// holds Alice's third invite back; Bob's leave disbands a group of two.
#[test]
fn a_tether_group_forms_by_invite_shares_kills_near_and_disbands() {
    let giver = 900_010_u64;
    let (mut f, mut to_alice) = pebble_host(giver, content());
    let (bob, carol) = (f.account("Bob"), f.account("Carol"));
    let (mut to_bob, _) = f.join(2, bob, 42);
    let (mut to_carol, _) = f.join(3, carol, 43);
    for (session, at) in [(1, 0.0), (2, 3.0), (3, 6.0)] {
        f.step(session, [at, 0.0, 0.0]);
    }
    let (alice_s, bob_s, carol_s) = (SessionId(1), SessionId(2), SessionId(3));
    let subject = i64::try_from(giver).unwrap();
    f.host.request_adventure(&mut f.store, bob_s, ID, subject);
    f.host.track_objective(&mut f.store, bob_s, ID);
    drain(&mut to_alice);
    drain(&mut to_bob);
    drain(&mut to_carol);
    let now = Instant::now();
    let event = |f: &mut Fixture, session, name: &str, params: &[Param]| {
        f.host.tether_event(session, name, params, now);
    };

    // The invite: Bob is offered a group to be made (-1) by Alice's entity.
    event(&mut f, alice_s, "Invite", &[Param::Int64(42)]);
    let offered = on_tether(&drain(&mut to_bob), 42, net_event::ON_INVITED);
    assert_eq!(offered, [vec![Param::Int(-1), Param::Int64(41)]]);
    // The accept: group 0, Alice its leader, both shown to everyone.
    event(&mut f, bob_s, net_event::ON_ACCEPT_INVITATION, &[]);
    assert_eq!(f.host.tether_group(bob_s), Some((0, vec![alice_s, bob_s])));
    let seen = drain(&mut to_carol);
    assert_eq!(deltas(&seen, 41, 0x33A).len(), 1);
    assert_eq!(deltas(&seen, 42, 0x33A).len(), 1);
    drain(&mut to_alice);
    drain(&mut to_bob);

    // Party credit: Alice's kills move Bob's adventure near her, not far away.
    let objectives = |messages: &[RawMessage]| {
        deltas(messages, 42, protocol::objectives::OBJECTIVES_COMPONENT).len()
    };
    let kill = || Act::Killed {
        prefab: "npc/critter".into(),
        tags: vec!["cavecritter".into()],
    };
    f.host.registry.note_act(alice_s, kill());
    f.host.count_acts(&mut f.store);
    assert_eq!(objectives(&drain(&mut to_bob)), 1);
    f.step(2, [90.0, 0.0, 0.0]);
    drain(&mut to_bob);
    f.host.registry.note_act(alice_s, kill());
    f.host.count_acts(&mut f.store);
    assert_eq!(objectives(&drain(&mut to_bob)), 0);
    f.step(2, [3.0, 0.0, 0.0]);

    // Carol declines twice; Alice's third invite is held back (5), each decline told (4).
    for _ in 0..2 {
        event(&mut f, alice_s, "Invite", &[Param::Int64(43)]);
        let offered = on_tether(&drain(&mut to_carol), 43, net_event::ON_INVITED);
        assert_eq!(offered, [vec![Param::Int(0), Param::Int64(41)]]);
        event(&mut f, carol_s, net_event::ON_DECLINE_INVITATION, &[]);
        let told = on_tether(&drain(&mut to_alice), 41, net_event::ON_TETHER_ERROR);
        assert_eq!(told, [vec![Param::Int(4)]]);
    }
    event(&mut f, alice_s, "Invite", &[Param::Int64(43)]);
    assert!(on_tether(&drain(&mut to_carol), 43, net_event::ON_INVITED).is_empty());
    let told = on_tether(&drain(&mut to_alice), 41, net_event::ON_TETHER_ERROR);
    assert_eq!(told, [vec![Param::Int(5)]]);

    // Bob leaves a group of two: disbanded, both shown out of it.
    event(&mut f, bob_s, "Leave", &[Param::Int64(42)]);
    assert_eq!(f.host.tether_group(alice_s), None);
    let seen = drain(&mut to_carol);
    assert_eq!(deltas(&seen, 41, 0x33A).len(), 1);
    assert_eq!(deltas(&seen, 42, 0x33A).len(), 1);
}

/// Crossed invites: Bob's accept makes Alice a leader, which voids Carol's invite to her, so her
/// accept of it changes nothing. Dave, coming in later, is shown the group's members. Carol's
/// invite goes with her leave, its accept doing nothing (as the exe's); Alice's leave disbands
/// the group and the world keeps no tether state.
#[test]
fn a_tether_member_holds_no_invite_and_late_comers_see_the_group() {
    let mut f = Fixture::start(None);
    let (alice, bob, carol, dave) = (
        f.account("Alice"),
        f.account("Bob"),
        f.account("Carol"),
        f.account("Dave"),
    );
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    let (_to_carol, _) = f.join(3, carol, 43);
    for (session, at) in [(1, 0.0), (2, 3.0), (3, 6.0)] {
        f.step(session, [at, 0.0, 0.0]);
    }
    let [alice_s, bob_s, carol_s, dave_s] = [1, 2, 3, 4].map(SessionId);
    let now = Instant::now();
    let event = |f: &mut Fixture, session, name: &str, params: &[Param]| {
        f.host.tether_event(session, name, params, now);
    };

    event(&mut f, alice_s, "Invite", &[Param::Int64(42)]);
    event(&mut f, carol_s, "Invite", &[Param::Int64(41)]);
    event(&mut f, bob_s, net_event::ON_ACCEPT_INVITATION, &[]);
    drain(&mut to_alice);
    event(&mut f, alice_s, net_event::ON_ACCEPT_INVITATION, &[]);
    let group = f.host.tether_group(alice_s);
    assert_eq!(group, Some((0, vec![alice_s, bob_s])));
    assert_eq!(f.host.tether_group(carol_s), None);
    assert!(on_tether(&drain(&mut to_alice), 41, net_event::ON_TETHER_ERROR).is_empty());

    // Dave's join: both members' 0x33A after the spawns.
    let (mut to_dave, direct) = f.join(4, dave, 44);
    assert_eq!(deltas(&direct, 41, 0x33A).len(), 1);
    assert_eq!(deltas(&direct, 42, 0x33A).len(), 1);
    assert!(deltas(&direct, 43, 0x33A).is_empty());
    f.step(4, [6.0, 0.0, 3.0]);
    drain(&mut to_dave);

    event(&mut f, carol_s, "Invite", &[Param::Int64(44)]);
    let offered = on_tether(&drain(&mut to_dave), 44, net_event::ON_INVITED);
    assert_eq!(offered.len(), 1);
    f.host.leave(&mut f.store, carol_s);
    event(&mut f, dave_s, net_event::ON_ACCEPT_INVITATION, &[]);
    assert_eq!(f.host.tether_group(dave_s), None);
    assert!(on_tether(&drain(&mut to_dave), 44, net_event::ON_TETHER_ERROR).is_empty());

    f.host.leave(&mut f.store, alice_s);
    assert_eq!(f.host.tether_group(bob_s), None);
    assert!(!f.host.holds_tethers(f.hub));
}

/// A placed Private 1v1 Deathmatch Queue: Alice's use queues her and a second takes her out,
/// Bob's and hers again fill it, and the last to queue asks for a private match of `dm_2` with
/// the other.
#[test]
fn a_private_matchmaker_pairs_two_players_into_their_own_match() {
    use libretrv_content::tables::{
        ItemCatalog, ItemDef, PlaceableItem, PlaceableItems, PlacementMaterial,
    };
    use libretrv_world::ItemStack;

    const DEVICE: &str = "placeable/matchmaker/pvp/dm_1v1";
    const SPAWN: &str = "placeable/matchmaker/pvp/dm_1v1_interactive";
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let items = PlaceableItems {
        items: vec![PlaceableItem {
            path: DEVICE.into(),
            material: PlacementMaterial {
                block_type: 5,
                flags: 0,
                value: 0,
            },
            places: Some(SPAWN.into()),
        }],
    };
    content.objects = libretrv_world::ObjectCatalog::from_items(&items, &content.blocks, |_| true);
    let def = ItemDef {
        category: "Building".into(),
        stackable: true,
        ..ItemDef::new(DEVICE)
    };
    content.items = ItemCatalog::from_items(vec![def]).into();
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let data = crate::world::content::MinigamesData::builtin();
    let minigames = crate::world::content::Minigames::new(
        data,
        std::path::Path::new("/nonexistent"),
        &Default::default(),
        &[],
    );
    f.host.set_minigames(Some(Arc::new(minigames)));
    let (trips, mut asked) = tokio::sync::mpsc::unbounded_channel();
    f.host.set_trips(trips);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    f.step(2, [40.0, 0.0, 2.0]);
    let device = [ItemStack::new(DEVICE, 1)];
    let grant = "inventory.grant";
    (f.host)
        .grant_items(&mut f.store, Actor::server(), grant, alice, &device, "test")
        .unwrap();
    let now = Instant::now();
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(DEVICE, [105, 85, 66], 0),
        now,
    );
    let subject = objects_in(&drain(&mut to_bob)).0[0].entity as i64;
    drain(&mut to_alice);

    // Alice in and out again: no trip.
    for counter in [7, 8] {
        (f.host).world_interaction(&mut f.store, SessionId(1), subject, counter);
    }
    assert!(asked.try_recv().is_err());
    // Bob in, Alice in: the queue full, Alice's trip with Bob to dm_2.
    (f.host).world_interaction(&mut f.store, SessionId(2), subject, 9);
    assert!(asked.try_recv().is_err());
    (f.host).world_interaction(&mut f.store, SessionId(1), subject, 10);
    let mode = data.pvp.modes.keys().position(|key| key == "dm_2").unwrap();
    let private = crate::travel::Trip {
        account: alice,
        to: crate::travel::Destination::Private {
            mode: u8::try_from(mode).unwrap(),
            with: bob,
        },
    };
    assert_eq!(asked.try_recv().ok(), Some(private));
    // Each use's interaction ends.
    let cancelled = names(&drain(&mut to_alice));
    assert!(cancelled.contains(&"CancelInteractionRPC".to_owned()));
}

/// A team match seats a PvP team's players on one side while it has room: Alice and Bob on team
/// 0 of a match of two a side, Carol, their mate too, on team 1 once team 0 is full.
#[test]
fn a_team_match_seats_mates_on_one_side_while_it_has_room() {
    let mut f = Fixture::start(None);
    let minigames = crate::world::content::Minigames::new(
        crate::world::content::MinigamesData::builtin(),
        std::path::Path::new("/nonexistent"),
        &Default::default(),
        &[],
    );
    f.host.set_minigames(Some(Arc::new(minigames)));
    f.host.open_test_match(f.hub, "teamdm_3v3", 4, f.spawn);
    let team = ["Alice", "Bob", "Carol"].map(|name| f.account(name));
    let mut readers = Vec::new();
    for (n, &account) in (1..).zip(&team) {
        let mates = team.iter().copied().filter(|&mate| mate != account);
        let hold = Duration::from_secs(60);
        assert!(f.host.pvp_seat(f.hub, account, mates.collect(), hold));
        readers.push(f.join(n, account, 40 + n).0);
    }
    let teams = [1, 2, 3].map(|n| f.host.pvp_team(SessionId(n)));
    assert_eq!(teams, [Some(0), Some(0), Some(1)]);
}
