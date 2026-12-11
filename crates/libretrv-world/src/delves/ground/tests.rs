//! The ground's behaviour (plan §D1a tests): the walk and the rooms keep the layout rules, and
//! the cells carry the chunk word, the values, the markers, the god strike, the dug light and the
//! block tier. `TRV_DELVE_ROOMS`, the owner's archive folder, runs the same rules over its rooms.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use libretrv_content::kiwi::Cell;
use libretrv_store::Store;

use super::templates::{Class, Face, Orient, Rooms, Slot};
use super::walk::{Chain, WalkRule};
use super::*;
use crate::columns::{ColumnSet, ColumnTerrain};
use crate::geom::{BlockPos, Position};
use crate::test_rig::{account, class, flat_hub, palette, registry};
use crate::wear::BlockTool;
use crate::{
    BlockCatalog, ClassCatalog, DelveKind, PlayerSeed, SessionId, WorldContent, WorldFactory,
    WorldSpec,
};

/// A run of `seed` at `depth`, private, regions 0 to 3.
fn run(seed: u64, depth: u32) -> DelveRun {
    DelveRun {
        seed,
        depth,
        cap: 3,
        mode: DelveKind::Private,
    }
}

/// The ground of `run` on `rooms`, blank fixed parts.
fn ground_of(rooms: Arc<Rooms>, run: DelveRun) -> DelveGround {
    DelveGround::new(rooms, run, &ShellTemplate::blank())
}

/// The chevron of each side exit as gap-2-7 §2.2 tabulates it (apex first), (dx, dz).
fn table(exit: Face) -> [[i32; 2]; 5] {
    match exit {
        Face::E => [[1, 0], [0, -1], [0, 1], [-1, -2], [-1, 2]],
        Face::W => [[-1, 0], [0, -1], [0, 1], [1, -2], [1, 2]],
        Face::S => [[0, 1], [-1, 0], [1, 0], [-2, -1], [2, -1]],
        _ => [[0, -1], [-1, 0], [1, 0], [-2, 1], [2, 1]],
    }
}

/// The walk's rules on `chain` (gap-1-8 §3).
fn check_chain(chain: &Chain, rule: &WalkRule) {
    let cells = &chain.cells;
    assert_eq!(cells.len(), rule.moves + 2, "start, block 1, 12 moves");
    assert_eq!(cells[0], rule.start);
    assert_eq!(cells[1], [1, 3, 0], "block 1");
    assert_eq!(chain.moves[0], Face::E);
    for (i, (&face, pair)) in chain.moves.iter().zip(cells.windows(2)).enumerate() {
        let step = face.step();
        assert_eq!(pair[1], [0, 1, 2].map(|k| pair[0][k] + step[k]), "move {i}");
        assert_ne!(face, Face::U, "never up");
    }
    let last = *chain.moves.last().unwrap();
    assert!(
        !matches!(last, Face::D | Face::W),
        "into the lair by {last:?}"
    );
    for (i, cell) in cells.iter().enumerate().skip(1) {
        assert!((rule.gy[0]..=rule.gy[1]).contains(&cell[1]));
        assert!((rule.gx[0]..=rule.gx[1]).contains(&cell[0]));
        assert!((rule.gz[0]..=rule.gz[1]).contains(&cell[2]));
        for (j, earlier) in cells[..i - 1].iter().enumerate() {
            let d: i32 = (0..3).map(|k| (earlier[k] - cell[k]).abs()).sum();
            assert!(d > 1, "block {i} touches block {j}");
        }
    }
}

