//! The Sea of Regret's ground, the world's edge (`endoftheworld`, zone 6 from ring 16 out;
//! notes/water/plan.md D9b, notes/water/gen-endoftheworld.md section 10): bare stone under
//! painwater.
//!
//! - **Floor.** One seeded simplex over the whole world at the row's `floor.wave`, mapped onto the
//!   row's quantiles (OBSERVED the d >= 32 quantiles; INFERRED the one octave at 350, which fits
//!   the steps and the autocorrelation). The blend at its border is the family's (D4b).
//! - **Cells.** Its biome row's: 3:0 from the top down, no sand or soil (OBSERVED 123,795 of
//!   123,795 interior columns); the bedrock and kind 35 the foundation's.
//! - **Painwater** over every column to the row's `painwater.top` ([`LiquidKind::Painwater`]): 68:0
//!   on top, 68:16 under it, light 0 (OBSERVED). It lies under the neighbours' liquids
//!   `painwater.out` blocks past the border ([`Spill`]), and within `water_in` blocks inside, the
//!   neighbours' sea lies on it to the family's sea level ([`Shape::under`]): a face of water at
//!   about d 9, which the flow spills as its columns load (OBSERVED; [`crate::flow`]). The
//!   W columns' rule (water to the floor in about a third of the band) is UNKNOWN and not made.
//! - Nothing stands, grows or lies in it, and its zone's one layer, `unmodifiable`, makes its
//!   map columns' owner 1 and refuses every edit there (the foundation's,
//!   [`crate::AdventureGround::unmodifiable`]).

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::super::toolbox::noise::{Sampler, simplex_sampler};
use super::super::toolbox::quantiles::Quantiles;
use super::super::toolbox::sea::Sea;
use super::super::{
    Build, ComposeAt, Layers, LiquidKind, SettleAt, Settled, Shape, ShapeRow, Spill,
};
use super::Pieces;

/// The salt of the floor noise's offset (ours).
const FLOOR: u64 = 0xF1_0E01;

/// The row's `params` block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    floor: FloorParams,
    painwater: PainwaterParams,
    /// How far inside the border the neighbours' sea lies on the painwater, in blocks.
    water_in: f64,
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct FloorParams {
    /// The simplex's scale, one octave.
    wave: f32,
    /// `(q, height)` from `q` 0 to 1.
    heights: Vec<(f64, f64)>,
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct PainwaterParams {
    /// Its top cell's `y`.
    top: i32,
    /// How far past the border it lies under the neighbours' liquids, in blocks.
    out: f64,
    #[serde(rename = "src")]
    _src: String,
}

/// The shape of its row (`shape: regret`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    Ok(Arc::new(Regret::new(build)?))
}

/// The Sea of Regret.
#[derive(Debug)]
struct Regret {
    row: &'static ShapeRow,
    noise: Sampler,
    floor: Quantiles,
    /// The floor's lowest height, its quantiles' first.
    lowest: i32,
    /// The family's sea, the neighbours' water.
    sea: Sea,
    painwater: Sea,
    out: f64,
    water_in: f64,
    surface: Cell,
    soil: Cell,
    stone: Cell,
}

impl Regret {
    fn new(build: &Build) -> Result<Self, String> {
        let pieces = Pieces::of(build)?;
        let params: Params = build.row.params()?;
        let noise = simplex_sampler(1, params.floor.wave, 0.0, 1.0);
        let lowest = params.floor.heights.first().map_or(0.0, |&(_, h)| h);
        if !(1.0..=f64::from(crate::adventure::MIN_GROUND)).contains(&lowest) {
            return Err("floor.heights: the lowest from 1 to the ground's least".to_owned());
        }
        let floor = Quantiles::new(&noise, params.floor.heights)?;
        let ground = &build.biome.ground;
        Ok(Self {
            row: build.row,
            // One field over the world, not per hex (INFERRED: continuous across its own hexes).
            noise: noise.offset(super::undead::offset(build.seeds.key, FLOOR)),
            floor,
            // From 1 to 8 by the check: the conversion is exact after the rounding.
            lowest: lowest.round() as i32,
            sea: pieces.sea,
            painwater: Sea {
                level: params.painwater.top,
                kind: LiquidKind::Painwater,
            },
            out: params.painwater.out,
            water_in: params.water_in,
            surface: ground.surface,
            soil: ground.soil,
            stone: ground.stone,
        })
    }
}

