//! A club's world: the template it is made of.
//!
//! The install holds no club-world template (FACT), so the ground is ours: flat, of
//! the cells of data/clubs.yaml's `world.biome` (data/biomes.yaml's ground row: its stone, soil
//! and surface over the adventure worlds' bedrock and floor), its surface at the biome's base
//! height, the spawn on the grid's origin. Its zone grid is the adventure recipes' hex size with
//! no jitter, so the Voronoi cell the client's build policy checks (FACT `FUN_140953170`) is the
//! rounded hex a zone command names (FACT `FUN_140953270`), and one zone of the
//! biome's look over every hex. No residents, dungeons or traps: the ground is no adventure
//! ground. A vault club's world is the same ground, with data/clubs.yaml's `vault_objects` placed.
//!
//! A world row keeps the template version it was made with (`libretrv_store::World::recipe`), and
//! [`ClubTemplate::of`] keeps every version's numbers, so a later template never moves an
//! existing club's builds. A change of `world.biome` or `world.rings` is a new version.

use crate::BlockPos;
use crate::adventure::{BEDROCK, FLOOR_TOP, SOIL_DEPTH};
use crate::clubs::{ClubData, VaultObject};
use crate::columns::{AIR_CELL, ColumnData, ShellTemplate};
use crate::error::WorldError;
use crate::objects::ObjectSpec;
use crate::worlds::{Biome, HEX_SIZE, NOISE_SCALE};
use crate::zones::{CellSeeds, Hex, Placement, ScenarioSpec, ZoneLayout, ZoneRule};
use libretrv_content::kiwi::Cell;

/// The install's text keys a club world's name is made of (FACT, the install's language:
/// "{0}'s club world", "Club: {0}" and "(Vault World)").
pub mod keys {
    /// The world's name, world definition f7.
    pub const WORLD_NAME: &str = "$ClubWorldNameFormat";
    /// The world's display name, scenario f19.
    pub const DISPLAY: &str = "$CmdClub_WorldName";
    /// After a vault club's world name.
    pub const VAULT_POSTFIX: &str = "$Club_VaultClubPostfix";
    /// Every key, chained into the content's names.
    pub const ALL: [&str; 3] = [WORLD_NAME, DISPLAY, VAULT_POSTFIX];
}

/// What a club's world of one template version is made of (module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct ClubTemplate {
    /// The version.
    pub version: u32,
    /// The look of its zone and the cells of its ground.
    pub biome: Biome,
    /// The rings its one zone names.
    pub rings: i32,
}

