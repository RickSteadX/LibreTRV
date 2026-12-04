//! Dungeons in an adventure world's ground (docs/worldgen.md
//! section 9): where they stand and how the ground makes room for them. All of it is ours.
//!
//! Each hex of the layout whose zone is a biome's, outside the starting region, holds a list of
//! dungeons ([`AdventureGround::dungeons_of`]) by its biome's row ([`DungeonRow`]): a large dungeon
//! at the row's chance ([`Kits::in_draw`], [`Kits::design_of`], [`crate::dungeons::assemble`]
//! within [`ASSEMBLY_TRIES`]), inside the hex's cell with [`CLEAR_MARGIN`], then lair sites placed
//! by tuning.yaml's `dungeons` ([`Refusal`]). Its floor lies at the median natural ground around
//! its footprints ([`FLOOR_RING`]), on its ground's lower level but in a zone of two levels (the
//! Sundered Uplands, map flag f29; design wg2 section 4): there a lair site draws its level
//! ([`UPPER_LAIRS`]), and a lair, shrine or large dungeon stands on the upper level where
//! [`UPPER_SHARE`] of that ring has one its shape stands floors on. Within its footprints the
//! ground lies flat at its floor, and nothing grows there; around them it eases back to the
//! natural ground ([`FLOOR_RAMP`]), blending where two dungeons' edges meet
//! (`AdventureGround::padded`); its rooms under the floor are dug out by the client's column rule
//! ([`PlacedDungeon::cells`]). An admin may place a kit in a hex ([`AdventureGround::with_placed`],
//! `trvctl world dungeon place`), alone and by the large dungeon's rules.
//!
//! A biome whose row places its lairs in the air ([`DungeonRow::air`], the Sky Realm's islands)
//! draws a hex's lair count by the same weights, each a design not yet used in the hex at a point
//! of the hex, its record (its boss spot) at a height drawn from the row's deciles, with no floor
//! or ramp (`PlacedDungeon::at_height`): its cells take the place of whatever ground they meet.
//! Only the spawn's hex holds none; the rest of the rules are the land's: inside the hex's cell
//! with [`CLEAR_MARGIN`] around it, `site_gap` from the hex's other lairs, within the world's
//! height; and no natural ground stands over it ([`Refusal::Covered`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use libretrv_content::dungeon::Kit;
use libretrv_content::kiwi::Cell;

use super::shapes::{Level, Levels, Pad};
use super::sky::land;
use super::{AdventureGround, Natural, PLATEAU_RADIUS, PLATEAU_RAMP, SEA_LEVEL};
use crate::columns::{AIR_CELL, COLUMN_EDGE, FNV_START, column_origin, fnv};
use crate::data::{self, Data, DungeonRow};
use crate::dungeon_runs::PortalPlan;
use crate::dungeons::{DungeonCells, KitClass, Kits, Layout, PlacedDungeon, assemble};
use crate::worldgen::{mix, smoothstep};
use crate::worlds::{Biome, Realm, ZoneRole};
use crate::zones::Hex;

/// The seeds an assembly takes before the hex holds no dungeon (ours).
pub const ASSEMBLY_TRIES: u64 = 3;

/// How far around a dungeon's pieces the ground holds its own cells only, no cave, ore, plant or
/// decoration, in blocks (ours).
pub const CLEAR_MARGIN: i32 = 3;

/// How far outside a dungeon's footprints the ground its floor lies at is read, in blocks
/// (`AdventureGround::ground_around`; ours, within the official ring of 1 to 4, OBSERVED: a
/// matched official record's root floor lies within 1 block of that ring's median natural ground
/// in 22 of 34 records).
pub const FLOOR_RING: [i32; 2] = [2, 4];

/// The blocks between the points read along each side of that ring (ours: few enough samples).
pub(crate) const FLOOR_STEP: i32 = 4;

/// The share of a two-level zone's lair sites that stand on its upper level (INFERRED: its zones
/// list two lair layers, `lair_giantlands_topside` and `_underside`; OBSERVED, the aw capture's
/// Sundered Uplands: 8 of its 17 lairs and recipe lairs set f6 and stood over y 100, the other 9
/// under it, as did 3 of its 4 outposts).
pub const UPPER_LAIRS: f64 = 0.5;

