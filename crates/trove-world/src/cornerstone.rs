//! Cornerstones: a player's own build volume.
//!
//! A cornerstone is placed at an anchor block; its volume is a box of
//! [`CornerstoneGeometry::size`] blocks from the anchor (16 × 16 in x and z with the anchor at the
//! minimum corner, FACT; the height and the layers below the anchor INFERRED,
//! [`crate::provisional`]). Placement is refused when the volume leaves the world's bounds,
//! touches a protected area or touches another player's cornerstone ([`crate::guard`]). Inside the
//! volume only the owner can edit, and its edits are kept with the cornerstone, not with the world:
//! they are saved as a trove-store cornerstone revision (explicitly, when the owner leaves the
//! world, and on shutdown; the store keeps the newest 20), and the latest revision is pasted back,
//! relative to the volume's minimum corner, wherever the owner places the cornerstone next, after a
//! restart too. Positions the owner never edited show the host world.
//!
//! The voxel blob uses [`crate::voxels`] with the volume's size as its box; the fixtures column is
//! left empty until S7c shows what placed objects look like.

use std::collections::BTreeMap;

use trove_store::{Aabb, AccountId, WorldId};

use crate::block::{Block, BlockCatalog};
use crate::error::WorldError;
use crate::geom::{BlockPos, box_at, linear_index, local_of_index};
use crate::guard::{BlockPermit, EditTarget, VolumePermit};
use crate::provisional;
use crate::voxels::{self, BlobError, VoxelSet};

/// Largest cornerstone edge [`CornerstoneGeometry::new`] accepts.
pub const MAX_CORNERSTONE_EDGE: u32 = 256;

/// The shape of a cornerstone volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CornerstoneGeometry {
    size: [u32; 3],
    anchor: [u32; 3],
}

impl CornerstoneGeometry {
    /// A volume of `size` blocks per axis (each in `1..=MAX_CORNERSTONE_EDGE`) whose anchor block
    /// sits at `anchor` from the minimum corner (inside the volume).
    pub fn new(size: [u32; 3], anchor: [u32; 3]) -> Result<Self, WorldError> {
        let fits = (0..3).all(|axis| {
            (1..=MAX_CORNERSTONE_EDGE).contains(&size[axis]) && anchor[axis] < size[axis]
        });
        if fits {
            Ok(Self { size, anchor })
        } else {
            Err(WorldError::InvalidConfig(format!(
                "cornerstone size {size:?} must be 1..={MAX_CORNERSTONE_EDGE} per axis with the anchor {anchor:?} inside it"
            )))
        }
    }

    /// Blocks per axis.
    pub fn size(&self) -> [u32; 3] {
        self.size
    }

    /// The anchor's offset from the minimum corner.
    pub fn anchor(&self) -> [u32; 3] {
        self.anchor
    }

    /// The volume when the anchor block is at `anchor`, or `None` when it would leave the `i32`
    /// coordinate range.
    pub fn volume_at(&self, anchor: BlockPos) -> Option<Aabb> {
        let at = anchor.to_i64();
        box_at(
            [0, 1, 2].map(|axis| at[axis] - i64::from(self.anchor[axis])),
            self.size,
        )
    }
}

impl Default for CornerstoneGeometry {
    fn default() -> Self {
        Self {
            size: provisional::CORNERSTONE_SIZE,
            anchor: provisional::CORNERSTONE_ANCHOR,
        }
    }
}

/// What troved and tests can see of a placed cornerstone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CornerstoneView {
    /// Owner.
    pub owner: AccountId,
    /// Its volume.
    pub volume: Aabb,
    /// Number of edited positions it holds.
    pub blocks: usize,
    /// Whether it changed since it was last saved or loaded.
    pub unsaved: bool,
    /// The revision it was loaded from or last saved as.
    pub revision: Option<u32>,
}

/// A cornerstone placed in an instance.
#[derive(Debug)]
pub(crate) struct PlacedCornerstone {
    world: WorldId,
    owner: AccountId,
    volume: Aabb,
    size: [u32; 3],
    /// Edited positions by index in the volume.
    voxels: BTreeMap<u32, Block>,
    unsaved: bool,
    revision: Option<u32>,
}

impl PlacedCornerstone {
    /// A cornerstone over a checked volume, holding `voxels` (indices inside the permit's size).
    pub(crate) fn new(
        world: WorldId,
        permit: VolumePermit,
        voxels: BTreeMap<u32, Block>,
        revision: Option<u32>,
        unsaved: bool,
    ) -> Self {
        Self {
            world,
            owner: permit.owner(),
            volume: permit.volume(),
            size: permit.size(),
            voxels,
            unsaved,
            revision,
        }
    }

