//! Gardening in a club's world (libretrv_world::club_garden).

use libretrv_content::tables::{
    GardenPlant, ItemCatalog, ItemDef, Outcome, Param, Period, Requirement, Sprout, Upkeep,
};
use libretrv_world::clubs::{Book, Command, Permission};

use super::clubs::{CAPTAIN, MEMBER, ask, beside_spawn, clubs_fixture_over, join_in, logs_posted};
use super::*;

const HOUR: i64 = 3_600_000;

/// Content whose seed `seed` grows in four hours into the garden plant `plant`, which needs no
/// water and is ready each game day, its upkeep the install's 0x1DE: setany(clubpermission 27,
/// worldtype but 11). The seed holds the install's seeds' placement rules, 5.
fn garden_content(seed: &str, plant: &str) -> Arc<libretrv_world::WorldContent> {
    let mut plants = seeds(&[seed, plant]);
    plants.items[1].kind = 64;
    plants.items[1].body = plant_template();
    let outcome = Outcome {
        light: [0, 15],
        cell: Vec::new(),
        path: plant.to_owned(),
        weight: 1.0,
    };
    plants.sprouts = vec![Sprout {
        seed: seed.to_owned(),
        seconds: 14_400,
        outcomes: vec![outcome],
    }];
    plants.gardens = vec![GardenPlant {
        plant: plant.to_owned(),
        period: Some(Period::Daily),
        waterings: 0,
        again: -1,
        lifetime: 7.0,
        harvest: vec![("harvesting_zq_flower".to_owned(), 1.0)],
        single: false,
    }];
    let node = |kind: &str, fields, children| Requirement {
        kind: kind.to_owned(),
        fields,
        children,
    };
    let club = node("clubpermission", vec![(0, Param::Int(27))], Vec::new());
    let world = node("worldtype", vec![(1, Param::Ints(vec![11]))], Vec::new());
    plants.upkeep = vec![Upkeep {
        path: UPKEEP.to_owned(),
        waters: Vec::new(),
        fills: Vec::new(),
        requirements: vec![node("setany", Vec::new(), vec![club, world])],
    }];
    let item = |path: &str, rules| ItemDef {
        category: "Building".into(),
        stackable: true,
        placement_rules: rules,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![item(seed, 5), item(plant, 0)]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let blocks = content.blocks.clone();
    content.blocks = blocks.with_plants(&plants, &Default::default()).unwrap();
    content.plants = plants;
    Arc::new(content)
}

/// A due sprout that needs the sun waits under a roof and grows once the roof goes. The grown
/// plant broken takes its upkeep entity with it. A sprout stamped over is planted no more: its time
/// comes and the block stays.
#[test]
fn roofed_sprout_waits_for_sun() {
    use libretrv_world::{BlockChange, WorldEvent};

    let (seed, flower) = ("item/plantseed/zq_flower", "plant/zq_flower");
    let mut content = Arc::unwrap_or_clone(garden_content(seed, flower));
    content.plants.sprouts[0].outcomes[0].light = [8, 15];
    let (mut f, [_, member, _], _, world, _) = clubs_fixture_over(Arc::new(content));
    let day = 20_765 * 24 * HOUR;
    let clock = |f: &mut Fixture, ms| f.host.registry.set_wall_clock(Instant::now(), ms);
    let think = |f: &mut Fixture, ms: u64| {
        let now = Instant::now() + Duration::from_millis(30_000 + ms);
        f.host.think(&mut f.store, now);
    };
    clock(&mut f, day);
    let _to_member = join_in(&mut f, world, MEMBER, member);
    let seeds = [libretrv_world::ItemStack::new(seed, 2)];
    (f.host)
        .grant_items(
            &mut f.store,
            Actor::server(),
            "test",
            member,
            &seeds,
            "test",
        )
        .unwrap();
    let blocks = &f.host.registry().content().blocks;
    let block = Block::Palette(blocks.ids_of_path(tables::PLACEHOLDER_BLOCKS[3])[0]);
    let session = SessionId(MEMBER);
    let plant = |f: &mut Fixture, pos: BlockPos| {
        let place = BuildRequest::Place {
            pos: pos.to_array(),
            item: seed.as_bytes().to_vec().into(),
            to: None,
            tool: 0,
        };
        f.host.build(&mut f.store, session, place, Instant::now());
    };
    let planted = |f: &Fixture| -> Vec<(BlockPos, bool)> {
        let instance = f.host.registry().instance(world).unwrap();
        let garden = instance.club_garden();
        garden
            .map(|(pos, plant)| (pos, plant.grown.is_some()))
            .collect()
    };
    let (pos, _) = beside_spawn(&f, world, 2);
    let roof = BlockPos::new(pos.x, pos.y + 3, pos.z);
    f.host.registry.edit_block(session, roof, block).unwrap();
    plant(&mut f, pos);
    clock(&mut f, day + 5 * HOUR);
    think(&mut f, 1_000);
    think(&mut f, 2_000);
    assert_eq!(planted(&f), [(pos, false)], "its time came in the dark");
    let open = f.host.registry.edit_block(session, roof, Block::Air);
    assert!(open.unwrap().change.is_some());
    clock(&mut f, day + 5 * HOUR + 10_000);
    think(&mut f, 3_000);
    assert_eq!(planted(&f), [(pos, true)]);

    let broken = f.host.registry.edit_block(session, pos, Block::Air);
    let gone = |event: &WorldEvent| matches!(event, WorldEvent::ObjectRemoved { cell, .. } if *cell == pos);
    assert!(broken.unwrap().events.iter().any(|out| gone(&out.event)));

    plant(&mut f, pos);
    let over = [BlockChange { pos, block }];
    (f.host.registry)
        .admin_stamp(&mut f.store, Actor::server(), world, &over, None)
        .unwrap();
    clock(&mut f, day + 10 * HOUR);
    think(&mut f, 4_000);
    assert_eq!(planted(&f), []);
    let instance = f.host.registry().instance(world).unwrap();
    assert_eq!(instance.block_at(pos), block);
}

/// A member plants in its club's world up to the cap, the next is refused with the client's
/// max-gardening text, and another member, its rank's Gardening taken, cannot harvest the ready
/// plant, which the planter then harvests (logged 48).
#[test]
fn member_plants_to_cap() {
    let (seed, flower) = ("item/plantseed/zq_flower", "plant/zq_flower");
    let (mut f, [master, member, captain], club, world, _) =
        clubs_fixture_over(garden_content(seed, flower));
    // The cap lowered to 2 (data/clubs.yaml world.garden_cap: 500, seen).
    let clubs = Arc::clone(f.host.clubs.as_ref().unwrap());
    let mut data = clubs.read().unwrap().data().clone();
    data.world.garden_cap = 2;
    *clubs.write().unwrap() = Book::load(&mut f.store, data).unwrap();
    let (posts, mut posted) = tokio::sync::mpsc::unbounded_channel();
    f.host.set_club_posts(posts);
    let day = 20_765 * 24 * HOUR;
    let clock = |f: &mut Fixture, ms| f.host.registry.set_wall_clock(Instant::now(), ms);
    let later = |ms: u64| Instant::now() + Duration::from_millis(30_000 + ms);
    clock(&mut f, day + 12 * HOUR);

    // A Captain (rank 4, which holds Gardening) plants two seeds; the third is refused, its cell
    // given back, and the client's text told.
    let mut to_member = join_in(&mut f, world, MEMBER, member);
    let seeds = [libretrv_world::ItemStack::new(seed, 3)];
    let server = Actor::server();
    (f.host)
        .grant_items(&mut f.store, server, "test", member, &seeds, "test")
        .unwrap();
    drain(&mut to_member);
    let cells = [2, 3, 4].map(|dx| beside_spawn(&f, world, dx).0);
    for pos in cells {
        let item = seed.as_bytes().to_vec().into();
        let pos = [pos.x, pos.y, pos.z];
        let place = BuildRequest::Place {
            pos,
            item,
            to: None,
            tool: 0,
        };
        let session = SessionId(MEMBER);
        f.host.build(&mut f.store, session, place, Instant::now());
    }
    let planted = |f: &Fixture| {
        let instance = f.host.registry().instance(world).unwrap();
        let garden = instance.club_garden();
        let state = |plant: &libretrv_world::club_garden::ClubPlant| {
            plant.tending.as_ref().map(|tending| tending.state)
        };
        garden
            .map(|(pos, plant)| (pos, state(plant)))
            .collect::<Vec<_>>()
    };
    assert_eq!(planted(&f), [(cells[0], None), (cells[1], None)]);
    let full = protocol::keyed_world_line("$PlaceableNotWhenAtMaxGardening", &[]);
    assert!(drain(&mut to_member).contains(&full));

    // Grown at 16:00, ready at the next 11:00 (state 2).
    clock(&mut f, day + 16 * HOUR);
    f.host.think(&mut f.store, later(1_000));
    clock(&mut f, day + 35 * HOUR);
    f.host.think(&mut f.store, later(2_000));
    let ready = [(cells[0], Some(2)), (cells[1], Some(2))];
    assert_eq!(planted(&f), ready);
    let instance = f.host.registry().instance(world).unwrap();
    let listing = instance.club_garden_listing().unwrap();
    let (upkeep, _) = listing.shared[0];
    let upkeep = upkeep.0 as i64;

    // An Enforcer whose rank's Gardening is taken: its use is cancelled and nothing changes.
    let gardening = Permission::Gardening.id();
    let taken = Command::SetRankPermission {
        club,
        rank: 5,
        permission: gardening,
        on: false,
    };
    ask(&mut f, master, taken);
    let mut to_captain = join_in(&mut f, world, CAPTAIN, captain);
    drain(&mut to_captain);
    logs_posted(&mut posted);
    f.host
        .world_interaction(&mut f.store, SessionId(CAPTAIN), upkeep, 1);
    let cancelled = |told: Vec<RawMessage>| names(&told).contains(&"CancelInteractionRPC".into());
    assert!(cancelled(drain(&mut to_captain)));
    f.host.think(&mut f.store, later(3_000));
    assert_eq!(planted(&f), ready);
    assert_eq!(logs_posted(&mut posted), []);

    // The planter harvests it, logged 48 GardenHarvestCommon by it, one plant.
    f.host
        .world_interaction(&mut f.store, SessionId(MEMBER), upkeep, 2);
    f.host.think(&mut f.store, later(4_000));
    assert_ne!(planted(&f), ready);
    assert_eq!(logs_posted(&mut posted), [(club, 48, member.0, 1)]);
}
