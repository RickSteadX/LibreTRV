//! The Cursed Skylands' parity report (notes/sky/plan.md U13, gems G40): the capture's world (seed
//! 676,893,758, level 8) made as trvd serves it, with the install's decorations, the dungeons'
//! and the archive's kits, the archive's pads and its lots, and each acceptance row of the gen
//! notes (notes/sky/gen-*.md, with the units' tests' rows in notes/sky/plan.md) printed beside
//! what trvd makes: the family fields, each ground's land, tops, slabs, plants, decorations and
//! ore, the lots, the kits with their records, crews and portals, the shafts, the mana points and
//! the gem boxes.
//!
//! A report, not a check: `within` says whether ours falls within the row's tolerance and
//! nothing fails on it (the units' tests hold the thresholds); the run fails only when a row
//! measures nothing. Run it by hand, not in CI (a few minutes in a debug build):
//!
//! ```text
//! TRV_INSTALL=<a 103-475 install> TRV_DUNGEONS=<the dungeons folder> \
//! TRV_DUNGEON_ARCHIVE=<the archive's poi folder> \
//! nice -n 39 cargo test -p libretrv-world --lib sky_parity -- --nocapture
//! ```

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use libretrv_content::dungeon::{KitLimits, load_archive, load_kits};
use libretrv_content::kiwi::Cell;

use super::dungeons::gem::square_centre;
use super::shrines::ShrinePads;
use super::sky::fields::{self, Field, Outline};
use super::sky::{AIR_CURRENT, SkyGround};
use super::{AdventureGround, Decorations};
use crate::data::{Data, KitData};
use crate::dungeon_runs::{KitPlan, PortalPlan};
use crate::dungeons::{FilePieces, KitClass, Kits, PlacedDungeon};
use crate::worlds::adventure2::SKYLANDS;
use crate::worlds::{Biome, TierWorld, WorldKey, ZoneLevel, ZoneRole};
use crate::zones::{Hex, ZoneOf};

/// A block column's natural cells, rising.
type Natural = Vec<(i32, Cell)>;

/// One of the report's sections, writing its rows.
type Section<'a> = Box<dyn FnOnce(&mut Report) + Send + 'a>;

/// An ore row: its note, its name, the zones it reads (by what a hex holds and its zone's role),
/// the capture's rate and its tolerance.
type OreRow = (
    &'static str,
    &'static str,
    fn(&ZoneOf, ZoneRole) -> bool,
    f64,
    f64,
);

/// The capture's seed (OBSERVED, conn 4 world f4) and level.
const SEED: u32 = 676_893_758;
const LEVEL: u8 = 8;

/// The rings round the centre the report reads: the world inside the Abyss.
const RINGS: u32 = 15;

/// The slabs' hexes the capture holds (gap-1-4 §3, §9): the highland and the undead big
/// islands', and the radiant home's two.
const HIGHLAND_SLABS: [(i32, i32); 5] = [(-4, 0), (-7, 7), (-9, 9), (-9, 11), (-11, 15)];
const UNDEAD_SLABS: [(i32, i32); 4] = [(-5, 3), (-5, 1), (-7, 5), (-9, 13)];
const RADIANT_HOME: [(i32, i32); 2] = [(-5, 2), (-6, 3)];

/// One row: the note it comes from, what it measures, the capture's value, ours, and whether
/// ours falls within the row's tolerance (`None`: no tolerance, read it by eye).
struct Row {
    note: &'static str,
    name: String,
    capture: String,
    ours: String,
    within: Option<bool>,
}

/// The rows so far.
#[derive(Default)]
struct Report(Vec<Row>);

impl Report {
    /// A number of the capture's `want` within `by`.
    fn near(&mut self, note: &'static str, name: &str, (want, by): (f64, f64), ours: f64) {
        self.0.push(Row {
            note,
            name: name.to_owned(),
            capture: format!("{} ± {}", number(want), number(by)),
            ours: number(ours),
            within: Some(ours.is_finite() && (ours - want).abs() <= by),
        });
    }

    /// A rule the capture holds everywhere, `held` of `of` of ours holding it.
    fn rule(&mut self, note: &'static str, name: &str, capture: &str, (held, of): (usize, usize)) {
        self.0.push(Row {
            note,
            name: name.to_owned(),
            capture: capture.to_owned(),
            ours: format!("{held} of {of}"),
            within: Some(held == of && of > 0),
        });
    }

    /// The least and the most of `values` against the capture's, each within 1.
    fn span(
        &mut self,
        note: &'static str,
        name: &str,
        [low, high]: [i32; 2],
        values: impl Iterator<Item = i32>,
    ) {
        let (least, most) = values.fold((i32::MAX, i32::MIN), |(l, m), v| (l.min(v), m.max(v)));
        let ok = least.abs_diff(low) <= 1 && most.abs_diff(high) <= 1;
        let ours = if least > most {
            "none".to_owned()
        } else {
            format!("{least}-{most}")
        };
        self.text(note, name, &format!("{low}-{high}"), ours, ok);
    }

    /// `values` all within the capture's `[low, high]`.
    fn inside(&mut self, note: &'static str, name: &str, [low, high]: [i32; 2], values: &[i32]) {
        let (least, most) = (values.iter().min(), values.iter().max());
        let ok = least
            .zip(most)
            .is_some_and(|(&l, &m)| l >= low && m <= high);
        let ours = least
            .zip(most)
            .map_or("none".to_owned(), |(l, m)| format!("{l}-{m}"));
        self.text(note, name, &format!("{low}-{high}"), ours, ok);
    }

    /// The least distance (the larger of x and z) between two of `points`, `least` or more in
    /// the capture; none apart passes.
    fn spaced(&mut self, note: &'static str, name: &str, least: i32, points: &[[i32; 2]]) {
        let pairs = (0..points.len()).flat_map(|i| (i + 1..points.len()).map(move |j| (i, j)));
        let apart = |(i, j): (usize, usize)| {
            let ([ax, az], [bx, bz]) = (points[i], points[j]);
            (ax - bx).abs().max((az - bz).abs())
        };
        let found = pairs.map(apart).min();
        let ours = found.map_or("none".to_owned(), |d| d.to_string());
        let ok = found.is_none_or(|d| d >= least);
        self.text(note, name, &format!("{least} or more"), ours, ok);
    }

