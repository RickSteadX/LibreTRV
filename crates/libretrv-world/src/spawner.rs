//! The mobs of an adventure world's open ground: each map column gets its residents once, when it
//! is first made for the world, and keeps them while the world is loaded.
//!
//! A column's residents ([`populate`]) are drawn from the world's seed and the column alone, when
//! it first lies in a living player's stream circle: up to `populate_per_tick` columns a tick,
//! nearest first, and at each check every column a waking player might reach at once. An official adventure zone's come from the
//! spawn layers its template lists (WORLD_DATA f9; data/spawn_layers.yaml, [`SpawnLayers`]): each
//! layer lays its density of single-mob points per column, 6 or more blocks apart, each mob drawn
//! by weight, on the ground's top, the canopy's within a layer's band, or the sea floor; some are
//! promoted to world bosses and quest elites by the zone level, and the shadow invasion lays its
//! packs and knights beside them. Any other zone (trvd's own recipes, the Sky Realm) takes its
//! biome's rule (data/biomes.yaml's `open_ground` and `residents`). None stands nearer the world's
//! spawn than `points.arrival_clear` or than its mob searches.
//!
//! A resident is a mob only while a living player is within `wake_radius` of its home (in 3D),
//! the nearest first, up to `awake_per_player` a living player and `awake_cap` in all, and sleeps
//! again after `sleep_after` with none within `sleep_radius` (data/tuning.yaml's `spawner`). Every
//! layer's birth carries its zone's tags. A killed one is gone for good, across restarts too
//! (libretrv-store's `dead_residents`), until the world is reset or made anew; only a biome rule's
//! `respawn` brings one back (the Sky Realm's giants).
//!
//! The official worlds (OBSERVED, the aw capture; data/spawn_layers.yaml's header): spawner
//! entities (kind 0x50 with component 0x8C, which the client drops) stood all over the open
//! ground, one prefab each, their shares the births'; births came singly, 0 to about 66 blocks from
//! the player and ahead of it. The client holds none of the spawner's rules: the exe's metadata of
//! "a component that spawns prefabs" holds no count or respawn time (FACT, the help texts at
//! `0x14113a650` on).
//!
//! The points model (a layer row's `grounds`, the Drowned World's; notes/water/plan.md D11): on
//! the grounds it names a layer lays its points by the natural top under them, each top its rate
//! per 256 columns, `spacing` apart within the layer and `cross_zone` from another zone's
//! (`column_points`); its mob is drawn by that top. A point is the server's alone, never sent
//! (FACT: the client has no factory for one). At each wake (`Spawner::wake`) it is stamped the
//! world day + 1 (0x8C f3, OBSERVED) and, with no live creature within the row's `block`, births at
//! its ground's `birth` chance (OBSERVED per unblocked wake, gap-2-2 §8), once a world day
//! (INFERRED), within 5.83 of the point (OBSERVED). Named points with no mob ([`Prop`]) never
//! birth. Every other row and ground keeps the model above, as it was.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::adventure::{LiquidKind, chosen};
use crate::columns::COLUMN_EDGE;
use crate::data::{Data, DataError, MobDraw, MobId};
use crate::events::EntityId;
use crate::mobs::{MobRole, MobSeed};
use crate::worldgen::mix;
use crate::worlds::{Biome, Realm, Recipe, ZoneRecipe};

/// The tag that makes a prefab's mob a world boss wherever it is born (FACT: the dragoni, the giant
/// terracotta, the t-rex and the candy egg keeper carry it, 0xD4).
pub const WORLD_BOSS_TAG: &str = "worldboss";

/// Where the table's layers lie among a zone's generation layers.
const GEN: &str = "biome/gen/";

/// The block kind of a decoration's cells (OBSERVED, the map columns: kind 21 "solid").
const DECORATION_KIND: u16 = 21;

/// Any height: a layer without a band.
const ANY_HEIGHT: [i32; 2] = [i32::MIN, i32::MAX];

/// How far from its pack's point a shadow invasion pack's other members stand, in blocks (ours).
const PACK_SPREAD: i32 = 3;

/// How far above or below its pack's point a member stands at most, in blocks, so that it stands
/// on the point's level of a column of two (ours: a ground's levels lie 25 or more apart).
const PACK_RISE: i32 = 8;

/// The spots of a column whose zones are read for its spawn layers: its corners and its middle.
const SAMPLES: [[i32; 2]; 5] = [[0, 0], [15, 0], [0, 15], [15, 15], [8, 8]];

/// One resident of a column: where it lives and what it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Resident {
    /// Its kind, a mob of the data.
    pub kind: MobId,
    /// Its home: the block it stands in, on the ground's top.
    pub home: [i32; 3],
    /// Which way it faces when it wakes, in radians.
    pub yaw: f32,
    /// How long after its death it comes back; `None`, never.
    pub respawn: Option<Duration>,
    /// What it is born as beside its kind.
    pub rank: Rank,
    /// A point of the points model's (module docs): its chance to birth at a wake and its block
    /// radius; `None` for a resident born at every wake.
    pub point: Option<Wake>,
}

/// How a point of the points model births (`Spawner::wake`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wake {
    /// Its chance to birth at a wake with no live creature within `block`.
    pub chance: f32,
    /// No birth while a live creature stands this near, in blocks (3D).
    pub block: f32,
}

/// A named point of the points model that never births (data/spawn_layers.yaml's `props`): the
/// server's alone, never sent (OBSERVED: 0 of 37 woken E_ points born).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prop {
    /// What it names (OBSERVED: an install blueprint, `E_pirate_rock_structure_02`).
    pub name: String,
    /// Where it stands: the block over its natural top.
    pub at: [i32; 3],
}

/// What a resident is born as beside its kind ([`SpawnLayers::birth`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rank {
    /// An ordinary mob; a world boss where its prefab carries [`WORLD_BOSS_TAG`].
    Plain,
    /// An ordinary layer mob promoted to a world boss.
    WorldBoss,
    /// An ordinary layer mob promoted to a quest elite.
    QuestElite,
    /// A shadow invasion pack's.
    Invader,
    /// A shadow invasion's lone elite.
    InvasionElite,
}

/// Where a resident is (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    /// At home, no mob of the world.
    Asleep,
    /// The mob of the world it is.
    Awake(EntityId),
    /// Killed: gone for good.
    Dead,
    /// Killed, back asleep at home at this instant.
    Resting(Instant),
    /// A point of the points model not born: the world day + 1 of its last wake, 0 before one
    /// (0x8C f3).
    Point(u32),
}

impl State {
    /// Whether a living player near wakes it on the world day `day`: asleep, or a point not woken
    /// that day.
    pub(crate) fn wakes(self, day: u32) -> bool {
        match self {
            Self::Asleep => true,
            Self::Point(stamp) => stamp <= day,
            _ => false,
        }
    }
}

/// Where a layer's points stand (data/spawn_layers.yaml's `place`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// On the dry ground's top, or the canopy's where the layer's band leaves the ground out.
    #[default]
    Ground,
    /// On the ground under the water.
    SeaFloor,
}

/// What the zone at a spot spawns ([`Ground::spawns`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Spawns<'a> {
    /// An official adventure zone's: its generation layers (WORLD_DATA f9), some of them spawn
    /// layers.
    Layers(&'a [&'static str]),
    /// Any other zone's, or the sea past the zones: its biome's open ground.
    Biome(Biome),
}

/// What [`populate`] needs to know of the world's ground.
pub trait Ground {
    /// The block a mob placed as `place` stands in at the block column `(x, z)`, its `y` from
    /// `band[0]` to before `band[1]`, if it may stand there (out of the caves' mouths and `clear`
    /// blocks or more from the dungeons).
    fn floor(&self, x: i32, z: i32, clear: i32, place: Place, band: [i32; 2]) -> Option<i32>;
    /// What the zone at the block column `(x, z)` spawns.
    fn spawns(&self, x: i32, z: i32) -> Spawns<'_>;
    /// The block column `(x, z)`'s zone index and its ground's key (its biome path's last part,
    /// data/spawn_layers.yaml's `grounds`); none off the zones, and by default.
    fn ground(&self, _x: i32, _z: i32) -> Option<(usize, &str)> {
        None
    }
    /// The natural top a point of the points model stands on at the block column `(x, z)`,
    /// `clear` blocks or more from the dungeons; none where none may stand, and by default.
    fn top(&self, _x: i32, _z: i32, _clear: i32) -> Option<PointTop> {
        None
    }
}

/// A block column's natural top as the points model reads it ([`Ground::top`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointTop {
    /// Where a point stands: the block over the top cell.
    pub y: i32,
    /// The top cell's kind and value (`3:2`, peaceful stone).
    pub cell: [u32; 2],
    /// Whether a decoration tops the column (kind 21).
    pub deco: bool,
    /// Whether the top is the sea floor, under the water.
    pub wet: bool,
}

/// Whether the zone `zone` of `recipe` takes its mobs from its spawn layers: an official
/// adventure or tutorial zone; a zone of trvd's own recipes and the Sky Realm's take their
/// biome's.
#[must_use]
pub fn layered(recipe: &Recipe, zone: &ZoneRecipe) -> bool {
    recipe.realm != Realm::Sky && zone.official.is_some()
}

/// The open ground's spawn layers and what goes with them (data/spawn_layers.yaml).
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnLayers {
    points: Points,
    layers: BTreeMap<String, Layer>,
    world_boss: RankRow,
    quest_elite: RankRow,
    affixes: Affixes,
    invasion: Invasion,
}

/// Where points stand (data/spawn_layers.yaml's `points`).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Points {
    gap: i32,
    arrival_clear: f32,
    clear: i32,
    tries: u32,
    darts: u32,
}

/// One spawn layer: its points' density, where they stand and their mobs; on the grounds its
/// points model names, that model's rule.
#[derive(Debug, Clone, PartialEq)]
struct Layer {
    /// Points a column (the old model); none for a layer of the points model alone.
    density: Option<f32>,
    place: Place,
    band: [i32; 2],
    mobs: MobDraw,
    points: Option<PointsRule>,
    /// The share of each mob's points laid as standing creatures, born at every wake while they
    /// live, not by a point's chance (`standing`).
    standing: Vec<(MobId, f32)>,
}

impl Layer {
    /// The share of `kind`'s points laid as standing creatures.
    fn standing(&self, kind: MobId) -> f32 {
        let row = self.standing.iter().find(|(mob, _)| *mob == kind);
        row.map_or(0.0, |&(_, share)| share)
    }
}

/// A layer's points model (data/spawn_layers.yaml's `grounds`; module docs).
#[derive(Debug, Clone, PartialEq)]
struct PointsRule {
    spacing: i32,
    block: f32,
    cross_zone: Option<i32>,
    grounds: BTreeMap<String, Rates>,
    /// The mobs by the point's top cell.
    by_top: BTreeMap<[u32; 2], MobDraw>,
    /// Every `by_top` mix pooled: a decoration-topped point's.
    pooled: MobDraw,
    /// The names its points take by weight where they never birth.
    props: Vec<(String, u32)>,
}

impl PointsRule {
    /// The mobs a point on `top` draws from: its top cell's mix, else (a decoration's, or a top
    /// cell the rule names no mix for) the pooled mix, else the row's `mobs`.
    fn draw<'a>(&'a self, top: PointTop, mobs: &'a MobDraw) -> &'a MobDraw {
        let own = (!top.deco && !top.wet).then(|| self.by_top.get(&top.cell));
        own.flatten()
            .unwrap_or(if top.wet { mobs } else { &self.pooled })
            .or(mobs)
    }
}

