//! The Cursed Skylands' ground pipeline (notes/sky/plan.md section 3.2 and U14): each block column
//! made by the stages in order over the Skylands' own grounds ([`super::land`]), each stage in a
//! file of its own that its unit fills:
//!
//! - **1 to 3**, the zone, its ground and the ore ([`SkyGround::natural`]; the grounds U5 to U7);
//! - **4 and 5**, plants and decorations (`super::decor`, U8);
//! - **6 and 7**, lots and kits (`super::carve`, U9);
//! - **8**, the water's pour ([`super::water`]);
//! - **9**, the layer services, where the file's `ground.layer_services` turns them on: the
//!   harvest layers' plants on the final surface and the fishing pools in its water's surface,
//!   laid as a land world lays them ([`crate::adventure::harvest`], [`crate::adventure::pools`]);
//! - **10**, the shafts' seeds (`super::shafts`, U11), lifted over the water;
//! - **11**, the air currents lifted anew at every stage that changes cells ([`super::lift`]).
//!
//! The Sky Realm keeps its own path, its arrival island stamped last ([`SkyGround`]); the Skylands
//! stamp none (ours): their starts stand on their own ground.

use std::collections::HashMap;
use std::sync::Arc;

use libretrv_content::kiwi::Cell;

use super::{Made, SkyGround, lift};
use crate::adventure::harvest::{Seat, Spot};
use crate::adventure::{AdventureGround, Recent, WATER_KIND};
use crate::columns::{COLUMN_EDGE, column_origin};
use crate::worlds::Realm;

/// The pipeline's version, in its ground's profile id: a change to what a stage makes bumps it.
pub const ISLANDS_VERSION: u32 = 5;

/// The block columns [`Kept`] keeps a generation through their kits (ours, as the Sky Realm's
/// ground keeps its own).
const DRY_MEMO: usize = 16_384;

/// The map columns whose layer services [`Kept`] keeps a generation (ours).
const SERVED_MEMO: usize = 1_024;

/// What a layer service puts in a block column: at `y`, `cell` with its block entity `body`, in
/// place of the still water's cell there (a fishing pool) or of its air (a plant).
#[derive(Debug, Clone)]
struct Service {
    y: i32,
    cell: Cell,
    body: Vec<u8>,
    pool: bool,
}

/// A map column's layer services, by block column.
type Served = HashMap<(i32, i32), Vec<Service>>;

/// What the pipeline keeps for the next reads; a clone starts empty.
#[derive(Clone)]
pub(in crate::adventure) struct Kept {
    /// The block columns through their kits.
    dry: Recent<(i32, i32), Made>,
    /// The map columns' layer services, by origin.
    served: Recent<[i32; 2], Arc<Served>>,
    /// The top layer's pivots and props ([`super::decor`]).
    pub(super) decor: super::decor::Memo,
    /// The squares' shafts ([`super::shafts`]).
    pub(super) shafts: super::shafts::Memo,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            dry: Recent::new(DRY_MEMO),
            served: Recent::new(SERVED_MEMO),
            decor: super::decor::Memo::default(),
            shafts: super::shafts::Memo::default(),
        }
    }
}

/// Whether a sky file's `ground` block turns the layer services on (`layer_services`; off where it
/// says nothing).
pub(in crate::adventure) fn serves(ground: &serde_norway::Value) -> bool {
    (ground.get("layer_services"))
        .and_then(serde_norway::Value::as_bool)
        .unwrap_or(false)
}

impl Made {
    /// The column with the layer services `services` in it, each with its block entity: a pool's
    /// cell in place of its still water's, a plant's in its air; its air currents lifted anew.
    fn served(&self, services: &[Service]) -> Self {
        let (mut cells, mut records) = (self.cells.to_vec(), self.records.to_vec());
        for service in services {
            match cells.binary_search_by_key(&service.y, |(at, _)| *at) {
                Ok(at) if service.pool && cells[at].1.kind == WATER_KIND => {
                    cells[at].1 = service.cell;
                }
                Err(at) if !service.pool && (0..256).contains(&service.y) => {
                    cells.insert(at, (service.y, service.cell));
                }
                _ => continue,
            }
            records.retain(|(y, _)| *y != service.y);
            records.push((service.y, service.body.clone()));
        }
        records.sort_by_key(|(y, _)| *y);
        lift(&mut cells);
        Self {
            cells: cells.into(),
            records: records.into(),
            plant: self.plant,
        }
    }
}