    /// Anything else: the capture's and ours as text, and whether they agree.
    fn text(&mut self, note: &'static str, name: &str, capture: &str, ours: String, ok: bool) {
        self.0.push(Row {
            note,
            name: name.to_owned(),
            capture: capture.to_owned(),
            ours,
            within: Some(ok),
        });
    }

    /// The table.
    fn print(&self) {
        let width = |f: fn(&Row) -> usize| self.0.iter().map(f).max().unwrap_or(0);
        let (n, r, c, o) = (
            width(|row| row.note.len()),
            width(|row| row.name.chars().count()),
            width(|row| row.capture.chars().count()),
            width(|row| row.ours.chars().count()),
        );
        println!("The Cursed Skylands, seed {SEED}, level {LEVEL}: the capture against trvd");
        println!(
            "{:n$}  {:r$}  {:c$}  {:o$}  within",
            "note", "row", "capture", "ours"
        );
        for row in &self.0 {
            let within = match row.within {
                Some(true) => "yes",
                Some(false) => "NO",
                None => "-",
            };
            println!(
                "{:n$}  {:r$}  {:c$}  {:o$}  {within}",
                row.note, row.name, row.capture, row.ours
            );
        }
        let off = self
            .0
            .iter()
            .filter(|row| row.within == Some(false))
            .count();
        println!("{} rows, {off} outside their tolerance", self.0.len());
    }
}

/// `v` with three decimals below 10 and one above.
fn number(v: f64) -> String {
    if v.abs() >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.3}")
    }
}

/// The capture's world as trvd serves it, or `None` without the install, the dungeons and the
/// archive (printed).
fn world() -> Option<AdventureGround> {
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    let (Some(install), Some(dungeons), Some(archive)) = (
        var("TRV_INSTALL"),
        var("TRV_DUNGEONS"),
        var("TRV_DUNGEON_ARCHIVE"),
    ) else {
        eprintln!("TRV_INSTALL, TRV_DUNGEONS or TRV_DUNGEON_ARCHIVE is not set: skipped");
        return None;
    };
    let install = libretrv_content::Install::open(install).expect("the install opens");
    let decorations = Arc::new(Decorations::load(&install).expect("the blueprints read"));
    let limits = KitLimits::DEFAULT;
    let files = || Arc::new(FilePieces::new(limits));
    let data = KitData::builtin();
    let (larges, _) = load_kits(&dungeons, &limits).expect("the dungeons read");
    let (lairs, _) = load_archive(&archive, &data.kinds, &limits).expect("the archive reads");
    let kits = Kits::new(larges, files(), &[]).join(Kits::archive(lairs, files(), &[]));
    let (pads, failed) = ShrinePads::load(&archive, &data.spawn_shrines, &limits);
    assert!(failed.is_empty(), "{failed:?}");
    let key = WorldKey::of(SKYLANDS).unwrap();
    let world = TierWorld::adventure2(key, ZoneLevel::new(LEVEL).unwrap(), SEED);
    let ground = AdventureGround::new(world, super::tests::template()).unwrap();
    Some(
        ground
            .with_shrines(&pads)
            .with_decorations(decorations)
            .with_dungeons(kits)
            .with_lots(Data::builtin()),
    )
}

/// The hexes within [`RINGS`] of the centre, nearest first, with what each holds.
fn hexes(g: &AdventureGround) -> Vec<(Hex, ZoneOf)> {
    (0..=RINGS)
        .flat_map(|ring| Hex::ORIGIN.ring(ring))
        .filter_map(|hex| Some((hex, g.recipe().zone_of_hex(g.layout(), hex)?)))
        .collect()
}

/// The hexes whose ground is `biome`, nearest the centre first.
fn of_ground(all: &[(Hex, ZoneOf)], biome: Biome) -> Vec<Hex> {
    let hexes = all.iter().filter(|(_, of)| of.ground == biome);
    hexes.map(|&(hex, _)| hex).collect()
}

/// The block columns of `hex` within `reach` of its site (along x and z), every `stride`th each
/// way: all of them at 200.
fn columns(g: &AdventureGround, hex: Hex, reach: i32, stride: usize) -> Vec<(i32, i32)> {
    let [sx, sz] = g.layout().site(hex).map(|v| v.floor() as i32);
    let span = |v: i32| (v - reach..=v + reach).step_by(stride);
    span(sx)
        .flat_map(|x| span(sz).map(move |z| (x, z)))
        .filter(|&(x, z)| g.layout().column_hex(x, z) == hex)
        .collect()
}

/// `each` of `items`, each on a thread of its own, their results in their order.
fn on_threads<T: Sync, R: Send>(items: &[T], each: impl Fn(&T) -> R + Sync) -> Vec<R> {
    std::thread::scope(|scope| {
        let each = &each;
        let running: Vec<_> = (items.iter())
            .map(|item| scope.spawn(move || each(item)))
            .collect();
        running
            .into_iter()
            .map(|item| item.join().unwrap())
            .collect()
    })
}

/// The `p`th quantile of `values`, sorted.
fn quantile(values: &mut [i32], p: f64) -> f64 {
    values.sort_unstable();
    let at = ((values.len() as f64 - 1.0) * p).round() as usize;
    values.get(at).map_or(f64::NAN, |&v| f64::from(v))
}

/// The mean of `values`.
fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

/// `n` over `of`, as a share.
fn share(n: usize, of: usize) -> f64 {
    n as f64 / of as f64
}

