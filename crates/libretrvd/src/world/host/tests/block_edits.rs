//! Block edits: placing, breaking, wear, regrowth and stored edits.

use super::*;

#[test]
fn edits_broadcast_refusals_to_editor() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    let now = Instant::now();
    // Outside the protected plaza (x 47 to 79), on the flat ground (top at y 84).
    f.step(1, [40.0, 0.0, 0.0]);
    let target = [105, 85, 64];
    f.host.build(&mut f.store, SessionId(1), place(target), now);
    for session in [1, 2] {
        let cells = changed(&mut f, session);
        assert_eq!(cells.len(), 1, "session {session}");
        assert_eq!(cells[0].0, target);
        // The whole data word: the colour block's value 0x808080.
        assert_eq!((cells[0].1.kind, cells[0].1.data), (24, 0x80_8080));
    }
    // Placing into a block is refused: the editor gets the block back, Bob nothing.
    f.host.build(&mut f.store, SessionId(1), place(target), now);
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 1);
    assert_eq!(
        cell_of(&cells[0].1),
        (24, 0x80_8080, 0),
        "the whole data word"
    );
    assert!(changed(&mut f, 2).is_empty());
    // The block tool takes it away: air with sky light for both.
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: target },
        now,
    );
    for session in [1, 2] {
        let cells = changed(&mut f, session);
        assert_eq!(cells.len(), 1);
        assert_eq!(cell_of(&cells[0].1), (0, 0, libretrv_world::SKY_LIGHT));
    }
    // Inside the plaza: refused, the editor alone gets the cell back.
    f.step(1, [0.0, 0.0, 0.0]);
    let plaza = [64, 85, 66];
    f.host.build(&mut f.store, SessionId(1), place(plaza), now);
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 1);
    assert_eq!((cells[0].0, cells[0].1.kind), (plaza, 0));
    assert!(changed(&mut f, 2).is_empty());
    let floor = [64, 84, 66];
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: floor },
        now,
    );
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 1);
    assert_ne!(cells[0].1.kind, 0, "the plaza's floor comes back");
    assert!(changed(&mut f, 2).is_empty());
    // Out of reach, or an item that places no block: refused alike.
    f.host
        .build(&mut f.store, SessionId(1), place([63 + 30, 85, 64]), now);
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Place {
            pos: [64, 85, 66],
            item: bytes::Bytes::from_static(b"placeable/crafting/forge_basic"),
            to: None,
            tool: 0,
        },
        now,
    );
    assert_eq!(changed(&mut f, 1).len(), 2);
    assert!(changed(&mut f, 2).is_empty());
    assert_eq!(f.host.registry().instance(f.hub).unwrap().edit_count(), 1);
}

#[test]
fn damaged_blocks_regrow_unless_they_go() {
    // The synthetic entry and the flat column beyond it: stone under grass at 40. The stone's
    // variant, 0x01_0203, is past the table's last, 17: 600 to wear.
    let mut f = Fixture::with_entry(&columns::tests::sample_entry(), None);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    let start = Instant::now();
    let stone = [104, 39, 64];
    let air = [104, 90, 64];
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Damage {
            positions: vec![stone, air],
        },
        start,
    );
    let hit = (
        stone,
        tool_damage(),
        Some(build::BLOCK_TOOL_POWER),
        Some(41),
    );
    for session in [1, 2] {
        assert_eq!(damaged(&mut f, session), [hit], "air takes no damage");
    }
    // Another hit 3 s later, then 5 s of quiet: the damage heals a fifth of the stone's 600 at a
    // time, to both, without power or hitter, the rest 5 s later.
    let later = start + Duration::from_secs(3);
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Damage {
            positions: vec![stone],
        },
        later,
    );
    for session in [1, 2] {
        assert_eq!(damaged(&mut f, session).len(), 1);
    }
    let every = tuning().wear.regrow_after;
    let step = 120;
    for (at, healed) in [
        (later + every, step),
        (later + every * 2, 2 * tool_damage() - step),
    ] {
        f.host.think(&mut f.store, at);
        for session in [1, 2] {
            assert_eq!(damaged(&mut f, session), [(stone, -healed, None, None)]);
        }
    }
}

