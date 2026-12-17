//! The Sky Realm's natural ground (docs/worldgen.md section 11): floating islands in the islands'
//! zones and one slab filling each clump of the big island's hexes, over the void. Each zone's
//! biome row says which, with its numbers ([`SkyLand`], data/biomes.yaml).
//!
//! An adventure2 file whose ground is the sky's (`ground.kind: sky`, the Cursed Skylands') has one
//! ground per zone and per zone's alternate (`crate::zones::ZoneOf`; notes/sky/plan.md U1), each
//! its biome's model in its own file (`Shape`: `slabs`, `isles_highlands`, `isles_undead`,
//! `isles_radiant`), its start zones' grounds too.
//!
//! The official ground matches no noise of the exe's library (OBSERVED, the Radiant Ruins
//! capture: island presence scores no better than chance for every node and scale tested), and
//! no natural island repeats, so this model is statistical: its shapes are ours, its numbers the
//! capture's (the table of docs/worldgen.md section 11).
//!
//! - **Islands.** Candidate centres fall on a grid of squares, a Poisson count of them in each;
//!   one within [`Islands::spacing`] of a candidate of higher priority in the squares around it
//!   is dropped, so the result depends on no order. A centre in a zone of another biome makes no
//!   island. Each island draws its area and its level from the official deciles; its outline is
//!   a disc bent by three harmonics and a noise. Its top is its level with a gentle relief, the
//!   rim [`Islands::rim`] lower; its thickness rises by its distance from the edge and carries
//!   lumps; grass lies on stone, with dirt patches on top. Its cells stand only in its own zone's
//!   block columns. Two islands over one column keep the higher one's cells where they meet.
//! - **The slab.** A flat top with a slow relief right up to the zone's warped border, and a bowl
//!   under it: [`Slab::edge`] thick at the border, deepening by a block per block for
//!   [`Slab::steep`] blocks, then by [`Slab::slope`] to [`Slab::deepest`]; its underside swells
//!   slowly and is ragged.
//!
//! Every noise is the adventure ground's own value noise and every draw an
//! integer hash, with no trigonometry, so the ground is the same on every machine.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

use libretrv_content::kiwi::Cell;

use super::super::ore::{NodeKind, OreGround, OreLayer, OreTable, Place};
use super::super::{AdventureGround, BiomeGround, fractal, ground_in, layers_around};
use super::{isles_highlands, isles_radiant, isles_undead, slabs};
use crate::columns::{FNV_START, fnv};
use crate::worldgen::mix;
use crate::worlds::{Biome, Realm, Recipe, ZoneLevel, ZoneRole};
use crate::zones::{Hex, ZoneLayout};

/// What a Sky Realm biome's zones hold: islands or a slab (data/biomes.yaml, `sky`); the islands
/// where it names both.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkyLand {
    /// Floating islands.
    #[serde(default)]
    pub islands: Option<Islands>,
    /// One slab filling the zone.
    #[serde(default)]
    pub slab: Option<Slab>,
}

/// The numbers of a zone of floating islands (module docs).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Islands {
    /// The edge of the squares the candidate centres fall in, in blocks.
    pub grid: i32,
    /// The block columns per candidate centre.
    pub per: f64,
    /// How near a candidate of higher priority drops a centre, in blocks; at most [`Islands::grid`].
    pub spacing: f64,
    /// An island's area in block columns at the 0th, 10th, ..., 100th percentile.
    pub area: [f64; 11],
    /// An island's level, its top's `y`, at the same percentiles.
    pub level: [f64; 11],
    /// How far each of the outline's three harmonics (2, 3 and 4 lobes) bends it at most, a share
    /// of its radius.
    pub lobes: f64,
    /// How far the outline's noise bends it, a share of its radius, and the noise's wavelength.
    pub bend: [f64; 2],
    /// How far the top's relief lifts or lowers it, in blocks, and the relief's wavelength.
    pub relief: [f64; 2],
    /// How far the top drops at the edge and one column in.
    pub rim: [i32; 2],
    /// The thickness at 0, 1, 2, 3 and 4 or more columns from the edge.
    pub thickness: [i32; 5],
    /// How far the lumps under it thicken or thin it, in blocks, and their wavelength.
    pub lumps: [f64; 2],
    /// The greatest thickness.
    pub thickest: i32,
    /// The grass's depth: the least, the most, its share of the thickness, and how far a noise of
    /// [`Islands::relief`]'s wavelength moves it.
    pub grass: [f64; 4],
    /// Its dirt patches.
    pub dirt: Patches,
    /// The lowest `y` a cell of it takes.
    pub floor: i32,
}