/// The run (module docs).
#[test]
fn the_skylands_parity_report_prints_every_row_on_the_capture_seed() {
    let Some(g) = world() else {
        return;
    };
    let (g, all) = (&g, &hexes(&g));
    // The sections, each on a thread of its own, their rows kept in this order.
    let sections: Vec<Section> = vec![
        Box::new(|report| fields_rows(g, all, report)),
        Box::new(|report| slab_rows(g, report)),
        Box::new(|report| island_rows(g, all, report)),
        Box::new(|report| top_layer_rows(g, all, report)),
        Box::new(|report| ore_rows(g, all, report)),
        Box::new(|report| lot_rows(g, all, report)),
        Box::new(|report| kit_rows(g, all, report)),
        Box::new(|report| shaft_rows(g, all, report)),
        Box::new(|report| mana_rows(g, report)),
        Box::new(gem_box_rows),
    ];
    let report = std::thread::scope(|scope| {
        let running: Vec<_> = (sections.into_iter())
            .map(|section| {
                scope.spawn(|| {
                    let mut report = Report::default();
                    section(&mut report);
                    report
                })
            })
            .collect();
        Report(
            running
                .into_iter()
                .flat_map(|section| section.join().unwrap().0)
                .collect(),
        )
    });
    report.print();
    let unmeasured: Vec<&str> = (report.0.iter())
        .filter(|row| row.ours.contains("NaN") || row.ours.ends_with(" of 0"))
        .map(|row| row.name.as_str())
        .collect();
    assert!(unmeasured.is_empty(), "measured nothing: {unmeasured:?}");
}

/// The family fields (gap-1-4 §5's pooled targets; skylands.yaml's `ground.fields`) as the world
/// draws them, its land's seed, pooled as the note pooled them over every class of a family: S
/// over the highland grounds' hexes (the starts, zones 6 and 7 and their slabs), H over the
/// undead grounds' (zones 8-10 and their slabs), every eighth column each way.
fn fields_rows(g: &AdventureGround, all: &[(Hex, ZoneOf)], report: &mut Report) {
    const NOTE: &str = "gap-1-4 §5";
    let ground = &WorldKey::of(SKYLANDS).unwrap().file().ground;
    let field = |name: &str| -> Field {
        let value = ground.get("fields").and_then(|fields| fields.get(name));
        serde_norway::from_value(value.cloned().expect(name)).expect(name)
    };
    let (s, h) = (field("highland_s"), field("undead_h"));
    let seed = g.sky().unwrap().land().seed();
    let family = |grounds: [Biome; 3]| -> Vec<(i32, i32)> {
        let hexes = all.iter().filter(|(_, of)| grounds.contains(&of.ground));
        hexes
            .flat_map(|&(hex, _)| columns(g, hex, 200, 8))
            .collect()
    };
    let highland = family([
        Biome::IslandsHighlandsBig,
        Biome::IslandsHighlands,
        Biome::IslandsLakes,
    ]);
    let undead = family([
        Biome::IslandsUndeadBig,
        Biome::IslandsUndead,
        Biome::IslandsUndeadSmall,
    ]);
    let on = |columns: &[(i32, i32)], at: &dyn Fn(i32, i32) -> bool| {
        share(
            columns.iter().filter(|&&(x, z)| at(x, z)).count(),
            columns.len(),
        )
    };
    let s_at = |y: i32| on(&highland, &|x, z| fields::highland(&s, seed, x, z) == y);
    report.near(NOTE, "highland stone top S at 79", (0.198, 0.01), s_at(79));
    report.near(NOTE, "highland stone top S at 92", (0.172, 0.01), s_at(92));
    let h_85 = on(&undead, &|x, z| fields::undead(&h, seed, x, z) == 85);
    report.near(NOTE, "undead top H at 85", (0.084, 0.01), h_85);
}

/// A slab's rim and interior: per column the corner test puts in one of `hexes`, its distance
/// in from the hex's warped outline (0 outside), whether it lies on the lattice of every
/// `stride`th column each way, and its natural cells; every column within 26 of the outline (the
/// rims' bins), the lattice's further in. An interior row reads the lattice's alone, so that each
/// of its columns weighs alike, as the notes' do.
fn slab(g: &AdventureGround, hexes: &[Hex], stride: i32) -> Vec<(f64, bool, Natural)> {
    let land = g.sky().unwrap().land();
    let mut found = Vec::new();
    for &hex in hexes {
        let outline = Outline::of(g.layout(), hex);
        for (x, z) in columns(g, hex, 200, 1) {
            let d = outline.distance(x, z).max(0.0);
            let lattice = x % stride == 0 && z % stride == 0;
            if d < 26.0 || lattice {
                found.push((d, lattice, land.column(x, z)));
            }
        }
    }
    found
}

