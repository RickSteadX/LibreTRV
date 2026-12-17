//! The Cursed Skylands' air-current shafts (notes/sky/plan.md U11, stage 10; gems G39), by the
//! file's `islands_aircurrents` row `shafts` (OBSERVED, notes/sky/gap-1-7.md sections 2 to 5: 199
//! shafts, 1.13 per 10,000 non-Abyss block columns, one world-level process):
//!
//! - **Candidates.** Each world-aligned square of `square` blocks draws its own, [`SLOTS`] slots
//!   each holding one by a chance (a binomial count near a Poisson one of mean `lambda`; OBSERVED
//!   Poisson per square, the mean ours, tuned to the kept rate). A candidate is a 2 × 2 whose
//!   corner lies `offset` into the square on both axes (OBSERVED 13-116 × 11-115; uniform INFERRED,
//!   the capture's hot offsets UNKNOWN and not drawn), turned a uniform quarter turn (OBSERVED
//!   56/47/47/50).
//! - **Kept**, in slot order, where its zone lists the layer (none in the Abyss, OBSERVED 0 in
//!   463,340 columns); no column of another ground, another zone or a zone's alternate, lies within
//!   `zone_margin` of the 2 × 2 (OBSERVED 0 within 6 against 21.4 expected; a push inward instead
//!   UNKNOWN); no column holding a kind of `objects` (trees, kits, lots) through the lots and kits
//!   (`islands_dry`) lies within `object_margin` (INFERRED, m 2 the model's fit); and no kept shaft
//!   lies within `spacing`, the larger of x and z (OBSERVED minimum 13).
//! - **Stamped** at `y` 0 (FACT, `blueprints/e_a2_pit_aircurrent`: 2 × 1 × 2 cells of value 110):
//!   four [`AIR_CURRENT`] seeds with the no-item bit, the turn and `value`, which [`super::lift`]
//!   lifts as a source of that value: 110 − y up to `y` 110 or under the first cell that is not
//!   air (OBSERVED 430 of 430 stopped under the lowest solid; water INFERRED to stop it). Every cell
//!   carries the empty block entity, as every current (OBSERVED 68,721 of 68,721).

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use libretrv_content::kiwi::Cell;

use super::{AIR_CURRENT, Made, SkyGround, lift};
use crate::adventure::{AdventureGround, Recent};
use crate::columns::{NO_ITEM_CELL_BIT, SKY_LIGHT};
use crate::worldgen::mix;
use crate::worlds::Realm;
use crate::worlds::adventure2::Adventure2;

/// The slots a square's candidates are drawn in (ours): each holds one by `lambda / SLOTS`.
const SLOTS: u64 = 64;

/// The squares whose shafts [`Memo`] keeps a generation (ours: some hundred squares around the
/// players).
const SHAFT_MEMO: usize = 1_024;

/// A kept shaft: the min corner of its 2 × 2 and its quarter turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::adventure) struct Shaft {
    corner: [i32; 2],
    turn: u8,
}

impl Shaft {
    /// Whether its 2 × 2 holds the block column `(x, z)`.
    fn covers(self, x: i32, z: i32) -> bool {
        let [cx, cz] = self.corner;
        (cx..=cx + 1).contains(&x) && (cz..=cz + 1).contains(&z)
    }
}

/// The kept shafts of each square read lately; a clone starts empty.
#[derive(Clone)]
pub(in crate::adventure) struct Memo(Recent<(i32, i32), Arc<[Shaft]>>);

impl Default for Memo {
    fn default() -> Self {
        Self(Recent::new(SHAFT_MEMO))
    }
}

/// The file's `shafts` row (module docs).
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ShaftRow {
    square: i32,
    lambda: f64,
    offset: [i32; 2],
    zone_margin: i32,
    object_margin: i32,
    spacing: i32,
    objects: Vec<u16>,
    value: u32,
    #[serde(default, rename = "src")]
    _src: String,
}

