//! The official adventure worlds, data/adventure_worlds.yaml (docs/worldgen.md section 6): the grid
//! every world of a tier shares, the zone templates by their keys and each zone level's zone list
//! in the client's order, as the official worlds' `WORLD_DATA` holds them (OBSERVED), which the
//! newest recipe copies ([`super::Recipe::of`]). The lists and templates are the base, every event
//! off; a live event (config `world.live_events`) swaps its layers in ([`super::Recipe::with_events`]).
//!
//! A template's ground is a trvd [`Biome`]: its path's family's ([`Biome::of_official_path`]), else
//! the data's for its path: the sea's for the Sea of Regret. Where the official ground of a path
//! differs from its family's, the path has a row of its own ([`super::BiomeGen::of_path`]).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

use super::{Biome, ZoneLevel, ZoneLook, official_biome_word};
use crate::data::{DataError, KitData, ListUse};
use crate::zones::{Placement, ZoneRule};

const ADVENTURE_WORLDS_YAML: &str = include_str!("../../../../data/adventure_worlds.yaml");

/// The tag of a starting zone (OBSERVED, f17 of every official starting zone).
pub const STARTING_TAG: &str = "startingzone";

/// Where a layer or dungeon list name without a slash lies (OBSERVED, the official zones' f8 and
/// f9 paths).
const GEN: &str = "biome/gen/";

/// The grid every official adventure world shares (scenario f3, f5, f7, f12) and where players
/// arrive.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grid {
    /// The hex size in blocks, x and z.
    pub hex_size: [f32; 2],
    /// The jitter factor of the cells' sites.
    pub jitter_factor: f32,
    /// The scale of the weighted zones' noise.
    pub noise_scale: [f32; 2],
    /// Whether ring zones share a ring by a random draw.
    pub ring_random: bool,
    /// The ring whose starting hexes players arrive on.
    pub arrival_ring: i32,
}

/// A zone as an official world's `WORLD_DATA` holds it beyond its placement: a template of
/// data/adventure_worlds.yaml, or one of the Sky Realm's zones ([`super::SKY_ZONES`]).
#[derive(Debug, Clone, PartialEq)]
pub struct OfficialZone {
    /// Its key (f24), `adventure/<template>`.
    pub key: String,
    /// Its biome path (f1), which the client only prints.
    pub path: String,
    /// trvd's biome whose ground, mobs and growth it takes (module docs).
    pub biome: Biome,
    /// What the client shows of it (f0, f5, f6, f11, f13, f15, f18).
    pub look: ZoneLook,
    /// Whether the map labels and marks it (f14).
    pub on_map: bool,
    /// Its `biome/gen/...` dungeon list (f8), or empty.
    pub dungeon_list: String,
    /// Its loot tables (f10).
    pub loot: Vec<String>,
    /// Its tags (f17).
    pub tags: Vec<String>,
    /// Its generation layers (f9), every event off.
    pub layers: Vec<String>,
    /// f22, UNKNOWN (the client's default is 2).
    pub f22: i32,
    /// f26, UNKNOWN (the client's default is 0.0; 1.0 on the starting zones but Novice's).
    pub f26: f32,
    /// Whether the map draws its dungeons with a marker per level (f29).
    pub two_levels: bool,
    /// Its invaders (f27), or none.
    pub invaders: Vec<Invader>,
    /// What every player in it wears (f28), or nothing ([`crate::zone_effects`]).
    pub player_effects: Vec<PlayerEffects>,
    /// Its sub-biomes (f20), or none (OBSERVED: the Everdark's `shadow_01` zone's one).
    pub sub_biomes: Vec<String>,
    /// f21, UNKNOWN (OBSERVED 2 beside the Everdark's sub-biome, else 0).
    pub f21: i32,
}

/// One of a zone's invaders, f27's `InvaderData`: the mob and its tags (OBSERVED, the Uplands'
/// `npc/giantlands/giant_radiant_admiral` tagged `nokillcredit`; what the client does with it is
/// UNKNOWN).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invader {
    /// f0, its prefab.
    pub npc: String,
    /// f1.
    #[serde(default)]
    pub tags: Vec<String>,
}

