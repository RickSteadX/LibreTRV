//! The harvest layers of the adventure worlds (docs/worldgen.md section 7): resource plants
//! (kind 63), wild plants (kind 64) and harvesting entities, laid by the layers each official zone
//! lists (WORLD_DATA zone f9) that data/harvest.yaml has a row for ([`HarvestTable`]), one pass a
//! layer, on the shared spaced sampler ([`super::spaced`]).
//!
//! - **Where**: a layer's plants stand on the ground's top, on the canopy (the Primal Preserve's,
//!   OBSERVED: all its plants stand there), on a cave's covered floor, or at the sea's top over
//!   water ([`Spot`]); [`HarvestGround::seat`] finds the cell, off the spawn's plateau, a cave's
//!   opening, a lot and a dungeon's ground.
//! - **How many**: a layer's rate per 10,000 eligible block columns (per 1,000 covered floors in
//!   caves), a path's own where data gives one, its plants no two within its spacing; a plant of a
//!   group brings the rest of its group around it ([`HarvestPlant::group`]).
//! - **What a cell holds** ([`Grown::cell`], [`Grown::body`]): a resource plant's value 0 and a
//!   drawn quarter turn, its block entity naming its item (OBSERVED, every kind-63 cell); a wild
//!   plant's state 2 and value, its block entity the garden form naming its interactive and its
//!   harvest tag (OBSERVED, every kind-64 cell), its interactive shown as an object whose entity id
//!   is the cell's own ([`wild_entity`]) so the world needs no table of them.
//! - **Live entities** (a harvesting entity of `live`, the Everdark's bomb plants, the gem
//!   worlds' buoys): no object, but the ability engine's entity of its prefab, born near the
//!   players (`crate::live_plants`); one of a `health` a hit takes, whose prefab's loot falls
//!   at its death.
//!
//! Every draw is an integer hash, so the plants are the same on every machine and run.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use libretrv_content::binfab::{self, Field, Object, Value};
use libretrv_content::kiwi::Cell;

use super::spaced::{Candidate, Spaced};
use super::underground::unit;
use crate::worldgen::mix;
use crate::worlds::ZoneRecipe;

/// data/harvest.yaml.
const HARVEST_YAML: &str = include_str!("../../../../data/harvest.yaml");

/// Where a layer name without a slash lies (OBSERVED, the official zones' f9 paths).
const GEN: &str = "biome/gen/";

/// The resource plants' block kind (FACT, `prefabs/blocks/plants`).
pub const RESOURCE_KIND: u16 = 63;

/// The garden plants' block kind, the wild ones' too (FACT, `prefabs/blocks/gardening`).
pub const WILD_KIND: u16 = 64;

/// A wild plant's cell holds state 2, ready, from bit 16 (OBSERVED: 3,953 of 3,953 mana and
/// 1,251 of 1,251 weeds; the states FACT, crate::garden).
const READY_STATE: u32 = 2 << 16;

/// The covered floors of a column a cave plant's candidate counts at most (ours): a candidate
/// stands with the chance of its column's floors over this many, so caves of up to this many
/// floors a column hold their rate per floor.
const FLOORS: u32 = 4;

/// The first entity id of a wild plant's interactive or a harvesting entity ([`wild_entity`]):
/// far past the ids a world draws (ours).
const WILD_BASE: u64 = 1 << 40;

/// How far from the origin a cell's x and z may lie for [`wild_entity`], in blocks: past the
/// official land's 5,976 and the sea ring's half hex (ours).
const WILD_REACH: i32 = 8_192;

/// Where a layer's plants stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spot {
    /// On the ground's top cell, or on the canopy's where the zone's ground has a canopy.
    Top,
    /// On the canopy's top only.
    Canopy,
    /// On a cave's covered floor.
    CaveFloor,
    /// At the sea's top cell over water.
    Sea,
}