/// The layout rules on region n of `ground`: the walk, each block's class and faces, the
/// opening contract at every joint, the room points, the markers and the lair's slots. Returns
/// the exits whose markers it saw.
fn check_region(ground: &DelveGround, n: u32) -> BTreeSet<Face> {
    let data = ground.data();
    let region = ground.region(n).unwrap();
    let index = ground.index(n).unwrap();
    let placements = &region.placements;
    let chain = Chain {
        cells: placements.iter().map(|p| p.cell).collect(),
        moves: placements.iter().filter_map(|p| p.out).collect(),
    };
    check_chain(&chain, &data.walk);
    let shown = |p: [i32; 3]| region.shown(p, data).unwrap_or_default();
    let last = placements.len() - 1;
    for (i, p) in placements.iter().enumerate() {
        let placed: BTreeSet<Face> = p.template.faces.iter().map(|&f| p.orient.face(f)).collect();
        let want: BTreeSet<Face> = p.inward.into_iter().chain(p.out).collect();
        assert_eq!(placed, want, "block {i} ({}) faces", p.template.name);
        let class = match i {
            0 => Class::Start,
            i if i == last => Class::Lair,
            _ => Class::of_faces(p.inward.unwrap(), p.out.unwrap()),
        };
        assert_eq!(p.template.class, class, "block {i}");
        // The room point: air, air above, path under it.
        let [x, y, z] = p.anchors().find(|(tag, _)| *tag == 15).unwrap().1;
        assert_eq!(shown([x, y, z]).kind, 0, "block {i} room point");
        assert_eq!(
            shown([x, y + 1, z]).kind,
            0,
            "block {i} above its room point"
        );
        assert!(
            matches!(shown([x, y - 1, z]).kind, 36),
            "block {i} under its room point"
        );
    }
    // The joints: each side meets the contract on its own face plane.
    let c = &data.contract;
    for (i, pair) in placements.windows(2).enumerate() {
        let (a, b) = (&pair[0], &pair[1]);
        let face = a.out.unwrap();
        assert_eq!(b.inward, Some(face.opposite()));
        let axis = match face {
            Face::E | Face::W => 0,
            Face::S | Face::N => 2,
            Face::U | Face::D => 1,
        };
        let positive = matches!(face, Face::E | Face::S | Face::U);
        let plane_a = a.origin[axis] + if positive { 63 } else { 0 };
        let plane_b = plane_a + if positive { 1 } else { -1 };
        for plane in [plane_a, plane_b] {
            let at = |across: i32, y: i32| {
                let mut p = [a.origin[0] + across, a.origin[1] + y, a.origin[2] + across];
                p[axis] = plane;
                p
            };
            if face.is_side() {
                for across in c.side[0] + 1..c.side[1] {
                    for y in c.core_y[0]..=c.core_y[1] {
                        assert_eq!(shown(at(across, y)).kind, 0, "joint {i} {face:?} window");
                    }
                    assert_eq!(shown(at(across, c.floor_y)).kind, 36, "joint {i} floor");
                }
            } else {
                for u in c.hole_core[0]..=c.hole_core[1] {
                    for v in c.hole_core[0]..=c.hole_core[1] {
                        let p = [a.origin[0] + u, plane, a.origin[2] + v];
                        assert_eq!(shown(p).kind, 0, "joint {i} hole");
                    }
                }
            }
        }
    }
    // The markers: every block but the lair's, as its tier marks them.
    let mut seen = BTreeSet::new();
    for p in &placements[..last] {
        let exit = p.out.unwrap();
        let [cx, cy, cz] = p.anchors().find(|(tag, _)| *tag == 15).unwrap().1;
        let cell = |[dx, dz]: [i32; 2]| shown([cx + dx, cy - 1, cz + dz]);
        let square = (-2..=2).flat_map(|dz| (-2..=2).map(move |dx| [dx, dz]));
        let bits = exit.dir().unwrap_or(p.value);
        match index.marker {
            Marker::NoChevrons => {
                for d in square {
                    let at = cell(d);
                    assert_eq!((at.kind, at.data >> 27), (36, p.value), "plain square");
                }
            }
            marker => {
                let dark: Vec<[i32; 2]> = match exit.dir() {
                    Some(_) => table(exit).to_vec(),
                    None => vec![[-2, -2], [2, -2], [-2, 2], [2, 2]],
                };
                for d in square {
                    let at = cell(d);
                    if !dark.contains(&d) {
                        assert_eq!((at.kind, at.data), (36, (bits << 27) | 15), "square {d:?}");
                    } else if marker == Marker::Chroma {
                        let word = 0x4000_0000 | (((bits + 3) % 4) << 27);
                        assert_eq!((at.kind, at.data), (175, word), "painted {d:?}");
                    } else {
                        assert_eq!((at.kind, at.data >> 27), (36, bits), "chevron {d:?}");
                        assert_ne!(at.data & 0xFF, 15, "a dark cell at {d:?}");
                    }
                }
                if marker == Marker::Chevrons && exit.is_side() {
                    let tuple = p.template.chevron.unwrap_or(data.chevrons.default_tuple);
                    let [ux, _, uz] = exit.step();
                    assert_eq!(cell([ux, uz]).data & 0xFF, u32::from(tuple[0]), "apex");
                }
            }
        }
        seen.insert(exit);
    }
    // The start, the path blocks and the lair as the index gives them.
    assert_eq!(index.blocks.len(), 12);
    for (k, block) in index.blocks.iter().enumerate() {
        assert_eq!(block.room, Some(index.depth * 256 + k as u32));
        assert!(!block.homes.is_empty(), "block {k} has mob homes");
        for &([x, y, z], _) in block.homes.iter().take(50) {
            assert_eq!(shown([x, y, z]).kind, 0);
            assert!(matches!(shown([x, y - 1, z]).kind, 1 | 36));
        }
    }
    let lair = &index.lair;
    assert_eq!(lair.block.room, Some(index.depth * 256 + 12));
    let [px, py, pz] = lair.p;
    assert!(shown([px, py - 1, pz]).is_solid(), "P stands on the floor");
    let [fx, fy, fz] = lair.floating.unwrap();
    assert_eq!(shown([fx, fy - 1, fz]).kind, 0, "the other tag 14 floats");
    assert_eq!(lair.respawn, lair.block.room_point);
    assert_eq!(lair.deltaliths.len(), 4, "A to D");
    let trophy = lair.trophy.unwrap();
    assert!(lair.deltaliths.iter().all(|d| d[1] < trophy[1]));
    assert!(index.start.checkpoint.is_some());
    assert_eq!(index.start.slots.len(), 6);
    // The owner's "deltaliths at spawn placed 1 block above the ground": every start sign place
    // is air on the floor, as the lair's A-D are.
    let start = &index.start;
    let signs = (start.creature_signs.iter().map(|&(cell, _)| cell))
        .chain(start.other_signs.clone())
        .chain(lair.deltaliths.clone());
    for [x, y, z] in signs {
        assert_eq!(shown([x, y, z]).kind, 0, "a sign place");
        assert!(shown([x, y - 1, z]).is_solid(), "its floor");
    }
    // Its players arrive on the start's floor.
    let x0 = i32::try_from(n).unwrap() * 832;
    for [x, y, z] in [[x0 + 32, 217, 31], [x0 + 31, 217, 31]] {
        assert_eq!(shown([x, y, z]).kind, 0, "the arrival");
        assert!(shown([x, y - 1, z]).is_solid(), "the arrival's floor");
    }
    seen
}

