//! The block tool's hits as the registry decides them: the client's gates, the maximum health of
//! a block's kind, and what a hit wears out. Also a placed object's wear for its owner or an
//! admin, the last hit of a block taken away, and an explosion's falloff through the same gates
//! and tally.

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::kiwi::Cell;
use libretrv_content::tables::{
    AbilityUse, AbilityUses, DamageInfo, DamageParameters, Effect, EffectBase, EffectDetail,
    Explosion, ItemCatalog, ItemDef, MeleeShape, PlaceableItem, PlaceableItems, PlacementMaterial,
    Prefab, Prefabs, SELF_CAST_USE, SelfCast, SpawnPrefabs, UseKind, prefab_key,
};

use libretrv_store::{Aabb, Store};
use libretrv_world::abilities::AbilityInput;
use libretrv_world::ability_entities::ShotHit;
use libretrv_world::block_kinds::Primal;
use libretrv_world::inventory::Container;
use libretrv_world::mobs::TICK;
use libretrv_world::wear::BlockTool;
use libretrv_world::{
    Block, BlockCatalog, BlockChange, BlockKey, BlockPos, ContainerKind, EditRejection, EntityId,
    Inventory, ItemStack, MobAttack, NO_ITEM_CELL_BIT, Outgoing, PROTECTED_CELL_BIT, PlayerSeed,
    Position, Ranged, RejectReason, Rotation, SessionId, ToolHits, WorldContent, WorldError,
    WorldEvent,
};

use crate::columns::{terrain, terrain_with};
use crate::common::*;

/// The block tool as trvd has it at its base stats: power 300, 100 a hit.
const TOOL: BlockTool = BlockTool {
    power: 300,
    damage: 100,
    damage_type: 3,
};

/// Stone in the entry's column (32, 32), at the ground's top.
const STONE: BlockPos = BlockPos::new(36, 20, 36);
/// Stone under it.
const DEEPER: BlockPos = BlockPos::new(36, 19, 36);
/// The plaza cell of the column (32, 32).
const PLAZA: BlockPos = BlockPos::new(33, 20, 33);
/// Air above the ground.
const AIR: BlockPos = BlockPos::new(36, 25, 36);

/// A hub made of the made-up columns.
fn harness() -> Harness {
    harness_of(terrain(), content())
}

/// A hub made of `terrain`, with `content`.
fn harness_of(
    terrain: libretrv_world::ColumnTerrain,
    content: Arc<libretrv_world::WorldContent>,
) -> Harness {
    let factory = hub_on(&content.blocks, terrain);
    Harness::with_factory(Store::open_in_memory().unwrap(), content, factory)
}

/// Alice joins first and so is entity 1, the columns' owner; Bob is entity 2.
fn alice_and_bob(t: &mut Harness) -> (EntityId, EntityId) {
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    let alice = joined_entity(&t.join(1, alice), 1);
    let bob = joined_entity(&t.join(2, bob), 2);
    assert_eq!((alice, bob), (EntityId(1), EntityId(2)));
    (alice, bob)
}

/// `hits` (pos, amount) by `hitter`, to sessions 1 and 2, player by player.
fn damaged(hits: &[(BlockPos, u32)], hitter: EntityId) -> Vec<Outgoing> {
    [1, 2]
        .into_iter()
        .flat_map(|session| {
            hits.iter().map(move |&(pos, amount)| {
                Outgoing::new(
                    SessionId(session),
                    WorldEvent::BlockDamaged {
                        pos,
                        amount,
                        power: TOOL.power,
                        hitter,
                    },
                )
            })
        })
        .collect()
}