/// The numbers of a slab (module docs).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slab {
    /// The top's `y` where its relief is 0.
    pub top: f64,
    /// How far the top's relief lifts or lowers it, in blocks, and the relief's wavelength.
    pub relief: [f64; 2],
    /// Its thickness at the zone's border.
    pub edge: f64,
    /// For how many blocks inward the thickness grows by a block per block.
    pub steep: f64,
    /// How much it grows per block inward after that.
    pub slope: f64,
    /// The thickness it grows to inward, at most, before its swell.
    pub deepest: f64,
    /// How far the underside's slow swell thickens or thins it, a share of the thickness, and the
    /// swell's wavelength.
    pub swell: [f64; 2],
    /// The greatest thickness.
    pub thickest: i32,
    /// How far the underside's ragged noise lifts or lowers it at most, in blocks (the noise is
    /// squared, its sign kept), and its wavelength.
    pub ragged: [f64; 2],
    /// The grass's depth: the least, the most, its middle and how far a noise moves it from there.
    pub grass: [f64; 4],
    /// Its dirt patches.
    pub dirt: Patches,
    /// The lowest `y` a cell of it takes.
    pub floor: i32,
    /// How far under the median of its ground a cornerstone lot's floor lies.
    pub lot_sink: i32,
    /// How far from the spawn along x and z its cornerstone lots lie at most, in blocks.
    pub lot_reach: i32,
}

/// Dirt patches on a top: where a noise of `wave` passes `level`, the top cells are dirt, `depth`
/// deep at most at the patch's middle.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patches {
    /// The noise's level, in -1 to 1.
    pub level: f64,
    /// The noise's wavelength.
    pub wave: f64,
    /// The deepest the dirt runs.
    pub depth: i32,
}

/// The cells natural ground is made of: a biome's grass, dirt and stone.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cells {
    pub(super) grass: Cell,
    pub(super) dirt: Cell,
    pub(super) stone: Cell,
}

impl Cells {
    pub(super) fn of(ground: &BiomeGround) -> Self {
        Self {
            grass: ground.surface,
            dirt: ground.soil,
            stone: ground.stone,
        }
    }
}

/// What one ground of the recipe holds: a zone's, or a zone's alternate's.
#[derive(Debug, Clone)]
pub(super) enum ZoneLand {
    /// Nothing natural: the arrival's hex, a biome without a sky row, the Skylands' Abyss.
    Bare,
    Islands(Arc<Islands>, Cells),
    Slab(Arc<Slab>, Cells),
    /// A Skylands ground's model, in its biome's cells.
    Shaped(Arc<dyn Shape>, Cells),
}

/// A Skylands ground's model (notes/sky/plan.md U5 to U7), each in its own file: the natural
/// cells of every block column of its ground.
pub(super) trait Shape: std::fmt::Debug + Send + Sync {
    /// The natural cells of the block column `(x, z)` of `land`'s ground `ground`, not air,
    /// rising.
    fn column(&self, land: &Land, ground: usize, x: i32, z: i32) -> Vec<(i32, Cell)>;

    /// Whether a pond plate covers the block column `(x, z)`: its top is the plate's, and no
    /// ore, tree, rock or lot stands on it (OBSERVED, notes/sky/gen-highlands_lakes.md §7).
    fn plated(&self, _land: &Land, _ground: usize, _x: i32, _z: i32) -> bool {
        false
    }
}

/// What a Skylands ground's model is made from: its biome and its file's `ground` block (its
/// `fields`, `ramps` and `rows`).
#[derive(Debug, Clone, Copy)]
pub(super) struct Spec<'a> {
    /// The ground's biome.
    pub(super) biome: Biome,
    /// The file's `ground` block.
    pub(super) ground: &'a serde_norway::Value,
}