/// Region `n`'s start sign places in the start's family frame, sorted: the creatures', the
/// others'.
fn sign_places(ground: &DelveGround, n: u32) -> (Vec<[i32; 3]>, Vec<[i32; 3]>) {
    let placement = &ground.region(n).unwrap().placements[0];
    let start = &ground.index(n).unwrap().start;
    let mut creatures: Vec<[i32; 3]> = (start.creature_signs.iter())
        .map(|&(cell, _)| placement.family(cell))
        .collect();
    let mut others: Vec<[i32; 3]> = (start.other_signs.iter())
        .map(|&cell| placement.family(cell))
        .collect();
    creatures.sort_unstable();
    others.sort_unstable();
    (creatures, others)
}

/// mods.yaml's T00 places (the capture's), sorted: the creatures', the others'.
fn t00_places() -> (Vec<[i32; 3]>, Vec<[i32; 3]>) {
    let rule = &super::super::DelveData::builtin().mods.deltaliths;
    let (mut creatures, mut others) = (rule.entry_creature.clone(), rule.entry_other.clone());
    creatures.sort_unstable();
    others.sort_unstable();
    (creatures, others)
}

#[test]
fn walks_and_rooms_keep_the_layout_rules() {
    let data = &super::super::DelveData::builtin().ground;
    // 200 walks obey the move rules (gap-1-8 §3).
    let mut downs = 0;
    for seed in 0..200 {
        let chain = walk::walk(&data.walk, &mut Dice::new(hash(&[seed])));
        check_chain(&chain, &data.walk);
        downs += chain.moves.iter().filter(|&&f| f == Face::D).count();
    }
    assert!((200..800).contains(&downs), "down moves {downs} of 2,400");

    // Each fallback family keeps the anchors its recipe names, and each anchor's rule holds
    // under all 8 orientations.
    let rooms = fallback::rooms();
    let recipes = &super::super::DelveData::builtin().fallback_rooms.families;
    assert_eq!(rooms.templates().len(), recipes.len());
    for (template, recipe) in rooms.templates().iter().zip(recipes) {
        for &[tag, x, y, z] in &recipe.anchors {
            assert!(
                template.anchors.contains(&(tag as u8, [x, y, z])),
                "{}",
                template.name
            );
        }
        for (&tag, &count) in &recipe.picks {
            assert_eq!(
                template.anchors_of(tag).count(),
                count,
                "{} tag {tag}",
                template.name
            );
        }
        for o in Orient::ALL {
            let placement = Placement {
                template: Arc::clone(template),
                orient: o,
                cell: [0; 3],
                origin: [0; 3],
                value: 0,
                inward: None,
                out: None,
            };
            let kind = |p: [i32; 3]| placement.cell_at(p, data).map(|c| c.kind);
            for (tag, [x, y, z]) in placement.anchors() {
                assert_eq!(placement.family([x, y, z]), o.unplace([x, y, z]));
                let (up, down) = (kind([x, y + 1, z]), kind([x, y - 1, z]));
                let holds = match tag {
                    9 => up.is_some_and(|k| k != 0),
                    10 => down == Some(36) && up == Some(0),
                    11 => up == Some(0) && down == Some(0),
                    15 => up == Some(0) && down == Some(36),
                    14 | 16 => true,
                    _ => false,
                };
                assert!(
                    kind([x, y, z]) == Some(0) && holds,
                    "{} {o:?} tag {tag}",
                    template.name
                );
            }
        }
    }

    // Runs on the fallback rooms keep the rules in every region, and their markers point every way.
    let mut exits = BTreeSet::new();
    for seed in 0..4 {
        let ground = ground_of(fallback::rooms(), run(seed, 23));
        for n in 0..2 {
            exits.extend(check_region(&ground, n));
        }
    }
    let all = [Face::E, Face::S, Face::W, Face::N, Face::D];
    assert!(all.iter().all(|f| exits.contains(f)), "exits {exits:?}");

    // Purity: region 0 is the same whether region 1 was made first.
    let first = ground_of(fallback::rooms(), run(7, 63));
    let later = ground_of(fallback::rooms(), run(7, 63));
    assert!(later.index(1).is_some());
    assert_eq!(first.index(0), later.index(0));
    for origin in [[0, 0], [64, 0], [128, -16], [160, 32]] {
        let made = |g: &DelveGround| g.column(origin).unwrap().encode(false, &[]).unwrap();
        assert_eq!(made(&first), made(&later), "{origin:?}");
    }
    assert!(first.index(4).is_none(), "past the cap");
}