impl AdventureGround {
    /// Whether its ground runs the pipeline: an adventure2 file's whose ground is the sky's.
    pub(in crate::adventure) fn islands(&self) -> bool {
        self.sky.is_some() && matches!(self.recipe.realm, Realm::Adventure2(_))
    }

    /// The Skylands' block column `(x, z)` through every stage (module docs).
    pub(in crate::adventure) fn islands_made(&self, sky: &SkyGround, x: i32, z: i32) -> Made {
        let wet = self.sky_wet(sky, x, z);
        let served = self.served(wet, x, z);
        self.shafts(served, x, z)
    }

    /// The Skylands' block column `(x, z)` through its kits (stages 1 to 7), which the water pours
    /// over, kept for the next reads.
    pub(in crate::adventure) fn islands_dry(&self, sky: &SkyGround, x: i32, z: i32) -> Made {
        if let Some(made) = self.isles.dry.get(&(x, z)) {
            return made;
        }
        let mut cells = sky.natural(x, z);
        let plant = self.decorated(sky, &mut cells, x, z);
        let made = self.lots_and_kits(sky, cells, plant, x, z);
        let made = self.with_decor_records(sky, made, x, z);
        self.isles.dry.put((x, z), made.clone());
        made
    }

    /// Stage 9 of the block column `(x, z)`, `made` through its water: its layer services where
    /// they run.
    fn served(&self, made: Made, x: i32, z: i32) -> Made {
        if !self.layer_services() {
            return made;
        }
        let origin = column_origin(x, z);
        let served = self.isles.served.get(&origin).unwrap_or_else(|| {
            let served = Arc::new(self.services_of(origin));
            self.isles.served.put(origin, Arc::clone(&served));
            served
        });
        match served.get(&(x, z)) {
            Some(services) => made.served(services),
            None => made,
        }
    }

    /// The layer services of the map column at `origin`: its fishing pools
    /// ([`AdventureGround::pools_in`]) and its harvest layers' plants that stand in a cell
    /// ([`AdventureGround::harvest_in`]), each on its seat ([`AdventureGround::islands_seat`]).
    fn services_of(&self, origin: [i32; 2]) -> Served {
        let top = [origin[0] + COLUMN_EDGE - 1, origin[1] + COLUMN_EDGE - 1];
        let mut served = Served::new();
        for pool in self.pools_in(origin, top) {
            let [x, y, z] = pool.at;
            let service = Service {
                y,
                cell: pool.cell,
                body: pool.body.to_vec(),
                pool: true,
            };
            served.entry((x, z)).or_default().push(service);
        }
        for plant in self.harvest_in(origin, top) {
            let (Some(cell), Some(body)) = (plant.cell(), plant.body()) else {
                continue;
            };
            let [x, y, z] = plant.at;
            let service = Service {
                y,
                cell,
                body,
                pool: false,
            };
            served.entry((x, z)).or_default().push(service);
        }
        served
    }