impl PointsRule {
    /// The points model of the layer row `row` (`key` names it in a fault), none where it names
    /// no ground.
    fn parse(
        key: &str,
        row: &LayerRow,
        find: &dyn Fn(&str) -> Option<MobId>,
    ) -> Result<Option<Self>, DataError> {
        const FILE: &str = "spawn_layers.yaml";
        let fault = |what: &str| DataError(format!("{FILE}: {key}: {what}"));
        if row.grounds.is_empty() {
            let stray = row.spacing.is_some()
                || row.block.is_some()
                || row.cross_zone.is_some()
                || !row.by_top.is_empty()
                || !row.props.is_empty();
            return if stray {
                Err(fault("the points model's keys with no grounds"))
            } else {
                Ok(None)
            };
        }
        // Two points of neighbouring columns are kept apart, never two farther ones.
        let reach = |value: i32| (1..=COLUMN_EDGE).contains(&value);
        let spacing = row.spacing.ok_or_else(|| fault("spacing is missing"))?;
        if !reach(spacing) || row.cross_zone.is_some_and(|cross| !reach(cross)) {
            return Err(fault("spacing or cross_zone not 1 to 16"));
        }
        let cell = |name: &str| -> Result<[u32; 2], DataError> {
            let parsed = name
                .split_once(':')
                .and_then(|(kind, value)| Some([kind.parse().ok()?, value.parse().ok()?]));
            parsed.ok_or_else(|| fault(&format!("{name} is no top cell kind:value")))
        };
        let mut by_top = BTreeMap::new();
        let mut pooled: BTreeMap<String, u32> = BTreeMap::new();
        for (top, weights) in &row.by_top {
            for (mob, weight) in weights {
                *pooled.entry(mob.clone()).or_default() += weight;
            }
            let mix = MobDraw::from_weights(FILE, &format!("{key}.by_top.{top}"), weights, find)?;
            by_top.insert(cell(top)?, mix);
        }
        let mut grounds = BTreeMap::new();
        for (name, ground) in &row.grounds {
            let alone = ground.birth.is_none()
                && ground.points.is_empty()
                && ground.near.is_none()
                && ground.mobs.is_empty();
            let ground = match &ground.same_as {
                Some(base) => (row.grounds.get(base))
                    .filter(|base| base.same_as.is_none() && alone)
                    .ok_or_else(|| {
                        fault(&format!(
                            "grounds.{name}: same_as names no row of its own, or keys beside it"
                        ))
                    })?,
                None => ground,
            };
            let rate = |value: f32| (0.0..=64.0).contains(&value);
            let birth = ground.birth.filter(|birth| (0.0..=1.0).contains(birth));
            let birth = birth.ok_or_else(|| fault(&format!("grounds.{name}: birth not 0 to 1")))?;
            let own = format!("{key}.grounds.{name}.mobs");
            let mut rates = Rates {
                tops: BTreeMap::new(),
                deco: 0.0,
                sea_floor: 0.0,
                near_border: 0.0,
                near: ground.near.unwrap_or(0),
                land: None,
                birth,
                mobs: MobDraw::from_weights(FILE, &own, &ground.mobs, find)?,
            };
            for (top, &value) in &ground.points {
                match top.as_str() {
                    "deco" => rates.deco = value,
                    "sea_floor" => rates.sea_floor = value,
                    "sea_floor_near_border" => rates.near_border = value,
                    "land" => rates.land = Some(value),
                    _ => drop(rates.tops.insert(cell(top)?, value)),
                }
            }
            let values =
                (rates.tops.values()).chain([&rates.deco, &rates.sea_floor, &rates.near_border]);
            let mixed = rates.land.is_some() && (rates.deco > 0.0 || !rates.tops.is_empty());
            if !values.chain(&rates.land).copied().all(rate)
                || !(0..=64).contains(&rates.near)
                || mixed
            {
                return Err(fault(&format!(
                    "grounds.{name}: a rate not 0 to 64, near not 0 to 64, or land beside a land top"
                )));
            }
            grounds.insert(name.clone(), rates);
        }
        let props: Vec<(String, u32)> = row.props.iter().map(|(n, &w)| (n.clone(), w)).collect();
        let never = grounds.values().all(|g| g.birth == 0.0);
        let named = !row.mobs.is_empty() || !by_top.is_empty() || row.cross_zone.is_some();
        if !props.is_empty() && (!never || named) || props.iter().any(|(_, w)| *w == 0) {
            return Err(fault(
                "props beside mobs, a birth or cross_zone, or a weight of 0",
            ));
        }
        Ok(Some(Self {
            spacing,
            block: row.block.unwrap_or(0.0),
            cross_zone: row.cross_zone,
            grounds,
            by_top,
            pooled: MobDraw::from_weights(FILE, key, &pooled, find)?,
            props,
        }))
    }
}

/// One ground's points and their birth chance (data/spawn_layers.yaml's `grounds` rows).
#[derive(Debug, Clone, PartialEq)]
struct Rates {
    /// Points per 256 block columns of each top cell.
    tops: BTreeMap<[u32; 2], f32>,
    deco: f32,
    sea_floor: f32,
    /// The sea floor's within `near` of the zone's border.
    near_border: f32,
    near: i32,
    /// Points per 256 block columns of any land top, for the tops' and `deco`.
    land: Option<f32>,
    birth: f32,
    /// The ground's own mobs, in place of the row's `mobs`; empty for the row's.
    mobs: MobDraw,
}

/// Which of a ground's rates a top takes ([`Rates::of`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TopKey {
    Cell([u32; 2]),
    Deco,
    SeaFloor,
    NearBorder,
    /// Any land top, a ground's with a `land` rate.
    Land,
}

impl Rates {
    /// Which of its rates `top` takes, and that rate in points per 256 block columns; `near`
    /// whether within `self.near` of its zone's border.
    fn of(&self, top: PointTop, near: impl FnOnce() -> bool) -> (TopKey, f32) {
        match (self.land, top) {
            (Some(land), PointTop { wet: false, .. }) => (TopKey::Land, land),
            (_, PointTop { wet: true, .. }) => {
                if self.near > 0 && self.near_border != self.sea_floor && near() {
                    (TopKey::NearBorder, self.near_border)
                } else {
                    (TopKey::SeaFloor, self.sea_floor)
                }
            }
            (_, PointTop { deco: true, .. }) => (TopKey::Deco, self.deco),
            (_, PointTop { cell, .. }) => (
                TopKey::Cell(cell),
                self.tops.get(&cell).copied().unwrap_or(0.0),
            ),
        }
    }
}

/// A promotion's birth and shares by zone level (data/spawn_layers.yaml's `ranks`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct RankRow {
    role: MobRole,
    scale: f32,
    tags: Vec<String>,
    shares: Vec<(u8, u8, f32)>,
}

impl RankRow {
    /// Its share of the ordinary births at zone level `level`.
    fn share(&self, level: u8) -> f32 {
        let row = self
            .shares
            .iter()
            .find(|(low, high, _)| (*low..=*high).contains(&level));
        row.map_or(0.0, |&(_, _, share)| share)
    }
}

/// From which level world bosses and quest elites are affixed, how many mod entries a boss
/// takes from each level, and how much larger one with a mod is drawn (data/spawn_layers.yaml's
/// `affixes`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Affixes {
    from: u8,
    scale: f32,
    tags: Vec<String>,
    count: Vec<(u8, usize)>,
}

/// The shadow invasion (data/spawn_layers.yaml's `invasion`).
#[derive(Debug, Clone, PartialEq)]
struct Invasion {
    from: u8,
    packs: Invaders,
    /// The weights of a pack of 1, 2 and more.
    sizes: Vec<u32>,
    elites: Invaders,
}

/// One kind of the invasion's.
#[derive(Debug, Clone, PartialEq)]
struct Invaders {
    mob: MobId,
    role: MobRole,
    density: f32,
    tags: Vec<String>,
}

impl Invaders {
    /// How one is born: its role and tags, at its prefab's size.
    fn birth(&self) -> Birth<'_> {
        let (role, scale, tags) = (self.role, 1.0, strs(&self.tags));
        Birth { role, scale, tags }
    }
}

/// How a resident is born ([`SpawnLayers::birth`]): its role, how much larger than its prefab it is
/// drawn and the tags its birth adds.
#[derive(Debug, Clone, PartialEq)]
pub struct Birth<'a> {
    /// Its role, which its tier's stats scale by.
    pub role: MobRole,
    /// How much larger than its prefab it is drawn.
    pub scale: f32,
    /// The tags its birth adds, in order.
    pub tags: Vec<&'a str>,
}

impl SpawnLayers {
    /// The layers of data/spawn_layers.yaml's `text`, each mob by its name in the roster (`find`).
    ///
    /// # Errors
    ///
    /// A [`DataError`]: a text that does not parse, a name that is no mob, a layer `same_as` one
    /// that is not a row of its own, or a number out of its range.
    pub(crate) fn parse(
        text: &str,
        find: &dyn Fn(&str) -> Option<MobId>,
    ) -> Result<Self, DataError> {
        const FILE: &str = "spawn_layers.yaml";
        let file: File = crate::data::read(FILE, text)?;
        let fault = |what: String| DataError(format!("{FILE}: {what}"));
        let mob = |key: &str, name: &str| {
            find(name).ok_or_else(|| fault(format!("{key}: {name} is not a mob of mobs.yaml")))
        };
        let density = |key: &str, value: f32| {
            ((0.0..=4.0).contains(&value))
                .then_some(value)
                .ok_or_else(|| {
                    fault(format!(
                        "{key}: a density of {value} is not 0 to 4 points a column"
                    ))
                })
        };
        let points = file.points;
        // A point stands half the gap inside its column, so that two columns' stand the gap apart.
        if !(1..COLUMN_EDGE / 2).contains(&points.gap)
            || points.tries == 0
            || points.darts == 0
            || points.clear < 0
            || !(0.0..).contains(&points.arrival_clear)
        {
            return Err(fault("points: a number out of range".to_owned()));
        }
        let mut layers = BTreeMap::new();
        for (name, row) in &file.layers {
            let key = format!("layers.{name}");
            let row = match &row.same_as {
                None => row,
                Some(base) => {
                    let base = file.layers.get(base).filter(|base| base.same_as.is_none());
                    let alone = row.density.is_none()
                        && row.mobs.is_empty()
                        && row.band.is_none()
                        && row.grounds.is_empty()
                        && row.standing.is_empty();
                    base.filter(|_| alone).ok_or_else(|| {
                        fault(format!(
                            "{key}: same_as names no row of its own, or keys beside it"
                        ))
                    })?
                }
            };
            let band = row.band.unwrap_or(ANY_HEIGHT);
            if band[0] >= band[1] {
                return Err(fault(format!("{key}: its band is empty")));
            }
            let mobs = MobDraw::from_weights(FILE, &key, &row.mobs, find)?;
            let points = PointsRule::parse(&key, row, find)?;
            let density = match row.density {
                Some(value) => Some(density(&key, value)?),
                None if points.is_some() => None,
                None => return Err(fault(format!("{key}: density is missing"))),
            };
            let drawn = points.as_ref().is_some_and(|rule| {
                !rule.pooled.is_empty() || rule.grounds.values().all(|g| !g.mobs.is_empty())
            });
            let props = points.as_ref().is_some_and(|rule| !rule.props.is_empty());
            if mobs.is_empty() && !drawn && !props {
                return Err(fault(format!("{key}: no mob")));
            }
            let mut standing = Vec::new();
            for (name, &share) in &row.standing {
                if !(0.0..=1.0).contains(&share) || points.is_none() {
                    return Err(fault(format!(
                        "{key}: standing.{name} not 0 to 1, or no grounds"
                    )));
                }
                standing.push((mob(&key, name)?, share));
            }
            let layer = Layer {
                density,
                place: row.place,
                band,
                mobs,
                points,
                standing,
            };
            layers.insert(name.clone(), layer);
        }
        let ranks = [&file.ranks.world_boss, &file.ranks.quest_elite];
        let shares = ranks.iter().flat_map(|rank| &rank.shares);
        let level = |level: u8| crate::worlds::ZoneLevel::new(level).is_some();
        let above = |value: f32| value > 0.0;
        if ranks.iter().any(|rank| !above(rank.scale))
            || shares.clone().any(|&(low, high, share)| {
                !level(low) || !level(high) || low > high || !(0.0..=1.0).contains(&share)
            })
            || (0..=crate::worlds::ZoneLevel::MAX.get())
                .any(|level| ranks.iter().map(|rank| rank.share(level)).sum::<f32>() > 1.0)
            || !above(file.affixes.scale)
            || file.affixes.count.is_empty()
            || !file.affixes.count.is_sorted_by(|a, b| a.0 < b.0)
            || file
                .affixes
                .count
                .iter()
                .any(|&(at, entries)| !level(at) || entries == 0)
        {
            return Err(fault(
                "ranks: a scale not above 0, or shares out of range".to_owned(),
            ));
        }
        let invasion = file.invasion;
        if !invasion.packs.sizes.iter().any(|&weight| weight > 0) {
            return Err(fault("invasion.packs.sizes: no weight above 0".to_owned()));
        }
        let invaders = |key: &str, row: InvadersRow| -> Result<Invaders, DataError> {
            Ok(Invaders {
                mob: mob(key, &row.mob)?,
                role: row.role,
                density: density(key, row.density)?,
                tags: row.tags,
            })
        };
        Ok(Self {
            points,
            layers,
            world_boss: file.ranks.world_boss,
            quest_elite: file.ranks.quest_elite,
            affixes: file.affixes,
            invasion: Invasion {
                from: invasion.from,
                sizes: invasion.packs.sizes.clone(),
                packs: invaders("invasion.packs", invasion.packs)?,
                elites: invaders("invasion.elites", invasion.elites)?,
            },
        })
    }

