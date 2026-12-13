//! The cave ground's tests (G3, plan §2 G3 "Tests"; G4 for caves B and C): the tree on each cave's
//! data and the cells on G0's fixture archive; the real kits and the install's prefabs when
//! `TRV_DUNGEON_ARCHIVE` and `TRV_INSTALL` are set.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use libretrv_content::blueprint::{self, Blueprint};
use libretrv_content::kiwi::Cell;

use super::walk::{self, Layout, Role};
use super::*;
use crate::delves::ground::templates::{Face, Orient};

/// Cave A's data.
fn data() -> &'static CaveData {
    GeodeData::builtin().cave('a').unwrap()
}

/// The fixture archive's kits and airlocks under `dir`, every prefab cave `letter` names given a
/// made-up material (the shell the fixture's kind): the install's are the archive test's.
fn fixture_kits(dir: &Path, letter: char) -> CaveKits {
    fixture::write_archive(dir).unwrap();
    let stamps: BTreeMap<String, Arc<Blueprint>> = (fixture::airlocks().into_iter())
        .map(|(name, file)| (name, Arc::new(file)))
        .collect();
    let mut kits = CaveKits::read(dir, &|name| stamps.get(name).cloned()).unwrap();
    let data = GeodeData::builtin().cave(letter).unwrap();
    for (k, path) in data.prefabs().into_iter().enumerate() {
        let kind = if path == data.blocks.shell {
            fixture::SHELL
        } else {
            200 + k as u16
        };
        kits.materials.insert(path, (kind, 1 + k as u32));
    }
    kits
}

/// The structure every tree keeps (plan §2 G3, test 1).
fn check_tree(layout: &Layout, data: &CaveData) {
    assert_eq!(layout.steps.first(), Some(&Face::S), "the first step is +z");
    assert!(
        !layout.steps.contains(&Face::N),
        "the main path never steps −z"
    );
    let last = data.tier.last;
    for tier in 1..=last {
        let rooms = (layout.main.iter())
            .filter(|&&k| layout.rooms[k].tier == tier && layout.rooms[k].role != Role::End)
            .count();
        assert!((15..=16).contains(&rooms), "tier {tier}: {rooms} rooms");
    }
    let end = layout.rooms[*layout.main.last().unwrap()].clone();
    assert_eq!((end.role, end.tier), (Role::End, last));
    let tiers: Vec<_> = layout
        .airlocks
        .iter()
        .filter(|a| a.tier.is_some())
        .collect();
    assert_eq!(tiers.len(), usize::from(last - 1));
    for airlock in tiers {
        assert_eq!(airlock.step, Face::S, "a tier airlock on a +z step");
        let near = layout.rooms[layout.at[&airlock.near]].tier;
        let far = layout.rooms[layout.at[&walk::next(airlock.near, Face::S)]].tier;
        assert_eq!(
            (near + 1, far),
            (airlock.tier.unwrap(), airlock.tier.unwrap())
        );
    }
    for room in &layout.rooms {
        let [low, high] = layout.band(room.tier);
        assert!(
            (low..=high).contains(&room.slot[2]),
            "{room:?} outside its band"
        );
        assert!((layout.cy[0]..=layout.cy[1]).contains(&room.slot[1]));
    }
    let spokes: Vec<_> = layout.arms.iter().filter(|arm| arm.from == 0).collect();
    let headings: BTreeSet<Face> = spokes.iter().map(|arm| arm.steps[0]).collect();
    assert_eq!(headings, BTreeSet::from([Face::W, Face::N, Face::E]));
    for arm in &spokes {
        assert!(
            !arm.steps.contains(&arm.steps[0].opposite()),
            "a spoke steps back"
        );
    }
    for arm in &layout.arms {
        let junction = &layout.rooms[arm.from];
        let end = &layout.rooms[*arm.rooms.last().unwrap()];
        assert_eq!(end.role, Role::End);
        assert_eq!(end.faces.len(), 1, "an end has one exit");
        assert!(
            arm.rooms
                .iter()
                .all(|&k| layout.rooms[k].tier == junction.tier)
        );
        if arm.signed {
            assert!(arm.steps[0].is_side(), "a branch leaves by a side face");
            assert!(
                layout
                    .airlocks
                    .iter()
                    .any(|a| a.tier.is_none() && a.near == junction.slot && a.step == arm.steps[0])
            );
        }
    }
    for tier in 1..=last {
        let signed = (layout.arms.iter())
            .filter(|arm| arm.signed && layout.rooms[arm.from].role != Role::Spoke)
            .filter(|arm| layout.rooms[arm.from].tier == tier)
            .count();
        assert!(signed <= 5, "tier {tier}: {signed} branches");
    }
}

