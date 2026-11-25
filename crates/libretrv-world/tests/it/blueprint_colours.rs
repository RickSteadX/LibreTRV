//! Every kind a stamp places from the game's `e_` environment blueprints finds a catalog block
//! ([`BlockCatalog::nearest`], docs/research/s9-map-columns.md section 13). Install-backed.

use std::collections::BTreeMap;

use libretrv_content::Install;
use libretrv_content::blueprint;
use libretrv_content::tables::ANCHOR_TYPES;
use libretrv_world::{BlockCatalog, WorldContent, voxel_material};

use crate::common::install_root;

/// The kinds a stamp leaves out, as trvd's stamp module: the anchors and the internal markers
/// (38 trigger, 39 deco placeholder).
fn skipped(block_type: u16) -> bool {
    ANCHOR_TYPES.contains(&i64::from(block_type)) || matches!(block_type, 38 | 39)
}

#[test]
fn environment_pieces_map_to_catalog_blocks() {
    let Some(root) = install_root() else {
        return;
    };
    let install = Install::open(&root).unwrap();
    let content = WorldContent::from_install(&install, "en").unwrap();
    let blocks: &BlockCatalog = &content.blocks;
    let (mut files, mut unmapped) = (0, 0);
    // Per blueprint type: voxels, same-type matches.
    let mut by_type = BTreeMap::<u16, (u64, u64)>::new();
    // Distinct materials repeat a lot; remember their answer.
    let mut memo = BTreeMap::new();
    for entry in install.entries("blueprints/**/e_*.blueprint").unwrap() {
        let data = install.read_entry(entry).unwrap();
        if data.is_empty() {
            continue;
        }
        let Ok(decoded) = blueprint::decode(&data) else {
            panic!("every blueprint of the install decodes (libretrv-content's install test)");
        };
        files += 1;
        for voxel in decoded.voxels.iter().filter(|v| !skipped(v.block_type)) {
            let material = voxel_material(voxel);
            let key = (material.block_type, material.flags, material.value);
            let Some(nearest) = *memo.entry(key).or_insert_with(|| blocks.nearest(material)) else {
                unmapped += 1;
                continue;
            };
            let kind = by_type.entry(voxel.block_type).or_default();
            kind.0 += 1;
            kind.1 += u64::from(nearest.same_type);
        }
    }
    assert!(files > 0);
    // Every kind a stamp places finds a block: its own type or its family's.
    assert_eq!(unmapped, 0);
    // The terrain kinds keep their kind (dirt, grass and stone items exist).
    for kind in [1, 2, 3] {
        if let Some((voxels, same)) = by_type.get(&kind) {
            assert_eq!(voxels, same, "type {kind}");
        }
    }
}