impl ClubTemplate {
    /// The template of `version` with `data`'s `world` (module docs).
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidConfig`] for a version trvd has no template of.
    pub fn of(data: &ClubData, version: u32) -> Result<Self, WorldError> {
        match version {
            1 => Ok(Self {
                version,
                biome: data.world.biome,
                rings: i32::try_from(data.world.rings).unwrap_or(i32::MAX),
            }),
            other => Err(WorldError::InvalidConfig(format!(
                "no club world template of version {other}"
            ))),
        }
    }

    /// The hex size of its grid, the adventure recipes' (scenario f5).
    #[must_use]
    pub fn hex_size(&self) -> [f32; 2] {
        HEX_SIZE
    }

    /// The layout the client computes from its definition: no jitter, one ring zone.
    #[must_use]
    pub fn layout(&self) -> ScenarioSpec {
        ScenarioSpec {
            hex_size: HEX_SIZE,
            jitter_factor: 0.0,
            noise_scale: NOISE_SCALE,
            ring_random: false,
            cell_seeds: CellSeeds::Integer,
            zones: vec![self.zone()],
        }
    }

    /// Its one zone: the rings from the origin to `rings`, and every hex past them (FACT, the
    /// outermost ring zone's rule).
    #[must_use]
    pub fn zone(&self) -> ZoneRule {
        ZoneRule::new(Placement::Ring, 0, self.rings)
    }

    /// The spawn's block column, x and z: the grid origin's centre.
    #[must_use]
    pub fn spawn_column(&self) -> [i32; 2] {
        Hex::ORIGIN.centre(HEX_SIZE).map(|at| at.floor() as i32)
    }

    /// The ground's top `y`: the biome's base height.
    #[must_use]
    pub fn surface_y(&self) -> i32 {
        self.biome.row().ground.base.round() as i32
    }

    /// The ground's cell at height `y`, the same in every block column.
    #[must_use]
    pub fn cell(&self, y: i32) -> Cell {
        let ground = &self.biome.row().ground;
        let surface = self.surface_y();
        match y {
            0 | 1 => BEDROCK,
            2 => FLOOR_TOP,
            y if y == surface => ground.surface,
            y if y < surface - SOIL_DEPTH => ground.stone,
            y if y < surface => ground.soil,
            _ => AIR_CELL,
        }
    }

    /// The ground's map column, every origin's, its chunks' fixed parts from `template`.
    ///
    /// # Errors
    ///
    /// As [`ColumnData::generated`].
    pub fn column(&self, template: &ShellTemplate) -> Result<ColumnData, WorldError> {
        ColumnData::generated([0, 0], template, None, |_, y, _| {
            self.cell(i32::try_from(y).unwrap_or(i32::MAX))
        })
    }

    /// The zone grid the client finds a club's world's zones on (FACT `FUN_140953170`): its
    /// layout with the club's id as the world's seed, as its definition gives them.
    #[must_use]
    pub fn zone_grid(&self, club: crate::clubs::ClubId) -> ZoneLayout {
        ZoneLayout::new(&self.layout(), u32::try_from(club.0).unwrap_or_default())
    }

    /// The objects of `objects` (data/clubs.yaml `vault_objects`) where they stand: each offset
    /// from the spawn column, on the ground.
    #[must_use]
    pub fn objects(&self, objects: &[VaultObject]) -> Vec<ObjectSpec> {
        let [x, z] = self.spawn_column();
        let floor = self.surface_y() + 1;
        objects
            .iter()
            .map(|object| ObjectSpec {
                path: object.prefab.clone(),
                cell: BlockPos::new(x + object.at[0], floor + object.at[1], z + object.at[2]),
                rotation: 0,
            })
            .collect()
    }
}

/// Every club world's bounds in blocks, inclusive: the adventure worlds' streamed bounds (trvd's
/// `ADVENTURE_STREAM_BOUNDS`); ours.
pub const BOUNDS: ([i32; 3], [i32; 3]) = ([-4096, 0, -4096], [4095, 255, 4095]);

/// Whether the zone `key` names (the client's `/zonerestrict`, FACT `FUN_140953270`) is one of a
/// club world's: a hex of every template's grid that reaches into [`BOUNDS`]. A key past them
/// names ground no club world has, and is refused, so a club's zone records stay as few as its
/// world's hexes.
#[must_use]
pub fn holds_zone(key: u32) -> bool {
    let (min, max) = BOUNDS;
    overlaps(
        Hex::from_key(key),
        HEX_SIZE,
        [min[0], min[2]],
        [max[0], max[2]],
    )
}

/// The hexes of a grid of hexes `size` that reach into the block columns `min` to `max` (x and
/// z, inclusive): every zone a world of those bounds holds, its edge hexes too, whose cells within
/// the bounds the client's build policy looks up as any other's.
#[must_use]
pub(crate) fn hexes_within(size: [f32; 2], min: [i32; 2], max: [i32; 2]) -> Vec<Hex> {
    // Centres sit at x = √3 (r/2 + q) s_x and z = 1.5 r s_z (Hex::centre): every r and q whose
    // hex may reach in, each kept when it does.
    let span = |low: f32, high: f32| low.floor() as i32 - 2..=high.ceil() as i32 + 2;
    let [low, high] = [min, max].map(|corner| corner.map(|at| at as f32));
    let (width, height) = (3f32.sqrt() * size[0], 1.5 * size[1]);
    let mut hexes = Vec::new();
    for r in span(low[1] / height, high[1] / height) {
        let shift = r as f32 * 0.5;
        for q in span(low[0] / width - shift, high[0] / width - shift) {
            let hex = Hex::new(q, r);
            if overlaps(hex, size, min, max) {
                hexes.push(hex);
            }
        }
    }
    hexes
}

/// Whether `hex` of a grid of hexes `size` reaches into the block columns `min` to `max` (x and
/// z, inclusive): its box, √3 s_x wide and 2 s_z deep about its centre (a pointy hex,
/// [`Hex::centre`]), meets theirs.
fn overlaps(hex: Hex, size: [f32; 2], min: [i32; 2], max: [i32; 2]) -> bool {
    let [x, z] = hex.centre(size);
    let half = [3f32.sqrt() * 0.5 * size[0], size[1]];
    let meets = |at: f32, half: f32, low: i32, high: i32| {
        at + half > low as f32 && at - half < (high + 1) as f32
    };
    meets(x, half[0], min[0], max[0]) && meets(z, half[1], min[1], max[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zone key is a club world's only for a hex that reaches into its bounds, edge hexes too.
    #[test]
    fn zone_keys_are_the_worlds_hexes() {
        let (min, max) = BOUNDS;
        let hexes = hexes_within(HEX_SIZE, [min[0], min[2]], [max[0], max[2]]);
        assert!(hexes.iter().all(|hex| holds_zone(hex.key())));
        assert!(holds_zone(Hex::ORIGIN.key()));
        assert!(!holds_zone(Hex::new(1000, 0).key()));
        assert!(!holds_zone(Hex::new(0, -20000).key()));
        // The cell at a corner of the bounds lies in one of them.
        let corner = Hex::at(max[0] as f32 + 0.5, max[2] as f32 + 0.5, HEX_SIZE);
        assert!(hexes.contains(&corner));
    }
}
