//! The wg2probe sample of a path (design wg2 6.2; `wg2probe trvd` in /dev/shm/wg2/tools): the
//! tiers of the official columns whose recipe lists the path, seeds `7919 (k + 1) ^ 0x5EED0000`,
//! the path's hexes walked breadth first in patches from an Lcg start, and in each hex the map
//! columns whose centre lies in it and 90 % of whose block columns are the path's, as many as the
//! quota; their cells read as trvd streams them (`AdventureGround::column`). No dungeons, lots or
//! events; no decorations but where the caller reads them from an install, as `wg2probe trvd`
//! (else as `wg2probe trvd --no-decor`).

use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use libretrv_content::kiwi::Cell;

use crate::adventure::{AdventureGround, Decorations};
use crate::columns::{COLUMN_EDGE, ShellTemplate};
use crate::worlds::{Recipe, TierWorld, ZoneLevel};
use crate::zones::Hex;

/// The share of a map column's block columns its path holds for it to count (the toolkit's).
const PURE_SHARE: f64 = 0.9;

/// The block columns of a map column.
pub(crate) const BLOCK_COLUMNS: usize = (COLUMN_EDGE * COLUMN_EDGE) as usize;

/// How much of a path a sample takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// 4 map columns from each of 2 seeds: enough for the rules every column keeps, cheap enough
    /// for every `cargo test`.
    Quick,
    /// wg2probe's sample with at least 1,024 map columns (256 a seed) and at most 6,000, from 4
    /// seeds: `TRV_BIOME_FULL=1`, once per unit.
    Full,
}

impl Mode {
    /// Full under `TRV_BIOME_FULL=1`, else quick.
    pub(crate) fn from_env() -> Self {
        if std::env::var("TRV_BIOME_FULL").is_ok_and(|v| v == "1") {
            Self::Full
        } else {
            Self::Quick
        }
    }

    fn seeds(self) -> u32 {
        match self {
            Self::Quick => 2,
            Self::Full => 4,
        }
    }

    /// The map columns a seed takes for a path of `official` pure official map columns (wg2probe's
    /// `--min 1024 --max 6000`).
    fn quota(self, official: usize) -> usize {
        match self {
            Self::Quick => 4,
            Self::Full => official.clamp(1_024, 6_000).div_ceil(4),
        }
    }
}

/// A run of equal cells in a block column, `low` to `high` inclusive: equal by kind and material
/// value (the low 24 bits of the data), as the toolkit's stores keep them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Run {
    pub(crate) low: u8,
    pub(crate) high: u8,
    pub(crate) cell: Cell,
}

impl Run {
    /// Its material value.
    pub(crate) fn value(&self) -> u32 {
        self.cell.data & 0x00FF_FFFF
    }
}

/// A sampled map column.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MapColumn {
    pub(crate) origin: [i32; 2],
    /// Every block column's runs, bottom up, one after another; block column `i = lx * 16 + lz`
    /// holds `runs[starts[i]..starts[i + 1]]`.
    runs: Vec<Run>,
    starts: Vec<u32>,
    /// Whether each block column counts: its path's, and not left out by the fixture.
    pub(crate) own: [bool; BLOCK_COLUMNS],
}

impl MapColumn {
    /// The map column at `origin` whose block column `i` holds `cells(i)` (bottom up, kind 0 air),
    /// `own(i)` whether it counts.
    pub(crate) fn of(
        origin: [i32; 2],
        cells: impl Fn(usize) -> Vec<Cell>,
        own: impl Fn(usize) -> bool,
    ) -> Self {
        let (mut runs, mut starts) = (Vec::new(), Vec::with_capacity(BLOCK_COLUMNS + 1));
        for i in 0..BLOCK_COLUMNS {
            starts.push(runs.len() as u32);
            let first = runs.len();
            let mut last_air = true;
            for (y, cell) in cells(i).into_iter().enumerate() {
                if cell.kind == 0 {
                    last_air = true;
                    continue;
                }
                // A column is 256 cells high: the conversion is exact.
                let y = y as u8;
                let same = |run: &Run| {
                    run.cell.kind == cell.kind && run.value() == cell.data & 0x00FF_FFFF
                };
                let open = runs.len() > first && !last_air;
                match runs.last_mut() {
                    Some(run) if open && same(run) => run.high = y,
                    _ => runs.push(Run {
                        low: y,
                        high: y,
                        cell,
                    }),
                }
                last_air = false;
            }
        }
        starts.push(runs.len() as u32);
        Self {
            origin,
            runs,
            starts,
            own: std::array::from_fn(own),
        }
    }