/// Over 200 seeds of cave `data`'s tree, each checked: the main path's P(+z | +z) and P(+z | another
/// step), its airlock steps included, each within 0.06 of the cave's targets.
fn check_walk(data: &CaveData) {
    let (mut after_z, mut z_after_z, mut after_other, mut z_after_other) = (0.0, 0.0, 0.0, 0.0);
    for seed in 0..200 {
        let layout = walk::layout(data, seed);
        check_tree(&layout, data);
        for pair in layout.steps.windows(2) {
            let z = f64::from(u8::from(pair[1] == Face::S));
            if pair[0] == Face::S {
                (after_z, z_after_z) = (after_z + 1.0, z_after_z + z);
            } else {
                (after_other, z_after_other) = (after_other + 1.0, z_after_other + z);
            }
        }
    }
    let targets = &data.walk.targets;
    let shares = [z_after_z / after_z, z_after_other / after_other];
    let letter = &data.letter;
    assert!(
        (shares[0] - targets.z_after_z).abs() <= 0.06,
        "{letter}: {shares:?}"
    );
    assert!(
        (shares[1] - targets.z_after_other).abs() <= 0.06,
        "{letter}: {shares:?}"
    );
}

#[test]
fn the_tree_walks_tiers_spokes_and_branches_by_the_caves_data() {
    let data = data();
    check_walk(data);

    // On the fixture: the same seed gives the same cells; every room takes a kit that opens its
    // faces, an end a one-exit kit and one hoard.
    let dir = tempfile::tempdir().unwrap();
    let kits = fixture_kits(dir.path(), 'a');
    let built = [7, 7, 8].map(|seed| CaveGround::build(&kits, 'a', seed));
    let digest = |built: &Built| {
        let mut all = Vec::new();
        for room in built.sites.rooms.iter().step_by(4) {
            let origin = [room.slot[0] * 64 + 32, room.slot[2] * 64 + 16];
            all.extend(
                column(&built.ground, origin)
                    .unwrap()
                    .encode(true, &[])
                    .unwrap(),
            );
        }
        crate::delves::ground::hash(&all.iter().map(|&b| u64::from(b)).collect::<Vec<_>>())
    };
    assert_eq!(digest(&built[0]), digest(&built[1]));
    assert_ne!(digest(&built[0]), digest(&built[2]));
    let ground = &built[0].ground;
    let layout = ground.layout().unwrap();
    for room in &layout.rooms {
        let placed = ground
            .placed(room.slot)
            .unwrap_or_else(|| panic!("no kit for {room:?}"));
        let mut faces: Vec<Face> = (placed.kit.faces.iter())
            .map(|&f| placed.orient.face(f))
            .collect();
        let mut want = room.faces.clone();
        faces.sort();
        want.sort();
        if room.role == Role::Entrance {
            assert_eq!(placed.orient, Orient::ALL[0]);
        } else {
            assert_eq!(faces, want, "{room:?}");
        }
        assert_eq!(room.role == Role::End, placed.end.is_some());
        if let Some(end) = placed.end {
            assert!(end.hoard.is_some(), "one hoard an end");
            assert!(!end.egg || room.tier >= data.ends.egg.from_tier);
        }
    }
    let tiers = &built[0].tiers;
    for room in &layout.rooms {
        let centre = [0, 1, 2].map(|a| (room.slot[a] * 64 + 32) as f32);
        assert_eq!(tiers.tier_of(centre), room.tier);
    }
}

