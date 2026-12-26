use super::*;
use crate::varint::{write_uleb, zigzag32};

/// A v3 blueprint file: (cell, type, [b, g, r, w]).
fn v3(voxels: &[([i32; 3], u16, [u8; 4])]) -> Vec<u8> {
    let mut out = b"kiwib".to_vec();
    out.extend_from_slice(&3u32.to_le_bytes());
    write_uleb(voxels.len() as u64, &mut out);
    for (pos, kind, bgrw) in voxels {
        for c in pos {
            write_uleb(u64::from(zigzag32(*c)), &mut out);
        }
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(bgrw);
    }
    out
}

/// A room: a floor of solid, its plug of `plug` at the origin facing `turns`, a socket of 1 and a
/// tag of 4 at the far side, a carve above.
fn room(plug: u8) -> Vec<u8> {
    v3(&[
        ([0, 0, 0], PLUG, [plug, 0, 0, 8]),
        ([1, 0, 0], 21, [10, 20, 30, 0]),
        ([2, 0, 0], 21, [10, 20, 30, 0]),
        ([3, 0, 0], SOCKET, [1, 0, 0, 16]),
        ([2, 1, 0], TAG, [4, 0, 0, 24]),
        ([1, 1, 0], CARVE, [0, 0, 0, 0]),
    ])
}

#[test]
fn kit_reads_type_and_pieces() {
    let text = "\u{feff}[Dungeon]\nType = Lair\n\n; a comment\n[Piece0]\nBlueprint = Base\nQuantity = 1\nWeight = 2.5\n\n[Room]\nblueprint=room\nquantity = many\nWeigth = 3\n[Empty]\n[Peice6]\nBlueprint = boss_room2\n";
    let kit = parse_kit(text, &KitLimits::DEFAULT).unwrap();
    assert_eq!(kit.kind.as_deref(), Some("Lair"));
    assert_eq!(
        kit.pieces,
        vec![
            KitEntry {
                section: "Piece0".into(),
                blueprint: "Base".into(),
                quantity: Some(1),
                weight: 2.5
            },
            // The typo is not the key: the weight stays 1.
            KitEntry {
                section: "Room".into(),
                blueprint: "room".into(),
                quantity: None,
                weight: 1.0
            },
            // A `[Peice...]` section is no piece (thor_crypt's).
        ]
    );
    assert_eq!(KitKind::of(kit.kind.as_deref()), KitKind::Lair);
    assert_eq!(KitKind::of(Some("Shadow")), KitKind::Dungeon);
    assert_eq!(KitKind::of(None), KitKind::Dungeon);
}

#[test]
fn refuses_kit_with_stray_line() {
    let error = parse_kit("Blueprint = a\n", &KitLimits::DEFAULT).unwrap_err();
    assert!(matches!(error, KitError::Syntax { line: 1, .. }), "{error}");
    let error = parse_kit("[Piece0\n", &KitLimits::DEFAULT).unwrap_err();
    assert!(matches!(error, KitError::Syntax { .. }), "{error}");
    let error = parse_kit("[A]\nnonsense\n", &KitLimits::DEFAULT).unwrap_err();
    assert!(matches!(error, KitError::Syntax { line: 2, .. }), "{error}");
    let limits = KitLimits {
        max_pieces: 1,
        ..KitLimits::DEFAULT
    };
    assert!(matches!(
        parse_kit("[A]\n[B]\n", &limits),
        Err(KitError::TooLarge { .. })
    ));
}