    /// The runs of block column `i`.
    pub(crate) fn runs(&self, i: usize) -> &[Run] {
        &self.runs[self.starts[i] as usize..self.starts[i + 1] as usize]
    }

    /// The world block column of block column `i`.
    pub(crate) fn at(&self, i: usize) -> [i32; 2] {
        let edge = COLUMN_EDGE as usize;
        [
            self.origin[0] + (i / edge) as i32,
            self.origin[1] + (i % edge) as i32,
        ]
    }
}

/// A sampled world.
pub(crate) struct World {
    pub(crate) tier: u8,
    pub(crate) seed: u32,
    pub(crate) ground: AdventureGround,
    pub(crate) columns: Vec<MapColumn>,
}

/// A path's sample.
pub(crate) struct Sample {
    /// The path's last part (`giantlands_01`).
    pub(crate) path: String,
    pub(crate) worlds: Vec<World>,
}

impl Sample {
    /// Its map columns world by world.
    pub(crate) fn columns(&self) -> Vec<&[MapColumn]> {
        self.worlds.iter().map(|w| w.columns.as_slice()).collect()
    }
}

/// wg2probe's Lcg.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = (self.0)
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
}

/// The sample of the path whose last part is `name`, from the official columns' `tiers` and
/// `official` pure map columns (OBSERVED, its fixture's), in `mode`; `excluded(ground, x, z)`
/// leaves block columns out of the metrics.
///
/// # Panics
///
/// When no tier's recipe holds the path.
pub(crate) fn take(
    name: &str,
    tiers: &[u8],
    official: usize,
    mode: Mode,
    excluded: &(dyn Fn(&AdventureGround, i32, i32) -> bool + Sync),
    decorations: Option<&std::sync::Arc<Decorations>>,
) -> Sample {
    let recipes: Vec<(u8, Vec<String>)> = ZoneLevel::all()
        .map(|t| {
            let recipe = Recipe::newest(t);
            (
                t.get(),
                recipe.zones.iter().map(|z| z.biome_path()).collect(),
            )
        })
        .collect();
    let holds = |path: &String| path.rsplit('/').next() == Some(name);
    let mut tiers: Vec<u8> = (tiers.iter().copied())
        .filter(|&t| {
            recipes
                .iter()
                .any(|(rt, ps)| *rt == t && ps.iter().any(holds))
        })
        .collect();
    if tiers.is_empty() {
        tiers = (recipes.iter())
            .filter(|(_, ps)| ps.iter().any(holds))
            .map(|(t, _)| *t)
            .take(3)
            .collect();
    }
    assert!(!tiers.is_empty(), "no trvd tier holds {name}");
    let quota = mode.quota(official);
    let worlds = (0..mode.seeds())
        .map(|k| {
            let tier = tiers[k as usize % tiers.len()];
            let seed = 7_919u32.wrapping_mul(k + 1) ^ 0x5EED_0000;
            let level = ZoneLevel::new(tier).expect("a recipe's tier");
            let mut ground =
                AdventureGround::new(TierWorld::new(level, seed), ShellTemplate::blank())
                    .expect("the ground of a recipe's world");
            if let Some(decorations) = decorations {
                ground = ground.with_decorations(std::sync::Arc::clone(decorations));
            }
            let columns = world_columns(&ground, name, seed, quota, excluded);
            World {
                tier,
                seed,
                ground,
                columns,
            }
        })
        .collect();
    Sample {
        path: name.to_owned(),
        worlds,
    }
}