/// The air rule in the columns of some of `sites`' spawners: no stone between room cells, cave
/// air only between them; no spawner in any column's cells or records (plan §2 G3, test 2).
fn check_air(ground: &CaveGround, sites: &CaveSites, data: &CaveData) {
    let room_kind = |c: Cell| data.blocks.room_kinds.contains(&c.kind) || c.kind == data.ore.kind;
    let mut origins = BTreeSet::new();
    for site in sites.spawners.iter().step_by(37) {
        origins.insert([site.pos[0] as i32 & !15, site.pos[2] as i32 & !15]);
    }
    for origin in origins {
        let col = column(ground, origin).unwrap();
        for k in 0..16 {
            let records = col.records(k).unwrap_or_default();
            for record in &records.block_entities {
                let text = String::from_utf8_lossy(&record.body);
                assert!(!text.contains("npc/discovery"), "a spawner in a column");
            }
            assert!(records.entities.is_empty());
        }
        for x in 0..16 {
            for z in 0..16 {
                let cells: Vec<Cell> = (0..256).map(|y| col.cell(x, y, z).unwrap()).collect();
                for (y, c) in cells
                    .iter()
                    .enumerate()
                    .take(data.blocks.stone.top as usize + 1)
                {
                    let below = cells[..y].iter().any(|&c| room_kind(c));
                    let above = cells[y + 1..].iter().any(|&c| room_kind(c));
                    if c.kind == data.blocks.stone.kind {
                        assert!(
                            !(below && above),
                            "stone inside a room at {origin:?} {x} {y} {z}"
                        );
                    }
                    if c.kind == 0 && c.data == 0 {
                        assert!(below && above, "cave air outside a room");
                    }
                }
                assert!(cells.iter().all(|c| c.kind != 80));
            }
        }
    }
}

/// The faces a kit placed by `orient` opens, read through its cells at the doors' middle.
fn open_faces(kit: &kits::Kit, orient: Orient) -> BTreeSet<Face> {
    let probes = [
        (Face::E, [63, 30, 32]),
        (Face::W, [0, 30, 32]),
        (Face::S, [32, 30, 63]),
        (Face::N, [32, 30, 0]),
        (Face::U, [32, fixture::CEILING_Y, 32]),
        (Face::D, [32, fixture::FLOOR_Y, 32]),
    ];
    (probes.into_iter())
        .filter(|&(_, q)| kit.template.cell(orient.unplace(q)).is_none())
        .map(|(face, _)| face)
        .collect()
}