/// A hub standing on `ground`, Alice in it.
fn hub_on_ground(ground: Arc<DelveGround>) -> (crate::Registry, Store, libretrv_store::WorldId) {
    let blocks = BlockCatalog::from_palette(&palette()).unwrap();
    let classes = ClassCatalog::from_classes(&[class("knight")]).unwrap();
    let content = Arc::new(WorldContent::new(blocks, classes));
    let flat = flat_hub(&content.blocks);
    let entry = ground.entry_columns().to_vec();
    let set = ColumnSet::delve(ground, entry, ShellTemplate::blank()).unwrap();
    let spawn = Position::new(32.5, 217.001, 31.5);
    let terrain = ColumnTerrain::from_set_at(set, &content.blocks, spawn).unwrap();
    let factory = move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        setup.generator = Box::new(terrain.clone());
        setup.initial_protection.clear();
        Ok(setup)
    };
    let mut registry = registry(Arc::clone(&content), factory);
    let mut store = Store::open_in_memory().unwrap();
    let world = registry.ensure_hub(&mut store).unwrap();
    let seed = PlayerSeed::new(account(&mut store, 1));
    registry
        .join(&mut store, world, SessionId(1), seed)
        .unwrap();
    (registry, store, world)
}

#[test]
fn cells_carry_the_tier_values_markers_strikes_and_dug_light() {
    let data = &super::super::DelveData::builtin().ground;
    // The chunk word 16·t of the run's first depth and the byte, 0 in the 4 origin columns.
    let ground = Arc::new(ground_of(fallback::rooms(), run(3, 114)));
    assert_eq!(ground.tier(), 5);
    for (origin, flag) in [([0, 0], 0), ([-16, -16], 0), ([64, 0], 1), ([832, 16], 1)] {
        let column = ground.column(origin).unwrap().to_kiwi(false, &[]);
        for chunk in &column.chunks {
            let parts = chunk.fixed_parts();
            assert_eq!((parts.flag, parts.word), (flag, 0x50), "{origin:?}");
        }
    }
    assert_eq!(cells::tier_of(23, 20, 15), 1);
    assert_eq!(cells::tier_of(126, 20, 15), 6);
    assert_eq!(cells::tier_of(400, 20, 15), 15);

    // Air: void data 1 (0 in the origin columns), the cave's data 0, stone below y 50; open air
    // lit by the sky.
    let region = ground.region(0).unwrap();
    let [vx, vz] = (0..13 * 64)
        .step_by(16)
        .flat_map(|x| (-640..640).step_by(16).map(move |z| [x, z]))
        .find(|&[x, z]| (50..256).all(|y| region.written([x, y, z], data).is_none()))
        .unwrap();
    assert_eq!(
        ground.cell(vx, 255, vz),
        Cell {
            kind: 0,
            data: 1,
            light: 15
        }
    );
    assert_eq!(ground.cell(vx, 30, vz).kind, 3);
    assert_eq!(ground.cell(-8, 255, 4).data, 0, "an origin column's air");
    let start = &ground.index(0).unwrap().start.block;
    let [px, py, pz] = start.room_point;
    assert_eq!(
        (ground.cell(px, py, pz).kind, ground.cell(px, py, pz).data),
        (0, 0)
    );
    // The column's cells are the ground's, its anchors the slot anchors listed by zigzag tag.
    let origin = crate::column_origin(px, pz);
    let column = ground.column(origin).unwrap();
    let (lx, lz) = ((px - origin[0]) as usize, (pz - origin[1]) as usize);
    assert_eq!(
        column.cell(lx, py as usize, lz),
        Some(ground.cell(px, py, pz))
    );
    let kiwi = column.to_kiwi(false, &[]);
    assert!(
        kiwi.anchors
            .iter()
            .any(|a| a.tag == 30 && a.pos == [px, py, pz]),
        "tag 15"
    );

    // Bits 27-28: one value per block on its dirt, shell and path, the start's 0 or 2.
    for placement in &region.placements {
        let mut counted = 0;
        for f in (2..62)
            .step_by(3)
            .flat_map(|v| [[v, 27, 31], [31, v, 31], [31, 27, v]])
        {
            let p = placement.world(f);
            let (Some(own), Some(shown)) = (placement.cell_at(p, data), region.shown(p, data))
            else {
                continue;
            };
            if own == shown && matches!(own.kind, 1 | 26 | 36) && !region.marks.contains_key(&p) {
                assert_eq!(
                    own.data >> 27 & 3,
                    placement.value,
                    "{}",
                    placement.template.name
                );
                counted += 1;
            }
        }
        assert!(counted > 0);
    }
    assert!(matches!(region.placements[0].value, 0 | 2));

    // The markers on a Chromacycled and a NoChevrons tier, and the painted path's bodies.
    let marked = |marker: Marker| {
        let ground =
            ground_of(fallback::rooms(), run(3, 114)).with_marks(Arc::new(move |_| marker));
        check_region(&ground, 0);
        ground
    };
    let chroma = marked(Marker::Chroma);
    let region = chroma.region(0).unwrap();
    let painted = region.marks.iter().filter(|(_, (c, _))| c.kind == 175);
    let exits = region.placements.iter().filter_map(|p| p.out);
    let want: usize = exits.map(|f| if f.is_side() { 5 } else { 4 }).sum();
    assert_eq!(
        painted.clone().count(),
        want,
        "5 a chevron, 4 a down exit's corners"
    );
    let ([x, y, z], (_, body)) = painted.clone().next().unwrap();
    let body = body.clone().unwrap();
    assert_eq!(
        &*body,
        &chevrons::prefab_body(&data.chevrons.chroma_prefab)[..]
    );
    let origin = crate::column_origin(*x, *z);
    let records = chroma
        .column(origin)
        .unwrap()
        .records(usize::try_from(y / 16).unwrap());
    let local = [x - origin[0], y % 16, z - origin[1]];
    let records = records.unwrap().block_entities;
    assert!(
        records
            .iter()
            .any(|r| r.pos == local && r.body == body.to_vec())
    );
    marked(Marker::NoChevrons);

    // The dug cells' light: each nibble the brightest neighbour's less one, an earlier cell of
    // the same change counting with its new word.
    let lit = |[x, y, z]: [i32; 3]| match (x, y, z) {
        (-1, 0, 0) => 0x00F3,
        (0, 1, 0) => 0x000F,
        _ => 0,
    };
    let dug = [[0, 0, 0], [1, 0, 0], [2, 0, 0]];
    assert_eq!(cells::dug_lights(&dug, lit), [0x00EE, 0x00DD, 0x00CC]);

    // The block tier (FACT): dirt 150 and path 330 as the four runs' clients broke them.
    for (t, dirt, path) in [(0, 150, 330), (1, 212, 466), (3, 424, 933), (5, 848, 1866)] {
        assert_eq!(cells::tiered_health(150, t), dirt);
        assert_eq!(cells::tiered_health(330, t), path);
    }
    assert_eq!(cells::tiered_health(150, 6), 1200);
    assert_eq!(ground.max_health(34, 1), 1, "plants are not scaled");

    // On the server: a dirt block of a t-5 delve takes 9 hits of 100, not 2.
    let (mut registry, _store, hub) = hub_on_ground(Arc::clone(&ground));
    let dirt = (200..=220)
        .flat_map(|y| (0..64).flat_map(move |x| (0..64).map(move |z| [x, y, z])))
        .map(|[x, y, z]| BlockPos::new(x, y, z))
        .find(|p| ground.cell(p.x, p.y, p.z).kind == 1)
        .unwrap();
    let tool = BlockTool {
        power: 300,
        damage: 100,
        damage_type: 3,
    };
    let now = Instant::now();
    for hit in 1..=9 {
        let hits = registry
            .hit_blocks(SessionId(1), &[dirt], tool, now)
            .unwrap();
        assert_eq!(hits.worn_out.contains(&dirt), hit == 9, "hit {hit}");
    }

    // The god strike: one change of kind 105, bit 30, the cell's light, and its body.
    let instance = registry.instance_mut(hub).unwrap();
    let at = BlockPos::new(px, py, pz);
    let before = instance.cell_at(at, false).unwrap();
    let told = chevrons::god_strike(instance, [px, py, pz], &data.god_strike);
    assert!(!told.is_empty());
    let cell = instance.cell_at(at, false).unwrap();
    assert_eq!(
        cell,
        Cell {
            kind: 105,
            data: 0x4000_0000,
            light: before.light
        }
    );
    let body = instance.body_at(at).unwrap();
    assert_eq!(&body[..2], &[0x68, 0x33]);
    assert_eq!(&body[2..53], data.god_strike.prefab.as_bytes());
    assert_eq!(body[53..], [0x1E]);
    assert_eq!(chevrons::strike_cell([10.6, 20.4, -3.5]), [11, 20, -3]);
}