/// The ground dispatch of an adventure2 file whose ground is the sky's (module docs): each ground
/// of the Skylands its own file's model, one arm a line; the Abyss bare.
fn skylands(spec: Spec<'_>) -> ZoneLand {
    let shape = match spec.biome {
        Biome::IslandsHighlandsBig => slabs::highland(spec),
        Biome::IslandsUndeadBig => slabs::undead(spec),
        Biome::RadiantBigIsland => slabs::radiant_home(spec),
        Biome::IslandsHighlands => isles_highlands::highlands(spec),
        Biome::IslandsLakes => isles_highlands::lakes(spec),
        Biome::IslandsUndead => isles_undead::undead(spec),
        Biome::IslandsUndeadSmall => isles_undead::small(spec),
        Biome::RadiantIslands => isles_radiant::radiant(spec),
        _ => return ZoneLand::Bare,
    };
    ZoneLand::Shaped(shape, Cells::of(&spec.biome.row().ground))
}

/// One island (module docs).
#[derive(Debug, Clone)]
struct Island {
    /// The zone it stands in.
    zone: usize,
    centre: [f64; 2],
    /// The radius of the disc its outline bends.
    radius: f64,
    /// The farthest its outline reaches from the centre.
    reach: f64,
    /// The cosine and sine weights of its harmonics of 2, 3 and 4 lobes.
    harmonics: [[f64; 2]; 3],
    level: f64,
    seed: u64,
}

/// A block column's piece of natural ground: its top and bottom `y`, its grass's depth and its
/// dirt's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Piece {
    top: i32,
    bottom: i32,
    grass: i32,
    dirt: i32,
}

impl Piece {
    /// Its cell at `y`, within it.
    fn cell(&self, y: i32, cells: &Cells) -> Cell {
        let depth = self.top - y;
        if depth < self.dirt {
            cells.dirt
        } else if depth < self.grass {
            cells.grass
        } else {
            cells.stone
        }
    }
}

/// The islands centred in a square.
type Islanded = Arc<[Island]>;

/// The squares' islands and the hexes' zones kept so far: some thousands of each around the
/// players before they start anew (ours).
const MEMO: usize = 4_096;

/// The Sky Realm's natural ground (module docs): a pure function of its recipe, its layout and
/// its seed.
#[derive(Debug)]
pub struct Land {
    layout: ZoneLayout,
    recipe: Recipe,
    /// Per ground index (its zone's index, a zone's alternates after the zones), what it holds.
    grounds: Vec<ZoneLand>,
    /// Per ground index, its zone's index and its biome.
    hosts: Vec<(usize, Biome)>,
    /// Per zone index, its f21 and its alternates' ground indices
    /// (`crate::adventure::AdventureGround`'s).
    alternates: Vec<(i32, Range<usize>)>,
    /// Per zone index, the ore layers it lists; none for a zone whose own ground is bare.
    ore: Vec<Vec<&'static OreLayer>>,
    seed: u64,
    /// A digest of its grounds' numbers, for the profile id.
    digest: u64,
    /// The ground of every hex worked out so far.
    hex_zones: Mutex<HashMap<Hex, Option<usize>>>,
    /// The islands centred in each square worked out so far, by ground and square.
    squares: Mutex<HashMap<(usize, i32, i32), Islanded>>,
}

