//! The synthetic test archive (G0, plan §1.2 "Fixture"): stand-in cave kits in the dungeon
//! archive's layout and names, written with [`blueprint::encode`], and stand-in airlocks, for the
//! tests of a machine without the owner's archive or the install. Made up: no archive file is
//! copied; it follows only the names and facts below.
//!
//! A kit is a box shell in the archive's kit frame, x and z −32 to 31 and y 0 to 63 (OBSERVED
//! gen-c; the template frame is that plus 32 on x and z). Its floor is at y [`FLOOR_Y`]. Its walls
//! and ceiling enclose the cave up to y [`CEILING_Y`], with a door hole of [`DOOR`] on each face its
//! name opens. The name's faces are the archive's: north +z, south −z, east −x, west +x (FACT
//! gap-1-2 C10). The floor carries the slot markers 0x45 to 0x4E and the dress anchors 6, 7 and 8,
//! all of kind [`ANCHOR`].

use std::io;
use std::path::Path;

use libretrv_content::blueprint::{self, Blueprint, BlueprintEntity, Colour, Voxel};

/// The caves' letters, in order.
pub const LETTERS: [char; 3] = ['a', 'b', 'c'];
/// A kit's floor, in its frame (OBSERVED gen-c: the entrance at slot y 3 has its floor at y 216).
pub const FLOOR_Y: i32 = 24;
/// The stand-in kit's ceiling (ours).
pub const CEILING_Y: i32 = 45;
/// A door hole's cells across its face, in the template frame (OBSERVED gen-c: the 26-cell mouth).
pub const DOOR: [i32; 2] = [19, 44];
/// The shell's block kind (OBSERVED: every shell cell of the delve rooms, archive.rs).
pub const SHELL: u16 = 26;
/// The anchor block kind; the colour's blue byte is its code (FACT dungeon.rs TAG).
pub const ANCHOR: u16 = 38;
/// The slot markers' codes (gap-1-2 §6) and the dress anchors' (gen-c).
pub const CODES: [u8; 13] = [
    0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x4B, 0x4C, 0x4D, 0x4E, 6, 7, 8,
];
/// The LED block kind and the sign's (FACT install, gen-c §airlocks).
pub const LED: u16 = 94;
/// The branch sign's block kind (FACT install).
pub const SIGN: u16 = 59;
/// The branch sign's prefab (FACT install).
pub const SIGN_PREFAB: &str = "placeable/deco/geode_sign_branch";

/// Each cave's kits: the folder below `geode/cave_<x>` (empty: the cave's own) and the name after
/// `cave_<x>_`. Every face set the walk can ask for once (the archive's name where it has only a
/// suffixed one), the entrance, the plain ends, the dead ends and two lairs (FACT archive names,
/// gap-1-2 §6).
pub const KITS: [(&str, &str); 32] = [
    ("", "east_south"),
    ("", "east_south_down"),
    ("", "east_south_up"),
    ("", "east_south_up_down"),
    ("", "north_down_shell"),
    ("", "north_east_zigzag"),
    ("", "north_east_south"),
    ("", "north_east_south_down"),
    ("", "north_east_south_up"),
    ("", "north_east_south_up_down"),
    ("", "north_east_south_west"),
    ("", "north_east_south_west_down"),
    ("", "north_east_south_west_up"),
    ("", "north_east_south_west_up_down"),
    ("", "north_south"),
    ("", "north_south_down"),
    ("", "north_south_up"),
    ("", "north_south_up_down"),
    ("", "south_down"),
    ("", "south_up"),
    ("", "south_up_down"),
    ("", "up_down"),
    ("", "west_south_hang"),
    ("", "west_south_down_swirl"),
    ("", "north_east_south_west_entrance"),
    ("", "south"),
    ("", "up"),
    ("", "down"),
    ("", "south_deadend_01"),
    ("", "south_deadend_02"),
    ("lair/orb_00", "south_lair_orb"),
    ("lair/tunnelbridges_00", "down_lair_tunnelbridges_00"),
];

/// The faces a kit's name opens, in name order: its leading words that name one.
#[must_use]
pub fn faces(name: &str) -> Vec<&str> {
    let face = |word: &&str| matches!(*word, "north" | "south" | "east" | "west" | "up" | "down");
    name.split('_').take_while(face).collect()
}

/// Writes the synthetic archive under `dir` (a `poi` folder): `geode/cave_<x>/…` for every
/// letter of [`LETTERS`] and kit of [`KITS`].
///
/// # Errors
///
/// A folder or a file that does not write.
pub fn write_archive(dir: &Path) -> io::Result<()> {
    // The three caves' stand-ins are alike.
    for (folder, name) in KITS {
        let bytes = blueprint::encode(&kit(&faces(name))).map_err(io::Error::other)?;
        for letter in LETTERS {
            let path = dir.join(format!("geode/cave_{letter}")).join(folder);
            std::fs::create_dir_all(&path)?;
            std::fs::write(path.join(format!("cave_{letter}_{name}.blueprint")), &bytes)?;
        }
    }
    Ok(())
}