#[test]
fn tool_follows_client_gates() {
    let mut t = harness();
    let (alice, bob) = alice_and_bob(&mut t);
    let hub = t.hub;
    let now = Instant::now();
    // Bob may not hit the stone of a column entity 1 owns, nobody the plaza cell (kind 23 is
    // harder than the tool, and its cell has bit 30), and air takes nothing.
    let hits = t
        .registry
        .hit_blocks(SessionId(2), &[STONE, PLAZA, AIR], TOOL, now)
        .unwrap();
    assert_eq!(hits, ToolHits::default());
    let hits = t
        .registry
        .hit_blocks(SessionId(1), &[PLAZA, AIR], TOOL, now)
        .unwrap();
    assert_eq!(hits, ToolHits::default());
    // The owner's hit wears both stones by the tool's damage, every player told, player by
    // player.
    let hits = t
        .registry
        .hit_blocks(SessionId(1), &[STONE, DEEPER], TOOL, now)
        .unwrap();
    assert_eq!(hits.events, damaged(&[(STONE, 100), (DEEPER, 100)], alice));
    assert!(hits.worn_out.is_empty());
    assert_eq!(t.hub().block_wear(STONE), 100);

    // Protection off: the owner is released, and the plaza cell opens to kind 24 without bit 30,
    // 50 to wear. Bob's hit does the 50 it has, which wears it out, and his share of the stone.
    t.registry
        .set_protection(&mut t.store, server(), hub, false, None)
        .unwrap();
    let hits = t
        .registry
        .hit_blocks(SessionId(2), &[PLAZA, STONE], TOOL, now)
        .unwrap();
    assert_eq!(hits.events, damaged(&[(PLAZA, 50), (STONE, 100)], bob));
    assert_eq!(hits.worn_out, [PLAZA]);
    // Worn out, it takes no more: a hit of nothing is no event, and it is not worn out again.
    let hits = t
        .registry
        .hit_blocks(SessionId(2), &[PLAZA], TOOL, now)
        .unwrap();
    assert_eq!(hits, ToolHits::default());

    // It goes with nothing left to hit: Alice is told of the change, Bob is not (his client
    // broke it).
    let air = |pos| BlockChange {
        pos,
        block: Block::Air,
    };
    let gone = t
        .registry
        .break_block(SessionId(2), PLAZA, TOOL, Instant::now())
        .unwrap();
    assert_eq!(gone.change, Some(air(PLAZA)));
    assert_eq!(
        gone.events,
        [Outgoing::new(
            SessionId(1),
            WorldEvent::BlocksChanged(vec![air(PLAZA)])
        )]
    );
    // The stone the client confirms broken goes with the rest of its health, 400 of 600. That
    // goes as one last hit to every player before the change.
    let gone = t
        .registry
        .break_block(SessionId(2), STONE, TOOL, Instant::now())
        .unwrap();
    let mut expected = damaged(&[(STONE, 400)], bob);
    expected.push(Outgoing::new(
        SessionId(1),
        WorldEvent::BlocksChanged(vec![air(STONE)]),
    ));
    assert_eq!(gone.events, expected);
    assert_eq!(t.hub().block_wear(STONE), 0);
    // Taking air away changes nothing and hits nothing.
    let none = t
        .registry
        .break_block(SessionId(2), STONE, TOOL, Instant::now())
        .unwrap();
    assert_eq!((none.change, none.events), (None, Vec::new()));

    // The deeper stone, hit and still standing, regrows; the blocks that went do not.
    let regrown = t.registry.tick(now + tuning().wear.regrow_after);
    for session in [1, 2] {
        assert_eq!(
            to(&regrown, session),
            [WorldEvent::BlockRegrown {
                pos: DEEPER,
                damage: 100
            }]
        );
    }
}

#[test]
fn one_hit_block_breaks_once() {
    let mut t = harness();
    let (alice, _) = alice_and_bob(&mut t);
    let now = Instant::now();
    // The table full: a hit on as many stones as it keeps, under the ground's top.
    let kept = tuning().wear.max_worn_blocks;
    let stones: Vec<BlockPos> = (0..20)
        .flat_map(|y| (32..64).flat_map(move |x| (32..64).map(move |z| BlockPos::new(x, y, z))))
        .take(kept)
        .collect();
    let hits = t
        .registry
        .hit_blocks(SessionId(1), &stones, TOOL, now)
        .unwrap();
    assert_eq!(hits.events.len(), 2 * kept);
    assert!(hits.worn_out.is_empty());
    // A hit of 600 on another stone takes all of its 600 and wears it out.
    let whole = BlockTool {
        damage: 600,
        ..TOOL
    };
    let hits = t
        .registry
        .hit_blocks(SessionId(1), &[STONE], whole, now)
        .unwrap();
    assert_eq!(hits.events, damaged(&[(STONE, 600)], alice));
    assert_eq!(hits.worn_out, [STONE]);
    // Kept past the cap, so its break is the change alone, with no second 600.
    let gone = t
        .registry
        .break_block(SessionId(1), STONE, whole, now)
        .unwrap();
    let air = BlockChange {
        pos: STONE,
        block: Block::Air,
    };
    let changed = WorldEvent::BlocksChanged(vec![air]);
    assert_eq!(gone.events, [Outgoing::new(SessionId(2), changed)]);
}

