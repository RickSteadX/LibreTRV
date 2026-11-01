//! Terrain generation.
//!
//! The terrain shape is ours to design: no terrain-shaping or biome-placement rule ships with the
//! client (H13, docs/research/s6-content-census.md §7), and MVP 2 accepts flat terrain
//! (docs/03-investigation-answers.md §2.8). A generator is a pure function from a position to the
//! base block there; an instance shows the generated base overlaid with persisted edits and placed
//! cornerstones. Only edits are stored, so a generator must be deterministic: the same parameters
//! give the same block at every position on every run, or stored edits would land on different
//! terrain after a restart.

use crate::block::{Block, BlockCatalog, BlockId};
use crate::error::WorldError;
use crate::geom::{BlockPos, Position};
use crate::provisional;

/// A deterministic terrain generator.
pub trait TerrainGenerator: Send + Sync {
    /// Identifies the generator and its parameters; recorded in the world's `profile_id` when the
    /// world is created, and compared (with a warning on mismatch) when it is loaded.
    fn profile_id(&self) -> String;

    /// The generated block at `pos`. Must be a pure function of the generator's parameters and
    /// `pos`, must not panic for any position, and must only return air or palette blocks.
    fn block_at(&self, pos: BlockPos) -> Block;

    /// Where players appear when they join.
    fn spawn(&self) -> Position;

    /// The palette block its ground is solid as.
    fn ground(&self) -> Block;

    /// The map columns the terrain is made of, when it is made of them
    /// ([`crate::ColumnTerrain`]): the cells the client is shown and the columns it is sent
    /// ([`crate::Instance::cell_at`], [`crate::Instance::column`]). `None` for other terrain.
    fn columns(&self) -> Option<&crate::ColumnTerrain> {
        None
    }
}

/// Flat ground with an optional square plaza around spawn: the hub's terrain.
///
/// The ground fills `surface_y - depth + 1 ..= surface_y` everywhere; the plaza replaces the top
/// layer within `plaza_radius` blocks (Chebyshev distance) of `centre`. Spawn is on top of the
/// centre block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatTerrain {
    /// Ground block.
    pub ground: BlockId,
    /// Plaza block.
    pub plaza: BlockId,
    /// Top layer of the ground (inclusive).
    pub surface_y: i32,
    /// Thickness of the ground layer; 0 gives an empty world.
    pub depth: u32,
    /// Half-width of the plaza square, or `None` for no plaza.
    pub plaza_radius: Option<u32>,
    /// The spawn column `(x, z)`, centre of the plaza.
    pub centre: [i32; 2],
}

impl FlatTerrain {
    /// The default hub terrain ([`crate::provisional`]): the plaza and the spawn on the official
    /// hub's spawn column and floor height, ground and plaza blocks picked from the palette by
    /// path prefix.
    pub fn hub(blocks: &BlockCatalog) -> Result<Self, WorldError> {
        let mut terrain = Self::plain(blocks)?;
        terrain.plaza = blocks
            .pick(provisional::PLAZA_BLOCK_PREFIXES)
            .unwrap_or(terrain.ground);
        terrain.plaza_radius = Some(provisional::HUB_PLAZA_RADIUS);
        terrain.surface_y = provisional::HUB_SURFACE_Y;
        terrain.centre = provisional::HUB_SPAWN_COLUMN;
        Ok(terrain)
    }

    /// Flat ground without a plaza.
    pub fn plain(blocks: &BlockCatalog) -> Result<Self, WorldError> {
        let ground = blocks
            .pick(provisional::GROUND_BLOCK_PREFIXES)
            .ok_or_else(|| WorldError::InvalidContent("the block palette is empty".into()))?;
        Ok(Self {
            ground,
            plaza: ground,
            surface_y: provisional::FLAT_SURFACE_Y,
            depth: provisional::FLAT_DEPTH,
            plaza_radius: None,
            centre: [0, 0],
        })
    }

    /// Checks that both blocks are in the palette.
    pub fn validate(&self, blocks: &BlockCatalog) -> Result<(), WorldError> {
        for (what, id) in [("ground", self.ground), ("plaza", self.plaza)] {
            if !blocks.contains(id) {
                return Err(WorldError::InvalidConfig(format!(
                    "flat terrain {what} block {id} is not in the block palette"
                )));
            }
        }
        Ok(())
    }
}

impl TerrainGenerator for FlatTerrain {
    fn profile_id(&self) -> String {
        let plaza = match self.plaza_radius {
            Some(radius) => format!("{radius}:{}", self.plaza.0),
            None => "none".into(),
        };
        format!(
            "flat/1 surface={} depth={} ground={} plaza={plaza} centre={},{}",
            self.surface_y, self.depth, self.ground.0, self.centre[0], self.centre[1]
        )
    }