/// The least share of the points around a dungeon's footprints ([`FLOOR_RING`]) with an upper level
/// for its floor to lie on that level in a two-level zone, where the ground's shape stands floors
/// on it (its shape's `pad_level`): a plate under most of its ring (ours).
pub const UPPER_SHARE: f64 = 0.75;

/// The fewest blocks over which the ground around a dungeon's footprints eases back from its floor
/// to the natural ground ([`PlacedDungeon::ramp`]; ours: a lair's 16-block `site_spread` then
/// rises about 3 blocks a column at most, where the ground inside the ramp is as the ring reads
/// it). A dungeon's ramp is half the largest step from its floor to the ground around it
/// ([`FLOOR_RING`]), from this to [`FLOOR_RAMP_MOST`]. Whether the official server levels the
/// ground around a dungeon is UNKNOWN.
pub const FLOOR_RAMP: i32 = 8;

/// The most blocks of that ramp (ours: a large dungeon's largest step, 78 blocks, then rises
/// about 5 blocks a column, read as for [`FLOOR_RAMP`]).
pub const FLOOR_RAMP_MOST: i32 = 24;

/// How far around a dungeon's pieces the dungeons a map column keeps reach ([`AdventureGround::dungeons_covering`]'s
/// margin at most), in blocks (ours).
pub const NEAR_MARGIN: i32 = 64;

/// The version of how a ground places its dungeons and makes room for them: a change bumps it,
/// since stored edits sit on the ground it makes. A ground with dungeons names it in its profile
/// ([`AdventureGround::profile`]); ours.
pub const PLACING_VERSION: u32 = 5;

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