/// The slabs' rims, interiors and tops (gen-highlands_bigisland §3-§4, gen-undead_bigisland
/// §3-§4, gen-radiant_bigisland §4.1; plan U5's rows).
fn slab_rows(g: &AdventureGround, report: &mut Report) {
    let stone = |cells: &[(i32, Cell)]| cells.iter().filter(|(_, cell)| cell.kind == 3).count();
    // The highland slab: stone cells by floor(d), its interior's thickness, its tops.
    const HIGH: &str = "gen-highlands_bigisland";
    let columns = slab(g, &HIGHLAND_SLABS.map(|(q, r)| Hex::new(q, r)), 3);
    let rim = |bin: i32| {
        let near = columns
            .iter()
            .filter(|(d, _, cells)| *d as i32 == bin && stone(cells) > 0);
        mean(
            &near
                .map(|(.., cells)| stone(cells) as f64)
                .collect::<Vec<_>>(),
        )
    };
    for (bin, want) in [(1, 4.61), (5, 18.44), (10, 35.73), (20, 67.03)] {
        report.near(
            HIGH,
            &format!("stone cells at d {bin} (rim)"),
            (want, 0.5),
            rim(bin),
        );
    }
    let inside = columns
        .iter()
        .filter(|(d, lattice, cells)| *d >= 24.0 && *lattice && !cells.is_empty());
    let mut thick: Vec<i32> = inside
        .clone()
        .map(|(.., cells)| cells.len() as i32)
        .collect();
    report.near(
        HIGH,
        "interior thickness, median",
        (72.0, 2.0),
        quantile(&mut thick, 0.5),
    );
    let tops = inside.filter_map(|(.., cells)| cells.last().map(|&(y, _)| y));
    report.span(HIGH, "interior ground top, least-most", [81, 99], tops);
    // The undead slab: thickness by half-bin of d, its interior's, its tops.
    const UNDEAD: &str = "gen-undead_bigisland";
    let columns = slab(g, &UNDEAD_SLABS.map(|(q, r)| Hex::new(q, r)), 3);
    let rim = |bin: i32| {
        let near = columns
            .iter()
            .filter(|(d, _, cells)| (d * 2.0) as i32 == bin && stone(cells) > 0);
        mean(
            &near
                .map(|(.., cells)| cells.len() as f64)
                .collect::<Vec<_>>(),
        )
    };
    for (bin, want) in [(8, 7.85), (20, 19.16), (40, 35.91)] {
        let name = format!("thickness at d {} (rim)", f64::from(bin) / 2.0);
        report.near(UNDEAD, &name, (want, 0.5), rim(bin));
    }
    let inside: Vec<usize> = (columns.iter())
        .filter(|(d, lattice, cells)| *d >= 24.0 && *lattice && !cells.is_empty())
        .map(|(.., cells)| cells.len())
        .collect();
    let exact = inside.iter().filter(|&&t| t == 37).count();
    report.near(
        UNDEAD,
        "interior exactly 37 thick",
        (1.0, 0.03),
        share(exact, inside.len()),
    );
    let mut tops: Vec<i32> = (columns.iter())
        .filter(|(d, lattice, _)| *d >= 24.0 && *lattice)
        .filter_map(|(.., cells)| cells.last().map(|&(y, _)| y))
        .collect();
    report.near(
        UNDEAD,
        "interior ground top, median",
        (95.0, 2.0),
        quantile(&mut tops, 0.5),
    );
    // The radiant home: its interior's stone level S (22 or more in from either hex's outline).
    const RADIANT: &str = "gen-radiant_bigisland";
    let columns = slab(g, &RADIANT_HOME.map(|(q, r)| Hex::new(q, r)), 3);
    let levels: Vec<i32> = (columns.iter())
        .filter(|(d, lattice, _)| *d >= 22.0 && *lattice)
        .filter_map(|(.., cells)| {
            cells
                .iter()
                .rev()
                .find(|(_, c)| c.kind == 3)
                .map(|&(y, _)| y)
        })
        .collect();
    let at = |y: i32| share(levels.iter().filter(|&&s| s == y).count(), levels.len());
    report.near(
        RADIANT,
        "interior stone level S at 92",
        (0.443, 0.03),
        at(92),
    );
    report.near(
        RADIANT,
        "interior stone level S at 101",
        (0.350, 0.03),
        at(101),
    );
}

/// The island grounds' land, tops and thickness (gen-highlands §3-§5, gen-highlands_lakes
/// §1-§7, gen-undead §1-§5, gen-undead_small §2), as the grounds' tests measure them: every sixth
/// column within 136 of each of their hexes' sites; zone 7's whole hexes, as its note counts
/// them (its land's share rises towards every border, gap-1-4 §2, and a square round the site
/// leaves the corners out).
fn island_rows(g: &AdventureGround, all: &[(Hex, ZoneOf)], report: &mut Report) {
    let land = g.sky().unwrap().land();
    let sample = |biome: Biome, reach: i32| -> Vec<(i32, i32, Natural)> {
        let hexes = of_ground(all, biome);
        let columns = hexes.iter().flat_map(|&hex| columns(g, hex, reach, 6));
        columns.map(|(x, z)| (x, z, land.column(x, z))).collect()
    };
    // Zone 7: natural ground on 188,001 of its 377,927 columns (gen-highlands §1).
    const HL: &str = "gen-highlands";
    let zone7 = sample(Biome::IslandsHighlands, 200);
    let held = zone7.iter().filter(|(.., cells)| !cells.is_empty()).count();
    report.near(HL, "land share", (0.497, 0.03), share(held, zone7.len()));
    let tops = zone7.iter().filter_map(|(.., c)| c.last().map(|&(y, _)| y));
    report.span(HL, "ground top, least-most", [80, 98], tops);
    // Zone 6: the low ground under y 110 and the pond plates over it.
    const LAKES: &str = "gen-highlands_lakes";
    let zone6 = sample(Biome::IslandsLakes, 136);
    let low_cells = |cells: &[(i32, Cell)]| cells.iter().filter(|(y, _)| *y < 110).count();
    let low = zone6
        .iter()
        .filter(|(.., cells)| low_cells(cells) > 0)
        .count();
    report.near(
        LAKES,
        "low ground share",
        (0.534, 0.03),
        share(low, zone6.len()),
    );
    let plated: Vec<_> = zone6
        .iter()
        .filter(|&&(x, z, _)| land.plated(x, z))
        .collect();
    report.near(
        LAKES,
        "pond plate share",
        (0.183, 0.05),
        share(plated.len(), zone6.len()),
    );
    let wet = (plated.iter())
        .filter(|(.., cells)| {
            cells
                .last()
                .is_some_and(|(_, cell)| cell.kind == super::WATER_KIND)
        })
        .count();
    report.near(
        LAKES,
        "water on a plate's columns",
        (0.79, 0.05),
        share(wet, plated.len()),
    );
    let mut tops: Vec<i32> = (zone6.iter())
        .filter_map(|(.., cells)| cells.iter().rev().find(|(y, _)| *y < 110).map(|&(y, _)| y))
        .collect();
    report.near(
        LAKES,
        "low ground top, median",
        (88.0, 3.0),
        quantile(&mut tops, 0.5),
    );
    // Zone 8.
    const UD: &str = "gen-undead";
    let zone8 = sample(Biome::IslandsUndead, 136);
    let held: Vec<_> = zone8
        .iter()
        .filter(|(.., cells)| !cells.is_empty())
        .collect();
    report.near(
        UD,
        "land share",
        (0.618, 0.03),
        share(held.len(), zone8.len()),
    );
    // The top, not H: §4's H (mean 97.84) less its terraces' drops, two on S (19.8 %) and one on
    // G1 (26.3 %), 97.18, the capture's clean tops' mean.
    let tops: Vec<f64> = held
        .iter()
        .map(|(.., c)| f64::from(c.last().unwrap().0))
        .collect();
    report.near(UD, "ground top, mean", (97.18, 2.0), mean(&tops));
    let mut thick: Vec<i32> = held.iter().map(|(.., c)| c.len() as i32).collect();
    report.near(
        UD,
        "thickness, median",
        (5.0, 1.0),
        quantile(&mut thick, 0.5),
    );
    // Zones 9 and 10.
    const SMALL: &str = "gen-undead_small";
    let small = sample(Biome::IslandsUndeadSmall, 136);
    let held: Vec<_> = small
        .iter()
        .filter(|(.., cells)| !cells.is_empty())
        .collect();
    report.near(
        SMALL,
        "ground share",
        (0.436, 0.03),
        share(held.len(), small.len()),
    );
    let mut tops: Vec<i32> = held.iter().map(|(.., c)| c.last().unwrap().0).collect();
    report.near(
        SMALL,
        "highest natural cell, median",
        (100.0, 3.0),
        quantile(&mut tops, 0.5),
    );
}