/// What a plant is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Form {
    /// A resource plant (kind 63), broken for its plants.binfab tag's loot.
    Resource,
    /// A wild plant (kind 64), harvested once through its interactive.
    Wild {
        /// Its cell's value.
        value: u32,
        /// Its upkeep interactive's prefab.
        interactive: String,
        /// Its harvest tag (data/loot_tags.yaml).
        tag: String,
    },
    /// A harvesting entity shown as an object at its cell, or, `live`, the ability engine's
    /// entity of its prefab born there near the players (`crate::live_plants`).
    Entity {
        /// Whether the ability engine runs it.
        live: bool,
    },
}

/// A plant a layer lays (data/harvest.yaml `plants`).
#[derive(Debug, Clone, PartialEq)]
pub struct HarvestPlant {
    /// Its prefab: `plant/bulb_sun`, `harvesting/buoy_flux`.
    pub path: String,
    /// What it is.
    pub form: Form,
    /// The cells it stands in, least and past the most; none for any.
    pub heights: Option<[i32; 2]>,
    /// How many stand in its group, least and most.
    pub group: [u32; 2],
    /// How far from its group's first the rest stand at most, in blocks.
    pub reach: i32,
    /// The health a live entity whose prefab is no body stands with, a player's hit taking it
    /// (`crate::live_plants`): a buoy's 1 (FACT); `None` for its prefab's own.
    pub health: Option<u32>,
}

/// A harvest layer: its name under `biome/gen/`, where and how many its plants stand, and which.
#[derive(Debug, Clone, PartialEq)]
pub struct HarvestLayer {
    /// Its name, `caves01_harvesting`.
    pub name: String,
    /// Where its plants stand.
    pub place: Spot,
    /// Its plants per 10,000 eligible columns (per 1,000 covered floors in caves).
    pub rate: f64,
    /// A biome path's own rate, by its last part.
    pub rates: BTreeMap<String, f64>,
    /// How near two of its plants stand at most, in blocks.
    pub spacing: f64,
    /// Its plants, each with its weight per candidate: its share over its group's mean size.
    plants: Vec<(Arc<HarvestPlant>, f64)>,
    /// The plants a candidate brings on average.
    per_candidate: f64,
}

impl HarvestLayer {
    /// Its rate in a zone of the biome path `path` (`biome/dragon02`).
    #[must_use]
    pub fn rate_in(&self, path: &str) -> f64 {
        let last = path.rsplit('/').next().unwrap_or(path);
        self.rates.get(last).copied().unwrap_or(self.rate)
    }

    /// Its highest rate in any zone.
    fn most(&self) -> f64 {
        self.rates.values().copied().fold(self.rate, f64::max)
    }

    /// Its plants.
    pub fn plants(&self) -> impl Iterator<Item = &Arc<HarvestPlant>> {
        self.plants.iter().map(|(plant, _)| plant)
    }

    /// The plant a candidate's `draw` picks.
    fn pick(&self, draw: u64) -> &Arc<HarvestPlant> {
        let total: f64 = self.plants.iter().map(|(_, w)| w).sum();
        let mut left = unit(draw) * total;
        for (plant, weight) in &self.plants {
            if left < *weight {
                return plant;
            }
            left -= weight;
        }
        &self.plants[self.plants.len() - 1].0
    }
}

/// A family of props cut from captures and where it stands (data/harvest.yaml `props`).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropRow {
    /// The family: the props whose index entries name it (trvcap props).
    pub family: String,
    /// The biome paths (their last parts) whose zones it stands in.
    pub paths: Vec<String>,
    /// Props per 10,000 land columns.
    pub density: f64,
    /// How near two stand at most, in blocks.
    pub spacing: f64,
}

/// data/harvest.yaml: every harvest layer by its name, the plants they lay and the props.
#[derive(Debug, Clone, PartialEq)]
pub struct HarvestTable {
    layers: BTreeMap<String, HarvestLayer>,
    plants: BTreeMap<String, Arc<HarvestPlant>>,
    props: Vec<PropRow>,
}

