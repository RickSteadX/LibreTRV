//! The Dragonfire Peaks' own tests (design wg2 sections 6.3 and 9): the capture's rules and
//! distributions its fixture keeps (tests/fixtures/biome_acceptance/dragon.yaml), measured as the
//! unit's dragon_check.py measures them (notes/wg2/tools/units/dragon), the cavern floor of the
//! Volcanic Fields as a level, and where the Dragon's Teeth's cover starts.

use std::collections::{HashMap, HashSet, VecDeque};

use super::relief::{Ranked, Term};
use crate::adventure::AdventureGround;
use crate::adventure::shapes::data::Soil;
use crate::adventure::shapes::harness::fixture::PathRows;
use crate::adventure::shapes::harness::metrics::Metrics;
use crate::adventure::shapes::harness::sample::{BLOCK_COLUMNS, MapColumn, Run, Sample};
use crate::adventure::shapes::harness::{self, Extra};
use crate::adventure::shapes::toolbox::soil;
use crate::adventure::tests::ground;
use crate::zones::Hex;

/// The ground's kinds: dirt, grass, stone, bedrock, ore, the floor's layer (dragon_check's).
const TERRAIN: [u16; 6] = [1, 2, 3, 15, 27, 35];

/// The kinds that leave a column out of the soil tree's count: structures, lava, colour blocks
/// (dragon_check's soil count).
const OFF_SOIL: [u16; 7] = [6, 21, 23, 50, 51, 67, 69];

/// The cover's colour blocks, and lava's still and flowing kinds.
const COLOUR: u16 = 21;
const LAVA: [u16; 2] = [67, 69];

/// The pillar lattice's slots and hexagon (survey-dragon 3.3; ember.rs keeps the same).
const SLOTS: [[f64; 2]; 6] = [
    [20.75, 25.0],
    [20.75, 58.333],
    [45.75, 8.333],
    [58.25, 50.0],
    [70.75, 8.333],
    [70.75, 41.667],
];
const HEX: f64 = 25.0 / 3.0;

/// A block column as dragon_check reads it.
struct Col {
    /// The highest ground cell, and the cover's colour cells straight on it.
    nt: i32,
    cover: i32,
    /// The ground cell at `nt`: kind and material.
    top: (u16, u32),
    /// The lava's runs, low and high.
    lava: Vec<[i32; 2]>,
    /// The ground's and the cover's runs, merged where they touch, bottom up.
    runs: Vec<[i32; 2]>,
    /// Grass and dirt from the top down, where the top is grass and no structure, lava or colour
    /// block lies in the column.
    soil: Option<i32>,
}

impl Col {
    fn of(runs: &[Run]) -> Option<Self> {
        let ground = |run: &&Run| TERRAIN.contains(&run.cell.kind);
        let top_run = runs.iter().filter(ground).max_by_key(|run| run.high)?;
        let nt = i32::from(top_run.high);
        let mut cover = 0;
        while (runs.iter()).any(|r| {
            r.cell.kind == COLOUR
                && (i32::from(r.low)..=i32::from(r.high)).contains(&(nt + 1 + cover))
        }) {
            cover += 1;
        }
        let lava: Vec<[i32; 2]> = (runs.iter())
            .filter(|r| LAVA.contains(&r.cell.kind))
            .map(|r| [i32::from(r.low), i32::from(r.high)])
            .collect();
        let mut merged: Vec<[i32; 2]> = Vec::new();
        for run in runs
            .iter()
            .filter(|r| TERRAIN.contains(&r.cell.kind) || r.cell.kind == COLOUR)
        {
            let (low, high) = (i32::from(run.low), i32::from(run.high));
            match merged.last_mut() {
                Some(last) if last[1] + 1 >= low => last[1] = last[1].max(high),
                _ => merged.push([low, high]),
            }
        }
        let plain = !runs.iter().any(|r| OFF_SOIL.contains(&r.cell.kind));
        let soil = (plain && top_run.cell.kind == 2).then(|| {
            let mut y = nt;
            while (runs.iter()).any(|r| {
                matches!(r.cell.kind, 1 | 2) && (i32::from(r.low)..=i32::from(r.high)).contains(&y)
            }) {
                y -= 1;
            }
            nt - y
        });
        Some(Self {
            nt,
            cover,
            top: (top_run.cell.kind, top_run.value()),
            lava,
            runs: merged,
            soil,
        })
    }

