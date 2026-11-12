//! Dungeons in an adventure world's ground (docs/worlds-plan.md step W11, docs/worldgen.md
//! section 9): where they stand and how the ground makes room for them. All of it is ours.
//!
//! - Each hex of the layout whose zone is a biome's, outside the starting region, holds a list of
//!   dungeons ([`AdventureGround::dungeons_of`]) by its biome's row ([`DungeonRow`]), each by
//!   draws of its own. From the row's first tier on, a large dungeon stands at the row's chance:
//!   a large kit of its biome's draw ([`Kits::in_draw`]), a design first and then one of its
//!   variations ([`Kits::design_of`]), assembled with a seed of the hex
//!   ([`crate::dungeons::assemble`], up to [`ASSEMBLY_TRIES`] seeds), its root's plug at the hex's
//!   site, one cell above the ground there. It stands inside the hex's cell, [`CLEAR_MARGIN`]
//!   around it included, so no two meet and each stands in its zone. A site on the shore or in the
//!   sea, a dungeon past its cell, reaching the spawn's plateau or past the world's height holds
//!   none.
//! - Then come as many lair sites as the row's weights draw, each a recipe lair at the row's share
//!   from its first tier on (at most `recipe_most` a hex, while a recipe design is left), else a
//!   lair; a row without a share draws recipe designs among the lair designs, and the hex draws
//!   its designs without repeats. A site's kit is assembled once and tried, by the same rules, at
//!   up to `site_tries` points drawn evenly in the hexagon of the grid's hex size about the hex's
//!   site. A point holds it where its footprints stay `site_gap` blocks clear of the hex's other
//!   dungeons, its boss spot `large_gap` blocks or more from the large dungeon's plug and the
//!   natural ground under it rises and falls by `site_spread` blocks at most (tuning.yaml's
//!   `dungeons`, [`Refusal`]).
//! - Within its pieces' footprints the ground lies flat at its floor, the cell under the root's
//!   plug: higher ground is cut down to it, lower ground raised; no cave opens there and nothing
//!   grows there or within [`CLEAR_MARGIN`] blocks of them.
//! - Its pieces' cells take their places over the ground; a carve's cell is air.
//! - An admin may place a kit in a hex ([`AdventureGround::with_placed`], `trovectl world dungeon
//!   place`): that hex then holds the kit named, drawn or not, or one of its biome's draw of the
//!   class `lair`, `recipe` or `dungeon` (a large dungeon) names, alone and whatever the hex's own
//!   draw, by the large dungeon's rules; a hex where it does not fit holds none.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use trove_content::dungeon::Kit;
use trove_content::kiwi::Cell;

use super::{AdventureGround, PLATEAU_RADIUS, PLATEAU_RAMP, SEA_LEVEL};
use crate::columns::{AIR_CELL, COLUMN_EDGE, FNV_START, column_origin, fnv};
use crate::data::{self, Data, DungeonRow};
use crate::dungeons::{DungeonCells, KitClass, Kits, Layout, PlacedDungeon, assemble};
use crate::worldgen::mix;
use crate::worlds::{Biome, ZoneRole};
use crate::zones::Hex;

/// The seeds an assembly takes before the hex holds no dungeon (ours).
pub const ASSEMBLY_TRIES: u64 = 3;

/// How far around a dungeon's pieces nothing grows, in blocks (ours).
pub const CLEAR_MARGIN: i32 = 3;

/// How far around a dungeon's pieces the dungeons a map column keeps reach ([`AdventureGround::dungeons_covering`]'s
/// margin at most), in blocks (ours).
pub const NEAR_MARGIN: i32 = 64;

/// The hexes the map's dungeon list covers: this many rings around the spawn's hex (ours).
pub const MAP_RINGS: u32 = 6;

/// The most map columns whose nearby dungeons a ground keeps before it starts anew (ours).
const MEMO: usize = 4_096;

/// The classes a hex's draw places: its large dungeon's and its lair sites'.
const DRAWN: [KitClass; 3] = [KitClass::Large, KitClass::Lair, KitClass::Recipe];

/// Corners 0, 2 and 4 of a hexagon of size 1 about its centre, pointy along z as the grid's hexes
/// are ([`Hex::centre`]): `(0, 1)` and `(±√3/2, −1/2)`.
const CORNERS: [[f64; 2]; 3] = [
    [0.0, 1.0],
    [0.866_025_403_784_438_6, -0.5],
    [-0.866_025_403_784_438_6, -0.5],
];