/// data/harvest.yaml as written.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HarvestFile {
    plants: BTreeMap<String, PlantRow>,
    layers: BTreeMap<String, LayerRow>,
    #[serde(default)]
    props: Vec<PropRow>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PlantRow {
    #[serde(default)]
    kind: Option<u16>,
    #[serde(default)]
    entity: bool,
    #[serde(default)]
    live: bool,
    #[serde(default)]
    value: u32,
    #[serde(default)]
    interactive: Option<String>,
    #[serde(default)]
    tag: Option<String>,
    #[serde(default)]
    heights: Option<[i32; 2]>,
    #[serde(default)]
    group: Option<[u32; 2]>,
    #[serde(default)]
    reach: i32,
    #[serde(default)]
    health: Option<u32>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LayerRow {
    place: Spot,
    rate: f64,
    #[serde(default)]
    rates: BTreeMap<String, f64>,
    #[serde(default)]
    spacing: Option<f64>,
    plants: Vec<(String, u32)>,
}

/// The spacing of a layer that names none (OBSERVED, data/harvest.yaml).
const SPACING: f64 = 6.0;

impl HarvestTable {
    /// data/harvest.yaml, read once.
    ///
    /// # Panics
    ///
    /// Never: the built-in table is read by the tests.
    #[must_use]
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<HarvestTable> = LazyLock::new(|| {
            HarvestTable::parse(HARVEST_YAML)
                .unwrap_or_else(|error| panic!("harvest.yaml: {error}"))
        });
        &BUILTIN
    }

    /// The prefabs of its live entities ([`Form::Entity`]), which the world loads with their
    /// chains.
    pub fn live_prefabs(&self) -> impl Iterator<Item = String> + '_ {
        let live = |plant: &&Arc<HarvestPlant>| matches!(plant.form, Form::Entity { live: true });
        self.plants
            .values()
            .filter(live)
            .map(|plant| plant.path.clone())
    }

    /// The table `text` holds.
    ///
    /// # Errors
    ///
    /// Its first fault: a layer naming a plant the file lacks, a plant of no kind it knows, or a
    /// number out of its range.
    pub fn parse(text: &str) -> Result<Self, String> {
        let file: HarvestFile = serde_norway::from_str(text).map_err(|error| error.to_string())?;
        let mut plants = BTreeMap::new();
        for (path, row) in file.plants {
            let form = match (row.kind, row.entity, row.interactive, row.tag) {
                (Some(RESOURCE_KIND), false, None, None) => Form::Resource,
                (Some(WILD_KIND), false, Some(interactive), Some(tag)) => Form::Wild {
                    value: row.value & 0xFFFF,
                    interactive,
                    tag,
                },
                (None, true, None, None) => Form::Entity { live: row.live },
                _ => {
                    return Err(format!(
                        "plants.{path}: kind 63, kind 64 with its interactive and tag, or an entity"
                    ));
                }
            };
            if row.live && !matches!(form, Form::Entity { .. }) {
                return Err(format!("plants.{path}: live, of an entity alone"));
            }
            if row.health.is_some_and(|health| health == 0 || !row.live) {
                return Err(format!(
                    "plants.{path}: a health above 0, of a live entity alone"
                ));
            }
            let group = row.group.unwrap_or([1, 1]);
            if group[0] == 0 || group[0] > group[1] || row.heights.is_some_and(|[a, b]| a >= b) {
                return Err(format!("plants.{path}: a group or heights out of order"));
            }
            let plant = HarvestPlant {
                path: path.clone(),
                form,
                heights: row.heights,
                group,
                reach: row.reach.max(0),
                health: row.health,
            };
            plants.insert(path, Arc::new(plant));
        }
        let mut layers = BTreeMap::new();
        for (name, row) in file.layers {
            let fault = |fault: &str| format!("layers.{name}: {fault}");
            let rates = row.rates.values().chain([&row.rate]);
            if !rates
                .into_iter()
                .all(|rate| rate.is_finite() && *rate >= 0.0)
                || row.plants.is_empty()
            {
                return Err(fault("rates of 0 or more and a plant at least"));
            }
            let spacing = row.spacing.unwrap_or(if row.place == Spot::CaveFloor {
                0.0
            } else {
                SPACING
            });
            if !(0.0..=super::spaced::MOST_SPACING).contains(&spacing) {
                return Err(fault("a spacing of 0 to 64"));
            }
            let mut weighed = Vec::new();
            for (path, weight) in row.plants {
                let plant = plants
                    .get(&path)
                    .ok_or_else(|| fault(&format!("no plant {path}")))?;
                if weight == 0 {
                    return Err(fault("a weight of 0"));
                }
                let [least, most] = plant.group;
                let mean = f64::from(least + most) / 2.0;
                weighed.push((Arc::clone(plant), f64::from(weight) / mean));
            }
            let total: f64 = weighed.iter().map(|(_, w)| w).sum();
            let per_candidate = weighed
                .iter()
                .map(|(plant, w)| w * f64::from(plant.group[0] + plant.group[1]) / 2.0)
                .sum::<f64>()
                / total;
            let layer = HarvestLayer {
                name: name.clone(),
                place: row.place,
                rate: row.rate,
                rates: row.rates,
                spacing,
                plants: weighed,
                per_candidate,
            };
            layers.insert(name, layer);
        }
        Ok(Self {
            layers,
            plants,
            props: file.props,
        })
    }

    /// The layer a zone's layer path names (`biome/gen/caves01_harvesting`, or the bare name), if
    /// it has a row.
    #[must_use]
    pub fn layer(&self, path: &str) -> Option<&HarvestLayer> {
        self.layers.get(path.strip_prefix(GEN).unwrap_or(path))
    }

    /// Every layer, by name.
    pub fn layers(&self) -> impl Iterator<Item = &HarvestLayer> {
        self.layers.values()
    }

    /// The plant of the prefab `path`.
    #[must_use]
    pub fn plant(&self, path: &str) -> Option<&Arc<HarvestPlant>> {
        self.plants.get(path)
    }

    /// The prop families and where they stand.
    #[must_use]
    pub fn props(&self) -> &[PropRow] {
        &self.props
    }

    /// The layers an official zone lists that have a row, each once, by name; none for a zone of
    /// trvd's own recipes.
    #[must_use]
    pub fn of_zone(&'static self, zone: &ZoneRecipe) -> Vec<&'static HarvestLayer> {
        if zone.official.is_none() {
            return Vec::new();
        }
        let mut found: Vec<&'static HarvestLayer> = zone
            .layers
            .iter()
            .filter_map(|path| self.layer(path))
            .collect();
        found.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        found.dedup_by(|a, b| a.name == b.name);
        found
    }
}