    pub(crate) fn world(&self) -> WorldId {
        self.world
    }

    pub(crate) fn owner(&self) -> AccountId {
        self.owner
    }

    pub(crate) fn volume(&self) -> Aabb {
        self.volume
    }

    pub(crate) fn is_unsaved(&self) -> bool {
        self.unsaved
    }

    pub(crate) fn view(&self) -> CornerstoneView {
        CornerstoneView {
            owner: self.owner,
            volume: self.volume,
            blocks: self.voxels.len(),
            unsaved: self.unsaved,
            revision: self.revision,
        }
    }

    fn index_of(&self, pos: BlockPos) -> Option<u32> {
        if !pos.is_in(&self.volume) {
            return None;
        }
        let min = self.volume.min();
        let local = [0, 1, 2].map(|axis| {
            // pos is inside the volume, so the difference is in 0..size.
            (i64::from(pos.to_array()[axis]) - i64::from(min[axis])) as u32
        });
        Some(linear_index(local, self.size))
    }

    /// The edited block at `pos`, if the owner edited it.
    pub(crate) fn get(&self, pos: BlockPos) -> Option<Block> {
        self.voxels.get(&self.index_of(pos)?).copied()
    }

    /// Records an owner's edit. Returns false (and changes nothing) for a permit that is not for
    /// this cornerstone.
    pub(crate) fn set(&mut self, permit: &BlockPermit, block: Block) -> bool {
        if permit.target() != EditTarget::Cornerstone(self.owner) {
            return false;
        }
        let Some(index) = self.index_of(permit.pos()) else {
            return false;
        };
        self.voxels.insert(index, block);
        self.unsaved = true;
        true
    }

    /// Every edited position and its block, in index order.
    pub(crate) fn blocks(&self) -> impl Iterator<Item = (BlockPos, Block)> + '_ {
        let min = self.volume.min().map(i64::from);
        self.voxels.iter().filter_map(move |(&index, &block)| {
            let local = local_of_index(index, self.size)?;
            let pos = BlockPos::from_i64(
                min[0] + i64::from(local[0]),
                min[1] + i64::from(local[1]),
                min[2] + i64::from(local[2]),
            )?;
            Some((pos, block))
        })
    }

    /// The voxel blob of the current content.
    pub(crate) fn encode(&self, blocks: &BlockCatalog) -> Result<Vec<u8>, BlobError> {
        voxels::encode(self.size, &self.voxels, blocks)
    }

    /// Records a successful save.
    pub(crate) fn mark_saved(&mut self, revision: u32) {
        self.revision = Some(revision);
        self.unsaved = false;
    }
}