#[test]
fn rooms_are_turned_aired_protected_and_dressed_on_the_fixture() {
    let dir = tempfile::tempdir().unwrap();
    let kits = fixture_kits(dir.path(), 'a');
    let data = data();

    // A kit named {north, east} opens exactly trvd's {S, W}, each transform those faces moved.
    let kit = &kits.kits["cave_a_north_east_zigzag"];
    assert_eq!(
        open_faces(kit, Orient::ALL[0]),
        BTreeSet::from([Face::S, Face::W])
    );
    for orient in Orient::ALL {
        let want = BTreeSet::from([orient.face(Face::S), orient.face(Face::W)]);
        assert_eq!(open_faces(kit, orient), want, "{orient:?}");
    }

    let built = CaveGround::build(&kits, 'a', 11);
    let ground = built.ground.with_shell(ShellTemplate::blank());
    // The arrival stands in the entrance's air on its protected floor.
    let [x, y, z] = [32, 217, 31];
    assert_eq!(cell(&ground, [x, y, z]).kind, 0);
    let floor = cell(&ground, [x, y - 1, z]);
    assert_eq!((floor.kind, floor.data >> 29 & 3), (fixture::SHELL, 3));
    let entrance = data.entrance.slot.map(|v| v * 64);
    for (dx, dy, dz) in [(0, 24, 0), (17, 45, 40), (63, 30, 5), (2, 30, 0)] {
        let p = [entrance[0] + dx, entrance[1] + dy, entrance[2] + dz];
        let c = cell(&ground, p);
        assert!(c.kind == 0 || c.data >> 29 & 3 == 3, "{p:?} {c:?}");
    }

    // The air rule in every column of the dressed rooms; no spawner in any column's cells or
    // records; turrets face out of their walls.
    check_air(&ground, &built.sites, data);
    let turret = kits.materials[&data.turrets.prefab];
    assert!(!built.sites.turrets.is_empty());
    for site in &built.sites.turrets {
        let c = cell(&ground, site.cell);
        assert_eq!((c.kind, c.data & 0xFF_FFFF), turret);
        assert_eq!(c.data >> 24 & 7, data.walls.bits);
        assert_eq!(c.data >> 27 & 3, u32::from(site.facing));
        let ahead = [Face::S, Face::E, Face::N, Face::W][usize::from(site.facing)].step();
        let [x, y, z] = site.cell;
        let behind = cell(&ground, [x - ahead[0], y, z - ahead[2]]);
        assert!(behind.kind != 0, "a turret's wall behind it");
    }
    // Every site's room is a dressed one; the per-room quotas hold.
    let normal = (built.sites.rooms.iter())
        .filter(|room| matches!(room.role.as_str(), "main" | "spoke" | "branch"))
        .count();
    assert!(built.sites.spawners.len() <= normal * 52 + 52 * 60);
    assert!(
        built
            .sites
            .spawners
            .iter()
            .all(|s| s.pos[0] - s.pos[0].floor() == 0.5)
    );
}

/// A decoration on a wall (the branch trail, a wall plant, a turret) carries the walls' bits
/// 24-26 and faces out of the wall behind it, as the official cells do; a kit's fake air is air.
#[test]
fn wall_decorations_stand_on_their_walls_and_fake_air_is_air() {
    let dir = tempfile::tempdir().unwrap();
    let kits = fixture_kits(dir.path(), 'a');
    let data = data();
    let built = CaveGround::build(&kits, 'a', 11);
    let ground = built.ground.with_shell(ShellTemplate::blank());
    let trail = data.roles.branch.trail.unwrap();
    let wallflowers = kits.materials[&format!("{}wallflowers", data.plants.prefix)];
    let daydrop = kits.materials[&format!("{}daydrop", data.plants.prefix)];
    let (mut trails, mut walled, mut hung) = (0, 0, 0);
    for room in &built.sites.rooms {
        let [sx, sy, sz] = room.slot.map(|v| v * 64);
        for ox in (sx..sx + 64).step_by(16) {
            for oz in (sz..sz + 64).step_by(16) {
                let col = column(&ground, [ox, oz]).unwrap();
                for (x, y, z) in (0..16)
                    .flat_map(|x| (sy..sy + 64).flat_map(move |y| (0..16).map(move |z| (x, y, z))))
                {
                    let c = col.cell(x, y as usize, z).unwrap();
                    let material = (c.kind, c.data & 0xFF_FFFF);
                    let on_wall = material == (trail.kind, trail.value) || material == wallflowers;
                    let p = [ox + x as i32, y, oz + z as i32];
                    if material == daydrop {
                        hung += 1;
                        assert_eq!(c.data >> 24 & 7, 0, "{p:?}");
                        assert_ne!(cell(&ground, [p[0], p[1] + 1, p[2]]).kind, 0, "{p:?}");
                    }
                    if !on_wall {
                        continue;
                    }
                    trails += usize::from(material.0 == trail.kind);
                    walled += usize::from(material == wallflowers);
                    assert_eq!(c.data >> 24 & 7, data.walls.bits, "{p:?}");
                    let ahead = [Face::S, Face::E, Face::N, Face::W][(c.data >> 27 & 3) as usize];
                    let [dx, _, dz] = ahead.step();
                    let behind = cell(&ground, [p[0] - dx, p[1], p[2] - dz]);
                    assert_ne!(behind.kind, 0, "{p:?}: its wall behind it");
                }
            }
        }
    }
    assert!(
        trails > 0 && walled > 0 && hung > 0,
        "{trails} {walled} {hung}"
    );

    // A kit cell of a fake-air kind is not written: the kit leaves air there.
    let at = [10, fixture::FLOOR_Y + 1, 10];
    let voxel = |[x, y, z]: [i32; 3], block_type| blueprint::Voxel {
        pos: [x - 32, y, z - 32],
        block_type,
        colour: blueprint::Colour { r: 0, g: 0, b: 0 },
        flags: 0,
    };
    let floor = (0..64).flat_map(|x| (0..64).map(move |z| [x, fixture::FLOOR_Y, z]));
    let roof = (0..64).flat_map(|x| (0..64).map(move |z| [x, fixture::CEILING_Y, z]));
    let voxels = (floor.chain(roof).map(|p| voxel(p, fixture::SHELL)))
        .chain([voxel(at, data.kits.fake_air[0])]);
    let file = Blueprint::from_voxels(voxels, Vec::new());
    let kit = kits::Kit::new("cave_a_north_south", &file, data).unwrap();
    assert_eq!(kit.template.cell(at), None);
    assert!(kit.is_air(at));
}