/// What the capture saw of each ground's top layer (skylands.yaml's OBSERVED rows, gap-1-3): its
/// note, the f9 layer whose rows draw it, its plants' share of its open tops, and its decorations
/// per 10,000 clean grass tops.
#[rustfmt::skip]
const TOP_LAYER: [(Biome, &str, &str, f64, f64); 8] = [
    (Biome::IslandsHighlandsBig, "gen-highlands_bigisland", "/islands_highlands", 0.0220, 13.0),
    (Biome::IslandsHighlands, "gen-highlands", "/islands_highlands", 0.0242, 11.4),
    (Biome::IslandsLakes, "gen-highlands_lakes", "/islands_highlands", 0.0208, 8.33),
    (Biome::IslandsUndeadBig, "gen-undead_bigisland", "/islands_undead", 0.0216, 13.03),
    (Biome::IslandsUndead, "gen-undead", "/islands_undead", 0.0211, 15.1),
    (Biome::IslandsUndeadSmall, "gen-undead_small", "/islands_undead_small", 0.0225, 1.4),
    (Biome::RadiantBigIsland, "gen-radiant_bigisland", "/radiant01", 0.0228, 25.54),
    (Biome::RadiantIslands, "gen-radiant", "/radiant01", 0.0200, 21.11),
];

/// Each ground's plants and decorations, as the top layer's tests measure them (gems G37): in
/// a window of 100 round its first hexes' sites, the plants on every second column's open top
/// (the plant rows' `on`), the decorations' pivots (not the props') per clean grass top (no lot,
/// kit or plate, 6 or more from another hex), ± 15 %.
fn top_layer_rows(g: &AdventureGround, all: &[(Hex, ZoneOf)], report: &mut Report) {
    const HALF: i32 = 92;
    let sky: &SkyGround = g.sky().unwrap();
    let land = sky.land();
    let grounds = on_threads(&TOP_LAYER, |&(biome, note, layer, plants, per_10k)| {
        let mut report = Report::default();
        let ground = &biome.row().ground;
        let on_stone = matches!(biome, Biome::IslandsUndead | Biome::IslandsUndeadSmall);
        let on_dirt = biome == Biome::RadiantIslands;
        let open = |cell: Cell| {
            cell == ground.surface
                || (on_stone && cell == ground.stone)
                || (on_dirt && cell == ground.soil)
        };
        let (mut tops, mut grown, mut clean, mut pivots) = (0, 0, 0, 0);
        // As the layer's own test: the first three of its hexes whose zone draws the layer.
        let drawn = |&hex: &Hex| {
            let [x, z] = g.layout().site(hex).map(|v| v.floor() as i32);
            let zone = land.zone_at(x, z).map(|zone| &g.recipe().zones[zone]);
            zone.is_some_and(|zone| zone.layers.iter().any(|l| l.ends_with(layer)))
        };
        for hex in of_ground(all, biome).into_iter().filter(drawn).take(3) {
            let [cx, cz] = g.layout().site(hex).map(|v| v.floor() as i32);
            let side = 2 * (HALF + 6) + 1;
            let index = |x: i32, z: i32| ((x - cx + HALF + 6) * side + z - cz + HALF + 6) as usize;
            let grid: Vec<Hex> = (cx - HALF - 6..=cx + HALF + 6)
                .flat_map(|x| (cz - HALF - 6..=cz + HALF + 6).map(move |z| (x, z)))
                .map(|(x, z)| g.layout().column_hex(x, z))
                .collect();
            let away = |x: i32, z: i32| {
                (-6..=6).all(|dx: i32| {
                    (-6..=6).all(|dz: i32| {
                        dx * dx + dz * dz >= 36 || grid[index(x + dx, z + dz)] == hex
                    })
                })
            };
            let ours =
                |x: i32, z: i32| grid[index(x, z)] == hex && land.biome_at(x, z) == Some(biome);
            for x in cx - HALF..=cx + HALF {
                for z in cz - HALF..=cz + HALF {
                    if !ours(x, z) {
                        continue;
                    }
                    let natural = land.column(x, z);
                    let grass = natural
                        .last()
                        .is_some_and(|&(_, cell)| cell == ground.surface);
                    let taken =
                        g.lot_of(x, z).is_some() || !g.dungeons_covering(x, z, 0).is_empty();
                    if grass && !taken && !land.plated(x, z) && away(x, z) {
                        clean += 1;
                    }
                    if (x + z) % 2 == 0 {
                        let made = g.islands_dry(sky, x, z);
                        if open(made.cell(made.top_solid())) {
                            tops += 1;
                            grown += usize::from(made.plant.is_some());
                        }
                    }
                }
            }
            let (low, high) = ([cx - HALF, cz - HALF], [cx + HALF, cz + HALF]);
            let standing = g.pivots_in(low, high).into_iter().filter(|p| p.tier < 3);
            pivots += standing
                .filter(|p| ours(p.placed.origin[0], p.placed.origin[2]))
                .count();
        }
        report.near(
            note,
            "plants on open tops",
            (plants, plants * 0.15),
            share(grown, tops),
        );
        let density = share(pivots, clean) * 10_000.0;
        let name = "decorations per 10k clean grass tops";
        report.near(note, name, (per_10k, per_10k * 0.15), density);
        report
    });
    report
        .0
        .extend(grounds.into_iter().flat_map(|ground| ground.0));
}