    /// Every mob a layer or the invasion lays.
    pub fn mobs(&self) -> impl Iterator<Item = MobId> + '_ {
        let layers = self.layers.values().flat_map(|layer| {
            let pooled = layer.points.iter().flat_map(|rule| {
                let grounds = rule.grounds.values().flat_map(|ground| ground.mobs.mobs());
                rule.pooled.mobs().chain(grounds)
            });
            layer.mobs.mobs().chain(pooled)
        });
        layers.chain([self.invasion.packs.mob, self.invasion.elites.mob])
    }

    /// How near the world's spawn no point stands, in blocks (but a mob that searches farther).
    #[must_use]
    pub fn arrival_clear(&self) -> f32 {
        self.points.arrival_clear
    }

    /// Whether `layer`, a zone's generation layer, is a spawn layer of the table that lays points
    /// by a column's density (the model before the points model).
    #[must_use]
    pub fn has(&self, layer: &str) -> bool {
        self.row(layer).is_some_and(|row| row.density.is_some())
    }

    /// Where `layer`'s points stand, and their band of heights, if it is a row of the table.
    #[must_use]
    pub fn stand(&self, layer: &str) -> Option<(Place, [i32; 2])> {
        self.row(layer).map(|row| (row.place, row.band))
    }

    /// The table's `index`th row in its order, with its name.
    fn nth(&self, index: usize) -> Option<(&str, &Layer)> {
        let (name, layer) = self.layers.iter().nth(index)?;
        Some((name.as_str(), layer))
    }

    /// The row of `layer`, a zone's generation layer (a name of the table under biome/gen/).
    fn row(&self, layer: &str) -> Option<&Layer> {
        self.layers.get(layer.strip_prefix(GEN).unwrap_or(layer))
    }

    /// How a resident of `rank` is born at zone level `level`, `world_boss` where its prefab
    /// carries [`WORLD_BOSS_TAG`]: a world boss's or a quest elite's role, size and tags, affixed
    /// from `affixes.from`; an invader's role and tags; else an ordinary mob's.
    #[must_use]
    pub fn birth(&self, rank: Rank, world_boss: bool, level: u8) -> Birth<'_> {
        let row = match rank {
            Rank::Invader => return self.invasion.packs.birth(),
            Rank::InvasionElite => return self.invasion.elites.birth(),
            _ if world_boss => &self.world_boss,
            Rank::WorldBoss => &self.world_boss,
            Rank::QuestElite => &self.quest_elite,
            Rank::Plain => {
                let (role, scale, tags) = (MobRole::Normal, 1.0, Vec::new());
                return Birth { role, scale, tags };
            }
        };
        let mut tags = if level >= self.affixes.from {
            strs(&self.affixes.tags)
        } else {
            Vec::new()
        };
        tags.extend(strs(&row.tags));
        let (role, scale) = (row.role, row.scale);
        Birth { role, scale, tags }
    }

    /// `seed`, a lair's, a dungeon's or a lesser boss at zone level `level`, affixed from the
    /// affixes' level as a world boss is: tagged their tags first (INFERRED their `affixes` tag,
    /// which the aw capture masks; OBSERVED gap-1-9 §2: every DW dungeon and kill-quest boss with
    /// mods). One whose prefab carries [`WORLD_BOSS_TAG`] is drawn at a world boss's scale, its
    /// role's numbers kept (OBSERVED DW c6: the sea dragon, a Large's boss at `dungeon_boss`'s
    /// 5.8 and 1.2, drawn 2.25 times its prefab with its mods; notes/water/sea-dragon.md).
    #[must_use]
    pub fn boss_affixed(&self, mut seed: MobSeed, level: u8) -> MobSeed {
        let prefab = seed.prefab.as_deref();
        let tags = prefab.map_or(&[][..], |prefab| &prefab.tags[..]);
        if tags
            .iter()
            .any(|tag| tag.eq_ignore_ascii_case(WORLD_BOSS_TAG))
        {
            seed = seed.drawn(self.world_boss.scale);
        }
        if level < self.affixes.from {
            return seed;
        }
        let fresh = self
            .affixes
            .tags
            .iter()
            .filter(|tag| !seed.tags.contains(tag));
        let tags: Vec<String> = fresh.cloned().collect();
        seed.tags.splice(0..0, tags);
        seed
    }

    /// How many mod entries an affixed boss of zone level `level` takes: the count's row at or
    /// below it, none below the first ([`crate::mobs::affixes`]).
    #[must_use]
    pub fn affix_count(&self, level: u8) -> usize {
        let mut rows = self.affixes.count.iter().rev();
        rows.find(|(at, _)| *at <= level)
            .map_or(0, |&(_, count)| count)
    }

    /// How much larger a boss with a mod is drawn ([`crate::mobs::affixes`]).
    #[must_use]
    pub fn affix_scale(&self) -> f32 {
        self.affixes.scale
    }

    /// The rank a layer's ordinary birth of the world `laying` takes for a draw of `unit` (0 to
    /// below 1): a world boss, a quest elite where the world has them, or none, each by its share
    /// at the world's zone level.
    fn promote(&self, laying: &Laying<'_>, unit: f32) -> Rank {
        let level = laying.level;
        let boss = (laying.world_boss).unwrap_or_else(|| self.world_boss.share(level));
        let elite = if laying.quest_elites {
            self.quest_elite.share(level)
        } else {
            0.0
        };
        if unit < boss {
            Rank::WorldBoss
        } else if unit < boss + elite {
            Rank::QuestElite
        } else {
            Rank::Plain
        }
    }
}

/// `tags` as text.
fn strs(tags: &[String]) -> Vec<&str> {
    tags.iter().map(String::as_str).collect()
}

/// The index a draw of `unit` (0 to below 1) takes among `weights`, each by its share.
fn pick(weights: &[u32], unit: f32) -> usize {
    let total: u32 = weights.iter().sum();
    let mut left = (unit * total as f32) as u32;
    for (index, &weight) in weights.iter().enumerate() {
        if left < weight {
            return index;
        }
        left -= weight;
    }
    weights.len().saturating_sub(1)
}

/// data/spawn_layers.yaml as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    points: Points,
    #[serde(deserialize_with = "crate::data::unique")]
    layers: BTreeMap<String, LayerRow>,
    ranks: RanksRow,
    affixes: Affixes,
    invasion: InvasionRow,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LayerRow {
    density: Option<f32>,
    #[serde(default)]
    place: Place,
    band: Option<[i32; 2]>,
    #[serde(default, deserialize_with = "crate::data::unique")]
    mobs: BTreeMap<String, u32>,
    same_as: Option<String>,
    spacing: Option<i32>,
    block: Option<f32>,
    cross_zone: Option<i32>,
    #[serde(default, deserialize_with = "crate::data::unique")]
    grounds: BTreeMap<String, GroundRow>,
    #[serde(default, deserialize_with = "crate::data::unique")]
    by_top: BTreeMap<String, BTreeMap<String, u32>>,
    #[serde(default, deserialize_with = "crate::data::unique")]
    props: BTreeMap<String, u32>,
    #[serde(default, deserialize_with = "crate::data::unique")]
    standing: BTreeMap<String, f32>,
}

/// A ground's row of a layer's points model as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroundRow {
    #[serde(default, deserialize_with = "crate::data::unique")]
    points: BTreeMap<String, f32>,
    near: Option<i32>,
    birth: Option<f32>,
    same_as: Option<String>,
    #[serde(default, deserialize_with = "crate::data::unique")]
    mobs: BTreeMap<String, u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RanksRow {
    world_boss: RankRow,
    quest_elite: RankRow,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InvasionRow {
    from: u8,
    packs: InvadersRow,
    elites: InvadersRow,
}

/// A kind of the invasion's as written; `sizes`, a pack's.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InvadersRow {
    mob: String,
    role: MobRole,
    density: f32,
    #[serde(default)]
    sizes: Vec<u32>,
    tags: Vec<String>,
}

/// What [`populate`] needs to know of the world.
pub struct Laying<'a> {
    /// The world's seed.
    pub seed: u64,
    /// The world's spawn point.
    pub spawn: [f32; 3],
    /// The world's zone level.
    pub level: u8,
    /// Whether the world lists the adventure worlds' `worldnpctags` service (OBSERVED from
    /// Elite): its layers' births promoted ([`crate::worlds::Recipe::lists_npc_tags`]).
    pub npc_tags: bool,
    /// Whether those births are promoted to kill-quest elites too, else to world bosses alone
    /// ([`crate::worlds::Recipe::promotes_quest_elites`]).
    pub quest_elites: bool,
    /// The share of those births promoted to world bosses where the world's file gives one
    /// ([`crate::worlds::Recipe::world_boss_share`]), else the table's by the zone level.
    pub world_boss: Option<f32>,
    /// Whether the world lists their `invasion_standard` service: the shadow invasion laid
    /// ([`crate::worlds::Recipe::lists_invasion`]). The Shores of the Everdark lists neither
    /// (OBSERVED, c1101b).
    pub invasion: bool,
    /// The data: the layers' table, the biomes' rules and the roster.
    pub data: &'a Data,
    /// How far a mob of a kind the world knows looks for a target (its 0x56 f6, else
    /// [`crate::mobs::ROSTER_SEARCH`]); `None` for a kind it does not know, which is laid nowhere.
    pub search: &'a dyn Fn(MobId) -> Option<f32>,
}

/// The residents of the column at `origin` of the world `laying` tells (module docs): an
/// official adventure zone's from its spawn layers and the shadow invasion, any other zone's from
/// the biome at the column's middle. The same for the same world and column, every time.
#[must_use]
pub fn populate(origin: [i32; 2], ground: &dyn Ground, laying: &Laying) -> Vec<Resident> {
    populate_with(origin, ground, laying, &mut PointMemo::default())
}

/// [`populate`], the points model's columns laid before kept in `memo`.
fn populate_with(
    origin: [i32; 2],
    ground: &dyn Ground,
    laying: &Laying,
    memo: &mut PointMemo,
) -> Vec<Resident> {
    let table = laying.data.spawn_layers();
    let mut column = Column {
        origin,
        ground,
        laying,
        draws: Draws::of_column(laying.seed, origin),
        residents: Vec::new(),
    };
    let mut layers: Vec<&'static str> = Vec::new();
    let mut biome = None;
    for [dx, dz] in SAMPLES {
        match ground.spawns(origin[0] + dx, origin[1] + dz) {
            Spawns::Layers(listed) => {
                let named = listed.iter().filter(|layer| table.has(layer));
                for &layer in named {
                    if !layers.contains(&layer) {
                        layers.push(layer);
                    }
                }
            }
            Spawns::Biome(of) => biome = Some(of),
        }
    }
    if !layers.is_empty() {
        column.lay_layers(&layers);
        column.lay_invasion();
    } else if let Some(biome) = biome {
        column.lay_biome(biome);
    }
    column.lay_points(memo);
    column.residents
}

/// The named points of the column at `origin` (the points model's rows with `props`), each name
/// drawn by weight; the same every time.
#[must_use]
pub fn props(origin: [i32; 2], ground: &dyn Ground, laying: &Laying) -> Vec<Prop> {
    props_with(origin, ground, laying, &mut PointMemo::default())
}

/// [`props`], the points model's columns laid before kept in `memo`.
fn props_with(
    origin: [i32; 2],
    ground: &dyn Ground,
    laying: &Laying,
    memo: &mut PointMemo,
) -> Vec<Prop> {
    let table = laying.data.spawn_layers();
    let points = column_points(origin, ground, laying, memo);
    let mut draws = Draws::of_column(laying.seed ^ PROP_NAMES, origin);
    let mut named = Vec::new();
    for point in points.into_iter().filter(|point| point.named) {
        let Some(rule) = table
            .nth(point.layer)
            .and_then(|(_, layer)| layer.points.as_ref())
        else {
            continue;
        };
        let names = &rule.props;
        let weights: Vec<u32> = names.iter().map(|(_, weight)| *weight).collect();
        let name = names[pick(&weights, draws.unit())].0.clone();
        named.push(Prop { name, at: point.at });
    }
    named
}

/// The salts of the points model's draws (ours): the points, their mobs, the props' names, a
/// wake's roll and a birth's spot.
const POINTS: u64 = 0x504F_494E_5453;
const POINT_MOBS: u64 = 0x4D4F_4253_3131;
const PROP_NAMES: u64 = 0x4E41_4D45_5321;
const WAKE_ROLL: u64 = 0x524F_4C4C_3131;
const BIRTH_SPOT: u64 = 0x5350_4F54_3131;

/// The block columns a column's expected points are read from, a 4 x 4 grid each standing for 16
/// (ours).
const POINT_SAMPLES: [i32; 4] = [2, 6, 10, 14];

/// How far from its point a birth stands at most, squared: OBSERVED every one of 634 births within
/// sqrt 34 = 5.83 on the ground plane, an integer offset; and up or down (OBSERVED -5 to +5).
const SPOT_REACH: i32 = 34;
const SPOT_RISE: i32 = 5;

/// The spots a birth tries before it stands on its point (ours).
const SPOT_TRIES: u32 = 4;

/// A block column some layer of the points model lays on ([`column_points`]): its zone, its
/// ground's key, its zone's layers and its top.
#[derive(Debug, Clone, Copy)]
struct Site<'g> {
    zone: usize,
    key: &'g str,
    listed: &'g [&'static str],
    top: PointTop,
}

/// A point of the points model laid ([`column_points`]).
#[derive(Debug, Clone, Copy)]
struct Point {
    at: [i32; 3],
    /// Its layer's place in the table ([`SpawnLayers::nth`]).
    layer: usize,
    /// Whether its layer names props.
    named: bool,
    /// Its layer's `cross_zone`.
    cross: Option<i32>,
    zone: usize,
    top: PointTop,
    birth: f32,
}

/// The points model's columns laid so far ([`column_points`]).
type PointMemo = HashMap<[i32; 2], Vec<Point>>;

/// Which of four the column at `origin` is, by its column x and z being odd: a column lays its
/// points after its neighbours of a lower one, and two of one are never neighbours (ours).
fn class(origin: [i32; 2]) -> u8 {
    let [x, z] = origin.map(|v| u8::from(v.div_euclid(COLUMN_EDGE).rem_euclid(2) == 1));
    x + 2 * z
}

/// Whether the zone's generation layers `listed` hold the table's layer `name`.
fn lists(listed: &[&str], name: &str) -> bool {
    listed
        .iter()
        .any(|layer| layer.strip_prefix(GEN).unwrap_or(layer) == name)
}

/// Whether another zone's ground (or none) lies within `near` of the block column `at` of the
/// zone `zone`, read along eight rays at a third, two thirds and all of it (ours).
fn near_border(ground: &dyn Ground, at: [i32; 2], zone: usize, near: i32) -> bool {
    const RAYS: [[i32; 2]; 8] = [
        [5, 0],
        [4, 4],
        [0, 5],
        [-4, 4],
        [-5, 0],
        [-4, -4],
        [0, -5],
        [4, -4],
    ];
    (1..=3).any(|third| {
        RAYS.iter().any(|ray| {
            let [dx, dz] = ray.map(|v| v * near * third / 15);
            ground
                .ground(at[0] + dx, at[1] + dz)
                .is_none_or(|(other, _)| other != zone)
        })
    })
}