/// The dungeons near a map column.
type Nearby = Arc<Vec<Arc<PlacedDungeon>>>;

/// Why a lair site's point held no lair (module docs; [`AdventureGround::refusals_of`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Refusal {
    /// The lair, [`CLEAR_MARGIN`] around it included, leaves the hex's cell or reaches the spawn's
    /// plateau.
    Cell,
    /// Its footprint comes within `site_gap` blocks of another dungeon's of the hex, or its boss
    /// spot within `large_gap` blocks of the large dungeon's plug.
    Gap,
    /// The natural ground under it rises and falls by more than `site_spread` blocks.
    Spread,
    /// The point lies on the shore or in the sea, or the lair reaches past the world's height.
    Sea,
}

/// A hex's dungeons, in the order they were placed, and how many of its lair sites' points each
/// test refused.
#[derive(Default)]
struct HexDungeons {
    dungeons: Arc<[Arc<PlacedDungeon>]>,
    refused: BTreeMap<Refusal, usize>,
}

/// The dungeons of a ground, and what it has worked out of them so far.
pub(super) struct DungeonPlan {
    kits: Kits,
    /// The kits of each biome's draw by class ([`DRAWN`]).
    drawn: BTreeMap<(Biome, KitClass), Vec<Arc<Kit>>>,
    /// The kits an admin placed, by hex (module docs).
    placed: BTreeMap<Hex, String>,
    /// Each biome's row.
    rows: BTreeMap<Biome, DungeonRow>,
    /// Where a hex's lairs may stand, and the most cells of its placed dungeons it keeps.
    tuning: data::Dungeons,
    hexes: Mutex<HashMap<Hex, Arc<HexDungeons>>>,
    near: Mutex<HashMap<(i32, i32), Nearby>>,
    cells: Mutex<CellsMemo>,
}

impl Default for DungeonPlan {
    fn default() -> Self {
        Self::new(Kits::none(), Data::builtin())
    }
}

impl DungeonPlan {
    fn new(kits: Kits, data: &Data) -> Self {
        let rows = Biome::ALL.map(|biome| (biome, data.dungeon_row(biome).clone()));
        Self::with(kits, rows.into(), data.tuning().dungeons)
    }

    fn with(kits: Kits, rows: BTreeMap<Biome, DungeonRow>, tuning: data::Dungeons) -> Self {
        let drawn = Biome::ALL
            .into_iter()
            .flat_map(|biome| DRAWN.map(|class| (biome, class)))
            .map(|(biome, class)| {
                let kits = kits.in_draw(biome, class).cloned().collect::<Vec<_>>();
                ((biome, class), kits)
            })
            .filter(|(_, kits)| !kits.is_empty())
            .collect();
        Self {
            kits,
            drawn,
            placed: BTreeMap::new(),
            rows,
            tuning,
            hexes: Mutex::default(),
            near: Mutex::default(),
            cells: Mutex::default(),
        }
    }

    /// Whether no dungeon can stand: no kit is in a draw and an admin placed none.
    pub(super) fn is_empty(&self) -> bool {
        self.drawn.is_empty() && self.placed.is_empty()
    }

    /// The kits of `biome`'s draw of `class`.
    fn drawn(&self, biome: Biome, class: KitClass) -> &[Arc<Kit>] {
        self.drawn.get(&(biome, class)).map_or(&[], Vec::as_slice)
    }

    /// A digest of the kits ([`Kits::digest`]), the biomes' rows and the tuning that places them.
    pub(super) fn digest(&self) -> u64 {
        let mut digest = FNV_START;
        fnv(&mut digest, &self.kits.digest().to_le_bytes());
        for (biome, row) in &self.rows {
            fnv(&mut digest, biome.name().as_bytes());
            let recipe = row.recipe.unwrap_or(-1.0);
            for value in row.lairs.iter().chain([&recipe, &row.large]) {
                fnv(&mut digest, &value.to_le_bytes());
            }
            fnv(&mut digest, &[row.from_tier.get()]);
        }
        let t = &self.tuning;
        for blocks in [t.site_gap, t.large_gap, t.site_spread] {
            fnv(&mut digest, &blocks.to_le_bytes());
        }
        for count in [u64::from(t.site_tries), t.recipe_most as u64] {
            fnv(&mut digest, &count.to_le_bytes());
        }
        digest
    }
}