/// The archive's kits (`TRV_DUNGEON_ARCHIVE`) with the install's stamps and materials
/// (`TRV_INSTALL`); `None` (the test skipped) when either is unset.
fn archive_kits() -> Option<CaveKits> {
    let (Ok(archive), Ok(install)) = (
        std::env::var("TRV_DUNGEON_ARCHIVE"),
        std::env::var("TRV_INSTALL"),
    ) else {
        eprintln!("skipped: TRV_DUNGEON_ARCHIVE and TRV_INSTALL unset");
        return None;
    };
    let install = libretrv_content::Install::open(&install).unwrap();
    let airlock = |name: &str| {
        let bytes = install.read(&format!("blueprints/{name}.blueprint")).ok()?;
        blueprint::decode(&bytes).ok().map(Arc::new)
    };
    let prefab = |path: &str| {
        install
            .read(&format!("prefabs/{path}.binfab"))
            .ok()
            .map(|b| b.to_vec())
    };
    let kits = CaveKits::read(Path::new(&archive), &airlock)
        .unwrap()
        .with_materials(&prefab);
    Some(kits)
}

/// Cave A on the archive's kits and the install's airlocks and prefabs.
#[test]
fn cave_a_on_the_archive_and_the_install() {
    let Some(kits) = archive_kits() else {
        return;
    };
    let data = data();
    assert_eq!(kits.of('a').count(), 43);
    for name in data.stamp_names() {
        assert!(kits.airlocks.contains_key(&name), "{name}");
    }
    for path in data.prefabs() {
        assert!(kits.materials.contains_key(&path), "{path}");
    }
    let built = CaveGround::build(&kits, 'a', 3);
    let ground = built.ground.with_shell(ShellTemplate::blank());
    assert!(built.sites.rooms.iter().all(|room| !room.kit.is_empty()));
    let dirt = kits.materials[&data.blocks.dirt];
    let shell = kits.materials[&data.blocks.shell];
    // Dirt and shell as their prefabs place them, the shell protected; a tier airlock's LEDs.
    let first = ground.layout().unwrap().airlocks[0];
    let [sx, sy, sz] = first.near.map(|v| v * 64);
    let (mut dirts, mut shells, mut leds) = (0, 0, 0);
    for ox in (sx..sx + 64).step_by(16) {
        for oz in (sz..sz + 80).step_by(16) {
            let col = column(&ground, [ox, oz]).unwrap();
            for (x, y, z) in
                (0..16).flat_map(|x| (0..256).flat_map(move |y| (0..16).map(move |z| (x, y, z))))
            {
                let c = col.cell(x, y, z).unwrap();
                if c.kind == dirt.0 {
                    assert_eq!(c.data & 0xFF_FFFF, dirt.1);
                    dirts += 1;
                }
                if c.kind == shell.0 {
                    assert_eq!((c.data & 0xFF_FFFF, c.data >> 29 & 3), (shell.1, 3));
                    shells += 1;
                }
                let near_face = (sx + 24..sx + 40).contains(&(ox + x as i32))
                    && (sy + 24..sy + 40).contains(&(y as i32))
                    && (sz + 56..sz + 70).contains(&(oz + z as i32));
                leds += usize::from(c.kind == 94 && near_face);
            }
        }
    }
    assert!(dirts > 1000 && shells > 1000, "{dirts} {shells}");
    assert_eq!(leds, 3, "the tier-2 airlock's 2N − 1 LEDs");
    // Normal rooms hold their quotas.
    let coins = built.sites.coins.len();
    let rooms = built.sites.rooms.len();
    assert!(coins >= rooms * 10, "{coins} coins in {rooms} rooms");
    let turret = kits.materials[&data.turrets.prefab];
    for site in &built.sites.turrets {
        let c = cell(&ground, site.cell);
        assert_eq!((c.kind, c.data & 0xFF_FFFF), turret);
    }
}

