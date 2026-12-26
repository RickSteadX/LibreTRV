//! Building through the world host (crate::world::build): a dragged line of blocks, its cells'
//! rotation word, and the blocks a press rewrites (libretrv-world's presses).

use super::*;
use libretrv_content::tables::{
    ItemCatalog, ItemDef, PlaceableItem, PlaceableItems, PlacementMaterial,
};
use libretrv_world::ItemStack;

const BLUE: &str = "placeable/block/color/blue_01";
/// The install's C note: kind 90, value 60 (its colour block's colour made up).
const NOTE: &str = "placeable/block/music/note_c";

/// A made-up colour block the client places only where a plot takes it (rule 0x01).
const PLOTTED: &str = "placeable/block/color/red_01";

/// A made-up framework item and the blueprint it builds.
const FRAMEWORK: &str = "placeable/frameworks/test_arch";
const FRAMEWORK_BLUEPRINT: &str = "frameworks/FW_test_arch.blueprint";

/// A world whose bag items are two colour blocks, one with placement rule 0x01, the C note and a
/// framework.
fn building() -> Fixture {
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let placeable = |path: &str, block_type, value| PlaceableItem {
        path: path.into(),
        material: PlacementMaterial {
            block_type,
            flags: 0,
            value,
        },
        places: None,
        record: Vec::new(),
    };
    let items = PlaceableItems {
        items: vec![
            placeable(BLUE, 24, 0x1638),
            placeable(PLOTTED, 24, 0x2C16),
            placeable(NOTE, 90, 0x3C),
        ],
    };
    content.blocks = std::mem::take(&mut content.blocks)
        .with_items(&items)
        .unwrap();
    let def = |path: &str| ItemDef {
        category: "Blocks".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let plotted = ItemDef {
        placement_rules: libretrv_world::placement_rules::PLOT_ONLY,
        ..def(PLOTTED)
    };
    let framework = ItemDef {
        framework: Some(FRAMEWORK_BLUEPRINT.into()),
        ..def(FRAMEWORK)
    };
    content.items = ItemCatalog::from_items(vec![def(BLUE), plotted, def(NOTE), framework]).into();
    Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content))
}

fn grant(f: &mut Fixture, account: AccountId, item: &str, count: u32) {
    let items = [ItemStack::new(item, count)];
    let granted = f.host.grant_items(
        &mut f.store,
        Actor::server(),
        "inventory.grant",
        account,
        &items,
        "test",
    );
    granted.unwrap();
}

fn held(f: &Fixture, item: &str) -> u64 {
    f.host
        .registry
        .inventory(SessionId(1))
        .unwrap()
        .count_of(item)
}

fn drag(from: [i32; 3], to: [i32; 3], tool: u32) -> BuildRequest {
    BuildRequest::Place {
        pos: from,
        item: bytes::Bytes::from_static(BLUE.as_bytes()),
        to: Some(to),
        tool,
    }
}