#[test]
fn terrain_wears_to_variant_max() {
    // Tundra stone (3/6) and dragon grass, dirt and stone (2/5, 1/4, 3/4) fall in gaps of the
    // client's terrain tables, 100 to wear; giantlands stone (3/17) takes 600. They stand at
    // local (6 to 10, 20, 6) of each made-up column.
    let cells = [(3, 6), (2, 5), (1, 4), (3, 4), (3, 17)].map(|(kind, data)| Cell {
        kind,
        data,
        light: 0,
    });
    let extra: Vec<_> = (6..)
        .zip(cells)
        .map(|(x, cell)| ([x, 20, 6], cell))
        .collect();
    let mut t = harness_of(terrain_with(&extra), content());
    let (alice, _) = alice_and_bob(&mut t);
    let now = Instant::now();
    let at = |i| BlockPos::new(38 + i, 20, 38);
    // One hit of the tool's 100 does 100 to each gap and wears it out.
    let gaps = [at(0), at(1), at(2), at(3)];
    let hits = t
        .registry
        .hit_blocks(SessionId(1), &gaps, TOOL, now)
        .unwrap();
    assert_eq!(hits.events, damaged(&gaps.map(|pos| (pos, 100)), alice));
    assert_eq!(hits.worn_out, gaps);
    // The giantlands stone goes at the sixth.
    for hit in 1..=6 {
        let hits = t
            .registry
            .hit_blocks(SessionId(1), &[at(4)], TOOL, now)
            .unwrap();
        assert_eq!(hits.worn_out.is_empty(), hit < 6, "hit {hit}");
    }
}