/// Whether `body` is the block-entity body that names `prefab` (its record first).
fn names(body: Option<&Arc<[u8]>>, prefab: &str) -> bool {
    body.is_some_and(|body| body.starts_with(&crate::delves::ground::dress::record(0x68, prefab)))
}

/// Cave `letter` (B or C, plan §2 G4 "Tests") on its own data and G0's fixture: its own prefabs and
/// stamps; its walk's +z shares, tiers and air; its lights by role; its coins and turrets by tier;
/// over 500 ends its hoard shares within 0.07 of its weights, its plant hoards' own counts and
/// lairs from its own list; over 200 rooms its critter species within 0.05 of its weights.
fn own_terms(letter: char) {
    let data = GeodeData::builtin().cave(letter).unwrap();
    assert_eq!(data.letter, letter.to_string());
    assert_eq!(
        data.blocks.dirt,
        format!("placeable/block/natural/geodecave{letter}dirt")
    );
    assert_eq!(
        data.blocks.shell,
        format!("placeable/block/natural/geodecave{letter}indestructible")
    );
    for name in data.stamp_names() {
        let own = [
            format!("e_cave_{letter}_"),
            format!("e_geode_cave_{letter}_"),
        ];
        assert!(own.iter().any(|p| name.starts_with(p.as_str())), "{name}");
    }
    // The turret and the flowers are of the cave's own colour, no other cave's.
    let colour = (data.turrets.prefab.rsplit_once("_wall").unwrap().1).to_owned();
    assert!(
        data.spawners
            .flowers
            .prefab
            .ends_with(&format!("_{colour}cave"))
    );
    for other in GeodeData::builtin()
        .caves
        .iter()
        .filter(|c| c.letter != data.letter)
    {
        assert_ne!(other.turrets.prefab, data.turrets.prefab);
        assert_ne!(other.roles.branch.trail, data.roles.branch.trail);
    }
    check_walk(data);

    let dir = tempfile::tempdir().unwrap();
    let kits = fixture_kits(dir.path(), letter);
    let (main, branch) = (&data.roles.main, &data.roles.branch);
    let kind_of = |prefab: &str| kits.materials[prefab].0;
    let mut hoards: BTreeMap<&str, f64> = BTreeMap::new();
    let mut species: BTreeMap<String, f64> = BTreeMap::new();
    let (mut ends, mut rooms) = (0, 0);
    for seed in 0..60 {
        if ends >= 500 && rooms >= 200 {
            break;
        }
        let built = CaveGround::build(&kits, letter, seed);
        let ground = built.ground.with_shell(ShellTemplate::blank());
        let layout = ground.layout().unwrap();
        if seed == 0 {
            check_air(&ground, &built.sites, data);
        }
        for room in layout
            .rooms
            .iter()
            .filter(|room| room.role != Role::Entrance)
        {
            let placed = ground.placed(room.slot).unwrap();
            rooms += 1;
            // A main or spoke room carries the main light only, a branch room the branch's.
            let (lit, unlit) = if room.signed {
                (branch, main)
            } else {
                (main, branch)
            };
            let bodies: Vec<_> = placed
                .puts
                .values()
                .map(|(_, body)| body.as_ref())
                .collect();
            assert!(
                bodies.iter().any(|body| names(*body, &lit.prefab)),
                "{room:?}"
            );
            assert!(
                !bodies.iter().any(|body| names(*body, &unlit.prefab)),
                "{room:?}"
            );
            for (cell, body) in placed.puts.values() {
                if names(body.as_ref(), &lit.prefab) {
                    assert_eq!(cell.data & 0xFF_FFFF, lit.value.unwrap());
                }
            }
            let Some(end) = placed.end else {
                continue;
            };
            ends += 1;
            let name = placed.kit.name.split_at(7).1;
            if name.contains("_lair") {
                assert!(data.ends.lairs.iter().any(|lair| lair == name), "{name}");
            }
            let hoard = match end.hoard.unwrap() {
                ends::Hoard::Ore => "ore",
                ends::Hoard::Crystals => "crystals",
                ends::Hoard::Plants => {
                    let counts = &data.hoard.plant_counts[usize::from(room.tier) - 1];
                    for (plant, &n) in counts {
                        let kind = kind_of(&format!("{}{plant}", data.plants.prefix));
                        let laid = placed.puts.values().filter(|(c, _)| c.kind == kind).count();
                        assert!(laid >= n as usize, "{plant}: {laid} of {n}");
                    }
                    "plants"
                }
            };
            *hoards.entry(hoard).or_default() += 1.0;
        }
        for site in built.sites.spawners.iter().filter(|site| !site.flower) {
            let name = site.prefab.strip_prefix(&data.spawners.critters.prefix);
            *species.entry(name.unwrap().to_owned()).or_default() += 1.0;
        }
        if seed > 0 {
            continue;
        }
        // Coins and turrets of the normal rooms by tier: C's 18 hidden coins a tier-1 room.
        let slot_of = |p: [i32; 3]| p.map(|v| v.div_euclid(64));
        let mut hidden: BTreeMap<[i32; 3], u32> = BTreeMap::new();
        for coin in &built.sites.coins {
            if coin.prefab == data.coins.hidden.prefab {
                *hidden.entry(slot_of(coin.cell)).or_default() += 1;
            }
        }
        let mut turrets: BTreeMap<[i32; 3], u32> = BTreeMap::new();
        for site in &built.sites.turrets {
            *turrets.entry(slot_of(site.cell)).or_default() += 1;
        }
        for room in &layout.rooms {
            if matches!(room.role, Role::Entrance | Role::End) {
                continue;
            }
            let at = |map: &BTreeMap<[i32; 3], u32>| map.get(&room.slot).copied().unwrap_or(0);
            assert_eq!(at(&hidden), data.coins.hidden.at(room.tier), "{room:?}");
            let quota = data.turrets.by_tier[usize::from(room.tier) - 1];
            assert_eq!(at(&turrets), quota, "{room:?}");
        }
    }
    assert!(ends >= 500 && rooms >= 200, "{ends} ends, {rooms} rooms");
    let shares = |counts: &BTreeMap<String, f64>| {
        let sum: f64 = counts.values().sum();
        (counts.iter())
            .map(|(k, v)| (k.clone(), v / sum))
            .collect::<BTreeMap<_, _>>()
    };
    let weights = shares(&data.ends.hoards);
    let seen = shares(&hoards.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect());
    for (hoard, weight) in &weights {
        let share = seen.get(hoard).copied().unwrap_or(0.0);
        assert!((share - weight).abs() <= 0.07, "{letter} {hoard}: {seen:?}");
    }
    let weights = shares(&data.spawners.critters.species);
    let seen = shares(&species);
    assert_eq!(
        seen.keys().collect::<Vec<_>>(),
        weights.keys().collect::<Vec<_>>()
    );
    for (name, weight) in &weights {
        assert!(
            (seen[name] - weight).abs() <= 0.05,
            "{letter} {name}: {seen:?}"
        );
    }
}

