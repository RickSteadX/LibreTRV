//! World generation behind the plaza (docs/worldgen.md): the hub keeps its protected plaza as
//! captured, and every other map column is generated, a pure function of a seed, the plaza and
//! the column's position.
//!
//! [`plaza`] finds the plaza among the captured columns ([`PlazaCut`]), and [`Generator`] makes the
//! ground behind it; [`crate::ColumnSet::with_plaza`] puts the two together. Nothing of a capture
//! goes into the code. The ground is the same on every run and machine (`crate::terrain`): integer
//! hashing, exact `f64` arithmetic only (no `sin`, `exp`, `powf` or `mul_add`) and sorted loops; a
//! change to the algorithm bumps [`GEN_VERSION`].
//!
//! The height: `h = round(Hs + s * (H0 + rise + A * n(x, z) - Hs))`, `s = smoothstep(min(d, R) /
//! R)`, with `n` octaves of value noise, `H0` the plaza edge's median ground and `d`, `Hs` from the
//! seam field. The relief's numbers, the soil, the decorations, the lots and the tint's noise are
//! the plaza's season's row of data/hub_ground.yaml ([`crate::hub_ground`]), picked by the edge's
//! ground cell; the default row's relief is [`WAVELENGTH`], [`AMPLITUDE`], [`RAMP`] and
//! [`OCTAVES`] (ours, docs/worldgen.md decision D3), its soil the edge's layers, and it has no
//! decorations, lots or tint noise.
//!
//! The seam field ([`SeamField`]): 1. the edge cells, the plaza's columns next to a generated one;
//! 2. their ground, the top solid cell past [`DECORATION_KINDS`] when unprotected and of
//! [`GROUND_KINDS`]; 3. their seam height, kept within [`SEAM_RANGE`] of `H0` and averaged over
//! [`SEAM_SMOOTHING`] blocks; 4. a raster of the Chebyshev distance `d` to the nearest edge cell,
//! up to `R`.
//!
//! The layers ([`Recipe`]): the most common edge cell at each depth, its data words' bits 0 to 23
//! ([`MATERIAL_BITS`]; FACT for the bit order, docs/research/protocol-map/world.md section 2.1),
//! solid cells at light 0 (OBSERVED: 0 in all but 60,798 of 141 million solid cells,
//! docs/research/s9-map-columns.md section 3).
//!
//! The tint ([`TintField`]): a chunk's fixed part starts with two fields at its 8 corners, the
//! client's tint of its blocks (FACT, docs/research/protocol-map/world.md section 2.4), which
//! neighbouring chunks share (OBSERVED: 99.6 % of the sideways pairs of the hub capture); generated
//! corners take the plaza's values or their `1/d^4` mean (OBSERVED in the hub capture: 0.02 to 0.03
//! per corner sideways, up to 0.24 between two heights), blended into the row's noise over its
//! ramp when it has one. A world whose file has a `tint` table (the Drowned World's) takes each
//! corner from its ground family's noise instead (`FamilyTable`).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::ops::{Range, RangeInclusive};
use std::sync::{Arc, Mutex, PoisonError};

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use crate::adventure::decorations::Decorations;
use crate::adventure::{Simplex, clamp01, ground_in, to_segment};
use crate::columns::{
    AIR_CELL, COLUMN_EDGE, COLUMN_HEIGHT, ColumnData, FNV_START, KiwiShell, SKY_LIGHT, SOLID_LIGHT,
    ShellTemplate, column_origin, fnv, is_protected_cell,
};
use crate::cornerstone::PlotSpec;
use crate::error::WorldError;
use crate::hub_ground::{
    GROWTH_GRID, HubGround, HubGrowth, HubLot, HubPlaced, Relief, SoilRule, TintNoise, lots,
};
use crate::zones::{Hex, ZoneLayout};

/// The generator's version, in the terrain's profile id (`beyond=gen/2`): a change to the
/// algorithm bumps it, since stored edits sit on the ground it makes (2: data/hub_ground.yaml's
/// rows).
pub const GEN_VERSION: u32 = 2;

/// λ, the longest wavelength of the noise, in blocks: hills about 100 blocks apart; ours (D3).
pub const WAVELENGTH: f64 = 96.0;

/// A, how far the ground rises and falls around `H0`, in blocks; ours (D3).
pub const AMPLITUDE: f64 = 16.0;

/// R, the blocks of gentle ground from the plaza's edge to the full relief; ours (D3).
pub const RAMP: i32 = 48;

/// Octaves of the noise: wavelengths λ, λ/2, λ/4, weights 1, 1/2, 1/4; ours.
pub const OCTAVES: u32 = 3;

/// The highest ground; ours, below the column's 256 so that the air above shows.
pub const MAX_GROUND: i32 = 240;

/// The lowest ground lies this many blocks above the recipe's bottom layers; ours.
pub const BOTTOM_MARGIN: i32 = 4;

/// `H0` comes from the edge only when at least this many edge cells have ground; ours.
pub const MIN_EDGE_GROUND: usize = 32;

/// The seam height is kept within this many blocks of `H0`; ours.
pub const SEAM_RANGE: i32 = 16;

/// The seam height is averaged over the edge cells within this many blocks (Chebyshev); ours.
pub const SEAM_SMOOTHING: i32 = 4;

/// The depths with a cell of their own in the recipe: 0 (the ground) to 8.
pub const DEPTH_CELLS: usize = 9;

/// The depths below the ground the deep cell is taken over.
const DEEP_DEPTHS: RangeInclusive<i32> = 9..=30;

/// The bottom layers, `y` 0 to 3, each with a cell of its own in the recipe.
pub const BOTTOM_CELLS: usize = 4;

/// The heights above the ground the air cell is taken over.
const AIR_HEIGHTS: RangeInclusive<i32> = 1..=8;

/// The small decorations the edge's ground is found under: grass tufts, bushes, flowers and reeds
/// (FACT: the kinds of hardness 100 and maximum health 1, [`crate::block_kinds`];
/// docs/research/protocol-map/mining.md section 2.1).
pub const DECORATION_KINDS: [u16; 4] = [8, 9, 34, 106];

/// The kinds of ground: dirt, grass, stone, sand, snow and glowing grass (FACT for 1, 2, 3, 20 and
/// 104, mining.md section 2.1; INFERRED for 100, which the install's tundra snow uses,
/// docs/worldgen.md section 2).
pub const GROUND_KINDS: [u16; 6] = [1, 2, 3, 20, 100, 104];

/// The data bits a generated cell keeps: 0 to 23, the material value (FACT for the bit order,
/// docs/research/protocol-map/world.md section 2.1). No wire bit 30, so no protection, and no
/// rotation.
pub const MATERIAL_BITS: u32 = 0x00FF_FFFF;

/// What the generator is given besides the plaza (trvd: `world.map_seed`); its other parameters
/// are this module's consts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct GenSettings {
    /// The seed of the noise.
    pub seed: u64,
}

/// The splitmix64 finaliser: a bijection of 64-bit words that spreads every bit over all of them.
pub(crate) fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The noise's value at the lattice point `(ix, iz)` of `octave`, in -1 to 1: the top 53 bits of
/// a hash, which an `f64` holds exactly, scaled by a power of two.
fn lattice(seed: u64, octave: u32, ix: i64, iz: i64) -> f64 {
    // The two's complement bits of the coordinates.
    let hash = mix(seed ^ mix(u64::from(octave) ^ mix(ix as u64 ^ mix(iz as u64))));
    (hash >> 11) as f64 / (1u64 << 52) as f64 - 1.0
}

/// The quintic fade, `6t^5 - 15t^4 + 10t^3`.
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Value noise of `octave` with lattice spacing `wave` blocks at `(x, z)`, in -1 to 1.
pub(crate) fn value_noise(seed: u64, octave: u32, x: f64, z: f64, wave: f64) -> f64 {
    let (fx, fz) = (x / wave, z / wave);
    let (cx, cz) = (fx.floor(), fz.floor());
    let (tx, tz) = (fade(fx - cx), fade(fz - cz));
    // Whole numbers far inside the range of an i64: the conversion is exact.
    let (ix, iz) = (cx as i64, cz as i64);
    let a = lattice(seed, octave, ix, iz);
    let b = lattice(seed, octave, ix + 1, iz);
    let c = lattice(seed, octave, ix, iz + 1);
    let d = lattice(seed, octave, ix + 1, iz + 1);
    let near = a + (b - a) * tx;
    let far = c + (d - c) * tx;
    near + (far - near) * tz
}

/// `n(x, z)` (module docs): `relief`'s octaves of value noise, in -1 to 1.
fn noise(seed: u64, x: i32, z: i32, relief: &Relief) -> f64 {
    let (x, z) = (f64::from(x), f64::from(z));
    let (mut sum, mut weight, mut total, mut wave) = (0.0, 1.0, 0.0, relief.wavelength);
    for octave in 0..relief.octaves {
        sum += weight * value_noise(seed, octave, x, z, wave);
        total += weight;
        weight *= relief.persistence;
        wave *= 0.5;
    }
    sum / total
}

/// `3t^2 - 2t^3` of `t` kept within 0 to 1.
pub(crate) fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A solid cell as the recipe holds it: its material bits, light 0.
fn solid_cell(cell: Cell) -> Cell {
    Cell {
        kind: cell.kind,
        data: cell.data & MATERIAL_BITS,
        light: SOLID_LIGHT,
    }
}

/// An air cell as the recipe holds it: its material bits and its light as captured.
fn air_cell(cell: Cell) -> Cell {
    Cell {
        kind: 0,
        data: cell.data & MATERIAL_BITS,
        light: cell.light,
    }
}

/// The plaza's columns read at world positions.
struct PlazaCells<'a> {
    columns: &'a HashMap<[i32; 2], Arc<ColumnData>>,
}

impl PlazaCells<'_> {
    /// The cell at `(x, y, z)`: [`crate::AIR_CELL`] in a chunk without cells, `None` outside the
    /// plaza's columns or their height.
    fn cell(&self, x: i32, y: i32, z: i32) -> Option<Cell> {
        let origin = column_origin(x, z);
        let column = self.columns.get(&origin)?;
        // Inside the column: 0 to 15.
        let (lx, lz) = ((x - origin[0]) as usize, (z - origin[1]) as usize);
        column.cell(lx, usize::try_from(y).ok()?, lz)
    }

    /// The ground of the block column `(x, z)` (module docs, the seam field's step 2).
    fn ground(&self, x: i32, z: i32) -> Option<i32> {
        for y in (0..COLUMN_HEIGHT).rev() {
            let cell = self.cell(x, y, z)?;
            if cell.kind == 0 || DECORATION_KINDS.contains(&cell.kind) {
                continue;
            }
            return (!is_protected_cell(cell) && GROUND_KINDS.contains(&cell.kind)).then_some(y);
        }
        None
    }
}

/// The 8 neighbours of a column origin, in a fixed order.
fn neighbours(origin: [i32; 2]) -> impl Iterator<Item = [i32; 2]> {
    const STEPS: [(i32, i32); 8] = [
        (-1, -1),
        (0, -1),
        (1, -1),
        (-1, 0),
        (1, 0),
        (-1, 1),
        (0, 1),
        (1, 1),
    ];
    STEPS.into_iter().filter_map(move |(dx, dz)| {
        Some([
            origin[0].checked_add(dx * COLUMN_EDGE)?,
            origin[1].checked_add(dz * COLUMN_EDGE)?,
        ])
    })
}

/// Chebyshev distance in columns between two column origins.
fn columns_apart(a: [i32; 2], b: [i32; 2]) -> u32 {
    let dx = (i64::from(a[0]) - i64::from(b[0])).unsigned_abs();
    let dz = (i64::from(a[1]) - i64::from(b[1])).unsigned_abs();
    u32::try_from(dx.max(dz) / COLUMN_EDGE as u64).unwrap_or(u32::MAX)
}

/// One 8-connected component of protected columns ([`plaza`]), by counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProtectedComponent {
    /// Its columns.
    pub columns: usize,
    /// Its Chebyshev distance in columns from the spawn's column: 0 for the spawn's own.
    pub distance: u32,
    /// Whether it holds the spawn's column: the plaza's.
    pub spawn: bool,
}

/// Where the plaza lies among captured columns ([`plaza`]; docs/worldgen.md section 1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlazaCut {
    /// The origins kept as captured: the spawn's protected component and the holes in it that a
    /// captured column holds; empty when the spawn's column is not protected.
    pub kept: BTreeSet<[i32; 2]>,
    /// Every protected component: the spawn's first, then the others by distance from the
    /// spawn's column, the largest first.
    pub components: Vec<ProtectedComponent>,
    /// The holes: origins inside the spawn's component that the outside cannot reach in
    /// 4-connected steps, whether a captured column holds them or not.
    pub holes: BTreeSet<[i32; 2]>,
    /// The origins no captured column holds that the plaza runs into, where generated ground
    /// cuts it: the 8-neighbours of a kept origin and the holes without a column.
    pub missing: BTreeSet<[i32; 2]>,
}

impl PlazaCut {
    /// Whether the spawn's column is protected, so the plaza lies around it.
    pub fn around_spawn(&self) -> bool {
        !self.kept.is_empty()
    }
}

