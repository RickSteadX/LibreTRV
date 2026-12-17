//! The biome metrics harness (design wg2 section 6): the toolkit's sample ([`sample`]) and core
//! metrics ([`metrics`]) inside the crate's tests, checked against each family's OBSERVED
//! acceptance rows ([`fixture`], `tests/fixtures/biome_acceptance/<family>.yaml`). The /dev/shm
//! toolkit against the capture stays the authority; the harness locks in what it accepted.
//!
//! A family's `tests.rs` calls [`check`] with its fixture's name and its [`Extra`]: quick rows on
//! a quick sample with every `cargo test`, quick and full rows on the full sample under
//! `TRV_BIOME_FULL=1 nice -n 39 cargo test -p libretrv-world --lib shapes:: -- --nocapture`.

pub(crate) mod fixture;
pub(crate) mod metrics;
pub(crate) mod sample;

use std::collections::BTreeMap;
use std::sync::Arc;

use self::fixture::{PathRows, Status};
use self::metrics::Metrics;
use self::sample::{Adventure2World, Mode, Sample};
use crate::adventure::{AdventureGround, Decorations};
use crate::worlds::{WorldKey, ZoneLevel};

/// What a family adds to the harness: the block columns its fixture's `exclude` names leave out
/// and its own metrics (rasters the generic metrics do not build, its rule checks).
pub(crate) trait Extra: Sync {
    /// Whether the exclusion `name` leaves the block column `(x, z)` of `ground` out; `None` for
    /// a name the family does not know.
    fn excludes(&self, name: &str, ground: &AdventureGround, x: i32, z: i32) -> Option<bool> {
        let _ = (name, ground, x, z);
        None
    }

    /// Its own metrics of the path's sample.
    fn metrics(&self, sample: &Sample, rows: &PathRows) -> Metrics {
        let _ = (sample, rows);
        Metrics::default()
    }
}

/// A family with nothing to add.
impl Extra for () {}

/// Whether the exclusion `name` leaves the block column `(x, z)` out: the harness's own
/// (`spawn_plateau`, the spawn's plateau and its ramp; `band`, a flood ground's border band,
/// [`sample::in_band`]), else the family's.
///
/// # Panics
///
/// For a name neither knows.
fn excluded(extra: &dyn Extra, name: &str, ground: &AdventureGround, x: i32, z: i32) -> bool {
    match name {
        "spawn_plateau" => ground.plateau_weight(x, z) < 1.0,
        "band" => sample::in_band(ground, x, z),
        _ => (extra.excludes(name, ground, x, z))
            .unwrap_or_else(|| panic!("no exclusion is called {name:?}")),
    }
}

/// The sample of `path` its rows ask for, in `mode`, with `decorations` standing if given: of
/// its tiers' newest recipes, or of its adventure2 world's visits.
///
/// # Panics
///
/// When an adventure2 path's rows name no built-in file, or not a seed a level.
pub(crate) fn sample_of(
    path: &str,
    rows: &PathRows,
    mode: Mode,
    extra: &dyn Extra,
    decorations: Option<&Arc<Decorations>>,
) -> Sample {
    let leaves_out = |ground: &AdventureGround, x: i32, z: i32| {
        (rows.exclude.iter()).any(|name| excluded(extra, name, ground, x, z))
    };
    let official = rows.official_pure;
    let Some(adventure2) = &rows.adventure2 else {
        return sample::take(path, &rows.tiers, official, mode, &leaves_out, decorations);
    };
    let key = WorldKey::of(&adventure2.key)
        .unwrap_or_else(|| panic!("{path}: no adventure2 file {}", adventure2.key));
    assert_eq!(
        rows.tiers.len(),
        adventure2.seeds.len(),
        "{path}: a seed a level"
    );
    let capped = adventure2.floor_capped.as_ref();
    assert!(
        capped.is_none_or(|capped| capped.len() == adventure2.seeds.len()),
        "{path}: a floor cap a visit"
    );
    let worlds: Vec<Adventure2World> = (rows.tiers.iter().zip(&adventure2.seeds).enumerate())
        .map(|(at, (&level, &seed))| Adventure2World {
            key,
            level: ZoneLevel::new(level).unwrap_or_else(|| panic!("{path}: level {level}")),
            seed,
            floor_capped: capped.map(|capped| capped[at]),
        })
        .collect();
    sample::take_adventure2(path, &worlds, official, mode, &leaves_out, decorations)
}

/// The decorations of the install `TRV_INSTALL` names, read once; `None` without one.
fn install_decorations() -> Option<&'static Arc<Decorations>> {
    static READ: std::sync::LazyLock<Option<Arc<Decorations>>> = std::sync::LazyLock::new(|| {
        let root = std::env::var_os("TRV_INSTALL")?;
        let install = libretrv_content::Install::open(root).expect("the install opens");
        let decorations = Decorations::load(&install).expect("the blueprints read");
        Some(Arc::new(decorations))
    });
    READ.as_ref()
}