/// Ore nodes per 1,000 land columns by ground (gen notes; skylands.yaml `ore`): none on the
/// starts and zone 11, every sixth column of every hex of a ground within the rings.
fn ore_rows(g: &AdventureGround, all: &[(Hex, ZoneOf)], report: &mut Report) {
    let land = g.sky().unwrap().land();
    let rows: [OreRow; 6] = [
        (
            "gen-highlands_bigisland",
            "starts and zone 11 (none)",
            |of, role| role == ZoneRole::Start || of.host == 11,
            0.0,
            0.0,
        ),
        (
            "gen-highlands_bigisland",
            "zones 6-7 alternates",
            |of, _| of.alt && of.ground == Biome::IslandsHighlandsBig,
            0.204,
            0.05,
        ),
        (
            "gen-highlands",
            "zone 7",
            |of, _| of.ground == Biome::IslandsHighlands,
            0.29,
            0.05,
        ),
        (
            "gen-undead_bigisland",
            "zones 8-10 alternates",
            |of, _| of.alt && of.ground == Biome::IslandsUndeadBig,
            0.30,
            0.05,
        ),
        (
            "gen-undead",
            "zone 8",
            |of, _| of.ground == Biome::IslandsUndead,
            0.42,
            0.08,
        ),
        (
            "gen-undead_small",
            "zones 9-10",
            |of, _| of.ground == Biome::IslandsUndeadSmall,
            0.28,
            0.06,
        ),
    ];
    for (note, name, holds, want, by) in rows {
        let (mut columns_held, mut nodes) = (0, 0);
        for &(hex, of) in all {
            let role = g.recipe().zones[of.host].role;
            if !holds(&of, role) {
                continue;
            }
            let [sx, sz] = g.layout().site(hex).map(|v| v.floor() as i32);
            let (low, high) = ([sx - 200, sz - 200], [sx + 200, sz + 200]);
            let seeded = g.ore_nodes_near(low, high).into_iter();
            nodes += seeded
                .filter(|node| g.layout().column_hex(node.seed[0], node.seed[2]) == hex)
                .count();
            let held = columns(g, hex, 200, 6)
                .into_iter()
                .filter(|&(x, z)| !land.column(x, z).is_empty());
            columns_held += held.count() * 36;
        }
        let rate = share(nodes, columns_held) * 1_000.0;
        report.near(
            note,
            &format!("ore nodes per 1k land columns, {name}"),
            (want, by),
            rate,
        );
    }
}

/// The lots (gen-highlands_bigisland §11, gen-radiant_bigisland §6, gen-highlands §9; plan U9
/// test 2).
fn lot_rows(g: &AdventureGround, all: &[(Hex, ZoneOf)], report: &mut Report) {
    let origins: BTreeSet<[i32; 2]> = g.plots().iter().map(|plot| plot.origin).collect();
    let layout = g.layout();
    let hex_of = |[x, z]: [i32; 2]| layout.column_hex(x + 8, z + 8);
    // The whole map columns of `hexes`, and the lots among them.
    let whole = |hexes: &[Hex]| {
        let mut found = Vec::new();
        for &hex in hexes {
            let [sx, sz] = layout.site(hex).map(|v| v.floor() as i32);
            let corners = |v: i32| ((v - 208).div_euclid(16) * 16..v + 208).step_by(16);
            for x in corners(sx) {
                for z in corners(sz) {
                    let inside =
                        (0..16).all(|a| (0..16).all(|b| layout.column_hex(x + a, z + b) == hex));
                    if inside {
                        found.push([x, z]);
                    }
                }
            }
        }
        let lots = found.iter().filter(|at| origins.contains(*at)).count();
        (lots, found.len())
    };
    const HIGH: &str = "gen-highlands_bigisland";
    let (lots, of) = whole(&[Hex::new(-4, 0)]);
    report.near(
        HIGH,
        "(-4,0) map columns that are lots",
        (0.113, 0.02),
        share(lots, of),
    );
    const RADIANT: &str = "gen-radiant_bigisland";
    let home = of_ground(all, Biome::RadiantBigIsland);
    let (lots, of) = whole(&home);
    report.near(
        RADIANT,
        "zone 11 map columns that are lots",
        (0.107, 0.02),
        share(lots, of),
    );
    let edges = (origins.iter())
        .filter(|&&at| home.contains(&hex_of(at)))
        .filter(|&&[x, z]| origins.contains(&[x + 16, z]) || origins.contains(&[x, z + 16]))
        .count();
    report.text(
        RADIANT,
        "zone 11 lots sharing an edge",
        "0",
        edges.to_string(),
        edges == 0,
    );
    const HL: &str = "gen-highlands";
    let zone7: Vec<Hex> = (all.iter())
        .filter(|(_, of)| of.ground == Biome::IslandsHighlands)
        .map(|&(hex, _)| hex)
        .collect();
    let lots = origins
        .iter()
        .filter(|&&at| zone7.contains(&hex_of(at)))
        .count();
    report.near(
        HL,
        "lots per zone-7 hex",
        (1.6, 0.5),
        share(lots, zone7.len()),
    );
}