/// The plaza among `columns`, captured column origins each with whether its column is protected
/// ([`ColumnData::is_protected`]): the 8-connected component of protected columns that holds the
/// column origin `spawn`, plus every origin the outside cannot reach from it in 4-connected steps
/// (the holes) that a column holds (docs/worldgen.md section 1, rules 1 and 2). Every protected
/// component is counted. When `spawn` is not a protected column, nothing is kept; the caller
/// falls back to the entry's columns (rule 3).
pub fn plaza(columns: &BTreeMap<[i32; 2], bool>, spawn: [i32; 2]) -> PlazaCut {
    let protected = |origin: &[i32; 2]| columns.get(origin) == Some(&true);
    // The components, in the order of their lowest origin.
    let mut label: HashMap<[i32; 2], usize> = HashMap::new();
    let mut found: Vec<Vec<[i32; 2]>> = Vec::new();
    for (&start, _) in columns.iter().filter(|(_, is)| **is) {
        if label.contains_key(&start) {
            continue;
        }
        let id = found.len();
        label.insert(start, id);
        let mut members = vec![start];
        let mut next = 0;
        while let Some(&at) = members.get(next) {
            next += 1;
            for neighbour in neighbours(at) {
                if protected(&neighbour) && !label.contains_key(&neighbour) {
                    label.insert(neighbour, id);
                    members.push(neighbour);
                }
            }
        }
        members.sort_unstable();
        found.push(members);
    }
    let own = label.get(&spawn).copied();
    let mut components: Vec<(ProtectedComponent, [i32; 2])> = found
        .iter()
        .enumerate()
        .map(|(id, members)| {
            let distance = members
                .iter()
                .map(|&origin| columns_apart(origin, spawn))
                .min()
                .unwrap_or(0);
            let component = ProtectedComponent {
                columns: members.len(),
                distance,
                spawn: own == Some(id),
            };
            (component, members[0])
        })
        .collect();
    components.sort_by_key(|(c, first)| (!c.spawn, c.distance, Reverse(c.columns), *first));
    let components = components.into_iter().map(|(c, _)| c).collect();
    let Some(own) = own else {
        return PlazaCut {
            components,
            ..PlazaCut::default()
        };
    };
    let component: BTreeSet<[i32; 2]> = found[own].iter().copied().collect();
    let holes = holes_of(&component);
    let kept: BTreeSet<[i32; 2]> = component
        .iter()
        .chain(holes.iter().filter(|hole| columns.contains_key(*hole)))
        .copied()
        .collect();
    let missing = kept
        .iter()
        .flat_map(|&origin| neighbours(origin))
        .chain(holes.iter().copied())
        .filter(|origin| !columns.contains_key(origin))
        .collect();
    PlazaCut {
        kept,
        components,
        holes,
        missing,
    }
}

/// The origins inside `component` (column origins) that the outside cannot reach in 4-connected
/// steps through origins outside it: a flood from the border of its box widened by one column.
fn holes_of(component: &BTreeSet<[i32; 2]>) -> BTreeSet<[i32; 2]> {
    let (Some(min_x), Some(max_x)) = (
        component.iter().map(|o| o[0]).min(),
        component.iter().map(|o| o[0]).max(),
    ) else {
        return BTreeSet::new();
    };
    let (min_z, max_z) = (
        component.iter().map(|o| o[1]).min().unwrap_or(0),
        component.iter().map(|o| o[1]).max().unwrap_or(0),
    );
    let step = i64::from(COLUMN_EDGE);
    // In columns, inside the widened box: (0, 0) is one column below the minimum corner.
    let width = (i64::from(max_x) - i64::from(min_x)) / step + 3;
    let depth = (i64::from(max_z) - i64::from(min_z)) / step + 3;
    let (Ok(width), Ok(depth)) = (usize::try_from(width), usize::try_from(depth)) else {
        return BTreeSet::new();
    };
    let at = |i: usize, j: usize| -> [i64; 2] {
        [
            i64::from(min_x) + (i as i64 - 1) * step,
            i64::from(min_z) + (j as i64 - 1) * step,
        ]
    };
    let inside = |i: usize, j: usize| {
        let [x, z] = at(i, j);
        matches!((i32::try_from(x), i32::try_from(z)), (Ok(x), Ok(z)) if component.contains(&[x, z]))
    };
    let mut reached = vec![false; width * depth];
    let mut queue: Vec<(usize, usize)> = Vec::new();
    for i in 0..width {
        for j in [0, depth - 1] {
            queue.push((i, j));
        }
    }
    for j in 0..depth {
        for i in [0, width - 1] {
            queue.push((i, j));
        }
    }
    for &(i, j) in &queue {
        reached[j * width + i] = true;
    }
    let mut next = 0;
    while let Some(&(i, j)) = queue.get(next) {
        next += 1;
        let steps = [
            (i.wrapping_sub(1), j),
            (i + 1, j),
            (i, j.wrapping_sub(1)),
            (i, j + 1),
        ];
        for (ni, nj) in steps {
            if ni >= width || nj >= depth || reached[nj * width + ni] || inside(ni, nj) {
                continue;
            }
            reached[nj * width + ni] = true;
            queue.push((ni, nj));
        }
    }
    let mut holes = BTreeSet::new();
    for j in 0..depth {
        for i in 0..width {
            if reached[j * width + i] || inside(i, j) {
                continue;
            }
            let [x, z] = at(i, j);
            if let (Ok(x), Ok(z)) = (i32::try_from(x), i32::try_from(z)) {
                holes.insert([x, z]);
            }
        }
    }
    holes
}

/// One edge cell of the plaza (module docs, the seam field).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeCell {
    /// Its block column's x.
    pub x: i32,
    /// Its block column's z.
    pub z: i32,
    /// Its ground's height, `None` where the top solid cell is protected or no ground (the wall,
    /// a building).
    pub ground: Option<i32>,
    /// Its seam height `g`: the ground kept within [`SEAM_RANGE`] of `H0`, or `H0`, averaged over
    /// the edge cells within [`SEAM_SMOOTHING`] blocks.
    pub seam: f64,
}