impl Land {
    /// The natural ground of `recipe`'s zones laid out by `layout`, its noise seeded by `seed`:
    /// the Sky Realm's by its zones' biome rows, but its arrival's; an adventure2 file's whose
    /// ground is the sky's by the dispatch, one per zone and alternate, its starts' too.
    #[must_use]
    pub fn new(recipe: &Recipe, layout: ZoneLayout, seed: u64) -> Self {
        let file = match recipe.realm {
            Realm::Adventure2(key) if key.file().sky_ground() => Some(key.file()),
            _ => None,
        };
        let (alternate_zones, alternates) = AdventureGround::grounds_of(recipe);
        let hosts: Vec<(usize, Biome)> = (recipe.zones.iter().enumerate())
            .map(|(host, zone)| (host, zone.biome))
            .chain(
                alternate_zones
                    .iter()
                    .map(|(host, zone)| (*host, zone.biome)),
            )
            .collect();
        let grounds = (hosts.iter())
            .map(|&(host, biome)| match file {
                Some(file) => skylands(Spec {
                    biome,
                    ground: &file.ground,
                }),
                None => {
                    let row = biome.row();
                    let cells = Cells::of(&row.ground);
                    let start = recipe.zones[host].role == ZoneRole::Start;
                    let land = row.sky.as_ref().filter(|_| !start);
                    match land.map(|land| (&land.islands, &land.slab)) {
                        Some((Some(islands), _)) => {
                            ZoneLand::Islands(Arc::new(islands.clone()), cells)
                        }
                        Some((None, Some(slab))) => ZoneLand::Slab(Arc::new(slab.clone()), cells),
                        _ => ZoneLand::Bare,
                    }
                }
            })
            .collect::<Vec<_>>();
        let mut digest = FNV_START;
        fnv(&mut digest, format!("{grounds:?}").as_bytes());
        let ore = (recipe.zones.iter().zip(&grounds))
            .map(|(zone, land)| match land {
                ZoneLand::Bare => Vec::new(),
                _ => OreTable::builtin().of_zone(zone),
            })
            .collect();
        Self {
            layout,
            recipe: recipe.clone(),
            grounds,
            hosts,
            alternates,
            ore,
            seed: mix(seed ^ 0x5C7_1A4D),
            digest,
            hex_zones: Mutex::default(),
            squares: Mutex::default(),
        }
    }

    /// A digest of its zones' numbers.
    #[must_use]
    pub fn digest(&self) -> u64 {
        self.digest
    }

    /// The seed its draws start from.
    #[must_use]
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// Its layout: the hexes, their zones and their warped outlines.
    pub(super) fn layout(&self) -> &ZoneLayout {
        &self.layout
    }