#[test]
fn blocks_break_at_kind_maximum() {
    let mut f = Fixture::with_entry(&plaza_entry(), None);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    let now = Instant::now();
    let power = Some(build::BLOCK_TOOL_POWER);
    let damage = |f: &mut Fixture, positions: Vec<[i32; 3]>| {
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Damage { positions },
            now,
        );
    };
    // Grass, 50: the hit does its 50, and it goes for both, as the authority's tally
    // makes it go; the client's confirm then finds air and breaks nothing twice.
    let grass = [104, 40, 64];
    damage(&mut f, vec![grass]);
    for session in [1, 2] {
        assert_eq!(
            wear_and_changes(&mut f, session),
            (vec![(grass, 50, power, Some(41))], vec![grass])
        );
    }
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: grass },
        now,
    );
    assert_eq!(wear_and_changes(&mut f, 1), (vec![], vec![grass]));
    assert_eq!(wear_and_changes(&mut f, 2), (vec![], vec![]));
    // Stone of 600: a hit of the tool's damage, then the client's confirm, which goes with the
    // rest as one last hit before the change.
    let stone = [104, 39, 64];
    damage(&mut f, vec![stone]);
    let rest = 600 - tool_damage();
    for session in [1, 2] {
        assert_eq!(
            wear_and_changes(&mut f, session).0,
            [(stone, tool_damage(), power, Some(41))]
        );
    }
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: stone },
        now,
    );
    for session in [1, 2] {
        assert_eq!(
            wear_and_changes(&mut f, session),
            (vec![(stone, rest, power, Some(41))], vec![stone])
        );
    }
    // The official protection holds where the client's gates refuse: a cell with bit 30 (the
    // plaza's kind 23, hardness 500, and its grass), and the stone of a column owned by 1.
    // None of them is hit.
    let (plaza, plaza_grass, owned_stone) = ([50, 40, 70], [60, 40, 70], [50, 39, 70]);
    damage(&mut f, vec![plaza, plaza_grass, owned_stone]);
    for session in [1, 2] {
        assert_eq!(wear_and_changes(&mut f, session), (vec![], vec![]));
    }
    // Protection off: the column is released, the plaza opened to kind 24 (50) without bit 30.
    let hub = f.hub;
    f.host
        .set_protection(&mut f.store, Actor::server(), hub, false, None)
        .unwrap();
    for session in [1, 2] {
        drain(f.maps.get_mut(&session).unwrap());
    }
    damage(&mut f, vec![owned_stone]);
    for session in [1, 2] {
        assert_eq!(
            wear_and_changes(&mut f, session),
            (vec![(owned_stone, tool_damage(), power, Some(41))], vec![])
        );
    }
    damage(&mut f, vec![plaza]);
    let (hits, changes) = wear_and_changes(&mut f, 1);
    assert_eq!(hits, [(plaza, 50, power, Some(41))]);
    // Worn out, but in libretrv-world's protected centre: the hitter gets the cell back.
    assert_eq!(changes, [plaza]);
    assert_eq!(wear_and_changes(&mut f, 2).1, Vec::<[i32; 3]>::new());
}

#[test]
fn stored_edits_survive_restart() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    let now = Instant::now();
    let (kept, gone) = ([105, 85, 64], [104, 84, 64]);
    f.host.build(&mut f.store, SessionId(1), place(kept), now);
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: gone },
        now,
    );
    f.host.leave(&mut f.store, SessionId(1));
    f.host.flush_all(&mut f.store).unwrap();
    // A new host on the same store, as after a restart.
    let content = tables::placeholder();
    let classes = ClassNumbering::observed(&content.classes);
    let (host, _) = WorldHost::start(
        &mut f.store,
        content,
        synthetic(),
        classes,
        None,
        None,
        AdventureGrounds::blank(),
        None,
        EntityIds::new(FIRST_ID),
    )
    .unwrap();
    f.host = host;
    let bob = f.account("Bob");
    f.join(2, bob, 42);
    let mut cells = changed(&mut f, 2);
    cells.sort_by_key(|(pos, _)| *pos);
    assert_eq!(cells.len(), 2);
    assert_eq!((cells[0].0, cells[0].1.kind), (gone, 0));
    assert_eq!(
        (cells[1].0, cell_of(&cells[1].1)),
        (kept, (24, 0x80_8080, 0))
    );
}

#[test]
fn refusal_restores_captured_cell() {
    let mut f = Fixture::with_entry(&columns::tests::sample_entry(), None);
    // Without streaming the hub keeps its bounds, and stands on the columns' ground.
    let instance = f.host.registry().instance(f.hub).unwrap();
    let (min, max) = libretrv_world::provisional::HUB_BOUNDS;
    assert_eq!(instance.config().bounds, Aabb::from_corners(min, max));
    assert_eq!(f.spawn[1], 41.0);
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let now = Instant::now();
    // The plaza's grass: refused, the captured grass comes back (kind 2, its data).
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: [63, 40, 64] },
        now,
    );
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 1);
    assert_eq!(cell_of(&cells[0].1), (2, 0x0001_0000, 0));
    // Air above it, and the stone below, the same way.
    f.host
        .build(&mut f.store, SessionId(1), place([63, 41, 64]), now);
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: [62, 38, 64] },
        now,
    );
    let cells = changed(&mut f, 1);
    assert_eq!(cell_of(&cells[0].1), (0, 0, libretrv_world::SKY_LIGHT));
    // The captured stone comes back whole (the synthetic column's word 0x0001_0203).
    assert_eq!(cell_of(&cells[1].1), (3, 0x0001_0203, 0));
}

#[test]
fn probe_reaches_only_its_player() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    let probe = Cell {
        kind: 2,
        data: 1 << 16,
        light: 0,
    };
    // Facing +z (yaw 0): 2 blocks ahead, 1 up.
    let at = f.host.probe(alice, probe).unwrap();
    let [sx, sy, sz] = f.spawn.map(|v| v.floor() as i32);
    assert_eq!(at, [sx, sy + 1, sz + 2]);
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 1);
    assert_eq!((cells[0].0, cell_of(&cells[0].1)), (at, (2, 1 << 16, 0)));
    assert!(changed(&mut f, 2).is_empty());
    // Facing +x.
    f.host.face(SessionId(1), std::f32::consts::FRAC_PI_2);
    assert_eq!(f.host.probe(alice, probe), Some([sx + 2, sy + 1, sz]));
    assert_eq!(f.host.registry().instance(f.hub).unwrap().edit_count(), 0);
    f.host.leave(&mut f.store, SessionId(1));
    assert_eq!(f.host.probe(alice, probe), None);
}