/// The shafts' rule: the f9 path of the layer whose row it is, and the row.
#[derive(Debug)]
pub(in crate::adventure) struct ShaftRule {
    path: String,
    row: ShaftRow,
}

impl ShaftRule {
    /// The rule of `file`'s layers, where a row of them has a `shafts` block that is not empty.
    ///
    /// # Panics
    ///
    /// On a `shafts` block that does not read: the files are built in.
    fn of(file: &Adventure2) -> Option<Self> {
        (file.layers.as_mapping()?.iter()).find_map(|(path, row)| {
            let shafts = row.get("shafts")?;
            if shafts
                .as_mapping()
                .is_none_or(serde_norway::Mapping::is_empty)
            {
                return None;
            }
            let path = path.as_str()?.to_owned();
            let row = serde_norway::from_value(shafts.clone())
                .unwrap_or_else(|e| panic!("{} layers.{path}.shafts: {e}", file.key));
            Some(Self { path, row })
        })
    }

    /// The rule of the built-in file `file`, read once.
    fn of_file(file: &'static Adventure2) -> Option<&'static Self> {
        type Read = Vec<(&'static Adventure2, Option<&'static ShaftRule>)>;
        static READ: OnceLock<Mutex<Read>> = OnceLock::new();
        let mut read =
            (READ.get_or_init(Mutex::default).lock()).unwrap_or_else(PoisonError::into_inner);
        if let Some(&(_, rule)) = read.iter().find(|(at, _)| std::ptr::eq(*at, file)) {
            return rule;
        }
        // A file or two, read once a process: kept for the process's life.
        let rule: Option<&'static Self> = Self::of(file).map(|rule| &*Box::leak(Box::new(rule)));
        read.push((file, rule));
        rule
    }

    /// A seed of a shaft turned `turn` (module docs).
    fn seed(&self, turn: u8) -> Cell {
        Cell {
            kind: AIR_CURRENT,
            data: NO_ITEM_CELL_BIT | u32::from(turn & 3) << 27 | self.row.value,
            light: SKY_LIGHT,
        }
    }
}

/// The draw's fraction of `hash`, in `[0, 1)`: its top 53 bits, exact in an f64.
fn unit(hash: u64) -> f64 {
    (hash >> 11) as f64 / (1u64 << 53) as f64
}

impl Made {
    /// The column with `seed` at `y` 0 in place of whatever stood there, its air currents lifted
    /// anew: a shaft's stamp.
    fn seeded(&self, seed: Cell) -> Self {
        let mut cells = self.cells.to_vec();
        match cells.first() {
            Some(&(0, _)) => cells[0].1 = seed,
            _ => cells.insert(0, (0, seed)),
        }
        lift(&mut cells);
        Self {
            cells: cells.into(),
            records: (self.records.iter())
                .filter(|(y, _)| *y != 0)
                .cloned()
                .collect(),
            plant: self.plant.filter(|(y, _)| *y != 0),
        }
    }
}

impl AdventureGround {
    /// Stage 10 of the Skylands' block column `(x, z)`, `made` through its water and layer
    /// services: its shaft's seed and run, where a kept shaft covers it (module docs).
    pub(in crate::adventure) fn shafts(&self, made: Made, x: i32, z: i32) -> Made {
        let (Some(rule), Some(sky)) = (self.shaft_rule(), self.sky.as_ref()) else {
            return made;
        };
        let square = (x.div_euclid(rule.row.square), z.div_euclid(rule.row.square));
        let kept = self.kept_shafts(sky, rule, square);
        match kept.iter().find(|shaft| shaft.covers(x, z)) {
            Some(shaft) => made.seeded(rule.seed(shaft.turn)),
            None => made,
        }
    }

