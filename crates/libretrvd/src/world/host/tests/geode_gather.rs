//! Host tests for the Geode caves: mining and its yields, the coins, the tome and
//! the toast.

use libretrv_content::tables::{
    BlockAttack, Claim, Claims, Equip, ItemCatalog, ItemDef, Modifier, Omni, PlacementMaterial,
    TomeDef,
};
use libretrv_entity::{ComponentView, ObjectBuilder, Val};
use libretrv_store::{ItemRow, NewWorld};
use libretrv_world::geode::coins::{lay_coin, reveal_coin};
use libretrv_world::geode::gather::{OmniMods, set_omni_mods};
use libretrv_world::inventory::ContainerKind;
use libretrv_world::stats::Granted;
use libretrv_world::{Block, BlockCatalog, BlockChange, BlockKey, BlockPos, ItemData};

use super::*;
use crate::world::content::{Catalog, PlayerBuilder, SYNTHETIC_MARK, StoreData};
use crate::world::host::geode::world::ARRIVAL;
use crate::world::host::geode::{Call, Route};
use crate::world::net_event::{Param, parse_params};

const GLEAM: &str = "item/crafting/gleamstone";
const CRYSTAL: &str = "item/crafting/crystal";
const RELIQUARY: &str = "item/reliquary/adventure_rare";
const COINS: &str = "item/currency/coin_bomb_legacy";
const SMALL: &str = "placeable/block/gameplay/pickup_coin_geode_crystal_small";
const HIDDEN: &str = "placeable/block/gameplay/pickup_coin_geode_crystal_small_hidden";
/// The palette's gleamstone (hardness 250) and ancient gears (400) ores.
const ORES: [(&str, i64); 2] = [("zq/ore_gleamstone", 11), ("zq/ore_ancientgears", 13)];

fn tome_path() -> String {
    format!("collections/tome/{SYNTHETIC_MARK}_1")
}

/// A host whose content has the palette with two ores, the cave items and a reliquary. It also
/// has a tome whose fill pays 25 coins (`legendary` or not) and the 475 omni tool. It loaded a
/// cave a-1, and Alice is there (session 1, entity 41) in mode 3, wearing the reliquary, at the
/// arrival.
fn gather_fixture(legendary: bool) -> (Fixture, WorldId, OutboxReader) {
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let material = |block_type, value| PlacementMaterial {
        block_type,
        flags: 0,
        value,
    };
    let keys = tables::PLACEHOLDER_BLOCKS
        .iter()
        .zip(tables::PLACEHOLDER_MATERIALS)
        .map(|(path, (block_type, flags, value))| {
            BlockKey::with_material(
                *path,
                PlacementMaterial {
                    block_type,
                    flags,
                    value,
                },
            )
        });
    let ores = ORES.map(|(path, value)| BlockKey::with_material(path, material(27, value)));
    content.blocks = BlockCatalog::from_keys(keys.chain(ores)).unwrap();
    let geode = |path: &str, key: &str| ItemDef {
        name_key: key.into(),
        category: "Geode".into(),
        stackable: true,
        tags: vec!["reliquaryxpcommon".into()],
        ..ItemDef::new(path)
    };
    let reliquary = ItemDef {
        category: "Geode".into(),
        equip: Some(Equip {
            slot_type: 48,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        reliquary: Some(500),
        ..ItemDef::new(RELIQUARY)
    };
    let tome = ItemDef {
        tome: Some(TomeDef {
            cap: 20_000,
            legendary,
            reward: "zq_tome_coin".into(),
        }),
        ..ItemDef::new(&tome_path())
    };
    let coins = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(COINS)
    };
    let mut items = vec![
        geode(GLEAM, "$zq_gleamstone"),
        geode(CRYSTAL, "$zq_crystal"),
        reliquary,
        tome,
        coins,
    ];
    items.sort_by(|a, b| a.path.cmp(&b.path));
    content = content.with_items(ItemCatalog::from_items(items));
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let claim = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(COINS.into(), 25)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    content.claims = Claims::from_claims([("zq_tome_coin".to_owned(), claim)]);
    // The 475 omni tool's 0x36A, as libretrv-content's gated test reads it.
    content.omni = Some(Omni {
        attack: BlockAttack {
            power: 250,
            damage: 0,
            mining_factor: Some(1.5),
            damage_type: 3,
        },
        max_range: 4.5,
        use_cost: 2.0,
        interval: 0.25,
        radius: 0.45,
    });
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let new = NewWorld {
        seed: Some(7),
        ..NewWorld::new("geode_cave_a-1", WorldKind::GeodeCave)
    };
    let cave = f.store.worlds().create(Actor::server(), &new).unwrap().id;
    f.host.registry.load(&mut f.store, cave).unwrap();
    let alice = f.account("Alice");
    f.own_all(alice);
    let worn = ItemRow {
        container: ContainerKind::Modules.index(),
        slot: 0,
        prefab: RELIQUARY.into(),
        count: 1,
        data: None,
    };
    f.store.items().write(alice, &[worn], &[]).unwrap();
    let hub = f.hub;
    f.hub = cave;
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.hub = hub;
    let now = Instant::now();
    assert!(
        f.host
            .inbox(SessionId(1))
            .unwrap()
            .push(AbilityInput::Mode(3), now)
    );
    f.host.think(&mut f.store, now);
    f.host.think(&mut f.store, now + Duration::from_millis(200));
    f.moved(1, ARRIVAL);
    drain(&mut to_alice);
    (f, cave, to_alice)
}

/// The palette's ores stamped at their cells.
fn stamp(f: &mut Fixture, cave: WorldId, cells: &[([i32; 3], i64)]) {
    let blocks = &f.host.registry().content().blocks;
    let changes: Vec<BlockChange> = (cells.iter())
        .map(|&([x, y, z], value)| BlockChange {
            pos: BlockPos::new(x, y, z),
            block: Block::Palette(blocks.palette_block(27, 0, value).unwrap()),
        })
        .collect();
    let stamped = f
        .host
        .registry
        .admin_stamp(&mut f.store, Actor::server(), cave, &changes, None);
    stamped.unwrap();
}

/// Session 1's `OnPulseDamage` on a block at `hit`.
fn pulse(f: &mut Fixture, hit: [f32; 3]) {
    let call = Call {
        name: "OnPulseDamage".into(),
        component: Some(437),
        item: Some(1),
        params: vec![Param::List(vec![Param::Vec3f(hit)]), Param::Int64(0)],
        in_cave: true,
    };
    assert_eq!(
        f.host.geode_call(&mut f.store, SessionId(1), &call),
        Route::Handled(())
    );
}

/// The host's tick `ms` milliseconds from now.
fn later(f: &mut Fixture, ms: u64) {
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_millis(ms));
}