/// The owner's archive (`TRV_DELVE_ROOMS`, its folder): every family meets the opening contract
/// under all 8 orientations, and runs on its rooms keep the layout rules of the capture.
#[test]
fn the_archive_rooms_keep_the_captured_layout() {
    let Some(dir) = std::env::var_os("TRV_DELVE_ROOMS") else {
        return;
    };
    let rooms = Arc::new(Rooms::read(std::path::Path::new(&dir)).unwrap());
    let data = &super::super::DelveData::builtin().ground;
    let c = &data.contract;
    assert_eq!(rooms.templates().len(), 36);
    for name in [&data.start_variant.public, &data.start_variant.private] {
        assert_eq!(rooms.named(name).unwrap().class, Class::Start);
    }
    // The tuples the capture's own squares show (gap-2-7 §2.2: T02 (0, 2, 2, 5, 5)).
    assert_eq!(
        rooms.named("turn_02").unwrap().chevron,
        Some([0, 2, 2, 5, 5])
    );
    assert_eq!(
        rooms.named("straight_02").unwrap().chevron,
        Some([5, 5, 7, 7, 7])
    );
    let tuples = rooms
        .templates()
        .iter()
        .filter(|t| t.chevron.is_some())
        .count();
    assert!(tuples >= 20, "{tuples} families show a chevron");
    for template in rooms.templates() {
        for o in Orient::ALL {
            let at = |p: [i32; 3]| template.cell(o.unplace(p)).map(|(kind, _)| kind);
            for face in template.faces.iter().map(|&f| o.face(f)) {
                let plane = |across: i32, y: i32| match face {
                    Face::E => [63, y, across],
                    Face::W => [0, y, across],
                    Face::S => [across, y, 63],
                    Face::N => [across, y, 0],
                    Face::U => [across, 63, y],
                    Face::D => [across, 0, y],
                };
                if face.is_side() {
                    for across in c.side[0] + 1..c.side[1] {
                        for y in c.core_y[0]..=c.core_y[1] {
                            assert_eq!(at(plane(across, y)), Some(0), "{} {o:?}", template.name);
                        }
                        assert_eq!(at(plane(across, c.floor_y)), Some(36), "{}", template.name);
                    }
                } else {
                    for u in c.hole_core[0]..=c.hole_core[1] {
                        for v in c.hole_core[0]..=c.hole_core[1] {
                            assert_eq!(at(plane(u, v)), Some(0), "{} {o:?}", template.name);
                        }
                    }
                }
            }
        }
    }
    let mut exits = BTreeSet::new();
    let mut families = BTreeSet::new();
    for seed in 0..12 {
        let public = seed % 2 == 0;
        let ground = ground_of(
            Arc::clone(&rooms),
            DelveRun {
                mode: if public {
                    DelveKind::Public
                } else {
                    DelveKind::Private
                },
                ..run(seed, 23 + seed as u32)
            },
        );
        for n in 0..2 {
            exits.extend(check_region(&ground, n));
            let index = ground.index(n).unwrap();
            let start = &data.start_variant;
            let want = if public {
                &start.public
            } else {
                &start.private
            };
            assert_eq!(&index.start.block.family, want);
            families.extend(index.blocks.iter().map(|b| b.family.clone()));
            // The deltaliths' places where the capture's stood, in the start's frame (OBSERVED
            // gap-1-8 §4.1: T00 as mods.yaml's places, the S15 variant's in its placed frame):
            // the creatures' one out from their trophy's wall and one down, on the floor.
            let (creatures, others) = sign_places(&ground, n);
            let (t00, t00_others) = t00_places();
            if public {
                assert_eq!(
                    creatures,
                    [[42, 25, 25], [43, 26, 38], [47, 27, 26], [48, 28, 37]]
                );
                assert_eq!(others, [[51, 30, 26], [53, 31, 37]]);
            } else {
                assert_eq!((creatures, others), (t00, t00_others));
            }
        }
    }
    assert_eq!(exits.len(), 5, "{exits:?}");
    assert!(families.len() >= 15, "{} families drawn", families.len());
}