    /// The shafts whose corners lie in the box from `low` to `high` (block columns, both
    /// inclusive), each its 2 × 2's min corner and its quarter turn; none in a world without them.
    #[must_use]
    pub fn air_shafts_in(&self, low: [i32; 2], high: [i32; 2]) -> Vec<([i32; 2], u8)> {
        let (Some(rule), Some(sky)) = (self.shaft_rule(), self.sky.as_ref()) else {
            return Vec::new();
        };
        let square = |v: i32| v.div_euclid(rule.row.square);
        let mut found = Vec::new();
        for gx in square(low[0])..=square(high[0]) {
            for gz in square(low[1])..=square(high[1]) {
                let kept = self.kept_shafts(sky, rule, (gx, gz));
                let within = kept.iter().filter(|shaft| {
                    let [x, z] = shaft.corner;
                    (low[0]..=high[0]).contains(&x) && (low[1]..=high[1]).contains(&z)
                });
                found.extend(within.map(|shaft| (shaft.corner, shaft.turn)));
            }
        }
        found
    }

    /// Its file's shafts' rule, an adventure2 file's that has one.
    fn shaft_rule(&self) -> Option<&'static ShaftRule> {
        match self.recipe.realm {
            Realm::Adventure2(key) if self.islands() => ShaftRule::of_file(key.file()),
            _ => None,
        }
    }

    /// The kept shafts of the square `square`, drawn or read from the memo.
    fn kept_shafts(&self, sky: &SkyGround, rule: &ShaftRule, square: (i32, i32)) -> Arc<[Shaft]> {
        if let Some(kept) = self.isles.shafts.0.get(&square) {
            return kept;
        }
        let kept: Arc<[Shaft]> = self.draw_shafts(sky, rule, square).into();
        self.isles.shafts.0.put(square, Arc::clone(&kept));
        kept
    }

    /// [`AdventureGround::kept_shafts`], worked out (module docs).
    fn draw_shafts(&self, sky: &SkyGround, rule: &ShaftRule, (gx, gz): (i32, i32)) -> Vec<Shaft> {
        let row = &rule.row;
        let seed = mix(sky.land().seed() ^ mix(0x5AF7 ^ mix(gx as u64 ^ mix(gz as u64))));
        let span = (row.offset[1] - row.offset[0] + 1).max(1) as u64;
        let mut kept: Vec<Shaft> = Vec::new();
        for slot in 0..SLOTS {
            let draw = |salt: u64| mix(seed ^ mix(slot << 4 | salt));
            // A power of two: the product is exact.
            if unit(draw(0)) * SLOTS as f64 >= row.lambda {
                continue;
            }
            // Within the square: the conversions are exact.
            let offset = |salt| row.offset[0] + (draw(salt) % span) as i32;
            let corner = [gx * row.square + offset(1), gz * row.square + offset(2)];
            let near = |shaft: &Shaft| {
                let [dx, dz] = [0, 1].map(|axis| (shaft.corner[axis] - corner[axis]).abs());
                dx.max(dz) < row.spacing
            };
            if kept.iter().any(near)
                || !self.shaft_zone_clear(sky, rule, corner)
                || !self.shaft_objects_clear(sky, rule, corner)
            {
                continue;
            }
            // Two bits: the conversion is exact.
            let turn = (draw(3) & 3) as u8;
            kept.push(Shaft { corner, turn });
        }
        kept
    }

    /// Whether the 2 × 2 at `corner` lies in a zone that lists the layer, with no column of
    /// another ground within the margin.
    fn shaft_zone_clear(&self, sky: &SkyGround, rule: &ShaftRule, [cx, cz]: [i32; 2]) -> bool {
        let land = sky.land();
        let (Some(ground), Some(zone)) = (land.ground_at(cx, cz), land.zone_at(cx, cz)) else {
            return false;
        };
        let m = rule.row.zone_margin;
        self.recipe.zones[zone].layers.contains(&rule.path.as_str())
            && (cx - m..=cx + 1 + m)
                .all(|x| (cz - m..=cz + 1 + m).all(|z| land.ground_at(x, z) == Some(ground)))
    }