/// The ground row, ground key, top class and rate of the layer `name`'s `rule` at `site`, the block
/// column `at`; none where its zone does not list the layer or the rule names no row for its
/// ground.
fn class_of<'r>(
    ground: &dyn Ground,
    (name, rule): (&str, &'r PointsRule),
    site: &Site,
    at: [i32; 2],
) -> Option<(&'r Rates, &'r str, TopKey, f32)> {
    let (key, rates) = rule.grounds.get_key_value(site.key)?;
    if !lists(site.listed, name) {
        return None;
    }
    let near = || near_border(ground, at, site.zone, rates.near);
    let (class, rate) = rates.of(site.top, near);
    Some((rates, key.as_str(), class, rate))
}

/// The points of the points model's layers in the column at `origin` (module docs). Each layer's count by ground and top class is its rate over
/// the column's tops (read at [`POINT_SAMPLES`]); each point, in a drawn order, takes the first of
/// `points.darts` spots of the column on its ground and class, `spacing` from the layer's other
/// points and `cross_zone` from another zone's where both rows give it, those of the column's
/// neighbours of a lower [`class`] laid first. So a column lays the same points whichever is laid
/// first; `memo` holds the columns laid so far.
fn column_points<'g>(
    origin: [i32; 2],
    ground: &'g dyn Ground,
    laying: &Laying,
    memo: &mut PointMemo,
) -> Vec<Point> {
    if let Some(points) = memo.get(&origin) {
        return points.clone();
    }
    let table = laying.data.spawn_layers();
    let clear = table.points.clear;
    let rules: Vec<(usize, &str, &PointsRule)> = (table.layers.iter().enumerate())
        .filter_map(|(at, (name, layer))| Some((at, name.as_str(), layer.points.as_ref()?)))
        .collect();
    // The block columns some rule lays on, each read once.
    let mut sites: HashMap<[i32; 2], Option<Site<'g>>> = HashMap::new();
    let mut site = |x: i32, z: i32| -> Option<Site<'g>> {
        *sites.entry([x, z]).or_insert_with(|| {
            let (zone, key) = ground.ground(x, z)?;
            let Spawns::Layers(listed) = ground.spawns(x, z) else {
                return None;
            };
            let laid = (rules.iter())
                .any(|(_, name, rule)| rule.grounds.contains_key(key) && lists(listed, name));
            let top = if laid {
                ground.top(x, z, clear)?
            } else {
                return None;
            };
            Some(Site {
                zone,
                key,
                listed,
                top,
            })
        })
    };
    let class_of = |rule, name, here: &Site, at| class_of(ground, (name, rule), here, at);
    // Each layer's points expected by its ground and top class, over the samples.
    let mut expected: BTreeMap<(usize, &str, TopKey), f32> = BTreeMap::new();
    for dx in POINT_SAMPLES {
        for dz in POINT_SAMPLES {
            let at = [origin[0] + dx, origin[1] + dz];
            let Some(here) = site(at[0], at[1]) else {
                continue;
            };
            for (index, &(_, name, rule)) in rules.iter().enumerate() {
                if let Some((_, key, class, rate)) = class_of(rule, name, &here, at) {
                    *expected.entry((index, key, class)).or_default() += rate / 16.0;
                }
            }
        }
    }
    expected.retain(|_, count| *count > 0.0);
    if expected.is_empty() {
        memo.insert(origin, Vec::new());
        return Vec::new();
    }
    let own = class(origin);
    let mut prior = Vec::new();
    for dx in -1..=1 {
        for dz in -1..=1 {
            let next = [origin[0] + dx * COLUMN_EDGE, origin[1] + dz * COLUMN_EDGE];
            if class(next) < own {
                prior.extend(column_points(next, ground, laying, memo));
            }
        }
    }
    let mut draws = Draws::of_column(laying.seed ^ POINTS, origin);
    let mut placed: Vec<Point> = Vec::new();
    // Each point on a spot of its own ground and top class, so that a crowded class keeps its
    // shortfall rather than handing it to another, the classes' points in a drawn order.
    let mut slots = Vec::new();
    for (&slot, &count) in &expected {
        slots.extend(std::iter::repeat_n(slot, draws.count(count) as usize));
    }
    for at in (1..slots.len()).rev() {
        slots.swap(at, draws.below(at as i32 + 1) as usize);
    }
    for (index, want_key, want_class) in slots {
        let (layer, name, rule) = rules[index];
        for _ in 0..table.points.darts {
            let at = [
                origin[0] + draws.below(COLUMN_EDGE),
                origin[1] + draws.below(COLUMN_EDGE),
            ];
            let Some(here) = site(at[0], at[1]) else {
                continue;
            };
            let Some((rates, key, class, _)) = class_of(rule, name, &here, at) else {
                continue;
            };
            if key != want_key || class != want_class {
                continue;
            }
            let near = prior.iter().chain(&placed).any(|other| {
                let [dx, dz] = [other.at[0] - at[0], other.at[2] - at[1]];
                let apart = dx * dx + dz * dz;
                let spacing = (other.layer == layer).then_some(rule.spacing);
                let cross = (other.zone != here.zone)
                    .then(|| rule.cross_zone.zip(other.cross))
                    .flatten()
                    .map(|(a, b)| a.max(b));
                spacing
                    .into_iter()
                    .chain(cross)
                    .any(|least| apart < least * least)
            });
            if near {
                continue;
            }
            placed.push(Point {
                at: [at[0], here.top.y, at[1]],
                layer,
                named: !rule.props.is_empty(),
                cross: rule.cross_zone,
                zone: here.zone,
                top: here.top,
                birth: rates.birth,
            });
            break;
        }
    }
    memo.insert(origin, placed.clone());
    placed
}

/// One column being laid ([`populate`]).
struct Column<'a> {
    origin: [i32; 2],
    ground: &'a dyn Ground,
    laying: &'a Laying<'a>,
    draws: Draws,
    residents: Vec<Resident>,
}

impl Column<'_> {
    /// Each of `layers`' points: its density's count, each mob drawn by weight and promoted by
    /// the zone level's shares.
    fn lay_layers(&mut self, layers: &[&'static str]) {
        let laying = self.laying;
        let table = laying.data.spawn_layers();
        let ground = self.ground;
        for &name in layers {
            let Some((layer, density)) = table.row(name).and_then(|l| Some((l, l.density?))) else {
                continue;
            };
            for _ in 0..self.draws.count(density) {
                let Some(kind) = layer.mobs.pick(f64::from(self.draws.unit())) else {
                    continue;
                };
                let unit = self.draws.unit();
                let rank = if laying.npc_tags {
                    table.promote(laying, unit)
                } else {
                    Rank::Plain
                };
                // Not on a ground the layer's points model names.
                let lists = |x: i32, z: i32| {
                    matches!(ground.spawns(x, z), Spawns::Layers(l) if l.contains(&name))
                        && !(layer.points.as_ref())
                            .zip(ground.ground(x, z))
                            .is_some_and(|(rule, (_, key))| rule.grounds.contains_key(key))
                };
                self.lay(kind, rank, (layer.place, layer.band), &lists);
            }
        }
    }

    /// The points model's points of the column ([`column_points`]), each a resident of a mob drawn
    /// by its top (or its ground's own mobs) and promoted by the zone level's shares, but one of a
    /// kind the world does not know or near the spawn; a mob's `standing` share of them standing
    /// creatures, no points.
    fn lay_points(&mut self, memo: &mut PointMemo) {
        let laying = self.laying;
        let table = laying.data.spawn_layers();
        let points = column_points(self.origin, self.ground, laying, memo);
        let mut draws = Draws::of_column(laying.seed ^ POINT_MOBS, self.origin);
        for point in points.into_iter().filter(|point| !point.named) {
            let (unit, promotion, yaw) = (draws.unit(), draws.unit(), draws.yaw());
            let Some((_, layer)) = table.nth(point.layer) else {
                continue;
            };
            let Some(rule) = layer.points.as_ref() else {
                continue;
            };
            let [x, _, z] = point.at;
            let own = (self.ground.ground(x, z)).and_then(|(_, key)| rule.grounds.get(key));
            let mobs = rule.draw(
                point.top,
                own.map_or(&layer.mobs, |g| g.mobs.or(&layer.mobs)),
            );
            let Some(kind) = mobs.pick(f64::from(unit)) else {
                continue;
            };
            let standing = layer.standing(kind);
            let wake = (standing == 0.0 || draws.unit() >= standing).then_some(Wake {
                chance: point.birth,
                block: rule.block,
            });
            if (laying.search)(kind).is_none() || !self.clear_of_spawn(kind, point.at) {
                continue;
            }
            let rank = if laying.npc_tags {
                table.promote(laying, promotion)
            } else {
                Rank::Plain
            };
            self.residents.push(Resident {
                kind,
                home: point.at,
                yaw,
                respawn: None,
                rank,
                point: wake,
            });
        }
    }

    /// The shadow invasion's lone elites and packs, from its zone level on, in the zones of the
    /// column that hold a spawn layer.
    fn lay_invasion(&mut self) {
        let laying = self.laying;
        let table = laying.data.spawn_layers();
        let invasion = &table.invasion;
        if laying.level < invasion.from || !laying.invasion {
            return;
        }
        let ground = self.ground;
        let holds = |x: i32, z: i32| match ground.spawns(x, z) {
            Spawns::Layers(listed) => listed.iter().any(|layer| table.has(layer)),
            Spawns::Biome(_) => false,
        };
        let anywhere = (Place::Ground, ANY_HEIGHT);
        for _ in 0..self.draws.count(invasion.elites.density) {
            self.lay(invasion.elites.mob, Rank::InvasionElite, anywhere, &holds);
        }
        for _ in 0..self.draws.count(invasion.packs.density) {
            let size = 1 + pick(&invasion.sizes, self.draws.unit());
            let mob = invasion.packs.mob;
            let Some(point) = self.lay(mob, Rank::Invader, anywhere, &holds) else {
                continue;
            };
            for _ in 1..size {
                self.lay_beside(mob, point);
            }
        }
    }

    /// The rule of `biome`'s open ground (biomes.yaml's `residents`): a group of up to `most` in
    /// `share` of the columns, each of a kind drawn among its `open_ground` the world knows.
    fn lay_biome(&mut self, biome: Biome) {
        let laying = self.laying;
        let data = laying.data;
        let rule = &data.biome(biome).residents;
        if self.draws.unit() >= rule.share {
            return;
        }
        // The group's count, then where it gathers: a spot of the column with room around it.
        let most = rule.most;
        let count = 1 + ((self.draws.unit() * most as f32) as u32).min(most - 1);
        let edge = COLUMN_EDGE;
        let tries = data.spawn_layers().points.tries;
        for _ in 0..count {
            let spot = (0..tries).find_map(|_| {
                let x = self.origin[0] + self.draws.below(edge);
                let z = self.origin[1] + self.draws.below(edge);
                let y = self
                    .ground
                    .floor(x, z, rule.clear, Place::Ground, ANY_HEIGHT)?;
                let free = !self
                    .residents
                    .iter()
                    .any(|other| other.home[0] == x && other.home[2] == z);
                free.then_some([x, y, z])
            });
            let Some(home) = spot else {
                continue;
            };
            let Spawns::Biome(here) = self.ground.spawns(home[0], home[2]) else {
                continue;
            };
            let search = laying.search;
            let known = data.biome(here).open_ground.iter().copied();
            let choices: Vec<MobId> = known.filter(|&kind| search(kind).is_some()).collect();
            if choices.is_empty() {
                continue;
            }
            let at = (self.draws.unit() * choices.len() as f32) as usize;
            let kind = choices[at.min(choices.len() - 1)];
            if !self.clear_of_spawn(kind, home) {
                continue;
            }
            let yaw = self.draws.yaw();
            let (respawn, rank) = (rule.respawn, Rank::Plain);
            self.residents.push(Resident {
                kind,
                home,
                yaw,
                respawn,
                rank,
                point: None,
            });
        }
    }

    /// One point of `kind` and `rank` placed as `place`, at a spot of the column half the gap or
    /// more inside it, `points.gap` or more from the column's other residents and clear of the
    /// spawn: up to `points.tries` spots, none if one falls where `fits` does not take its zone
    /// (so that a layer keeps its density over its zones' share of the column). Its home.
    fn lay(
        &mut self,
        kind: MobId,
        rank: Rank,
        (place, band): (Place, [i32; 2]),
        fits: &dyn Fn(i32, i32) -> bool,
    ) -> Option<[i32; 3]> {
        let points = self.laying.data.spawn_layers().points;
        (self.laying.search)(kind)?;
        let inset = (points.gap + 1) / 2;
        let span = COLUMN_EDGE - 2 * inset;
        for _ in 0..points.tries {
            let x = self.origin[0] + inset + self.draws.below(span);
            let z = self.origin[1] + inset + self.draws.below(span);
            if !fits(x, z) {
                return None;
            }
            let Some(y) = self.ground.floor(x, z, points.clear, place, band) else {
                continue;
            };
            let gap = points.gap as f32;
            let near = self.residents.iter().any(|other| {
                let [ox, _, oz] = other.home;
                ((ox - x) as f32).hypot((oz - z) as f32) < gap
            });
            if near || !self.clear_of_spawn(kind, [x, y, z]) {
                continue;
            }
            let (home, yaw) = ([x, y, z], self.draws.yaw());
            self.residents.push(Resident {
                kind,
                home,
                yaw,
                respawn: None,
                rank,
                point: None,
            });
            return Some(home);
        }
        None
    }

    /// A shadow invasion pack's member of `kind` beside its point `point`, on the ground within
    /// [`PACK_SPREAD`] of it, on its level ([`PACK_RISE`]), at a home of its own.
    fn lay_beside(&mut self, kind: MobId, point: [i32; 3]) {
        let points = self.laying.data.spawn_layers().points;
        for _ in 0..points.tries {
            let [dx, dz] = [0; 2].map(|_| self.draws.below(2 * PACK_SPREAD + 1) - PACK_SPREAD);
            let (x, z) = (point[0] + dx, point[2] + dz);
            let band = [point[1] - PACK_RISE, point[1] + PACK_RISE + 1];
            let Some(y) = self.ground.floor(x, z, points.clear, Place::Ground, band) else {
                continue;
            };
            let home = [x, y, z];
            let taken = self.residents.iter().any(|other| other.home == home);
            if taken || !self.clear_of_spawn(kind, home) {
                continue;
            }
            let yaw = self.draws.yaw();
            self.residents.push(Resident {
                kind,
                home,
                yaw,
                respawn: None,
                rank: Rank::Invader,
                point: None,
            });
            return;
        }
    }

    /// Whether a mob of `kind` at `home` stands `points.arrival_clear` or more from the world's
    /// spawn on the ground plane, and farther than it searches.
    fn clear_of_spawn(&self, kind: MobId, home: [i32; 3]) -> bool {
        let points = self.laying.data.spawn_layers().points;
        let search = (self.laying.search)(kind).unwrap_or(0.0);
        let spawn = self.laying.spawn;
        let away = (home[0] as f32 + 0.5 - spawn[0]).hypot(home[2] as f32 + 0.5 - spawn[2]);
        away >= points.arrival_clear.max(search)
    }
}