/// The cells of a ground's placed dungeons by origin, the least recently used dropped past its
/// budget; the dungeon just read always stays, so that one larger than the budget is not read
/// again and again.
#[derive(Default)]
struct CellsMemo {
    /// Each dungeon's cells, how many they are and when they were last read.
    entries: HashMap<[i32; 3], (Arc<DungeonCells>, usize, u64)>,
    cells: usize,
    clock: u64,
}

impl CellsMemo {
    fn get(&mut self, origin: [i32; 3]) -> Option<Arc<DungeonCells>> {
        self.clock += 1;
        let (cells, _, used) = self.entries.get_mut(&origin)?;
        *used = self.clock;
        Some(Arc::clone(cells))
    }

    /// Keeps `cells`, `len` of them, for `origin`.
    fn put(&mut self, origin: [i32; 3], cells: &Arc<DungeonCells>, len: usize, budget: usize) {
        self.clock += 1;
        self.cells += len;
        let entry = (Arc::clone(cells), len, self.clock);
        if let Some((_, old, _)) = self.entries.insert(origin, entry) {
            self.cells -= old;
        }
        while self.cells > budget && self.entries.len() > 1 {
            let Some(oldest) = self
                .entries
                .iter()
                .filter(|(at, _)| **at != origin)
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(at, _)| *at)
            else {
                break;
            };
            if let Some((_, old, _)) = self.entries.remove(&oldest) {
                self.cells -= old;
            }
        }
    }
}

/// The top 53 bits of `word` as a fraction, exact in an f64.
#[allow(clippy::cast_precision_loss)]
fn unit(word: u64) -> f64 {
    (word >> 11) as f64 / (1u64 << 53) as f64
}

/// The index the fraction `u` falls on among `weights` laid end to end.
fn weighted(weights: &[f64], u: f64) -> usize {
    let mut left = u * weights.iter().sum::<f64>();
    for (index, &weight) in weights.iter().enumerate() {
        if left < weight {
            return index;
        }
        left -= weight;
    }
    weights
        .iter()
        .rposition(|&weight| weight > 0.0)
        .unwrap_or(0)
}

/// A kit of `kits`, some of `all`, drawn as a design first, among those not `used`, by the draw
/// `design`, then as one of that design's variations by the draw `variation` (module docs).
fn drawn_kit<'a>(
    all: &Kits,
    kits: &[&'a Arc<Kit>],
    used: &BTreeSet<&str>,
    design: u64,
    variation: u64,
) -> Option<&'a Arc<Kit>> {
    let designs: BTreeSet<&str> = kits
        .iter()
        .map(|kit| all.design_of(kit))
        .filter(|design| !used.contains(design))
        .collect();
    // At most a few hundred kits: the conversions are exact.
    let pick = (design % designs.len().max(1) as u64) as usize;
    let design = *designs.iter().nth(pick)?;
    let variations: Vec<&&Arc<Kit>> = kits
        .iter()
        .filter(|kit| all.design_of(kit) == design)
        .collect();
    Some(variations[(variation % variations.len() as u64) as usize])
}

/// Whether every footprint of `a` stays `gap` blocks clear of every footprint of `b`.
fn apart(a: &PlacedDungeon, b: &PlacedDungeon, gap: i32) -> bool {
    a.footprints().iter().all(|(low, high)| {
        b.footprints().iter().all(|(other_low, other_high)| {
            high[0] + gap < other_low[0]
                || other_high[0] + gap < low[0]
                || high[1] + gap < other_low[1]
                || other_high[1] + gap < low[1]
        })
    })
}

impl AdventureGround {
    /// The ground with dungeons of `kits` standing on it (module docs).
    #[must_use]
    pub fn with_dungeons(mut self, kits: Kits) -> Self {
        self.dungeons = Arc::new(DungeonPlan::new(kits, Data::builtin()));
        self.cells = super::CellMemo::default();
        self
    }

    /// The ground with its biomes' rows and its dungeons' tuning as `change` leaves them.
    #[cfg(test)]
    pub(super) fn with_placing(
        self,
        change: impl FnOnce(&mut BTreeMap<Biome, DungeonRow>, &mut data::Dungeons),
    ) -> Self {
        self.planned(|plan| change(&mut plan.rows, &mut plan.tuning))
    }