/// A hub of the made-up columns with dirt at heights 19 and 20 but for their plaza cells, and
/// a bedrock cell (kind 15, hardness 900) beside each. The made-up item `abilities/zq/cast`
/// has a self-cast that spawns at its player an explosion of a sphere of 2.5, power 500, 350
/// at its centre.
fn blast_harness() -> Harness {
    let cell = |kind| Cell {
        kind,
        data: 1,
        light: 0,
    };
    let mut cells = vec![([0, 20, 3], cell(15))];
    let ground = (0..16).flat_map(|x| (0..16).flat_map(move |z| [19, 20].map(|y| [x, y, z])));
    cells.extend(
        ground
            .filter(|at| *at != [1, 20, 1])
            .map(|at| (at, cell(1))),
    );
    let hit = DamageInfo {
        power: Some(500),
        block_damage: 350,
        ..DamageInfo::DEFAULT
    };
    let blast = Prefab {
        path: prefab_key("abilities/zq/blast"),
        components: vec![0x2E, 0xB2],
        explosion: Some(Box::new(Explosion {
            hit: DamageParameters {
                hit,
                on_hit: String::new(),
                second_effect: String::new(),
            },
            shape: Some(MeleeShape::Sphere { radius: 2.5 }),
            offset: [0.0; 3],
            max_targets: 100,
            removes: true,
        })),
        ..Prefab::default()
    };
    let spawn = SpawnPrefabs {
        spawn_type: 0,
        rank: 0,
        place: "Basic".into(),
        random: None,
        ring: None,
        prefabs: vec![blast.path.clone()],
        stats: Vec::new(),
        field_14: Vec::new(),
        flags: [true, true, false, false, false, false],
        ..SpawnPrefabs::default()
    };
    let base = EffectBase {
        world_check: true,
        duration: f32::MIN,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let spawner = Prefab {
        path: prefab_key("abilities/zq/spawner"),
        components: vec![0x11A],
        effect: Some(Effect {
            component: 0x11A,
            base,
            detail: EffectDetail::Spawn(spawn),
        }),
        ..Prefab::default()
    };
    let cast = SelfCast {
        state: String::new(),
        effects: vec![spawner.path.clone()],
        cooldown: 0.0,
        cooldown_vfx: String::new(),
        cooldown_sound: String::new(),
        cost: 0,
        field_8: true,
        deferred: false,
        consumes: false,
        field_11: false,
        weapon_check: false,
        field_16: false,
        toggle: false,
        toggle_wait: 0.0,
        field_19: f64::MIN,
        field_20: false,
        charges: 1,
    };
    let cast = AbilityUse {
        path: prefab_key("abilities/zq/cast"),
        components: vec![SELF_CAST_USE],
        kind: UseKind::SelfCast(cast),
        ..AbilityUse::default()
    };
    let prefabs = Prefabs::from_prefabs([blast, spawner]);
    let content = Arc::unwrap_or_clone(content())
        .with_abilities(AbilityUses::from_uses([cast]).with_readiness(&prefabs))
        .with_prefabs(prefabs);
    harness_of(terrain_with(&cells), Arc::new(content))
}

#[test]
fn explosion_wear_uses_exe_falloff() {
    let mut t = blast_harness();
    let (alice, _) = alice_and_bob(&mut t);
    // Alice on the dirt beside the plaza cell of the column (48, 48).
    const AT: [f32; 3] = [49.5, 21.0, 50.5];
    const PLAZA: BlockPos = BlockPos::new(49, 20, 49);
    const BEDROCK: BlockPos = BlockPos::new(48, 20, 51);
    // 1.5 below the centre: 139 in f32, where the real numbers give 140.
    const BOUNDARY: BlockPos = BlockPos::new(49, 19, 50);
    const TRACKED: BlockPos = BlockPos::new(47, 20, 50);
    let at = Position::new(AT[0], AT[1], AT[2]);
    t.registry
        .move_player(SessionId(1), at, Rotation::default(), [0.0; 3])
        .unwrap();
    let now = Instant::now();
    // Two cells tracked, 140 and 50 left of their 150, then the wear table full of stone.
    let stones = (0..18)
        .flat_map(|y| (32..64).flat_map(move |x| (32..64).map(move |z| BlockPos::new(x, y, z))));
    let kept = tuning().wear.max_worn_blocks;
    let full: Vec<BlockPos> = [TRACKED].into_iter().chain(stones).take(kept - 1).collect();
    let light = BlockTool { damage: 10, ..TOOL };
    for (cells, tool) in [(&[BOUNDARY][..], light), (&full, TOOL)] {
        t.registry
            .hit_blocks(SessionId(1), cells, tool, now)
            .unwrap();
    }
    let begin = AbilityInput::Begin {
        item: 9_011,
        counter: 1,
        path: "abilities/zq/cast".into(),
        hit: ShotHit::Full,
    };
    t.registry.ability_input(SessionId(1), begin, now);
    let blast = t.registry.tick(now + TICK);
    // (1 - (1/R) * d) * f31 in f32, truncated (`FUN_1407d9720`), walked y, x, z over the ground's
    // cells but the two the gates refuse. Each is capped at what it has left, to every player.
    // The worn out, tracked or not, go to Alice alone. 280 and 193 take a fresh cell's 150, 61
    // the tracked one's 50, and the boundary's 139 leaves 1.
    let falloff = |pos: BlockPos| {
        let cell = [pos.x, pos.y, pos.z];
        let [dx, dy, dz] = [0, 1, 2].map(|i| cell[i] as f32 + 0.5 - AT[i]);
        ((1.0 - (1.0 / 2.5f32) * (dz * dz + dy * dy + dx * dx).sqrt()) * 350.0) as u32
    };
    let left = |pos| match pos {
        BOUNDARY => 140,
        TRACKED => 50,
        _ => 150,
    };
    let reached = (17..=20)
        .flat_map(|y| (46..=52).flat_map(move |x| (47..=53).map(move |z| BlockPos::new(x, y, z))))
        .filter(|&pos| falloff(pos) > 0 && pos != PLAZA && pos != BEDROCK);
    let mut expected = Vec::new();
    for pos in reached {
        let (damage, amount) = (falloff(pos), falloff(pos).min(left(pos)));
        let damaged = WorldEvent::BlockDamaged {
            pos,
            amount,
            power: 500,
            hitter: alice,
        };
        expected.extend([1, 2].map(|session| Outgoing::new(SessionId(session), damaged.clone())));
        if damage >= left(pos) {
            let tool = BlockTool {
                power: 500,
                damage,
                damage_type: -1,
            };
            let worn = WorldEvent::BlockWornOut { pos, tool };
            expected.push(Outgoing::new(SessionId(1), worn));
        }
    }
    assert_eq!((falloff(BOUNDARY), expected.len()), (139, 2 * 28 + 5));
    assert_eq!(blast, expected);
    assert_eq!(t.hub().block_wear(BOUNDARY), 149);
    assert_eq!([PLAZA, BEDROCK].map(|pos| t.hub().block_wear(pos)), [0, 0]);

    // A chain a mob roots wears nothing, protection off: a firefly whose shot is the same blast
    // fires it over the dirt beside Alice within 2 s.
    t.registry
        .set_protection(&mut t.store, server(), t.hub, false, None)
        .unwrap();
    let bullet = "abilities/zq/blast";
    let shot = Ranged {
        bullet: bullet.into(),
        ..firefly_attack()
    };
    let firefly = mob("firefly", 100.0).with_attack(MobAttack::Ranged(shot));
    t.registry
        .spawn_mobs(SessionId(1), firefly, 1, now + TICK)
        .unwrap();
    let later: Vec<Outgoing> = (2..=50)
        .flat_map(|k| t.registry.tick(now + TICK * k))
        .collect();
    let fired = later.iter().any(|out| match &out.event {
        WorldEvent::BulletFired { prefab, .. } => prefab == bullet,
        _ => false,
    });
    let wears = later.iter().any(|out| {
        matches!(
            out.event,
            WorldEvent::BlockDamaged { .. } | WorldEvent::BlockWornOut { .. }
        )
    });
    assert!(fired && !wears, "{later:?}");
}

#[test]
fn kept_block_stays_worn() {
    let mut t = harness();
    let (alice, _) = alice_and_bob(&mut t);
    let hub = t.hub;
    let now = Instant::now();
    t.registry
        .hit_blocks(SessionId(1), &[STONE], TOOL, now)
        .unwrap();
    // An admin protects the stone: the block tool's break is refused as an edit is, the block
    // keeps its wear and nobody is told of a hit.
    let bounds = Aabb::from_corners([30, 0, 30], [40, 30, 40]);
    t.registry
        .admin_protect(&mut t.store, admin(), hub, bounds, Some("kept"))
        .unwrap();
    let refused = t
        .registry
        .break_block(SessionId(1), STONE, TOOL, Instant::now());
    assert!(
        matches!(refused, Err(WorldError::EditRejected(_))),
        "{refused:?}"
    );
    assert_eq!(t.hub().block_wear(STONE), 100);
    // The protected area does not stop the hits: the client's gates do, and the world's
    // protected areas are no gate of the client's.
    let hits = t
        .registry
        .hit_blocks(SessionId(1), &[STONE], TOOL, now)
        .unwrap();
    assert_eq!(hits.events, damaged(&[(STONE, 100)], alice));
    // A tool that does nothing hits nothing.
    let none = BlockTool { damage: 0, ..TOOL };
    let hits = t
        .registry
        .hit_blocks(SessionId(1), &[DEEPER], none, now)
        .unwrap();
    assert_eq!(hits, ToolHits::default());
    for result in [
        t.registry
            .hit_blocks(SessionId(9), &[STONE], TOOL, now)
            .map(|_| ()),
        t.registry
            .hit_objects(SessionId(9), &[STONE], TOOL, true, now)
            .map(|_| ()),
        t.registry
            .break_block(SessionId(9), STONE, TOOL, Instant::now())
            .map(|_| ()),
    ] {
        assert!(matches!(
            result,
            Err(WorldError::UnknownSession(SessionId(9)))
        ));
    }
}

#[test]
fn placed_objects_wear_for_owner() {
    let mut t = harness();
    let (alice, bob) = alice_and_bob(&mut t);
    let now = Instant::now();
    // Alice's station on the ground of the column (32, 48), beside a stone she may hit.
    let cell = BlockPos::new(40, 21, 52);
    let stone = BlockPos::new(41, 20, 52);
    t.registry
        .place_object(
            &mut t.store,
            SessionId(1),
            "placeable/crafting/forge_interactive",
            cell,
            0,
        )
        .unwrap();
    // Bob may not take it: his hit leaves it. An admin may.
    let hits = t
        .registry
        .hit_objects(SessionId(2), &[cell], TOOL, false, now)
        .unwrap();
    assert_eq!(hits, ToolHits::default());
    let hits = t
        .registry
        .hit_objects(SessionId(2), &[cell], TOOL, true, now)
        .unwrap();
    assert_eq!(hits.events, damaged(&[(cell, 100)], bob));
    assert!(hits.worn_out.is_empty());
    // A hit on both cells: the blocks' part leaves the object's cell to the objects' part, which
    // leaves the stone, and the object wears out at its maximum.
    let both = [cell, stone];
    let blocks = t
        .registry
        .hit_blocks(SessionId(1), &both, TOOL, now)
        .unwrap();
    assert_eq!(blocks.events, damaged(&[(stone, 100)], alice));
    let objects = t
        .registry
        .hit_objects(SessionId(1), &both, TOOL, false, now)
        .unwrap();
    assert_eq!(objects.events, damaged(&[(cell, 100)], alice));
    assert_eq!(objects.worn_out, [cell]);
    assert_eq!(t.hub().block_wear(cell), tuning().wear.object_max_health);
    // Still standing, it is worn out still, though a hit does nothing more.
    let hits = t
        .registry
        .hit_objects(SessionId(1), &[cell], TOOL, false, now)
        .unwrap();
    assert!(hits.events.is_empty());
    assert_eq!(hits.worn_out, [cell]);
}

/// Common ore at the ground's top of the column (32, 32), local (6, 20, 6) of each made-up column.
const ORE: BlockPos = BlockPos::new(38, 20, 38);

/// The common ore's item, as the install names it.
const ORE_ITEM: &str = "item/crafting/ore_common";

#[test]
fn broken_ore_goes_to_breaker() {
    // The resource block, kind 27, with the common ore's model, value 0.
    let ore = Cell {
        kind: 27,
        data: 0,
        light: 0,
    };
    let items = ItemCatalog::from_items(vec![ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(ORE_ITEM)
    }]);
    let content = Arc::new(Arc::unwrap_or_clone(content()).with_items(items));
    let mut t = harness_of(terrain_with(&[([6, 20, 6], ore)]), content);
    let (alice, _) = alice_and_bob(&mut t);
    assert_eq!(t.hub().cell_at(ORE, false), Some(ore));
    let gone = t
        .registry
        .break_block(SessionId(1), ORE, TOOL, Instant::now())
        .unwrap();
    let air = BlockChange {
        pos: ORE,
        block: Block::Air,
    };
    assert_eq!(gone.change, Some(air));
    // Alice holds the ore and is told of it; Bob is told of the block's change.
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(ORE_ITEM), 1);
    let told = to(&gone.events, 1);
    assert!(
        told.iter().any(|event| matches!(
            event,
            WorldEvent::InventoryChanged { player, .. } if *player == alice
        )),
        "{told:?}"
    );
    assert!(to(&gone.events, 2).contains(&WorldEvent::BlocksChanged(vec![air])));
    // It falls as a cube at the block's centre that flies to Alice, which both see, Bob after the
    // block's change (Alice learns of the change from the return value).
    let falls = |event: &WorldEvent| {
        matches!(event, WorldEvent::LootCollected(cube)
            if cube.owner == alice && cube.prefab == ORE_ITEM && cube.count == 1
                && cube.at == Position::new(38.5, 20.5, 38.5))
    };
    assert!(to(&gone.events, 1).iter().any(falls));
    let seen = to(&gone.events, 2);
    let changed = seen
        .iter()
        .position(|event| matches!(event, WorldEvent::BlocksChanged(_)));
    let cube = seen.iter().position(falls);
    assert!(changed.is_some() && changed < cube, "{seen:?}");
    // Stone's block item is no item of this catalog: nothing reaches the inventory.
    let stone = t
        .registry
        .break_block(SessionId(1), STONE, TOOL, Instant::now())
        .unwrap();
    assert!(stone.change.is_some());
    assert_eq!(
        t.registry
            .inventory(SessionId(1))
            .unwrap()
            .count_of(ORE_ITEM),
        1
    );
    assert!(stone.events.iter().all(|out| !matches!(
        out.event,
        WorldEvent::InventoryChanged { .. } | WorldEvent::LootCollected(_)
    )));
}