/// Flakbeard, the Drowned World's open-isles world boss, a mini-boss in dragon form with no lair
/// (tuning.yaml's `flakbeard`): in a world whose roll of `world_rate` takes him, one resident on
/// the land of a zone whose ground is `ground`, in a moderately open spot: every column within
/// `open_radius` of him dry, bare, of no dungeon and within `open_rise` of his top. The hexes in a
/// draw of the world's seed, `tries` spots drawn about each one's site, each `lair_gap` or more
/// from every dungeon's record of its hex and the hexes around it; a world boss by his prefab,
/// never back once killed (ours). OBSERVED c5: on zone 4's sand, open so to 8 blocks and not to
/// 10, 93 from the nearest lair, no spawn point. None in a world with no such ground.
#[must_use]
pub fn flakbeard(
    ground: &crate::AdventureGround,
    open: &dyn Ground,
    data: &Data,
) -> Option<Resident> {
    use crate::zones::Hex;
    let rule = &data.tuning().flakbeard;
    let kind = data.find(&rule.mob)?;
    let (layout, zones) = (ground.layout(), &ground.recipe().zones);
    let isle = |zone: Option<usize>| zone.is_some_and(|zone| zones[zone].biome == rule.ground);
    let seed = u64::from(ground.world().seed);
    let draw = |key: u64| mix(seed ^ key);
    let roll = (draw(FLAKBEARD_KEY) >> 40) as f32 / (1u64 << 24) as f32;
    if roll >= rule.world_rate {
        return None;
    }
    let rings = (0..=rule.rings).flat_map(|ring| Hex::ORIGIN.ring(ring));
    let mut hexes: Vec<Hex> = rings.filter(|&hex| isle(layout.zone_of(hex))).collect();
    hexes.sort_by_key(|hex| draw(u64::from(hex.key())));
    // The trader ships and props hold no record and are no lair: he stands near them (ours).
    let far = |[x, z]: [i32; 2], hex: Hex| {
        let dungeons = ground.dungeons_of(hex);
        let lairs = dungeons.iter().filter(|d| !d.class.unmapped());
        lairs.into_iter().all(|dungeon| {
            let [rx, _, rz] = dungeon.record_spot();
            ((rx - x) as f32).hypot((rz - z) as f32) >= rule.lair_gap
        })
    };
    let r = rule.open_radius;
    let in_the_open = |[x, z]: [i32; 2], y: i32| {
        (-r..=r).all(|dx| {
            (-r..=r).filter(|dz| dx * dx + dz * dz <= r * r).all(|dz| {
                let top = open.top(x + dx, z + dz, 0);
                top.is_some_and(|top| !top.wet && !top.deco && (top.y - y).abs() <= rule.open_rise)
            })
        })
    };
    // A hex's size is a few hundred blocks: the conversions are exact.
    let half = layout.hex_size().map(|v| (v / 2.0) as i32);
    hexes.into_iter().find_map(|hex| {
        let [sx, sz] = layout.site(hex).map(|v| v.floor() as i32);
        let mut draws = Draws(draw(FLAKBEARD_KEY ^ mix(u64::from(hex.key()))));
        (0..rule.tries).find_map(|_| {
            let x = sx + draws.below(2 * half[0] + 1) - half[0];
            let z = sz + draws.below(2 * half[1] + 1) - half[1];
            if !isle(ground.zone_at(x, z)) {
                return None;
            }
            let y = open.floor(x, z, 0, Place::Ground, [0, 256])?;
            let home = layout.cell_at(x as f32 + 0.5, z as f32 + 0.5);
            let near = (0..=1).flat_map(|ring| home.ring(ring));
            let stands = near.into_iter().all(|hex| far([x, z], hex)) && in_the_open([x, z], y);
            stands.then_some(Resident {
                kind,
                home: [x, y, z],
                yaw: 0.0,
                respawn: None,
                rank: Rank::Plain,
                point: None,
            })
        })
    })
}

/// The key of [`flakbeard`]'s roll among the world seed's draws (ours).
const FLAKBEARD_KEY: u64 = 0xF1A4_BEA4_D000_0001;

/// A world's residents (module docs): the populated columns, and which residents are awake.
#[derive(Debug, Default)]
pub(crate) struct Spawner {
    pub(crate) next_check: Option<Instant>,
    /// Every populated column, by origin, with its residents and where each is (none for a
    /// column that holds none).
    pub(crate) columns: HashMap<[i32; 2], Vec<(Resident, State)>>,
    /// The awake residents' mobs: their column, their index there, and since when no living
    /// player has been within tuning.yaml's `spawner.sleep_radius`.
    pub(crate) awake: BTreeMap<EntityId, ([i32; 2], usize, Option<Instant>)>,
    /// The homes of every resident killed, the stored ones (libretrv-store's `dead_residents`)
    /// and those since: a column populated after a restart has them dead from the start.
    pub(crate) buried: HashSet<[i32; 3]>,
    /// The homes of the residents killed since the last write ([`Spawner::unsaved`]).
    unsaved: Vec<[i32; 3]>,
    /// The stream circle's column offsets, nearest first (`crate::stream::stream_offsets`), made
    /// at the first need.
    pub(crate) circle: Vec<[i32; 2]>,
    /// The column each living player stood in when every column of its circle had its residents.
    pub(crate) laid_around: HashMap<crate::events::SessionId, [i32; 2]>,
    /// The columns populated since the last check, for its log.
    pub(crate) laid: usize,
    /// The named points of the populated columns that hold some ([`props`]): kept, never born,
    /// never sent.
    pub(crate) props: HashMap<[i32; 2], Vec<Prop>>,
    /// The points model's columns laid so far, the populated ones' neighbours too.
    memo: PointMemo,
    /// The world's residents of a spot of their own ([`flakbeard`]), each laid with the column
    /// that holds it; `None` until the world's first column is laid.
    pub(crate) placed: Option<Vec<Resident>>,
}

/// What a point's wake reads ([`Spawner::wake`]).
pub(crate) struct Waking<'a> {
    /// The world's seed.
    pub(crate) seed: u64,
    /// The world day ([`world_day`]).
    pub(crate) day: u32,
    /// The live creatures' places.
    pub(crate) creatures: &'a [[f32; 3]],
    /// The open ground.
    pub(crate) ground: &'a dyn Ground,
    /// The table, whose `points.clear` a birth's spot keeps from the dungeons.
    pub(crate) layers: &'a SpawnLayers,
}

/// The world day at the world's age `age` in seconds: floor((age + 240) / 480), the clock's
/// (OBSERVED: a point's 0x8C f3 is it + 1 at the wake, 339 of 339; gap-1-3 §4).
#[must_use]
pub(crate) fn world_day(age: f64) -> u32 {
    ((age.max(0.0) + 240.0) / 480.0).floor() as u32
}

/// Where a point at `home` births (module docs): a spot within [`SPOT_REACH`] of it on the
/// ground plane and [`SPOT_RISE`] up or down, on the ground or the sea floor and `clear` from the
/// dungeons, the first of [`SPOT_TRIES`] drawn from the world's `seed`; else the point.
fn birth_spot(home: [i32; 3], seed: u64, clear: i32, ground: &dyn Ground) -> [i32; 3] {
    let [x, y, z] = home;
    let key = |v: i32| u64::from(v.cast_unsigned());
    let mut draw = mix(seed ^ BIRTH_SPOT ^ mix(key(x) ^ mix(key(z) ^ mix(key(y)))));
    let band = [y - SPOT_RISE, y + SPOT_RISE + 1];
    for _ in 0..SPOT_TRIES {
        draw = mix(draw);
        let [dx, dz] = [draw % 11, (draw >> 16) % 11].map(|v| v as i32 - 5);
        if dx * dx + dz * dz > SPOT_REACH {
            continue;
        }
        let (sx, sz) = (x + dx, z + dz);
        let stand = (ground.floor(sx, sz, clear, Place::Ground, band))
            .or_else(|| ground.floor(sx, sz, clear, Place::SeaFloor, band));
        if let Some(sy) = stand {
            return [sx, sy, sz];
        }
    }
    home
}

impl Spawner {
    /// A world's spawner, with the residents killed before (by their homes).
    pub(crate) fn with_buried(buried: impl IntoIterator<Item = [i32; 3]>) -> Self {
        Self {
            buried: buried.into_iter().collect(),
            ..Self::default()
        }
    }

    /// The column at `origin` populated ([`populate`], [`props`]).
    pub(crate) fn lay_column(&mut self, origin: [i32; 2], ground: &dyn Ground, laying: &Laying) {
        let named = props_with(origin, ground, laying, &mut self.memo);
        if !named.is_empty() {
            self.props.insert(origin, named);
        }
        let mut residents = populate_with(origin, ground, laying, &mut self.memo);
        let placed = self.placed.iter().flatten();
        let held = |resident: &&Resident| {
            crate::column_origin(resident.home[0], resident.home[2]) == origin
        };
        residents.extend(placed.filter(held).cloned());
        self.settle_column(origin, residents);
    }

    /// The column at `origin` populated with `residents`, those killed before dead, the points not
    /// born not woken yet.
    pub(crate) fn settle_column(&mut self, origin: [i32; 2], residents: Vec<Resident>) {
        let column = residents
            .into_iter()
            .map(|resident| {
                let state = if self.buried.contains(&resident.home) {
                    State::Dead
                } else if resident.point.is_some() {
                    State::Point(0)
                } else {
                    State::Asleep
                };
                (resident, state)
            })
            .collect();
        self.columns.insert(origin, column);
    }

    /// Where the resident at `slot` (its column and index), which [`State::wakes`] on the world
    /// day, is born now that a living player came near (module docs): at home, but a point of the
    /// points model at its birth's spot ([`birth_spot`]), where a point not born, stamped the day +
    /// 1, births only with no live creature within its block and by its chance, one roll for the
    /// point and the day. `None`: no birth.
    pub(crate) fn wake(&mut self, slot: ([i32; 2], usize), waking: &Waking) -> Option<[i32; 3]> {
        let (resident, state) = self.columns.get_mut(&slot.0)?.get_mut(slot.1)?;
        let Some(point) = resident.point else {
            return (*state == State::Asleep).then_some(resident.home);
        };
        let home = resident.home;
        let clear = waking.layers.points.clear;
        let spot = || birth_spot(home, waking.seed, clear, waking.ground);
        let day = waking.day;
        match *state {
            State::Asleep => return Some(spot()),
            State::Point(stamp) if stamp <= day => *state = State::Point(day + 1),
            _ => return None,
        }
        let at = home.map(|v| v as f32 + 0.5);
        let away = |c: &[f32; 3]| ((c[0] - at[0]).hypot(c[2] - at[2])).hypot(c[1] - home[1] as f32);
        if waking.creatures.iter().any(|c| away(c) < point.block) {
            return None;
        }
        let key = |v: i32| u64::from(v.cast_unsigned());
        let roll = mix(waking.seed
            ^ WAKE_ROLL
            ^ mix(key(home[0]) ^ mix(key(home[2]) ^ mix(u64::from(day)))));
        let unit = (roll >> 40) as f32 / (1u64 << 24) as f32;
        (unit < point.chance).then(spot)
    }

    /// The resident of the mob `entity`, awake, killed at `now`: dead, or resting until its
    /// respawn.
    pub(crate) fn killed(&mut self, entity: EntityId, now: Instant) {
        let column = self.awake.get(&entity);
        let slot = column.and_then(|&(origin, index, _)| self.columns.get(&origin)?.get(index));
        let state = match slot.and_then(|(resident, _)| resident.respawn) {
            Some(respawn) => State::Resting(now + respawn),
            None => State::Dead,
        };
        self.settle(entity, state);
    }

    /// The residents resting whose respawn is due by `now` are asleep at home again.
    pub(crate) fn rested(&mut self, now: Instant) {
        for (_, state) in self.columns.values_mut().flatten() {
            if matches!(*state, State::Resting(due) if due <= now) {
                *state = State::Asleep;
            }
        }
    }

    /// Whether a resident rests till after `now`.
    pub(crate) fn resting_past(&self, now: Instant) -> bool {
        let mut states = self.columns.values().flatten().map(|(_, state)| *state);
        states.any(|state| matches!(state, State::Resting(due) if due > now))
    }

