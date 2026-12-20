//! Lists a cave's sites: plain lists of the coin cells, the spawner sites, the turret cells and
//! the rooms with their role and tier. The coins, turrets and spawners build their runtime from
//! them; a spawner site is never a cell or an entity (the client ignores kind 80).

/// The sites of a cave's ground.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CaveSites {
    /// The coin cells (crystals and eggs, kind 160).
    pub coins: Vec<CoinSite>,
    /// The spawner sites.
    pub spawners: Vec<SpawnerSite>,
    /// The turret cells.
    pub turrets: Vec<TurretSite>,
    /// The rooms laid.
    pub rooms: Vec<RoomSite>,
}

/// A coin cell.
#[derive(Debug, Clone, PartialEq)]
pub struct CoinSite {
    pub cell: [i32; 3],
    /// Its prefab (`placeable/block/gameplay/pickup_coin_geode_crystal_small`, an egg's).
    pub prefab: String,
    /// Whether it is hidden (its value's bits 22-23, the `_hidden` prefabs).
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpawnerSite {
    /// Its position: x + 0.5, its cell's y, z + 0.5.
    pub pos: [f32; 3],
    /// The creature's prefab (`npc/discovery/blastflower_purplecave`, `npc/discovery/critter_howlug`).
    pub prefab: String,
    /// Whether it is a flower's (else a critter's).
    pub flower: bool,
}

/// A turret cell.
#[derive(Debug, Clone, PartialEq)]
pub struct TurretSite {
    pub cell: [i32; 3],
    /// The way it faces, bits 27-28: 0 +z, 1 +x, 2 -z, 3 -x.
    pub facing: u8,
}

/// A room of a cave's ground.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoomSite {
    /// Its slot (block position / 64).
    pub slot: [i32; 3],
    /// Its role: `entrance`, `main`, `spoke`, `branch` or `end`.
    pub role: String,
    pub tier: u8,
    /// Its kit (`cave_a_north_south`); empty when none fits.
    pub kit: String,
    /// Whether it lies behind a branch sign.
    pub signed: bool,
}
