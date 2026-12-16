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

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::adventure::{LiquidKind, chosen};
use crate::columns::COLUMN_EDGE;
use crate::data::{Data, DataError, MobDraw, MobId};
use crate::events::EntityId;
use crate::mobs::{MobRole, MobSeed};
use crate::worlds::{Biome, Realm, Recipe, ZoneRecipe};

/// The tag that makes a prefab's mob a world boss wherever it is born (FACT: the dragoni, the giant
/// terracotta, the t-rex and the candy egg keeper carry it, 0xD4).
pub const WORLD_BOSS_TAG: &str = "worldboss";

/// Where the table's layers lie among a zone's generation layers.
const GEN: &str = "biome/gen/";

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
}

/// One spawn layer: its points' density, where they stand and their mobs.
#[derive(Debug, Clone, PartialEq)]
struct Layer {
    density: f32,
    place: Place,
    band: [i32; 2],
    mobs: MobDraw,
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

/// From which level world bosses and quest elites are affixed (data/spawn_layers.yaml's
/// `affixes`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Affixes {
    from: u8,
    scale: f32,
    tags: Vec<String>,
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
                    let alone = row.density.is_none() && row.mobs.is_empty() && row.band.is_none();
                    base.filter(|_| alone).ok_or_else(|| {
                        fault(format!(
                            "{key}: same_as names no row of its own, or keys beside it"
                        ))
                    })?
                }
            };
            let missing = || fault(format!("{key}: density is missing"));
            let band = row.band.unwrap_or(ANY_HEIGHT);
            if band[0] >= band[1] {
                return Err(fault(format!("{key}: its band is empty")));
            }
            let mobs = MobDraw::from_weights(FILE, &key, &row.mobs, find)?;
            if mobs.is_empty() {
                return Err(fault(format!("{key}: no mob")));
            }
            let layer = Layer {
                density: density(&key, row.density.ok_or_else(missing)?)?,
                place: row.place,
                band,
                mobs,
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
        let layers = self.layers.values().flat_map(|layer| layer.mobs.mobs());
        layers.chain([self.invasion.packs.mob, self.invasion.elites.mob])
    }

    /// How near the world's spawn no point stands, in blocks (but a mob that searches farther).
    #[must_use]
    pub fn arrival_clear(&self) -> f32 {
        self.points.arrival_clear
    }

    /// Whether `layer`, a zone's generation layer, is a spawn layer of the table.
    #[must_use]
    pub fn has(&self, layer: &str) -> bool {
        self.row(layer).is_some()
    }

    /// Where `layer`'s points stand, and their band of heights, if it is a row of the table.
    #[must_use]
    pub fn stand(&self, layer: &str) -> Option<(Place, [i32; 2])> {
        self.row(layer).map(|row| (row.place, row.band))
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
        let (scale, mut tags) = if level >= self.affixes.from {
            (self.affixes.scale, strs(&self.affixes.tags))
        } else {
            (1.0, Vec::new())
        };
        tags.extend(strs(&row.tags));
        let (role, scale) = (row.role, row.scale * scale);
        Birth { role, scale, tags }
    }

    /// `seed`, a lair's boss or a dungeon's lesser boss at zone level `level`, affixed from the
    /// affixes' level as a world boss is: drawn their `scale` times larger and tagged their tags
    /// first (OBSERVED: lair and mini bosses at 4 to 13 drawn 1.5 times their prefab, aw; INFERRED
    /// their `affixes` tag, which the capture masks; WIKI a boss has one modification).
    #[must_use]
    pub fn boss_affixed(&self, seed: MobSeed, level: u8) -> MobSeed {
        if level < self.affixes.from {
            return seed;
        }
        let mut seed = seed.drawn(self.affixes.scale);
        let fresh = self
            .affixes
            .tags
            .iter()
            .filter(|tag| !seed.tags.contains(tag));
        let tags: Vec<String> = fresh.cloned().collect();
        seed.tags.splice(0..0, tags);
        seed
    }

    /// The rank a layer's ordinary birth at zone level `level` takes for a draw of `unit` (0 to
    /// below 1): a world boss, a quest elite or none, each by its share.
    fn promote(&self, level: u8, unit: f32) -> Rank {
        let boss = self.world_boss.share(level);
        if unit < boss {
            Rank::WorldBoss
        } else if unit < boss + self.quest_elite.share(level) {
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
    column.residents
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
        for &name in layers {
            let Some(layer) = table.row(name) else {
                continue;
            };
            for _ in 0..self.draws.count(layer.density) {
                let Some(kind) = layer.mobs.pick(f64::from(self.draws.unit())) else {
                    continue;
                };
                let unit = self.draws.unit();
                let rank = if laying.npc_tags {
                    table.promote(laying.level, unit)
                } else {
                    Rank::Plain
                };
                let lists =
                    |spawns: Spawns<'_>| matches!(spawns, Spawns::Layers(l) if l.contains(&name));
                self.lay(kind, rank, (layer.place, layer.band), &lists);
            }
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
        let holds = |spawns: Spawns<'_>| match spawns {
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
        fits: &dyn Fn(Spawns<'_>) -> bool,
    ) -> Option<[i32; 3]> {
        let points = self.laying.data.spawn_layers().points;
        (self.laying.search)(kind)?;
        let inset = (points.gap + 1) / 2;
        let span = COLUMN_EDGE - 2 * inset;
        for _ in 0..points.tries {
            let x = self.origin[0] + inset + self.draws.below(span);
            let z = self.origin[1] + inset + self.draws.below(span);
            if !fits(self.ground.spawns(x, z)) {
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
}

impl Spawner {
    /// A world's spawner, with the residents killed before (by their homes).
    pub(crate) fn with_buried(buried: impl IntoIterator<Item = [i32; 3]>) -> Self {
        Self {
            buried: buried.into_iter().collect(),
            ..Self::default()
        }
    }

    /// The column at `origin` populated with `residents`, those killed before dead.
    pub(crate) fn settle_column(&mut self, origin: [i32; 2], residents: Vec<Resident>) {
        let column = residents
            .into_iter()
            .map(|resident| {
                let state = if self.buried.contains(&resident.home) {
                    State::Dead
                } else {
                    State::Asleep
                };
                (resident, state)
            })
            .collect();
        self.columns.insert(origin, column);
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
        let expected = |layer: &Layer| layer.density * (columns / 2) as f32;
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

    #[test]
    fn a_world_boss_is_born_larger_and_tagged_and_affixed_from_its_level() {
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
        let promoted = table.birth(Rank::WorldBoss, false, 4);
        assert_eq!((promoted.role, promoted.scale), (MobRole::WorldBoss, 2.25));
        assert_eq!(promoted.tags[..3], ["affixes", "elite", "worldboss"]);
        let elite = table.birth(Rank::QuestElite, false, 5);
        assert_eq!((elite.role, elite.scale), (MobRole::MiniBoss, 1.5));
        assert_eq!(elite.tags, ["affixes", "killquest", "quest"]);
        assert_eq!(
            table.birth(Rank::InvasionElite, false, 4).role,
            MobRole::Elite
        );
    }
}