    /// The resident of the mob `entity`, awake, set to `state`.
    pub(crate) fn settle(&mut self, entity: EntityId, state: State) {
        if let Some((origin, index, _)) = self.awake.remove(&entity)
            && let Some(slot) = self
                .columns
                .get_mut(&origin)
                .and_then(|column| column.get_mut(index))
        {
            slot.1 = state;
            if state == State::Dead && self.buried.insert(slot.0.home) {
                self.unsaved.push(slot.0.home);
            }
        }
    }

    /// Every resident killed lives again, asleep at home (a world's reset, which restores its
    /// fresh state); the kills not yet written are forgotten.
    pub(crate) fn revive(&mut self) {
        self.buried.clear();
        self.unsaved.clear();
        for (_, state) in self.columns.values_mut().flatten() {
            if matches!(*state, State::Dead | State::Resting(_)) {
                *state = State::Asleep;
            }
        }
    }

    /// The homes of the residents killed since the last write, for the store.
    pub(crate) fn unsaved(&self) -> &[[i32; 3]] {
        &self.unsaved
    }

    /// The first `count` of [`Spawner::unsaved`] are written.
    pub(crate) fn saved(&mut self, count: usize) {
        self.unsaved.drain(..count.min(self.unsaved.len()));
    }
}

/// The open ground of an adventure world as [`populate`] reads it.
pub struct OpenGround<'a> {
    /// The ground.
    pub ground: &'a crate::AdventureGround,
    /// The world's bounds.
    pub bounds: &'a libretrv_store::Aabb,
}

impl Ground for OpenGround<'_> {
    /// Inside the world's bounds, `clear` blocks or more from the dungeons and the spawn shrines:
    /// on one of the column's levels within the band ([`Place::Ground`]: the dry ground's top
    /// where no cave opens it, an upper level's (a slab, a canopy), a lower level's floor (a
    /// cavern's under a crust); a draw of the column's picks one where two or more are, design
    /// wg2 3.5), or on the ground under the water ([`Place::SeaFloor`]), with no decoration's
    /// block at its feet or head; in the Sky Realm on an island's grass or dirt with nothing over
    /// it.
    fn floor(&self, x: i32, z: i32, clear: i32, place: Place, band: [i32; 2]) -> Option<i32> {
        let within = |y: &i32| (band[0]..band[1]).contains(y);
        let stand = match self.ground.sky() {
            Some(sky) => {
                let height = self.ground.height(x, z);
                (place == Place::Ground)
                    .then(|| sky.land().natural_top(x, z) == Some((height, true)))
                    .and_then(|top| top.then_some(height + 1))
            }
            None => {
                let levels = self.ground.levels(x, z);
                let height = levels.base;
                // Under a liquid of any kind, or in a flush one's top cell; the sea floor's under
                // water only.
                let liquid = (self.ground.liquid_top(x, z)).filter(|&(top, _)| height <= top);
                let wet = liquid.is_some();
                let water = liquid.is_some_and(|(_, kind)| kind == LiquidKind::Water);
                let open = self.ground.open(x, z);
                let stand = match place {
                    Place::Ground => {
                        let fits = |top: &crate::adventure::Top| {
                            within(&(top.y + 1)) && (!top.open_ground() || !wet && !open)
                        };
                        let draw = self.ground.level_draw(x, z, 0x5BA3);
                        chosen(levels.tops(), draw, fits).map(|top| top.y + 1)
                    }
                    Place::SeaFloor => (water && !open).then_some(height + 1),
                };
                // Not where a decoration stands over the floor, its feet or head in a block
                // (notes wg2 x.md: a Good Karma monkey born in a Neon City decoration's block).
                let decorated = |y| self.ground.decoration_collides(x, y, z);
                let blocked = |y: i32| decorated(y) || decorated(y + 1);
                stand.filter(|&y| !blocked(y))
            }
        };
        let y = stand.filter(within)?;
        (self.ground.dungeons_covering(x, z, clear).is_empty()
            && !self.ground.near_shrine(x, z, clear)
            && self.bounds.contains(x, y, z))
        .then_some(y)
    }

    fn spawns(&self, x: i32, z: i32) -> Spawns<'_> {
        let recipe = self.ground.recipe();
        match self.ground.zone_at(x, z).map(|zone| &recipe.zones[zone]) {
            Some(zone) if layered(recipe, zone) => Spawns::Layers(&zone.layers),
            Some(zone) => Spawns::Biome(zone.biome),
            None => Spawns::Biome(Biome::Sea),
        }
    }

    /// Its zone and its official ground's path's last part (an f20 alternate's for an alternate
    /// ground); none in the Sky Realm.
    fn ground(&self, x: i32, z: i32) -> Option<(usize, &str)> {
        if self.ground.recipe().realm == Realm::Sky {
            return None;
        }
        let path = self.ground.ground_path(self.ground.ground_at(x, z)?)?;
        let key = path.rsplit('/').next().unwrap_or(path);
        Some((self.ground.zone_at(x, z)?, key))
    }

    /// Its ground's top cell (but a cave's mouth or a liquid not water), inside the world's bounds
    /// and `clear` blocks or more from the dungeons and the spawn shrines; a decoration's when one
    /// stands over it or its roots are the top cell. In the Skylands, the highest cell of its
    /// final column that is not an air current or water, a plant's too (OBSERVED gap-1-7 §9: 287
    /// of 292 mana points over the top of grass 245, stone 29, kind 21 14, lot 2, kit 2, and 5
    /// two over it, INFERRED over a plant, which `top_solid` leaves out); none under water or
    /// over the void; none in the Sky Realm.
    fn top(&self, x: i32, z: i32, clear: i32) -> Option<PointTop> {
        if self.ground.recipe().realm == Realm::Sky {
            return None;
        }
        if self.ground.sky().is_some() {
            let solid = self.ground.top_solid(x, z);
            let top = solid + i32::from(solid >= 0 && self.ground.solid(x, solid + 1, z));
            let (cell, y) = (self.ground.cell(x, top, z), top + 1);
            let wet = crate::block_kinds::liquid(self.ground.cell(x, y, z).kind);
            let open = solid >= 0
                && self.ground.dungeons_covering(x, z, clear).is_empty()
                && !self.ground.near_shrine(x, z, clear)
                && self.bounds.contains(x, y, z);
            return open.then_some(PointTop {
                y,
                cell: [u32::from(cell.kind), cell.data],
                deco: cell.kind == DECORATION_KIND,
                wet,
            });
        }
        if self.ground.open(x, z) {
            return None;
        }
        let height = self.ground.levels(x, z).base;
        let liquid = (self.ground.liquid_top(x, z)).filter(|&(top, _)| height <= top);
        if liquid.is_some_and(|(_, kind)| kind != LiquidKind::Water) {
            return None;
        }
        let cell = self.ground.cell(x, height, z);
        let y = height + 1;
        let deco = cell.kind == DECORATION_KIND || self.ground.decoration_collides(x, y, z);
        let open = self.ground.dungeons_covering(x, z, clear).is_empty()
            && !self.ground.near_shrine(x, z, clear)
            && self.bounds.contains(x, y, z);
        open.then_some(PointTop {
            y,
            cell: [u32::from(cell.kind), cell.data],
            deco,
            wet: liquid.is_some(),
        })
    }
}

/// The draws of one column: splitmix64 seeded by the world's seed and the column (ours).
struct Draws(u64);

impl Draws {
    fn of_column(seed: u64, origin: [i32; 2]) -> Self {
        let [x, z] = origin.map(|v| u64::from(v.cast_unsigned()));
        Self(seed ^ x.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ z.wrapping_mul(0xC2B2_AE3D_27D4_EB4F))
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// The next draw in `[0, 1)`.
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// The next draw in `0..n`, for `n` of at least 1.
    fn below(&mut self, n: i32) -> i32 {
        (self.next() % u64::from(n.max(1).cast_unsigned())) as i32
    }

    /// How many points a density of `density` a column lays here: its whole part, and one more
    /// by its fraction.
    fn count(&mut self, density: f32) -> u32 {
        let whole = density.floor();
        whole as u32 + u32::from(self.unit() < density - whole)
    }

    /// A facing, in radians.
    fn yaw(&mut self) -> f32 {
        self.unit() * std::f32::consts::TAU - std::f32::consts::PI
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two zones at 10, split at x 0: west of it the highlands' biome rule's (land from x -400,
    /// sea past it), east of it an official zone whose layers are `LAYERS`, its ground dry west of
    /// x 400 and sea floor at 30 east of it.
    struct Flat;

    const LAYERS: [&str; 2] = ["fae_spawns", "isletreasure_underwaterspawns"];

    impl Ground for Flat {
        fn floor(&self, x: i32, _z: i32, _clear: i32, place: Place, band: [i32; 2]) -> Option<i32> {
            let wet = !(-400..400).contains(&x);
            let y = match place {
                Place::Ground => (!wet).then_some(11),
                Place::SeaFloor => wet.then_some(31),
            };
            y.filter(|y| (band[0]..band[1]).contains(y))
        }
        fn spawns(&self, x: i32, _z: i32) -> Spawns<'_> {
            if x >= 0 {
                Spawns::Layers(&LAYERS)
            } else {
                Spawns::Biome(Biome::Highlands)
            }
        }
    }

    const FAR: [f32; 3] = [-10_000.0, 0.0, -10_000.0];

    fn laying(seed: u64, spawn: [f32; 3], level: u8) -> Laying<'static> {
        static SEARCH: fn(MobId) -> Option<f32> = |_| Some(14.0);
        Laying {
            seed,
            spawn,
            level,
            npc_tags: true,
            quest_elites: true,
            world_boss: None,
            invasion: true,
            data: Data::builtin(),
            search: &SEARCH,
        }
    }

    /// The highlands' rule, biomes.yaml's top row's.
    static RULE: std::sync::LazyLock<&crate::data::Residents> =
        std::sync::LazyLock::new(|| &Data::builtin().biome(Biome::Highlands).residents);

    #[test]
    fn a_biome_rule_s_column_has_the_same_residents_every_time_in_it() {
        let mut groups = 0;
        let mut mobs = 0;
        let columns = 2000;
        for i in 0..columns {
            let origin = [-16 - i % 20 * 16, i / 20 * 16];
            let residents = populate(origin, &Flat, &laying(7, FAR, 4));
            assert_eq!(residents, populate(origin, &Flat, &laying(7, FAR, 4)));
            assert!(residents.len() <= RULE.most as usize);
            for resident in &residents {
                assert!((origin[0]..origin[0] + 16).contains(&resident.home[0]));
                assert!((origin[1]..origin[1] + 16).contains(&resident.home[2]));
                assert_eq!((resident.home[1], resident.rank), (11, Rank::Plain));
                let highlands = &Data::builtin().biome(Biome::Highlands).open_ground;
                assert!(highlands.contains(&resident.kind));
            }
            groups += usize::from(!residents.is_empty());
            mobs += residents.len();
        }
        // About the share of columns, about two a group.
        let share = groups as f32 / columns as f32;
        assert!((share - RULE.share).abs() < 0.04, "{share}");
        assert!(
            mobs > groups && mobs < groups * RULE.most as usize,
            "{mobs} {groups}"
        );
        // Another world, other residents; none of an unknown kind, none near the spawn.
        let differ = (0..200).any(|i| {
            let origin = [-16 - i * 16, 0];
            populate(origin, &Flat, &laying(7, FAR, 4))
                != populate(origin, &Flat, &laying(8, FAR, 4))
        });
        assert!(differ);
        let none = |_: MobId| None;
        for i in 0..200 {
            let origin = [-16 - i % 10 * 16, i / 10 * 16];
            let unknown = Laying {
                search: &none,
                ..laying(3, FAR, 4)
            };
            assert!(populate(origin, &Flat, &unknown).is_empty());
            let spawn = [origin[0] as f32 + 8.0, 11.0, origin[1] as f32 + 8.0];
            assert!(populate(origin, &Flat, &laying(3, spawn, 4)).is_empty());
        }
    }

    #[test]
    fn a_layer_lays_its_density_of_single_points_apart_on_its_place_and_promotes_by_level() {
        let table = Data::builtin().spawn_layers();
        let gap = table.points.gap as f32;
        let fae = &table.layers["fae_spawns"];
        // The pirate-hat pebble's layer stands on the sea floor (crate::npcs::good_karma).
        let mut karma = Data::builtin().good_karma().iter();
        let pebble = karma.find(|row| row.prefab.ends_with("pebble_piratehat"));
        let layer = &pebble.unwrap().layers[0];
        assert_eq!(
            table.stand(layer).map(|(place, _)| place),
            Some(Place::SeaFloor)
        );
        let (mut land, mut sea) = (Vec::new(), Vec::new());
        let mut ranks: BTreeMap<(u8, &str), usize> = BTreeMap::new();
        let columns = 24 * 200;
        for level in [0, 4] {
            for i in 0..columns {
                // Dry columns from x 0 to 383, sea floor from x 400.
                let origin = [i % 24 * 16 + if i % 48 < 24 { 0 } else { 400 }, i / 24 * 16];
                let residents = populate(origin, &Flat, &laying(11, FAR, level));
                for (index, one) in residents.iter().enumerate() {
                    let [x, y, z] = one.home;
                    // A point half the gap inside its column; a pack's members beside it.
                    let pack = one.rank == Rank::Invader;
                    let inset = if pack { 0 } else { 3 };
                    assert!(
                        (origin[0] + inset..origin[0] + 16 - inset).contains(&x),
                        "{one:?}"
                    );
                    assert!(
                        (origin[1] + inset..origin[1] + 16 - inset).contains(&z),
                        "{one:?}"
                    );
                    let apart = residents[..index].iter().all(|other| {
                        let [ox, _, oz] = other.home;
                        pack || ((ox - x) as f32).hypot((oz - z) as f32) >= gap
                    });
                    assert!(apart, "{residents:?}");
                    let rank = match one.rank {
                        Rank::Invader | Rank::InvasionElite => "invasion",
                        Rank::WorldBoss | Rank::QuestElite => "promoted",
                        Rank::Plain => "plain",
                    };
                    *ranks.entry((level, rank)).or_default() += 1;
                    if one.rank == Rank::Plain && level == 0 {
                        if y == 11 {
                            land.push(one.kind)
                        } else {
                            sea.push(one.kind)
                        }
                    }
                }
            }
        }
        // Each layer on its own place, by its density (none from the sea-floor layer on land).
        let fae_mobs: Vec<MobId> = fae.mobs.mobs().collect();
        assert!(land.iter().all(|kind| fae_mobs.contains(kind)));
        let isles = &table.layers["isletreasure_underwaterspawns"];
        assert!(
            sea.iter()
                .all(|kind| isles.mobs.mobs().any(|mob| mob == *kind))
        );
        let expected = |layer: &Layer| layer.density.unwrap() * (columns / 2) as f32;
        assert!(
            (land.len() as f32 - expected(fae)).abs() < expected(fae) * 0.25,
            "{}",
            land.len()
        );
        assert!(
            (sea.len() as f32 - expected(isles)).abs() < expected(isles) * 0.25,
            "{}",
            sea.len()
        );
        // Novice holds no promoted mob and no invasion; Uber holds both.
        assert_eq!(ranks.get(&(0, "promoted")), None, "{ranks:?}");
        assert_eq!(ranks.get(&(0, "invasion")), None, "{ranks:?}");
        assert!(
            ranks[&(4, "promoted")] > 0 && ranks[&(4, "invasion")] > 0,
            "{ranks:?}"
        );
    }

    /// Playtest 1 issue 2 (OBSERVED c4 and c6: the 24 kill-quest births counted as the Drowned
    /// World's open elites each stood on a lair's quest controller; the Skylands' 32 too, G36):
    /// both gem worlds' layers' births are promoted to world bosses alone, at their file's
    /// worldnpctags share (0.025); an adventure world's to quest elites too, at the table's.
    #[test]
    fn the_gem_worlds_open_ground_promotes_no_quest_elite() {
        use crate::worlds::adventure2::WorldKey;
        use crate::worlds::{TierWorld, ZoneLevel};
        let table = Data::builtin().spawn_layers();
        let level = ZoneLevel::new(12).unwrap();
        let gem = |key| TierWorld::adventure2(WorldKey::of(key).unwrap(), level, 7);
        let worlds = [gem("drowned"), gem("skylands"), TierWorld::new(level, 7)];
        let shares = worlds.map(|world| {
            let recipe = world.recipe().unwrap();
            let laying = Laying {
                quest_elites: recipe.promotes_quest_elites(),
                world_boss: recipe.world_boss_share(),
                ..laying(7, FAR, 12)
            };
            let draws = (0..10_000).map(|i| table.promote(&laying, i as f32 / 10_000.0));
            let share = |rank| draws.clone().filter(|&r| r == rank).count() as f32 / 10_000.0;
            [share(Rank::WorldBoss), share(Rank::QuestElite)]
        });
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        let [boss, elite] = [table.world_boss.share(12), table.quest_elite.share(12)];
        assert!(elite > 0.0);
        let want = [[0.025, 0.0], [0.025, 0.0], [boss, elite]];
        for (index, [bosses, elites]) in shares.into_iter().enumerate() {
            assert!(near(bosses, want[index][0]), "{index}: {bosses}");
            assert!(near(elites, want[index][1]), "{index}: {elites}");
        }
    }

    /// The aw's ground: the spires01 zone's land west of x 0 (y 11), the Lost Isles' sea east of it
    /// (its floor at 31), each zone's layers as data/adventure_worlds.yaml lists them.
    struct Aw;

    const AW_SPIRES: [&str; 2] = ["spires01_spawns", "lair_spires"];
    const AW_ISLES: [&str; 4] = [
        "isletreasure_underwaterspawns",
        "lair_isletreasure",
        "isles_ugc_props",
        "pirate_props",
    ];

    impl Ground for Aw {
        fn floor(&self, x: i32, _z: i32, _clear: i32, place: Place, band: [i32; 2]) -> Option<i32> {
            let y = match (place, x < 0) {
                (Place::Ground, true) => Some(11),
                (Place::SeaFloor, false) => Some(31),
                _ => None,
            };
            y.filter(|y| (band[0]..band[1]).contains(y))
        }
        fn spawns(&self, x: i32, _z: i32) -> Spawns<'_> {
            Spawns::Layers(if x < 0 { &AW_SPIRES } else { &AW_ISLES })
        }
    }