/// The block columns of the plaza `columns` with a 4-neighbour outside them, by x then z.
fn edge_cells(columns: &HashMap<[i32; 2], Arc<ColumnData>>) -> Vec<(i32, i32)> {
    let mut origins: Vec<[i32; 2]> = columns.keys().copied().collect();
    origins.sort_unstable();
    let open = |x: i32, z: i32| -> bool {
        [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .into_iter()
            .any(|(dx, dz)| match (x.checked_add(dx), z.checked_add(dz)) {
                (Some(nx), Some(nz)) => !columns.contains_key(&column_origin(nx, nz)),
                _ => true,
            })
    };
    let mut cells = Vec::new();
    for [ox, oz] in origins {
        for lx in 0..COLUMN_EDGE {
            for lz in 0..COLUMN_EDGE {
                let (x, z) = (ox + lx, oz + lz);
                if open(x, z) {
                    cells.push((x, z));
                }
            }
        }
    }
    cells.sort_unstable();
    cells
}

/// A raster cell's distance when no edge cell lies within [`RAMP`].
const FAR: u8 = u8::MAX;

/// The distance to the plaza and the seam height there (module docs, the seam field), made once
/// from the plaza's edge.
#[derive(Clone)]
pub struct SeamField {
    /// The edge cells, by x then z.
    edges: Vec<EdgeCell>,
    /// The raster's minimum corner, block coordinates.
    corner: [i64; 2],
    /// The raster's width (x) and depth (z) in blocks.
    size: [usize; 2],
    /// Per raster cell, z major: the Chebyshev distance to the nearest edge cell, [`FAR`] past
    /// [`RAMP`].
    distance: Vec<u8>,
    /// Per raster cell: the index of that edge cell in `edges`.
    nearest: Vec<u32>,
    digest: u64,
}

impl fmt::Debug for SeamField {
    // Counts and sizes only.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SeamField")
            .field("edges", &self.edges.len())
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl SeamField {
    /// The seam field of the plaza `columns`, whose cells `cells` reads, with `ground` as `H0`:
    /// its edge cells with their grounds, given, and their seam heights, then the raster.
    fn new(
        columns: &HashMap<[i32; 2], Arc<ColumnData>>,
        mut edges: Vec<EdgeCell>,
        ground: i32,
    ) -> Self {
        let clamped: HashMap<(i32, i32), i64> = edges
            .iter()
            .map(|edge| {
                let g = edge.ground.map_or(ground, |y| {
                    y.clamp(ground - SEAM_RANGE, ground + SEAM_RANGE)
                });
                ((edge.x, edge.z), i64::from(g))
            })
            .collect();
        for edge in &mut edges {
            let (mut sum, mut count) = (0i64, 0i64);
            for dx in -SEAM_SMOOTHING..=SEAM_SMOOTHING {
                for dz in -SEAM_SMOOTHING..=SEAM_SMOOTHING {
                    let near = (edge.x.wrapping_add(dx), edge.z.wrapping_add(dz));
                    if let Some(g) = clamped.get(&near) {
                        sum += g;
                        count += 1;
                    }
                }
            }
            // Never 0: the edge cell counts itself.
            edge.seam = sum as f64 / count.max(1) as f64;
        }
        let ramp = i64::from(RAMP);
        let edge = i64::from(COLUMN_EDGE);
        let xs = columns.keys().map(|o| i64::from(o[0]));
        let zs = columns.keys().map(|o| i64::from(o[1]));
        let (min_x, max_x) = (xs.clone().min().unwrap_or(0), xs.max().unwrap_or(0) + edge);
        let (min_z, max_z) = (zs.clone().min().unwrap_or(0), zs.max().unwrap_or(0) + edge);
        let corner = [min_x - ramp, min_z - ramp];
        let size = [
            usize::try_from(max_x + ramp - corner[0]).unwrap_or(0),
            usize::try_from(max_z + ramp - corner[1]).unwrap_or(0),
        ];
        let mut field = Self {
            edges,
            corner,
            size,
            distance: vec![FAR; size[0] * size[1]],
            nearest: vec![u32::MAX; size[0] * size[1]],
            digest: FNV_START,
        };
        field.spread();
        field.digest = field.digest();
        field
    }

    /// The raster cell of the block column `(x, z)`, if the raster holds it.
    fn index(&self, x: i64, z: i64) -> Option<usize> {
        let (rx, rz) = (x - self.corner[0], z - self.corner[1]);
        let (rx, rz) = (usize::try_from(rx).ok()?, usize::try_from(rz).ok()?);
        (rx < self.size[0] && rz < self.size[1]).then(|| rz * self.size[0] + rx)
    }

    /// The breadth-first spread from every edge cell (module docs, step 4), layer by layer, so
    /// that a cell takes the lowest edge cell of those at its distance whatever the order.
    fn spread(&mut self) {
        let mut frontier: Vec<usize> = Vec::with_capacity(self.edges.len());
        for (i, edge) in self.edges.iter().enumerate() {
            if let Some(at) = self.index(i64::from(edge.x), i64::from(edge.z)) {
                self.distance[at] = 0;
                self.nearest[at] = u32::try_from(i).unwrap_or(u32::MAX);
                frontier.push(at);
            }
        }
        let [width, depth] = self.size;
        for d in 1..=RAMP {
            let d = u8::try_from(d).unwrap_or(FAR - 1);
            let mut next = Vec::new();
            for &at in &frontier {
                let (cx, cz) = (at % width, at / width);
                for dz in [usize::MAX, 0, 1] {
                    for dx in [usize::MAX, 0, 1] {
                        if (dx, dz) == (0, 0) {
                            continue;
                        }
                        let (nx, nz) = (cx.wrapping_add(dx), cz.wrapping_add(dz));
                        if nx >= width || nz >= depth {
                            continue;
                        }
                        let n = nz * width + nx;
                        if self.distance[n] == FAR {
                            self.distance[n] = d;
                            self.nearest[n] = self.nearest[at];
                            next.push(n);
                        } else if self.distance[n] == d && self.nearest[at] < self.nearest[n] {
                            self.nearest[n] = self.nearest[at];
                        }
                    }
                }
            }
            frontier = next;
        }
    }

    /// FNV-1a over the raster's place and every edge cell, ground and seam height.
    fn digest(&self) -> u64 {
        let mut digest = FNV_START;
        for value in self.corner {
            fnv(&mut digest, &value.to_le_bytes());
        }
        for value in self.size {
            fnv(&mut digest, &(value as u64).to_le_bytes());
        }
        for edge in &self.edges {
            fnv(&mut digest, &edge.x.to_le_bytes());
            fnv(&mut digest, &edge.z.to_le_bytes());
            fnv(&mut digest, &edge.ground.unwrap_or(-1).to_le_bytes());
            fnv(&mut digest, &edge.seam.to_bits().to_le_bytes());
        }
        digest
    }

    /// The distance `d` from the block column `(x, z)` to the nearest edge cell and that cell's
    /// seam height `Hs`; `None` past [`RAMP`] and outside the raster, where `s` is 1.
    pub fn at(&self, x: i32, z: i32) -> Option<(i32, f64)> {
        let at = self.index(i64::from(x), i64::from(z))?;
        let distance = *self.distance.get(at)?;
        if distance == FAR {
            return None;
        }
        let edge = self.edges.get(usize::try_from(self.nearest[at]).ok()?)?;
        Some((i32::from(distance), edge.seam))
    }

    /// The edge cells, by x then z.
    pub fn edges(&self) -> &[EdgeCell] {
        &self.edges
    }
}

/// Counts of the cells one recipe slot is taken over.
#[derive(Default)]
struct Tally(BTreeMap<(u16, u32, u16), usize>);

impl Tally {
    fn add(&mut self, cell: Cell) {
        *self
            .0
            .entry((cell.kind, cell.data, cell.light))
            .or_default() += 1;
    }

    /// The most common cell, the smallest (kind, data, light) on a tie.
    fn mode(&self) -> Option<Cell> {
        let mut best: Option<((u16, u32, u16), usize)> = None;
        for (&key, &count) in &self.0 {
            if best.is_none_or(|(_, most)| count > most) {
                best = Some((key, count));
            }
        }
        best.map(|((kind, data, light), _)| Cell { kind, data, light })
    }
}

/// Grass, the default ground: kind 2, value 0 (the highlands variant, docs/worldgen.md section 2).
const GRASS: Cell = Cell {
    kind: 2,
    data: 0,
    light: SOLID_LIGHT,
};

/// Dirt, value 0.
const DIRT: Cell = Cell {
    kind: 1,
    data: 0,
    light: SOLID_LIGHT,
};

/// Stone, value 0.
const STONE: Cell = Cell {
    kind: 3,
    data: 0,
    light: SOLID_LIGHT,
};

/// The layers of the generated ground (module docs, the layers), copied from the plaza's edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recipe {
    /// The cells at depth 0 (the ground) to 8 below the ground.
    pub depths: [Cell; DEPTH_CELLS],
    /// The deep cell, below the depth cells.
    pub deep: Cell,
    /// The cells at `y` 0 to 3, which hold where they differ from the deep cell.
    pub bottom: [Cell; BOTTOM_CELLS],
    /// The air above the ground.
    pub air: Cell,
    /// The edge cells with ground it was taken over; 0 for [`Recipe::DEFAULT`].
    pub sources: usize,
}

impl Recipe {
    /// The layers without edge ground (synthetic tests): grass, three dirt, stone, all of value 0
    /// (the highlands variants), and air with sky light 15 (docs/worldgen.md section 2).
    pub const DEFAULT: Self = Self {
        depths: [GRASS, DIRT, DIRT, DIRT, STONE, STONE, STONE, STONE, STONE],
        deep: STONE,
        bottom: [STONE; BOTTOM_CELLS],
        air: Cell {
            kind: 0,
            data: 0,
            light: SKY_LIGHT,
        },
        sources: 0,
    };

    /// The recipe of the edge cells `edges` of the plaza whose cells `cells` reads (module docs):
    /// each slot the most common of its cells, [`Recipe::DEFAULT`]'s where the edge has none (a
    /// bottom cell then is the deep one).
    fn from_edge(cells: &PlazaCells<'_>, edges: &[EdgeCell]) -> Self {
        let mut depths: [Tally; DEPTH_CELLS] = Default::default();
        let mut bottom: [Tally; BOTTOM_CELLS] = Default::default();
        let (mut deep, mut air) = (Tally::default(), Tally::default());
        let mut sources = 0;
        for edge in edges {
            let Some(ground) = edge.ground else {
                continue;
            };
            sources += 1;
            let solid = |y: i32| {
                cells
                    .cell(edge.x, y, edge.z)
                    .filter(|cell| cell.is_solid() && !is_protected_cell(*cell))
                    .map(solid_cell)
            };
            for (k, tally) in (0i32..).zip(depths.iter_mut()) {
                if let Some(cell) = solid(ground - k) {
                    tally.add(cell);
                }
            }
            for k in DEEP_DEPTHS {
                if let Some(cell) = solid(ground - k) {
                    deep.add(cell);
                }
            }
            for (y, tally) in (0i32..).zip(bottom.iter_mut()) {
                if let Some(cell) = solid(y) {
                    tally.add(cell);
                }
            }
            for up in AIR_HEIGHTS {
                if let Some(cell) = cells
                    .cell(edge.x, ground + up, edge.z)
                    .filter(|cell| cell.kind == 0)
                {
                    air.add(air_cell(cell));
                }
            }
        }
        let default = Self::DEFAULT;
        let deep = deep.mode().unwrap_or(default.deep);
        Self {
            depths: std::array::from_fn(|k| depths[k].mode().unwrap_or(default.depths[k])),
            deep,
            bottom: std::array::from_fn(|y| bottom[y].mode().unwrap_or(deep)),
            air: air.mode().unwrap_or(default.air),
            sources,
        }
    }

    /// The first depth from 1 whose cell is the deep one: the depth cells above it hold, the deep
    /// cell from it down; [`DEPTH_CELLS`] when none is.
    fn stop(&self) -> usize {
        (1..DEPTH_CELLS)
            .find(|&k| self.depths[k] == self.deep)
            .unwrap_or(DEPTH_CELLS)
    }

    /// How many of the bottom layers hold: up to the highest `y` from 0 to 3 whose cell differs
    /// from the deep one.
    fn bottom_layers(&self) -> i32 {
        (0i32..)
            .zip(self.bottom)
            .filter(|&(_, cell)| cell != self.deep)
            .map(|(y, _)| y + 1)
            .max()
            .unwrap_or(0)
    }

    /// The lowest ground: the bottom layers and [`BOTTOM_MARGIN`] above them.
    pub fn lowest(&self) -> i32 {
        self.bottom_layers() + BOTTOM_MARGIN
    }

    /// The cell at height `y` of a cell column whose ground is at `height` (module docs).
    pub fn cell(&self, height: i32, y: i32) -> Cell {
        if y > height || y < 0 {
            return self.air;
        }
        if let Some(&cell) = usize::try_from(y).ok().and_then(|y| self.bottom.get(y))
            && cell != self.deep
        {
            return cell;
        }
        match usize::try_from(height - y) {
            Ok(k) if k < self.stop() => self.depths[k],
            _ => self.deep,
        }
    }

    /// [`Recipe::cell`] with the soil tree's depth `soil` (the surface and the soil together,
    /// [`SoilRule::Tree`]): the surface cell at the ground, the first soil cell under it down to
    /// `soil`, the deep cell from there.
    pub fn cell_with_soil(&self, height: i32, y: i32, soil: i32) -> Cell {
        if y > height || y < 0 {
            return self.air;
        }
        if let Some(&cell) = usize::try_from(y).ok().and_then(|y| self.bottom.get(y))
            && cell != self.deep
        {
            return cell;
        }
        match height - y {
            0 => self.depths[0],
            k if k < soil => self.depths[1],
            _ => self.deep,
        }
    }

    /// FNV-1a over every cell, in slot order.
    fn digest(&self) -> u64 {
        let mut digest = FNV_START;
        let cells = self
            .depths
            .iter()
            .chain([&self.deep])
            .chain(&self.bottom)
            .chain([&self.air]);
        for cell in cells {
            fnv(&mut digest, &cell.kind.to_le_bytes());
            fnv(&mut digest, &cell.data.to_le_bytes());
            fnv(&mut digest, &cell.light.to_le_bytes());
        }
        digest
    }
}

/// The generated ground behind a plaza (module docs): a pure function of its settings, the plaza
/// and the position.
#[derive(Clone)]
pub struct Generator {
    settings: GenSettings,
    recipe: Recipe,
    /// `H0`.
    ground: i32,
    /// Whether `H0` is the edge's median, not the fallback.
    ground_from_edge: bool,
    /// The lowest ground ([`Recipe::lowest`]).
    lowest: i32,
    seam: SeamField,
    template: ShellTemplate,
    tint: TintField,
    /// The row of data/hub_ground.yaml its plaza's ground cell picks.
    row: &'static HubGround,
    /// The plaza's map columns.
    plaza: Arc<BTreeSet<[i32; 2]>>,
    /// Its empty cornerstone lots, by origin ([`crate::hub_ground::lots`]).
    lots: Arc<BTreeMap<[i32; 2], HubLot>>,
    /// Its decorations, when the install's blueprints were given ([`Generator::with_decorations`]).
    growth: Option<Arc<HubGrowth>>,
    /// The decorations of the grid squares read lately.
    placed: Arc<Mutex<PlacedMemo>>,
    /// The highest solid cell of the map columns read lately ([`Generator::column_top`]): a body
    /// in the air over the generated ground reads it at every cell.
    tops: Arc<Mutex<HashMap<[i32; 2], i32>>>,
}

/// Adds the cells of `column` over `floor` within the column's height to `cells`, but where it
/// holds one at that `y`: the first decoration's where two meet.
fn add_cells(cells: &mut Vec<(i32, Cell)>, column: impl Iterator<Item = (i32, Cell)>, floor: i32) {
    for (y, cell) in column {
        if y > floor && y < COLUMN_HEIGHT && cells.iter().all(|&(at, _)| at != y) {
            cells.push((y, cell));
        }
    }
}

/// The decorations of grid squares a generator read, by square.
type PlacedMemo = HashMap<(i32, i32), Arc<[HubPlaced]>>;

/// The map columns whose highest ground a generator keeps before it starts anew (ours).
const TOPS_MEMO: usize = 4_096;

impl fmt::Debug for Generator {
    // Counts and heights only.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Generator")
            .field("seed", &self.settings.seed)
            .field("ground", &self.ground)
            .field("ground_from_edge", &self.ground_from_edge)
            .field("recipe_sources", &self.recipe.sources)
            .field("row", &self.row.name)
            .field("lots", &self.lots.len())
            .field("seam", &self.seam)
            .finish_non_exhaustive()
    }
}