    /// The ground of `hex`: its zone's, or the zone's alternate's ([`crate::zones::ZoneOf`]).
    pub(super) fn ground_of(&self, hex: Hex) -> Option<usize> {
        let lock = || {
            self.hex_zones
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        if let Some(&ground) = lock().get(&hex) {
            return ground;
        }
        let ground = ground_in(&self.layout, &self.alternates, hex);
        let mut grounds = lock();
        if grounds.len() >= MEMO {
            grounds.clear();
        }
        grounds.insert(hex, ground);
        ground
    }

    /// The zone of `hex`.
    fn zone_of(&self, hex: Hex) -> Option<usize> {
        self.ground_of(hex).map(|ground| self.hosts[ground].0)
    }

    /// The ground of the block column `(x, z)` (its zone's index, a zone's alternates after the
    /// zones), its borders warped as the client's ([`ZoneLayout::column_hex`]).
    #[must_use]
    pub fn ground_at(&self, x: i32, z: i32) -> Option<usize> {
        self.ground_of(self.layout.column_hex(x, z))
    }

    /// The zone of the block column `(x, z)`, its borders warped as the client's
    /// ([`ZoneLayout::column_hex`]).
    #[must_use]
    pub fn zone_at(&self, x: i32, z: i32) -> Option<usize> {
        self.zone_of(self.layout.column_hex(x, z))
    }

    /// The biome of the ground of the block column `(x, z)`, if it holds natural ground.
    #[must_use]
    pub fn biome_at(&self, x: i32, z: i32) -> Option<Biome> {
        let ground = self.ground_at(x, z)?;
        (!matches!(self.grounds[ground], ZoneLand::Bare)).then(|| self.hosts[ground].1)
    }

    /// The cells of the ground `ground`: its biome's.
    pub(super) fn cells(&self, ground: usize) -> Cells {
        Cells::of(&self.hosts[ground].1.row().ground)
    }

    /// The top natural cell of the block column `(x, z)`, its `y` and whether it is its biome's
    /// grass or dirt, as a seed of surface ore needs.
    #[must_use]
    pub fn natural_top(&self, x: i32, z: i32) -> Option<(i32, bool)> {
        let ground = self.ground_at(x, z)?;
        let cells = match &self.grounds[ground] {
            ZoneLand::Bare => return None,
            ZoneLand::Islands(_, cells) | ZoneLand::Slab(_, cells) | ZoneLand::Shaped(_, cells) => {
                *cells
            }
        };
        let &(y, top) = self.column(x, z).last()?;
        Some((y, top == cells.grass || top == cells.dirt))
    }

    /// Whether a pond plate covers the block column `(x, z)`: no ore, tree, rock or lot stands
    /// on its top (OBSERVED, notes/sky/gen-highlands_lakes.md §7).
    #[must_use]
    pub fn plated(&self, x: i32, z: i32) -> bool {
        match self
            .ground_at(x, z)
            .map(|ground| (ground, &self.grounds[ground]))
        {
            Some((ground, ZoneLand::Shaped(shape, _))) => shape.plated(self, ground, x, z),
            _ => false,
        }
    }

    /// The natural cells of the block column `(x, z)` that are not air, rising.
    #[must_use]
    pub fn column(&self, x: i32, z: i32) -> Vec<(i32, Cell)> {
        let Some(ground) = self.ground_at(x, z) else {
            return Vec::new();
        };
        match &self.grounds[ground] {
            ZoneLand::Bare => Vec::new(),
            ZoneLand::Slab(slab, cells) => self.slab_column(slab, cells, ground, x, z),
            ZoneLand::Islands(islands, cells) => self.islands_column(islands, cells, ground, x, z),
            ZoneLand::Shaped(shape, _) => shape.column(self, ground, x, z),
        }
    }

    /// The cells of `slab` of the ground `ground`, in `cells`, at the block column `(x, z)`.
    pub(super) fn slab_column(
        &self,
        slab: &Slab,
        cells: &Cells,
        ground: usize,
        x: i32,
        z: i32,
    ) -> Vec<(i32, Cell)> {
        let piece = self.slab_piece(slab, ground, x, z);
        (piece.bottom..=piece.top)
            .map(|y| (y, piece.cell(y, cells)))
            .collect()
    }

    /// The cells of the islands `islands` of the ground `ground`, in `cells`, at the block column
    /// `(x, z)`: where two meet, the higher top's.
    pub(super) fn islands_column(
        &self,
        islands: &Islands,
        cells: &Cells,
        ground: usize,
        x: i32,
        z: i32,
    ) -> Vec<(i32, Cell)> {
        let mut pieces: Vec<Piece> = self
            .islands_near(ground, islands, x, z)
            .iter()
            .filter_map(|island| island_piece(islands, island, self.seed, x, z))
            .collect();
        pieces.sort_unstable_by_key(|piece| std::cmp::Reverse(piece.top));
        let mut out: Vec<(i32, Cell)> = Vec::new();
        for piece in pieces {
            let below = out.last().map_or(i32::MAX, |&(y, _)| y);
            for y in (piece.bottom..=piece.top.min(below - 1)).rev() {
                out.push((y, piece.cell(y, cells)));
            }
        }
        out.reverse();
        out
    }

    /// The islands of `ground` whose outline may reach the block column `(x, z)`.
    fn islands_near(&self, ground: usize, islands: &Islands, x: i32, z: i32) -> Vec<Island> {
        let grid = islands.grid.max(1);
        let reach = farthest(islands).ceil() as i32;
        let square = |v: i32| v.div_euclid(grid);
        let (px, pz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
        let mut near = Vec::new();
        for gx in square(x - reach)..=square(x + reach) {
            for gz in square(z - reach)..=square(z + reach) {
                for island in self.square(ground, islands, gx, gz).iter() {
                    let (dx, dz) = (px - island.centre[0], pz - island.centre[1]);
                    if dx * dx + dz * dz <= island.reach * island.reach {
                        near.push(island.clone());
                    }
                }
            }
        }
        near
    }

    /// The islands of `ground` centred in the square `(gx, gz)`.
    fn square(&self, ground: usize, islands: &Islands, gx: i32, gz: i32) -> Islanded {
        let lock = || self.squares.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = lock().get(&(ground, gx, gz)) {
            return Arc::clone(found);
        }
        let salt = mix(self.seed ^ mix(ground as u64 ^ 0x15_1A4D));
        let candidates = |gx: i32, gz: i32| candidates(islands, salt, gx, gz);
        let mut around = Vec::new();
        for ax in gx - 1..=gx + 1 {
            for az in gz - 1..=gz + 1 {
                around.extend(candidates(ax, az));
            }
        }
        let spacing = islands.spacing * islands.spacing;
        let kept: Islanded = candidates(gx, gz)
            .into_iter()
            .filter(|c| {
                !around.iter().any(|o| {
                    let (dx, dz) = (o.at[0] - c.at[0], o.at[1] - c.at[1]);
                    o.priority > c.priority && dx * dx + dz * dz < spacing
                })
            })
            .filter(|c| {
                // Whole blocks of a world's width: the conversions are exact.
                let at = c.at.map(|v| v.floor() as i32);
                self.ground_at(at[0], at[1]) == Some(ground)
            })
            .map(|c| island(islands, ground, c))
            .collect();
        let mut squares = lock();
        if squares.len() >= MEMO {
            squares.clear();
        }
        squares.insert((ground, gx, gz), Arc::clone(&kept));
        kept
    }

    /// How far inside its ground the block column `(x, z)` lies, in blocks: its test point moved
    /// back by the borders' warp there, then its distance to the nearest straight border with a
    /// cell of another ground (an alternate's hex its own ground).
    #[must_use]
    pub fn inside_at(&self, x: i32, z: i32) -> f64 {
        self.ground_at(x, z)
            .map_or(0.0, |ground| self.inside(ground, x, z))
    }

    /// The slab's piece of `ground` at the block column `(x, z)`.
    fn slab_piece(&self, slab: &Slab, ground: usize, x: i32, z: i32) -> Piece {
        let seed = mix(self.seed ^ mix(ground as u64 ^ 0x51AB));
        let noise = |salt: u64, wave: f64| fractal(mix(seed ^ salt), x, z, wave);
        // Small and whole after the rounding: the conversions are exact.
        let top = (slab.top + slab.relief[0] * noise(1, slab.relief[1])).round() as i32;
        let inside = self.inside(ground, x, z);
        let bowl =
            (slab.edge + inside.min(slab.steep) + slab.slope * (inside - slab.steep).max(0.0))
                .min(slab.deepest);
        // The ragged noise squared, its sign kept: mostly small, with spikes.
        let ragged = noise(2, slab.ragged[1]);
        let thickness = bowl * (1.0 + slab.swell[0] * noise(5, slab.swell[1]))
            + slab.ragged[0] * ragged * ragged.abs();
        let thickness = (thickness.round() as i32).clamp(1, slab.thickest);
        let [least, most, middle, spread] = slab.grass;
        let grass = (middle + spread * noise(3, slab.relief[1] / 2.0)).round();
        let grass = (grass.clamp(least, most) as i32).min(thickness);
        let dirt = patch(&slab.dirt, mix(seed ^ 4), x, z).min(grass);
        let top = top.max(slab.floor);
        Piece {
            top,
            bottom: (top - thickness + 1).max(slab.floor),
            grass,
            dirt,
        }
    }

    /// How far inside `ground` the block column `(x, z)` lies, in blocks: its test point
    /// ([`ZoneLayout::column_point`]) moved back by the borders' warp there, then its distance to
    /// the nearest straight bisector between its cell's site and the site of a cell of another
    /// ground. 0 where the two disagree.
    fn inside(&self, ground: usize, x: i32, z: i32) -> f64 {
        let [cx, cz] = self.layout.column_point(x, z);
        let [wx, wz] = crate::zones::warp(cx, cz);
        let (qx, qz) = (cx - (wx - cx), cz - (wz - cz));
        let hex = self.layout.cell_at(qx, qz);
        if self.ground_of(hex) != Some(ground) {
            return 0.0;
        }
        let [sx, sz] = self.layout.site(hex).map(f64::from);
        let (px, pz) = (f64::from(qx), f64::from(qz));
        let squared = |dx: f64, dz: f64| dx * dx + dz * dz;
        let own = squared(px - sx, pz - sz);
        hex.ring(1)
            .into_iter()
            .chain(hex.ring(2))
            .filter(|&other| self.ground_of(other) != Some(ground))
            .map(|other| {
                let [ox, oz] = self.layout.site(other).map(f64::from);
                let theirs = squared(px - ox, pz - oz);
                (theirs - own) / (2.0 * squared(ox - sx, oz - sz).sqrt())
            })
            .fold(f64::INFINITY, f64::min)
            .max(0.0)
            .min(f64::from(i32::MAX))
    }
}

impl OreGround for Land {
    fn tier(&self) -> ZoneLevel {
        self.recipe.tier
    }

    fn lists(&self, layer: &OreLayer, x: i32, z: i32) -> bool {
        self.zone_at(x, z)
            .is_some_and(|zone| (self.ore[zone].iter()).any(|held| std::ptr::eq(*held, layer)))
    }

    fn layers_near(&self, x: i32, z: i32) -> Vec<&'static OreLayer> {
        let home = Hex::at(x as f32, z as f32, self.layout.hex_size());
        layers_around(home, |hex| self.zone_of(hex), &self.ore)
    }

    /// A surface seed on a column's top natural cell where it is grass or dirt: no other seed
    /// stands on the islands (OBSERVED, every node on a top surface).
    fn anchor(&self, kind: &NodeKind, _draw: u64, x: i32, z: i32) -> Option<i32> {
        if kind.place != Place::Surface {
            return None;
        }
        let (y, natural) = self.natural_top(x, z)?;
        (natural && !self.plated(x, z)).then_some(y)
    }

    /// The share of its file's `ore` row of the column's ground's biome and `layer`, 1 without
    /// one: the Skylands' (data/adventure2/skylands.yaml `ore`).
    fn rate_scale(&self, layer: &OreLayer, x: i32, z: i32) -> f64 {
        let own = super::super::ore::GroundOre::of(&self.recipe).zip(self.biome_at(x, z));
        own.and_then(|(own, biome)| own.row(biome, layer))
            .map_or(1.0, |row| row.scale)
    }

    fn most_rate_scale(&self) -> f64 {
        let own = super::super::ore::GroundOre::of(&self.recipe);
        own.map_or(1.0, super::super::ore::GroundOre::most)
    }

    fn extra_mix(&self, layer: &OreLayer, x: i32, z: i32) -> &[super::super::ore::MixIn] {
        let own = super::super::ore::GroundOre::of(&self.recipe).zip(self.biome_at(x, z));
        own.and_then(|(own, biome)| own.row(biome, layer))
            .map_or(&[], |row| &row.mix_add)
    }
}

/// A candidate centre: where it lies and its priority.
struct Candidate {
    at: [f64; 2],
    priority: u64,
    seed: u64,
}

/// A draw of `seed` in 0 to 1: the top 53 bits, which an f64 holds exactly.
fn unit(seed: u64) -> f64 {
    (seed >> 11) as f64 / (1u64 << 53) as f64
}

/// The slots a square's candidates are drawn in (ours): each holds one with the chance
/// `grid² / per / SLOTS`, so a square holds a binomial count, near enough a Poisson one, of mean
/// `grid² / per`.
const SLOTS: u64 = 64;

/// The candidate centres of the square `(gx, gz)`, each anywhere in it.
fn candidates(islands: &Islands, salt: u64, gx: i32, gz: i32) -> Vec<Candidate> {
    let square = mix(salt ^ mix((gx as u64) ^ mix(gz as u64 ^ 0xC4)));
    let grid = f64::from(islands.grid.max(1));
    let chance = grid * grid / islands.per.max(1.0) / SLOTS as f64;
    (0..SLOTS)
        .map(|slot| mix(square ^ mix(slot ^ 0xD0)))
        .filter(|&seed| unit(seed) < chance)
        .map(|seed| Candidate {
            at: [
                f64::from(gx) * grid + unit(mix(seed ^ 1)) * grid,
                f64::from(gz) * grid + unit(mix(seed ^ 2)) * grid,
            ],
            priority: mix(seed ^ 3),
            seed,
        })
        .collect()
}

/// The value at the draw `u` (0 to 1) of the percentiles `table` (0th, 10th, ..., 100th),
/// between them in a line.
pub(crate) fn percentile(table: &[f64; 11], u: f64) -> f64 {
    let at = (u * 10.0).clamp(0.0, 10.0);
    // 0 to 9: the conversion is exact.
    let i = (at.floor() as usize).min(9);
    let t = at - i as f64;
    table[i] + (table[i + 1] - table[i]) * t
}

/// The farthest an island of `islands` reaches from its centre: the largest area's disc bent
/// by all six harmonic weights at their most and by the noise.
fn farthest(islands: &Islands) -> f64 {
    let radius = (islands.area[10] / std::f64::consts::PI).sqrt();
    radius * (1.0 + 6.0 * islands.lobes) * (1.0 + islands.bend[0]) + 1.0
}

/// The island of the candidate `c` in `zone`.
fn island(islands: &Islands, zone: usize, c: Candidate) -> Island {
    let draw = |salt: u64| unit(mix(c.seed ^ salt));
    let area = percentile(&islands.area, draw(10));
    let level = percentile(&islands.level, draw(11));
    let harmonics = std::array::from_fn(|k| {
        let weight = |salt: u64| (2.0 * draw(salt) - 1.0) * islands.lobes;
        [weight(20 + k as u64), weight(30 + k as u64)]
    });
    // The bent disc's area is π r² (1 + half the harmonics' squares): its radius for the area.
    let squares: f64 = harmonics
        .iter()
        .map(|[c, s]: &[f64; 2]| c * c + s * s)
        .sum();
    let radius = (area / std::f64::consts::PI / (1.0 + squares / 2.0)).sqrt();
    let bend: f64 = harmonics
        .iter()
        .map(|[c, s]: &[f64; 2]| c.abs() + s.abs())
        .sum();
    Island {
        zone,
        centre: c.at,
        radius,
        reach: radius * (1.0 + bend) * (1.0 + islands.bend[0]) + 1.0,
        harmonics,
        level,
        seed: c.seed,
    }
}

/// `island`'s piece at the block column `(x, z)`, if its outline holds the column.
fn island_piece(islands: &Islands, island: &Island, seed: u64, x: i32, z: i32) -> Option<Piece> {
    let (dx, dz) = (
        f64::from(x) + 0.5 - island.centre[0],
        f64::from(z) + 0.5 - island.centre[1],
    );
    let away = (dx * dx + dz * dz).sqrt();
    let seed = mix(seed ^ island.seed ^ island.zone as u64);
    let noise = |salt: u64, wave: f64| fractal(mix(seed ^ salt), x, z, wave);
    // The direction's cosine and sine, then those of 2, 3 and 4 times its angle.
    let (u, v) = if away > 0.0 {
        (dx / away, dz / away)
    } else {
        (1.0, 0.0)
    };
    let (mut cos, mut sin) = (u, v);
    let mut lobes = 0.0;
    for [wc, ws] in island.harmonics {
        (cos, sin) = (cos * u - sin * v, sin * u + cos * v);
        lobes += wc * cos + ws * sin;
    }
    let edge = island.radius * (1.0 + lobes) * (1.0 + islands.bend[0] * noise(1, islands.bend[1]));
    if away >= edge {
        return None;
    }
    // Columns in from the edge: small and whole, so the conversion is exact.
    let from_edge = ((edge - away).floor() as i32).max(0);
    let rim = match from_edge {
        0 => islands.rim[0],
        1 => islands.rim[1],
        _ => 0,
    };
    let top = (island.level + islands.relief[0] * noise(2, islands.relief[1])).round() as i32 - rim;
    let base = islands.thickness[from_edge.min(4) as usize];
    let lumps = (islands.lumps[0] * noise(3, islands.lumps[1])).round() as i32;
    // Its lumps grow in with the thickness, so the thinnest rim stays thin.
    let lumps = lumps * base.min(islands.thickness[4]) / islands.thickness[4].max(1);
    let thickness = (base + lumps).clamp(1, islands.thickest);
    let [least, most, share, spread] = islands.grass;
    let grass = (f64::from(thickness) * share + spread * noise(4, islands.relief[1])).round();
    let grass = (grass.clamp(least, most) as i32).min((thickness - 1).max(1));
    let dirt = patch(&islands.dirt, mix(seed ^ 5), x, z).min(grass);
    let top = top.max(islands.floor);
    Some(Piece {
        top,
        bottom: (top - thickness + 1).max(islands.floor),
        grass,
        dirt,
    })
}

/// How deep the dirt of `patches` runs at the block column `(x, z)`: 0 outside a patch, else
/// deeper towards its middle.
fn patch(patches: &Patches, seed: u64, x: i32, z: i32) -> i32 {
    let n = fractal(seed, x, z, patches.wave);
    if n <= patches.level {
        return 0;
    }
    let into = (n - patches.level) / (1.0 - patches.level).max(f64::EPSILON);
    // Within 1 and the depth: the conversion is exact.
    ((into * f64::from(patches.depth)).ceil() as i32).clamp(1, patches.depth.max(1))
}