#[test]
fn sunken_sunvault_grows_on_its_own_terms() {
    own_terms('b');
}

#[test]
fn verdant_veins_grows_on_its_own_terms() {
    own_terms('c');
    // C's main and spoke rooms are lit by the dim white taglight; it names no plain white one.
    let data = GeodeData::builtin().cave('c').unwrap();
    assert_eq!(data.roles.main.prefab, "placeable/deco/taglight_white_dim");
    assert!(
        !data
            .prefabs()
            .contains(&"placeable/deco/taglight_white".to_owned())
    );
}

/// Caves B and C on the archive's kits and the install's airlocks and prefabs.
#[test]
fn caves_b_and_c_on_the_archive_and_the_install() {
    let Some(kits) = archive_kits() else {
        return;
    };
    // FACT install.md §5: dirt kind 1 variant 14 / 15, shell kind 26, turret kind 155 variant 8 / 7.
    let caves = [
        ('b', 47, (1, 14), (26, 0x4E_1727), (155, 8)),
        ('c', 45, (1, 15), (26, 0x13_404F), (155, 7)),
    ];
    for (letter, count, dirt, shell, turret) in caves {
        let data = GeodeData::builtin().cave(letter).unwrap();
        assert_eq!(kits.of(letter).count(), count);
        for name in data.stamp_names() {
            assert!(kits.airlocks.contains_key(&name), "{name}");
        }
        for path in data.prefabs() {
            assert!(kits.materials.contains_key(&path), "{path}");
        }
        for lair in &data.ends.lairs {
            assert!(kits.of(letter).any(|(name, _)| name == lair), "{lair}");
        }
        let material = |prefab: &str| kits.materials[prefab];
        assert_eq!(material(&data.blocks.dirt), dirt);
        assert_eq!(material(&data.blocks.shell), shell);
        assert_eq!(material(&data.turrets.prefab), turret);
        let built = CaveGround::build(&kits, letter, 3);
        let ground = built.ground.with_shell(ShellTemplate::blank());
        let layout = ground.layout().unwrap();
        let (mut lit, mut white) = (0, 0);
        for room in &layout.rooms {
            let placed = ground
                .placed(room.slot)
                .unwrap_or_else(|| panic!("{room:?}"));
            let name = placed.kit.name.split_at(7).1;
            if room.role == Role::End && name.contains("_lair") {
                assert!(data.ends.lairs.iter().any(|lair| lair == name), "{name}");
            }
            if room.signed || room.role == Role::Entrance {
                continue;
            }
            for (cell, body) in placed.puts.values() {
                if names(body.as_ref(), &data.roles.main.prefab) {
                    assert_eq!(cell.data & 0xFF_FFFF, data.roles.main.value.unwrap());
                    lit += 1;
                }
                white += usize::from(names(body.as_ref(), "placeable/deco/taglight_white"));
            }
        }
        assert!(lit > 0, "{letter}: no main light");
        if letter == 'c' {
            assert_eq!(white, 0, "C's main path is lit dim");
        }
        for site in &built.sites.turrets {
            let c = cell(&ground, site.cell);
            assert_eq!((c.kind, c.data & 0xFF_FFFF), turret);
        }
    }
}