    /// The ground keeping at most `cells` cells of its placed dungeons, and the one being read.
    #[cfg(test)]
    pub(super) fn with_cells_budget(self, cells: usize) -> Self {
        self.with_placing(|_, tuning| tuning.cells_budget = cells)
    }

    /// The ground with the kits an admin placed, by hex (module docs), in place of those it
    /// placed before.
    #[must_use]
    pub fn with_placed(self, placed: impl IntoIterator<Item = (Hex, String)>) -> Self {
        self.planned(|plan| plan.placed = placed.into_iter().collect())
    }

    /// The ground with its dungeons planned anew as `change` leaves its plan.
    fn planned(mut self, change: impl FnOnce(&mut DungeonPlan)) -> Self {
        let old = &self.dungeons;
        let mut plan = DungeonPlan::with(old.kits.clone(), old.rows.clone(), old.tuning);
        plan.placed = old.placed.clone();
        change(&mut plan);
        self.dungeons = Arc::new(plan);
        self.cells = super::CellMemo::default();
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

    /// The dungeons standing in `hex`, in the order they were placed (module docs): an admin's
    /// placed kit alone, else its large dungeon first and its lairs after it.
    #[must_use]
    pub fn dungeons_of(&self, hex: Hex) -> Arc<[Arc<PlacedDungeon>]> {
        Arc::clone(&self.hex_dungeons(hex).dungeons)
    }

    /// How many points of `hex`'s lair sites each test refused (module docs; the private test's
    /// counts).
    #[must_use]
    pub fn refusals_of(&self, hex: Hex) -> BTreeMap<Refusal, usize> {
        self.hex_dungeons(hex).refused.clone()
    }

    fn hex_dungeons(&self, hex: Hex) -> Arc<HexDungeons> {
        if self.dungeons.is_empty() {
            return Arc::default();
        }
        if let Some(found) = self
            .dungeons
            .hexes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&hex)
        {
            return Arc::clone(found);
        }
        let mut refused = BTreeMap::new();
        let dungeons = self.place_dungeons(hex, &mut refused);
        let found = Arc::new(HexDungeons {
            dungeons: dungeons.into_iter().map(Arc::new).collect(),
            refused,
        });
        self.dungeons
            .hexes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(hex, Arc::clone(&found));
        found
    }

    /// The dungeons of `hex` (module docs), counting in `refused` the points of its lair sites
    /// each test refused.
    fn place_dungeons(
        &self,
        hex: Hex,
        refused: &mut BTreeMap<Refusal, usize>,
    ) -> Vec<PlacedDungeon> {
        if hex.distance(Hex::ORIGIN) <= 1 {
            return Vec::new();
        }
        let Some(zone) = self.zone_of(hex) else {
            return Vec::new();
        };
        let zone = &self.recipe.zones[zone];
        if zone.role != ZoneRole::Biome {
            return Vec::new();
        }
        let (biome, plan) = (zone.biome, &*self.dungeons);
        let draw = |salt: u64| {
            mix(self.seed ^ mix(0xD0_6E00 ^ salt ^ mix(hex.q as u64 ^ mix(hex.r as u64))))
        };
        if let Some(name) = plan.placed.get(&hex) {
            let named: Vec<Arc<Kit>>;
            let kits = match name.as_str() {
                "lair" => plan.drawn(biome, KitClass::Lair),
                "recipe" => plan.drawn(biome, KitClass::Recipe),
                "dungeon" => plan.drawn(biome, KitClass::Large),
                name => {
                    let list = plan.kits.list().iter();
                    named = list.filter(|kit| kit.name == name).cloned().collect();
                    &named[..]
                }
            };
            return self.at_site(hex, kits, draw).into_iter().collect();
        }
        let row = &plan.rows[&biome];
        let ranked = self.world.tier >= row.from_tier;
        let mut placed = Vec::new();
        if ranked && unit(draw(1)) < row.large {
            placed.extend(self.at_site(hex, plan.drawn(biome, KitClass::Large), draw));
        }
        let large = placed.first().map(|dungeon: &PlacedDungeon| dungeon.origin);
        let recipes = plan.drawn(biome, KitClass::Recipe);
        let (mut used, mut recipe_lairs) = (BTreeSet::new(), 0);
        for site in 0..weighted(&row.lairs, unit(draw(0x517E))) as u64 {
            let draw = |salt: u64| draw(mix(0x517E ^ site) ^ salt);
            // A recipe lair at the row's share while a recipe design is left, else a lair.
            let recipe_ok = ranked && recipe_lairs < plan.tuning.recipe_most;
            let recipe_left = || {
                recipes
                    .iter()
                    .any(|kit| !used.contains(plan.kits.design_of(kit)))
            };
            let lairs = plan.drawn(biome, KitClass::Lair).iter();
            let kits: Vec<&Arc<Kit>> = match row.recipe {
                Some(share) if recipe_ok && recipe_left() && unit(draw(0)) < share => {
                    recipes.iter().collect()
                }
                None if recipe_ok => lairs.chain(recipes).collect(),
                _ => lairs.collect(),
            };
            let Some(kit) = drawn_kit(&plan.kits, &kits, &used, draw(1), draw(2)) else {
                continue;
            };
            used.insert(plan.kits.design_of(kit));
            if let Some(lair) = self.lair_site(hex, kit, draw, &placed, large, refused) {
                recipe_lairs += usize::from(lair.class == KitClass::Recipe);
                placed.push(lair);
            }
        }
        placed
    }