/// Region n's joints on `ground`'s rooms (no dressing): every window and hole core open on both
/// sides, and its placements' families of `set`.
fn check_set_region(ground: &DelveGround, n: u32, set: &str) -> Vec<String> {
    let data = ground.data();
    let region = ground.region(n).unwrap();
    let names: Vec<&str> = (ground.rooms().sets().iter())
        .find(|s| s.key == set)
        .unwrap()
        .templates()
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    let c = &data.contract;
    let placements = &region.placements;
    for (i, pair) in placements.windows(2).enumerate() {
        let (a, b) = (&pair[0], &pair[1]);
        assert!(
            names.contains(&a.template.name.as_str()),
            "{} in {set}",
            a.template.name
        );
        let face = a.out.unwrap();
        for (p, side) in [(a, face), (b, face.opposite())] {
            let o = p.origin;
            let plane = |u: i32, v: i32| match side {
                Face::E => [o[0] + 63, o[1] + v, o[2] + u],
                Face::W => [o[0], o[1] + v, o[2] + u],
                Face::S => [o[0] + u, o[1] + v, o[2] + 63],
                Face::N => [o[0] + u, o[1] + v, o[2]],
                Face::U => [o[0] + u, o[1] + 63, o[2] + v],
                Face::D => [o[0] + u, o[1], o[2] + v],
            };
            let core: Vec<[i32; 2]> = if side.is_side() {
                (c.side[0] + 1..c.side[1])
                    .flat_map(|u| (c.core_y[0]..=c.core_y[1]).map(move |v| [u, v]))
                    .collect()
            } else {
                let r = c.hole_core[0]..=c.hole_core[1];
                r.clone()
                    .flat_map(|u| r.clone().map(move |v| [u, v]))
                    .collect()
            };
            for [u, v] in core {
                let shown = region.shown(plane(u, v), data).unwrap_or_default();
                assert_eq!(
                    shown.kind, 0,
                    "{set} joint {i} {side:?} ({})",
                    p.template.name
                );
            }
        }
    }
    placements.iter().map(|p| p.template.name.clone()).collect()
}