/// The kits and their records, crews and portals (gap-1-6 §3, mobs-bosses §2 and §5; plan U9
/// test 1, U10), every kit of the rings.
fn kit_rows(g: &AdventureGround, all: &[(Hex, ZoneOf)], report: &mut Report) {
    const NOTE: &str = "gap-1-6";
    let land = g.sky().unwrap().land();
    let (mut larges, mut odd, mut plugs) = (0, 0, Vec::new());
    let mut lairs_by: [(usize, usize); 3] = [(0, 0); 3];
    let (mut placed, mut anchors, mut air) = (Vec::new(), Vec::new(), Vec::new());
    for &(hex, of) in all {
        let found = g.dungeons_of(hex);
        let is_odd = hex.q.rem_euclid(2) == 1 && hex.r.rem_euclid(2) == 1;
        if is_odd && (6..=10).contains(&of.host) {
            odd += 1;
            let large: Vec<_> = found
                .iter()
                .filter(|d| d.class == KitClass::Large)
                .collect();
            if let [large] = &large[..] {
                let [x, y, z] = large.origin;
                larges += usize::from([x, z] == square_centre(g.layout().site(hex)));
                plugs.push(y);
            }
        }
        let lairs = found.iter().filter(|d| d.class == KitClass::Lair);
        if !of.alt {
            let row = match of.ground {
                Biome::IslandsHighlands | Biome::IslandsLakes => Some(0),
                Biome::IslandsUndead => Some(1),
                Biome::IslandsUndeadSmall => Some(2),
                _ => None,
            };
            if let Some(row) = row {
                lairs_by[row].0 += lairs.clone().count();
                lairs_by[row].1 += 1;
            }
        }
        for lair in lairs {
            let [x, _, z] = lair.origin;
            anchors.push([x, z]);
            if lair.in_air() {
                air.push(lair.record_spot()[1]);
            }
        }
        placed.extend(found.iter().cloned());
    }
    report.rule(
        NOTE,
        "odd-odd hexes of zones 6-10 with one Large on its square's centre",
        "all (11 of 11 seen)",
        (larges, odd),
    );
    report.inside(NOTE, "Large plugs, least-most", [82, 95], &plugs);
    let layers = [
        ("lair_highlands, zones 6-7", 2.0, 1.0),
        ("lair_undead, zone 8", 3.0, 1.0),
        ("lair_undead, zones 9-10", 3.5, 1.0),
    ];
    for ((name, want, by), (lairs, hexes)) in layers.into_iter().zip(lairs_by) {
        report.near(
            NOTE,
            &format!("lairs per normal hex, {name}"),
            (want, by),
            share(lairs, hexes),
        );
    }
    report.spaced(NOTE, "lair anchors' least spacing", 31, &anchors);
    report.inside(NOTE, "air lairs' record y, least-most", [54, 181], &air);
    // The pads: one a start, its record its origin + (-1, 22, -1).
    let starts = (g.recipe().zones.iter())
        .filter(|zone| zone.role == ZoneRole::Start)
        .count();
    let pads = (g.shrines().iter())
        .filter(|shrine| {
            let [x, y, z] = shrine.dungeon.origin;
            shrine.pad == "shrine/islands/spawn_pad_01"
                && shrine.record_spot() == [x - 1, y - 5 + 22, z - 1]
        })
        .count();
    report.rule(
        NOTE,
        "starts with the islands pad, record at origin + (-1, 22, -1)",
        "all",
        (pads, starts),
    );
    // Over the void: a land kit's anchor column with no natural ground.
    let land_kits: Vec<&Arc<PlacedDungeon>> = placed.iter().filter(|d| !d.in_air()).collect();
    let over = (land_kits.iter())
        .filter(|d| land.natural_top(d.origin[0], d.origin[2]).is_some())
        .count();
    report.rule(
        "playtest 1",
        "land Larges and lairs over natural ground",
        "all",
        (over, land_kits.len()),
    );
    // The crews: a Large's boss controller and a lair's, each with its quest, a lair's residents.
    let crewed = |d: &PlacedDungeon| {
        let zone = g.zone_at(d.origin[0], d.origin[2]);
        let biome = zone.map(|zone| g.recipe().zones[zone].biome);
        let plan = biome.and_then(|biome| KitPlan::of_ground(g, d, biome));
        plan.is_some_and(|plan| {
            let quest = plan.boss.as_ref().is_some_and(|boss| boss.quest.is_some());
            quest && (d.class == KitClass::Large || !plan.residents.is_empty())
        })
    };
    let of_class = |class| placed.iter().filter(move |d| d.class == class);
    let large_crews = of_class(KitClass::Large).filter(|d| crewed(d)).count();
    let name = "Larges whose boss controller runs a quest";
    report.rule(
        "mobs-bosses §5",
        name,
        "all",
        (large_crews, of_class(KitClass::Large).count()),
    );
    // A radiant lair is a Dark Heart's, its prisms and no crew, as the Sky Realm's.
    let crewed_lairs =
        of_class(KitClass::Lair).filter(|d| !d.kit.name.starts_with("lair/radiant/"));
    let lair_crews = crewed_lairs.clone().filter(|d| crewed(d)).count();
    let name = "highland and undead lairs with a quest controller and residents";
    report.rule(
        "mobs-bosses §2",
        name,
        "all",
        (lair_crews, crewed_lairs.count()),
    );
    // The portals: each one's destination open for a player's feet and head, over a floor of
    // some height, not into the ground or over the void.
    let chunks: Vec<&[Arc<PlacedDungeon>]> = placed.chunks(placed.len().div_ceil(8)).collect();
    let counted = on_threads(&chunks, |chunk| {
        let (mut portals, mut landing) = (0, 0);
        for d in *chunk {
            let plan = PortalPlan::of(d, &g.dungeon_cells(d));
            for portal in plan.teleporters.iter().chain(&plan.quest) {
                let [x, y, z] = portal.to.map(|v| v.floor() as i32);
                let floor = (1..=y).any(|k| g.solid(x, y - k, z));
                landing += usize::from(!g.solid(x, y, z) && !g.solid(x, y + 1, z) && floor);
                portals += 1;
            }
        }
        (portals, landing)
    });
    let (portals, landing) = (counted.iter()).fold((0, 0), |(p, l), &(a, b)| (p + a, l + b));
    let name = "kit portals leading into the open over a floor";
    report.rule("playtest 1", name, "all", (landing, portals));
}