/// Checks the active paths of the fixture `name` (a family's, or a file of its own such as the
/// giantlands connectors') in the mode the environment asks for ([`Mode::from_env`]): every row's
/// metric from the generic ones and `extra`'s. Nothing while the fixture does not exist.
///
/// # Panics
///
/// With every row that fails, its metric missing or out of its bounds.
pub(crate) fn check(name: &str, extra: &dyn Extra) {
    let Some(fixture) = fixture::load(name) else {
        return;
    };
    let mode = Mode::from_env();
    let mut failures = Vec::new();
    for (path, rows) in &fixture.paths {
        if rows.status != Status::Active {
            continue;
        }
        let measure = |decorations| {
            let sample = sample_of(path, rows, mode, extra, decorations);
            let mut metrics = metrics::ground(&sample.columns());
            metrics.extend(extra.metrics(&sample, rows));
            metrics
        };
        let sets = match mode {
            Mode::Quick => vec![&rows.quick],
            Mode::Full => vec![&rows.quick, &rows.full],
        };
        let rows_of = || sets.iter().copied().flatten();
        let bare = measure(None);
        // The decorated rows on a sample with the install's decorations standing, where it reads.
        let decorations = install_decorations();
        let decorated = (decorations.is_some() && rows_of().any(|(_, row)| row.decorated))
            .then(|| measure(decorations));
        for (metric, row) in rows_of() {
            if row.pending.is_some() {
                continue;
            }
            let metrics = match (row.decorated, &decorated) {
                (false, _) => &bare,
                (true, Some(metrics)) => metrics,
                (true, None) => {
                    println!("{name} {path} {metric}: decorated, skipped without TRV_INSTALL");
                    continue;
                }
            };
            let outcome = match metrics.get(metric) {
                Some(value) => row.check(value),
                None => Err("not measured".to_owned()),
            };
            if mode == Mode::Full {
                println!(
                    "{name} {path} {metric}: {:?} {outcome:?}",
                    metrics.get(metric)
                );
            }
            if let Err(why) = outcome {
                failures.push(format!("{name}: {path}: {metric}: {why}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(test)]
mod tests {
    use libretrv_content::kiwi::Cell;

    use super::fixture::{Row, parse};
    use super::sample::{BLOCK_COLUMNS, MapColumn};
    use super::*;
    use crate::adventure::shapes::data::Soil;
    use crate::adventure::shapes::toolbox::soil;
    use crate::adventure::{BEDROCK, solid};

    #[test]
    fn a_quick_sample_takes_pure_map_columns_of_its_path_the_same_every_time() {
        let rows = PathRows {
            status: Status::Active,
            tiers: vec![10, 13],
            official_pure: 5_724,
            exclude: vec!["spawn_plateau".to_owned()],
            quick: BTreeMap::new(),
            full: BTreeMap::new(),
            adventure2: None,
        };
        let sample = sample_of("giantlands_01", &rows, Mode::Quick, &(), None);
        assert_eq!(
            (sample.worlds.iter())
                .map(|w| (w.tier, w.seed, w.columns.len()))
                .collect::<Vec<_>>(),
            [(10, 0x5EED_1EEF, 4), (13, 0x5EED_3DDE, 4)],
            "wg2probe's tiers, seeds and a quick quota"
        );
        for world in &sample.worlds {
            let path = |zone: usize| world.ground.recipe().zones[zone].biome_path();
            for column in &world.columns {
                let own = (0..BLOCK_COLUMNS)
                    .filter(|&i| {
                        let [x, z] = column.at(i);
                        path(world.ground.zone_at(x, z).unwrap_or(0)) == "biome/giantlands_01"
                    })
                    .count();
                assert!(own >= 231, "{:?}: {own} of 256", column.origin);
                assert!(column.own.iter().filter(|&&o| o).count() <= own);
            }
        }
        let again = sample_of("giantlands_01", &rows, Mode::Quick, &(), None);
        assert!(
            (sample.worlds.iter().zip(&again.worlds)).all(|(a, b)| a.columns == b.columns),
            "the same columns and cells"
        );
    }

    #[test]
    fn an_adventure2_sample_picks_its_ground_by_zone_and_slot() {
        // notes/water/plan.md D4b test 2: the Drowned World at level 12 of the 2026-12-16
        // capture's seed (OBSERVED), as a fixture names it. Its shallow ground is zone 1's odd-odd
        // hexes, the band left out; the zone's main ground none of them.
        let world = "tiers: [12], official_pure: 1, exclude: [band], \
                     adventure2: {key: drowned, seeds: [2832657604]}";
        let fixture = parse(&format!(
            "flood_highlands_shallow_01: {{status: active, {world}}}\n\
             flood_highlands_01: {{status: active, {world}}}"
        ))
        .expect("the rows read");
        let odd = |v: i32| v.rem_euclid(2) == 1;
        for (path, rows) in &fixture.paths {
            let shallow = path.contains("shallow");
            let sample = sample_of(path, rows, Mode::Quick, &(), None);
            let [visit] = &sample.worlds[..] else {
                panic!("{path}: one visit");
            };
            assert_eq!((visit.tier, visit.seed), (12, 2_832_657_604));
            assert_eq!(visit.columns.len(), 4, "{path}: a quick quota");
            let layout = visit.ground.layout();
            for column in &visit.columns {
                let mut theirs = 0;
                for i in 0..BLOCK_COLUMNS {
                    let [x, z] = column.at(i);
                    let hex = layout.column_hex(x, z);
                    let its =
                        layout.zone_of(hex) == Some(1) && (odd(hex.q) && odd(hex.r)) == shallow;
                    theirs += usize::from(its);
                    if column.own[i] {
                        assert!(its, "{path}: ({x}, {z}) in {hex:?}");
                        assert!(!sample::in_band(&visit.ground, x, z), "{path}: ({x}, {z})");
                    }
                }
                assert!(theirs >= 231, "{path} {:?}: {theirs} of 256", column.origin);
            }
        }
    }

    /// A made-up map column: block column `i` is `stack(i)`'s cells from y 0 up.
    fn made(origin: [i32; 2], stack: impl Fn(usize) -> Vec<Cell>) -> MapColumn {
        MapColumn::of(origin, stack, |_| true)
    }

    #[test]
    fn the_metrics_read_layers_gaps_liquids_and_soil_as_the_toolkit_does() {
        let (stone, grass, dirt, water) = (solid(3, 4), solid(2, 4), solid(1, 3), solid(19, 0));
        let air = crate::AIR_CELL;
        // Map column A: a floor at 70 (grass, the soil tree's dirt, stone) and, over its first
        // half, a slab 120 to 124 with grass on top. Map column B (east of A): a floor at 60
        // under water to 64.
        let column = |floor: i32, x: i32, z: i32, slab: bool, liquid: i32| {
            let tree = soil::depth(Soil::Tree, x, z).expect("the tree");
            let mut cells = vec![air; 256];
            cells[0] = BEDROCK;
            for y in 1..=floor {
                cells[y as usize] = match floor - y {
                    0 => grass,
                    d if d < tree => dirt,
                    _ => stone,
                };
            }
            for y in floor + 1..=liquid {
                cells[y as usize] = water;
            }
            if slab {
                cells[120..124].fill(stone);
                cells[124] = grass;
            }
            cells
        };
        let a = made([0, 0], |i| {
            column(70, (i / 16) as i32, (i % 16) as i32, i < 128, 0)
        });
        let b = made([16, 0], |i| {
            column(60, 16 + (i / 16) as i32, (i % 16) as i32, false, 64)
        });
        let m = metrics::ground(&[&[a, b][..]]);
        let get = |name: &str| m.get(name).unwrap_or_else(|| panic!("{name}")).to_vec();
        assert_eq!(get("block_columns"), [512.0]);
        assert_eq!(get("covered_pct"), [25.0]);
        assert_eq!(get("layers_major"), [75.0, 25.0, 0.0]);
        assert_eq!(get("major_2_0_bottom_q"), [120.0; 3]);
        assert_eq!(get("major_2_1_top_q"), [70.0; 3]);
        assert_eq!(get("gap_bins")[5], 100.0, "gaps of 49, in 32-63");
        assert_eq!(get("liquid_pct"), [50.0]);
        assert_eq!(get("water_depth_q")[5], 4.0);
        assert_eq!(get("liquid_kinds.19"), [100.0]);
        assert_eq!(get("mat_surface.2:4"), [100.0]);
        assert_eq!(get("mat_deep.3:0"), [0.0], "an absent share is 0");
        // Slopes: 0 mostly, 54 at A's slab edge (124 to 70), 10 from A's floor to B's (both
        // along x); overhangs where the slab's edge meets open floor.
        let slopes = get("slope_bins");
        assert!(
            slopes[0] > 90.0 && slopes[8] > 0.0 && slopes[6] > 0.0,
            "{slopes:?}"
        );
        assert_eq!(get("overhang_edge_pct"), [100.0 * 16.0 / 512.0]);
        // The soil: exact on A's floor, one block deep on its slab (grass on stone); B is under
        // water.
        assert_eq!(get("soil_tree_pct"), [50.0]);
        assert_eq!(get("wedge_pct"), [0.0]);
        assert_eq!(get("surface_q")[0], 60.0);
        assert_eq!(get("surface_q")[10], 124.0);
    }

    #[test]
    fn a_row_holds_inside_its_bounds_and_names_what_fails() {
        let fixture = parse(
            "giantlands_01:
  status: active
  tiers: [10, 13]
  official_pure: 5724
  exclude: [spawn_plateau]
  quick:
    slope_2_31_pct: {official: 2.0, max: 3.0}
    slab_near_zone_border: {official: 0, max: 0, within: 4}
  full:
    covered_pct: {official: 66.1, range: [60, 71], source: layers survey 5}
    layers_major: {official: [33.9, 63.6, 2.5], tol: [5, 5, \"<= 5\"]}
    t_share: {official: [19.0, 17.6], tol: 5}
    tree_cover: {official: 36, tol: 4, decorated: true}
    trunks: {official: 21, tol: 5, pending: X}
",
        )
        .expect("the design's example reads");
        let rows = &fixture.paths["giantlands_01"];
        assert_eq!((rows.status, rows.official_pure), (Status::Active, 5_724));
        assert_eq!(rows.quick["slab_near_zone_border"].within, Some(4.0));
        assert!(rows.full["tree_cover"].decorated && !rows.full["covered_pct"].decorated);
        assert_eq!(rows.full["trunks"].pending.as_deref(), Some("X"));
        let row = |name: &str| &rows.full[name];
        assert_eq!(rows.quick["slope_2_31_pct"].check(&[2.9]), Ok(()));
        assert!(rows.quick["slope_2_31_pct"].check(&[3.2]).is_err());
        assert_eq!(row("covered_pct").check(&[60.0]), Ok(()));
        assert!(row("covered_pct").check(&[59.0]).is_err());
        assert_eq!(row("layers_major").check(&[30.0, 68.0, 1.0]), Ok(()));
        let out = row("layers_major").check(&[30.0, 68.0, 6.0]);
        assert!(
            out.as_ref().is_err_and(|why| why.contains("value 2")),
            "{out:?}"
        );
        assert!(row("layers_major").check(&[30.0, 70.0, 1.0]).is_err());
        // A shorter official list covers the metric's first values; a longer one fails.
        assert_eq!(row("t_share").check(&[20.0, 13.0, 50.0]), Ok(()));
        assert!(row("t_share").check(&[20.0]).is_err());
        assert!(
            Row::default().check(&[1.0]).is_err(),
            "a row must bound something"
        );
        assert!(row("covered_pct").check(&[f64::NAN]).is_err());
        assert!(parse("x: {status: active, tiers: [1], official_pure: 1, quik: {}}").is_err());
    }

    /// The harness against the toolkit (design wg2 6.2's port check, a one-off by hand): with
    /// `TRV_BIOME_PORT` naming the official store root and `TRV_BIOME_PATHS` some of its paths,
    /// it samples each in full mode on today's ground, its tiers and pure count read from the
    /// store's index in place, and prints its metrics as one JSON line per path, to set beside
    /// metrics.py's on a `wg2probe trvd --no-decor --min 1024` store of the same paths. It writes
    /// nothing, and without the variables it skips.
    #[test]
    fn the_metrics_print_for_a_comparison_with_the_toolkits() {
        let (Ok(root), Ok(paths)) = (
            std::env::var("TRV_BIOME_PORT"),
            std::env::var("TRV_BIOME_PATHS"),
        ) else {
            return;
        };
        for path in paths.split(',') {
            let index = std::path::Path::new(&root).join(path).join("pure.idx.json");
            let text = std::fs::read_to_string(&index).expect("the store's index");
            let store: serde_json::Value = serde_json::from_str(&text).expect("JSON");
            let fields = store["fields"].as_array().expect("fields");
            let tier = fields
                .iter()
                .position(|f| f == "tier")
                .expect("a tier field");
            let columns = store["columns"].as_array().expect("columns");
            let mut tiers: Vec<u8> = (columns.iter())
                .filter_map(|row| row[tier].as_u64().and_then(|t| u8::try_from(t).ok()))
                .collect();
            tiers.sort_unstable();
            tiers.dedup();
            let rows = PathRows {
                status: Status::Active,
                tiers,
                official_pure: columns.len(),
                exclude: Vec::new(),
                quick: BTreeMap::new(),
                full: BTreeMap::new(),
                adventure2: None,
            };
            let sample = sample_of(path, &rows, Mode::Full, &(), install_decorations());
            let measured = metrics::ground(&sample.columns());
            let metrics: BTreeMap<&String, &Vec<f64>> = measured.iter().collect();
            println!(
                "{{\"path\": {path:?}, \"metrics\": {}}}",
                serde_json::to_string(&metrics).expect("JSON")
            );
        }
    }
}