    fn block_at(&self, pos: BlockPos) -> Block {
        let top = i64::from(self.surface_y);
        let bottom = top - i64::from(self.depth) + 1;
        let y = i64::from(pos.y);
        if y < bottom || y > top {
            return Block::Air;
        }
        if y == top
            && let Some(radius) = self.plaza_radius
        {
            let dx = (i64::from(pos.x) - i64::from(self.centre[0])).abs();
            let dz = (i64::from(pos.z) - i64::from(self.centre[1])).abs();
            if dx <= i64::from(radius) && dz <= i64::from(radius) {
                return Block::Palette(self.plaza);
            }
        }
        Block::Palette(self.ground)
    }

    fn ground(&self) -> Block {
        Block::Palette(self.ground)
    }

    fn spawn(&self) -> Position {
        Position::standing_on(BlockPos::new(
            self.centre[0],
            self.surface_y,
            self.centre[1],
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BlockKey;

    fn catalog() -> BlockCatalog {
        BlockCatalog::from_keys([
            BlockKey::path("placeable/block/glass/a"),
            BlockKey::path("placeable/block/color/b"),
            BlockKey::path("placeable/block/textured/c"),
        ])
        .unwrap()
    }

    #[test]
    fn hub_terrain_has_ground_and_plaza() {
        let terrain = FlatTerrain::hub(&catalog()).unwrap();
        assert_eq!(terrain.ground, BlockId(2));
        assert_eq!(terrain.plaza, BlockId(1));
        let surface = provisional::HUB_SURFACE_Y;
        let [cx, cz] = provisional::HUB_SPAWN_COLUMN;
        let bottom = surface - provisional::FLAT_DEPTH as i32 + 1;
        let radius = provisional::HUB_PLAZA_RADIUS as i32;
        assert_eq!(
            terrain.block_at(BlockPos::new(cx, surface, cz)),
            Block::Palette(BlockId(1))
        );
        assert_eq!(
            terrain.block_at(BlockPos::new(cx + radius, surface, cz - radius)),
            Block::Palette(BlockId(1))
        );
        assert_eq!(
            terrain.block_at(BlockPos::new(cx + radius + 1, surface, cz)),
            Block::Palette(BlockId(2))
        );
        assert_eq!(
            terrain.block_at(BlockPos::new(cx, surface - 1, cz)),
            Block::Palette(BlockId(2))
        );
        assert_eq!(
            terrain.block_at(BlockPos::new(0, bottom, 0)),
            Block::Palette(BlockId(2))
        );
        assert_eq!(
            terrain.block_at(BlockPos::new(0, bottom - 1, 0)),
            Block::Air
        );
        assert_eq!(
            terrain.block_at(BlockPos::new(cx, surface + 1, cz)),
            Block::Air
        );
        // The official hub's spawn (s1-gameplay-messages section 3.4).
        assert_eq!(terrain.spawn(), Position::new(63.5, 85.0, 64.5));
        terrain.validate(&catalog()).unwrap();
        // The protected centre covers the plaza.
        let (min, max) = provisional::HUB_PROTECTED_CENTRE;
        assert_eq!(
            [min[0], min[2], max[0], max[2]],
            [cx - radius, cz - radius, cx + radius, cz + radius]
        );
    }

    #[test]
    fn extreme_positions_do_not_overflow() {
        let mut terrain = FlatTerrain::hub(&catalog()).unwrap();
        terrain.centre = [i32::MIN, i32::MAX];
        terrain.surface_y = i32::MIN;
        terrain.depth = u32::MAX;
        for pos in [
            BlockPos::new(i32::MAX, i32::MIN, i32::MIN),
            BlockPos::new(i32::MIN, i32::MAX, i32::MAX),
            BlockPos::new(0, 0, 0),
        ] {
            let _ = terrain.block_at(pos);
        }
        assert!(terrain.spawn().is_finite());
        terrain.depth = 0;
        assert_eq!(terrain.block_at(BlockPos::new(0, i32::MIN, 0)), Block::Air);
    }

    #[test]
    fn profile_id_names_the_parameters() {
        let hub = FlatTerrain::hub(&catalog()).unwrap();
        let plain = FlatTerrain::plain(&catalog()).unwrap();
        assert_ne!(hub.profile_id(), plain.profile_id());
        assert!(hub.profile_id().starts_with("flat/1 "));
        let mut wrong = hub.clone();
        wrong.ground = BlockId(9);
        assert!(wrong.validate(&catalog()).is_err());
    }
}