    /// Where a harvest plant of `spot` stands on the sky's block column `(x, z)`, within
    /// `heights`: over its natural grass or dirt top as the water left it (stages 1 to 8), nothing
    /// built, grown, poured or lifted over it (ours, as the land's top). None on a canopy, a
    /// cave's floor or the sea, which the sky has not.
    pub(in crate::adventure) fn islands_seat(
        &self,
        sky: &SkyGround,
        spot: Spot,
        [x, z]: [i32; 2],
        heights: Option<[i32; 2]>,
    ) -> Option<Seat> {
        if spot != Spot::Top {
            return None;
        }
        let (top, true) = sky.land().natural_top(x, z)? else {
            return None;
        };
        let ground = &sky.land().biome_at(x, z)?.row().ground;
        let made = self.sky_wet(sky, x, z);
        let cell = made.cell(top);
        let y = top + 1;
        let bare = made.top_solid() == top
            && (cell == ground.surface || cell == ground.soil)
            && made.cell(y).kind == 0;
        let within = heights.is_none_or(|[low, high]| (low..high).contains(&y));
        (bare && within && y < 256).then_some(Seat {
            y,
            cave: false,
            floors: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use libretrv_content::kiwi::Cell;

    use super::super::water::WaterRule;
    use super::super::{AIR_CURRENT, UPDRAFT_SOURCE, stand_in};
    use super::{ISLANDS_VERSION, serves};
    use crate::adventure::harvest::{HarvestGround, HarvestTable, Spot};
    use crate::adventure::tests::template;
    use crate::adventure::{AdventureGround, Decoration, Decorations, LOT_BASE, WATER_KIND};
    use crate::columns::{FNV_START, PROTECTED_CELL_BIT, column_origin, fnv};
    use crate::worlds::adventure2::{SKYLANDS, SKYLANDS_YAML};
    use crate::worlds::{Biome, TierWorld, WorldKey, ZoneLevel, ZoneRole};
    use crate::zones::Hex;

    /// A made-up Radiant lair: a 7 × 7 deck about its plug, an updraft source on it, a still water
    /// cell over a corner and the boss's tag over the plug.
    fn lairs() -> crate::dungeons::Kits {
        use libretrv_content::blueprint::BoundingBox;
        use libretrv_content::dungeon::{
            Joint, Kit, KitKind, KitPiece, PieceCell, PieceCells, PieceShape,
        };
        let cell = |pos, kind, data| PieceCell { pos, kind, data };
        let mut cells: Vec<_> = (-3..=3)
            .flat_map(|x| (-3..=3).map(move |z| cell([x, 0, z], 21, 0x60_7080)))
            .collect();
        cells.push(cell([2, 1, 2], UPDRAFT_SOURCE, 12));
        cells.push(cell([-3, 1, -3], WATER_KIND, 0));
        let path = std::path::PathBuf::from("radiant/deck.blueprint");
        let mut source = crate::dungeons::MemoryPieces::new();
        let piece = PieceCells {
            cells,
            ..PieceCells::default()
        };
        source.insert(path.clone(), piece);
        let joint = |number, pos| Joint {
            number,
            turns: 0,
            pos,
        };
        let shape = PieceShape {
            name: "deck".into(),
            path,
            plug: joint(0, [0, 0, 0]),
            sockets: Vec::new(),
            tags: vec![joint(4, [0, 1, 0])],
            bounds: BoundingBox {
                min: [-3, 0, -3],
                max: [3, 1, 3],
            },
            collisions: Vec::new(),
            cells: 51,
        };
        let kit = Kit {
            name: "deck".into(),
            kind: KitKind::Lair,
            pieces: vec![KitPiece {
                shape: Arc::new(shape),
                quantity: 1,
                weight: 1.0,
            }],
            bounds: None,
            skipped: Vec::new(),
            folder: String::new(),
            captured: false,
        };
        let biomes = vec![Biome::RadiantIslands];
        crate::dungeons::Kits::with_biomes(vec![(kit, biomes)], Arc::new(source))
    }

    /// Made-up decorations of every name a biome grows: every other one a pillar of stone under an
    /// updraft source, the rest a rock with a still water cell on it.
    fn decorations() -> Arc<Decorations> {
        let stone = Cell {
            kind: 21,
            data: 0x50_5050,
            light: 0,
        };
        let names = crate::adventure::decorations::growth_names();
        let made = names.into_iter().enumerate().map(|(i, name)| {
            let mut cells: Vec<([i32; 3], Cell)> = (-1..2).map(|y| ([0, y, 0], stone)).collect();
            if i % 2 == 0 {
                let source = Cell {
                    kind: UPDRAFT_SOURCE,
                    data: 24,
                    light: 0,
                };
                cells.push(([0, 2, 0], source));
            } else {
                cells.extend([[1, 1, 0], [0, 1, 1], [1, 1, 1]].map(|at| (at, stone)));
                let still = Cell {
                    kind: WATER_KIND,
                    data: 0,
                    light: 0,
                };
                cells.push(([0, 2, 0], still));
            }
            Decoration::new(name, cells)
        });
        Arc::new(Decorations::new(made))
    }

    /// A Sky Realm of every stage: its ore, plants, decorations, lots, lairs and water, a share of
    /// its springs fishing pools.
    fn radiant_ruins() -> AdventureGround {
        let pool = Cell {
            kind: 179,
            data: 0,
            light: 0,
        };
        let rule = WaterRule {
            reach: 40,
            cells_most: 4_096,
            pool_share: 0.25,
            lowest: 1,
            seek: 4,
            pool: Some((pool, Arc::from(&b"pool"[..]))),
        };
        AdventureGround::new(TierWorld::sky(0x5eed), template())
            .unwrap()
            .with_decorations(decorations())
            .with_dungeons(lairs())
            .with_lots(crate::data::Data::builtin())
            .with_water(rule)
    }

    /// U14 test 1: the Radiant Ruins' columns as main made them before the Skylands' pipeline
    /// (394ed2b9): the encoded columns of a grid around the arrival and of its lairs' map columns,
    /// and the reads of their block columns, every stage among them.
    #[test]
    fn the_radiant_ruins_columns_stay_byte_identical() {
        let g = radiant_ruins();
        let mut origins: Vec<[i32; 2]> = (-4..=4)
            .flat_map(|i| (-4..=4).map(move |j| [i * 160, j * 160]))
            .collect();
        let lairs = g.mapped_dungeons();
        origins.extend((lairs.iter().take(12)).map(|(_, lair)| {
            let [x, _, z] = lair.origin;
            column_origin(x, z)
        }));
        let (mut digest, mut seen) = (FNV_START, [0usize; 5]);
        let kinds = [WATER_KIND, 65, AIR_CURRENT, LOT_BASE.kind, 179];
        for origin in origins {
            let column = g.column(origin).unwrap();
            fnv(&mut digest, &column.to_kiwi(false, &[]).encode().unwrap());
            for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
                for y in 0..256 {
                    let kind = column.cell(x, y, z).unwrap().kind;
                    for (at, wanted) in kinds.into_iter().enumerate() {
                        seen[at] += usize::from(kind == wanted);
                    }
                }
                // Within a map column: the conversions are exact.
                let (x, z) = (origin[0] + x as i32, origin[1] + z as i32);
                let top = g.top_solid(x, z);
                let reads = [top, g.height(x, z), g.cell(x, top, z).kind.into()];
                for value in reads {
                    fnv(&mut digest, &value.to_le_bytes());
                }
            }
        }
        assert!(seen.iter().all(|&n| n > 0), "{seen:?}");
        assert!(g.harvest_in([-640, -640], [640, 640]).is_empty());
        assert!(g.pools_in([-640, -640], [640, 640]).is_empty());
        assert_eq!(digest, 0xde99_bf11_3943_4512, "{digest:#018x}");
    }

    /// U14 test 2: on the Skylands' highland start slabs, `highlands01_harvesting`'s plants stand
    /// at trvd's rate (data/harvest.yaml: 3.33 per 10,000 block columns a plant may stand on, its
    /// plants 236, 73 and 24 of 333; ± 20 %) on the final surface, each in its cell with its block
    /// entity, `plant_at` naming it; with `layer_services: false` the same worlds hold none. The
    /// Sky Realm's stand-in island stands in none of them.
    #[test]
    fn harvest_plants_stand_on_the_start_slabs_at_trvds_rate_and_none_without_layer_services() {
        let text = SKYLANDS_YAML.replace("layer_services: true", "layer_services: false");
        let file: serde_norway::Value = serde_norway::from_str(&text).unwrap();
        let layer = HarvestTable::builtin()
            .layer("highlands01_harvesting")
            .unwrap();
        let (mut seats, mut grown) = (0usize, BTreeMap::<String, usize>::new());
        for seed in [676_893_758, 0x5eed, 31] {
            let key = WorldKey::of(SKYLANDS).unwrap();
            let world = TierWorld::adventure2(key, ZoneLevel::new(8).unwrap(), seed);
            let g = AdventureGround::new(world, template()).unwrap();
            let mut off = AdventureGround::new(world, template()).unwrap();
            off.services = serves(&file["ground"]);
            assert!(g.layer_services() && !off.layer_services());
            assert!(
                g.profile().contains(" harvest=")
                    && g.profile().contains(&format!(" islands={ISLANDS_VERSION}"))
            );
            for &(x, z, _) in stand_in().iter().step_by(7) {
                let column = g.column(column_origin(x, z)).unwrap();
                for y in 0..256 {
                    let cell = column.cell(x.rem_euclid(16) as usize, y, z.rem_euclid(16) as usize);
                    assert_eq!(cell.unwrap().data & PROTECTED_CELL_BIT, 0, "{x} {y} {z}");
                }
            }
            let recipe = g.recipe().clone();
            let starts = (recipe.zones.iter().enumerate()).filter(|(_, zone)| {
                zone.role == ZoneRole::Start
                    && zone.layers.iter().any(|l| l.ends_with(layer.name.as_str()))
            });
            for (index, zone) in starts {
                let site = g.layout().site(Hex::new(zone.rule.a, zone.rule.b));
                let [cx, cz] = site.map(|v| v.floor() as i32);
                let (low, high) = ([cx - 200, cz - 200], [cx + 200, cz + 200]);
                // Every other column, each for four.
                for x in (low[0]..=high[0]).step_by(2) {
                    for z in (low[1]..=high[1]).step_by(2) {
                        let seat = g.seat(Spot::Top, 0, [x, z], None);
                        seats += 4 * usize::from(g.zone_at(x, z) == Some(index) && seat.is_some());
                    }
                }
                let plants = g.harvest_in(low, high);
                let ours = plants.iter().filter(|plant| {
                    plant.layer == layer.name && g.zone_at(plant.at[0], plant.at[2]) == Some(index)
                });
                for plant in ours {
                    *grown.entry(plant.plant.path.clone()).or_default() += 1;
                    let [x, y, z] = plant.at;
                    assert_eq!(Some(g.cell(x, y, z)), plant.cell());
                    let path = g.plant_at(x, y, z);
                    assert_eq!(path.as_deref(), Some(plant.plant.path.as_str()));
                    let column = g.column(column_origin(x, z)).unwrap();
                    let k = usize::try_from(y / 16).unwrap();
                    let local = [x, y, z].map(|v| v.rem_euclid(16));
                    let records = column.records(k).unwrap().block_entities;
                    let body = records.iter().find(|record| record.pos == local);
                    assert_eq!(body.map(|r| r.body.clone()), plant.body());
                    assert_eq!((off.cell(x, y, z).kind, off.plant_at(x, y, z)), (0, None));
                }
                assert!(off.harvest_in(low, high).is_empty());
            }
        }
        let plants: usize = grown.values().sum();
        let rate = plants as f64 * 10_000.0 / seats as f64;
        eprintln!("{plants} plants on {seats} seats: {rate:.2} per 10,000; {grown:?}");
        assert!((3.33 * 0.8..=3.33 * 1.2).contains(&rate), "{rate}");
        for (path, weight) in [
            ("plant/harvesting_mushroom_highlands", 236.0),
            ("plant/harvesting_enchantedwood", 73.0),
            ("plant/bulb_moon", 24.0),
        ] {
            let share = grown.get(path).copied().unwrap_or(0) as f64 / plants as f64;
            let wanted = weight / 333.0;
            assert!((share - wanted).abs() <= 0.2 * wanted, "{path}: {share}");
        }
    }
}