    /// Whether no object lies within the margin of the 2 × 2 at `corner`: no column holding a cell
    /// of `objects` (a kit's, a pad's, a prop's or a lot's) through its lots and kits, and no
    /// decoration's rooted column, one with a cell at or under its origin (its trunk, roots or
    /// body: a canopy over a shaft does not block one, OBSERVED 2 of 199; INFERRED, the blocking
    /// footprint smaller than the canopy, notes/sky/gap-1-7.md section 4.4).
    fn shaft_objects_clear(&self, sky: &SkyGround, rule: &ShaftRule, [cx, cz]: [i32; 2]) -> bool {
        let m = rule.row.object_margin;
        let (low, high) = ([cx - m, cz - m], [cx + 1 + m, cz + 1 + m]);
        let columns = || (low[0]..=high[0]).flat_map(|x| (low[1]..=high[1]).map(move |z| (x, z)));
        let rooted = |grown: &super::Grown| {
            columns().any(|(x, z)| {
                let (lx, lz) = grown.local(x, z);
                (grown.decoration.column(lx, lz).first()).is_some_and(|&(dy, _)| dy <= 0)
            })
        };
        let object = |&(_, cell): &(i32, Cell)| rule.row.objects.contains(&cell.kind);
        !self.decor_in(sky, low, high).iter().any(rooted)
            && columns().all(|(x, z)| !self.islands_dry(sky, x, z).cells.iter().any(object))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::Arc;

    use libretrv_content::kiwi::Cell;

    use super::super::{AIR_CURRENT, UPDRAFT_SOURCE, lift};
    use crate::adventure::{AdventureGround, Decorations, WATER_KIND};
    use crate::columns::{ColumnData, NO_ITEM_CELL_BIT, SKY_LIGHT, column_origin};
    use crate::worlds::adventure2::SKYLANDS;
    use crate::worlds::{TierWorld, WorldKey, ZoneLevel, ZoneRole};

    /// A cell of `kind` holding `data`.
    fn cell(kind: u16, data: u32) -> Cell {
        Cell {
            kind,
            data,
            light: SKY_LIGHT,
        }
    }

    /// The lift (U11 test 1's run; OBSERVED notes/sky/gap-1-7.md section 5 and the updraft
    /// house's columns there): a seed's run holds 110 − y with its turn and no stamp bit, up to
    /// `y` 110 or under the first cell, water too; the house's stamped stack keeps its bit and
    /// stops its source's run, while its other source lifts as before; lifting twice changes
    /// nothing.
    #[test]
    fn a_lift_keeps_stamped_currents_and_lifts_over_them_to_the_first_cell() {
        let seed = cell(AIR_CURRENT, NO_ITEM_CELL_BIT | 2 << 27 | 110);
        let run = |cells: &[(i32, Cell)], low: i32, high: i32| {
            (low..=high).all(|y| {
                let wanted = cell(AIR_CURRENT, 2 << 27 | (110 - y) as u32);
                cells.contains(&(y, wanted))
            })
        };
        let mut open = vec![(0, seed)];
        lift(&mut open);
        assert_eq!(open.len(), 111);
        assert!(open[0] == (0, seed) && run(&open, 1, 110));
        let water = cell(WATER_KIND, 0);
        let mut wet = vec![(0, seed), (60, water), (61, cell(3, 0))];
        lift(&mut wet);
        assert_eq!(wet.len(), 62);
        assert!(run(&wet, 1, 59) && wet[60] == (60, water));
        // The house's (-2, 3) and (-3, 3) at turn 0, its kind-24 cells over them.
        let wall = cell(24, NO_ITEM_CELL_BIT);
        let mut house = vec![(110, cell(UPDRAFT_SOURCE, 0x6800_008C))];
        house.extend((111..=134).map(|y| (y, cell(AIR_CURRENT, 0x2800_008B - (y - 111) as u32))));
        house.push((135, wall));
        let stamped = house.clone();
        lift(&mut house);
        assert_eq!(house, stamped);
        let mut other = vec![(110, cell(UPDRAFT_SOURCE, 0x6000_00E6)), (130, wall)];
        lift(&mut other);
        assert_eq!(other.len(), 21);
        assert!(
            (111..130).all(|y| other.contains(&(y, cell(AIR_CURRENT, (0xE6 - (y - 110)) as u32))))
        );
        let once = wet.clone();
        lift(&mut wet);
        assert_eq!(wet, once);
    }

    /// The Cursed Skylands' capture seed (notes/sky/plan.md, L8).
    const SKY: u32 = 676_893_758;

    /// The Skylands of `seed` as trvd stands them (`libretrvd`'s world host): the archive's pads
    /// and lairs, the large dungeons, the install's decorations and the lots; `None` where
    /// `TRV_DUNGEONS`, `TRV_DUNGEON_ARCHIVE` or `TRV_INSTALL` is not set.
    fn skylands(seed: u32) -> Option<AdventureGround> {
        use libretrv_content::dungeon::{KitLimits, load_archive, load_kits};
        let (Some(dungeons), Some(archive), Some(install)) = (
            std::env::var_os("TRV_DUNGEONS"),
            std::env::var_os("TRV_DUNGEON_ARCHIVE"),
            std::env::var_os("TRV_INSTALL"),
        ) else {
            eprintln!("TRV_DUNGEONS, TRV_DUNGEON_ARCHIVE or TRV_INSTALL is not set: skipped");
            return None;
        };
        let (limits, data) = (KitLimits::DEFAULT, crate::data::KitData::builtin());
        let files = || Arc::new(crate::dungeons::FilePieces::new(limits));
        let (large, _) = load_kits(Path::new(&dungeons), &limits).unwrap();
        let (lairs, _) = load_archive(Path::new(&archive), &data.kinds, &limits).unwrap();
        let kits = crate::dungeons::Kits::new(large, files(), &[])
            .join(crate::dungeons::Kits::archive(lairs, files(), &[]));
        let shrines = &data.spawn_shrines;
        let (pads, _) =
            crate::adventure::shrines::ShrinePads::load(Path::new(&archive), shrines, &limits);
        let install = libretrv_content::Install::open(install).unwrap();
        let decorations = Arc::new(Decorations::load(&install).unwrap());
        let key = WorldKey::of(SKYLANDS).unwrap();
        let world = TierWorld::adventure2(key, ZoneLevel::new(8).unwrap(), seed);
        let template = crate::adventure::tests::template();
        let g = AdventureGround::new(world, template)
            .unwrap()
            .with_shrines(&pads);
        Some(
            g.with_decorations(decorations)
                .with_dungeons(kits)
                .with_lots(crate::data::Data::builtin()),
        )
    }

    /// U11 test 1 (archive and install; OBSERVED notes/sky/gap-1-7.md sections 2 to 5): over the
    /// capture seed's 16 × 16 squares about the origin, the kept shafts come at 1.13 ± 0.2 per
    /// 10,000 non-Abyss block columns, none in the Abyss, none within 6 of another ground's column
    /// or 13 (the larger of x and z) of another shaft. Of a sample, as sent: no kit, pad, prop or
    /// lot cell within 2 nor a tree's on its ground, and each column's seed and run as the
    /// capture's: the seed's word and block entity, then 110 − y with its turn up to `y` 110 or one
    /// under the first cell over it, air between.
    #[test]
    fn the_skylands_shafts_keep_the_capture_rate_and_margins_and_run_to_the_first_cell() {
        let Some(g) = skylands(SKY) else {
            return;
        };
        let sky = Arc::clone(g.sky.as_ref().unwrap());
        let land = sky.land();
        let zones = &g.recipe().zones;
        let abyss = |x, z| {
            land.zone_at(x, z)
                .is_none_or(|at| zones[at].role == ZoneRole::Edge)
        };
        let (low, high) = ([-1024; 2], [1023; 2]);
        let shafts = g.air_shafts_in(low, high);
        // Every fourth column along each axis, for sixteen.
        let mut counted = 0usize;
        for x in (low[0]..=high[0]).step_by(4) {
            for z in (low[1]..=high[1]).step_by(4) {
                counted += 16 * usize::from(!abyss(x, z));
            }
        }
        let rate = shafts.len() as f64 * 10_000.0 / counted as f64;
        eprintln!(
            "{} shafts in {counted} non-Abyss columns: {rate:.3} per 10,000",
            shafts.len()
        );
        assert!((rate - 1.13).abs() <= 0.2, "{rate}");
        for (i, &([cx, cz], _)) in shafts.iter().enumerate() {
            assert!(!abyss(cx, cz), "{cx} {cz} in the Abyss");
            let ground = land.ground_at(cx, cz);
            for (x, z) in (cx - 6..=cx + 7).flat_map(|x| (cz - 6..=cz + 7).map(move |z| (x, z))) {
                assert_eq!(land.ground_at(x, z), ground, "{cx} {cz}: {x} {z}");
            }
            for &([ox, oz], _) in &shafts[i + 1..] {
                assert!(
                    (ox - cx).abs().max((oz - cz).abs()) >= 13,
                    "{cx} {cz}, {ox} {oz}"
                );
            }
        }
        // A sample's block columns as sent: their cells and block entities by `y`.
        let mut sent: HashMap<[i32; 2], ColumnData> = HashMap::new();
        let mut at = |x: i32, z: i32| {
            let origin = column_origin(x, z);
            let column = (sent.entry(origin)).or_insert_with(|| g.column(origin).unwrap());
            let [lx, lz] = [x - origin[0], z - origin[1]].map(|v| v as usize);
            let cells: Vec<Cell> = (0..256).map(|y| column.cell(lx, y, lz).unwrap()).collect();
            let mut records = Vec::new();
            for k in 0..16 {
                let held = column
                    .records(k)
                    .map(|r| r.block_entities)
                    .unwrap_or_default();
                let own = held
                    .into_iter()
                    .filter(|r| [r.pos[0], r.pos[2]] == [lx, lz].map(|v| v as i32));
                records.extend(own.map(|r| (k as i32 * 16 + r.pos[1], r.body)));
            }
            (cells, records)
        };
        let kits = [6, 18, 23, 24, 25, 50, 51, 55, 56];
        let mut under = 0;
        for &([cx, cz], turn) in shafts.iter().take(40) {
            for (x, z) in (cx - 2..=cx + 3).flat_map(|x| (cz - 2..=cz + 3).map(move |z| (x, z))) {
                let (cells, _) = at(x, z);
                let ground = land.natural_top(x, z).map_or(-1, |(y, _)| y);
                let tree = (0..=ground + 1).any(|y| cells[y as usize].kind == 21);
                assert!(
                    !tree && !cells.iter().any(|c| kits.contains(&c.kind)),
                    "{x} {z}"
                );
            }
            for (x, z) in [(cx, cz), (cx + 1, cz), (cx, cz + 1), (cx + 1, cz + 1)] {
                let (cells, records) = at(x, z);
                let turn = u32::from(turn) << 27;
                let seed = (cells[0].kind, cells[0].data);
                assert_eq!(
                    seed,
                    (AIR_CURRENT, NO_ITEM_CELL_BIT | turn | 110),
                    "{x} {z}"
                );
                assert!(records.contains(&(0, vec![0x1E])), "{x} {z}");
                let first = (1..256).find(|&y| ![0, AIR_CURRENT].contains(&cells[y].kind));
                let top = first.map_or(110, |y| (y as i32 - 1).min(110));
                under += usize::from(top < 110);
                for y in 1..=top {
                    let c = cells[y as usize];
                    assert_eq!(
                        (c.kind, c.data),
                        (AIR_CURRENT, turn | (110 - y) as u32),
                        "{x} {y} {z}"
                    );
                }
                let gap = top + 1..first.map_or(111, |y| y as i32);
                assert!(
                    gap.into_iter().all(|y| cells[y as usize].kind == 0),
                    "{x} {z}"
                );
            }
        }
        eprintln!("{under} sampled shaft columns stop under ground");
        assert!(under > 0);
    }
}