impl Shape for Regret {
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        // Block coordinates of a world are well within an f32's whole numbers.
        self.floor.height(self.noise.eval2(x as f32, z as f32))
    }

    /// The painwater over the floor; within `water_in` of the border, the neighbours' sea.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut settled = Settled::plain(at.blended);
        let liquid = if at.border() < self.water_in {
            self.sea
        } else {
            self.painwater
        };
        settled.liquid = liquid.over(settled.height);
        settled
    }

    /// The painwater under the neighbours' sea, within `water_in` of the border.
    fn under(&self, at: &SettleAt<'_>, settled: &Settled) -> Option<(i32, LiquidKind)> {
        let spill = self.spill()?;
        (at.border() < self.water_in)
            .then(|| spill.under(settled.height, settled.liquid))
            .flatten()
    }

    fn spill(&self) -> Option<Spill> {
        Some(Spill {
            top: self.painwater.level,
            kind: self.painwater.kind,
            reach: self.out,
        })
    }

    fn compose(&self, _: &mut ComposeAt<'_, '_>) -> Layers {
        Layers::plain(self.surface, self.soil, 1, self.stone)
    }

    /// The floor's lowest, under the foundation's least.
    fn lowest(&self) -> i32 {
        self.lowest
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    /// The floor's median.
    fn base(&self) -> f64 {
        self.floor.height(self.floor.value_at(0.5))
    }

    fn version(&self) -> u32 {
        super::version()
    }

    /// Its liquids are the shape's own.
    fn floods(&self) -> bool {
        false
    }

    fn shore(&self) -> Option<Cell> {
        None
    }

    fn tunnels(&self) -> f64 {
        self.row.tunnels()
    }
}

#[cfg(test)]
mod tests {
    //! The Sea of Regret against the capture (D9b test 1; the fixture
    //! tests/fixtures/biome_acceptance/flood-regret.yaml) and the flow at its face (D9b test 3).

    use std::sync::Arc;

    use libretrv_content::kiwi::Cell;
    use libretrv_store::Store;

    use super::super::ocean::tests::{Point, grounds, is, pct, quantiles, spread};
    use crate::adventure::shapes::harness::fixture::PathRows;
    use crate::adventure::shapes::harness::metrics::Metrics;
    use crate::adventure::shapes::harness::sample::Sample;
    use crate::adventure::shapes::harness::{self, Extra};
    use crate::adventure::shapes::toolbox::borders;
    use crate::adventure::shapes::{GroundCtx, LiquidKind};
    use crate::adventure::{AIR_CELL, AdventureGround};
    use crate::columns::column_origin;
    use crate::geom::BlockPos;
    use crate::test_rig::{flat_hub, palette, registry};
    use crate::worlds::{WorldKey, ZoneLevel};
    use crate::zones::Hex;
    use crate::{
        BlockCatalog, ClassCatalog, ColumnSet, ColumnTerrain, ShellTemplate, WorldContent,
        WorldFactory, WorldSpec,
    };

    const PAINWATER: u16 = 68;
    const WATER: u16 = 19;

    /// The painwater's top and the sea's (OBSERVED).
    const TOP: i32 = 60;
    const SEA: i32 = 100;

    /// The interior: this far inside the border (the notes' field-alone sample, section 3.2).
    const INTERIOR: f64 = 32.0;

    /// The quantiles of the floor's table (section 3.2).
    const QS: [f64; 11] = [0.0, 0.01, 0.05, 0.1, 0.25, 0.5, 0.75, 0.9, 0.95, 0.99, 1.0];

    /// The rim's floor profile's distances (section 4.1), between the neighbours' far floor at
    /// -20 and the Sea of Regret's at 16.
    const PROFILE: [i32; 6] = [-8, -4, 0, 4, 8, 12];
    const FAR: [i32; 2] = [-20, 16];

    /// The Sea of Regret's ground index in `g`.
    fn zone(g: &AdventureGround) -> usize {
        grounds(g, "endoftheworld")[0]
    }

    /// The block column `(x, z)`'s distance to the Sea of Regret's warped border, inside it
    /// positive; none 24 or more away.
    fn signed(g: &AdventureGround, regret: usize, x: i32, z: i32) -> Option<f64> {
        let own = g.ground_at(x, z);
        let d = if own == Some(regret) {
            GroundCtx::new(g, None).borders(x, z).warped_zone
        } else {
            let sites = g.sites(column_origin(x, z));
            let beside = borders::beside(g, &sites, x, z, own, 24.0);
            let found = beside.iter().find(|&(zone, _)| zone == Some(regret));
            -found?.1
        };
        (d.abs() < 24.0).then_some(d)
    }

    /// A rim block column: its distance, its floor and its cells at the painwater's top, over
    /// it and at the sea's top.
    struct RimColumn {
        d: f64,
        floor: i32,
        at_top: u16,
        over_top: u16,
        sea_top: u16,
    }