impl Generator {
    /// The generator behind the plaza `columns` (module docs), with `fallback` as `H0` when fewer
    /// than [`MIN_EDGE_GROUND`] edge cells have ground (trvd: the flat column's top), the lowest
    /// ground without one. The shells' fixed parts come from the plaza's columns, the one with the
    /// most edge ground first ([`ShellTemplate::from_shells`], no records first). Its row is the
    /// one of the recipe's ground cell ([`HubGround::of`]); it grows no decorations until
    /// [`Generator::with_decorations`].
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] without columns.
    pub fn new(
        settings: GenSettings,
        columns: &HashMap<[i32; 2], Arc<ColumnData>>,
        fallback: Option<i32>,
    ) -> Result<Self, WorldError> {
        if columns.is_empty() {
            return Err(WorldError::InvalidContent(
                "a generator needs a plaza of at least one map column".to_owned(),
            ));
        }
        let cells = PlazaCells { columns };
        let edges: Vec<EdgeCell> = edge_cells(columns)
            .into_iter()
            .map(|(x, z)| EdgeCell {
                x,
                z,
                ground: cells.ground(x, z),
                seam: 0.0,
            })
            .collect();
        let recipe = Recipe::from_edge(&cells, &edges);
        let row = if recipe.sources == 0 {
            HubGround::default_row()
        } else {
            HubGround::of(recipe.depths[0])
        };
        let lowest = recipe.lowest();
        let mut grounds: Vec<i32> = edges.iter().filter_map(|edge| edge.ground).collect();
        grounds.sort_unstable();
        let ground_from_edge = grounds.len() >= MIN_EDGE_GROUND;
        let ground = if ground_from_edge {
            grounds[(grounds.len() - 1) / 2]
        } else {
            fallback.unwrap_or(lowest)
        }
        .clamp(lowest, MAX_GROUND);
        // The fixed parts: the plaza columns with the most edge ground first.
        let mut ground_cells: BTreeMap<[i32; 2], usize> =
            columns.keys().map(|&origin| (origin, 0)).collect();
        for edge in edges.iter().filter(|edge| edge.ground.is_some()) {
            if let Some(count) = ground_cells.get_mut(&column_origin(edge.x, edge.z)) {
                *count += 1;
            }
        }
        let mut order: Vec<([i32; 2], usize)> = ground_cells.into_iter().collect();
        order.sort_by_key(|&(origin, count)| (Reverse(count), origin));
        let shells: Vec<&KiwiShell> = order
            .iter()
            .filter_map(|(origin, _)| columns.get(origin).map(|column| column.shell()))
            .collect();
        let template = ShellTemplate::from_shells(&shells);
        let seam = SeamField::new(columns, edges, ground);
        let mut tint = TintField::from_columns(columns);
        if let Some(rule) = &row.tint {
            tint.noise = Some(TintNoise::new(rule, settings.seed));
        }
        let plaza: BTreeSet<[i32; 2]> = columns.keys().copied().collect();
        let mut generator = Self {
            settings,
            recipe,
            ground,
            ground_from_edge,
            lowest,
            seam,
            template,
            tint,
            row,
            plaza: Arc::new(plaza),
            lots: Arc::default(),
            growth: None,
            placed: Arc::default(),
            tops: Arc::default(),
        };
        let lots = lots(row, settings.seed, &generator.plaza, |x, z| {
            generator.height(x, z)
        });
        generator.lots = Arc::new(lots);
        Ok(generator)
    }

    /// The generator growing its row's decorations of `decorations`, the install's blueprints
    /// ([`Decorations::load`]); as before when its row names none or none is found.
    #[must_use]
    pub fn with_decorations(mut self, decorations: &Decorations) -> Self {
        self.growth = HubGrowth::new(self.row, decorations).map(Arc::new);
        self.placed = Arc::default();
        self.tops = Arc::default();
        self
    }

    /// The ground's height at the block column `(x, z)` (module docs, the height), lots and
    /// decorations aside.
    pub fn height(&self, x: i32, z: i32) -> i32 {
        let relief = &self.row.relief;
        let target = f64::from(self.ground + relief.rise)
            + relief.amplitude * noise(self.settings.seed, x, z, relief);
        let blended = match self.seam.at(x, z) {
            Some((d, seam)) if d < relief.ramp => {
                let s = smoothstep(f64::from(d) / f64::from(relief.ramp));
                seam + s * (target - seam)
            }
            _ => target,
        };
        // Within the column's height after the clamp, so the conversion is exact.
        (blended.round() as i32).clamp(self.lowest, MAX_GROUND)
    }

    /// The lot whose map column holds the block column `(x, z)`.
    fn lot_of(&self, x: i32, z: i32) -> Option<HubLot> {
        self.lots.get(&column_origin(x, z)).copied()
    }

    /// The top of the ground at the block column `(x, z)`: a lot's base's, else the height.
    fn ground_top(&self, x: i32, z: i32) -> i32 {
        self.lot_of(x, z)
            .map_or_else(|| self.height(x, z), |lot| lot.top)
    }

    /// The ground's cell at `y` of the block column `(x, z)` of height `height`, at or under its
    /// top: a lot's base, the air over it, else the recipe's by the row's soil.
    fn ground_cell(&self, x: i32, y: i32, z: i32, height: i32) -> Cell {
        if let Some(lot) = self.lot_of(x, z) {
            if let Some(base) = lot.base(y) {
                return base;
            }
            if y > lot.top {
                return self.recipe.air;
            }
        }
        match self.row.soil {
            SoilRule::Edge => self.recipe.cell(height, y),
            SoilRule::Tree => {
                // 4 to 12: the conversion is exact.
                let soil = crate::adventure::soil_tree(x, z).floor() as i32;
                self.recipe.cell_with_soil(height, y, soil)
            }
        }
    }

    /// The decorations of the grid square `(gx, gz)`, kept for the next reads: each stands on
    /// generated ground, its footprint's map columns clear of the plaza, its origin and base out
    /// of the lots, which it may reach over (OBSERVED: 37 of the 2026-12-05 hub's 73 lots hold
    /// ice over their base) ([`HubGrowth::square`]).
    fn placed(&self, gx: i32, gz: i32) -> Arc<[HubPlaced]> {
        let Some(growth) = &self.growth else {
            return Arc::from(Vec::new());
        };
        let memo = || self.placed.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(placed) = memo().get(&(gx, gz)) {
            return Arc::clone(placed);
        }
        let stand = |x: i32, z: i32, chosen: &crate::adventure::decorations::Decoration, turns| {
            let ([x0, z0], [x1, z1]) = crate::hub_ground::footprint([x, z], chosen, turns);
            let edge = COLUMN_EDGE;
            let meets_plaza = (x0.div_euclid(edge)..=x1.div_euclid(edge)).any(|cx| {
                (z0.div_euclid(edge)..=z1.div_euclid(edge))
                    .any(|cz| self.plaza.contains(&[cx * edge, cz * edge]))
            });
            let in_lot = |&(bx, bz): &(i32, i32)| {
                let (ox, oz) = crate::hub_ground::turned(bx, bz, turns);
                self.lot_of(x + ox, z + oz).is_some()
            };
            if meets_plaza || self.lot_of(x, z).is_some() || chosen.base().iter().any(in_lot) {
                return None;
            }
            HubGrowth::origin_y(x, z, chosen, turns, |px, pz| self.height(px, pz))
        };
        let placed: Arc<[HubPlaced]> = growth.square(self.settings.seed, gx, gz, stand).into();
        let mut kept = memo();
        if kept.len() >= TOPS_MEMO {
            kept.clear();
        }
        kept.insert((gx, gz), Arc::clone(&placed));
        placed
    }

    /// Visits the decorations whose footprints may reach the box from `low` to `high` (block
    /// columns, both inclusive), in grid order.
    fn visit_placed(&self, low: [i32; 2], high: [i32; 2], mut visit: impl FnMut(&HubPlaced)) {
        let Some(growth) = &self.growth else {
            return;
        };
        let reach = growth.reach;
        let square = |v: i32| v.div_euclid(GROWTH_GRID);
        for gx in square(low[0].saturating_sub(reach))..=square(high[0].saturating_add(reach)) {
            for gz in square(low[1].saturating_sub(reach))..=square(high[1].saturating_add(reach)) {
                for placed in self.placed(gx, gz).iter() {
                    let ([x0, z0], [x1, z1]) = placed.bounds();
                    if x1 >= low[0] && x0 <= high[0] && z1 >= low[1] && z0 <= high[1] {
                        visit(placed);
                    }
                }
            }
        }
    }

    /// The decorations' cells of the block column `(x, z)`, by `y`, the first decoration's where
    /// two meet; over its base in a lot.
    fn decoration_cells(&self, x: i32, z: i32) -> Vec<(i32, Cell)> {
        let floor = self.lot_of(x, z).map_or(-1, |lot| lot.top);
        let mut cells: Vec<(i32, Cell)> = Vec::new();
        self.visit_placed([x, z], [x, z], |placed| {
            add_cells(&mut cells, placed.column(x, z), floor);
        });
        cells
    }

    /// The generated cell at the world position `(x, y, z)` (0 to 255), as the column there holds
    /// it ([`Generator::column`]): a decoration's, which the official stamper writes into the
    /// ground too (OBSERVED: the 2026-12-05 hub's ice spikes stand whole, 131 of 154 of the
    /// 243-cell one, on ground that rises a block within their footprints); else the ground's at
    /// and below its top (a lot's base, the recipe's by the row's soil), the recipe's air in a
    /// chunk with a block and [`crate::AIR_CELL`] in a chunk without one, which has no cells
    /// ([`ColumnData::generated`]).
    pub fn cell(&self, x: i32, y: i32, z: i32) -> Cell {
        if let Some(&(_, cell)) = (self.decoration_cells(x, z).iter()).find(|&&(at, _)| at == y) {
            return cell;
        }
        let height = self.height(x, z);
        let top = self.lot_of(x, z).map_or(height, |lot| lot.top);
        if y <= top {
            return self.ground_cell(x, y, z, height);
        }
        let bottom = y.div_euclid(COLUMN_EDGE) * COLUMN_EDGE;
        if y.div_euclid(COLUMN_EDGE) == top.div_euclid(COLUMN_EDGE)
            || self.column_top(column_origin(x, z)) >= bottom
        {
            self.recipe.air
        } else {
            AIR_CELL
        }
    }

    /// Whether the cell `(x, y, z)` holds a block: a decoration's that does, else the ground's
    /// at and under its top.
    pub fn is_solid(&self, x: i32, y: i32, z: i32) -> bool {
        match (self.decoration_cells(x, z).iter()).find(|&&(at, _)| at == y) {
            Some((_, cell)) => cell.is_solid(),
            None => y <= self.ground_top(x, z),
        }
    }

    /// The highest cell holding a block in the block column `(x, z)` ([`Generator::is_solid`]).
    pub fn top_solid(&self, x: i32, z: i32) -> i32 {
        let top = self.ground_top(x, z);
        let cells = self.decoration_cells(x, z);
        let solid = |y: i32| match cells.iter().find(|&&(at, _)| at == y) {
            Some((_, cell)) => cell.is_solid(),
            None => y <= top,
        };
        let high = (cells.iter())
            .filter(|(_, cell)| cell.is_solid())
            .map(|&(y, _)| y)
            .fold(top, i32::max);
        (0..=high).rev().find(|&y| solid(y)).unwrap_or(top)
    }

    /// The highest solid cell of the column at `origin`, kept for the next reads: its ground's,
    /// its lots' and its decorations'.
    fn column_top(&self, origin: [i32; 2]) -> i32 {
        let tops = || self.tops.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(&top) = tops().get(&origin) {
            return top;
        }
        let mut top = (0..COLUMN_EDGE)
            .flat_map(|dx| (0..COLUMN_EDGE).map(move |dz| (dx, dz)))
            .map(|(dx, dz)| {
                self.ground_top(origin[0].saturating_add(dx), origin[1].saturating_add(dz))
            })
            .max()
            .unwrap_or(self.lowest);
        let last = COLUMN_EDGE - 1;
        self.visit_placed(origin, [origin[0] + last, origin[1] + last], |placed| {
            top = top.max(placed.top().min(COLUMN_HEIGHT - 1));
        });
        let mut kept = tops();
        if kept.len() >= TOPS_MEMO {
            kept.clear();
        }
        kept.insert(origin, top);
        top
    }

    /// The generated column at `origin` (a multiple of 16 on both axes): its 16 × 16 heights,
    /// lots and decorations, then [`ColumnData::generated`] with their cells and the template's
    /// fixed parts.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] when `origin` is not a multiple of 16, or the template has
    /// no fixed part of the sort a chunk needs.
    pub fn column(&self, origin: [i32; 2]) -> Result<ColumnData, WorldError> {
        let edge = COLUMN_EDGE as usize;
        let mut heights = [[0i32; COLUMN_EDGE as usize]; COLUMN_EDGE as usize];
        let mut tops = heights;
        let mut decorated: Vec<Vec<(i32, Cell)>> = vec![Vec::new(); edge * edge];
        for (dx, (row, top_row)) in (0..COLUMN_EDGE).zip(heights.iter_mut().zip(tops.iter_mut())) {
            for (dz, (height, top)) in (0..COLUMN_EDGE).zip(row.iter_mut().zip(top_row.iter_mut()))
            {
                let (x, z) = (origin[0].saturating_add(dx), origin[1].saturating_add(dz));
                *height = self.height(x, z);
                *top = self.lot_of(x, z).map_or(*height, |lot| lot.top);
            }
        }
        if self.growth.is_some() {
            let last = COLUMN_EDGE - 1;
            self.visit_placed(origin, [origin[0] + last, origin[1] + last], |placed| {
                for (i, cells) in decorated.iter_mut().enumerate() {
                    // Within the column: the conversions are exact.
                    let (dx, dz) = ((i / edge) as i32, (i % edge) as i32);
                    let (x, z) = (origin[0] + dx, origin[1] + dz);
                    let floor = self.lot_of(x, z).map_or(-1, |lot| lot.top);
                    add_cells(cells, placed.column(x, z), floor);
                }
            });
        }
        ColumnData::generated(origin, &self.template, Some(&self.tint), |x, y, z| {
            let y = i32::try_from(y).unwrap_or(i32::MAX);
            let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
            if let Some(&(_, cell)) = decorated[x * edge + z].iter().find(|&&(at, _)| at == y) {
                return cell;
            }
            if y <= tops[x][z] {
                return self.ground_cell(wx, y, wz, heights[x][z]);
            }
            self.recipe.air
        })
    }

    /// The plots of its lots, by their columns' origins: each on its base's top.
    pub fn plots(&self) -> Vec<PlotSpec> {
        (self.lots.iter())
            .map(|(&origin, lot)| PlotSpec {
                origin,
                floor: lot.top + 1,
                facing: lot.facing,
            })
            .collect()
    }

    /// The generator's part of the terrain's profile id: its version, seed, `H0`, its row and
    /// digests of its row, its recipe and its seam field; `decor` when it grows decorations.
    pub fn profile(&self) -> String {
        format!(
            "gen/{GEN_VERSION} seed={} h0={} row={}:{:016x} recipe={:016x} seam={:016x}{}",
            self.settings.seed,
            self.ground,
            self.row.name,
            self.row.digest(),
            self.recipe.digest(),
            self.seam.digest,
            if self.growth.is_some() { " decor" } else { "" }
        )
    }

    /// Its settings.
    pub fn settings(&self) -> GenSettings {
        self.settings
    }

    /// `H0`, the ground's base height.
    pub fn ground(&self) -> i32 {
        self.ground
    }

    /// Whether `H0` is the median of the edge's ground, not the fallback.
    pub fn ground_from_edge(&self) -> bool {
        self.ground_from_edge
    }

    /// The lowest ground it makes.
    pub fn lowest(&self) -> i32 {
        self.lowest
    }

    /// Its layers.
    pub fn recipe(&self) -> &Recipe {
        &self.recipe
    }

    /// Its row of data/hub_ground.yaml.
    pub fn row(&self) -> &'static HubGround {
        self.row
    }

    /// How many blueprints of its row's decorations it grows; 0 without them.
    pub fn decorations_found(&self) -> usize {
        self.growth.as_ref().map_or(0, |growth| growth.found())
    }

    /// Its seam field.
    pub fn seam(&self) -> &SeamField {
        &self.seam
    }

    /// The fixed parts of its columns' chunks.
    pub fn template(&self) -> &ShellTemplate {
        &self.template
    }

    /// The tint of its columns' chunks ([`TintField`]).
    pub fn tint(&self) -> &TintField {
        &self.tint
    }
}

/// The two tint fields of the generated ground's chunks (module docs, the tint), in corner steps:
/// the corner bits `(bx, by, bz)` of the chunk `k` of the column at `(ox, oz)` lie at
/// `(ox / 16 + bx, k + by, oz / 16 + bz)`.
#[derive(Clone)]
pub struct TintField {
    /// Per corner height, 0 to 16: the plaza's corners by `(x, z)`, each with the two values.
    known: Vec<BTreeMap<(i64, i64), [f32; 2]>>,
    /// The row's noise the corners away from the plaza take ([`crate::hub_ground`]).
    noise: Option<TintNoise>,
    /// A world's tint per ground family, which every corner takes where given.
    families: Option<Arc<FamilyTint>>,
}

impl fmt::Debug for TintField {
    // Counts only: the values come from a capture.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TintField")
            .field(
                "known",
                &self.known.iter().map(BTreeMap::len).sum::<usize>(),
            )
            .field("noise", &self.noise.is_some())
            .field("families", &self.families.is_some())
            .finish()
    }
}

impl TintField {
    /// The field of the plaza `columns`: the values of every corner of their chunks, a corner two
    /// columns disagree on taking the later column's by origin.
    pub fn from_columns(columns: &HashMap<[i32; 2], Arc<ColumnData>>) -> Self {
        let chunks = usize::try_from(COLUMN_HEIGHT / COLUMN_EDGE).unwrap_or(16);
        let mut known = vec![BTreeMap::new(); chunks + 1];
        let mut origins: Vec<&[i32; 2]> = columns.keys().collect();
        origins.sort_unstable();
        for origin in origins {
            let (cx, cz) = Self::corner_of(*origin);
            for k in 0..chunks {
                let Some(floats) = columns[origin].chunk_floats(k) else {
                    continue;
                };
                for corner in 0..8 {
                    let (bx, by, bz) = Self::bits(corner);
                    if let Some(layer) = known.get_mut(k + by) {
                        layer.insert((cx + bx, cz + bz), [floats[corner], floats[8 + corner]]);
                    }
                }
            }
        }
        Self {
            known,
            noise: None,
            families: None,
        }
    }

