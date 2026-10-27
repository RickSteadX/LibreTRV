//! The block tool's hits as the registry decides them (docs/refactor.md step 5.4): the client's
//! gates, the maximum health of a block's kind, what a hit wears out, a placed object's wear for
//! its owner or an admin, and the last hit of a block taken away. troved turns these events into
//! messages; the tests read the events. The columns are the made-up ones of `columns.rs`: stone up
//! to height 20, of variant 2 (600 to wear, mining.md section 2.1), with a plaza cell of kind 23
//! and wire bit 30 at local (1, 20, 1) of each, every column owned by entity 1.

use std::sync::Arc;
use std::time::Instant;

use trove_content::kiwi::Cell;
use trove_content::tables::{ItemCatalog, ItemDef};

use trove_store::{Aabb, Store, WorldKind};
use trove_world::wear::{BlockTool, OBJECT_MAX_HEALTH, REGROW_AFTER};
use trove_world::{
    Block, BlockChange, BlockPos, EntityId, Outgoing, Position, SessionId, ToolHits, WorldError,
    WorldEvent, WorldFactory, WorldSpec,
};

use crate::columns::{terrain, terrain_with};
use crate::common::*;

/// The block tool as troved has it at its base stats: power 300, 100 a hit.
const TOOL: BlockTool = BlockTool {
    power: 300,
    damage: 100,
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
    terrain: trove_world::ColumnTerrain,
    content: Arc<trove_world::WorldContent>,
) -> Harness {
    let flat = flat_worlds(&content.blocks);
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Hub {
            setup.generator = Box::new(terrain.clone());
        }
        Ok(setup)
    });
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
fn the_tool_hits_what_the_clients_gates_let_it_and_wears_it_out_at_its_kinds_maximum() {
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
    // The stone the client confirms broken goes with the rest of its health, 400 of 600, as one
    // last hit to every player before the change.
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
    let regrown = t.registry.tick(now + REGROW_AFTER);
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
fn a_block_the_world_keeps_stays_worn_and_a_player_in_no_world_hits_nothing() {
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
fn placed_objects_wear_for_their_owner_or_an_admin_and_wear_out() {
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
    assert_eq!(t.hub().block_wear(cell), OBJECT_MAX_HEALTH);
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
fn ore_broken_gives_its_item_to_who_broke_it() {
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

#[test]
fn an_ore_wears_out_at_its_model_s_maximum_and_a_basic_attack_does_not_touch_it() {
    // Formicite, the resource block of value 1: hardness 200, 80 to wear (mining.md section 2.1).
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