    /// The rim block columns of `g`: around every third ring-16 hex of the Sea of Regret's, on a
    /// 3-block grid.
    fn rim(g: &AdventureGround, regret: usize) -> Vec<RimColumn> {
        let size = g.layout().hex_size();
        let reach = size[0].max(size[1]);
        let hexes = Hex::ORIGIN.ring(16).into_iter();
        let ours = hexes.filter(|&hex| g.ground_of(hex) == Some(regret));
        let mut found = Vec::new();
        for hex in ours.step_by(3) {
            let [cx, cz] = hex.centre(size);
            // Within a world's coordinates: the conversions are exact.
            let span = |c: f32| ((c - reach) as i32..=(c + reach) as i32).step_by(3);
            for x in span(cx) {
                for z in span(cz) {
                    let Some(d) = signed(g, regret, x, z) else {
                        continue;
                    };
                    let profile = g.profile_alone(x, z);
                    found.push(RimColumn {
                        d,
                        floor: g.natural_at(x, z).height,
                        at_top: profile.cell(TOP).kind,
                        over_top: profile.cell(TOP + 1).kind,
                        sea_top: profile.cell(SEA).kind,
                    });
                }
            }
        }
        found
    }

    /// Whether `p`'s column is the interior's: air from y 61, painwater 68:0 at 60 and 68:16 under
    /// it down to the floor, light 0, then stone 3:0 down to the foundation's floor (section 3.1).
    fn interior_column(g: &AdventureGround, p: &Point) -> (bool, bool) {
        let profile = g.profile_alone(p.x, p.z);
        let pain = |depth: i32| LiquidKind::Painwater.cell(depth);
        let painwater = profile.cell(TOP + 1) == AIR_CELL
            && (p.top + 1..=TOP).all(|y| profile.cell(y) == pain(TOP - y));
        let stone = (4..=p.top).all(|y| is(profile.cell(y), 3, 0));
        (painwater, stone)
    }

    struct Regret;

    impl Extra for Regret {
        fn metrics(&self, sample: &Sample, _: &PathRows) -> Metrics {
            let (mut tops, mut steps, mut pairs) = (Vec::new(), [0usize; 3], 0);
            let (mut painwater, mut stone, mut read) = (0, 0, 0);
            let mut rims = Vec::new();
            for world in &sample.worlds {
                let g = &world.ground;
                let regret = zone(g);
                let ctx = GroundCtx::new(g, None);
                let points = spread(g, &[regret], 8);
                let inner = points
                    .iter()
                    .filter(|p| ctx.borders(p.x, p.z).warped_zone >= INTERIOR);
                for (n, p) in inner.enumerate() {
                    tops.push(p.top);
                    for (dx, dz) in [(1, 0), (0, 1)] {
                        let step = (g.natural_at(p.x + dx, p.z + dz).height - p.top).abs();
                        // 0, 1 or 2: the conversion is exact.
                        steps[step.min(2) as usize] += 1;
                        pairs += 1;
                    }
                    if n % 4 == 0 {
                        let (pained, bare) = interior_column(g, p);
                        (painwater, stone, read) = (
                            painwater + usize::from(pained),
                            stone + usize::from(bare),
                            read + 1,
                        );
                    }
                }
                rims.extend(rim(g, regret));
            }
            let mut m = Metrics::default();
            m.set("floor_q", quantiles(&tops, &QS));
            m.set("steps_0_1_2up", steps.map(|s| pct(s, pairs)));
            m.set("painwater_pct", [pct(painwater, read)]);
            m.set("stone_pct", [pct(stone, read)]);
            // The rim (sections 4.1 and 4.2): the floor's median by distance, then the liquids.
            let at = |d: i32| {
                let floors: Vec<i32> = (rims.iter())
                    .filter(|c| c.d.round() as i32 == d)
                    .map(|c| c.floor)
                    .collect();
                quantiles(&floors, &[0.5])[0]
            };
            let [land, own] = FAR.map(at);
            m.set(
                "rim_blend_share",
                PROFILE.map(|d| (at(d) - own) / (land - own)),
            );
            let share = |of: &dyn Fn(&RimColumn) -> bool, holds: &dyn Fn(&RimColumn) -> bool| {
                let of: Vec<&RimColumn> = rims.iter().filter(|c| of(c)).collect();
                pct(of.iter().filter(|c| holds(c)).count(), of.len())
            };
            let wet = |c: &RimColumn| c.floor < TOP - 1;
            let pained = |c: &RimColumn| c.at_top == PAINWATER;
            let under = |c: &RimColumn| pained(c) && c.over_top == WATER;
            let sea = |c: &RimColumn| c.sea_top == WATER;
            let band = |c: &RimColumn| c.d > 0.0 && c.d <= 7.5;
            m.set("rim_sea_pct_in_1_7", [share(&band, &sea)]);
            m.set(
                "rim_under_pct_in_1_7",
                [share(&|c| band(c) && wet(c), &under)],
            );
            let past = |c: &RimColumn| (11.5..15.0).contains(&c.d);
            m.set(
                "rim_painwater_only_pct_in_12_14",
                [share(&past, &|c| pained(c) && c.over_top == 0)],
            );
            let out = |c: &RimColumn| (-7.5..=-1.5).contains(&c.d) && wet(c);
            m.set("rim_under_pct_out_2_7", [share(&out, &under)]);
            let far = |c: &RimColumn| (-12.5..=-9.5).contains(&c.d) && wet(c);
            m.set("rim_painwater_pct_out_10_12", [share(&far, &pained)]);
            m
        }
    }