    fn lava_in(&self, low: i32, high: i32) -> bool {
        self.lava.iter().any(|&[l, h]| l <= high && h >= low)
    }

    /// A pillar's stone (3:0) on top, at 74 or higher.
    fn pillar(&self) -> bool {
        self.top == (3, 0) && self.nt >= 74
    }

    /// Lava over the natural top.
    fn surface_lava(&self) -> bool {
        self.lava.iter().any(|&[_, h]| h > self.nt)
    }

    /// The gap under the run that holds the natural top: the floor's top and the roof's bottom.
    fn gap(&self) -> Option<[i32; 2]> {
        let top = self
            .runs
            .iter()
            .position(|r| r[0] <= self.nt && self.nt <= r[1])?;
        let below = self.runs[..top].last()?;
        Some([below[1], self.runs[top][0]])
    }
}

/// `n` of `of` in percent.
fn pct(n: usize, of: usize) -> f64 {
    if of == 0 {
        0.0
    } else {
        100.0 * n as f64 / of as f64
    }
}

/// The value at the share `q` of `values`, as dragon_check takes it.
fn quantile(mut values: Vec<i32>, q: f64) -> f64 {
    values.sort_unstable();
    // An index within the list: the conversion is exact.
    values
        .get(((q * values.len() as f64) as usize).min(values.len().saturating_sub(1)))
        .map_or(0.0, |&v| f64::from(v))
}

/// The population standard deviation of `values`.
fn sd(values: &[i32]) -> f64 {
    let n = values.len().max(1) as f64;
    let mean = values.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
    (values
        .iter()
        .map(|&v| (f64::from(v) - mean).powi(2))
        .sum::<f64>()
        / n)
        .sqrt()
}

/// The shares of steps of 0, 1 and 2 between neighbours (+x, +z) of the plain `heights`.
fn steps(heights: &HashMap<[i32; 2], i32>, counts: &mut [usize; 4]) {
    for (&[x, z], &h) in heights {
        for next in [[x + 1, z], [x, z + 1]] {
            if let Some(&g) = heights.get(&next) {
                // A step of a few blocks: the conversion is exact.
                counts[((g - h).unsigned_abs() as usize).min(3)] += 1;
            }
        }
    }
}

/// A world's columns by block column.
fn columns(map: &[MapColumn]) -> HashMap<[i32; 2], Col> {
    let mut cols = HashMap::new();
    for column in map {
        for i in (0..BLOCK_COLUMNS).filter(|&i| column.own[i]) {
            if let Some(col) = Col::of(column.runs(i)) {
                cols.insert(column.at(i), col);
            }
        }
    }
    cols
}

/// Whether the block column `(x, z)` lies in a pillar slot's hexagon.
fn in_slot(x: i32, z: i32) -> bool {
    let wrap = |v: f64| (v + 50.0).rem_euclid(100.0) - 50.0;
    SLOTS.iter().any(|&[cx, cz]| {
        let (dx, dz) = (wrap(f64::from(x) - cx), wrap(f64::from(z) - cz));
        dz.abs().max(dx.abs() + dz.abs() / 2.0) <= HEX
    })
}

/// The Dragonfire Peaks' metrics: survey-dragon section 8's, over the sample's columns.
struct Dragon;