/// The shafts (gen-undead §1, gen-undead_small §4.1; plan U11 test 1): the 2 × 2 bases of
/// kind 159 at `y` 0 (`e_a2_pit_aircurrent`), one sample of each on every second column, in a
/// window of 128 round a zone-7 and a zone-8 hex's sites. They read the pipeline's `shafts`
/// stage (G39).
fn shaft_rows(g: &AdventureGround, all: &[(Hex, ZoneOf)], report: &mut Report) {
    const NOTE: &str = "gen-undead";
    let hexes =
        [Biome::IslandsHighlands, Biome::IslandsUndead].map(|biome| of_ground(all, biome)[0]);
    let (mut bases, mut columns) = (Vec::new(), 0);
    for hex in hexes {
        let [cx, cz] = g
            .layout()
            .site(hex)
            .map(|v| (v.floor() as i32).div_euclid(2) * 2);
        for x in (cx - 128..cx + 128).step_by(2) {
            for z in (cz - 128..cz + 128).step_by(2) {
                columns += 4;
                if g.cell(x, 0, z).kind == AIR_CURRENT {
                    bases.push([x, z]);
                }
            }
        }
    }
    let rate = share(bases.len(), columns) * 10_000.0;
    report.near(NOTE, "shafts per 10k columns", (1.13, 0.2), rate);
    report.spaced(NOTE, "shafts' least spacing", 13, &bases);
}

/// The mana points of `islands_aircurrents` on the start (-4, 0) (gap-1-7 §9; plan U10 test 2):
/// their rate per land column, their roster, each at its column's top + 1 (+ 2 over a plant), and
/// those on a tree's top (kind 21), which stand there too.
fn mana_rows(g: &AdventureGround, report: &mut Report) {
    const NOTE: &str = "gap-1-7 §9";
    static SEARCH: fn(crate::data::MobId) -> Option<f32> = |_| Some(14.0);
    let data = Data::builtin();
    let mana = ["diatryma_mana_air", "beeniebot_mana"].map(|name| data.find(name).unwrap());
    let recipe = g.recipe();
    let [sx, sz] = g.spawn_column();
    let laying = crate::spawner::Laying {
        seed: u64::from(SEED),
        spawn: [
            sx as f32 + 0.5,
            g.top_solid(sx, sz) as f32 + 1.0,
            sz as f32 + 0.5,
        ],
        level: LEVEL,
        npc_tags: recipe.lists_npc_tags(),
        quest_elites: recipe.promotes_quest_elites(),
        world_boss: recipe.world_boss_share(),
        invasion: recipe.lists_invasion(),
        data,
        search: &SEARCH,
    };
    let bounds = libretrv_store::Aabb::from_corners([-8_192, 0, -8_192], [8_192, 255, 8_192]);
    let open = crate::spawner::OpenGround {
        ground: g,
        bounds: &bounds,
    };
    let land = g.sky().unwrap().land();
    let start = Hex::new(-4, 0);
    let [cx, cz] = g.layout().site(start).map(|v| v.floor() as i32);
    let (mut land_columns, mut drawn, mut placed, mut on_trees) = (0, [0usize; 2], 0, 0);
    for ox in ((cx - 160).div_euclid(16)..=(cx + 160).div_euclid(16)).map(|v| v * 16) {
        for oz in ((cz - 160).div_euclid(16)..=(cz + 160).div_euclid(16)).map(|v| v * 16) {
            for (x, z) in (ox..ox + 16).flat_map(|x| (oz..oz + 16).map(move |z| (x, z))) {
                let ours = g.layout().column_hex(x, z) == start;
                land_columns += usize::from(ours && land.natural_top(x, z).is_some());
            }
            for resident in crate::spawner::populate([ox, oz], &open, &laying) {
                let [x, y, z] = resident.home;
                let Some(at) = mana.iter().position(|&kind| kind == resident.kind) else {
                    continue;
                };
                if g.layout().column_hex(x, z) != start {
                    continue;
                }
                drawn[at] += 1;
                let top = g.top_solid(x, z);
                let plant = g.solid(x, top + 1, z);
                placed += usize::from(y == top + 1 + i32::from(plant));
                on_trees += usize::from(!plant && g.cell(x, top, z).kind == 21 && y == top + 1);
            }
        }
    }
    let points = drawn.iter().sum::<usize>();
    report.near(
        NOTE,
        "mana points per 10k land columns",
        (2.49, 0.6),
        share(points, land_columns) * 10_000.0,
    );
    report.near(
        NOTE,
        "diatryma_mana_air share of them",
        (0.784, 0.078),
        share(drawn[0], points),
    );
    report.rule(
        NOTE,
        "points at the top + 1 (+ 2 over a plant)",
        "all",
        (placed, points),
    );
    let ok = on_trees > 0;
    report.text(
        NOTE,
        "points on a tree's top (kind 21) at its top + 1",
        "some",
        on_trees.to_string(),
        ok,
    );
}

/// The gem boxes a `gem_box` roll gives in the Skylands (data/loot.yaml `gem_box_colours`):
/// OBSERVED the quest chest's `tier5_yellow` at level 8; FACT the world's adventure counts
/// `tier5_yellow` to `tier12_yellow` (notes/sky/resources-loot.md).
fn gem_box_rows(report: &mut Report) {
    const NOTE: &str = "resources-loot";
    let loot = Data::builtin().loot();
    let at = |level: u8| loot.gem_box(level, Some(SKYLANDS)).unwrap_or_default();
    let eight = at(LEVEL);
    let ok = eight == "item/lootbox/gems/tier5_yellow";
    report.text(
        NOTE,
        "level 8's gem box",
        "tier5_yellow",
        eight.replace("item/lootbox/gems/", ""),
        ok,
    );
    let yellow = (8..=15)
        .filter(|&level| at(level) == format!("item/lootbox/gems/tier{}_yellow", level - 3));
    report.rule(
        NOTE,
        "levels 8-15 whose gem box is the level's Air box",
        "all",
        (yellow.count(), 8),
    );
}