    /// D11 test 3: the old model's placements, hashed, are main's at 2aa8441f.
    #[test]
    fn the_old_model_places_as_before() {
        use crate::columns::{FNV_START, fnv};
        let data = Data::builtin();
        let mut hash = FNV_START;
        for level in [0, 4, 9] {
            for i in 0..1600 {
                let origin = [(i % 40 - 20) * 16, (i / 40 - 20) * 16];
                for one in populate(origin, &Aw, &laying(5, FAR, level)) {
                    fnv(&mut hash, data.mob(one.kind).name.as_bytes());
                    one.home
                        .iter()
                        .for_each(|v| fnv(&mut hash, &v.to_le_bytes()));
                    fnv(&mut hash, &one.yaw.to_bits().to_le_bytes());
                    fnv(
                        &mut hash,
                        format!("{:?}{:?}", one.rank, one.respawn).as_bytes(),
                    );
                }
            }
        }
        assert_eq!(hash, 0xa69a_7bac_73a0_b2fa);
    }

    /// A synthetic Drowned World, every block column's top cell at y 100 on land and 60 under
    /// the sea: the undead zone (1) from x -512, its 01 ground north of z 0 and its shallow ground
    /// south; the highlands (2) from x 512; the isles (3) from x 1024, land in a quarter of its
    /// 32-squares. Each land top by a mosaic of the zone's three cells and decorations, a quarter
    /// each.
    struct Flood;

    const UNDEAD: [&str; 1] = ["biome/gen/adventure2/flood/flood_undead_spawns"];
    const HIGHLANDS: [&str; 1] = ["biome/gen/adventure2/flood/flood_highlands_spawns"];
    const ISLES: [&str; 3] = [
        "biome/gen/isletreasure_spawns",
        "biome/gen/isletreasure_underwaterspawns",
        "biome/gen/pirate_props",
    ];

    impl Flood {
        fn zone(x: i32) -> Option<usize> {
            [-512, 512, 1024]
                .iter()
                .rposition(|&from| x >= from)
                .map(|at| at + 1)
        }
        fn wet(x: i32, z: i32) -> bool {
            Self::zone(x) == Some(3) && (x.div_euclid(32) + z.div_euclid(32)).rem_euclid(4) != 0
        }
    }

