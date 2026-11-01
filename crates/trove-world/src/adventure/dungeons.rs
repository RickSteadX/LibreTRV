//! Dungeons in an adventure world's ground (docs/worlds-plan.md step W11, docs/worldgen.md
//! section 9): where they stand and how the ground makes room for them. All of it is ours.
//!
//! - Each hex of the layout whose zone is a biome's, outside the starting region, holds a dungeon
//!   with [`DUNGEON_CHANCE`], by a draw of its own: a kit of its biome ([`Kits::in_biome`]), a
//!   design first and then one of its variations ([`kit_design`]), assembled
//!   with a seed of the hex ([`crate::dungeons::assemble`], up to [`ASSEMBLY_TRIES`] seeds), its
//!   root's plug at the hex's site, one cell above the ground there. It stands inside the hex's
//!   cell, [`CLEAR_MARGIN`] around it included, so no two meet and each stands in its zone. A
//!   site on the shore or in the sea, a dungeon past its cell, reaching the spawn's plateau or
//!   past the world's height holds none.
//! - Within its pieces' footprints the ground lies flat at its floor, the cell under the root's
//!   plug: higher ground is cut down to it, lower ground raised; no cave opens there and nothing
//!   grows there or within [`CLEAR_MARGIN`] blocks of them.
//! - Its pieces' cells take their places over the ground; a carve's cell is air.
//! - An admin may place a kit in a hex ([`AdventureGround::with_placed`], `trovectl world dungeon
//!   place`): that hex then holds the kit named, or one of its biome's kits of the kind `lair` or
//!   `dungeon` names, whatever the hex's own draw, by the same rules of fit; a hex where it does not
//!   fit holds none.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use trove_content::dungeon::Kit;
use trove_content::kiwi::Cell;

use super::{AdventureGround, PLATEAU_RADIUS, PLATEAU_RAMP, SEA_LEVEL};
use crate::columns::{AIR_CELL, COLUMN_EDGE, column_origin};
use crate::dungeons::{DungeonCells, Kits, PlacedDungeon, assemble, kit_design};
use crate::worldgen::mix;
use crate::worlds::{Biome, ZoneRole};
use crate::zones::Hex;

/// The chance that a biome's hex holds a dungeon (ours).
pub const DUNGEON_CHANCE: f64 = 0.5;

/// The seeds an assembly takes before the hex holds no dungeon (ours).
pub const ASSEMBLY_TRIES: u64 = 3;

/// How far around a dungeon's pieces nothing grows, in blocks (ours).
pub const CLEAR_MARGIN: i32 = 3;

/// How far around a dungeon's pieces the dungeons a map column keeps reach ([`AdventureGround::dungeons_covering`]'s
/// margin at most), in blocks (ours).
pub const NEAR_MARGIN: i32 = 64;

/// The hexes the map's dungeon list covers: this many rings around the spawn's hex (ours).
pub const MAP_RINGS: u32 = 6;

/// The most map columns whose nearby dungeons, and the most dungeons whose cells, a ground keeps
/// before it starts anew (ours).
const MEMO: usize = 4_096;
const CELLS_MEMO: usize = 24;

/// The dungeons near a map column.
type Nearby = Arc<Vec<Arc<PlacedDungeon>>>;

/// The dungeons of a ground, and what it has worked out of them so far.
#[derive(Default)]
pub(super) struct DungeonPlan {
    kits: Kits,
    by_biome: BTreeMap<Biome, Vec<Arc<Kit>>>,
    /// The kits an admin placed, by hex (module docs).
    placed: BTreeMap<Hex, String>,
    hexes: Mutex<HashMap<Hex, Option<Arc<PlacedDungeon>>>>,
    near: Mutex<HashMap<(i32, i32), Nearby>>,
    cells: Mutex<HashMap<[i32; 3], Arc<DungeonCells>>>,
}

impl DungeonPlan {
    pub(super) fn new(kits: Kits) -> Self {
        let by_biome: BTreeMap<Biome, Vec<Arc<Kit>>> = Biome::ALL
            .into_iter()
            .map(|biome| (biome, kits.in_biome(biome).cloned().collect::<Vec<_>>()))
            .filter(|(_, kits)| !kits.is_empty())
            .collect();
        Self {
            kits,
            by_biome,
            ..Self::default()
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.by_biome.is_empty()
    }

    pub(super) fn digest(&self) -> u64 {
        self.kits.digest()
    }
}

/// The top 53 bits of `word` as a fraction, exact in an f64.
#[allow(clippy::cast_precision_loss)]
fn unit(word: u64) -> f64 {
    (word >> 11) as f64 / (1u64 << 53) as f64
}

impl AdventureGround {
    /// The ground with dungeons of `kits` standing on it (module docs).
    #[must_use]
    pub fn with_dungeons(mut self, kits: Kits) -> Self {
        self.dungeons = Arc::new(DungeonPlan::new(kits));
        self
    }