/// The recipe ore (value 5) gives the Glowing Block Recipe as an item (the one cell
/// mined in the Cursed Skylands; data/loot.yaml
/// `ore_items`).
#[test]
fn recipe_ore_gives_glowing_recipe() {
    const RECIPE: &str = "item/unlocker/recipe_block_glow";
    let ore = Cell {
        kind: 27,
        data: 5,
        light: 0,
    };
    // It went to the adventure bag (0x196 slot 46).
    let items = ItemCatalog::from_items(vec![ItemDef {
        category: "Adventure".into(),
        stackable: true,
        ..ItemDef::new(RECIPE)
    }]);
    let content = Arc::new(Arc::unwrap_or_clone(content()).with_items(items));
    let mut t = harness_of(terrain_with(&[([6, 20, 6], ore)]), content);
    alice_and_bob(&mut t);
    let gone = t
        .registry
        .break_block(SessionId(1), ORE, TOOL, Instant::now())
        .unwrap();
    assert!(gone.change.is_some());
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(RECIPE), 1);
}

/// A barricade and a cell with bit 30 stay when a client confirms them broken, and a framework that
/// meets either is refused whole. One over water is built.
#[test]
fn unminable_blocks_stay() {
    let cell = |kind, data| Cell {
        kind,
        data,
        light: 0,
    };
    let kept = [cell(157, 0), cell(3, PROTECTED_CELL_BIT | 2)];
    let water = BlockPos::new(40, 20, 38);
    let extra = [
        ([6, 20, 6], kept[0]),
        ([7, 20, 6], kept[1]),
        ([8, 20, 6], cell(65, 0)),
    ];
    let mut t = harness_of(terrain_with(&extra), drop_content());
    let alice = t.account("Alice");
    let bag = Inventory::new().with(Container::new(ContainerKind::Build, 3));
    let seed = PlayerSeed::new(alice).with_inventory(bag);
    t.registry
        .join_hub(&mut t.store, SessionId(1), seed)
        .unwrap();
    let held = [ItemStack::new(BLUE_ITEM, 2)];
    t.registry
        .grant_items(&mut t.store, alice, &held, &[])
        .unwrap();
    let block = Block::Palette(t.registry.content().blocks.item_block(BLUE_ITEM).unwrap());
    let build = |t: &mut Harness, met| {
        let cells = [met, AIR].map(|pos| BlockChange { pos, block });
        let built = t
            .registry
            .build_framework(SessionId(1), met, BLUE_ITEM, &cells);
        built.map(|(_, placed)| placed)
    };
    let stays = |refused: WorldError| {
        matches!(refused, WorldError::EditRejected(EditRejection { reason, .. })
            if reason == RejectReason::Unbreakable)
    };
    for (x, kept) in (38..).zip(kept) {
        let pos = BlockPos::new(x, 20, 38);
        let gone = t
            .registry
            .break_block(SessionId(1), pos, TOOL, Instant::now());
        assert!(stays(gone.unwrap_err()), "{pos}");
        assert!(stays(build(&mut t, pos).unwrap_err()), "{pos}");
        assert_eq!(t.hub().cell_at(pos, false), Some(kept));
    }
    assert_eq!(t.hub().edit_count(), 0);
    assert_eq!(build(&mut t, water).unwrap(), [AIR, water]);
}