/// One of a zone's f28 objects of the class `playereffects` (FACT, a scheduled event class of the
/// exe): the effects every player in the zone wears ([`crate::zone_effects`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerEffects {
    /// f0, effect paths.
    pub effects: Vec<String>,
    /// f1, UNKNOWN (OBSERVED false in the Uplands and the tutorial, true for the hubs' welcome-back
    /// effect).
    #[serde(default)]
    pub f1: bool,
}

impl OfficialZone {
    /// Whether it is a starting zone ([`STARTING_TAG`]).
    #[must_use]
    pub fn is_start(&self) -> bool {
        self.tags.iter().any(|tag| tag == STARTING_TAG)
    }

    /// What stands for its dungeon list (data/kits.yaml `spawn_shrines.lists`); `None` when it
    /// names none. Every list a recipe names has its row (`listed`).
    #[must_use]
    pub fn stands(&self) -> Option<&'static ListUse> {
        KitData::builtin().spawn_shrines.list(&self.dungeon_list)
    }

    /// The word of its pads where its list stands a starting zone's spawn pad (`highlands`,
    /// `death`, `adventure_start_tutorial`) or a biome zone's points of interest
    /// (`peaceful_tutorial_sebastian`).
    #[must_use]
    pub fn outpost(&self) -> Option<&'static str> {
        match self.stands()? {
            ListUse::Spawn(word) | ListUse::Targets(word) => Some(word),
            ListUse::Outposts { .. } | ListUse::Lairs | ListUse::Nothing => None,
        }
    }
}

/// Whether the dungeon list `list` (a zone's f8) is empty, or has its row in `own`, an adventure2
/// file's `lists` (by its path under `biome/gen/`), or in data/kits.yaml `spawn_shrines.lists`,
/// which say what stands for it.
///
/// # Errors
///
/// Why not, for a list the data lacks: a recipe naming it does not load.
pub(crate) fn listed(
    own: Option<&BTreeMap<String, serde_norway::Value>>,
    list: &str,
) -> Result<(), String> {
    if let Some(Err(why)) = own.and_then(|own| KitList::of_file(own, list)) {
        return Err(why);
    }
    let under = list.strip_prefix(GEN).unwrap_or(list);
    let known = list.is_empty()
        || own.is_some_and(|own| own.contains_key(under))
        || KitData::builtin().spawn_shrines.list(list).is_some();
    let file = if own.is_some() {
        "its file's lists nor "
    } else {
        ""
    };
    if known {
        Ok(())
    } else {
        Err(format!(
            "the dungeon list {list} is not in {file}data/kits.yaml spawn_shrines.lists"
        ))
    }
}

/// What stands for a dungeon list (zone f8) or lair layer (f9) of an adventure2 world beyond
/// data/kits.yaml's `spawn_shrines.lists` rows: its file's own row (`lists`), else the kits' pools
/// both gem worlds share (`large_pools`, `layer_pools`; notes/gems/build.md C10). List entries are
/// full kit names: a world.dungeons kit's (`mansion`), an archive path (`lair/fae/door`).
#[derive(Debug, Clone, PartialEq)]
pub enum KitList {
    /// As a row of data/kits.yaml's `spawn_shrines.lists` says (a starting zone's spawn pad).
    Use(ListUse),
    /// The Larges of the Large rule, each kit with its weight.
    Large(Vec<(String, f64)>),
    /// One lair in each hex of the zone: the kit's piece named `piece` (its blueprint's name ends
    /// so) alone, buried in its ground (the Drowned World's dragon lairs).
    Lair {
        /// The kit.
        kit: String,
        /// The end of its piece's name.
        piece: String,
    },
    /// The lairs of a lair layer, each kit with its weight.
    Lairs(Vec<(String, f64)>),
    /// Outposts on the sea: the pad of data/kits.yaml's `spawn_shrines.pads` of this word.
    Outposts(String),
    /// Trader ships on the sea, each kit with its weight: an archive kit's name, or a lone
    /// blueprint's path among data/kits.yaml's `spawn_shrines.pads`
    /// ([`crate::adventure::dungeons::gem::ShipRules`]).
    Ships(Vec<(String, f64)>),
    /// Nothing stands for it here (the row's `none` says why).
    Nothing,
}