    /// A kit of `kits` at `hex`'s site, one cell above the ground there (module docs).
    fn at_site(
        &self,
        hex: Hex,
        kits: &[Arc<Kit>],
        draw: impl Fn(u64) -> u64,
    ) -> Option<PlacedDungeon> {
        // The variation's draw comes after the assembly's seeds.
        let kits: Vec<&Arc<Kit>> = kits.iter().collect();
        let (all, unused) = (&self.dungeons.kits, BTreeSet::new());
        let kit = drawn_kit(all, &kits, &unused, draw(2), draw(3 + ASSEMBLY_TRIES))?;
        let [sx, sz] = self.layout.site(hex);
        let (x, z) = (sx.floor() as i32, sz.floor() as i32);
        let ground = self.unpadded_height(x, z);
        if ground <= SEA_LEVEL + 1 {
            return None;
        }
        let layout = (0..ASSEMBLY_TRIES).find_map(|n| assemble(kit, draw(3 + n)))?;
        let placed = PlacedDungeon::new(Arc::clone(kit), layout, [x, ground + 1, z])
            .with_class(self.dungeons.kits.class_of(kit));
        self.fits(hex, &placed).ok()?;
        Some(placed)
    }

    /// Whether `placed`, a dungeon of `hex`, stays within the world's height, inside the hex's
    /// cell with [`CLEAR_MARGIN`] around it and clear of the spawn's plateau.
    fn fits(&self, hex: Hex, placed: &PlacedDungeon) -> Result<(), Refusal> {
        let (low, high) = placed.layout.bounds(&placed.kit);
        if placed.origin[1] + low[1] < 4 || placed.origin[1] + high[1] > 255 {
            return Err(Refusal::Sea);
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
            return Err(Refusal::Cell);
        }
        // Clear of the spawn's plateau and its ramp.
        let (px, pz) = (self.spawn[0], self.spawn[1]);
        let dx = (f64::from(x0) - px).max(px - f64::from(x1)).max(0.0);
        let dz = (f64::from(z0) - pz).max(pz - f64::from(z1)).max(0.0);
        let clear = PLATEAU_RADIUS + PLATEAU_RAMP + f64::from(CLEAR_MARGIN);
        if dx * dx + dz * dz <= clear * clear {
            return Err(Refusal::Cell);
        }
        Ok(())
    }

    /// `kit` as a lair site of `hex` beside `placed`, the hex's dungeons so far, `large` the plug
    /// of its large dungeon: assembled once by `draw`'s seeds and tried at the site's points
    /// (module docs), each point refused counted in `refused`.
    fn lair_site(
        &self,
        hex: Hex,
        kit: &Arc<Kit>,
        draw: impl Fn(u64) -> u64,
        placed: &[PlacedDungeon],
        large: Option<[i32; 3]>,
        refused: &mut BTreeMap<Refusal, usize>,
    ) -> Option<PlacedDungeon> {
        let layout = (0..ASSEMBLY_TRIES).find_map(|n| assemble(kit, draw(3 + n)))?;
        (0..u64::from(self.dungeons.tuning.site_tries)).find_map(|n| {
            let point = self.point_in(hex, [0, 1, 2].map(|k| draw(0x100 + 3 * n + k)));
            match self.lair_at(hex, kit, &layout, point, placed, large) {
                Ok(lair) => Some(lair),
                Err(refusal) => {
                    *refused.entry(refusal).or_default() += 1;
                    None
                }
            }
        })
    }