#[test]
fn ore_ignores_basic_attack() {
    // Formicite, the resource block of value 1: hardness 200, 80 to wear.
    let ore = Cell {
        kind: 27,
        data: 1,
        light: 0,
    };
    let mut t = harness_of(terrain_with(&[([6, 20, 6], ore)]), content());
    let (alice, _) = alice_and_bob(&mut t);
    let now = Instant::now();
    // A basic attack (power 100) is softer than any ore: nothing.
    let basic = BlockTool {
        power: 100,
        damage: 12,
        damage_type: 0,
    };
    let hits = t
        .registry
        .hit_blocks(SessionId(1), &[ORE], basic, now)
        .unwrap();
    assert_eq!(hits, ToolHits::default());
    // The knight's smash (power 200, 10 a hit) wears it out in eight hits, as the client
    // predicts, where stone's 600 would have taken sixty.
    let smash = BlockTool {
        power: 200,
        damage: 10,
        damage_type: 0,
    };
    for hit in 1..=8 {
        let hits = t
            .registry
            .hit_blocks(SessionId(1), &[ORE], smash, now)
            .unwrap();
        assert_eq!(hits.worn_out.is_empty(), hit < 8, "hit {hit}");
    }
    assert_eq!(t.hub().block_wear(ORE), 80);
    // The block tool's confirm of a fresh Shapestone (value 0) sends the 35 it has as the last
    // hit, no more than the client predicted.
    let mut t = harness_of(
        terrain_with(&[([6, 20, 6], Cell { data: 0, ..ore })]),
        content(),
    );
    alice_and_bob(&mut t);
    let gone = t
        .registry
        .break_block(SessionId(1), ORE, TOOL, Instant::now())
        .unwrap();
    assert_eq!(
        gone.events
            .iter()
            .filter_map(|out| match out.event {
                WorldEvent::BlockDamaged { amount, hitter, .. } if out.to == SessionId(1) =>
                    Some((amount, hitter)),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [(35, alice)]
    );
}

/// A palette colour block.
const BLUE_ITEM: &str = "placeable/block/color/blue_01";

/// The content of [`broken_block_fills_build_bag`]: a
/// palette of [`BLUE_ITEM`], the primal blocks in the install's colours (their item
/// prefabs' materials), and their items and the common ore's, each named by its path.
fn drop_content() -> Arc<WorldContent> {
    let colour = |value| PlacementMaterial {
        block_type: 24,
        flags: 0,
        value,
    };
    let own = [
        0x9B_2727, 0xFF_9419, 0xF3_D302, 0x00_8000, 0x2F_48B8, 0x4A_307E, 0x88_8888,
    ];
    let primals = Primal::ALL
        .iter()
        .zip(own)
        .map(|(primal, value)| PlaceableItem {
            path: primal.item().into(),
            material: colour(value),
            places: None,
            record: Vec::new(),
        });
    let blocks = BlockCatalog::from_keys([BlockKey::with_material(BLUE_ITEM, colour(0x1638))])
        .unwrap()
        .with_items(&PlaceableItems {
            items: primals.collect(),
        })
        .unwrap();
    let blocks_bag = Primal::ALL.iter().map(|primal| (primal.item(), "Blocks"));
    let all = blocks_bag.chain([(BLUE_ITEM, "Blocks"), (ORE_ITEM, "Crafting")]);
    let items = all.map(|(path, category)| ItemDef {
        category: category.into(),
        stackable: true,
        name_key: path.into(),
        ..ItemDef::new(path)
    });
    let classes = content().classes.clone();
    Arc::new(
        WorldContent::new(blocks, classes).with_items(ItemCatalog::from_items(items.collect())),
    )
}

#[test]
fn broken_block_fills_build_bag() {
    // At local (6 to 13, 20, 6) of each made-up column: highlands grass, glass and a colour block
    // with the no-item bit, and a sprout. Then voxels of hue 80 degrees and 20 degrees (an RGB match would give
    // yellow and orange), a common ore and a voxel of Primal Blue's hue. Twelve grass sit at
    // local (2 to 13, 20, 10).
    let cell = |kind, data| Cell {
        kind,
        data,
        light: 0,
    };
    let cells = [
        cell(2, 0),
        cell(18, NO_ITEM_CELL_BIT),
        cell(62, 0),
        cell(21, NO_ITEM_CELL_BIT | 0x5C_5C5A),
        cell(21, 0xAA_FF00),
        cell(21, 0xFF_5500),
        cell(27, 0),
        cell(21, 0x2F_48B8),
    ];
    let mut extra: Vec<_> = (6..).zip(cells).map(|(x, c)| ([x, 20, 6], c)).collect();
    extra.extend((2..14).map(|x| ([x, 20, 10], cell(2, 0))));
    let mut t = harness_of(terrain_with(&extra), drop_content());
    // Alice, entity 1 and so the columns' owner, with a build bag of three slots.
    let alice = t.account("Alice");
    let bag = Inventory::new().with(Container::new(ContainerKind::Build, 3));
    let seed = PlayerSeed::new(alice).with_inventory(bag);
    t.registry
        .join_hub(&mut t.store, SessionId(1), seed)
        .unwrap();
    let now = Instant::now();
    let at = |x| BlockPos::new(38 + x, 20, 38);
    let held = |t: &Harness, item: &str| t.registry.inventory(SessionId(1)).unwrap().count_of(item);
    // What a break told Alice: inventory changes and cubes.
    let told = |events: &[Outgoing]| {
        let told = to(events, 1);
        let changes = told
            .iter()
            .filter(|event| matches!(event, WorldEvent::InventoryChanged { .. }))
            .count();
        let cubes = told.iter().filter_map(|event| match event {
            WorldEvent::LootCollected(cube) | WorldEvent::LootSpawned(cube) => {
                Some(cube.prefab.clone())
            }
            _ => None,
        });
        (changes, cubes.collect::<Vec<_>>())
    };
    let take = |t: &mut Harness, pos| {
        let gone = t
            .registry
            .break_block(SessionId(1), pos, TOOL, now)
            .unwrap();
        assert!(gone.change.is_some(), "{pos:?}");
        told(&gone.events)
    };
    let green = Primal::Green.item();
    // The grass gives Primal Green, by its variant; a colour block Alice placed gives itself.
    assert_eq!(take(&mut t, at(0)), (1, vec![]));
    assert_eq!(held(&t, green), 1);
    let placed = BlockPos::new(44, 21, 44);
    let blue = Block::Palette(t.registry.content().blocks.item_block(BLUE_ITEM).unwrap());
    t.registry.edit_block(SessionId(1), placed, blue).unwrap();
    assert_eq!(take(&mut t, placed), (1, vec![]));
    assert_eq!(held(&t, BLUE_ITEM), 1);
    // The bit and the sprout give nothing.
    for x in 1..=3 {
        assert_eq!(take(&mut t, at(x)), (0, vec![]), "{x}");
    }
    // The voxels by their hue in Lab.
    assert_eq!(take(&mut t, at(4)), (1, vec![]));
    assert_eq!(take(&mut t, at(5)), (1, vec![]));
    assert_eq!((held(&t, green), held(&t, Primal::Red.item())), (2, 1));
    // The ore still falls as its cube.
    assert_eq!(take(&mut t, at(6)), (1, vec![ORE_ITEM.to_owned()]));
    // Twelve grass broken together change the build bag once.
    let row: Vec<_> = (34..46).map(|x| (BlockPos::new(x, 20, 42), TOOL)).collect();
    let broken = t.registry.break_blocks(SessionId(1), &row, now).unwrap();
    assert!(
        broken
            .taken
            .iter()
            .all(|taken| taken.as_ref().is_ok_and(|a| a.change.is_some()))
    );
    assert_eq!(told(&broken.events), (1, vec![]));
    assert_eq!(held(&t, green), 14);
    // The bag is full: Primal Blue finds no room and is lost, with no cube.
    assert_eq!(take(&mut t, at(7)), (0, vec![]));
    assert_eq!(held(&t, Primal::Blue.item()), 0);
    // One notice at the hub's cadence, in name key order, the blocks flagged for the build bag,
    // the ore not.
    let noticed: Vec<_> = t
        .registry
        .tick(now + tuning().loot.notice_every)
        .into_iter()
        .filter_map(|out| match out.event {
            WorldEvent::LootNoticed { items } if out.to == SessionId(1) => Some(items),
            _ => None,
        })
        .collect();
    let entry = |item: &str, count, block| (item.to_owned(), count, block);
    assert_eq!(
        noticed,
        [vec![
            entry(ORE_ITEM, 1, false),
            entry(BLUE_ITEM, 1, true),
            entry(green, 14, true),
            entry(Primal::Red.item(), 1, true),
        ]]
    );
}