/// A drag of seven cells with five blocks in the bag is refused whole, and the editor gets the
/// line back as air. With twenty it places all seven in a line, each with the same rotation word,
/// for both players.
#[test]
fn drag_places_turned_line() {
    let mut f = building();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    grant(&mut f, alice, BLUE, 5);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();
    let (from, to) = ([100, 85, 64], [106, 85, 64]);
    let tool = crate::world::build::tool_bits(2, 3);

    f.host
        .build(&mut f.store, SessionId(1), drag(from, to, tool), now);
    let back = changed(&mut f, 1);
    assert_eq!(back.len(), 7, "the whole line back");
    assert!(back.iter().all(|(_, cell)| cell.kind == 0));
    assert!(changed(&mut f, 2).is_empty());
    assert_eq!(held(&f, BLUE), 5);

    grant(&mut f, alice, BLUE, 15);
    f.host
        .build(&mut f.store, SessionId(1), drag(from, to, tool), now);
    assert_eq!(held(&f, BLUE), 13);
    let word = 0x1638 | 0x1A00_0000;
    for session in [1, 2] {
        let mut cells = changed(&mut f, session);
        cells.sort_by_key(|(pos, _)| *pos);
        cells.dedup_by_key(|(pos, _)| *pos);
        let line: Vec<[i32; 3]> = cells.iter().map(|(pos, _)| *pos).collect();
        assert_eq!(line, (100..=106).map(|x| [x, 85, 64]).collect::<Vec<_>>());
        assert!(
            cells
                .iter()
                .all(|(_, cell)| (cell.kind, cell.data) == (24, word)),
            "{session}: {cells:?}"
        );
    }
    // The world shows the word where it holds the block: a newcomer's column carries it too.
    let shown = f.host.registry.instance(f.hub).unwrap();
    let cell = shown.cell_at(BlockPos::new(103, 85, 64), false).unwrap();
    assert_eq!(cell.data, word);

    // The note, placed unturned, is pressed: its next pitches (60, 61, 53), its bits 24-26 at 1,
    // for both.
    grant(&mut f, alice, NOTE, 1);
    let note = [104, 85, 66];
    let place = BuildRequest::Place {
        pos: note,
        item: bytes::Bytes::from_static(NOTE.as_bytes()),
        to: None,
        tool: 0,
    };
    f.host.build(&mut f.store, SessionId(1), place, now);
    assert_eq!(changed(&mut f, 2)[0].1.data, 0x3C);
    changed(&mut f, 1);
    let cell = BlockPos::new(note[0], note[1], note[2]);
    for pitch in [61, 53] {
        f.host.use_station(SessionId(1), cell);
        for session in [1, 2] {
            let cells = changed(&mut f, session);
            let shown = cells.iter().map(|(pos, cell)| (*pos, cell.kind, cell.data));
            assert_eq!(shown.collect::<Vec<_>>(), [(note, 90, 0x0100_0000 | pitch)]);
        }
    }

    // A stamp over the note, taken back: the note as it was pressed.
    let blue = f.host.registry.content().blocks.item_block(BLUE).unwrap();
    let over = libretrv_world::BlockChange {
        pos: cell,
        block: Block::Palette(blue),
    };
    let (server, hub) = (Actor::server(), f.hub);
    let stamp = (f.host.registry).admin_stamp(&mut f.store, server, hub, &[over], None);
    let stamped = stamp.unwrap().previous;
    let server = Actor::server();
    (f.host.registry)
        .admin_unstamp(&mut f.store, server, hub, &stamped, None)
        .unwrap();
    let back = f.host.registry.instance(hub).unwrap().cell_at(cell, false);
    assert_eq!(back.unwrap().data, 0x0100_0000 | 53);

    // Rule 0x01 off any cornerstone, in the hub: the cell back to the placer alone, the block
    // kept.
    grant(&mut f, alice, PLOTTED, 1);
    let place = BuildRequest::Place {
        pos: [100, 85, 68],
        item: bytes::Bytes::from_static(PLOTTED.as_bytes()),
        to: None,
        tool: 0,
    };
    f.host.build(&mut f.store, SessionId(1), place, now);
    assert_eq!(changed(&mut f, 1)[0].1.kind, 0);
    assert!(changed(&mut f, 2).is_empty());
    assert_eq!(held(&f, PLOTTED), 1);
}

/// A framework builds its blueprint's blocks at once with its origin on the cell placed, for
/// everyone, in place of a block it meets, and takes its item. With none left the next is refused,
/// and the placer alone gets the cell back.
#[test]
fn framework_builds_blueprint() {
    use libretrv_content::blueprint::{Blueprint, Colour, Voxel};

    let mut f = building();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    grant(&mut f, alice, FRAMEWORK, 1);
    grant(&mut f, alice, NOTE, 1);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let note = BuildRequest::Place {
        pos: [101, 85, 64],
        item: bytes::Bytes::from_static(NOTE.as_bytes()),
        to: None,
        tool: 0,
    };
    f.host
        .build(&mut f.store, SessionId(1), note, Instant::now());
    assert_eq!(changed(&mut f, 2).len(), 1);
    changed(&mut f, 1);
    // Three of the blue block's colour: two along x and one above the origin.
    let voxel = |pos| Voxel {
        pos,
        block_type: 24,
        colour: Colour {
            r: 0x00,
            g: 0x16,
            b: 0x38,
        },
        flags: 0,
    };
    let blueprint = Blueprint {
        version: 5,
        origin: Some([0, 0, 0]),
        bounds: None,
        voxels: vec![voxel([0, 0, 0]), voxel([1, 0, 0]), voxel([0, 1, 0])],
        entities: Vec::new(),
    };
    let loaded = crate::world::stamp::Loaded(Arc::new(blueprint));
    let request = |blueprint| BuildRequest::Framework {
        pos: [100, 85, 64],
        item: bytes::Bytes::from_static(FRAMEWORK.as_bytes()),
        rotation: 0,
        name: "FW_test_arch".into(),
        blueprint,
    };
    let now = Instant::now();

    f.host.build(
        &mut f.store,
        SessionId(1),
        request(Some(loaded.clone())),
        now,
    );
    for session in [1, 2] {
        let mut cells = changed(&mut f, session);
        cells.sort_by_key(|(pos, _)| *pos);
        let shown: Vec<_> = cells.iter().map(|(pos, cell)| (*pos, cell.kind)).collect();
        assert_eq!(
            shown,
            [
                ([100, 85, 64], 24),
                ([100, 86, 64], 24),
                ([101, 85, 64], 24)
            ]
        );
    }
    assert_eq!(held(&f, FRAMEWORK), 0);

    f.host
        .build(&mut f.store, SessionId(1), request(Some(loaded)), now);
    assert_eq!(changed(&mut f, 1).len(), 1);
    assert!(changed(&mut f, 2).is_empty());
}