/// A row of an adventure2 file's `lists`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileList {
    #[serde(default)]
    spawn: Option<String>,
    #[serde(default)]
    large: Option<BTreeMap<String, f64>>,
    #[serde(default)]
    lair: Option<String>,
    #[serde(default)]
    piece: Option<String>,
    #[serde(default)]
    lairs: Option<BTreeMap<String, f64>>,
    #[serde(default)]
    outposts: Option<String>,
    #[serde(default)]
    ships: Option<BTreeMap<String, f64>>,
    #[serde(default)]
    none: Option<String>,
    #[serde(rename = "src")]
    _src: String,
}

impl KitList {
    /// The row of `list` (a zone's f8 or f9 path, `biome/gen/` and all) in `own`, an adventure2
    /// file's `lists`; `None` where it has none.
    ///
    /// # Errors
    ///
    /// Why the row does not read: not `none` alone nor one of `spawn`, `large`, `lair` with its
    /// `piece`, `lairs`, `outposts`, `ships` or `none`, or a pool empty or weighing a kit at 0 or
    /// less.
    pub fn of_file(
        own: &BTreeMap<String, serde_norway::Value>,
        list: &str,
    ) -> Option<Result<Self, String>> {
        let row = own.get(list.strip_prefix(GEN).unwrap_or(list))?;
        let read = |row: &serde_norway::Value| -> Result<Self, String> {
            if row.as_str() == Some("none") {
                return Ok(Self::Nothing);
            }
            let row: FileList = serde_norway::from_value(row.clone()).map_err(|e| e.to_string())?;
            let pool = |kits: BTreeMap<String, f64>| {
                let weighed = |w: &f64| w.is_finite() && *w > 0.0;
                if kits.is_empty() || !kits.values().all(weighed) {
                    return Err(format!("{list}: an empty pool or a weight not above 0"));
                }
                Ok(kits.into_iter().collect())
            };
            match (
                row.spawn,
                row.large,
                (row.lair, row.piece),
                row.lairs,
                row.outposts,
                row.ships,
                row.none,
            ) {
                (Some(word), None, (None, None), None, None, None, None) => {
                    Ok(Self::Use(ListUse::Spawn(word)))
                }
                (None, Some(kits), (None, None), None, None, None, None) => {
                    pool(kits).map(Self::Large)
                }
                (None, None, (Some(kit), Some(piece)), None, None, None, None) => {
                    Ok(Self::Lair { kit, piece })
                }
                (None, None, (None, None), Some(kits), None, None, None) => {
                    pool(kits).map(Self::Lairs)
                }
                (None, None, (None, None), None, Some(word), None, None) => {
                    Ok(Self::Outposts(word))
                }
                (None, None, (None, None), None, None, Some(kits), None) => {
                    pool(kits).map(Self::Ships)
                }
                (None, None, (None, None), None, None, None, Some(_)) => Ok(Self::Nothing),
                _ => Err(format!(
                    "{list}: one of spawn, large, lair and piece, lairs, outposts, ships or none"
                )),
            }
        };
        Some(read(row))
    }

    /// What stands for `list` in a world of `own`'s file (`None` a world of no file): its file's
    /// row where it reads, else the shared pools' (a `large_pools` row a [`KitList::Large`], a
    /// `layer_pools` row a [`KitList::Lairs`]), else data/kits.yaml's `spawn_shrines.lists` row.
    #[must_use]
    pub fn of(own: Option<&BTreeMap<String, serde_norway::Value>>, list: &str) -> Option<Self> {
        if let Some(Ok(row)) = own.and_then(|own| Self::of_file(own, list)) {
            return Some(row);
        }
        let kits = KitData::builtin();
        let under = list.strip_prefix(GEN).unwrap_or(list);
        let pool = |kits: &BTreeMap<String, f64>| {
            (kits.iter())
                .map(|(kit, &weight)| (kit.clone(), weight))
                .collect()
        };
        let shared = own.and(
            (kits
                .large_pools
                .get(under)
                .map(|kits| Self::Large(pool(kits))))
            .or_else(|| (kits.layer_pools.get(under)).map(|kits| Self::Lairs(pool(kits)))),
        );
        shared.or_else(|| kits.spawn_shrines.list(list).cloned().map(Self::Use))
    }
}