    /// A field of 0.5 at every corner, both values: the tint of generated ground without a plaza
    /// (ours), the same at every chunk so that no seam shows.
    pub fn flat() -> Self {
        Self::from_columns(&HashMap::new())
    }

    /// The tint of a world laid out by `layout` whose file has the table `table`: each corner its
    /// ground family's ([`FamilyTable`]), `alternates` its zones' f21 and alternates' ground
    /// indices ([`ground_in`]), `grounds` each ground's path's last part; a ground no family lists
    /// keeps 0.5.
    pub(crate) fn by_family(
        table: &'static FamilyTable,
        layout: ZoneLayout,
        alternates: Vec<(i32, Range<usize>)>,
        grounds: &[Option<&str>],
    ) -> Self {
        let family_of = |name: &str| {
            (table.families.values()).position(|family| family.grounds.iter().any(|g| g == name))
        };
        let families = FamilyTint {
            table,
            layout,
            alternates,
            of_ground: grounds
                .iter()
                .map(|name| name.and_then(family_of))
                .collect(),
            mixes: Mutex::default(),
        };
        Self {
            families: Some(Arc::new(families)),
            ..Self::flat()
        }
    }

    /// The lattice corner `(x, z)` of the column at `origin`.
    fn corner_of(origin: [i32; 2]) -> (i64, i64) {
        let edge = i64::from(COLUMN_EDGE);
        (
            i64::from(origin[0]).div_euclid(edge),
            i64::from(origin[1]).div_euclid(edge),
        )
    }

    /// The corner bits `(bx, by, bz)` of corner `corner`, `4 bx + 2 by + bz`.
    fn bits(corner: usize) -> (i64, usize, i64) {
        let bit = |shift: usize| (corner >> shift) & 1;
        // Bits are 0 or 1, so the conversions are exact.
        (bit(2) as i64, bit(1), bit(0) as i64)
    }

    /// The two values at the corner `(x, y, z)`: the plaza's when it has the corner, else the
    /// mean of the plaza's at height `y` weighted by `1/d^4`, `d` the distance in corners (module
    /// docs), blended into the row's noise over its ramp from the nearest when it has one; 0.5
    /// each at a height the plaza has no corner at, or the noise. A world's with a `tint` table,
    /// its ground family's.
    pub fn at(&self, x: i64, y: usize, z: i64) -> [f32; 2] {
        if let Some(families) = &self.families {
            return families.at(x, y, z);
        }
        let noise = self.noise.map(|noise| (noise, noise.at(x, y, z)));
        let Some(layer) = self.known.get(y).filter(|layer| !layer.is_empty()) else {
            // Values in 0 to 1: the conversions keep them so.
            return noise.map_or([0.5; 2], |(_, values)| values.map(|v| v as f32));
        };
        if let Some(values) = layer.get(&(x, z)) {
            return *values;
        }
        let (mut sums, mut weights, mut nearest) = ([0f64; 2], 0f64, i64::MAX);
        for (&(kx, kz), values) in layer {
            let d2 = (x - kx).saturating_mul(x - kx) + (z - kz).saturating_mul(z - kz);
            nearest = nearest.min(d2);
            // At least 1: (x, z) is not a known corner. Exact in f64 below 2^53.
            let w = 1.0 / (d2 as f64 * d2 as f64);
            sums[0] += w * f64::from(values[0]);
            sums[1] += w * f64::from(values[1]);
            weights += w;
        }
        let mean = [sums[0] / weights, sums[1] / weights];
        let values = match noise {
            Some((noise, values)) => {
                // Exact in f64 below 2^53.
                let s = noise.share(nearest as f64);
                [0, 1].map(|i| mean[i] + s * (values[i] - mean[i]))
            }
            None => mean,
        };
        // Weighted means of values in 0 to 1: the conversions keep them so.
        values.map(|v| v as f32)
    }

    /// The sixteen floats of the fixed part of chunk `k` of the column at `origin`, in the order
    /// the client reads them (module docs): the first field at the 8 corners, then the second.
    pub fn chunk_floats(&self, origin: [i32; 2], k: usize) -> [f32; 16] {
        let (cx, cz) = Self::corner_of(origin);
        let mut floats = [0f32; 16];
        for corner in 0..8 {
            let (bx, by, bz) = Self::bits(corner);
            let [first, second] = self.at(cx + bx, k + by, cz + bz);
            floats[corner] = first;
            floats[8 + corner] = second;
        }
        floats
    }
}

/// A world file's chunk tint per ground family (`tint`; notes/water/plan.md D12): a corner's two
/// fields, each `lo + (hi − lo)·u` with `u = clamp01((S + 1)/2)` of the exe's 3D simplex node at
/// one octave ([`Simplex::eval3`]) of `(c + offset)·(1/scale)` per axis, `f32` at each step as
/// the client's default `Biome` computes it (FACT, worldgen-probe/exe-noise.md section 5.2).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FamilyTable {
    /// The noises by name: per field, A and B, each axis' offset and scale.
    noises: BTreeMap<String, FamilyNoise>,
    /// The families by name.
    families: BTreeMap<String, FamilyRow>,
    /// Within half this of another family's warped cell, a corner is `w` of its own family's
    /// values and `1 − w` of the other's, `w = clamp01(0.5 + s/blend)`, `s` its distance to that
    /// cell.
    blend: f32,
    #[serde(default, rename = "src")]
    _src: Option<String>,
}

/// A [`FamilyTable`] noise: per field, each axis' `[offset, scale]`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FamilyNoise {
    a: [[f32; 2]; 3],
    b: [[f32; 2]; 3],
}

/// A [`FamilyTable`] family.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FamilyRow {
    /// Its noise's name.
    noise: String,
    /// The grounds it holds, by their paths' last parts.
    grounds: Vec<String>,
    /// `[y, A lo, A hi, B lo, B hi]`, each from its corner `y` up to the next's.
    rows: Vec<[f32; 5]>,
}

impl FamilyTable {
    /// Whether it reads: each family's noise named, its rows from `y` 0 up; the blend above 0.
    ///
    /// # Errors
    ///
    /// What does not.
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.blend.is_nan() || self.blend <= 0.0 {
            return Err("tint: blend not above 0".to_owned());
        }
        for (name, family) in &self.families {
            if !self.noises.contains_key(&family.noise) {
                return Err(format!("tint: {name}: no noise {}", family.noise));
            }
            let ys: Vec<f32> = family.rows.iter().map(|row| row[0]).collect();
            if ys.first() != Some(&0.0) || ys.windows(2).any(|w| w[0] >= w[1]) {
                return Err(format!("tint: {name}: rows not from y 0 up"));
            }
        }
        Ok(())
    }

    /// The weight of a corner's own family at `s` blocks from another family's warped cell.
    fn weight(&self, s: f64) -> f32 {
        // Within the half width: the conversion keeps the weight's 0.5 to 1.
        clamp01(0.5 + (s / f64::from(self.blend)) as f32)
    }

    /// The two values of `family` at the corner `p` in blocks, the wire's order: B, then A.
    fn values(&self, family: usize, p: [f32; 3]) -> [f32; 2] {
        let row = self.families.values().nth(family);
        let noise = row.and_then(|row| self.noises.get(&row.noise));
        let at = row.and_then(|row| {
            (row.rows.iter().rev())
                .find(|values| values[0] <= p[1])
                .or(row.rows.first())
        });
        let (Some(noise), Some(at)) = (noise, at) else {
            return [0.5; 2];
        };
        let unit = |axes: &[[f32; 2]; 3]| {
            let [x, y, z] = [0, 1, 2].map(|i| (p[i] + axes[i][0]) * (1.0 / axes[i][1]));
            clamp01((Simplex::default().eval3(x, y, z) + 1.0) * 0.5)
        };
        let (a, b) = (unit(&noise.a), unit(&noise.b));
        [at[3] + (at[4] - at[3]) * b, at[1] + (at[2] - at[1]) * a]
    }
}

/// [`TintField::by_family`]'s field: the corners' families as the client lays out the world.
struct FamilyTint {
    table: &'static FamilyTable,
    layout: ZoneLayout,
    alternates: Vec<(i32, Range<usize>)>,
    /// Per ground index, its family's index in the table.
    of_ground: Vec<Option<usize>>,
    /// The mixes of the corner columns read lately, by corner `(x, z)` ([`FamilyTint::mix`]).
    mixes: Mutex<HashMap<(i64, i64), Option<Mix>>>,
}

/// How a corner column takes its families: its own, and the other within the blend and the own's
/// weight.
#[derive(Debug, Clone, Copy)]
struct Mix {
    own: usize,
    other: Option<(usize, f32)>,
}

/// The most corner columns a [`FamilyTint`] keeps before it starts anew (ours): some players'
/// draw distances.
const MIXES: usize = 16_384;

/// How far the warp moves an outline's point, in blocks, at most, with a margin (FACT: 10 along
/// x and 10 along z, `crate::zones`).
const WARP_SHIFT: f64 = 15.0;

impl FamilyTint {
    /// The corner `(x, y, z)` in corner steps (FACT, notes/water/gap-1-5.md section 2): computed
    /// from its position alone, so the slices that share it hold it bit for bit alike (OBSERVED,
    /// gap-2-7 section 2.3).
    fn at(&self, x: i64, y: usize, z: i64) -> [f32; 2] {
        let edge = i64::from(COLUMN_EDGE);
        // Corners lie within the world's bounds and the column's height: the conversions are
        // exact.
        let p = [
            (x * edge) as f32,
            (y as i64 * edge) as f32,
            (z * edge) as f32,
        ];
        let Some(mix) = self.mix(x, z) else {
            return [0.5; 2];
        };
        let own = self.table.values(mix.own, p);
        let Some((other, w)) = mix.other else {
            return own;
        };
        let other = self.table.values(other, p);
        [0, 1].map(|i| w * own[i] + (1.0 - w) * other[i])
    }

    /// The mix of the corner column `(x, z)`, kept for the next reads.
    fn mix(&self, x: i64, z: i64) -> Option<Mix> {
        let lock = || self.mixes.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(&mix) = lock().get(&(x, z)) {
            return mix;
        }
        let edge = i64::from(COLUMN_EDGE);
        // As in `at`.
        let mix = self.mix_anew((x * edge) as f32, (z * edge) as f32);
        let mut mixes = lock();
        if mixes.len() >= MIXES {
            mixes.clear();
        }
        mixes.insert((x, z), mix);
        mix
    }

    /// The family of the warped cell at the corner point `(px, pz)` (OBSERVED, gap-2-7 section
    /// 2.3), none where no family holds its ground; and the nearest other family's warped cell
    /// within half the blend, by the distance to its outline (INFERRED: the weight's rule).
    fn mix_anew(&self, px: f32, pz: f32) -> Option<Mix> {
        let cell = self.layout.warped_cell_at(px, pz);
        let own = self.family_of(cell)?;
        let p = [f64::from(px), f64::from(pz)];
        let half = f64::from(self.table.blend) / 2.0;
        let squared = |a: [f32; 2]| {
            let (dx, dz) = (f64::from(a[0]) - p[0], f64::from(a[1]) - p[1]);
            dx * dx + dz * dz
        };
        let mine = self.layout.site(cell);
        let mut nearest: Option<(f64, usize)> = None;
        for hex in cell.within_two().into_iter().skip(1) {
            let Some(family) = self.family_of(hex).filter(|&family| family != own) else {
                continue;
            };
            // How far the straight cell of `hex` lies at least: past its bisector with `cell`.
            let site = self.layout.site(hex);
            let (dx, dz) = (site[0] - mine[0], site[1] - mine[1]);
            let apart = f64::from(dx * dx + dz * dz).sqrt();
            if (squared(site) - squared(mine)) / (2.0 * apart) >= half + WARP_SHIFT {
                continue;
            }
            let s = self.outline_distance(hex, p);
            if s < half && nearest.is_none_or(|(least, _)| s < least) {
                nearest = Some((s, family));
            }
        }
        let other = nearest.map(|(s, family)| (family, self.table.weight(s)));
        Some(Mix { own, other })
    }

    /// The family of `hex`'s ground.
    fn family_of(&self, hex: Hex) -> Option<usize> {
        let ground = ground_in(&self.layout, &self.alternates, hex)?;
        self.of_ground.get(ground).copied().flatten()
    }

    /// The distance from `p` to `hex`'s warped outline where another cell lies across it.
    fn outline_distance(&self, hex: Hex, p: [f64; 2]) -> f64 {
        let edges = self.layout.warped_edges(hex);
        let points: Vec<([f64; 2], bool)> = (edges.iter())
            .flat_map(|(points, across)| {
                (points.iter()).map(|q| ([f64::from(q[0]), f64::from(q[1])], across.is_some()))
            })
            .collect();
        (0..points.len())
            .filter(|&at| points[at].1)
            .map(|at| to_segment(p, points[at].0, points[(at + 1) % points.len()].0))
            .fold(f64::INFINITY, f64::min)
    }
}