/// The archive's rooms (`TRV_DUNGEON_ARCHIVE`, its `poi` folder; D1c): every room loads into a
/// template, every set holds every class, the default set keeps the capture's layout rules and
/// each mode's start, and a CastleCatastra and a TheDepths tier stand on their own sets, the
/// castle's flat, with their stalactites and the castle's plugins.
#[test]
fn the_dungeon_archive_rooms_make_every_biome_set() {
    let Some(root) = std::env::var_os("TRV_DUNGEON_ARCHIVE") else {
        return;
    };
    let root = std::path::Path::new(&root);
    let all = super::super::DelveData::builtin();
    let every = archive::read_all(root, &all.rooms, &all.ground.contract).unwrap();
    assert_eq!(every.len(), 102, "every room a template");
    let read = archive::read(root, &all.rooms, &all.ground.contract).unwrap();
    assert_eq!((read.files, read.shapes.len()), (102, 102));
    let rooms = Arc::new(read.rooms);
    let keys: Vec<&str> = rooms.sets().iter().map(|s| s.key.as_str()).collect();
    assert_eq!(keys, ["delve", "castle", "depths"]);
    assert_eq!(rooms.set_for("Graveyard").key, "delve");
    assert_eq!(rooms.stamps("Amperium", Slot::Hanger).len(), 4);
    assert!(rooms.stamps("Graveyard", Slot::Hanger).is_empty());
    for stamp in rooms.stamps("CastleCatastra", Slot::Plugin) {
        assert_eq!(
            stamp.objects.len(),
            1,
            "{}: its chest, bench or merchant",
            stamp.name
        );
    }
    // The default set: the capture's rules, each mode's own start.
    let starts = rooms.default_set().starts.clone().unwrap();
    let mut families = BTreeSet::new();
    for seed in 0..6 {
        let (mode, want) = match seed % 3 {
            0 => (DelveKind::Public, &starts.public),
            1 => (DelveKind::Private, &starts.private),
            _ => (DelveKind::Challenge, &starts.challenge),
        };
        let ground = ground_of(
            Arc::clone(&rooms),
            DelveRun {
                mode,
                ..run(seed, 23)
            },
        );
        for n in 0..2 {
            check_region(&ground, n);
            let index = ground.index(n).unwrap();
            assert_eq!(&index.start.block.family, want);
            families.extend(index.blocks.iter().map(|b| b.family.clone()));
            // The deltaliths' places where the capture's stood (as above).
            let (creatures, others) = sign_places(&ground, n);
            let (t00, t00_others) = t00_places();
            match mode {
                // The blueprint's own frame: the capture placed the variant o6, z → 63 − z.
                DelveKind::Public => {
                    assert_eq!(
                        creatures,
                        [[42, 25, 38], [43, 26, 25], [47, 27, 37], [48, 28, 26]]
                    );
                    assert_eq!(others, [[51, 30, 37], [53, 31, 26]]);
                }
                DelveKind::Private => assert_eq!((creatures, others), (t00, t00_others)),
                DelveKind::Challenge => {}
            }
        }
    }
    assert!(families.len() >= 15, "{} families drawn", families.len());
    // A tier of each biome set: its own rooms, the castle's flat with a plugin a path block.
    for (biome, set) in [("CastleCatastra", "castle"), ("TheDepths", "depths")] {
        for seed in 0..4 {
            let look = move |_| dress::TierLook {
                biome: biome.to_owned(),
                level: 3,
                vault: false,
            };
            let ground = ground_of(Arc::clone(&rooms), run(seed, 23)).with_tiers(Arc::new(look));
            assert_eq!(ground.set_of(0).key, set);
            let names = check_set_region(&ground, 0, set);
            assert_eq!(
                names[0],
                rooms.set_for(biome).starts.as_ref().unwrap().private
            );
            let region = ground.region(0).unwrap();
            let dressing = ground.dressing(0).unwrap();
            let slots: usize = region
                .placements
                .iter()
                .map(|p| p.template.plugins.len())
                .sum();
            if set == "castle" {
                assert!(
                    region.placements.iter().all(|p| p.cell[1] == 3),
                    "a flat walk"
                );
                assert!(slots >= 12, "{slots} plugin slots");
            }
            assert_eq!(dressing.objects.len(), slots, "a game object a plugin");
            // Its stalactites over the tag-9 slots: some slot cell stamped.
            let stamped = (region.placements.iter())
                .flat_map(|p| p.anchors())
                .filter(|&(tag, at)| tag == 9 && dressing.cell(at).is_some())
                .count();
            assert!(stamped > 0, "{biome}: no stalactite");
        }
    }
    let depths = rooms
        .set_for("TheDepths")
        .named("depths_south_entrance")
        .unwrap();
    assert!(
        depths.has_bodies(),
        "its collision cells keep their records"
    );
}