/// What a live event changes in the zones (data/adventure_worlds.yaml `events`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    /// The keys (f24) of the zones it changes; every zone when empty.
    #[serde(default)]
    pub zones: Vec<String>,
    /// What it appends to those zones' keys, or nothing.
    #[serde(default)]
    pub key: String,
    /// The layers it replaces in them, each by another or by none.
    pub swap: BTreeMap<String, Option<String>>,
}

/// One zone of a zone level's list: its template, by index, and its placement.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Listed {
    template: usize,
    rule: ZoneRule,
}

/// data/adventure_worlds.yaml, read and checked ([`AdventureWorlds::builtin`]).
#[derive(Debug)]
pub struct AdventureWorlds {
    /// The grid.
    pub grid: Grid,
    templates: Vec<OfficialZone>,
    /// Each zone level's list, by level.
    lists: Vec<Vec<Listed>>,
    /// The tutorial world's list ([`AdventureWorlds::tutorial_zones`]).
    tutorial: Vec<Listed>,
    /// The live events, by name.
    pub events: BTreeMap<String, Event>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    grid: Grid,
    biomes: BTreeMap<String, Biome>,
    templates: BTreeMap<String, Template>,
    events: BTreeMap<String, Event>,
    tiers: BTreeMap<u8, Tier>,
    tutorial: Vec<(String, Mode, i32, i32)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Template {
    path: String,
    look: ZoneLook,
    #[serde(default = "shown")]
    on_map: bool,
    #[serde(default)]
    dungeons: String,
    #[serde(default)]
    loot: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default = "client_f22")]
    f22: i32,
    #[serde(default)]
    f26: f32,
    #[serde(default)]
    two_levels: bool,
    #[serde(default)]
    layers: Vec<String>,
    #[serde(default)]
    invaders: Vec<Invader>,
    #[serde(default)]
    player_effects: Vec<PlayerEffects>,
}

fn shown() -> bool {
    true
}

