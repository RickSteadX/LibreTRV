//! How far the game's blueprints' colours land from their nearest catalog block
//! ([`BlockCatalog::nearest`], docs/research/s9-map-columns.md section 13). Install-backed and
//! counts only: the `e_` environment pieces by default, every blueprint in the ignored test.
//!
//! ```sh
//! TROVE_INSTALL=... cargo test --release -p trove-world --test it blueprint_colours -- --nocapture
//! TROVE_INSTALL=... cargo test --release -p trove-world --test it blueprint_colours -- --ignored --nocapture
//! ```

use std::collections::BTreeMap;

use trove_content::Install;
use trove_content::blueprint;
use trove_content::tables::ANCHOR_TYPES;
use trove_world::{BlockCatalog, WorldContent, colour_distance, voxel_material};

use crate::common::install_root;

/// The kinds a stamp leaves out, as troved's stamp module: the anchors and the internal markers
/// (38 trigger, 39 deco placeholder).
fn skipped(block_type: u16) -> bool {
    ANCHOR_TYPES.contains(&i64::from(block_type)) || matches!(block_type, 38 | 39)
}

/// Blueprint types whose stored colour is the real one (P4: 18, 21, 24, 54, 55, 56; 28 has real
/// colours too). Every other type holds a dark placeholder or a variant number.
fn coloured(block_type: u16) -> bool {
    matches!(block_type, 18 | 21 | 24 | 28 | 54 | 55 | 56)
}

/// Upper bounds of the distance buckets.
const BUCKETS: [f64; 7] = [0.0, 10.0, 25.0, 50.0, 100.0, 200.0, f64::INFINITY];

#[derive(Default)]
struct Tally {
    files: usize,
    voxels: u64,
    skipped: u64,
    unmapped: u64,
    same_type: u64,
    stand_in: u64,
    /// Distances of the coloured voxels, as integers (for percentiles).
    distances: Vec<u32>,
    buckets: [u64; BUCKETS.len()],
    /// Per blueprint type: voxels, same-type matches.
    by_type: BTreeMap<u16, (u64, u64)>,
    /// Distances of the coloured voxels by the family of the block they got (its type, flags).
    by_family: BTreeMap<(i64, i64), Vec<u32>>,
    /// What if: distances to the nearest of every catalog entry with a real colour, whatever its
    /// type (the colour, metal, glass, glow and indestructible blocks).
    any_colour: Vec<u32>,
}

/// The catalog's entries with a real colour: types 18, 24, 26 and 55 (module docs of the catalog).
fn palette_colours(blocks: &BlockCatalog) -> Vec<[u8; 3]> {
    blocks
        .iter()
        .filter_map(|entry| blocks.material(entry.id))
        .filter(|material| matches!(material.block_type, 18 | 24 | 26 | 55))
        .map(|material| {
            let [_, _, _, _, _, r, g, b] = material.value.to_be_bytes();
            [r, g, b]
        })
        .collect()
}

fn measure(install: &Install, blocks: &BlockCatalog, pattern: &str) -> Tally {
    let mut tally = Tally::default();
    // Distinct materials repeat a lot; remember their answer.
    let mut memo = BTreeMap::new();
    let mut any_memo = BTreeMap::new();
    let colours = palette_colours(blocks);
    for entry in install.entries(pattern).unwrap() {
        let data = install.read_entry(entry).unwrap();
        if data.is_empty() {
            continue;
        }
        let Ok(decoded) = blueprint::decode(&data) else {
            panic!("every blueprint of the install decodes (trove-content's install test)");
        };
        tally.files += 1;
        for voxel in &decoded.voxels {
            tally.voxels += 1;
            if skipped(voxel.block_type) {
                tally.skipped += 1;
                continue;
            }
            let material = voxel_material(voxel);
            let key = (material.block_type, material.flags, material.value);
            let Some(nearest) = *memo.entry(key).or_insert_with(|| blocks.nearest(material)) else {
                tally.unmapped += 1;
                continue;
            };
            let kind = tally.by_type.entry(voxel.block_type).or_default();
            kind.0 += 1;
            if nearest.same_type {
                tally.same_type += 1;
                kind.1 += 1;
            } else {
                tally.stand_in += 1;
            }
            if coloured(voxel.block_type) {
                let bucket = BUCKETS
                    .iter()
                    .position(|&bound| nearest.distance <= bound)
                    .unwrap();
                tally.buckets[bucket] += 1;
                let distance = nearest.distance.round() as u32;
                tally.distances.push(distance);
                let family = blocks
                    .material(nearest.id)
                    .map(|m| (m.block_type, m.flags))
                    .unwrap_or_default();
                tally.by_family.entry(family).or_default().push(distance);
                let rgb = [voxel.colour.r, voxel.colour.g, voxel.colour.b];
                let any = *any_memo.entry(rgb).or_insert_with(|| {
                    colours
                        .iter()
                        .map(|&other| colour_distance(rgb, other))
                        .fold(f64::INFINITY, f64::min)
                });
                tally.any_colour.push(any.round() as u32);
            }
        }
    }
    tally.distances.sort_unstable();
    tally.any_colour.sort_unstable();
    for distances in tally.by_family.values_mut() {
        distances.sort_unstable();
    }
    tally
}