/// A plant laid: its cell, its plant, its quarter turn and whether it stands in a cave.
#[derive(Debug, Clone, PartialEq)]
pub struct Grown {
    /// Its layer's name.
    pub layer: &'static str,
    /// Its cell.
    pub at: [i32; 3],
    /// Its plant.
    pub plant: Arc<HarvestPlant>,
    /// Its quarter turn, 0 to 3.
    pub turn: u8,
    /// Whether it stands in a cave's covered air, whose light is 0 (OBSERVED: 1,995 of 2,664 cave
    /// mushrooms at light 0, the open ones at 15).
    pub cave: bool,
}

/// An object a harvest layer shows: a wild plant's interactive or a harvesting entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarvestObject {
    /// Its cell.
    pub cell: [i32; 3],
    /// Its prefab.
    pub path: String,
    /// Its quarter turns as a placed object's.
    pub rotation: u8,
    /// Its entity id ([`wild_entity`]).
    pub entity: u64,
    /// Whether the ability engine runs it ([`Form::Entity`]): no object, but its entity born near
    /// the players.
    pub live: bool,
}

impl Grown {
    /// Its cell; `None` for a harvesting entity, which is no cell.
    #[must_use]
    pub fn cell(&self) -> Option<Cell> {
        let turn = u32::from(self.turn & 3) << 27;
        let light = if self.cave {
            0
        } else {
            crate::columns::SKY_LIGHT
        };
        let (kind, data) = match &self.plant.form {
            Form::Resource => (RESOURCE_KIND, turn),
            Form::Wild { value, .. } => (WILD_KIND, READY_STATE | value | turn),
            Form::Entity { .. } => return None,
        };
        Some(Cell { kind, data, light })
    }