/// The capture's families (`TRV_DELVE_ROOMS`) against the archive (`TRV_DUNGEON_ARCHIVE`): each is
/// an archive room in one orientation, anchor for anchor, its box's inside cell for cell but the
/// start structure the cut took for air and the path shades the markers left; so the cut adds
/// none.
#[test]
fn the_capture_families_are_archive_rooms() {
    let (Some(root), Some(cut)) = (
        std::env::var_os("TRV_DUNGEON_ARCHIVE"),
        std::env::var_os("TRV_DELVE_ROOMS"),
    ) else {
        return;
    };
    let all = super::super::DelveData::builtin();
    let root = std::path::Path::new(&root);
    let every = archive::read_all(root, &all.rooms, &all.ground.contract).unwrap();
    let capture = Rooms::read(std::path::Path::new(&cut)).unwrap();
    for family in capture.templates() {
        let (room, o) = (every.iter())
            .find_map(|t| templates::orient_onto(&family.anchors, &t.anchors).map(|o| (t, o)))
            .unwrap_or_else(|| panic!("{}: no archive room", family.name));
        let (mut kinds, mut shades, mut words) = (0, 0, 0);
        for y in 1..63 {
            for z in 1..63 {
                for x in 1..63 {
                    let (Some(a), Some(b)) =
                        (family.cell([x, y, z]), room.cell(o.unplace([x, y, z])))
                    else {
                        kinds +=
                            usize::from(family.cell([x, y, z]) != room.cell(o.unplace([x, y, z])));
                        continue;
                    };
                    let keep = |w: u32| w & !(3 << 27);
                    if a.0 != b.0 {
                        kinds += 1;
                    } else if a.0 == 36 && keep(a.1) != keep(b.1) {
                        shades += 1;
                    } else if keep(a.1) != keep(b.1) {
                        words += 1;
                    }
                }
            }
        }
        let start = family.class == Class::Start;
        eprintln!(
            "{} = {} o{}: kinds {kinds} shades {shades} words {words}",
            family.name,
            room.name,
            o.index()
        );
        assert!(
            kinds <= if start { 1_100 } else { 32 },
            "{}: {kinds} cells",
            family.name
        );
        assert!(
            shades <= 32 && words == 0,
            "{}: {shades} shades, {words} words",
            family.name
        );
    }
    let mut read = archive::read(root, &all.rooms, &all.ground.contract).unwrap();
    let (added, matched) = read.rooms.add_missing(&capture, &read.shapes);
    assert_eq!((added, matched.len()), (0, 36), "the cut adds no shape");
}

/// A room's cells and plugins under each of the 8 orientations (the owner's "decorations sometimes
/// have incorrect rotation"): a wall model's quarter turn turns with its room, mirrored or not, so
/// it still looks away from its wall; air keeps data 0 and a valued kind takes the placement's
/// value; a plugin's piece faces out as its slot faces in the placed room, never mirrored.
#[test]
fn a_room_turns_its_wall_decor_and_plugins_with_it_under_every_orientation() {
    let data = &super::super::DelveData::builtin().ground;
    let mut grid = templates::Grid::new();
    // A wall model by each side wall, looking away from it (OBSERVED: wall +x 3, −x 1, +z 2, −z 0).
    let at = |k: usize| [10 + 8 * k as i32, 20, 30];
    let past = |c: [i32; 3], face: Face| {
        let [dx, _, dz] = face.step();
        [c[0] + dx, c[1], c[2] + dz]
    };
    for (k, face) in Face::SIDES.into_iter().enumerate() {
        let looks = face.opposite().dir().unwrap();
        grid.set(at(k), Some((59, 1 << 24 | looks << 27)));
        grid.set(past(at(k), face), Some((26, 0)));
    }
    grid.set([40, 20, 40], Some((0, 0)));
    let faces = vec![Face::E, Face::W];
    let template = grid.freeze("turns".into(), Class::Straight, faces, 1, Vec::new());
    let template = Arc::new(template.unwrap());
    for orient in Orient::ALL {
        let placement = Placement {
            template: Arc::clone(&template),
            orient,
            cell: [0; 3],
            origin: [0; 3],
            value: 2,
            inward: None,
            out: None,
        };
        for (k, face) in Face::SIDES.into_iter().enumerate() {
            let (model, wall) = (placement.world(at(k)), placement.world(past(at(k), face)));
            let placed = (Face::SIDES.into_iter())
                .find(|&side| past(model, side) == wall)
                .unwrap();
            let cell = placement.cell_at(model, data).unwrap();
            let want = (59, 1, placed.opposite().dir().unwrap());
            let got = (cell.kind, cell.data >> 24 & 7, cell.data >> 27 & 3);
            assert_eq!(
                got, want,
                "{orient:?}, the wall {face:?} of the family frame"
            );
            assert_eq!(placement.cell_at(wall, data).unwrap().data >> 27 & 3, 2);
        }
        let air = placement
            .cell_at(placement.world([40, 20, 40]), data)
            .unwrap();
        assert_eq!((air.kind, air.data), (0, 0));
        // A plugin's piece: its front (+z unturned, the client's turn) where its slot faces.
        for own in 0..4 {
            let slot = (Face::SIDES.into_iter())
                .find(|face| face.dir() == Some(own))
                .unwrap();
            let front = crate::dungeons::turn([0, 0, 1], orient.yaw(own) as u8);
            assert_eq!(
                front,
                orient.face(slot).step(),
                "{orient:?}, a slot turned {own}"
            );
        }
    }
}