/// The values of the `SetNChargeLocal`s among `messages`.
fn ncharge_sets(messages: &[RawMessage]) -> Vec<i64> {
    let set = |message: &RawMessage| {
        let event = wire::WorldNetEvent::from_raw(message).ok()?;
        (event.event_name == "SetNChargeLocal").then_some(())?;
        match parse_params(&event.params.bytes).ok()?[..] {
            [Param::Int(value)] => Some(value),
            _ => None,
        }
    };
    messages.iter().filter_map(set).collect()
}

/// The components of each own update of entity 41 among `messages`, by wire id.
fn own_parts(messages: &[RawMessage]) -> Vec<Vec<(u64, Vec<u8>)>> {
    let own = |m: &&RawMessage| {
        wire::WorldEntityUpdate::from_raw(m).is_ok_and(|u| u.entity_or_container_id as u64 == 41)
    };
    messages.iter().filter(own).map(update_components).collect()
}

/// 0x66 f0 of `parts`, when it carries one.
fn tome_charge(parts: &[(u64, Vec<u8>)]) -> Option<Val> {
    let (_, body) = parts.iter().find(|(wire, _)| *wire == 0x66)?;
    ComponentView::parse_delta(0x66, body).ok()?.get(0, 0)
}

/// `prefab`'s count in session 1's bag.
fn held(f: &Fixture, prefab: &str) -> u64 {
    f.host
        .registry()
        .inventory(SessionId(1))
        .unwrap()
        .count_of(prefab)
}

fn charge(f: &Fixture) -> u32 {
    let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
    let worn = inventory
        .container(ContainerKind::Modules)
        .unwrap()
        .get(0)
        .unwrap();
    match worn.item.data {
        ItemData::Reliquary(reliquary) => reliquary.charge,
        _ => 0,
    }
}

