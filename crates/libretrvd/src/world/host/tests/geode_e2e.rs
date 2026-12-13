//! The cave loop end to end (G12, plan §2 G12 test 2), on the 103-475 install's own chains (the
//! cure, the critter's need and death, the omni tool, the battery are the prefabs', so it is gated
//! on `TRV_INSTALL`): Alice, holding Gabbro and the Geodian thread's cave A step, goes from the hub
//! into cave A, mines gleamstone, walks over a crystal, feeds a hungry critter, crosses into tier 2,
//! is drained to 0 and comes back to the hub, where her charge, her items, the thread's step and
//! Gabbro's count are still hers.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use libretrv_content::tables::{
    Modifier, PlaceableItem, PlaceableItems, PlacementMaterial, player_metric,
};
use libretrv_store::ItemRow;
use libretrv_world::adventures::Held;
use libretrv_world::geode::care::spawn_in;
use libretrv_world::geode::coins::lay_coin;
use libretrv_world::geode::drain::set_cave_tiers;
use libretrv_world::geode::explorer::take_gas;
use libretrv_world::geode::gather::{OmniMods, set_omni_mods};
use libretrv_world::geode::spawners::bear_in;
use libretrv_world::geode::tiers::{CaveTiers, SLOT_EDGE};
use libretrv_world::geode::{CaveEvent, GeodeData};
use libretrv_world::inventory::ContainerKind;
use libretrv_world::stats::Granted;
use libretrv_world::{Block, BlockChange, BlockPos, ItemData, WorldContent};

use super::*;
use crate::world::host::geode::world::ARRIVAL;
use crate::world::host::geode::{Call, Route};
use crate::world::net_event::Param;

const FOOD: &str = "abilities/crafting/geode/cave_food_aoe_spawner";
const HOPPET: &str = "npc/discovery/critter_hoppet";
const SMALL: &str = "placeable/block/gameplay/pickup_coin_geode_crystal_small";
const RELIQUARY: &str = "item/reliquary/adventure_rare";
const BATTERY: &str = "abilities/discovery/battery";
const GLEAM: &str = "item/crafting/gleamstone";
const CRYSTAL: &str = "item/crafting/crystal";
const GABBRO: &str = "adv_geode_gabbro_interact_critter";
const CAVE_A: &str = "request_cavea_geodianthread_01";
const NEXT: &str = "interact_hookshot_geodianthread_02";
const ALICE: SessionId = SessionId(1);

/// A block item of the gleamstone ore (kind 27, model 11): the install's ore cells are the
/// ground's, which a cave on stand-in kits lacks.
const ORE: &str = "placeable/block/zq_ore_gleamstone";

/// The install's content, the cure its root beside the world's and [`ORE`] among its blocks,
/// read once; `None` without `TRV_INSTALL`.
fn content() -> Option<Arc<WorldContent>> {
    static CONTENT: OnceLock<Option<Arc<WorldContent>>> = OnceLock::new();
    let read = || {
        let root = std::env::var_os("TRV_INSTALL")?;
        let install = libretrv_content::Install::open(root).expect("the install opens");
        let content = WorldContent::from_install_with(&install, "en", vec![FOOD.to_owned()]);
        let mut content = content.expect("the content loads");
        let ore = PlaceableItem {
            path: ORE.into(),
            material: PlacementMaterial {
                block_type: 27,
                flags: 0,
                value: 11,
            },
            places: None,
        };
        let items = PlaceableItems { items: vec![ore] };
        content.blocks = content.blocks.clone().with_items(&items).unwrap();
        Some(Arc::new(content))
    };
    CONTENT.get_or_init(read).clone()
}

/// The host's thinks from `from` for `ms`, one a world tick; from now when the clock passed
/// `from` (a loaded host: the moves are told at the real instant).
fn run(f: &mut Fixture, from: Instant, ms: u64) -> Instant {
    let from = from.max(Instant::now());
    let mut at = from;
    while at < from + Duration::from_millis(ms) {
        at += libretrv_world::mobs::TICK;
        f.host.think(&mut f.store, at);
    }
    at
}

/// Alice's adventures as her member holds them.
fn adventurer(f: &Fixture) -> &libretrv_world::adventures::Adventurer {
    f.host.members[&ALICE].adventurer.as_ref().unwrap()
}

