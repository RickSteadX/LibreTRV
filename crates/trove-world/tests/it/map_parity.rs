//! Map parity against the real client (docs/worlds-plan.md step W10): the zone the 103-457 client
//! gave each cell of a world troved made, logged with gdb on `FUN_140947320` while its world map was
//! open (`tests/fixtures/map_parity`), against the port's answer for the same cell
//! ([`trove_world::zones::ZoneLayout::zone_of`]). The fixtures hold troved's own values only: a
//! tier's recipe and a seed of ours, the cells' axial coordinates and the zones' indices in the
//! recipe's order, which is the order of the world definition's zone list.

use std::fs;
use std::path::Path;

use trove_world::worlds::{TierWorld, ZoneLevel};
use trove_world::zones::Hex;

/// A fixture: its world and every cell with the client's zone.
struct Fixture {
    world: TierWorld,
    zones: usize,
    cells: Vec<(Hex, usize)>,
}

fn read(path: &Path) -> Fixture {
    let text = fs::read_to_string(path).unwrap();
    let mut world = None;
    let mut cells = Vec::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words[0] == "world" {
            let value = |key: &str| -> u64 {
                let at = words.iter().position(|word| *word == key).unwrap();
                words[at + 1].parse().unwrap()
            };
            let tier = ZoneLevel::new(u8::try_from(value("tier")).unwrap()).unwrap();
            let made = TierWorld {
                tier,
                seed: u32::try_from(value("seed")).unwrap(),
                recipe: u32::try_from(value("recipe")).unwrap(),
            };
            world = Some((made, usize::try_from(value("zones")).unwrap()));
        } else {
            // One q row: q, its first r, then a base-36 zone digit per cell, `.` for one not asked.
            assert_eq!(words.len(), 3, "{line}");
            let q: i32 = words[0].parse().unwrap();
            let first: i32 = words[1].parse().unwrap();
            for (r, digit) in (first..).zip(words[2].chars()) {
                if digit != '.' {
                    let zone = digit.to_digit(36).unwrap();
                    cells.push((Hex::new(q, r), usize::try_from(zone).unwrap()));
                }
            }
        }
    }
    let (world, zones) = world.unwrap();
    Fixture {
        world,
        zones,
        cells,
    }
}

#[test]
fn the_port_gives_every_cell_the_zone_the_client_gave_it() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/map_parity");
    let mut paths: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    assert!(paths.len() >= 2, "{paths:?}");
    let mut checked = 0;
    for path in paths {
        let fixture = read(&path);
        let layout = fixture.world.layout().unwrap();
        assert_eq!(layout.zones().len(), fixture.zones, "{}", path.display());
        let wrong: Vec<_> = fixture
            .cells
            .iter()
            .filter(|(hex, zone)| layout.zone_of(*hex) != Some(*zone))
            .collect();
        assert!(
            wrong.is_empty(),
            "{}: {} of {} cells differ, first {:?}",
            path.display(),
            wrong.len(),
            fixture.cells.len(),
            &wrong[..wrong.len().min(5)]
        );
        // The map's 217 cells at each of the seven places, and more than one zone.
        assert!(fixture.cells.len() > 1_000, "{}", path.display());
        let distinct: std::collections::BTreeSet<usize> =
            fixture.cells.iter().map(|(_, zone)| *zone).collect();
        assert!(distinct.len() > 3, "{}", path.display());
        checked += fixture.cells.len();
    }
    assert!(checked > 2_000);
}