    impl Ground for Flood {
        fn floor(&self, x: i32, z: i32, _clear: i32, place: Place, band: [i32; 2]) -> Option<i32> {
            let y = match (place, Self::wet(x, z)) {
                (Place::Ground, false) => 101,
                (Place::SeaFloor, true) => 61,
                _ => return None,
            };
            Self::zone(x).and((band[0]..band[1]).contains(&y).then_some(y))
        }
        fn spawns(&self, x: i32, _z: i32) -> Spawns<'_> {
            match Self::zone(x) {
                Some(1) => Spawns::Layers(&UNDEAD),
                Some(2) => Spawns::Layers(&HIGHLANDS),
                Some(_) => Spawns::Layers(&ISLES),
                None => Spawns::Biome(Biome::Sea),
            }
        }
        fn ground(&self, x: i32, z: i32) -> Option<(usize, &str)> {
            let key = match Self::zone(x)? {
                1 if z >= 0 => "flood_undead_01",
                1 => "flood_undead_shallow_01",
                2 => "flood_highlands_01",
                _ => "flood_isletreasure",
            };
            Some((Self::zone(x)?, key))
        }
        fn top(&self, x: i32, z: i32, _clear: i32) -> Option<PointTop> {
            let zone = Self::zone(x)?;
            let wet = Self::wet(x, z);
            let tile = (x.div_euclid(5) * 3 + z.div_euclid(7)).rem_euclid(4) as usize;
            let cells = [
                [[3, 0], [2, 1], [20, 1]],
                [[3, 2], [2, 0], [20, 1]],
                [[20, 1], [2, 10], [3, 0]],
            ];
            let cell = if wet {
                [20, 1]
            } else {
                cells[zone - 1][tile.min(2)]
            };
            let y = if wet { 61 } else { 101 };
            Some(PointTop {
                y,
                cell,
                deco: tile == 3 && !wet,
                wet,
            })
        }
    }

    /// The top a test counts a point's rate by.
    fn tile(top: PointTop) -> String {
        if top.deco {
            "deco".into()
        } else {
            format!("{}:{}", top.cell[0], top.cell[1])
        }
    }

    /// The residents of the columns from `low` to before `high` (column origins), the points
    /// alone.
    fn points_in(low: [i32; 2], high: [i32; 2], seed: u64) -> Vec<(Resident, [i32; 2])> {
        let mut points = Vec::new();
        for x in (low[0]..high[0]).step_by(16) {
            for z in (low[1]..high[1]).step_by(16) {
                let laid = populate([x, z], &Flood, &laying(seed, FAR, 6));
                let laid = laid.into_iter().filter(|r| r.point.is_some());
                points.extend(laid.map(|resident| (resident, [x, z])));
            }
        }
        points
    }

    /// D11 test 1: on the undead ground and its shallow one each top's points come to its rate
    /// within 10 % (a decoration's few within 35 %), a layer's points stand 6 or more apart
    /// across the columns, and none of a land zone within 10 of another's.
    #[test]
    fn the_points_model_lays_each_tops_rate_apart_and_clear_of_another_zones() {
        let table = Data::builtin().spawn_layers();
        let rule = table.row("adventure2/flood/flood_undead_spawns").unwrap();
        let rule = rule.points.as_ref().unwrap();
        let (low, high) = ([-496, -256], [496, 256]);
        let points = points_in(low, high, 21);
        let mut found: BTreeMap<(&str, String), f32> = BTreeMap::new();
        for (resident, _) in &points {
            let [x, _, z] = resident.home;
            let top = Flood.top(x, z, 0).unwrap();
            let (_, ground) = Flood.ground(x, z).unwrap();
            *found.entry((ground, tile(top))).or_default() += 1.0;
            assert_eq!(resident.point.map(|p| p.block), Some(20.0));
        }
        let mut columns: BTreeMap<(&str, String), f32> = BTreeMap::new();
        for x in low[0]..high[0] {
            for z in low[1]..high[1] {
                let top = Flood.top(x, z, 0).unwrap();
                *columns
                    .entry((Flood.ground(x, z).unwrap().1, tile(top)))
                    .or_default() += 1.0;
            }
        }
        for ((ground, top), count) in &columns {
            let rates = &rule.grounds[*ground];
            let want = match top.as_str() {
                "deco" => rates.deco,
                cell => {
                    rates.tops[&cell
                        .split_once(':')
                        .map(|(k, v)| [k.parse().unwrap(), v.parse().unwrap()])
                        .unwrap()]
                }
            };
            let got = found.get(&(ground, top.clone())).copied().unwrap_or(0.0) / count * 256.0;
            let within = if top == "deco" { 0.35 } else { 0.10 };
            assert!(
                (got / want - 1.0).abs() < within,
                "{ground} {top}: {got} against {want}"
            );
        }
        // Apart across the columns.
        let homes: Vec<[i32; 3]> = points.iter().map(|(r, _)| r.home).collect();
        for (at, a) in homes.iter().enumerate() {
            for b in &homes[at + 1..] {
                let apart = (a[0] - b[0]).pow(2) + (a[2] - b[2]).pow(2);
                assert!(apart >= 36, "{a:?} {b:?}");
            }
        }
        // No undead point within 10 of a highlands one across their border.
        let border = points_in([448, -128], [576, 128], 5);
        let zone = |r: &Resident| Flood::zone(r.home[0]);
        assert!(border.iter().any(|(r, _)| zone(r) == Some(2)));
        for (a, _) in border.iter().filter(|(r, _)| zone(r) == Some(1)) {
            for (b, _) in border.iter().filter(|(r, _)| zone(r) == Some(2)) {
                let apart = (a.home[0] - b.home[0]).pow(2) + (a.home[2] - b.home[2]).pow(2);
                assert!(apart >= 100, "{a:?} {b:?}");
            }
        }
    }

    /// D11 test 2: a woken flood_undead_01 point with no creature within 20 births at 0.36 ± 0.05
    /// over 2,000 wakes, within 5.83 of it, stamped the day + 1 whether born or not; with a creature
    /// within 20, none births; a stamped point wakes again only the next day.
    #[test]
    fn a_woken_point_births_by_its_chance_unless_a_creature_stands_near() {
        let data = Data::builtin();
        let mut spawner = Spawner::default();
        let mut slots = Vec::new();
        for x in (-496..496).step_by(16) {
            for z in (0..512).step_by(16) {
                spawner.lay_column([x, z], &Flood, &laying(9, FAR, 6));
                let column = &spawner.columns[&[x, z]];
                slots.extend((0..column.len()).map(|index| ([x, z], index)));
            }
        }
        assert!(slots.len() >= 2000, "{}", slots.len());
        let (day, mut born) = (3, 0);
        for &slot in &slots[..2000] {
            let waking = Waking {
                seed: 9,
                day,
                creatures: &[],
                ground: &Flood,
                layers: data.spawn_layers(),
            };
            let home = spawner.columns[&slot.0][slot.1].0.home;
            match spawner.wake(slot, &waking) {
                Some(spot) => {
                    born += 1;
                    let apart = (spot[0] - home[0]).pow(2) + (spot[2] - home[2]).pow(2);
                    assert!(
                        apart <= 34 && (spot[1] - home[1]).abs() <= 5,
                        "{home:?} {spot:?}"
                    );
                }
                None => {
                    assert_eq!(spawner.columns[&slot.0][slot.1].1, State::Point(day + 1));
                    assert!(
                        !State::Point(day + 1).wakes(day) && State::Point(day + 1).wakes(day + 1)
                    );
                }
            }
        }
        let share = f64::from(born) / 2000.0;
        assert!((share - 0.36).abs() < 0.05, "{share}");
        // A creature 19 blocks off: a stamp and no birth, on any day.
        for &slot in &slots[2000..] {
            let home = spawner.columns[&slot.0][slot.1].0.home.map(|v| v as f32);
            let near = [[home[0] + 19.0, home[1], home[2] + 0.5]];
            let waking = Waking {
                seed: 9,
                day,
                creatures: &near,
                ground: &Flood,
                layers: data.spawn_layers(),
            };
            assert_eq!(spawner.wake(slot, &waking), None);
            assert_eq!(spawner.columns[&slot.0][slot.1].1, State::Point(day + 1));
        }
    }

    /// D11 test 4: the isles' named points stand 13 or more apart on its land, are kept beside the
    /// residents and are none of them: no mob of the roster, never woken, never sent.
    #[test]
    fn the_isles_named_points_stand_apart_and_never_birth() {
        let data = Data::builtin();
        let mut spawner = Spawner::default();
        let mut named = Vec::new();
        for x in (1024..2048).step_by(16) {
            for z in (-512..512).step_by(16) {
                spawner.lay_column([x, z], &Flood, &laying(4, FAR, 6));
                named.extend(spawner.props.get(&[x, z]).into_iter().flatten().cloned());
            }
        }
        // About 0.23 a 256 land columns.
        let land = (1024..2048).flat_map(|x| (-512..512).filter(move |&z| !Flood::wet(x, z)));
        let want = land.count() as f32 / 256.0 * 0.23;
        assert!(
            (named.len() as f32 / want - 1.0).abs() < 0.2,
            "{} {want}",
            named.len()
        );
        for (at, a) in named.iter().enumerate() {
            assert!(
                a.name.starts_with("E_pirate_rock_structure_0") && data.find(&a.name).is_none()
            );
            assert!(!Flood::wet(a.at[0], a.at[2]) && a.at[1] == 101, "{a:?}");
            for b in &named[at + 1..] {
                let apart = (a.at[0] - b.at[0]).pow(2) + (a.at[2] - b.at[2]).pow(2);
                assert!(apart >= 169, "{a:?} {b:?}");
            }
        }
        // The residents are the land's and the sea floor's mobs alone.
        let residents = spawner.columns.values().flatten();
        let homes: Vec<[i32; 3]> = residents.map(|(resident, _)| resident.home).collect();
        assert!(!homes.is_empty() && named.iter().all(|prop| !homes.contains(&prop.at)));
    }

    /// D11 test 5 and U12's drops: a moray's kill gives 2 Crystallized Aquatic Mana, a mushroom
    /// man's always 2 mushroom parts, the diatryma 2 to 8 air mana and the beeniebot 7 wild mana.
    #[test]
    fn the_mana_mobs_and_the_mushroom_men_drop_theirs() {
        use crate::loot_tags::{LootTags, RollAt};
        let content = crate::WorldContent::new(
            crate::BlockCatalog::from_keys([crate::BlockKey::path("placeable/block/zq_stone")])
                .unwrap(),
            crate::ClassCatalog::from_classes(&[libretrv_content::tables::ClassInfo {
                id: "zq".into(),
                display_key: None,
                display_name: None,
                is_variant: false,
            }])
            .unwrap(),
        );
        let drop = |tag: &str, seed| {
            let drawn =
                LootTags::builtin().roll(&[tag.to_owned()], RollAt::new(0, 6), seed, &content);
            drawn
                .items
                .iter()
                .map(|stack| (stack.prefab.clone(), stack.count))
                .collect::<Vec<_>>()
        };
        let mana = "item/currency/mysticism/";
        for seed in 0..50 {
            assert_eq!(
                drop("moray_mana_water_trophy", seed),
                [(format!("{mana}trovian_mana_water"), 2)]
            );
            assert_eq!(
                drop("mushroomman", seed),
                [("item/crafting/mushroomparts".into(), 2)]
            );
            assert_eq!(
                drop("beeniebot_mana_trophy", seed),
                [(format!("{mana}wild_trovian_mana"), 7)]
            );
            let air = drop("diatryma_mana_air_trophy", seed);
            assert!(air.len() == 1 && (2..=8).contains(&air[0].1), "{air:?}");
        }
    }

    #[test]
    fn a_world_boss_is_born_larger_and_tagged_affixes_from_its_level() {
        let table = Data::builtin().spawn_layers();
        let plain = table.birth(Rank::Plain, false, 9);
        assert_eq!(
            (plain.role, plain.scale, plain.tags.len()),
            (MobRole::Normal, 1.0, 0)
        );
        let prefab_boss = table.birth(Rank::Plain, true, 0);
        assert_eq!(
            (prefab_boss.role, prefab_boss.scale),
            (MobRole::WorldBoss, 1.5)
        );
        assert!(!prefab_boss.tags.contains(&"affixes"));
        // Its mods' 1.5 comes with them (crate::mobs::affixes).
        let promoted = table.birth(Rank::WorldBoss, false, 4);
        assert_eq!((promoted.role, promoted.scale), (MobRole::WorldBoss, 1.5));
        assert_eq!(promoted.tags[..3], ["affixes", "elite", "worldboss"]);
        let elite = table.birth(Rank::QuestElite, false, 5);
        assert_eq!((elite.role, elite.scale), (MobRole::MiniBoss, 1.0));
        assert_eq!(elite.tags, ["affixes", "killquest", "quest"]);
        let counts = [0, 1, 2, 9, 11, 12, 15].map(|level| table.affix_count(level));
        assert_eq!((counts, table.affix_scale()), ([0, 0, 1, 2, 2, 3, 3], 1.5));
        assert_eq!(
            table.birth(Rank::InvasionElite, false, 4).role,
            MobRole::Elite
        );
    }

    /// A Cursed Skylands world of level 8 and `seed`, its lots stood.
    fn skylands(seed: u32) -> crate::AdventureGround {
        use crate::worlds::adventure2::WorldKey;
        use crate::worlds::{TierWorld, ZoneLevel};
        let key = WorldKey::of("skylands").unwrap();
        let world = TierWorld::adventure2(key, ZoneLevel::new(8).unwrap(), seed);
        let blank = crate::columns::ShellTemplate::blank();
        let ground = crate::AdventureGround::new(world, blank).unwrap();
        ground.with_lots(Data::builtin())
    }

    /// The map columns within `reach` of the site of the first hex of zone `zone` (its index)
    /// within 6 of the origin.
    fn zone_columns(ground: &crate::AdventureGround, zone: usize, reach: i32) -> Vec<[i32; 2]> {
        use crate::zones::Hex;
        let layout = ground.layout();
        let hex = (-6..=6)
            .flat_map(|q| (-6..=6).map(move |r| Hex::new(q, r)))
            .find(|&hex| layout.zone_of(hex) == Some(zone))
            .unwrap();
        let [x, z] = layout.site(hex).map(|v| v.floor() as i32);
        let edge = |v: i32| (v - reach).div_euclid(16)..=(v + reach).div_euclid(16);
        (edge(x).flat_map(|cx| edge(z).map(move |cz| [cx * 16, cz * 16]))).collect()
    }

    /// U10 test 1 (G36): in a zone-7 chunk of the Skylands (`islands_highlands_01`), its
    /// points draw the highland roster within the §3 bands of its births (OBSERVED
    /// notes/sky/mobs-bosses.md §3: spider 38, mushroom 28, fae 14 of 80; ± 0.08) and 2.5 % ± 1
    /// of them are world bosses (the worldnpctags share), none a quest elite, over 2,000 or more.
    #[test]
    fn a_skylands_highland_chunk_draws_its_roster_and_a_world_boss_in_forty() {
        let ground = skylands(676_893_758);
        let recipe = ground.recipe();
        let zone = (recipe.zones.iter())
            .position(|zone| zone.biome == Biome::IslandsHighlands)
            .unwrap();
        let bounds = libretrv_store::Aabb::from_corners([-8_192, 0, -8_192], [8_192, 255, 8_192]);
        let open = OpenGround {
            ground: &ground,
            bounds: &bounds,
        };
        let data = Data::builtin();
        let roster = ["spider", "mushroom", "fae"].map(|name| data.find(name).unwrap());
        let columns = zone_columns(&ground, zone, 40);
        let (mut drawn, mut bosses, mut elites) = ([0usize; 3], 0, 0);
        for seed in 0.. {
            let laying = Laying {
                npc_tags: recipe.lists_npc_tags(),
                quest_elites: recipe.promotes_quest_elites(),
                world_boss: recipe.world_boss_share(),
                invasion: recipe.lists_invasion(),
                ..laying(seed, FAR, 8)
            };
            let mut memo = PointMemo::default();
            for &origin in &columns {
                for resident in populate_with(origin, &open, &laying, &mut memo) {
                    let [x, _, z] = resident.home;
                    let Some(at) = roster.iter().position(|&kind| kind == resident.kind) else {
                        continue;
                    };
                    if ground.zone_at(x, z) == Some(zone) {
                        drawn[at] += 1;
                        bosses += usize::from(resident.rank == Rank::WorldBoss);
                        elites += usize::from(resident.rank == Rank::QuestElite);
                    }
                }
            }
            if drawn.iter().sum::<usize>() >= 2_000 {
                break;
            }
        }
        let total = drawn.iter().sum::<usize>() as f64;
        let shares = drawn.map(|n| n as f64 / total);
        eprintln!("{drawn:?} {shares:?}: {bosses} world bosses, {elites} elites");
        for (share, births) in shares.into_iter().zip([38.0, 28.0, 14.0]) {
            assert!((share - births / 80.0).abs() <= 0.08, "{shares:?}");
        }
        assert!(
            ((0.015..=0.035).contains(&(bosses as f64 / total))),
            "{bosses}"
        );
        assert_eq!(elites, 0);
    }

    /// U10 test 2 (G36): in generated Skylands start hexes, the mana points of
    /// `islands_aircurrents` stand at 2.49 ± 0.6 per 10,000 land columns (OBSERVED gap-1-7 §9:
    /// 292 on 1,172,732), diatryma_mana_air : beeniebot_mana 229 : 63 ± 10 %, each on its
    /// column's top + 1, over a plant + 2 (no tree or plant stands there until the decor stage,
    /// G37).
    #[test]
    fn the_skylands_mana_points_stand_at_their_rate_on_the_top_plus_one() {
        let data = Data::builtin();
        let mana = ["diatryma_mana_air", "beeniebot_mana"].map(|name| data.find(name).unwrap());
        let bounds = libretrv_store::Aabb::from_corners([-8_192, 0, -8_192], [8_192, 255, 8_192]);
        let (mut land, mut drawn, mut standing, mut tops) =
            (0usize, [0usize; 2], 0, BTreeMap::new());
        for seed in [676_893_758] {
            let ground = skylands(seed);
            let open = OpenGround {
                ground: &ground,
                bounds: &bounds,
            };
            let recipe = ground.recipe();
            let laying = Laying {
                world_boss: recipe.world_boss_share(),
                invasion: recipe.lists_invasion(),
                ..laying(u64::from(seed), FAR, 8)
            };
            let starts = (ground.recipe().zones.iter().enumerate())
                .filter(|(_, zone)| zone.role == crate::worlds::ZoneRole::Start);
            for (zone, _) in starts {
                let mut memo = PointMemo::default();
                for origin in zone_columns(&ground, zone, 160) {
                    for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
                        let (x, z) = (origin[0] + x, origin[1] + z);
                        let top = ground.top_solid(x, z);
                        let wet = crate::block_kinds::liquid(ground.cell(x, top + 1, z).kind);
                        land += usize::from(ground.zone_at(x, z) == Some(zone) && top >= 0 && !wet);
                    }
                    for resident in populate_with(origin, &open, &laying, &mut memo) {
                        let [x, y, z] = resident.home;
                        let Some(at) = mana.iter().position(|&kind| kind == resident.kind) else {
                            continue;
                        };
                        if ground.zone_at(x, z) != Some(zone) {
                            continue;
                        }
                        drawn[at] += 1;
                        standing += usize::from(resident.point.is_none());
                        let solid = ground.top_solid(x, z);
                        let plant = ground.solid(x, solid + 1, z);
                        assert_eq!(y, solid + 1 + i32::from(plant), "{x} {z}");
                        let kind = ground.cell(x, y - 1, z).kind;
                        *tops.entry(if plant { 0 } else { kind }).or_insert(0usize) += 1;
                    }
                }
            }
        }
        let points = drawn.iter().sum::<usize>();
        let rate = points as f64 * 10_000.0 / land as f64;
        eprintln!(
            "{drawn:?} ({standing} standing) on {land} land columns: {rate:.2}; tops {tops:?}"
        );
        assert!((2.49 - 0.6..=2.49 + 0.6).contains(&rate), "{rate}");
        let share = drawn[0] as f64 / points as f64;
        assert!(
            (share - 229.0 / 292.0).abs() <= 0.1 * 229.0 / 292.0,
            "{share}"
        );
    }
}