    /// Its block entity's body; `None` for a harvesting entity.
    #[must_use]
    pub fn body(&self) -> Option<Vec<u8>> {
        match &self.plant.form {
            Form::Resource => Some(super::decorations::prefab_body(&self.plant.path)),
            Form::Wild {
                interactive, tag, ..
            } => Some(wild_body(
                interactive,
                wild_entity(self.at),
                &self.plant.path,
                tag,
            )),
            Form::Entity { .. } => None,
        }
    }

    /// The object it shows: a wild plant's interactive, turned as its cell (OBSERVED, the garden
    /// plants' upkeep entities: turn 2 unturned), or a harvesting entity; `None` for a resource
    /// plant.
    #[must_use]
    pub fn object(&self) -> Option<HarvestObject> {
        let (path, rotation) = match &self.plant.form {
            Form::Resource => return None,
            Form::Wild { interactive, .. } => (interactive.clone(), (6 - (self.turn & 3)) % 4),
            Form::Entity { .. } => (self.plant.path.clone(), self.turn & 3),
        };
        Some(HarvestObject {
            cell: self.at,
            path,
            rotation,
            entity: wild_entity(self.at),
            live: matches!(self.plant.form, Form::Entity { live: true }),
        })
    }
}

/// The garden form of a wild plant's body (OBSERVED, every kind-64 cell of the capture; the form
/// crate::garden writes): `{0: interactive, 1: its entity, 2: plant} {0: grow 0, 1: 2, 2: stamp
/// 0, 3: tag, 4: count 0, 5: 0.0}`.
fn wild_body(interactive: &str, entity: u64, plant: &str, tag: &str) -> Vec<u8> {
    let field = |number, value| Field { number, value };
    let s0 = Object {
        fields: vec![
            field(0, Value::Bytes(interactive.as_bytes())),
            field(1, Value::Fixed64(entity)),
            field(2, Value::Bytes(plant.as_bytes())),
        ],
    };
    let s1 = Object {
        fields: vec![
            field(0, Value::Fixed64(0)),
            field(1, Value::Varint(2)),
            field(2, Value::Fixed64(0)),
            field(3, Value::Bytes(tag.as_bytes())),
            field(4, Value::Varint(0)),
            field(5, Value::Fixed32(0)),
        ],
    };
    binfab::encode_sections(&[s0, s1])
}

/// The entity id of the object a harvest layer shows at `cell`: the cell's own, so that the
/// world finds the plant from the id alone ([`wild_cell`]).
#[must_use]
pub fn wild_entity([x, y, z]: [i32; 3]) -> u64 {
    // Within the reach and the column's height: the conversions are exact.
    let along = |v: i32| (v.clamp(-WILD_REACH, WILD_REACH - 1) + WILD_REACH) as u64;
    WILD_BASE | along(x) << 22 | along(z) << 8 | (y.clamp(0, 255) as u64)
}

/// The cell whose object has the entity id `entity` ([`wild_entity`]), if it is one's.
#[must_use]
pub fn wild_cell(entity: u64) -> Option<[i32; 3]> {
    if entity & !((WILD_BASE << 1) - 1) != 0 || entity & WILD_BASE == 0 {
        return None;
    }
    // Fourteen bits each and eight: the conversions are exact.
    let along = |bits: u64| (bits & 0x3FFF) as i32 - WILD_REACH;
    Some([
        along(entity >> 22),
        (entity & 0xFF) as i32,
        along(entity >> 8),
    ])
}

/// What the harvest asks of the ground it grows on.
pub trait HarvestGround {
    /// The rate of `layer` in the zone of the block column `(x, z)`: its path's, where the zone
    /// lists it; `None` where it does not.
    fn rate_at(&self, layer: &HarvestLayer, x: i32, z: i32) -> Option<f64>;

    /// Every harvest layer a zone within some hundred blocks of `(x, z)` lists.
    fn harvest_near(&self, x: i32, z: i32) -> Vec<&'static HarvestLayer>;