/// A stand-in kit open on `faces` (archive words).
fn kit(faces: &[&str]) -> Blueprint {
    let open = |face: &str| faces.contains(&face);
    let door = |v: i32| (DOOR[0]..=DOOR[1]).contains(&v);
    let mut cells = Vec::new();
    for a in 0..64 {
        for b in 0..64 {
            // The floor and the ceiling, holed for down and up.
            if !(open("down") && door(a) && door(b)) {
                cells.push([a, FLOOR_Y, b]);
            }
            if !(open("up") && door(a) && door(b)) {
                cells.push([a, CEILING_Y, b]);
            }
        }
        for y in FLOOR_Y + 1..CEILING_Y {
            let hole = |face| open(face) && door(a);
            // Template frame: north z 63, south z 0, east x 0, west x 63.
            for (face, cell) in [
                ("north", [a, y, 63]),
                ("south", [a, y, 0]),
                ("east", [0, y, a]),
                ("west", [63, y, a]),
            ] {
                if !hole(face) {
                    cells.push(cell);
                }
            }
        }
    }
    let grey = Colour {
        r: 0x60,
        g: 0x60,
        b: 0x60,
    };
    let shell = cells.into_iter().map(|p| voxel(p, SHELL, grey));
    // The anchors on the floor, along z 24 and away from the arrival cell (32, 31).
    let anchors = (CODES.iter().zip((20..).step_by(2))).map(|(&code, x)| {
        voxel(
            [x, FLOOR_Y + 1, 24],
            ANCHOR,
            Colour {
                r: 0,
                g: 0,
                b: code,
            },
        )
    });
    Blueprint::from_voxels(shell.chain(anchors), Vec::new())
}

/// A voxel at template-frame cell `p`, in the kit frame.
fn voxel([x, y, z]: [i32; 3], block_type: u16, colour: Colour) -> Voxel {
    Voxel {
        pos: [x - 32, y, z - 32],
        block_type,
        colour,
        flags: 0,
    }
}

/// Stand-in airlocks `e_cave_<x>_airlock_{tier2..5,branch}` for a content pack without the
/// install: each an LED cell of its cave's LED (FACT gap-1-2 §cave tables) and a sign cell at the
/// branch sign's place (−3, 4, −3) (FACT gen-c), each with its prefab's record.
#[must_use]
pub fn airlocks() -> Vec<(String, Blueprint)> {
    let mut out = Vec::new();
    for letter in LETTERS {
        let led = match letter {
            'a' => "placeable/block/led/led_blue_02_1_second",
            'b' => "placeable/block/led/led_yellow_01_1_second",
            _ => "placeable/block/led/led_orange_01_1_second",
        };
        let kinds = ["tier2", "tier3", "tier4", "tier5", "branch"];
        for kind in kinds {
            let cells = [([0, 4, 0], LED, led), ([-3, 4, -3], SIGN, SIGN_PREFAB)];
            let voxels = cells.iter().map(|&(pos, block_type, _)| Voxel {
                pos,
                block_type,
                colour: Colour { r: 0, g: 0, b: 0 },
                flags: 0,
            });
            let entities = (cells.iter())
                .map(|&(pos, _, prefab)| BlueprintEntity {
                    pos,
                    data: record(prefab),
                })
                .collect();
            let name = format!("e_cave_{letter}_airlock_{kind}");
            out.push((name, Blueprint::from_voxels(voxels, entities)));
        }
    }
    out
}

/// An anchor record naming `prefab` in its field 0 ([`BlueprintEntity::prefab_path`]).
fn record(prefab: &str) -> Vec<u8> {
    let len = u8::try_from(prefab.len()).expect("a short prefab path");
    assert!(len < 0x80, "one length byte");
    let mut data = vec![0x08, len];
    data.extend_from_slice(prefab.as_bytes());
    data.push(0x1E);
    data
}

#[cfg(test)]
mod tests {
    use crate::delves::DelveData;
    use crate::delves::ground::archive::{self, RoomsData};
    use crate::delves::ground::templates::Face;

    use super::*;

    /// The archive's face words as the delve reader's faces (FACT gap-1-2 C10).
    fn face(word: &str) -> Face {
        match word {
            "north" => Face::S,
            "south" => Face::N,
            "east" => Face::W,
            "west" => Face::E,
            "up" => Face::U,
            _ => Face::D,
        }
    }

    #[test]
    fn the_fixture_archive_reads_back_with_every_kits_faces() {
        let dir = tempfile::tempdir().unwrap();
        write_archive(dir.path()).unwrap();
        let delve = DelveData::builtin();
        let mut read = 0;
        let mut folders: Vec<&str> = KITS.iter().map(|(folder, _)| *folder).collect();
        folders.dedup();
        for folder in folders {
            let data = RoomsData {
                folder: format!("geode/cave_a/{folder}"),
                ..delve.rooms.clone()
            };
            for room in archive::read_all(dir.path(), &data, &delve.ground.contract).unwrap() {
                let name = room.name.strip_prefix("cave_a_").unwrap();
                let mut want: Vec<Face> = faces(name).into_iter().map(face).collect();
                let mut got = room.faces.clone();
                want.sort();
                got.sort();
                assert_eq!(got, want, "{}", room.name);
                assert!(!room.anchors.is_empty(), "{}", room.name);
                read += 1;
            }
        }
        assert_eq!(read, KITS.len());
        // Caves b and c hold the same kits under their own names.
        for letter in ['b', 'c'] {
            for (folder, name) in KITS {
                let file = format!("geode/cave_{letter}/{folder}/cave_{letter}_{name}.blueprint");
                assert!(dir.path().join(file).is_file());
            }
        }
        let airlocks = airlocks();
        assert_eq!(airlocks.len(), 15);
        let (name, branch) = &airlocks[4];
        assert_eq!(name, "e_cave_a_airlock_branch");
        let back = blueprint::decode(&blueprint::encode(branch).unwrap()).unwrap();
        let sign = back.entities.iter().find(|e| e.pos == [-3, 4, -3]).unwrap();
        assert_eq!(sign.prefab_path(), Some(SIGN_PREFAB));
    }
}