/// The map columns `ground` gives the path `name`: wg2probe's pick, then the cells.
fn world_columns(
    ground: &AdventureGround,
    name: &str,
    seed: u32,
    quota: usize,
    excluded: &(dyn Fn(&AdventureGround, i32, i32) -> bool + Sync),
) -> Vec<MapColumn> {
    let zone_paths: Vec<String> = (ground.recipe().zones.iter())
        .map(|z| z.biome_path())
        .collect();
    let Some(path) = (zone_paths.iter()).find(|p| p.rsplit('/').next() == Some(name)) else {
        return Vec::new();
    };
    let layout = ground.layout();
    let size = layout.hex_size();
    let ours = |hex: Hex| layout.zone_of(hex).is_some_and(|z| zone_paths[z] == *path);
    let hexes: Vec<Hex> = (0..=40u32)
        .flat_map(|ring| {
            if ring == 0 {
                vec![Hex::ORIGIN]
            } else {
                Hex::ORIGIN.ring(ring)
            }
        })
        .filter(|&hex| ours(hex))
        .collect();
    // Contiguous patches, as a player's exploration gives them: breadth first over the path's
    // hexes from a random start, a new random start when a patch runs out.
    let mut rng = Lcg(u64::from(seed) ^ 0x9E37_79B9_7F4A_7C15 ^ (path.len() as u64) << 40);
    let set: HashSet<(i32, i32)> = hexes.iter().map(|h| (h.q, h.r)).collect();
    let steps = Hex::ORIGIN.ring(1);
    let mut seen: HashSet<(i32, i32)> = HashSet::new();
    let mut ordered = Vec::with_capacity(hexes.len());
    while ordered.len() < hexes.len() {
        let rest: Vec<Hex> = (hexes.iter().copied())
            .filter(|h| !seen.contains(&(h.q, h.r)))
            .collect();
        let start = rest[(rng.next() as usize) % rest.len()];
        let mut queue = VecDeque::from([start]);
        seen.insert((start.q, start.r));
        while let Some(h) = queue.pop_front() {
            ordered.push(h);
            for s in &steps {
                let n = Hex::new(h.q + s.q, h.r + s.r);
                if set.contains(&(n.q, n.r)) && seen.insert((n.q, n.r)) {
                    queue.push_back(n);
                }
            }
        }
    }
    // Each hex's map columns whose centre lies in it, the pure ones, in wg2probe's order.
    let mut picks: Vec<([i32; 2], [bool; BLOCK_COLUMNS])> = Vec::new();
    'hexes: for hex in ordered {
        let [cx, cz] = hex.centre(size);
        let reach = size[0].max(size[1]) * 1.2 + 32.0;
        let edge = |v: f32, up: bool| {
            let v = v / 16.0;
            // Within a world's coordinates: the conversions are exact.
            (if up { v.ceil() } else { v.floor() }) as i32 * 16
        };
        let (x0, x1) = (edge(cx - reach, false), edge(cx + reach, true));
        let (z0, z1) = (edge(cz - reach, false), edge(cz + reach, true));
        for ox in (x0..=x1).step_by(16) {
            for oz in (z0..=z1).step_by(16) {
                if layout.warped_cell_at(ox as f32 + 8.0, oz as f32 + 8.0) != hex {
                    continue;
                }
                let theirs: [bool; BLOCK_COLUMNS] = std::array::from_fn(|i| {
                    let (lx, lz) = ((i / 16) as i32, (i % 16) as i32);
                    let zone = ground.zone_at(ox + lx, oz + lz).unwrap_or(0);
                    zone_paths[zone] == *path
                });
                let share = theirs.iter().filter(|&&t| t).count() as f64 / 256.0;
                if share >= PURE_SHARE {
                    picks.push(([ox, oz], theirs));
                    if picks.len() >= quota {
                        break 'hexes;
                    }
                }
            }
        }
    }
    // The columns, a few threads at a time.
    let next = AtomicUsize::new(0);
    let made: Mutex<Vec<(usize, MapColumn)>> = Mutex::new(Vec::with_capacity(picks.len()));
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&(origin, theirs)) = picks.get(at) else {
                        break;
                    };
                    let column = ground.column(origin).expect("a map column of the ground");
                    let cells = |i: usize| {
                        let (lx, lz) = (i / 16, i % 16);
                        (0..256)
                            .map(|y| column.cell(lx, y, lz).unwrap_or(crate::AIR_CELL))
                            .collect()
                    };
                    let own = |i: usize| {
                        let [x, z] = [origin[0] + (i / 16) as i32, origin[1] + (i % 16) as i32];
                        theirs[i] && !excluded(ground, x, z)
                    };
                    let map = MapColumn::of(origin, cells, own);
                    made.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push((at, map));
                }
            });
        }
    });
    let mut made = made
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    made.sort_by_key(|(at, _)| *at);
    made.into_iter().map(|(_, map)| map).collect()
}