    /// The cell a plant of `spot` stands in on the block column `at`, within `heights` (a
    /// plant's [`HarvestPlant::heights`]: on a column of two levels, the level that holds it), its
    /// draw `draw`, and whether it is a cave's: none where none may stand. A cave floor's chance
    /// of `floors / FLOORS` is the caller's: this returns the floors' count beside.
    fn seat(&self, spot: Spot, draw: u64, at: [i32; 2], heights: Option<[i32; 2]>) -> Option<Seat>;
}

/// Where a plant may stand on a column ([`HarvestGround::seat`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seat {
    /// Its cell's `y`.
    pub y: i32,
    /// Whether it is a cave's.
    pub cave: bool,
    /// For a cave's, the column's covered floors.
    pub floors: u32,
}

/// The plants of each square worked out, by layer and square.
type SquareMemo = HashMap<(&'static str, i32, i32), Arc<[Grown]>>;

/// The squares of each of [`HarvestField`]'s memo's generations (ours).
const MEMO: usize = 4_096;

/// A world's harvest: its plants, a pure function of its seed and the ground
/// ([`HarvestGround`]).
#[derive(Debug)]
pub struct HarvestField {
    seed: u64,
    memo: Mutex<[SquareMemo; 2]>,
}

impl Clone for HarvestField {
    fn clone(&self) -> Self {
        Self::new_salted(self.seed)
    }
}

impl HarvestField {
    /// The harvest of the world whose noise seed is `seed`.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self::new_salted(mix(seed ^ 0x4A2E_57ED))
    }

    fn new_salted(seed: u64) -> Self {
        Self {
            seed,
            memo: Mutex::default(),
        }
    }

    /// The plants of `ground` in the box from `low` to `high` (block columns, both inclusive).
    pub fn grown_in(
        &self,
        ground: &impl HarvestGround,
        low: [i32; 2],
        high: [i32; 2],
    ) -> Vec<Grown> {
        let middle = [low[0] / 2 + high[0] / 2, low[1] / 2 + high[1] / 2];
        let mut found = Vec::new();
        for layer in ground.harvest_near(middle[0], middle[1]) {
            let reach = layer.plants().map(|plant| plant.reach).max().unwrap_or(0);
            let square = Spaced::square_of;
            for gx in square(low[0] - reach)..=square(high[0] + reach) {
                for gz in square(low[1] - reach)..=square(high[1] + reach) {
                    let inside = |g: &&Grown| {
                        (low[0]..=high[0]).contains(&g.at[0])
                            && (low[1]..=high[1]).contains(&g.at[2])
                    };
                    found.extend(
                        self.square(ground, layer, gx, gz)
                            .iter()
                            .filter(inside)
                            .cloned(),
                    );
                }
            }
        }
        found
    }

    /// The plants `layer` lays from the square `(gx, gz)`.
    fn square(
        &self,
        ground: &impl HarvestGround,
        layer: &'static HarvestLayer,
        gx: i32,
        gz: i32,
    ) -> Arc<[Grown]> {
        let key = (layer.name.as_str(), gx, gz);
        let lock = || self.memo.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let memo = lock();
            if let Some(found) = memo[0].get(&key).or_else(|| memo[1].get(&key)) {
                return Arc::clone(found);
            }
        }
        let salt = mix(self.seed ^ super::salt_of(&layer.name));
        let most = layer.most();
        let per = match layer.place {
            Spot::CaveFloor => 1_000.0 / f64::from(FLOORS),
            _ => 10_000.0,
        };
        let spaced = Spaced::new(salt, most / per / layer.per_candidate, layer.spacing);
        let mut grown = Vec::new();
        for candidate in spaced.kept(gx, gz) {
            grown.extend(Self::candidate(ground, layer, most, candidate));
        }
        let grown: Arc<[Grown]> = grown.into();
        let mut memo = lock();
        if memo[0].len() >= MEMO {
            memo[1] = std::mem::take(&mut memo[0]);
        }
        memo[0].insert(key, Arc::clone(&grown));
        grown
    }

    /// The plants the candidate `c` of `layer`, laid at its highest rate `most`, brings: none
    /// where its zone does not list the layer or thins it to its own rate, or the ground takes
    /// no plant.
    fn candidate(
        ground: &impl HarvestGround,
        layer: &'static HarvestLayer,
        most: f64,
        c: Candidate,
    ) -> Vec<Grown> {
        let [x, z] = c.at;
        let draw = |salt: u64| mix(c.seed ^ salt);
        let Some(rate) = ground.rate_at(layer, x, z) else {
            return Vec::new();
        };
        if most <= 0.0 || unit(draw(0x7A7E)) >= rate / most {
            return Vec::new();
        }
        let plant = layer.pick(draw(0x91A));
        let [least, most_in] = plant.group;
        // A few plants: the conversions are exact.
        let count = least + (draw(0x6E0) % u64::from(most_in - least + 1)) as u32;
        let mut grown = Vec::new();
        for member in 0..count {
            let salt = u64::from(member) << 32;
            let (dx, dz) = match member {
                0 => (0, 0),
                _ => {
                    let span = (2 * plant.reach + 1) as u64;
                    let offset = |s: u64| (draw(salt ^ s) % span) as i32 - plant.reach;
                    (offset(0xD1), offset(0xD2))
                }
            };
            let (px, pz) = (x + dx, z + dz);
            if member > 0 && ground.rate_at(layer, px, pz).is_none() {
                continue;
            }
            let seat = ground.seat(layer.place, draw(salt ^ 0x5EA7), [px, pz], plant.heights);
            let Some(seat) = seat else {
                continue;
            };
            if seat.cave
                && unit(draw(salt ^ 0xF1)) * f64::from(FLOORS) >= f64::from(seat.floors.min(FLOORS))
            {
                continue;
            }
            if plant
                .heights
                .is_some_and(|[low, high]| !(low..high).contains(&seat.y))
            {
                continue;
            }
            if grown.iter().any(|g: &Grown| g.at == [px, seat.y, pz]) {
                continue;
            }
            // Two bits: the conversion is exact.
            let turn = (draw(salt ^ 0x7E) & 3) as u8;
            grown.push(Grown {
                layer: &layer.name,
                at: [px, seat.y, pz],
                plant: Arc::clone(plant),
                turn,
                cave: seat.cave,
            });
        }
        grown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tutorial's start and peaceful zones lay sun bulbs, which its feed trough's recipe asks
    /// (data/harvest.yaml's tutorial rows).
    #[test]
    fn the_tutorial_zones_lay_the_sun_bulbs_its_feed_trough_asks() {
        use crate::worlds::{Recipe, TUTORIAL_RECIPE_VERSION, ZoneRecipe, ZoneRole};
        let recipe = Recipe::tutorial(TUTORIAL_RECIPE_VERSION).unwrap();
        let bulbs = |zone: &ZoneRecipe| {
            let layers = HarvestTable::builtin().of_zone(zone);
            let mut plants = layers.iter().flat_map(|layer| layer.plants());
            plants.any(|plant| plant.path == "plant/bulb_sun")
        };
        let start = recipe
            .zones
            .iter()
            .find(|zone| zone.role == ZoneRole::Start);
        assert!(bulbs(start.unwrap()));
        let word = Some("peaceful_tutorial_sebastian");
        let peaceful = recipe.zones.iter().find(|zone| zone.outpost() == word);
        assert!(bulbs(peaceful.unwrap()));
    }

    /// D13b test 2 (ground): the Drowned World's buoys stand on its isle hexes' sea alone, about
    /// 1.6 a 10,000 wet columns, 6 or more apart, shell, glim and flux about 81 : 56 : 39, live
    /// with their one health (OBSERVED, notes/water/gap-2-5.md section 5).
    #[test]
    fn the_drowned_worlds_isles_lay_their_buoys_on_the_sea() {
        use crate::worlds::{TierWorld, WorldKey, ZoneLevel};
        use crate::zones::Hex;
        let key = WorldKey::of("drowned").unwrap();
        let (mut wet, mut shares) = (0_usize, BTreeMap::<String, usize>::new());
        let mut count = 0;
        // The captured c4 and c6 seeds (notes/water/gap-2-10.md section 1).
        for seed in [2_058_216_969, 2_832_657_604] {
            let world = TierWorld::adventure2(key, ZoneLevel::new(12).unwrap(), seed);
            let template = crate::adventure::tests::template();
            let g = crate::AdventureGround::new(world, template).unwrap();
            let level = g.sea_level();
            let isle = |zone: usize| g.recipe().zones[zone].biome.name() == "flood_isletreasure";
            let mut buoys: Vec<[i32; 3]> = Vec::new();
            for hex in (1..=5).flat_map(|ring| Hex::ORIGIN.ring(ring)) {
                let here =
                    |x: i32, z: i32| g.layout().cell_at(x as f32 + 0.5, z as f32 + 0.5) == hex;
                let [sx, sz] = g.layout().site(hex).map(|v| v as i32);
                let (low, high) = ([sx - 200, sz - 200], [sx + 200, sz + 200]);
                for grown in g.harvest_in(low, high) {
                    let [x, y, z] = grown.at;
                    let buoy = grown.plant.path.starts_with("harvesting/buoy_");
                    if !buoy || !here(x, z) {
                        continue;
                    }
                    assert!(g.zone_at(x, z).is_some_and(isle), "{x},{z}");
                    assert_eq!(y, level);
                    assert_eq!(grown.plant.health, Some(1));
                    assert!(matches!(grown.plant.form, Form::Entity { live: true }));
                    *shares.entry(grown.plant.path.clone()).or_default() += 1;
                    buoys.push(grown.at);
                }
                if !g.zone_of(hex).is_some_and(isle) {
                    continue;
                }
                // Every fourth column each way, each for 16.
                for x in (low[0]..=high[0]).step_by(4) {
                    for z in (low[1]..=high[1]).step_by(4) {
                        let sea = g.water_top(x, z) == level && g.height(x, z) < level - 1;
                        let isles = g.zone_at(x, z).is_some_and(isle);
                        wet += 16 * usize::from(sea && isles && here(x, z));
                    }
                }
            }
            for (i, a) in buoys.iter().enumerate() {
                for b in &buoys[i + 1..] {
                    let apart = f64::from(a[0] - b[0]).hypot(f64::from(a[2] - b[2]));
                    assert!(apart >= 6.0, "{a:?} {b:?}");
                }
            }
            count += buoys.len();
        }
        let density = count as f64 * 10_000.0 / wet as f64;
        assert!((1.2..=2.1).contains(&density), "{count} on {wet}");
        let share = |kind: &str| shares[&format!("harvesting/buoy_{kind}")] as f64 / count as f64;
        let [shell, glim, flux] = ["shell", "glim", "flux"].map(share);
        assert!(
            (0.36..=0.56).contains(&shell)
                && (0.22..=0.42).contains(&glim)
                && (0.12..=0.32).contains(&flux),
            "{shares:?}"
        );
    }

    #[test]
    fn a_wild_plants_entity_id_names_its_cell() {
        for cell in [
            [0, 0, 0],
            [-5_975, 61, 4_000],
            [8_191, 255, -8_192],
            [17, 100, -3],
        ] {
            let entity = wild_entity(cell);
            assert!(entity >= WILD_BASE);
            assert_eq!(wild_cell(entity), Some(cell));
        }
        assert_eq!(wild_cell(12_345), None);
        assert_eq!(wild_cell(WILD_BASE << 1), None);
    }

    #[test]
    fn every_layer_names_known_plants_and_the_wild_ones_their_interactives() {
        let table = HarvestTable::builtin();
        assert!(table.layer("biome/gen/caves01_harvesting").is_some());
        assert!(table.layer("mana_active").is_some());
        let mana = table.plant("plant/wild_trovian_mana").unwrap();
        assert!(matches!(&mana.form, Form::Wild { value: 20, .. }));
        let refused = HarvestTable::parse(
            "plants: {}\nlayers: {a: {place: top, rate: 1, plants: [[plant/x, 1]]}}",
        );
        assert!(refused.unwrap_err().contains("no plant plant/x"));
    }
}