#[test]
fn special_blocks_become_joints() {
    let blueprint = blueprint::decode(&room(0)).unwrap();
    let shape = piece_shape("room", Path::new("room.blueprint"), &blueprint).unwrap();
    assert_eq!(
        shape.plug,
        Joint {
            number: 0,
            turns: 1,
            pos: [0, 0, 0]
        }
    );
    assert_eq!(
        shape.sockets,
        vec![Joint {
            number: 1,
            turns: 2,
            pos: [3, 0, 0]
        }]
    );
    assert_eq!(
        shape.tags,
        vec![Joint {
            number: 4,
            turns: 3,
            pos: [2, 1, 0]
        }]
    );
    assert_eq!(shape.cells, 2);
    assert_eq!(shape.bounds.min, [0, 0, 0]);
    assert_eq!(shape.bounds.max, [3, 1, 0]);
    assert!(shape.collisions.is_empty());
    // Tags 5 and 6 are collision volumes of radius 2 and 9, of either tag type.
    let volumes = blueprint::decode(&v3(&[
        ([0, 0, 0], PLUG, [0, 0, 0, 0]),
        ([4, 0, 4], TAG, [5, 0, 0, 0]),
        ([9, 2, 9], TAG_OTHER, [6, 0, 0, 0]),
    ]))
    .unwrap();
    let shape = piece_shape("v", Path::new("v"), &volumes).unwrap();
    assert_eq!(shape.collisions, vec![([4, 0, 4], 2), ([9, 2, 9], 9)]);
    assert_eq!(shape.tags.len(), 2);
    let cells = piece_cells(&blueprint);
    assert_eq!(cells.carves, vec![[1, 1, 0]]);
    assert_eq!(
        cells.cells[0],
        PieceCell {
            pos: [1, 0, 0],
            kind: 21,
            data: 0x1E_140A
        }
    );
    // A switchable portal turned once is kept aside with its record, and places its open prefab.
    let portal = blueprint::Voxel {
        pos: [1, 0, 0],
        block_type: SWITCHABLE_PORTAL,
        colour: blueprint::Colour { r: 0, g: 0, b: 1 },
        flags: 8,
    };
    let record = b"\x08\x04open\x1e\x08\x06closed\x1e".to_vec();
    let entity = blueprint::BlueprintEntity {
        pos: [1, 0, 0],
        data: record.clone(),
    };
    let cells = piece_cells(&Blueprint::from_voxels([portal], vec![entity]));
    let cell = PieceCell {
        pos: [1, 0, 0],
        kind: SWITCHABLE_PORTAL,
        data: 0x0800_0001,
    };
    assert_eq!(cells.switches, [PieceSwitch { cell, record }]);
    assert_eq!(cells.switches[0].closed(), Some("closed"));
    let open = PieceObject {
        pos: [1, 0, 0],
        prefab: "open".into(),
        turns: 1,
        tilt: 0,
    };
    assert_eq!((cells.cells, cells.objects), (Vec::new(), vec![open]));
    // A matchmaker's cell is left out, and its prefab stands there as an object.
    let gateway = blueprint::Voxel {
        pos: [2, 0, 0],
        block_type: MATCHMAKER,
        colour: blueprint::Colour { r: 0, g: 0, b: 0 },
        flags: 16,
    };
    let record = blueprint::BlueprintEntity {
        pos: [2, 0, 0],
        data: b"\x08\x07gateway\x1e".to_vec(),
    };
    let cells = piece_cells(&Blueprint::from_voxels([gateway], vec![record]));
    let stands = PieceObject {
        pos: [2, 0, 0],
        prefab: "gateway".into(),
        turns: 2,
        tilt: 0,
    };
    assert_eq!((cells.cells, cells.objects), (Vec::new(), vec![stands]));
    let no_plug = blueprint::decode(&v3(&[([0, 0, 0], 21, [1, 2, 3, 0])])).unwrap();
    assert!(matches!(
        piece_shape("x", Path::new("x"), &no_plug),
        Err(KitError::NoPlug(_))
    ));
}