/// Her worn reliquary's charge.
fn charge(f: &Fixture) -> u32 {
    let inventory = f.host.registry().inventory(ALICE).unwrap();
    let modules = inventory.container(ContainerKind::Modules).unwrap();
    match modules.get(0).map(|worn| &worn.item.data) {
        Some(ItemData::Reliquary(reliquary)) => reliquary.charge,
        _ => 0,
    }
}

/// `prefab`'s count in her bags.
fn held(f: &Fixture, prefab: &str) -> u64 {
    let inventory = f.host.registry().inventory(ALICE).unwrap();
    inventory.count_of(prefab)
}

#[test]
fn a_cave_run_from_the_hub_and_back_keeps_what_it_earned() {
    let Some(content) = content() else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content);
    let alice = f.account("Alice");
    let row = |container: ContainerKind, prefab: &str| ItemRow {
        container: container.index(),
        slot: 0,
        prefab: prefab.into(),
        count: 1,
        data: None,
    };
    let worn = [
        row(ContainerKind::Modules, RELIQUARY),
        row(ContainerKind::Discovery, BATTERY),
    ];
    f.store.items().write(alice, &worn, &[]).unwrap();

    // In the hub: Gabbro taken, and the thread at its cave A step (the steps before it done).
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host
        .accept_adventure(&mut f.store, ALICE, GABBRO, (138, true))
        .unwrap();
    let book = Arc::clone(&f.host.registry().content().activities);
    let started = f.host.registry().wall_ms(Instant::now());
    let member = f.host.members.get_mut(&ALICE).unwrap();
    let record = member.adventurer.as_mut().unwrap();
    record.held.retain(|step| {
        book.thread_of(&step.id)
            .is_none_or(|(of, _)| of != "geodian_thread")
    });
    record.held.push(Held {
        id: CAVE_A.into(),
        category: 1,
        started,
        ..Held::default()
    });
    member.adventures_moved = true;
    f.host.leave(&mut f.store, ALICE);
    drain(&mut to_alice);

    // Portal A: a cave a made for her, her entry there.
    let cave = f.host.registry.open_cave(&mut f.store, 'a', 7).unwrap();
    let [x, y, z] = ARRIVAL.map(|v| (v.floor() as i32).div_euclid(SLOT_EDGE));
    let tiers = BTreeMap::from([([x, y, z], 1), ([x, y, z + 1], 2)]);
    assert!(set_cave_tiers(
        &mut f.host.registry,
        cave,
        CaveTiers::fixed(tiers)
    ));
    let hub = f.hub;
    f.hub = cave;
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.hub = hub;
    let t0 = Instant::now() + Duration::from_secs(5);
    assert!(f.host.inbox(ALICE).unwrap().push(AbilityInput::Mode(3), t0));
    f.moved(1, ARRIVAL);
    let t = run(&mut f, t0, 400);
    // The entry moved the thread: cave A done, the Claw's step held.
    assert!(adventurer(&f).get(CAVE_A).is_some_and(|step| step.done));
    assert!(adventurer(&f).get(NEXT).is_some_and(|step| !step.done));

    // Gleamstone, mined with the omni tool (its hardness and Mining raised past the ore's).
    let gleam = [33, 218, 31];
    let blocks = &f.host.registry().content().blocks;
    let ore = Block::Palette(blocks.item_block(ORE).expect("the gleamstone ore"));
    let change = BlockChange {
        pos: BlockPos::new(gleam[0], gleam[1], gleam[2]),
        block: ore,
    };
    (f.host.registry)
        .admin_stamp(&mut f.store, Actor::server(), cave, &[change], None)
        .unwrap();
    let mods = OmniMods {
        hardness: 500.0,
        ..OmniMods::default()
    };
    set_omni_mods(&mut f.host.registry, ALICE, mods);
    let mining = Modifier {
        stat: 14,
        op: 2,
        amount: 1000.0,
        label: "zq_mining".into(),
        flags: 16,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let events = (f.host.registry)
        .set_granted(ALICE, Granted::Bonuses, vec![mining])
        .unwrap();
    f.host.route_engine(&mut f.store, events, t);
    let pulse = Call {
        name: "OnPulseDamage".into(),
        component: Some(437),
        item: Some(1),
        params: vec![
            Param::List(vec![Param::Vec3f([33.5, 218.5, 31.5])]),
            Param::Int64(0),
        ],
        in_cave: true,
    };
    let mut t = t;
    for _ in 0..20 {
        if held(&f, GLEAM) > 0 {
            break;
        }
        assert_eq!(
            f.host.geode_call(&mut f.store, ALICE, &pulse),
            Route::Handled(())
        );
        t = run(&mut f, t, 300);
    }
    assert!(held(&f, GLEAM) > 0, "the gleamstone mined");

    // A crystal walked over.
    let coin = [35, 217, 33];
    lay_coin(&mut f.host.registry, cave, coin, SMALL, false);
    f.moved(1, [35.5, 217.0, 33.5]);
    let t = run(&mut f, t, 200);
    assert!(held(&f, CRYSTAL) > 0, "the coin's crystal");

    // Cave food thrown at a hungry hoppet (its aoe spawner where it lands): healed, it dances,
    // drops its cache and dies, Gabbro one step on.
    let spot = [
        ARRIVAL[0] + 2.0,
        ARRIVAL[1].floor() + 0.001,
        ARRIVAL[2] + 6.0,
    ];
    let hungry = (0..40).find_map(|_| {
        let (id, _) = bear_in(&mut f.host.registry, cave, HOPPET, (spot, 0.0), 1, t);
        let id = id.expect("a hoppet is born");
        let instance = f.host.registry().instance(cave).unwrap();
        let critter = instance.geode().unwrap().spawners.critter(id).unwrap();
        critter
            .need()
            .is_some_and(|need| need.ends_with("_hungry"))
            .then_some(id)
    });
    assert!(hungry.is_some(), "a hungry hoppet in 40 births");
    spawn_in(&mut f.host.registry, cave, FOOD, spot, ALICE, t);
    let t = run(&mut f, t, 6_500);
    assert_eq!(
        adventurer(&f).get(GABBRO).map(|gabbro| gabbro.progress),
        Some(1)
    );
    let points = GeodeData::builtin().gathering.charge.points["reliquaryxplegendary"];
    assert!(
        charge(&f) >= 2 + points,
        "gleamstone, crystal and the cache's charge"
    );

    // Into tier 2, then drained to 0: the cave tells both.
    f.moved(1, [ARRIVAL[0], ARRIVAL[1], ARRIVAL[2] + SLOT_EDGE as f32]);
    let t = run(&mut f, t, 1_500);
    let events = take_gas(&mut f.host.registry, ALICE, 1.0e7, 4, t);
    f.host.route_engine(&mut f.store, events, t);
    let _ = run(&mut f, t, 400);
    let told: Vec<CaveEvent> = (f.host.registry().instance(cave).unwrap().geode().unwrap())
        .events()
        .iter()
        .map(|(_, event)| event.clone())
        .collect();
    assert!(
        told.contains(&CaveEvent::TierReached { tier: 2 }),
        "{told:?}"
    );
    let gas = CaveEvent::Died {
        cause: "gas".into(),
    };
    assert!(told.contains(&gas), "{told:?}");
    let (charged, gleams, crystals) = (charge(&f), held(&f, GLEAM), held(&f, CRYSTAL));

    // The geode hub: what the run earned came with her.
    f.host.leave(&mut f.store, ALICE);
    drain(&mut to_alice);
    let (_to_alice, _) = f.join(1, alice, 41);
    assert_eq!(
        (charge(&f), held(&f, GLEAM), held(&f, CRYSTAL)),
        (charged, gleams, crystals)
    );
    let record = adventurer(&f);
    assert!(record.completed.contains_key(CAVE_A) || record.get(CAVE_A).is_some_and(|s| s.done));
    assert!(record.get(NEXT).is_some_and(|step| !step.done));
    assert_eq!(record.get(GABBRO).map(|gabbro| gabbro.progress), Some(1));
    let at = usize::try_from(player_metric("GleamstoneMined").unwrap()).unwrap();
    let tally = f.host.members[&ALICE].tally.as_ref().unwrap();
    assert_eq!(i64::try_from(gleams).unwrap(), tally.values()[at]);
}