/// What [`crate::ColumnSet::with_plaza`] made of a world entry's and a file's captured columns,
/// by counts and heights (docs/worldgen.md sections 1 and 2; safe to log).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlazaSummary {
    /// Whether the spawn's column is protected, so that the plaza lies around it; when not, the
    /// plaza is the entry's columns (docs/worldgen.md section 1, rule 3).
    pub around_spawn: bool,
    /// Columns the entry sends.
    pub entry_columns: usize,
    /// Origins the entry sends without a column (trvd: the stubs of manifest origins no source
    /// holds), generated.
    pub entry_stubs: usize,
    /// Captured columns past the entry's (trvd: `world.map_columns`).
    pub file_columns: usize,
    /// Of those, the ones at an origin of the entry's, left out.
    pub file_at_entry: usize,
    /// Protected columns among the entry's and the file's.
    pub protected_columns: usize,
    /// Protected components (8-connected), the plaza's among them when it lies around the spawn.
    pub components: usize,
    /// Columns of the protected components away from the spawn's, generated over.
    pub away_columns: usize,
    /// The plaza's columns.
    pub plaza_columns: usize,
    /// Of those, the holes kept: origins inside the protected component it holds.
    pub holes: usize,
    /// The plaza's box in columns, x by z.
    pub box_columns: [usize; 2],
    /// The entry's columns kept in the plaza.
    pub entry_kept: usize,
    /// The entry's columns generated over.
    pub entry_generated: usize,
    /// The file's columns kept in the plaza.
    pub file_kept: usize,
    /// The file's columns not kept, left out.
    pub file_dropped: usize,
    /// Origins no captured column holds that the plaza runs into, where generated ground cuts it
    /// ([`PlazaCut::missing`]).
    pub missing: usize,
    /// The plaza's edge cells.
    pub edge_cells: usize,
    /// Of those, the ones with ground.
    pub edge_ground: usize,
    /// `H0`.
    pub ground: i32,
    /// Whether `H0` is the edge's median, not the flat column's top.
    pub ground_from_edge: bool,
    /// The lowest and highest seam height, rounded.
    pub seam: [i32; 2],
    /// The edge cells the recipe was taken over; 0 for the default.
    pub recipe_sources: usize,
    /// The plaza's columns the hub's plaza blueprint was written over
    /// ([`crate::ColumnSet::with_stamped_plaza`]); 0 for the captured plaza.
    pub stamped: usize,
    /// Of those, the ones no captured column held, made of the generated ground first.
    pub stamp_generated: usize,
    /// The row of data/hub_ground.yaml the ground follows ([`crate::hub_ground`]).
    pub row: &'static str,
    /// The empty cornerstone lots of the generated ground.
    pub lots: usize,
    /// The blueprints of the row's decorations it grows ([`Generator::with_decorations`]).
    pub decorations: usize,
}