/// Fits decoded content into a volume of `size`: content saved with another size keeps the
/// positions that still fit (relative to the minimum corner). Returns the voxels and how many were
/// left out.
pub(crate) fn fit(content: VoxelSet, size: [u32; 3]) -> (BTreeMap<u32, Block>, usize) {
    if content.dims == size {
        return (content.voxels, 0);
    }
    let mut fitted = BTreeMap::new();
    let mut dropped = 0;
    for (index, block) in content.voxels {
        match local_of_index(index, content.dims) {
            Some(local) if (0..3).all(|axis| local[axis] < size[axis]) => {
                fitted.insert(linear_index(local, size), block);
            }
            _ => dropped += 1,
        }
    }
    (fitted, dropped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::{BlockId, BlockKey};
    use crate::guard::{Rules, authorize_block, authorize_volume};

    fn place(owner: i64, volume: Aabb) -> PlacedCornerstone {
        let bounds = Aabb::new([i32::MIN; 3], [i32::MAX; 3]).unwrap();
        let rules = Rules {
            bounds: &bounds,
            areas: &[],
            cornerstones: &BTreeMap::new(),
        };
        let permit = authorize_volume(&rules, AccountId(owner), volume).unwrap();
        PlacedCornerstone::new(WorldId(1), permit, BTreeMap::new(), None, false)
    }

    #[test]
    fn geometry_places_the_anchor_inside() {
        let geometry = CornerstoneGeometry::new([4, 3, 2], [2, 1, 0]).unwrap();
        let volume = geometry.volume_at(BlockPos::new(10, 5, -3)).unwrap();
        assert_eq!((volume.min(), volume.max()), ([8, 4, -3], [11, 6, -2]));
        assert!(BlockPos::new(10, 5, -3).is_in(&volume));
        assert!(CornerstoneGeometry::new([4, 3, 2], [4, 0, 0]).is_err());
        assert!(CornerstoneGeometry::new([0, 3, 2], [0, 0, 0]).is_err());
        assert!(CornerstoneGeometry::new([MAX_CORNERSTONE_EDGE + 1, 1, 1], [0, 0, 0]).is_err());
        let default = CornerstoneGeometry::default();
        assert_eq!(default.size(), provisional::CORNERSTONE_SIZE);
        assert!(CornerstoneGeometry::new(default.size(), default.anchor()).is_ok());
    }

    #[test]
    fn geometry_reports_volumes_outside_the_i32_range() {
        let geometry = CornerstoneGeometry::new([4, 4, 4], [1, 1, 1]).unwrap();
        assert!(geometry.volume_at(BlockPos::new(i32::MAX, 0, 0)).is_none());
        assert!(geometry.volume_at(BlockPos::new(i32::MIN, 0, 0)).is_none());
        assert!(
            geometry
                .volume_at(BlockPos::new(i32::MAX - 2, 0, 0))
                .is_some()
        );
        assert!(
            geometry
                .volume_at(BlockPos::new(i32::MIN + 1, 0, 0))
                .is_some()
        );
    }

    #[test]
    fn owner_edits_are_kept_relative_to_the_volume() {
        let volume = Aabb::new([10, 0, 10], [13, 3, 13]).unwrap();
        let mut cornerstone = place(5, volume);
        let cornerstones = BTreeMap::new();
        let rules = Rules {
            bounds: &Aabb::new([i32::MIN; 3], [i32::MAX; 3]).unwrap(),
            areas: &[],
            cornerstones: &cornerstones,
        };
        // A world permit is not a cornerstone permit.
        let world_permit = authorize_block(&rules, AccountId(5), BlockPos::new(11, 1, 12)).unwrap();
        assert!(!cornerstone.set(&world_permit, Block::Air));
        assert!(!cornerstone.is_unsaved());

        let cornerstones = BTreeMap::from([(AccountId(5), place(5, volume))]);
        let rules = Rules {
            bounds: rules.bounds,
            areas: &[],
            cornerstones: &cornerstones,
        };
        let permit = authorize_block(&rules, AccountId(5), BlockPos::new(11, 1, 12)).unwrap();
        assert!(cornerstone.set(&permit, Block::Palette(BlockId(0))));
        assert!(cornerstone.is_unsaved());
        assert_eq!(
            cornerstone.get(BlockPos::new(11, 1, 12)),
            Some(Block::Palette(BlockId(0)))
        );
        assert_eq!(cornerstone.get(BlockPos::new(11, 1, 11)), None);
        assert_eq!(cornerstone.get(BlockPos::new(9, 1, 12)), None);
        assert_eq!(
            cornerstone.blocks().collect::<Vec<_>>(),
            [(BlockPos::new(11, 1, 12), Block::Palette(BlockId(0)))]
        );

        let catalog = BlockCatalog::from_keys([BlockKey::path("placeable/block/a")]).unwrap();
        let blob = cornerstone.encode(&catalog).unwrap();
        let content = voxels::decode(&blob, &catalog).unwrap();
        assert_eq!(content.dims, [4, 4, 4]);
        cornerstone.mark_saved(3);
        assert_eq!(cornerstone.view().revision, Some(3));
        assert!(!cornerstone.view().unsaved);
    }

    #[test]
    fn fit_keeps_what_still_fits() {
        let content = VoxelSet {
            dims: [4, 4, 4],
            voxels: BTreeMap::from([
                (linear_index([0, 0, 0], [4, 4, 4]), Block::Air),
                (
                    linear_index([1, 2, 1], [4, 4, 4]),
                    Block::Palette(BlockId(1)),
                ),
                (
                    linear_index([3, 0, 0], [4, 4, 4]),
                    Block::Palette(BlockId(2)),
                ),
            ]),
            unresolved: 0,
        };
        let (same, dropped) = fit(content.clone(), [4, 4, 4]);
        assert_eq!((same.len(), dropped), (3, 0));
        let (smaller, dropped) = fit(content, [2, 3, 2]);
        assert_eq!(dropped, 1);
        assert_eq!(
            smaller,
            BTreeMap::from([
                (linear_index([0, 0, 0], [2, 3, 2]), Block::Air),
                (
                    linear_index([1, 2, 1], [2, 3, 2]),
                    Block::Palette(BlockId(1))
                ),
            ])
        );
    }
}