impl Extra for Dragon {
    fn metrics(&self, sample: &Sample, _: &PathRows) -> Metrics {
        let worlds: Vec<HashMap<[i32; 2], Col>> = (sample.worlds.iter())
            .map(|world| columns(&world.columns))
            .collect();
        let all = || worlds.iter().flat_map(HashMap::iter);
        let n = all().count();
        let mut m = Metrics::default();

        // The soil tree: grass and dirt to its depth where nothing but ground lies.
        let on_tree: Vec<bool> = all()
            .filter_map(|(&[x, z], c)| Some(c.soil? == soil::depth(Soil::Tree, x, z)?))
            .collect();
        m.set(
            "soil_tree_exact_pct",
            [pct(on_tree.iter().filter(|&&on| on).count(), on_tree.len())],
        );

        // The plain's heights and steps, and the path's own.
        let plain: fn(&Col) -> bool = match sample.path.as_str() {
            "dragon01" => |c| c.lava.is_empty() && !c.pillar() && (60..=80).contains(&c.nt),
            "dragon02" => |c| c.lava.is_empty() && (60..=80).contains(&c.nt),
            _ => |c| !c.surface_lava() && (76..=96).contains(&c.nt),
        };
        let mut counts = [0; 4];
        let mut heights = Vec::new();
        for cols in &worlds {
            let h: HashMap<[i32; 2], i32> = (cols.iter())
                .filter(|(_, c)| plain(c))
                .map(|(&at, c)| (at, c.nt))
                .collect();
            steps(&h, &mut counts);
            heights.extend(h.values());
        }
        let pairs = counts.iter().sum();
        m.set("facet_sd", [sd(&heights)]);
        m.set("facet_steps", [0, 1, 2].map(|k| pct(counts[k], pairs)));
        match sample.path.as_str() {
            "dragon01" => ember(&mut m, &worlds, n),
            "dragon02" => teeth(&mut m, &worlds, n),
            _ => volcanic(&mut m, &worlds, n),
        }
        m
    }
}

/// The lava's level rule: of the columns with lava in `level - 1` to `level + 1`, the share whose
/// lava tops out at `level` over a bed at `level - 1`; and the channels' cover.
fn channels(m: &mut Metrics, worlds: &[HashMap<[i32; 2], Col>], n: usize, level: i32) {
    let wet: Vec<&Col> = (worlds.iter().flat_map(HashMap::values))
        .filter(|c| c.lava_in(level - 1, level + 1))
        .collect();
    let at_level = (wet.iter())
        .filter(|c| {
            let near = c.lava.iter().filter(|r| r[0] <= level + 1);
            let top = near.clone().map(|r| r[1]).max();
            let bed = near.map(|r| r[0] - 1).min();
            top == Some(level) && bed == Some(level - 1)
        })
        .count();
    m.set("lava_level_pct", [pct(at_level, wet.len())]);
    m.set("channel_cover_pct", [pct(wet.len(), n)]);
}

/// The Blazing Emberlands': the channels, and the pillars on their lattice.
fn ember(m: &mut Metrics, worlds: &[HashMap<[i32; 2], Col>], n: usize) {
    channels(m, worlds, n, 69);
    let pillars: Vec<([i32; 2], i32)> = (worlds.iter().flat_map(HashMap::iter))
        .filter(|(_, c)| c.pillar())
        .map(|(&at, c)| (at, c.nt))
        .collect();
    let in_hex = pillars.iter().filter(|([x, z], _)| in_slot(*x, *z)).count();
    m.set("pillar_in_hex_pct", [pct(in_hex, pillars.len())]);
    let tops: Vec<i32> = pillars.iter().map(|&(_, top)| top).collect();
    let mean = tops.iter().map(|&t| f64::from(t)).sum::<f64>() / tops.len().max(1) as f64;
    m.set("pillar_top_mean_sd", [mean, sd(&tops)]);
}