fn percentile(sorted: &[u32], share: f64) -> u32 {
    if sorted.is_empty() {
        return 0;
    }
    let at = ((sorted.len() - 1) as f64 * share).round() as usize;
    sorted[at]
}

fn report(name: &str, tally: &Tally) {
    let mapped = tally.same_type + tally.stand_in;
    println!(
        "{name}: {} blueprints, {} voxels: {} left out (anchors, markers), {} mapped ({} to a \
         block of their own type, {} to a family stand-in), {} unmapped",
        tally.files,
        tally.voxels,
        tally.skipped,
        mapped,
        tally.same_type,
        tally.stand_in,
        tally.unmapped
    );
    let coloured = tally.distances.len();
    println!(
        "  coloured voxels {coloured}: redmean distance median {}, p75 {}, p90 {}, p99 {}, max {}",
        percentile(&tally.distances, 0.5),
        percentile(&tally.distances, 0.75),
        percentile(&tally.distances, 0.9),
        percentile(&tally.distances, 0.99),
        tally.distances.last().copied().unwrap_or(0)
    );
    let mut lower = 0.0;
    for (bound, count) in BUCKETS.iter().zip(tally.buckets) {
        println!("    ({lower}, {bound}]: {count}");
        lower = *bound;
    }
    for ((block_type, flags), distances) in &tally.by_family {
        println!(
            "  to type {block_type} flags {flags}: {} voxels, median {}, p90 {}, max {}",
            distances.len(),
            percentile(distances, 0.5),
            percentile(distances, 0.9),
            distances.last().copied().unwrap_or(0)
        );
    }
    println!(
        "  what if any coloured entry: median {}, p90 {}, p99 {}",
        percentile(&tally.any_colour, 0.5),
        percentile(&tally.any_colour, 0.9),
        percentile(&tally.any_colour, 0.99)
    );
    for (kind, (voxels, same)) in &tally.by_type {
        println!("  type {kind}: {voxels} voxels, {same} to their own type");
    }
}

fn content() -> Option<(Install, WorldContent)> {
    let root = install_root()?;
    let install = Install::open(&root).unwrap();
    let content = WorldContent::from_install(&install, "en").unwrap();
    Some((install, content))
}

#[test]
fn environment_pieces_map_to_catalog_blocks() {
    let Some((install, content)) = content() else {
        return;
    };
    let tally = measure(&install, &content.blocks, "blueprints/**/e_*.blueprint");
    report("e_ blueprints", &tally);
    // The owner's check stamps this one (docs/showcase.md, verification).
    report(
        "e_f_castle_01",
        &measure(
            &install,
            &content.blocks,
            "blueprints/e_f_castle_01.blueprint",
        ),
    );
    assert!(tally.files > 0);
    // Every kind a stamp places finds a block: its own type or its family's.
    assert_eq!(tally.unmapped, 0);
    // The terrain kinds keep their kind (dirt, grass and stone items exist).
    for kind in [1, 2, 3] {
        if let Some((voxels, same)) = tally.by_type.get(&kind) {
            assert_eq!(voxels, same, "type {kind}");
        }
    }
}

#[test]
#[ignore = "reads every blueprint of the install; run by hand for the research note"]
fn every_blueprint_maps_to_catalog_blocks() {
    let Some((install, content)) = content() else {
        return;
    };
    let tally = measure(&install, &content.blocks, "blueprints/**/*.blueprint");
    report("all blueprints", &tally);
    assert_eq!(tally.unmapped, 0);
}