    /// `layout` of `kit` as a lair of `hex` with its plug one cell above the ground at `point`,
    /// beside `others`, the hex's dungeons so far, `large` the plug of its large dungeon, if
    /// the point holds it (module docs).
    fn lair_at(
        &self,
        hex: Hex,
        kit: &Arc<Kit>,
        layout: &Layout,
        [x, z]: [i32; 2],
        others: &[PlacedDungeon],
        large: Option<[i32; 3]>,
    ) -> Result<PlacedDungeon, Refusal> {
        let ground = self.unpadded_height(x, z);
        if ground <= SEA_LEVEL + 1 {
            return Err(Refusal::Sea);
        }
        let lair = PlacedDungeon::new(Arc::clone(kit), layout.clone(), [x, ground + 1, z])
            .with_class(self.dungeons.kits.class_of(kit));
        self.fits(hex, &lair)?;
        let tuning = &self.dungeons.tuning;
        let [bx, _, bz] = lair.record_spot();
        let far = large.is_none_or(|[lx, _, lz]| {
            let (dx, dz) = (i64::from(bx - lx), i64::from(bz - lz));
            dx * dx + dz * dz >= i64::from(tuning.large_gap).pow(2)
        });
        let clear = others
            .iter()
            .all(|other| apart(&lair, other, tuning.site_gap));
        if !far || !clear {
            return Err(Refusal::Gap);
        }
        // A 3 × 3 grid over its footprint's box.
        let ([x0, z0], [x1, z1]) = lair.extent();
        let grid = |low: i32, high: i32| [low, low + (high - low) / 2, high];
        let heights = grid(x0, x1)
            .into_iter()
            .flat_map(|x| grid(z0, z1).map(|z| self.unpadded_height(x, z)));
        let (low, high) = heights.fold((i32::MAX, i32::MIN), |(low, high), y| {
            (low.min(y), high.max(y))
        });
        if high - low > tuning.site_spread {
            return Err(Refusal::Spread);
        }
        Ok(lair)
    }

    /// A point drawn evenly, by the three draws `words`, in the hexagon of the grid's hex size
    /// about `hex`'s site: one of its three rhombi from the site, then a point in that.
    fn point_in(&self, hex: Hex, words: [u64; 3]) -> [i32; 2] {
        let [sx, sz] = self.layout.site(hex);
        let [wx, wz] = self.layout.hex_size();
        let k = (words[0] % 3) as usize;
        let (p, q) = (CORNERS[k], CORNERS[(k + 1) % 3]);
        let (a, b) = (unit(words[1]), unit(words[2]));
        let x = f64::from(sx) + (a * p[0] + b * q[0]) * f64::from(wx);
        let z = f64::from(sz) + (a * p[1] + b * q[1]) * f64::from(wz);
        // Within a few hundred blocks of a site of the layout: the conversions are exact.
        [x.floor() as i32, z.floor() as i32]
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
            .flat_map(|hex| self.dungeons_of(hex).to_vec())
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

    /// A placed dungeon's cells, kept within the ground's budget of cells ([`CellsMemo`]).
    pub(crate) fn dungeon_cells(&self, dungeon: &PlacedDungeon) -> Arc<DungeonCells> {
        let key = dungeon.origin;
        if let Some(found) = self
            .dungeons
            .cells
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
        {
            return found;
        }
        let cells = Arc::new(
            dungeon
                .cells(self.dungeons.kits.source().as_ref(), true)
                .unwrap_or_else(|error| {
                    tracing::warn!(kit = %dungeon.kit.name, %error, "a dungeon's pieces did not read; it stands bare");
                    DungeonCells::default()
                }),
        );
        let len = cells.len();
        self.dungeons
            .cells
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .put(key, &cells, len, self.dungeons.tuning.cells_budget);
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

    /// The dungeons standing in the hexes within [`MAP_RINGS`] of the spawn's, in ring order and
    /// each hex's in its order: the world map's list (troved's `worldmapdungeon`).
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
            .flat_map(|hex| {
                let found = self.dungeons_of(hex);
                found
                    .iter()
                    .map(|dungeon| (hex, Arc::clone(dungeon)))
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}