/// Dragon's Teeth's: the cover by height, the hills, the springs and the lenses.
fn teeth(m: &mut Metrics, worlds: &[HashMap<[i32; 2], Col>], n: usize) {
    let all = || worlds.iter().flat_map(HashMap::values);
    let share = |low: i32, high: i32, least: i32| {
        let band: Vec<&Col> = all().filter(|c| (low..=high).contains(&c.nt)).collect();
        pct(band.iter().filter(|c| c.cover >= least).count(), band.len())
    };
    m.set(
        "cover_share_66_71_72_77_78_83",
        [share(66, 71, 1), share(72, 77, 1), share(78, 83, 1)],
    );
    m.set("cover_spikes_78plus", [share(78, 255, 4)]);
    m.set(
        "ridge_share_ge_80",
        [pct(all().filter(|c| c.nt >= 80).count(), n)],
    );
    // The springs: 8-connected clusters of still lava over the natural top.
    let mut clusters = 0;
    for cols in worlds {
        let sources: HashSet<[i32; 2]> = (cols.iter())
            .filter(|(_, c)| c.surface_lava())
            .map(|(&at, _)| at)
            .collect();
        let mut seen = HashSet::new();
        for &start in &sources {
            if !seen.insert(start) {
                continue;
            }
            clusters += 1;
            let mut queue = VecDeque::from([start]);
            while let Some([x, z]) = queue.pop_front() {
                for (dx, dz) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (dx, dz))) {
                    let next = [x + dx, z + dz];
                    if sources.contains(&next) && seen.insert(next) {
                        queue.push_back(next);
                    }
                }
            }
        }
    }
    m.set(
        "source_clusters_per_10k",
        [1e4 * clusters as f64 / n.max(1) as f64],
    );
    let lenses: Vec<[i32; 2]> = (all().filter_map(Col::gap))
        .filter(|[floor, _]| (30..=70).contains(floor))
        .collect();
    m.set("lens_pct", [pct(lenses.len(), n)]);
    let q50 = |k: usize| quantile(lenses.iter().map(|gap| gap[k]).collect(), 0.5);
    let gaps = lenses
        .iter()
        .map(|[floor, roof]| roof - floor - 1)
        .collect();
    m.set(
        "lens_floor_roof_gap_q50",
        [q50(0), q50(1), quantile(gaps, 0.5)],
    );
}

/// The Volcanic Fields': the crust over the cavern, the groove, the ridges.
fn volcanic(m: &mut Metrics, worlds: &[HashMap<[i32; 2], Col>], n: usize) {
    channels(m, worlds, n, 49);
    let all = || worlds.iter().flat_map(HashMap::values);
    let crust: Vec<[i32; 2]> = (all().filter_map(Col::gap))
        .filter(|[floor, _]| *floor <= 70)
        .collect();
    let solid = all()
        .filter(|c| c.gap().is_none_or(|[floor, _]| floor > 70) && c.nt > 62)
        .count();
    m.set(
        "crust_solid_open_pct",
        [
            pct(crust.len(), n),
            pct(solid, n),
            pct(n - crust.len() - solid, n),
        ],
    );
    let q50 = |k: usize| quantile(crust.iter().map(|gap| gap[k]).collect(), 0.5);
    m.set("floor_roof_q50", [q50(0), q50(1)]);
    let runs = |k: usize| all().filter(|c| c.runs.len().min(3) == k).count();
    m.set("runs_share_1_2_3", [1, 2, 3].map(|k| pct(runs(k), n)));
    m.set(
        "ridge_share_ge_95",
        [pct(all().filter(|c| c.nt >= 95).count(), n)],
    );
}

#[test]
fn the_dragonfire_peaks_match_the_capture() {
    // Quick rows with every cargo test, all rows under TRV_BIOME_FULL=1 (design wg2 6.1).
    harness::check("dragon", &Dragon);
}