/// The omni tool at hardness 300 hits gleamstone for 17 at Mining 115 with f4 300 and costs 2
/// N-Charge a pulse. Its break gives gleamstone, +1 reliquary charge and +10 tome in one own
/// update, and Alice is told of the cell. A pulse on ancient gears (400) sends nothing and costs
/// nothing.
#[test]
fn omni_tool_mines_and_charges() {
    let (mut f, cave, mut to_alice) = gather_fixture(false);
    let (gleam, gears) = ([33, 218, 31], [31, 218, 31]);
    stamp(&mut f, cave, &[(gleam, 11), (gears, 13)]);
    let mods = OmniMods {
        hardness: 50.0,
        ..OmniMods::default()
    };
    set_omni_mods(&mut f.host.registry, SessionId(1), mods);
    drain(&mut to_alice);
    damaged(&mut f, 1);
    // The explorer's Mining, 115, set over the synthetic class's.
    let mining = Modifier {
        stat: 14,
        op: 2,
        amount: 115.0,
        label: "zq_mining".into(),
        flags: 16,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let events = (f.host.registry)
        .set_granted(SessionId(1), Granted::Bonuses, vec![mining])
        .unwrap();
    f.host.route_engine(&mut f.store, events, Instant::now());
    drain(&mut to_alice);
    let amount = 17;
    let centre = |[x, y, z]: [i32; 3]| [x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5];

    pulse(&mut f, centre(gears));
    later(&mut f, 200);
    assert!(damaged(&mut f, 1).is_empty());
    assert!(ncharge_sets(&drain(&mut to_alice)).is_empty());

    pulse(&mut f, centre(gleam));
    assert_eq!(ncharge_sets(&drain(&mut to_alice)), [98]);
    later(&mut f, 50);
    assert!(
        damaged(&mut f, 1).is_empty(),
        "the answer comes 110-125 ms after"
    );
    later(&mut f, 200);
    assert_eq!(damaged(&mut f, 1), [(gleam, amount, Some(300), Some(41))]);
    let mut pulses = 1;
    while held(&f, GLEAM) == 0 && pulses < 10 {
        pulse(&mut f, centre(gleam));
        later(&mut f, 300);
        pulses += 1;
    }
    assert_eq!(pulses, (30 + amount - 1) / amount);
    assert_eq!((held(&f, GLEAM), charge(&f)), (1, 1));
    assert_eq!(wear_and_changes(&mut f, 1).1, [gleam]);
    let told = drain(&mut to_alice);
    let claim = own_parts(&told)
        .into_iter()
        .find(|parts| tome_charge(parts).is_some());
    let claim = claim.expect("one own update with 0x66");
    let wires: Vec<u64> = claim.iter().map(|(wire, _)| *wire).collect();
    assert!(
        wires.contains(&0x3AA) && wires.contains(&0x368),
        "{wires:x?}"
    );
    assert_eq!(tome_charge(&claim), Some(Val::Int(10)));
}

/// The omni tool's `ConfirmBlockDestruction (list[vec3])` on 437 is the cave's. A cell one pulse
/// left within the slack breaks without a second pulse. A cell too hard for the tool is refused
/// and stands. Alice is told of both. The call is still served, not left to the build path.
#[test]
fn omni_confirm_breaks_worn_cell() {
    let (mut f, cave, mut to_alice) = gather_fixture(false);
    let (gleam, gears) = ([33, 218, 31], [31, 218, 31]);
    stamp(&mut f, cave, &[(gleam, 11), (gears, 13)]);
    let mods = OmniMods {
        hardness: 50.0,
        ..OmniMods::default()
    };
    set_omni_mods(&mut f.host.registry, SessionId(1), mods);
    let mining = Modifier {
        stat: 14,
        op: 2,
        amount: 115.0,
        label: "zq_mining".into(),
        flags: 16,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let events = (f.host.registry)
        .set_granted(SessionId(1), Granted::Bonuses, vec![mining])
        .unwrap();
    f.host.route_engine(&mut f.store, events, Instant::now());
    pulse(&mut f, [33.5, 218.5, 31.5]);
    later(&mut f, 300);
    assert_eq!(held(&f, GLEAM), 0, "one pulse of 17 leaves the 30 standing");
    drain(&mut to_alice);
    damaged(&mut f, 1);
    let confirm = |cells: &[[i32; 3]]| Call {
        name: "ConfirmBlockDestruction".into(),
        component: Some(437),
        item: Some(1),
        params: vec![Param::List(
            cells
                .iter()
                .map(|&[x, y, z]| Param::Vec3([x, y, z].map(i64::from)))
                .collect(),
        )],
        in_cave: true,
    };
    let call = confirm(&[gleam, gears]);
    assert_eq!(
        f.host.geode_call(&mut f.store, SessionId(1), &call),
        Route::Handled(())
    );
    later(&mut f, 300);
    assert_eq!(held(&f, GLEAM), 1, "the confirmed cell broke");
    let told = wear_and_changes(&mut f, 1).1;
    assert_eq!(
        told,
        [gears, gleam],
        "the refused cell at once, then the break"
    );
    let instance = f.host.registry().instance(cave).unwrap();
    let shown = instance.cell_at(BlockPos::new(31, 218, 31), false);
    assert_eq!(shown.map(|c| c.kind), Some(27), "the refused cell stands");
}

/// A small coin walked over gives a crystal and holds its powerup, its entry (0,0); a hidden one
/// is left alone until its reveal writes (1,1), then gives two crystals.
#[test]
fn hidden_coins_wait_for_reveal() {
    let (mut f, cave, mut to_alice) = gather_fixture(false);
    let (small, hidden) = ([34, 217, 31], [38, 217, 31]);
    lay_coin(&mut f.host.registry, cave, small, SMALL, false);
    lay_coin(&mut f.host.registry, cave, hidden, HIDDEN, true);
    let feet = |[x, y, z]: [i32; 3]| [x as f32 + 0.5, y as f32, z as f32 + 0.5];
    let entry = |f: &Fixture, cell| {
        let cave = f.host.registry().instance(cave).unwrap().geode().unwrap();
        cave.coins.entry(cell, EntityId(41))
    };

    f.moved(1, feet(small));
    later(&mut f, 100);
    assert_eq!(held(&f, CRYSTAL), 1);
    assert_eq!(entry(&f, small), Some((false, false)));
    let told = drain(&mut to_alice);
    let bytes: Vec<u8> = told.iter().flat_map(|m| m.encode().unwrap()).collect();
    let powerup = b"abilities/discovery/crystal_pickup_powerup";
    assert!(
        bytes.windows(powerup.len()).any(|w| w == powerup),
        "the powerup's cube"
    );

    f.moved(1, feet(hidden));
    later(&mut f, 100);
    assert_eq!((held(&f, CRYSTAL), entry(&f, hidden)), (1, None));
    f.moved(1, ARRIVAL);
    reveal_coin(&mut f.host.registry, SessionId(1), hidden);
    assert_eq!(entry(&f, hidden), Some((true, true)));
    f.moved(1, feet(hidden));
    later(&mut f, 100);
    assert_eq!((held(&f, CRYSTAL), charge(&f)), (3, 3));
    assert_eq!(entry(&f, hidden), Some((false, false)));
}

/// A claim past the tome's cap pays its fill (`ApplyLootEffects (false)` before the update, the
/// charge past the cap kept). A legendary tome then sleeps and a claim nags without 0x66. Gains
/// waiting at the loot clock's tick (tuning.yaml `loot.notice_every`) go out as one
/// `OnQueuedText`, in name key order.
#[test]
fn cave_claim_fills_tome() {
    let (mut f, cave, mut to_alice) = gather_fixture(true);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let alice = f.account("Alice");
    let set = TomeSet {
        charge: Some(19_995),
        ..TomeSet::default()
    };
    f.host.set_tome(&mut f.store, admin, alice, set).unwrap();
    let coins = [[34, 217, 31], [36, 217, 31]];
    for coin in coins {
        lay_coin(&mut f.host.registry, cave, coin, SMALL, false);
    }
    let gleam = [33, 218, 31];
    stamp(&mut f, cave, &[(gleam, 11)]);
    drain(&mut to_alice);
    let feet = |[x, y, z]: [i32; 3]| [x as f32 + 0.5, y as f32, z as f32 + 0.5];

    f.moved(1, feet(coins[0]));
    later(&mut f, 100);
    let told = drain(&mut to_alice);
    let names_told = names(&told);
    let filled = names_told
        .iter()
        .position(|name| name == "ApplyLootEffects");
    let filled = filled.expect("the fill's ApplyLootEffects");
    let parts = own_parts(&told[filled + 1..]);
    let claim = parts
        .iter()
        .find(|parts| tome_charge(parts).is_some())
        .unwrap();
    assert_eq!(tome_charge(claim), Some(Val::Int(5)));
    assert!(
        claim.iter().any(|(wire, _)| *wire == 0x2E8),
        "the fill's claim"
    );
    assert_eq!(held(&f, COINS), 25);

    // Asleep: a nag, no 0x66.
    f.moved(1, feet(coins[1]));
    later(&mut f, 100);
    let told = drain(&mut to_alice);
    assert!(names(&told).iter().any(|name| name == "TomeXPNag"));
    assert!(
        own_parts(&told)
            .iter()
            .all(|parts| tome_charge(parts).is_none())
    );

    // A gleamstone after the crystals: one toast, the crystal's entry first.
    let centre = [33.5, 218.5, 31.5];
    for _ in 0..10 {
        if held(&f, GLEAM) > 0 {
            break;
        }
        pulse(&mut f, centre);
        later(&mut f, 300);
    }
    later(&mut f, 2_200);
    let told = drain(&mut to_alice);
    let toasts: Vec<&RawMessage> = (told.iter())
        .filter(|m| wire::WorldNetEvent::from_raw(m).is_ok_and(|e| e.event_name == "OnQueuedText"))
        .collect();
    assert!(!toasts.is_empty());
    let bytes: Vec<u8> = toasts.iter().flat_map(|m| m.encode().unwrap()).collect();
    let at = |key: &[u8]| bytes.windows(key.len()).position(|w| w == key);
    let (crystal, gleam) = (at(b"$zq_crystal"), at(b"$zq_gleamstone"));
    assert!(crystal.is_some() && gleam.is_some());
    assert!(crystal < gleam, "sorted by name key");
}