fn client_f22() -> i32 {
    2
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Tier {
    List(Vec<(String, Mode, i32, i32)>),
    Same { same_as: u8 },
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Ring,
    Fixed,
    Weighted,
}

impl Mode {
    fn placement(self) -> Placement {
        match self {
            Self::Ring => Placement::Ring,
            Self::Fixed => Placement::Fixed,
            Self::Weighted => Placement::Weighted,
        }
    }
}

/// A layer or dungeon list's whole path: a name without a slash lies under [`GEN`].
fn whole(name: &str) -> String {
    if name.is_empty() || name.contains('/') {
        name.to_owned()
    } else {
        format!("{GEN}{name}")
    }
}

/// A template's key (f24).
fn zone_key(template: &str) -> String {
    format!("adventure/{template}")
}

impl AdventureWorlds {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the data's test reads it.
    #[must_use]
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<AdventureWorlds> = LazyLock::new(|| {
            AdventureWorlds::parse(ADVENTURE_WORLDS_YAML).expect("built-in adventure worlds data")
        });
        &BUILTIN
    }

    /// Every effect a template's player effects name ([`crate::zone_effects`]), once each.
    #[must_use]
    pub fn player_effects(&self) -> Vec<String> {
        let mut paths: Vec<String> = (self.templates.iter())
            .flat_map(|template| &template.player_effects)
            .flat_map(|worn| worn.effects.iter().cloned())
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }

    /// The data of the file's text.
    ///
    /// # Errors
    ///
    /// A [`DataError`] for a text that does not parse, a template whose path gives no biome, a
    /// zone level without a list or whose list names a template the file lacks, or an event that
    /// names a zone or a layer no template holds.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        let refuse = |why: String| DataError(format!("adventure_worlds.yaml: {why}"));
        let file: File = serde_norway::from_str(text).map_err(|e| refuse(e.to_string()))?;
        let mut index = BTreeMap::new();
        let mut templates = Vec::new();
        for (name, template) in file.templates {
            let last = template.path.rsplit('/').next().unwrap_or_default();
            let word = official_biome_word(&template.path).unwrap_or(last);
            let biome = Biome::of_official_path(&template.path)
                .or_else(|| file.biomes.get(word).copied())
                .ok_or_else(|| {
                    refuse(format!("templates.{name}: {} is no biome", template.path))
                })?;
            let dungeon_list = whole(&template.dungeons);
            listed(None, &dungeon_list)
                .map_err(|why| refuse(format!("templates.{name}: {why}")))?;
            index.insert(name.clone(), templates.len());
            templates.push(OfficialZone {
                key: zone_key(&name),
                path: template.path,
                biome,
                look: template.look,
                on_map: template.on_map,
                dungeon_list,
                loot: template.loot,
                tags: template.tags,
                layers: template.layers.iter().map(|layer| whole(layer)).collect(),
                f22: template.f22,
                f26: template.f26,
                two_levels: template.two_levels,
                invaders: template.invaders,
                player_effects: template.player_effects,
                sub_biomes: Vec::new(),
                f21: 0,
            });
        }
        let listed = |at: &str, rows: &[(String, Mode, i32, i32)]| {
            let listed = rows.iter().map(|(name, mode, a, b)| {
                let template = *index
                    .get(name)
                    .ok_or_else(|| refuse(format!("{at}: {name} is no template")))?;
                let rule = ZoneRule::new(mode.placement(), *a, *b);
                Ok(Listed { template, rule })
            });
            listed.collect::<Result<Vec<_>, DataError>>()
        };
        let tutorial = listed("tutorial", &file.tutorial)?;
        let mut lists = Vec::new();
        for level in ZoneLevel::all() {
            let mut at = level.get();
            // A list is its own or another level's, at most one step per level.
            for _ in ZoneLevel::all() {
                match file.tiers.get(&at) {
                    Some(Tier::Same { same_as }) => at = *same_as,
                    _ => break,
                }
            }
            let Some(Tier::List(rows)) = file.tiers.get(&at) else {
                return Err(refuse(format!("tiers.{}: no zone list", level.get())));
            };
            lists.push(listed(&format!("tiers.{at}"), rows)?);
        }
        let mut events = file.events;
        for (name, event) in &mut events {
            for zone in &mut event.zones {
                if !index.contains_key(zone.as_str()) {
                    return Err(refuse(format!("events.{name}: {zone} is no template")));
                }
                *zone = zone_key(zone);
            }
            let swap = std::mem::take(&mut event.swap);
            for (from, to) in swap {
                let from = whole(&from);
                if !templates.iter().any(|t| t.layers.contains(&from)) {
                    return Err(refuse(format!("events.{name}: no template holds {from}")));
                }
                event.swap.insert(from, to.map(|to| whole(&to)));
            }
        }
        Ok(Self {
            grid: file.grid,
            templates,
            lists,
            tutorial,
            events,
        })
    }

    /// The zones of `level`'s list in the client's order: each one's template and placement.
    pub fn zones(&self, level: ZoneLevel) -> impl Iterator<Item = (&OfficialZone, ZoneRule)> {
        let list = &self.lists[usize::from(level.get())];
        list.iter()
            .map(|listed| (&self.templates[listed.template], listed.rule))
    }

    /// The tutorial world's zones in the client's order: each one's template and placement.
    pub fn tutorial_zones(&self) -> impl Iterator<Item = (&OfficialZone, ZoneRule)> {
        (self.tutorial.iter()).map(|listed| (&self.templates[listed.template], listed.rule))
    }

    /// The outpost word of `level`'s first starting zone (`highlands` at Novice, `tundra` at
    /// Adept): the spawn shrine a starting zone of trvd's own recipes of the level takes.
    #[must_use]
    pub fn outpost(&self, level: ZoneLevel) -> Option<&str> {
        let mut starts = self.zones(level).filter(|(zone, _)| zone.is_start());
        starts.find_map(|(zone, _)| zone.outpost())
    }

    /// The events of `live` trvd knows, in the data's order.
    #[must_use]
    pub fn live(&self, live: &[String]) -> Vec<&Event> {
        (self.events.iter())
            .filter(|(name, _)| live.contains(name))
            .map(|(_, event)| event)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_lays_out_every_zone_level() {
        let data = AdventureWorlds::builtin();
        let level = |n| ZoneLevel::new(n).unwrap();
        // OBSERVED: Novice's 26 zones, Uber-5's 74; the levels not captured take Uber-10's.
        assert_eq!(data.zones(ZoneLevel::NOVICE).count(), 26);
        assert_eq!(data.zones(level(8)).count(), 74);
        let list = |n| -> Vec<(String, ZoneRule)> {
            (data
                .zones(level(n))
                .map(|(zone, rule)| (zone.key.clone(), rule)))
            .collect()
        };
        for uncaptured in [11, 14, 15] {
            assert_eq!(list(uncaptured), list(13));
        }
        assert_eq!(list(13), list(10));
        let (sea, rule) = data.zones(ZoneLevel::NOVICE).next().unwrap();
        assert_eq!(
            (sea.key.as_str(), sea.biome),
            ("adventure/seaofregret", Biome::Sea)
        );
        assert_eq!(rule, ZoneRule::new(Placement::Ring, 30, 30));
        // Each tier's outpost; the Lost Isles' and Neon City's own biomes.
        let outposts: Vec<&str> = ZoneLevel::all().filter_map(|l| data.outpost(l)).collect();
        assert_eq!(outposts.len(), 16);
        assert_eq!(&outposts[..4], ["highlands", "tundra", "death", "frontier"]);
        let template = |key: &str| {
            let mut all = ZoneLevel::all().flat_map(|l| data.zones(l));
            all.find(|(zone, _)| zone.key == key).unwrap().0
        };
        assert_eq!(template("adventure/isletreasure").biome, Biome::Isles);
        assert_eq!(
            template("adventure/neoncity_luminopolis").biome,
            Biome::NeonCity
        );
        let fae = template("adventure/fae_spellboundthicket");
        assert_eq!(
            (fae.biome, fae.look.objective.as_str()),
            (Biome::Fae, "$Objective_FaeForest")
        );
        assert!(fae.layers.iter().all(|layer| layer.starts_with(GEN)));
        assert!(!data.events["turkeytopia"].swap.is_empty());
        // A list naming a template the file lacks, or a level without a list, is refused.
        let typo =
            ADVENTURE_WORLDS_YAML.replacen("[peaceful_outpost, fixed", "[zq_outpost, fixed", 1);
        let refused = AdventureWorlds::parse(&typo).unwrap_err();
        assert_eq!(
            refused.0,
            "adventure_worlds.yaml: tiers.0: zq_outpost is no template"
        );
        let gone = ADVENTURE_WORLDS_YAML.replacen("15: {same_as: 13}", "15: {same_as: 16}", 1);
        let refused = AdventureWorlds::parse(&gone).unwrap_err();
        assert_eq!(refused.0, "adventure_worlds.yaml: tiers.15: no zone list");
        // Every zone's dungeon list says what stands for it; a list the data lacks is refused,
        // where it once stood nothing without a word (the tutorial's highlands outposts).
        let listing: Vec<&OfficialZone> = (data.tutorial_zones())
            .map(|(zone, _)| zone)
            .filter(|zone| !zone.dungeon_list.is_empty())
            .collect();
        assert_eq!(listing.len(), 6);
        assert!(listing.iter().all(|zone| zone.stands().is_some()));
        let highlands = listing.iter().map(|zone| zone.stands().unwrap());
        let outposts = ListUse::Outposts {
            word: "highlands".to_owned(),
            count: 3,
        };
        assert!(highlands.filter(|uses| **uses == outposts).count() == 4);
        // The Sky Realm's zones, built in code, name listed lists too.
        assert!(
            (super::super::SKY_ZONES.iter()).all(|zone| listed(None, &zone.dungeon_list).is_ok())
        );
        let typo = ADVENTURE_WORLDS_YAML.replacen(
            "dungeons: lair_highlands_outpost_plugsocket",
            "dungeons: lair_highlands_outpost_zq",
            1,
        );
        let refused = AdventureWorlds::parse(&typo).unwrap_err();
        assert_eq!(
            refused.0,
            "adventure_worlds.yaml: templates.highlands_fireflyparty_tutorial: the dungeon list \
             biome/gen/lair_highlands_outpost_zq is not in data/kits.yaml spawn_shrines.lists"
        );
    }
}