#[test]
fn the_volcanic_fields_cavern_floor_is_a_level_and_its_lava_groove_none() {
    // The spawner stands bodies on a lower level's floor without a look at its liquid: the
    // cavern's floor is one, a column over the lava groove has none.
    let g: AdventureGround = ground(8, 7);
    let fields: Vec<usize> = (g.recipe().zones.iter().enumerate())
        .filter(|(_, zone)| zone.biome_path() == "biome/dragon03")
        .map(|(index, _)| index)
        .collect();
    let hex = (1..30)
        .flat_map(|ring| Hex::ORIGIN.ring(ring))
        .find(|&hex| g.layout().zone_of(hex).is_some_and(|z| fields.contains(&z)))
        .expect("a Volcanic Fields zone in tier 8, seed 7");
    let [sx, sz] = g.layout().site(hex).map(|v| v as i32);
    let (mut floors, mut grooves) = (0, 0);
    for x in sx - 48..sx + 48 {
        for z in sz - 48..sz + 48 {
            if g.zone_at(x, z).is_none_or(|zone| !fields.contains(&zone)) {
                continue;
            }
            let lower = g.levels(x, z).lower;
            if g.cell(x, 49, z).kind == 67 {
                grooves += 1;
                assert_eq!(lower, None, "({x}, {z}) over the groove");
            } else if let Some(floor) = lower {
                floors += 1;
                let (on, over) = (g.cell(x, floor, z).kind, g.cell(x, floor + 1, z).kind);
                assert!(TERRAIN.contains(&on), "({x}, {z}) stands on ground");
                // Ore may stand on a void's floor.
                assert!(!matches!(over, 1..=3), "({x}, {z}) open over it: {over}");
            }
        }
    }
    assert!(
        floors > 1_000 && grooves > 100,
        "{floors} floors, {grooves} groove columns"
    );
}

/// The Dragon's Teeth's cover takes the natural top's own cell first (OBSERVED at the cover's
/// edges, notes wg2 f.md): a skin one thick leaves its column at the natural height the planners
/// read, one two thick a block over it.
#[test]
fn the_dragons_teeth_cover_starts_in_the_natural_tops_cell() {
    let g: AdventureGround = ground(8, 7);
    let teeth: Vec<usize> = (g.recipe().zones.iter().enumerate())
        .filter(|(_, zone)| zone.biome_path() == "biome/dragon02")
        .map(|(index, _)| index)
        .collect();
    let hex = (1..30)
        .flat_map(|ring| Hex::ORIGIN.ring(ring))
        .find(|&hex| g.layout().zone_of(hex).is_some_and(|z| teeth.contains(&z)))
        .expect("a Dragon's Teeth zone in tier 8, seed 7");
    let [sx, sz] = g.layout().site(hex).map(|v| v as i32);
    let mut skins = [0; 3];
    for x in sx - 48..sx + 48 {
        for z in sz - 48..sz + 48 {
            let natural = g.natural_at(x, z);
            let own = natural.zone.is_some_and(|zone| teeth.contains(&zone));
            if !own || natural.height != g.height(x, z) {
                continue;
            }
            let h = natural.height;
            let cover = (0..3)
                .take_while(|&k| g.cell(x, h - k, z).kind == COLOUR)
                .count();
            // One or two cells: the conversion is exact.
            let under = h - cover as i32;
            // A skin on its dirt, no ore in it.
            if (1..=2).contains(&cover) && g.cell(x, under, z).kind == 1 {
                let planned = g.levels_planned(x, z).base;
                assert_eq!(planned, under + 1, "({x}, {z}), {cover} thick");
                skins[cover] += 1;
            }
        }
    }
    assert!(
        skins[1] > 100 && skins[2] > 10,
        "skins one and two thick: {skins:?}"
    );
}

#[test]
fn a_ranked_noise_lies_under_a_share_on_that_share_of_the_plane() {
    let ranked = Ranked::new(Term {
        amp: 1.0,
        wave: 48.0,
        octaves: 2,
    });
    // Some 6,000 lattice cells of the noise.
    let reads: Vec<f64> = (0..300)
        .flat_map(|i| (0..300).map(move |j| (f64::from(i) * 13.3, f64::from(j) * 12.1)))
        .map(|(x, z)| ranked.at(11, x, z))
        .collect();
    for share in [0.1, 0.27, 0.5, 0.8] {
        let under = reads.iter().filter(|&&r| r < share).count();
        let got = under as f64 / reads.len() as f64;
        assert!((got - share).abs() < 0.03, "{share}: {got}");
    }
}