#[test]
fn kit_folder_skips_broken_pieces() {
    let dir = tempfile::tempdir().unwrap();
    let kit = dir.path().join("Crypt");
    fs::create_dir(&kit).unwrap();
    fs::write(
        kit.join("crypt.dungeon"),
        "[Dungeon]\nType = Dungeon\n[Piece0]\nBlueprint = Base\nQuantity = 1\n[Piece1]\nBlueprint = Room\n[Piece2]\nBlueprint = Missing\n[Piece3]\nBlueprint = Broken\n[Piece4]\nBlueprint = base\n",
    )
    .unwrap();
    fs::write(kit.join("Base.blueprint"), room(0)).unwrap();
    fs::write(kit.join("room.blueprint"), room(1)).unwrap();
    fs::write(kit.join("broken.blueprint"), b"kiwib\x03\0\0\0\x05").unwrap();
    // A folder without a kit is passed over.
    fs::create_dir(dir.path().join("notes")).unwrap();
    let (kits, failed) = load_kits(dir.path(), &KitLimits::DEFAULT).unwrap();
    assert!(failed.is_empty(), "{failed:?}");
    let [kit] = kits.as_slice() else {
        panic!("{kits:?}")
    };
    assert_eq!(kit.name, "crypt");
    assert_eq!(kit.kind, KitKind::Dungeon);
    let names: Vec<&str> = kit.pieces.iter().map(|p| p.shape.name.as_str()).collect();
    assert_eq!(names, ["base", "room", "base"]);
    assert!(std::sync::Arc::ptr_eq(
        &kit.pieces[0].shape,
        &kit.pieces[2].shape
    ));
    assert_eq!(kit.pieces[0].quantity, 1);
    assert_eq!(kit.pieces[1].quantity, DEFAULT_QUANTITY);
    assert_eq!(kit.skipped.len(), 2, "{:?}", kit.skipped);
    let cells = load_piece_cells(&kit.pieces[1].shape, &KitLimits::DEFAULT).unwrap();
    assert_eq!(cells.cells.len(), 2);
}

#[test]
fn refuses_rootless_or_oversized_kit() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("k.dungeon"), "[P]\nBlueprint = room\n").unwrap();
    fs::write(dir.path().join("room.blueprint"), room(1)).unwrap();
    let one = |limits: &KitLimits| {
        let mut kits = load_kit(dir.path(), limits).unwrap();
        assert_eq!(kits.len(), 1);
        kits.pop().unwrap()
    };
    assert!(matches!(one(&KitLimits::DEFAULT), Err(KitError::NoRoot)));
    let limits = KitLimits {
        max_blueprint_bytes: 8,
        ..KitLimits::DEFAULT
    };
    fs::write(dir.path().join("k.dungeon"), "[P]\nBlueprint = room\n").unwrap();
    fs::write(dir.path().join("room.blueprint"), room(0)).unwrap();
    assert!(matches!(one(&limits), Err(KitError::NoRoot)));
    // Two kit files in one folder are two kits, sharing its pieces, named after both.
    fs::write(
        dir.path().join("two.dungeon"),
        "[Dungeon]\nType = lair\n[P]\nBlueprint = room\n",
    )
    .unwrap();
    let kits = load_kit(dir.path(), &KitLimits::DEFAULT).unwrap();
    let kits: Vec<Kit> = kits.into_iter().map(Result::unwrap).collect();
    let folder = dir
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase();
    assert_eq!(kits[0].name, format!("{folder}/k"));
    assert_eq!(kits[1].name, format!("{folder}/two"));
    assert_eq!(kits[1].kind, KitKind::Lair);
    assert!(std::sync::Arc::ptr_eq(
        &kits[0].pieces[0].shape,
        &kits[1].pieces[0].shape
    ));
    assert!(matches!(
        load_kit(&dir.path().join("nothing"), &KitLimits::DEFAULT),
        Err(KitError::Io { .. })
    ));
}

#[cfg(unix)]
#[test]
fn skips_symlinked_piece() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("room.blueprint"), room(0)).unwrap();
    fs::write(dir.path().join("k.dungeon"), "[P]\nBlueprint = room\n").unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("room.blueprint"),
        dir.path().join("room.blueprint"),
    )
    .unwrap();
    let mut kits = load_kit(dir.path(), &KitLimits::DEFAULT).unwrap();
    assert!(matches!(kits.pop(), Some(Err(KitError::NoRoot))));
}