    #[test]
    fn the_sea_of_regret_matches_the_capture() {
        // notes/water/plan.md D9b test 1: the floor, the painwater, water over painwater at the rim.
        harness::check("flood-regret", &Regret);
    }

    #[test]
    fn the_flow_spills_the_face_onto_the_painwater_and_never_moves_it() {
        // notes/water/plan.md D9b test 3: c6's world (OBSERVED seed, level 12) in an instance.
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[crate::test_rig::class("knight")]).unwrap();
        let content = Arc::new(WorldContent::new(blocks, classes));
        let flat = flat_hub(&content.blocks);
        let blocks = content.blocks.clone();
        let factory = move |spec: &WorldSpec<'_>| {
            let mut setup = flat.setup(spec)?;
            if let Some(world) = spec.tier {
                let ground = AdventureGround::new(world, ShellTemplate::blank())?;
                let spawn = ground.spawn_column();
                let set = ColumnSet::adventure(ground, [column_origin(spawn[0], spawn[1])])?;
                setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
            }
            Ok(setup)
        };
        let mut registry = registry(content, factory);
        let mut store = Store::open_in_memory().unwrap();
        let drowned = WorldKey::of(crate::worlds::adventure2::DROWNED).unwrap();
        let level = ZoneLevel::new(12).unwrap();
        let world = registry.adventure2_world(&mut store, drowned, level, 0, 2_832_657_604);
        let instance = registry.instance_mut(world.unwrap()).unwrap();
        let g = instance.adventure_ground().unwrap();
        let regret = zone(&g);
        // A face: a column of painwater alone beside one of the sea over painwater, on the way
        // in from a ring-16 hex's site.
        let ring = Hex::ORIGIN.ring(16).into_iter();
        let hex = (ring.filter(|&hex| g.ground_of(hex) == Some(regret)))
            .nth(5)
            .unwrap();
        let [sx, sz] = g.layout().site(hex);
        let len = (sx * sx + sz * sz).sqrt();
        let wet = |x: i32, z: i32| g.natural_at(x, z).wet;
        let alone = Some((TOP, LiquidKind::Painwater));
        let sides = [(1, 0), (-1, 0), (0, 1), (0, -1)];
        let face = (0..300)
            .flat_map(|t| (-30..=30).map(move |l| (t, l)))
            .find_map(|(t, l)| {
                // Within a world's coordinates: the conversions are exact.
                let (t, l) = (t as f32, l as f32);
                let x = (sx - t * sx / len - l * sz / len) as i32;
                let z = (sz - t * sz / len + l * sx / len) as i32;
                let open = wet(x, z).liquid == alone && wet(x, z).under.is_none();
                let side = sides.into_iter().find(|&(dx, dz)| {
                    let beside = wet(x + dx, z + dz);
                    beside.liquid == Some((SEA, LiquidKind::Water)) && beside.under == alone
                });
                side.filter(|_| open).map(|side| ([x, z], side))
            });
        let ([x, z], (dx, dz)) = face.expect("a face");
        let painwater = |instance: &crate::Instance| -> Vec<(BlockPos, Cell)> {
            let around = (-6..=6).flat_map(|i| (-6..=6).map(move |j| (x + i, z + j)));
            let cells =
                around.flat_map(|(px, pz)| (1..=TOP).map(move |y| BlockPos::new(px, y, pz)));
            let cells = cells.map(|pos| (pos, instance.cell_at(pos, false).unwrap()));
            cells.filter(|(_, cell)| cell.kind == PAINWATER).collect()
        };
        let before = painwater(instance);
        assert!(!before.is_empty());
        instance.settle_loaded(&[column_origin(x + dx, z + dz), column_origin(x, z)]);
        instance.flow_to_rest(&[]);
        // The face spilled: water on the painwater-only column's top, nothing under it moved.
        let sheet = instance
            .cell_at(BlockPos::new(x, TOP + 1, z), false)
            .unwrap();
        assert!([WATER, 65].contains(&sheet.kind), "{sheet:?}");
        assert_eq!(painwater(instance), before);
    }
}