    /// The ground with the kits an admin placed, by hex (module docs), in place of those it
    /// placed before.
    #[must_use]
    pub fn with_placed(mut self, placed: impl IntoIterator<Item = (Hex, String)>) -> Self {
        let mut plan = DungeonPlan::new(self.dungeons.kits.clone());
        plan.placed = placed.into_iter().collect();
        self.dungeons = Arc::new(plan);
        self
    }

    /// The kits an admin placed, by hex.
    #[must_use]
    pub fn placed_kits(&self) -> &BTreeMap<Hex, String> {
        &self.dungeons.placed
    }

    /// The kits its dungeons are made of.
    #[must_use]
    pub fn kits(&self) -> &Kits {
        &self.dungeons.kits
    }

    /// The dungeon of `hex`, if one stands there (module docs).
    #[must_use]
    pub fn dungeon_of(&self, hex: Hex) -> Option<Arc<PlacedDungeon>> {
        if self.dungeons.is_empty() {
            return None;
        }
        if let Some(found) = self
            .dungeons
            .hexes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&hex)
        {
            return found.clone();
        }
        let found = self.place_dungeon(hex).map(Arc::new);
        self.dungeons
            .hexes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(hex, found.clone());
        found
    }

    fn place_dungeon(&self, hex: Hex) -> Option<PlacedDungeon> {
        let named = self.dungeons.placed.get(&hex);
        if hex.distance(Hex::ORIGIN) <= 1 {
            return None;
        }
        let zone = self.zone_of(hex)?;
        let recipe = &self.recipe.zones[zone];
        if recipe.role != ZoneRole::Biome {
            return None;
        }
        let draw = |salt: u64| {
            mix(self.seed ^ mix(0xD0_6E00 ^ salt ^ mix(hex.q as u64 ^ mix(hex.r as u64))))
        };
        let chosen: Vec<Arc<Kit>>;
        let kits = match named.map(String::as_str) {
            Some(kind @ ("lair" | "dungeon")) => {
                let lair = kind == "lair";
                chosen = self
                    .dungeons
                    .by_biome
                    .get(&recipe.biome)?
                    .iter()
                    .filter(|kit| (kit.kind == trove_content::dungeon::KitKind::Lair) == lair)
                    .cloned()
                    .collect();
                &chosen
            }
            Some(name) => {
                chosen = self
                    .dungeons
                    .kits
                    .list()
                    .iter()
                    .filter(|kit| kit.name == name)
                    .cloned()
                    .collect();
                &chosen
            }
            None => {
                if unit(draw(1)) >= DUNGEON_CHANCE {
                    return None;
                }
                self.dungeons.by_biome.get(&recipe.biome)?
            }
        };
        if kits.is_empty() {
            return None;
        }
        // At most a few hundred kits: the conversions are exact. The variation's draw comes after
        // the assembly's seeds.
        let designs: BTreeSet<&str> = kits.iter().map(|kit| kit_design(&kit.name)).collect();
        let pick = (draw(2) % designs.len() as u64) as usize;
        let design = *designs.iter().nth(pick)?;
        let variations: Vec<&Arc<Kit>> = kits
            .iter()
            .filter(|kit| kit_design(&kit.name) == design)
            .collect();
        let kit = variations[(draw(3 + ASSEMBLY_TRIES) % variations.len() as u64) as usize];
        let [sx, sz] = self.layout.site(hex);
        let (x, z) = (sx.floor() as i32, sz.floor() as i32);
        let ground = self.unpadded_height(x, z);
        if ground <= SEA_LEVEL + 1 {
            return None;
        }
        let layout = (0..ASSEMBLY_TRIES).find_map(|n| assemble(kit, draw(3 + n)))?;
        let placed = PlacedDungeon::new(Arc::clone(kit), layout, [x, ground + 1, z]);
        let (low, high) = placed.layout.bounds(kit);
        if placed.origin[1] + low[1] < 4 || placed.origin[1] + high[1] > 255 {
            return None;
        }
        // Inside its hex's cell, as a decoration stands inside its: no two dungeons meet, and
        // each stands in its zone. A cell of the layout is convex, so its box's corners do.
        let ([x0, z0], [x1, z1]) = placed.extent();
        let m = CLEAR_MARGIN;
        let inside = [
            (x0 - m, z0 - m),
            (x0 - m, z1 + m),
            (x1 + m, z0 - m),
            (x1 + m, z1 + m),
        ]
        .into_iter()
        .all(|(cx, cz)| self.layout.cell_at(cx as f32 + 0.5, cz as f32 + 0.5) == hex);
        if !inside {
            return None;
        }
        // Clear of the spawn's plateau and its ramp.
        let (px, pz) = (self.spawn[0], self.spawn[1]);
        let dx = (f64::from(x0) - px).max(px - f64::from(x1)).max(0.0);
        let dz = (f64::from(z0) - pz).max(pz - f64::from(z1)).max(0.0);
        let clear = PLATEAU_RADIUS + PLATEAU_RAMP + f64::from(CLEAR_MARGIN);
        if dx * dx + dz * dz <= clear * clear {
            return None;
        }
        Some(placed)
    }