impl fmt::Display for PlazaSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.stamped > 0 {
            write!(
                f,
                "plaza of {} columns ({} by {} columns), the plaza blueprint written over {} of \
                 them ({} made of generated ground first)",
                self.plaza_columns,
                self.box_columns[0],
                self.box_columns[1],
                self.stamped,
                self.stamp_generated
            )?;
        } else if self.around_spawn {
            write!(
                f,
                "plaza of {} columns around the spawn ({} by {} columns, {} holes kept)",
                self.plaza_columns, self.box_columns[0], self.box_columns[1], self.holes
            )?;
        } else {
            write!(
                f,
                "plaza of the entry's {} columns (the spawn's column is not protected)",
                self.plaza_columns
            )?;
        }
        write!(
            f,
            "; {} protected columns in {} components, {} columns away from the spawn's generated \
             over; entry: {} columns kept, {} generated over, {} origins without a column \
             generated; file: {} columns kept, {} left out, {} at the entry's origins; {} origins \
             next to the plaza missing from the capture; seam: {} edge cells, {} with ground, \
             heights {} to {}, H0 {} ({}); layers {}",
            self.protected_columns,
            self.components,
            self.away_columns,
            self.entry_kept,
            self.entry_generated,
            self.entry_stubs,
            self.file_kept,
            self.file_dropped,
            self.file_at_entry,
            self.missing,
            self.edge_cells,
            self.edge_ground,
            self.seam[0],
            self.seam[1],
            self.ground,
            if self.ground_from_edge {
                "the edge's median"
            } else {
                "the flat column's top"
            },
            if self.recipe_sources > 0 {
                format!("from {} edge cells", self.recipe_sources)
            } else {
                "the default".to_owned()
            }
        )?;
        write!(
            f,
            "; ground row {}: {} lots, {} decoration blueprints",
            self.row, self.lots, self.decorations
        )
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use libretrv_content::kiwi::{self, ChunkCells, KiwiChunk, KiwiColumn};

    use super::*;
    use crate::columns::{HARD_PLAZA_KIND, PROTECTED_CELL_BIT};

    /// A fixed part like the observed ones, its floats from `seed` and its cell count `cells`.
    pub(crate) fn fixed(seed: usize, cells: usize) -> [u8; kiwi::CHUNK_FIXED_LEN] {
        let mut out = kiwi::BLANK_FIXED;
        for i in 0..16 {
            let value = 0.3 + ((seed + i * 7) % 13) as f32 * 0.04;
            out[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        out[64..69].copy_from_slice(&[0x8D, 0xE0, 0xB7, 0xDD, 0x00]);
        out[70..74].copy_from_slice(&11u32.to_le_bytes());
        out[74..78].copy_from_slice(&(cells as u32).to_le_bytes());
        out
    }

    /// A synthetic captured column at `origin` whose cell at local `(x, y, z)` is `cell(x, y, z)`:
    /// a chunk without a block has no cells, as the captured chunks above the ground; fixed parts
    /// of their own per chunk, seeded with the origin, and one record in chunk 0.
    pub(crate) fn captured(
        origin: [i32; 2],
        owner: Option<u64>,
        apply_owner: bool,
        cell: impl Fn(usize, usize, usize) -> Cell,
    ) -> ColumnData {
        let seed = (origin[0].rem_euclid(97) + origin[1].rem_euclid(89)) as usize;
        let chunks = (0..kiwi::COLUMN_CHUNKS)
            .map(|k| {
                let mut cells = ChunkCells::filled(AIR_CELL);
                for y in 0..kiwi::CHUNK_EDGE {
                    for z in 0..kiwi::CHUNK_EDGE {
                        for x in 0..kiwi::CHUNK_EDGE {
                            let index = ChunkCells::index(x, y, z).unwrap();
                            cells.set(index, cell(x, k * kiwi::CHUNK_EDGE + y, z));
                        }
                    }
                }
                let tail = if k == 0 {
                    vec![0x00, 0x01, 0x36, 0x02, 0x01, 0x1E]
                } else {
                    kiwi::NO_RECORDS.to_vec()
                };
                if cells.solid_count() == 0 {
                    return KiwiChunk {
                        version: kiwi::KIWI_VERSION,
                        fixed: fixed(seed + k, 0),
                        cells: None,
                        tail,
                    };
                }
                KiwiChunk {
                    version: kiwi::KIWI_VERSION,
                    fixed: fixed(seed + k, cells.solid_count() + 3),
                    cells: Some(cells),
                    tail,
                }
            })
            .collect();
        let column = KiwiColumn {
            version: kiwi::KIWI_VERSION,
            stamp: 7,
            reserved: 0,
            anchors: vec![kiwi::Anchor {
                tag: 8,
                pos: [origin[0], 40, origin[1]],
            }],
            anchor_pad: [0; 4],
            chunks,
        };
        ColumnData::from_kiwi(origin, &column, &[], owner, apply_owner).unwrap()
    }

    /// The plaza's ground layers: bedrock at y 0, stone to 4 below the ground, dirt to 1 below,
    /// grass with rotation bits at the ground, air with light 0x3F above.
    pub(crate) fn layered(ground: usize) -> impl Fn(usize, usize, usize) -> Cell {
        move |_, y, _| {
            let (kind, data, light) = match y {
                0 => (15, 0, 0),
                y if y < ground - 3 => (3, 0x0000_0002, 0),
                y if y < ground => (1, 0x0000_0001, 0),
                y if y == ground => (2, 0x0300_0005, 0),
                _ => (0, 0, 0x3F),
            };
            Cell { kind, data, light }
        }
    }

    /// [`layered`] with a plaza floor of kind 23 and bit 30 at the ground, as the official hub's.
    pub(crate) fn plaza_floor(ground: usize) -> impl Fn(usize, usize, usize) -> Cell {
        let base = layered(ground);
        move |x, y, z| {
            if y == ground {
                Cell {
                    kind: HARD_PLAZA_KIND,
                    data: 0x6012_3456,
                    light: 0,
                }
            } else {
                base(x, y, z)
            }
        }
    }

    fn columns_of(list: Vec<ColumnData>) -> HashMap<[i32; 2], Arc<ColumnData>> {
        list.into_iter()
            .map(|column| (column.origin(), Arc::new(column)))
            .collect()
    }

    #[test]
    fn the_plaza_is_the_protected_columns_around_the_spawn() {
        // The spawn's column (48, 64) in a 3 x 3 of protected columns, x 48 to 80, z 64 to 96,
        // whose centre is not: a hole. Protected three ways: bit 30 and kind 23 cells, bit 30
        // cells alone, an owner alone. A ring of plain columns around it, one with an owner the
        // client does not apply; a diagonal neighbour that is protected, which 8-connects; an
        // island away.
        let plain = |origin| captured(origin, None, false, layered(40));
        let mut list = Vec::new();
        for x in (32..=96).step_by(16) {
            for z in (48..=112).step_by(16) {
                list.push(plain([x, z]));
            }
        }
        let protected: Vec<ColumnData> = [
            [48, 64],
            [64, 64],
            [80, 64],
            [48, 80],
            [80, 80],
            [48, 96],
            [64, 96],
            [80, 96],
        ]
        .into_iter()
        .enumerate()
        .map(|(i, origin)| match i % 3 {
            0 => captured(origin, None, false, plaza_floor(40)),
            1 => captured(origin, None, false, |x, y, z| {
                let cell = layered(40)(x, y, z);
                if y == 20 {
                    Cell {
                        data: cell.data | PROTECTED_CELL_BIT,
                        ..cell
                    }
                } else {
                    cell
                }
            }),
            _ => captured(origin, Some(1), true, layered(40)),
        })
        .collect();
        assert!(protected.iter().all(ColumnData::is_protected));
        let unapplied = captured([96, 48], Some(1), false, layered(40));
        assert!(!unapplied.is_protected() && !plain([0, 0]).is_protected());
        let diagonal = captured([32, 48], None, false, plaza_floor(40));
        let island = captured([224, 224], None, false, plaza_floor(40));
        let mut flags: BTreeMap<[i32; 2], bool> = BTreeMap::new();
        for column in list
            .iter()
            .chain([&unapplied])
            .chain(&protected)
            .chain([&diagonal, &island])
        {
            flags.insert(column.origin(), column.is_protected());
        }
        let cut = plaza(&flags, [48, 64]);
        assert!(cut.around_spawn());
        let mut kept: Vec<[i32; 2]> = protected.iter().map(ColumnData::origin).collect();
        kept.extend([[64, 80], [32, 48]]);
        kept.sort_unstable();
        assert_eq!(cut.kept.iter().copied().collect::<Vec<_>>(), kept);
        assert_eq!(cut.holes.iter().copied().collect::<Vec<_>>(), [[64, 80]]);
        assert_eq!(
            cut.components,
            [
                ProtectedComponent {
                    columns: 9,
                    distance: 0,
                    spawn: true
                },
                ProtectedComponent {
                    columns: 1,
                    distance: 11,
                    spawn: false
                },
            ]
        );
        // The ring holds every neighbour of the plaza but those of the diagonal column, which
        // lie past it to the west and north.
        let missing: Vec<[i32; 2]> = cut.missing.iter().copied().collect();
        assert_eq!(
            missing,
            [[16, 32], [16, 48], [16, 64], [32, 32], [48, 32]],
            "the diagonal column's outer neighbours"
        );

        // A hole the capture lacks is not kept, and the plaza runs into it.
        flags.remove(&[64, 80]);
        let cut = plaza(&flags, [48, 64]);
        assert_eq!(cut.kept.len(), 9);
        assert!(cut.missing.contains(&[64, 80]));
        // Diagonal gaps do not let the outside in: a column enclosed by corners is a hole.
        let mut ring: BTreeMap<[i32; 2], bool> = BTreeMap::new();
        for origin in [[0, 16], [16, 0], [32, 16], [16, 32]] {
            ring.insert(origin, true);
        }
        ring.insert([16, 16], false);
        let cut = plaza(&ring, [0, 16]);
        assert_eq!(cut.holes.iter().copied().collect::<Vec<_>>(), [[16, 16]]);
        assert_eq!(cut.kept.len(), 5);

        // An unprotected spawn keeps nothing; the components are still counted.
        let cut = plaza(&flags, [96, 112]);
        assert!(!cut.around_spawn() && cut.kept.is_empty() && cut.holes.is_empty());
        assert_eq!(cut.components.len(), 2);
        assert!(cut.components.iter().all(|c| !c.spawn));
        assert_eq!(
            (cut.components[0].columns, cut.components[0].distance),
            (9, 1),
            "the 3 x 3, nearest first"
        );
    }

    /// A plaza of `origins` around (48, 64), each with its ground at `ground(origin)` and an
    /// owner, so that its ground cells are not protected and count.
    fn owned_plaza(
        origins: &[[i32; 2]],
        ground: impl Fn([i32; 2]) -> usize,
    ) -> HashMap<[i32; 2], Arc<ColumnData>> {
        columns_of(
            origins
                .iter()
                .map(|&origin| captured(origin, Some(1), true, layered(ground(origin))))
                .collect(),
        )
    }

    /// The winter hub's plaza ground: bedrock at y 0, stone (variant 6) to 7 below the ground,
    /// permafrost to 1 below, snow at the ground, air with sky light above.
    fn snowy(ground: usize) -> impl Fn(usize, usize, usize) -> Cell {
        move |_, y, _| {
            let (kind, data, light) = match y {
                0 => (15, 0, 0),
                y if y + 6 < ground => (3, 6, 0),
                y if y < ground => (102, 0, 0),
                y if y == ground => (100, 0, 0),
                _ => (0, 0, 15),
            };
            Cell { kind, data, light }
        }
    }

    #[test]
    fn a_winter_plaza_grows_the_winter_rows_soil_lots_and_decorations() {
        use crate::adventure::decorations::Decoration;
        use crate::adventure::lots::{LOT_BASE, LOT_DEPTH};

        // The default row keeps gen/1's relief and soil (decision D3); a snowy plaza edge, its
        // rotation bits aside, picks the winter row.
        let default = HubGround::default_row();
        let relief = Relief {
            amplitude: AMPLITUDE,
            wavelength: WAVELENGTH,
            octaves: OCTAVES,
            persistence: 0.5,
            rise: 0,
            ramp: RAMP,
        };
        assert_eq!((&default.relief, default.soil), (&relief, SoilRule::Edge));
        assert!(default.growth.is_none() && default.lots.is_none() && default.tint.is_none());
        let snow = Cell {
            kind: 100,
            data: 0x0300_0000,
            light: 0,
        };
        assert_eq!(HubGround::of(snow).name, "winter");

        let origins = [[48, 64], [64, 64], [48, 80], [64, 80]];
        let plaza = columns_of(
            (origins.iter())
                .map(|&origin| captured(origin, Some(1), true, snowy(60)))
                .collect(),
        );
        // Spikes of five cells over their origin, named as two of the winter row's.
        let ice = Cell {
            kind: 18,
            data: 7,
            light: 0,
        };
        let spike = |name: &str| Decoration::new(name, (0..5).map(|y| ([0, y, 0], ice)));
        let decorations = Decorations::new([spike("e_s_ice_spike_01"), spike("e_s_ice_spike_02")]);
        let make = || {
            Generator::new(GenSettings { seed: 5 }, &plaza, None)
                .unwrap()
                .with_decorations(&decorations)
        };
        let generator = make();
        assert_eq!(generator.row().name, "winter");
        assert_eq!(generator.decorations_found(), 2);
        let profile = generator.profile();
        assert!(
            profile.starts_with("gen/2 seed=5 h0=60 row=winter:"),
            "{profile}"
        );
        assert!(profile.ends_with(" decor"), "{profile}");

        // Far out: snow over permafrost down to the soil tree's depth, stone under it.
        for (x, z) in [(4100, -4100), (-9000, 333), (77, 5000)] {
            let h = generator.height(x, z);
            // 4 to 12: the conversion is exact.
            let soil = crate::adventure::soil_tree(x, z).floor() as i32;
            let kind = |y| generator.cell(x, y, z).kind;
            assert_eq!(
                [kind(h), kind(h - 1), kind(h - soil + 1), kind(h - soil)],
                [100, 102, 102, 3],
                "{x},{z}"
            );
        }

        // Lots beside the plaza, no two sharing an edge, each a pit of the cornerstone base with
        // its plot on it, alike for the same seed.
        let plots = generator.plots();
        assert!(plots.len() > 20, "{} lots", plots.len());
        assert_eq!(plots, make().plots());
        let held: BTreeSet<[i32; 2]> = plots.iter().map(|plot| plot.origin).collect();
        for plot in &plots {
            let [x, z] = plot.origin;
            assert!(!plaza.contains_key(&plot.origin));
            assert!(!held.contains(&[x + 16, z]) && !held.contains(&[x, z + 16]));
        }
        for plot in plots.iter().take(6) {
            let column = generator.column(plot.origin).unwrap();
            let floor = usize::try_from(plot.floor).unwrap();
            let depth = usize::try_from(LOT_DEPTH).unwrap();
            for (x, z) in [(0, 0), (8, 8), (15, 3)] {
                assert_eq!(column.cell(x, floor - 1, z), Some(LOT_BASE));
                assert_eq!(column.cell(x, floor - depth, z), Some(LOT_BASE));
                assert_ne!(column.cell(x, floor - depth - 1, z), Some(LOT_BASE));
                let (wx, wz) = (plot.origin[0] + x as i32, plot.origin[1] + z as i32);
                assert_eq!(generator.top_solid(wx, wz), plot.floor - 1);
            }
        }

        // Whole spikes standing on the ground near the plaza, which the column and a cell read
        // alone hold alike.
        let mut spikes = 0;
        for ox in (0..=128).step_by(16) {
            for oz in (16..=144).step_by(16) {
                if plaza.contains_key(&[ox, oz]) || held.contains(&[ox, oz]) {
                    continue;
                }
                let column = generator.column([ox, oz]).unwrap();
                for (lx, lz) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
                    let (wx, wz) = (ox + lx as i32, oz + lz as i32);
                    let h = generator.height(wx, wz);
                    let cells: Vec<i32> = (h - 2..h + 9)
                        .filter(|&y| {
                            let at = usize::try_from(y).unwrap();
                            column.cell(lx, at, lz).is_some_and(|cell| cell.kind == 18)
                        })
                        .collect();
                    let Some(&low) = cells.first() else {
                        continue;
                    };
                    spikes += 1;
                    assert_eq!(cells, (h + 1..h + 6).collect::<Vec<_>>(), "{wx},{wz}");
                    assert_eq!(generator.top_solid(wx, wz), low + 4);
                    assert!(generator.is_solid(wx, low + 2, wz));
                    let at = usize::try_from(low + 2).unwrap();
                    assert_eq!(
                        Some(generator.cell(wx, low + 2, wz)),
                        column.cell(lx, at, lz)
                    );
                }
            }
        }
        assert!(spikes > 5, "{spikes} spikes");
    }

    #[test]
    fn generated_ground_is_deterministic() {
        let plaza = owned_plaza(&[[48, 64], [64, 64], [48, 80], [64, 80]], |_| 60);
        let make = |seed| Generator::new(GenSettings { seed }, &plaza, None).unwrap();
        let (a, b) = (make(0), make(0));
        assert_eq!(a.profile(), b.profile());
        assert!(a.profile().starts_with("gen/2 seed=0 h0=60 row=default:"));
        let points = [
            (-4096, -4096),
            (-4081, 4095),
            (4095, -1),
            (-1, -1),
            (0, 0),
            (47, 70),
            (300, -700),
        ];
        for (x, z) in points {
            assert_eq!(a.height(x, z), b.height(x, z), "{x},{z}");
        }
        for origin in [[-4096, -4096], [4080, 4080], [-16, -32], [96, 64]] {
            let one = a.column(origin).unwrap().encode(false, &[]).unwrap();
            let two = b.column(origin).unwrap().encode(false, &[]).unwrap();
            assert_eq!(one, two, "{origin:?}");
            assert_eq!(a.column(origin).unwrap().origin(), origin);
        }
        // Another seed: other heights and another profile.
        let other = make(1);
        assert_ne!(other.profile(), a.profile());
        let differ = (0..200)
            .filter(|i| {
                let (x, z) = (1000 + i * 13, -2000 + i * 7);
                other.height(x, z) != a.height(x, z)
            })
            .count();
        assert!(differ > 100, "{differ} of 200 heights differ");
        // The noise stays within -1 and 1 and has no step between neighbours of more than one
        // block far from the plaza.
        let heights: Vec<i32> = (0..400).map(|x| a.height(5000 + x, 3000)).collect();
        assert!(heights.windows(2).all(|w| (w[0] - w[1]).abs() <= 1));
        assert!(heights.iter().all(|h| (60 - 16..=60 + 16).contains(h)));
    }

    #[test]
    fn the_ground_meets_the_plaza_at_the_seam() {
        // A plaza of 3 x 3 columns: its west column with its ground at 70, the rest at 90 but the
        // middle column of the east side, at 80. H0 is the median of the edge's ground, 80, and
        // the seam height is 70 in the west, 90, 80 and 90 in the east.
        let mut origins = Vec::new();
        for x in [32, 48, 64] {
            for z in [48, 64, 80] {
                origins.push([x, z]);
            }
        }
        let ground = |[x, z]: [i32; 2]| match (x, z) {
            (32, _) => 70,
            (64, 64) => 80,
            _ => 90,
        };
        let plaza = owned_plaza(&origins, ground);
        let generator = Generator::new(GenSettings { seed: 7 }, &plaza, None).unwrap();
        assert_eq!(generator.ground(), 80);
        assert!(generator.ground_from_edge());
        let seam = generator.seam();
        assert_eq!(seam.edges().len(), 4 * 48 - 4);
        assert!(seam.edges().iter().all(|edge| edge.ground.is_some()));
        // Right outside the plaza: within one block of the seam height of the nearest edge cell.
        let mut west = Vec::new();
        for z in 48..96 {
            for x in [31, 80] {
                let (d, g) = seam.at(x, z).unwrap();
                assert_eq!(d, 1);
                let h = generator.height(x, z);
                assert!((f64::from(h) - g).abs() <= 1.0, "{x},{z}: {h} against {g}");
                if x == 31 {
                    assert!((g - 70.0).abs() < 1e-9, "{x},{z}: seam {g}");
                    west.push(h);
                }
            }
        }
        assert!(west.iter().all(|&h| (69..=71).contains(&h)), "{west:?}");
        for x in 32..80 {
            for z in [47, 96] {
                let (_, g) = seam.at(x, z).unwrap();
                let h = generator.height(x, z);
                assert!((f64::from(h) - g).abs() <= 1.0, "{x},{z}: {h} against {g}");
            }
        }
        // The smoothing: the step from 80 to 90 along the east side, at z 64 and 80, spreads
        // over the edge cells within 4 blocks.
        let east: Vec<f64> = (56..88).map(|z| seam.at(80, z).unwrap().1).collect();
        assert!((east[0] - 90.0).abs() < 1e-9 && (east[16] - 80.0).abs() < 1e-9);
        assert!(east.iter().any(|&g| g > 80.5 && g < 89.5), "{east:?}");
        assert!(east.windows(2).all(|w| (w[0] - w[1]).abs() <= 10.0 / 8.0));
        let (_, at_step) = seam.at(47, 47).unwrap();
        assert!(at_step > 70.0 && at_step < 90.0, "{at_step}");
        // Past R: within H0 ± A, varying.
        let far: Vec<i32> = (0..300)
            .map(|i| generator.height(200 + i * 3, 64))
            .collect();
        assert!(far.iter().all(|h| (64..=96).contains(h)), "{far:?}");
        assert!(far.iter().max() > far.iter().min());
        assert!(seam.at(200, 64).is_none(), "past R the seam has no say");
        // In between, the ground leaves the seam gradually: no step above 2 blocks.
        let ramp: Vec<i32> = (80..200).map(|x| generator.height(x, 64)).collect();
        assert!(
            ramp.windows(2).all(|w| (w[0] - w[1]).abs() <= 2),
            "{ramp:?}"
        );

        // Ground far from H0 is kept within 16 of it at the seam: a column at 30 beside two at
        // 90 meets the generated ground at 74.
        let plaza = owned_plaza(
            &[[0, 0], [16, 0], [32, 0]],
            |[x, _]| {
                if x == 0 { 30 } else { 90 }
            },
        );
        let generator = Generator::new(GenSettings::default(), &plaza, None).unwrap();
        assert_eq!(generator.ground(), 90);
        let (d, g) = generator.seam().at(-1, 8).unwrap();
        assert_eq!((d, g), (1, 74.0));
        assert!((73..=75).contains(&generator.height(-1, 8)));
    }

    /// A smooth made-up tint at the corner `(x, y, z)`, field `field`: what neighbouring captured
    /// chunks agree on.
    fn smooth_tint(x: i64, y: usize, z: i64, field: usize) -> f32 {
        let y = y as f32;
        let (x, z) = (x as f32, z as f32);
        0.2 + 0.03 * x + 0.02 * z + 0.04 * y + 0.1 * field as f32
    }

    /// [`captured`], its chunks' floats replaced by [`smooth_tint`] at their corners.
    fn tinted(origin: [i32; 2], cell: impl Fn(usize, usize, usize) -> Cell) -> ColumnData {
        let mut kiwi = captured(origin, Some(1), true, cell).to_kiwi(false, &[]);
        let (cx, cz) = (i64::from(origin[0] / 16), i64::from(origin[1] / 16));
        for (k, chunk) in kiwi.chunks.iter_mut().enumerate() {
            for corner in 0..8 {
                let (bx, by, bz) = ((corner >> 2) & 1, (corner >> 1) & 1, corner & 1);
                for field in 0..2 {
                    let value = smooth_tint(cx + bx as i64, k + by, cz + bz as i64, field);
                    let at = (field * 8 + corner) * 4;
                    chunk.fixed[at..at + 4].copy_from_slice(&value.to_le_bytes());
                }
            }
        }
        ColumnData::from_kiwi(origin, &kiwi, &[], Some(1), true).unwrap()
    }

    #[test]
    fn the_tint_runs_on_from_the_plaza_and_across_generated_chunks() {
        let plaza = columns_of(vec![
            tinted([48, 64], layered(50)),
            tinted([64, 64], layered(50)),
        ]);
        let generator = Generator::new(GenSettings::default(), &plaza, None).unwrap();
        let tint = generator.tint();
        // The plaza's corners as they are; a height past the columns 0.5.
        assert_eq!(
            tint.at(4, 3, 5),
            [smooth_tint(4, 3, 5, 0), smooth_tint(4, 3, 5, 1)]
        );
        assert_eq!(
            tint.at(5, 16, 4),
            [smooth_tint(5, 16, 4, 0), smooth_tint(5, 16, 4, 1)]
        );
        assert_eq!(tint.at(4, 17, 5), [0.5, 0.5]);
        // Far off, a weighted mean of the plaza's at that height: within their range.
        let [far, _] = tint.at(400, 5, -300);
        let corners: Vec<f32> = (3..=5)
            .flat_map(|x| (4..=5).map(move |z| smooth_tint(x, 5, z, 0)))
            .collect();
        let (low, high) = (
            corners.iter().copied().fold(f32::MAX, f32::min),
            corners.iter().copied().fold(f32::MIN, f32::max),
        );
        assert!((low..=high).contains(&far), "{far}");
        // A generated column against the plaza meets it exactly, and generated columns meet each
        // other, side by side and stacked.
        let floats =
            |origin: [i32; 2], k: usize| generator.column(origin).unwrap().chunk_floats(k).unwrap();
        let east = |a: &[f32; 16], b: &[f32; 16]| {
            (0..16)
                .filter(|i| i & 4 == 0)
                .all(|i| a[i | 4].to_bits() == b[i].to_bits())
        };
        for k in [0, 5, 15] {
            let plaza_side = plaza[&[64, 64]].chunk_floats(k).unwrap();
            assert!(
                east(&plaza_side, &floats([80, 64], k)),
                "at the plaza, chunk {k}"
            );
            assert!(
                east(&floats([80, 64], k), &floats([96, 64], k)),
                "chunk {k}"
            );
            if k + 1 < 16 {
                let (below, above) = (floats([96, 80], k), floats([96, 80], k + 1));
                assert!(
                    (0..16)
                        .filter(|i| i & 2 == 0)
                        .all(|i| below[i | 2].to_bits() == above[i].to_bits()),
                    "stacked at {k}"
                );
            }
        }
        assert!(east(&floats([-160, 48], 6), &floats([-144, 48], 6)));
    }

    #[test]
    fn generated_columns_follow_the_recipe() {
        // Edge ground at 50 with bedrock, stone, dirt, grass with rotation bits and air with
        // light 0x3F; one column has a grass tuft on the ground and one a wall (a protected top).
        let mut list: Vec<ColumnData> = [[48, 64], [64, 64]]
            .into_iter()
            .map(|origin| captured(origin, Some(1), true, layered(50)))
            .collect();
        list.push(captured([48, 80], Some(1), true, |x, y, z| {
            if y == 51 {
                Cell {
                    kind: 8,
                    data: 3,
                    light: 0,
                }
            } else {
                layered(50)(x, y, z)
            }
        }));
        list.push(captured([64, 80], Some(1), true, |x, y, z| {
            if (51..60).contains(&y) && x == 15 {
                Cell {
                    kind: 3,
                    data: PROTECTED_CELL_BIT | 9,
                    light: 0,
                }
            } else {
                layered(50)(x, y, z)
            }
        }));
        let plaza = columns_of(list);
        let generator = Generator::new(GenSettings::default(), &plaza, None).unwrap();
        // The wall's 16 edge cells on the east of (64, 80) have no ground; the tuft's do.
        let edges = generator.seam().edges();
        assert_eq!(edges.iter().filter(|e| e.ground.is_none()).count(), 16);
        assert!(
            edges
                .iter()
                .filter(|e| e.ground.is_some())
                .all(|e| e.ground == Some(50))
        );
        assert_eq!(generator.ground(), 50);
        let recipe = *generator.recipe();
        let cell = |kind, data| Cell {
            kind,
            data,
            light: 0,
        };
        assert_eq!(
            recipe.depths[0],
            cell(2, 5),
            "grass without its rotation bits"
        );
        assert_eq!(recipe.depths[1..4], [cell(1, 1); 3]);
        assert_eq!(recipe.depths[4..], [cell(3, 2); 5]);
        assert_eq!(recipe.deep, cell(3, 2));
        assert_eq!(
            recipe.bottom,
            [cell(15, 0), cell(3, 2), cell(3, 2), cell(3, 2)]
        );
        assert_eq!(
            recipe.air.light, 0x3F,
            "the air's light as the edge holds it"
        );
        assert_eq!((recipe.bottom_layers(), recipe.lowest()), (1, 5));
        assert_eq!(recipe.sources, edges.len() - 16);

        // Columns far away: grass on three dirt on stone, bedrock at 0, the edge's air above in
        // the ground's chunk, and no cells in a chunk without a block.
        for origin in [[-512, 1024], [2048, 2048], [-4096, 96]] {
            let column = generator.column(origin).unwrap();
            assert!(!column.is_captured());
            assert_eq!((column.owner(), column.applies_owner()), (None, false));
            for (x, z) in [(0, 0), (7, 9), (15, 15)] {
                let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
                let h = generator.height(wx, wz) as usize;
                assert_eq!(column.cell(x, h, z), Some(cell(2, 5)), "{x},{z}");
                assert_eq!(column.cell(x, h - 1, z), Some(cell(1, 1)));
                assert_eq!(column.cell(x, h - 3, z), Some(cell(1, 1)));
                assert_eq!(column.cell(x, h - 4, z), Some(cell(3, 2)));
                assert_eq!(column.cell(x, 1, z), Some(cell(3, 2)));
                assert_eq!(column.cell(x, 0, z), Some(cell(15, 0)));
                if (h + 1) / 16 == h / 16 {
                    assert_eq!(column.cell(x, h + 1, z).map(|c| c.light), Some(0x3F));
                }
                assert_eq!(column.cell(x, 255, z), Some(AIR_CELL));
                for y in 0..256 {
                    let at = generator.cell(wx, y as i32, wz);
                    assert_eq!(column.cell(x, y, z), Some(at), "{x},{y},{z}");
                }
            }
            let protected = |c: Cell| c.kind == HARD_PLAZA_KIND || c.data & PROTECTED_CELL_BIT != 0;
            assert_eq!(column.count_cells(protected), 0);
            // The shell: no anchors, no records, the template's fixed parts with the cell counts
            // set, from the column with the most edge ground first, (48, 64), and the tint
            // field's floats.
            let kiwi = column.to_kiwi(false, &[]);
            assert_eq!((kiwi.stamp, kiwi.anchors.len()), (0, 0));
            let source = plaza[&[48, 64]].to_kiwi(false, &[]);
            for (k, chunk) in kiwi.chunks.iter().enumerate() {
                assert!(chunk.has_no_records(), "chunk {k}");
                let floats = generator.tint().chunk_floats(origin, k);
                assert_eq!(chunk.fixed_f32(), floats, "chunk {k}'s tint");
                match &chunk.cells {
                    Some(cells) => {
                        assert_eq!(chunk.fixed_parts().cell_count, cells.solid_count() as u32);
                        // A captured chunk with cells at its height, or of any height.
                        let like = if source.chunks[k].cells.is_some() {
                            k
                        } else {
                            0
                        };
                        assert_eq!(
                            chunk.fixed[64..74],
                            source.chunks[like].fixed[64..74],
                            "{k}"
                        );
                    }
                    None => {
                        assert!(source.chunks[k].cells.is_none());
                        assert_eq!(chunk.fixed[64..], source.chunks[k].fixed[64..], "chunk {k}");
                    }
                }
            }
            let blob = column.encode(false, &[]).unwrap();
            let decoded = KiwiColumn::decode(&kiwi::inflate_column(&blob).unwrap()).unwrap();
            assert_eq!(decoded, kiwi);
        }
        // Without edge ground, the default layers.
        let bare = columns_of(vec![captured([0, 0], None, false, plaza_floor(30))]);
        let generator = Generator::new(GenSettings::default(), &bare, Some(30)).unwrap();
        assert_eq!(*generator.recipe(), Recipe::DEFAULT);
        assert!(!generator.ground_from_edge());
        assert_eq!(generator.ground(), 30, "the fallback");
        let h = generator.height(4000, 4000);
        assert_eq!(generator.cell(4000, h, 4000), GRASS);
        assert_eq!(generator.cell(4000, h - 3, 4000), DIRT);
        assert_eq!(generator.cell(4000, h - 4, 4000), STONE);
        assert_eq!(generator.cell(4000, 0, 4000), STONE);
        assert_eq!(generator.cell(4000, h + 1, 4000), AIR_CELL);
        assert!(Generator::new(GenSettings::default(), &HashMap::new(), None).is_err());
    }

    /// The Drowned World of the 2026-12-16 capture's seed `seed` at `level` (OBSERVED, world f4:
    /// c4 at 6, c6 at 12).
    fn drowned(seed: u32, level: u8) -> crate::adventure::AdventureGround {
        use crate::worlds::{TierWorld, WorldKey, ZoneLevel};
        let key = WorldKey::of(crate::worlds::adventure2::DROWNED).unwrap();
        let world = TierWorld::adventure2(key, ZoneLevel::new(level).unwrap(), seed);
        crate::adventure::AdventureGround::new(world, ShellTemplate::blank()).unwrap()
    }

    const C4: u32 = 2_058_216_969;
    const C6: u32 = 2_832_657_604;

    /// The Drowned World's chunk tint per ground family (notes/water/plan.md D12): its 13 OBSERVED
    /// corners within 0.001, each 48 or more from another family so that none blends, each of the
    /// family its row names; and every ground of the world has a family.
    #[test]
    fn the_drowned_worlds_corners_take_their_ground_familys_tint() {
        // (seed, family, corner in blocks, A, B): gap-2-7's corner sets as D12 reads them.
        let corners: [(u32, &str, [i64; 3], f32, f32); 13] = [
            (C4, "ocean", [-1104, 80, 0], 0.1407392, 0.2108637),
            (C6, "ocean", [-1216, 240, -96], 0.6834302, 0.5309148),
            (C4, "ocean", [-624, 80, 4016], 0.460007, 0.621114),
            (C4, "highlands", [-944, 80, 32], 0.9400859, 0.8563784),
            (C6, "highlands", [-2544, 240, -1472], 0.399338, 0.242751),
            (C4, "generic", [-816, 80, 160], 0.9129506, 0.8003716),
            (C6, "generic", [-1984, 240, -32], 0.1065091, 0.1461483),
            (C4, "isle", [-1024, 80, -176], 0.9237726, 0.6993346),
            (C6, "isle", [-1920, 240, -208], 0.05748274, 0.6560891),
            (C6, "fae", [-1408, 80, -32], 0.9056744, 0.7518741),
            (C6, "fae", [-1408, 240, -32], 0.1001988, 0.2358325),
            (C6, "dragonlair", [-2512, 80, -2256], 0.9520947, 0.8202981),
            (C6, "dragonlair", [-2512, 240, -2256], 0.5303736, 0.7030433),
        ];
        let grounds = [(C4, drowned(C4, 6)), (C6, drowned(C6, 12))];
        for (_, g) in &grounds {
            let families = g.tint().families.as_ref().unwrap();
            assert!(families.of_ground.iter().all(Option::is_some));
        }
        for (seed, family, [x, y, z], a, b) in corners {
            let g = &grounds.iter().find(|(s, _)| *s == seed).unwrap().1;
            let families = g.tint().families.as_ref().unwrap();
            let (x, z) = (x / 16, z / 16);
            let mix = families.mix(x, z).unwrap();
            let own = families.table.families.keys().nth(mix.own);
            assert_eq!(own.map(String::as_str), Some(family), "{x} {z}");
            assert!(mix.other.is_none(), "{x} {z}");
            let [got_b, got_a] = g.tint().at(x, usize::try_from(y / 16).unwrap(), z);
            let near = (got_a - a).abs() < 0.001 && (got_b - b).abs() < 0.001;
            assert!(near, "{family} {x} {y} {z}: {got_a} {got_b}");
        }
    }

    /// A corner within the blend of two families (notes/water/plan.md D12): the same bits in the 8
    /// slices that share it and in a fresh field, between its two families' values; the own
    /// family's weight 0.5 at s = 0 and 1 from half the blend.
    #[test]
    fn a_border_corner_blends_its_families_and_every_slice_holds_it_alike() {
        let (g, fresh) = (drowned(C6, 12), drowned(C6, 12));
        let field = g.tint();
        let families = field.families.as_ref().unwrap();
        let table = families.table;
        assert_eq!((table.weight(0.0), table.weight(20.5)), (0.5, 1.0));
        let (x, z, own, (other, w)) = (-160..-40)
            .flat_map(|x| (-20..20).map(move |z| (x, z)))
            .find_map(|(x, z)| {
                let mix = families.mix(x, z)?;
                let other = mix.other.filter(|&(_, w)| w < 0.9)?;
                Some((x, z, mix.own, other))
            })
            .unwrap();
        assert!(w > 0.5, "{w}");
        let y = 5;
        let value = field.at(x, y, z);
        assert_eq!(
            value.map(f32::to_bits),
            fresh.tint().at(x, y, z).map(f32::to_bits)
        );
        let p = [x * 16, 80, z * 16].map(|v| v as f32);
        let (own, other) = (table.values(own, p), table.values(other, p));
        for i in 0..2 {
            let (low, high) = (own[i].min(other[i]), own[i].max(other[i]));
            assert!((low..=high).contains(&value[i]), "{x} {z}: {value:?}");
        }
        for corner in 0..8 {
            let (bx, by, bz) = TintField::bits(corner);
            let origin = [(x - bx) * 16, (z - bz) * 16].map(|v| i32::try_from(v).unwrap());
            let floats = field.chunk_floats(origin, y - by);
            assert_eq!(
                floats[corner].to_bits(),
                value[0].to_bits(),
                "slice {corner}"
            );
            assert_eq!(
                floats[8 + corner].to_bits(),
                value[1].to_bits(),
                "slice {corner}"
            );
        }
    }
}