/// Why a lair site's point held no lair ([`AdventureGround::refusals_of`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Refusal {
    /// The lair, [`CLEAR_MARGIN`] around it included, leaves the hex's cell, or with its ramp
    /// ([`FLOOR_RAMP`]) reaches the spawn's plateau.
    Cell,
    /// Its footprint comes within `site_gap` blocks of another dungeon's of the hex, or its boss
    /// spot within `large_gap` blocks of the large dungeon's plug.
    Gap,
    /// The natural ground under it and around it ([`FLOOR_RING`]) rises and falls by more than
    /// `site_spread` blocks.
    Spread,
    /// The point, or the median ground around the lair, lies on the shore or in the sea, or the
    /// lair reaches past the world's height.
    Sea,
    /// A lair in the air has natural ground over its pieces (OBSERVED: none of the Radiant Ruins'
    /// air currents over a lair's source ran into an island).
    Covered,
    /// A lair site of a two-level zone drawn on its upper level, and too little of the ring around
    /// the point has one ([`UPPER_SHARE`]).
    Level,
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
    /// The portals of each placed dungeon worked out so far, by its origin.
    portals: Mutex<HashMap<[i32; 3], Arc<PortalPlan>>>,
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
            portals: Mutex::default(),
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

    /// A digest of [`PLACING_VERSION`], the kits ([`Kits::digest`]), the biomes' rows and the
    /// tuning that places them.
    pub(super) fn digest(&self) -> u64 {
        let mut digest = FNV_START;
        fnv(&mut digest, &PLACING_VERSION.to_le_bytes());
        fnv(&mut digest, &self.kits.digest().to_le_bytes());
        for (biome, row) in &self.rows {
            fnv(&mut digest, biome.name().as_bytes());
            let recipe = row.recipe.unwrap_or(-1.0);
            for value in row.lairs.iter().chain([&recipe, &row.large]) {
                fnv(&mut digest, &value.to_le_bytes());
            }
            fnv(&mut digest, &[row.from_tier.get(), u8::from(row.mobs)]);
            for height in row.air.iter().flatten() {
                fnv(&mut digest, &height.to_le_bytes());
            }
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
/// `design`, then as one of that design's variations by the draw `variation`.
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

/// The height of a block column of natural height `natural` beside dungeons, each given as its
/// reach, ramp and floor ([`PlacedDungeon::reach`], [`PlacedDungeon::ramp`],
/// [`PlacedDungeon::floor`]): the floor of the first whose footprint holds it, else a blend
/// (ours). Each dungeon whose ramp reaches the column gives the smoothstep from its floor to the
/// natural ground, `floor + (natural − floor) · s`, where `s` is the smoothstep of its reach over
/// its ramp + 1, and weighs `(1 − s) / reach`. Alone, that is its smoothstep, and the natural
/// ground at its ramp + 1; as a ramp ends its weight falls to 0, so no step opens there. Where two
/// ramps meet the height steps more than either alone: two floors 32 apart and 6 blocks apart step
/// 8 a column at most. With it, how strongly the floors pull there ([`Pad::ease`]): 1 in a
/// footprint, `1 − s` of the nearest ramp's smoothstep `s` on the ramps, 0 past them.
pub(super) fn eased(natural: i32, near: impl IntoIterator<Item = (i32, i32, i32)>) -> (i32, f64) {
    let (mut sum, mut weight, mut pull) = (0.0, 0.0, 0.0_f64);
    for (reach, ramp, floor) in near {
        if reach <= 0 {
            return (floor, 1.0);
        }
        if reach > ramp {
            continue;
        }
        let s = smoothstep(f64::from(reach) / f64::from(ramp + 1));
        let w = (1.0 - s) / f64::from(reach);
        sum += w * (f64::from(floor) + f64::from(natural - floor) * s);
        weight += w;
        pull = pull.max(1.0 - s);
    }
    if weight <= 0.0 {
        return (natural, 0.0);
    }
    // Between the lowest and the highest height given: the conversion is exact.
    ((sum / weight).round() as i32, pull)
}

/// The height of `levels` on the upper level (`upper`), where it has one, else on its ground.
fn on_level(levels: Levels, upper: bool) -> Option<i32> {
    if upper {
        levels.upper
    } else {
        Some(levels.base)
    }
}

/// Whether every footprint of `a` stays `gap` blocks clear of every footprint of `b`.
fn apart(a: &PlacedDungeon, b: &PlacedDungeon, gap: i32) -> bool {
    !a.footprints()
        .iter()
        .any(|(low, high)| b.meets(*low, *high, gap))
}

impl AdventureGround {
    /// The ground with dungeons of `kits` standing on it (module docs).
    #[must_use]
    pub fn with_dungeons(mut self, kits: Kits) -> Self {
        self.dungeons = Arc::new(DungeonPlan::new(kits, Data::builtin()));
        self.forget();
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
        self.forget();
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
        let Some(zone) = self.zone_of(hex) else {
            return Vec::new();
        };
        let zone = &self.recipe.zones[zone];
        let (biome, plan) = (zone.biome, &*self.dungeons);
        let air = plan.rows[&biome].air;
        // The Sky Realm's land dungeons keep off its arrival's neighbours (ours).
        let start = if air.is_some() { 0 } else { 1 };
        let sky = self.recipe.realm == Realm::Sky;
        if zone.role != ZoneRole::Biome || (sky && hex.distance(Hex::ORIGIN) <= start) {
            return Vec::new();
        }
        let draw = |salt: u64| {
            mix(self.seed ^ mix(0xD0_6E00 ^ salt ^ mix(hex.q as u64 ^ mix(hex.r as u64))))
        };
        if let Some(air) = air {
            return self.air_lairs(hex, biome, &air, draw, refused);
        }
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
        let two_levels = zone.two_levels();
        for site in 0..weighted(&row.lairs, unit(draw(0x517E))) as u64 {
            let draw = |salt: u64| draw(mix(0x517E ^ site) ^ salt);
            let upper = two_levels && unit(draw(0x1E7E)) < UPPER_LAIRS;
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
            let others = (&placed[..], large);
            if let Some(lair) = self.lair_site(hex, kit, draw, others, upper, refused) {
                recipe_lairs += usize::from(lair.class == KitClass::Recipe);
                placed.push(lair);
            }
        }
        placed
    }

    /// The lairs in the air of `hex`, of `biome`, whose row's record heights are `air`, by the
    /// draw `draw` (module docs), counting in `refused` the points each test refused. An admin's
    /// kit placed in the hex stands alone, as its only lair.
    fn air_lairs(
        &self,
        hex: Hex,
        biome: Biome,
        air: &[f64; 11],
        draw: impl Fn(u64) -> u64,
        refused: &mut BTreeMap<Refusal, usize>,
    ) -> Vec<PlacedDungeon> {
        let plan = &*self.dungeons;
        let named: Vec<Arc<Kit>>;
        let (lairs, count) = match plan.placed.get(&hex) {
            Some(name) => {
                let list = plan.kits.list().iter();
                named = list.filter(|kit| kit.name == *name).cloned().collect();
                (&named[..], 1)
            }
            None => {
                let count = weighted(&plan.rows[&biome].lairs, unit(draw(0x517E)));
                (plan.drawn(biome, KitClass::Lair), count as u64)
            }
        };
        let kits: Vec<&Arc<Kit>> = lairs.iter().collect();
        let (mut used, mut placed) = (BTreeSet::new(), Vec::new());
        for site in 0..count {
            let draw = |salt: u64| draw(mix(0x517E ^ site) ^ salt);
            let Some(kit) = drawn_kit(&plan.kits, &kits, &used, draw(1), draw(2)) else {
                continue;
            };
            used.insert(plan.kits.design_of(kit));
            let Some(layout) = (0..ASSEMBLY_TRIES).find_map(|n| assemble(kit, draw(3 + n))) else {
                continue;
            };
            let tries = u64::from(plan.tuning.site_tries);
            let lair = (0..tries).find_map(|n| {
                let point = self.point_in(hex, [0, 1, 2].map(|k| draw(0x100 + 3 * n + k)));
                // Within the world's height: the conversion is exact.
                let y = land::percentile(air, unit(draw(0x200 + n))).round() as i32;
                match self.air_lair_at(hex, kit, &layout, point, y, &placed) {
                    Ok(lair) => Some(lair),
                    Err(refusal) => {
                        *refused.entry(refusal).or_default() += 1;
                        None
                    }
                }
            });
            placed.extend(lair);
        }
        placed
    }

    /// `layout` of `kit` as a lair of `hex` in the air, its root's plug at `point`, its record at
    /// the height `y`, beside `others`, the hex's lairs so far, if the point holds it (module
    /// docs).
    fn air_lair_at(
        &self,
        hex: Hex,
        kit: &Arc<Kit>,
        layout: &Layout,
        [x, z]: [i32; 2],
        y: i32,
        others: &[PlacedDungeon],
    ) -> Result<PlacedDungeon, Refusal> {
        let lair = PlacedDungeon::new(Arc::clone(kit), layout.clone(), [x, 0, z])
            .with_class(self.dungeons.kits.class_of(kit));
        let record = lair.record_spot()[1];
        let lair = lair.at_height(y - record);
        self.fits(hex, &lair)?;
        let gap = self.dungeons.tuning.site_gap;
        if !others.iter().all(|other| apart(&lair, other, gap)) {
            return Err(Refusal::Gap);
        }
        // Open sky over it: no natural ground over its highest cell, read every few blocks.
        let ((_, high), sky) = (lair.bounds(), self.sky.as_ref());
        let along = |low: i32, high: i32| (low..high).step_by(4).chain([high]);
        let covered = lair.footprints().iter().any(|&(low, top)| {
            along(low[0], top[0]).any(|x| {
                along(low[1], top[1]).any(|z| {
                    let ground = sky.and_then(|sky| sky.land().natural_top(x, z));
                    ground.is_some_and(|(y, _)| y > high[1])
                })
            })
        });
        if covered {
            return Err(Refusal::Covered);
        }
        Ok(lair)
    }

    /// A kit of `kits` at `hex`'s site, its root's plug one cell above the median natural ground
    /// around its footprints (module docs).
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
        let layout = (0..ASSEMBLY_TRIES).find_map(|n| assemble(kit, draw(3 + n)))?;
        let placed = PlacedDungeon::new(Arc::clone(kit), layout, [x, 0, z])
            .with_class(self.dungeons.kits.class_of(kit));
        let (placed, _) = self.on_ground(placed)?;
        if !placed.upper() && self.wet(x, z) {
            return None;
        }
        self.fits(hex, &placed).ok()?;
        Some(placed)
    }

    /// `placed` on the ground ([`AdventureGround::placed_on`]): on the upper level in a two-level
    /// zone where [`UPPER_SHARE`] of the ring around it has one its shape stands floors on, else
    /// on the lower ground.
    pub(super) fn on_ground(&self, placed: PlacedDungeon) -> Option<(PlacedDungeon, Vec<i32>)> {
        let around = self.levels_around(&placed);
        let [x, _, z] = placed.origin;
        let two_levels =
            (self.zone_at(x, z)).is_some_and(|zone| self.recipe.zones[zone].two_levels());
        let upper = two_levels && self.stands_upper(&placed, &around);
        self.placed_on(placed, upper, around)
    }

    /// `placed` on the upper level (`upper`) or its lower ground, `around` the natural levels
    /// around its footprints ([`AdventureGround::levels_around`]), and that level's heights there,
    /// sorted: its root's plug one cell above their median, its ramp ([`FLOOR_RAMP`]) half the
    /// largest step from its floor to them. `None` where the floor would lie at or under its
    /// site's liquid of any kind ([`AdventureGround::liquid_top`]), or on legacy ground on the
    /// shore or under the sea's level.
    fn placed_on(
        &self,
        placed: PlacedDungeon,
        upper: bool,
        around: Vec<Levels>,
    ) -> Option<(PlacedDungeon, Vec<i32>)> {
        let mut heights: Vec<i32> = (around.into_iter())
            .filter_map(|levels| on_level(levels, upper))
            .collect();
        heights.sort_unstable();
        let floor = *heights.get(heights.len() / 2)?;
        let [x, _, z] = placed.origin;
        // Legacy ground under the sea's level is shore; a redone shape's dry ground there is land
        // (the Uplands' floor lies under it on a third of its columns, OBSERVED dry).
        let legacy = self.legacy_of(self.natural_at(x, z).zone).is_some();
        let liquid = self.liquid_top(x, z).map(|(top, _)| top);
        let least = liquid.max(legacy.then_some(SEA_LEVEL));
        if least.is_some_and(|least| floor <= least + 1) {
            return None;
        }
        // Sorted: the largest step is to the lowest or the highest.
        let step = (floor - heights[0]).max(heights[heights.len() - 1] - floor);
        let ramp = (step / 2).clamp(FLOOR_RAMP, FLOOR_RAMP_MOST);
        let placed = placed.with_floor(floor).with_ramp(ramp);
        let placed = if upper { placed.on_upper() } else { placed };
        Some((placed, heights))
    }

    /// Whether `placed`, `around` the levels of the ring around its footprints, stands on its
    /// ground's upper level: [`UPPER_SHARE`] of the ring has one, and its shape stands a floor at
    /// their median on it ([`super::shapes::Shape::pad_level`]; a canopy's shape stands none).
    fn stands_upper(&self, placed: &PlacedDungeon, around: &[Levels]) -> bool {
        let mut uppers: Vec<i32> = around.iter().filter_map(|levels| levels.upper).collect();
        // A few dozen points: the conversions are exact.
        if uppers.is_empty() || (uppers.len() as f64) < UPPER_SHARE * around.len() as f64 {
            return false;
        }
        uppers.sort_unstable();
        let [x, _, z] = placed.origin;
        let natural = self.natural_at(x, z);
        let shape = self.shape_of(natural.zone);
        shape.pad_level(&natural, uppers[uppers.len() / 2]) == Level::Upper
    }

    /// Whether `placed`, a dungeon of `hex`, stays within the world's height, inside the hex's
    /// cell with [`CLEAR_MARGIN`] around it, and with its ramp clear of the spawn's plateau.
    pub(super) fn fits(&self, hex: Hex, placed: &PlacedDungeon) -> Result<(), Refusal> {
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
        // Its ramp clear of the spawn's plateau and the plateau's ramp.
        let (px, pz) = (self.spawn[0], self.spawn[1]);
        let m = placed.ramp().max(CLEAR_MARGIN);
        let dx = (f64::from(x0 - m) - px)
            .max(px - f64::from(x1 + m))
            .max(0.0);
        let dz = (f64::from(z0 - m) - pz)
            .max(pz - f64::from(z1 + m))
            .max(0.0);
        let clear = PLATEAU_RADIUS + PLATEAU_RAMP;
        if dx * dx + dz * dz <= clear * clear {
            return Err(Refusal::Cell);
        }
        Ok(())
    }

    /// `kit` as a lair site of `hex` beside `others`, the hex's dungeons so far and the plug of
    /// its large dungeon, on its upper level where `upper`: assembled once by `draw`'s seeds and
    /// tried at the site's points (module docs), each point refused counted in `refused`.
    fn lair_site(
        &self,
        hex: Hex,
        kit: &Arc<Kit>,
        draw: impl Fn(u64) -> u64,
        others: (&[PlacedDungeon], Option<[i32; 3]>),
        upper: bool,
        refused: &mut BTreeMap<Refusal, usize>,
    ) -> Option<PlacedDungeon> {
        let layout = (0..ASSEMBLY_TRIES).find_map(|n| assemble(kit, draw(3 + n)))?;
        (0..u64::from(self.dungeons.tuning.site_tries)).find_map(|n| {
            let point = self.point_in(hex, [0, 1, 2].map(|k| draw(0x100 + 3 * n + k)));
            match self.lair_at(hex, kit, &layout, point, others, upper) {
                Ok(lair) => Some(lair),
                Err(refusal) => {
                    *refused.entry(refusal).or_default() += 1;
                    None
                }
            }
        })
    }

    /// `layout` of `kit` as a lair of `hex` at `point`, its plug one cell above the median natural
    /// ground around its footprints on the upper level where `upper`, else on the lower ground,
    /// beside `others`, the hex's dungeons so far and the plug of its large dungeon, if the point
    /// holds it (module docs).
    fn lair_at(
        &self,
        hex: Hex,
        kit: &Arc<Kit>,
        layout: &Layout,
        [x, z]: [i32; 2],
        (others, large): (&[PlacedDungeon], Option<[i32; 3]>),
        upper: bool,
    ) -> Result<PlacedDungeon, Refusal> {
        // Water under an upper level's lair is no matter.
        if !upper && self.wet(x, z) {
            return Err(Refusal::Sea);
        }
        let lair = PlacedDungeon::new(Arc::clone(kit), layout.clone(), [x, 0, z])
            .with_class(self.dungeons.kits.class_of(kit));
        let around = self.levels_around(&lair);
        if upper && !self.stands_upper(&lair, &around) {
            return Err(Refusal::Level);
        }
        let (lair, around) = self.placed_on(lair, upper, around).ok_or(Refusal::Sea)?;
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
        // A 3 × 3 grid over its footprint's box, and the ring around it, on its level.
        let ([x0, z0], [x1, z1]) = lair.extent();
        let grid = |low: i32, high: i32| [low, low + (high - low) / 2, high];
        let upper = lair.upper();
        let heights = grid(x0, x1).into_iter().flat_map(|x| {
            grid(z0, z1)
                .into_iter()
                .filter_map(move |z| on_level(self.levels_planned(x, z), upper))
        });
        let (low, high) = heights
            .chain(around)
            .fold((i32::MAX, i32::MIN), |(low, high), y| {
                (low.min(y), high.max(y))
            });
        if high - low > tuning.site_spread {
            return Err(Refusal::Spread);
        }
        Ok(lair)
    }

    /// The natural heights, sorted, around `placed`'s footprints on the level it stands on
    /// ([`PlacedDungeon::upper`]; the points with none left out): [`AdventureGround::levels_around`].
    #[cfg(test)]
    pub(super) fn ground_around(&self, placed: &PlacedDungeon) -> Vec<i32> {
        let mut heights: Vec<i32> = (self.levels_around(placed).into_iter())
            .filter_map(|levels| on_level(levels, placed.upper()))
            .collect();
        heights.sort_unstable();
        heights
    }

    /// The natural levels ([`AdventureGround::levels_planned`]) around `placed`'s footprints:
    /// [`FLOOR_RING`] blocks outside each footprint's sides, every [`FLOOR_STEP`] blocks along
    /// them and at their corners, but for points inside or beside a footprint.
    pub(super) fn levels_around(&self, placed: &PlacedDungeon) -> Vec<Levels> {
        let along = |low: i32, high: i32| {
            let steps = (0..).map(move |n| low + n * FLOOR_STEP);
            steps.take_while(move |&at| at < high).chain([high])
        };
        let mut points = BTreeSet::new();
        for &(low, high) in placed.footprints() {
            for out in FLOOR_RING {
                let ([x0, z0], [x1, z1]) =
                    ([low[0] - out, low[1] - out], [high[0] + out, high[1] + out]);
                points.extend(along(x0, x1).flat_map(|x| [[x, z0], [x, z1]]));
                points.extend(along(z0, z1).flat_map(|z| [[x0, z], [x1, z]]));
            }
        }
        points
            .into_iter()
            .filter(|&[x, z]| !placed.covers(x, z, 1))
            .map(|[x, z]| self.levels_planned(x, z))
            .collect()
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
        let found: Vec<Arc<PlacedDungeon>> = (home.within_two().into_iter())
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

    /// The floor at `(x, z)`, `natural` its column's own ground (design wg2 3.3 step 7): under a
    /// lot's floor in its column ([`super::lots`]), a dungeon's or a spawn shrine's
    /// ([`super::shrines`]) floor within its pieces' footprints, easing back to the column's own
    /// height over their ramps around them ([`eased`]), its own height elsewhere. A floor on an
    /// upper level ([`Level::Upper`], a lair or a shrine on a slab) gives an Upper pad, eased from
    /// the column's upper top, and leaves its Base height to the lower ground's floors. Within its
    /// shape's keep-out of a footprint or a lot, the column's own height is its shape's plan
    /// height.
    pub(super) fn padded(&self, x: i32, z: i32, natural: &Natural) -> Pad {
        if let Some(lot) = self.lot_of(x, z) {
            return Pad::none(lot.floor - 1);
        }
        let bare = self.dungeons.is_empty() && !self.has_shrines();
        if bare && self.plots_empty() {
            return Pad::none(natural.height);
        }
        let shape = self.shape_of(natural.zone);
        let keep = shape.keep_out();
        let height = if keep > 0 && self.meets_footprint([x, z], [x, z], keep) {
            shape.plan_height(natural)
        } else {
            natural.height
        };
        if bare {
            return Pad::none(height);
        }
        let near = if self.dungeons.is_empty() {
            Vec::new()
        } else {
            self.dungeons_covering(x, z, FLOOR_RAMP_MOST)
        };
        // The floors on `level`.
        let on = |level: Level| {
            let shrines = (self.shrine_floors(x, z))
                .filter(move |&(_, _, _, on)| on == level)
                .map(|(reach, ramp, floor, _)| (reach, ramp, floor));
            let dungeons = (near.iter())
                .filter(move |dungeon| dungeon.upper() == (level == Level::Upper))
                .map(|dungeon| (dungeon.reach(x, z), dungeon.ramp(), dungeon.floor()));
            shrines.chain(dungeons)
        };
        let (base, pull) = eased(height, on(Level::Base));
        let upper = || on(Level::Upper).filter(|&(reach, ramp, _)| reach <= ramp);
        if let Some((_, _, floor)) = upper().next() {
            let from = shape.upper(natural).unwrap_or(floor);
            let (y, ease) = eased(from, upper());
            return Pad {
                level: Level::Upper,
                y,
                ease,
                floor: base,
            };
        }
        Pad {
            level: Level::Base,
            y: base,
            ease: pull,
            floor: base,
        }
    }

    /// Whether the box of block columns from `low` to `high` comes within `margin` of a dungeon's
    /// or a spawn shrine's footprint, or of a lot's column; `margin` at most [`NEAR_MARGIN`] less
    /// half the box.
    pub(super) fn meets_footprint(&self, low: [i32; 2], high: [i32; 2], margin: i32) -> bool {
        let wide = (
            [low[0] - margin, low[1] - margin],
            [high[0] + margin, high[1] + margin],
        );
        let mut lots = (column_origin(wide.0[0], 0)[0]..=wide.1[0]).step_by(COLUMN_EDGE as usize);
        let in_lot = lots.any(|x| {
            (column_origin(0, wide.0[1])[1]..=wide.1[1])
                .step_by(COLUMN_EDGE as usize)
                .any(|z| self.lot_of(x, z).is_some())
        });
        if in_lot
            || self
                .shrines()
                .iter()
                .any(|s| s.dungeon.meets(low, high, margin))
        {
            return true;
        }
        if self.dungeons.is_empty() {
            return false;
        }
        let centre = [low[0] / 2 + high[0] / 2, low[1] / 2 + high[1] / 2];
        self.dungeons_by_column(column_origin(centre[0], centre[1]))
            .iter()
            .any(|dungeon| dungeon.meets(low, high, margin))
    }

    /// Whether nothing grows at `(x, z)`: in a lot, or [`AdventureGround::near_dungeon`].
    pub(super) fn cleared(&self, x: i32, z: i32) -> bool {
        self.lot_of(x, z).is_some() || self.near_dungeon(x, z)
    }

    /// Whether `(x, z)` lies within [`CLEAR_MARGIN`] of a dungeon's pieces or a spawn shrine's.
    pub(super) fn near_dungeon(&self, x: i32, z: i32) -> bool {
        self.meets_dungeon([x, z], [x, z])
    }

    /// Whether the box of block columns from `low` to `high`, both inclusive, comes within
    /// [`CLEAR_MARGIN`] of a dungeon's pieces or a spawn shrine's. The box is a few blocks across,
    /// as a decoration's reach is: the dungeons near its centre's map column cover it.
    pub(super) fn meets_dungeon(&self, low: [i32; 2], high: [i32; 2]) -> bool {
        if self.meets_shrine(low, high) {
            return true;
        }
        if self.dungeons.is_empty() {
            return false;
        }
        let half = |axis: usize| (high[axis] - low[axis] + 1) / 2;
        debug_assert!(half(0).max(half(1)) + CLEAR_MARGIN <= NEAR_MARGIN);
        let centre = [low[0] + half(0), low[1] + half(1)];
        self.dungeons_by_column(column_origin(centre[0], centre[1]))
            .iter()
            .any(|dungeon| dungeon.meets(low, high, CLEAR_MARGIN))
    }

    /// Lets go of the placed dungeons' cells kept ([`AdventureGround::shed`]).
    pub(super) fn shed_dungeon_cells(&self) {
        let memo = &mut *self
            .dungeons
            .cells
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *memo = CellsMemo::default();
    }

    /// A placed dungeon's portals ([`PortalPlan::of`] with its cells), worked out once a ground: a
    /// big dungeon's walks take a world's thread tens of milliseconds.
    pub fn dungeon_portals(&self, dungeon: &PlacedDungeon) -> Arc<PortalPlan> {
        let memo = || (self.dungeons.portals.lock()).unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = memo().get(&dungeon.origin) {
            return Arc::clone(found);
        }
        let began = std::time::Instant::now();
        let plan = Arc::new(PortalPlan::of(dungeon, &self.dungeon_cells(dungeon)));
        let ms = began.elapsed().as_secs_f64() * 1000.0;
        tracing::debug!(kit = %dungeon.kit.name, ms, "a dungeon's portals planned");
        memo().insert(dungeon.origin, Arc::clone(&plan));
        plan
    }

    /// A placed dungeon's cells, kept within the ground's budget of cells (its memo of cells).
    pub fn dungeon_cells(&self, dungeon: &PlacedDungeon) -> Arc<DungeonCells> {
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

    /// The dungeons' cell at `(x, y, z)`: `Some` where a spawn shrine or a dungeon holds a block
    /// or a carve's air.
    pub(super) fn dungeon_cell(&self, x: i32, y: i32, z: i32) -> Option<Cell> {
        if let Some(cell) = self.shrine_cell(x, y, z) {
            return Some(cell.unwrap_or(AIR_CELL));
        }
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
    /// each hex's in its order: the world map's list (trvd's `worldmapdungeon`).
    #[must_use]
    pub fn mapped_dungeons(&self) -> Vec<(Hex, Arc<PlacedDungeon>)> {
        (0..=MAP_RINGS)
            .flat_map(|ring| self.spawn_hex.ring(ring))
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