    /// The dungeons whose pieces, [`NEAR_MARGIN`] around them included, may reach the map column
    /// at `origin`.
    pub(super) fn dungeons_by_column(&self, origin: [i32; 2]) -> Arc<Vec<Arc<PlacedDungeon>>> {
        if self.dungeons.is_empty() {
            return Arc::default();
        }
        let key = (origin[0], origin[1]);
        if let Some(found) = self
            .dungeons
            .near
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            return Arc::clone(found);
        }
        let half = COLUMN_EDGE / 2;
        let home = Hex::at(
            (origin[0] + half) as f32,
            (origin[1] + half) as f32,
            self.layout.hex_size(),
        );
        let (low, high) = (
            origin,
            [origin[0] + COLUMN_EDGE - 1, origin[1] + COLUMN_EDGE - 1],
        );
        let found: Vec<Arc<PlacedDungeon>> = std::iter::once(home)
            .chain(home.site_ring(1))
            .chain(home.site_ring(2))
            .filter_map(|hex| self.dungeon_of(hex))
            .filter(|dungeon| {
                let ([x0, z0], [x1, z1]) = dungeon.extent();
                let m = NEAR_MARGIN;
                x1 + m >= low[0] && x0 - m <= high[0] && z1 + m >= low[1] && z0 - m <= high[1]
            })
            .collect();
        let found = Arc::new(found);
        let mut near = self
            .dungeons
            .near
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if near.len() >= MEMO {
            near.clear();
        }
        near.insert(key, Arc::clone(&found));
        found
    }

    /// The dungeons whose pieces, `margin` blocks around them included (at most [`NEAR_MARGIN`]),
    /// cover the block column `(x, z)`.
    #[must_use]
    pub fn dungeons_covering(&self, x: i32, z: i32, margin: i32) -> Vec<Arc<PlacedDungeon>> {
        self.dungeons_by_column(column_origin(x, z))
            .iter()
            .filter(|dungeon| dungeon.covers(x, z, margin))
            .cloned()
            .collect()
    }

    /// The height at `(x, z)` with the floors: under a lot's floor in its column
    /// ([`super::lots`]), a dungeon's floor within its pieces' footprints, `height` elsewhere.
    pub(super) fn padded(&self, x: i32, z: i32, height: i32) -> i32 {
        if let Some(lot) = self.lot_of(x, z) {
            return lot.floor - 1;
        }
        if self.dungeons.is_empty() {
            return height;
        }
        self.dungeons_covering(x, z, 0)
            .first()
            .map_or(height, |dungeon| dungeon.floor())
    }

    /// Whether nothing grows at `(x, z)`: in a lot, or [`AdventureGround::near_dungeon`].
    pub(super) fn cleared(&self, x: i32, z: i32) -> bool {
        self.lot_of(x, z).is_some() || self.near_dungeon(x, z)
    }

    /// Whether `(x, z)` lies within [`CLEAR_MARGIN`] of a dungeon's pieces.
    pub(super) fn near_dungeon(&self, x: i32, z: i32) -> bool {
        !self.dungeons.is_empty() && !self.dungeons_covering(x, z, CLEAR_MARGIN).is_empty()
    }

    /// A placed dungeon's cells, kept while a few are.
    pub(super) fn dungeon_cells(&self, dungeon: &PlacedDungeon) -> Arc<DungeonCells> {
        let key = dungeon.origin;
        if let Some(found) = self
            .dungeons
            .cells
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            return Arc::clone(found);
        }
        let cells = Arc::new(
            dungeon
                .cells(self.dungeons.kits.source().as_ref())
                .unwrap_or_else(|error| {
                    tracing::warn!(kit = %dungeon.kit.name, %error, "a dungeon's pieces did not read; it stands bare");
                    DungeonCells::default()
                }),
        );
        let mut memo = self
            .dungeons
            .cells
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if memo.len() >= CELLS_MEMO {
            memo.clear();
        }
        memo.insert(key, Arc::clone(&cells));
        cells
    }

    /// The dungeons' cell at `(x, y, z)`: `Some` where a dungeon holds a block or a carve's air.
    pub(super) fn dungeon_cell(&self, x: i32, y: i32, z: i32) -> Option<Cell> {
        if self.dungeons.is_empty() {
            return None;
        }
        self.dungeons_covering(x, z, 0).iter().find_map(|dungeon| {
            self.dungeon_cells(dungeon)
                .at(x, y, z)
                .map(|cell| cell.unwrap_or(AIR_CELL))
        })
    }

    /// The dungeons standing in the hexes within [`MAP_RINGS`] of the spawn's, in ring order: the
    /// world map's list (troved's `worldmapdungeon`).
    #[must_use]
    pub fn mapped_dungeons(&self) -> Vec<(Hex, Arc<PlacedDungeon>)> {
        (0..=MAP_RINGS)
            .flat_map(|ring| {
                if ring == 0 {
                    vec![Hex::ORIGIN]
                } else {
                    Hex::ORIGIN.ring(ring)
                }
            })
            .filter_map(|hex| Some((hex, self.dungeon_of(hex)?)))
            .collect()
    }
}
