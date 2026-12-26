//! The hub trvd builds without a captured entry (`world.hub: archive`, data/hub.yaml). A seasonal
//! hub kit of the dungeon archive is stamped whole (`libretrv_world::hub_plaza`), and its markers
//! are the hub's placed objects. Its entry is a shared entry made here, its WORLD_DATA and its
//! world services, which [`super::HubEntry::new`] serves as it serves a captured one.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use libretrv_codec::typed::Message;
use libretrv_codec::{RawField, RawMessage};
use libretrv_content::Install;
use libretrv_content::binfab::{self, Field, Object, Value};
use libretrv_content::varint::zigzag;
use libretrv_entity::{Body, EntityBuilder, Val};
use libretrv_world::club_garden::GardenListing;
use libretrv_world::zones::{CellSeeds, Placement, ZoneRule};
use serde::Deserialize;

use super::captured::{Captured, CapturedEntryContent, MAP_DATA, PLAYER_LOADED, Subst, WORLD_DATA};
use super::{Today, wire};
use crate::protocol::{self, NO_ZONE_LEVEL, Scenario, WorldDefinition, Zone};

const HUB_YAML: &str = include_str!("../../../../../data/hub.yaml");

/// The entity id the built entry gives its player, above its services'; each player's own
/// takes its place ([`super::HubEntry`]).
const BUILT_OWN: u64 = 4_096;

/// The privilege level the entry's `SetEffectivePrivilegeLevel` holds, a player's own in its
/// place when it has one (the captured hub's).
const HUB_PRIVILEGE: i64 = 100;

/// Where a scenario's service paths lie.
const SERVICES_PATH: &str = "/kiwi/bin/server_data/scenario/services/";

/// A world service's entity kind.
const SERVICE_KIND: u8 = 0x36;

/// f2 of a service's 0x0.
const SERVICE_F2: i64 = 2;

/// The respawn rule's component (`super::entry`'s `RESPAWN_RULE`).
const RESPAWN_RULE: u64 = 0x18E;

/// A zone's layer that stands for the kit's own: [`FIXED_LAYER`], the kit's folder and its dated
/// pieces' suffix.
const FIXED: &str = "{fixed}";

/// Where a kit's own layer lies.
const FIXED_LAYER: &str = "biome/gen/fixedhub_";

/// What the archive hub lacks besides its services' `off`, for want of a captured entry's spawns:
/// the stores whose catalogs they carry (data/merchants.yaml `served`, but those with a `placed`
/// row too) and the club portals they are (`crate::world::host::club_hq`).
pub const SPAWNS_OFF: [&str; 2] = [
    "the stores of data/merchants.yaml's served rows",
    "the club portals' picks",
];

/// data/hub.yaml.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubData {
    /// The kits' folder under the archive's poi folder.
    pub folder: String,
    /// A kit's base, its root.
    pub base: String,
    /// The pieces on its sockets.
    pub pieces: Vec<String>,
    /// Each season's kit, by season of data/events.yaml.
    pub seasons: BTreeMap<String, SeasonKit>,
    /// The event kits, by live event.
    pub events: BTreeMap<String, EventKit>,
    /// The word of a dated piece, by yearly event, where it is not the event's key.
    #[serde(default)]
    pub words: BTreeMap<String, String>,
    /// The markers the hub leaves out, by prefab.
    pub left_out: Vec<String>,
    pub world: WorldRow,
    /// The zones of each kit.
    pub zones: BTreeMap<String, Vec<ZoneRow>>,
    pub services: Vec<ServiceRow>,
}

/// A season's kit and the row of data/hub_ground.yaml behind it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeasonKit {
    pub kit: String,
    pub ground: String,
}

/// An event's kit and the season whose ground it stands on.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventKit {
    pub kit: String,
    pub season: String,
}

/// The world definition's own fields and the scenario's.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldRow {
    pub name: String,
    pub scenario_name: String,
    /// The scenario's own name.
    pub scenario: String,
    pub display: String,
    pub mode: i32,
    pub hex_size: [f32; 2],
    pub jitter_factor: f32,
    pub noise_scale: [f32; 2],
    pub ring_random: bool,
    pub spawn: [i32; 3],
    /// The scenario's services, each its name and kind.
    pub services: Vec<[String; 2]>,
    /// The scenario's f13.
    pub f13: Option<bool>,
}

/// A zone of the world definition.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZoneRow {
    pub name: String,
    pub biome: String,
    /// Its placement and the placement's two numbers.
    pub rule: (PlacementRow, i32, i32),
    #[serde(default)]
    pub level: i32,
    #[serde(default)]
    pub lighting: String,
    #[serde(default)]
    pub music: String,
    #[serde(default)]
    pub colour: u32,
    #[serde(default)]
    pub sprite: i32,
    #[serde(default)]
    pub on_map: bool,
    #[serde(default)]
    pub effects: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub layers: Vec<String>,
    #[serde(default)]
    pub loot: Vec<String>,
    #[serde(default)]
    pub dungeon_list: String,
    #[serde(default)]
    pub clouds: String,
    /// f22 and f26.
    #[serde(default)]
    pub unknown: Option<(i32, f32)>,
    /// Its `playereffects`, each its effects and its f1.
    #[serde(default)]
    pub player_effects: Vec<(Vec<String>, bool)>,
}

/// A zone's placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlacementRow {
    Ring,
    Fixed,
    Weighted,
    Scattered,
}

/// A world service of the entry.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceRow {
    pub id: u64,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default = "service_kind")]
    pub kind: u8,
    /// The end of its scenario service path.
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub components: Vec<ComponentRow>,
    /// What is off while its bodies hold nothing.
    #[serde(default)]
    pub off: Option<String>,
}

fn service_kind() -> u8 {
    SERVICE_KIND
}

impl ServiceRow {
    /// Its 0x0's f0: its scenario service path, else the stem of the install file it is made
    /// from, else nothing.
    fn own_name(&self) -> String {
        if let Some(end) = &self.path {
            return format!("{SERVICES_PATH}{end}");
        }
        let file = self
            .components
            .iter()
            .find_map(|component| match &component.body {
                BodyRow::Install(file) => Some(file.as_str()),
                _ => None,
            });
        let stem = file.and_then(|file| Path::new(file).file_stem()?.to_str());
        stem.unwrap_or_default().to_owned()
    }
}

/// A component of a service and where its body comes from.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentRow {
    pub wire: u64,
    #[serde(default, with = "serde_norway::with::singleton_map")]
    pub body: BodyRow,
}

/// Where a service component's body comes from.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyRow {
    /// The schema's defaults: no field set.
    #[default]
    Default,
    /// No zone record (`protocol::clubs::world_permissions_body`).
    WorldPermissions,
    /// No challenge run (`protocol::challenges::service_body`).
    Challenge,
    /// trvd's atlas (`super::atlas_body`).
    Atlas,
    /// No dungeon on the map (`super::dungeon_map_body`).
    DungeonMap,
    /// No portal in the official form (`protocol::delves::station::portals_entry`).
    Portals,
    /// An empty garden of the cap (`protocol::garden::garden_service_body`).
    Garden { cap: usize },
    /// The respawn rule `rule` at `at`.
    Respawn { rule: i64, at: [f32; 3] },
    /// The component of the install's prefab file.
    Install(String),
}

/// The kit a hub stamps: its folder in the kits' folder, its pieces by blueprint name (the base
/// first) and the row of data/hub_ground.yaml behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubKit {
    pub folder: String,
    pub pieces: Vec<String>,
    pub ground: String,
}

impl HubData {
    /// The built-in data/hub.yaml.
    pub fn builtin() -> &'static Self {
        static DATA: LazyLock<HubData> =
            LazyLock::new(|| serde_norway::from_str(HUB_YAML).expect("data/hub.yaml"));
        &DATA
    }

    /// The base and the pieces, by name.
    fn plain(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.base).chain(&self.pieces)
    }

    /// The kit `folder` with its plain pieces (`world.hub_season` pins it), on its season's
    /// ground.
    #[must_use]
    pub fn pinned(&self, folder: &str) -> HubKit {
        let event = (self.events.values()).find(|event| event.kit == folder);
        let season = event.map(|event| event.season.as_str()).or_else(|| {
            let mut seasons = self.seasons.iter();
            seasons.find_map(|(name, row)| (row.kit == folder).then_some(name.as_str()))
        });
        HubKit {
            folder: folder.to_owned(),
            pieces: self.plain().cloned().collect(),
            ground: self.ground(season),
        }
    }

    /// The kit on `today` in `season`: a running live event's kit, else the season's. A dated
    /// piece of a running yearly event takes its piece's place, the latest year of the
    /// blueprints `held` names in the kit's folder.
    pub fn on(
        &self,
        today: &Today,
        season: &str,
        held: impl FnOnce(&str) -> BTreeSet<String>,
    ) -> Result<HubKit, String> {
        let event = today.live.iter().find_map(|live| self.events.get(live));
        let (folder, season) = match event {
            Some(event) => (event.kit.clone(), event.season.as_str()),
            None => match self.seasons.get(season) {
                Some(row) => (row.kit.clone(), season),
                None => return Err(format!("data/hub.yaml has no kit of the season {season}")),
            },
        };
        let held = held(&folder);
        let words: Vec<&str> = (today.events.iter())
            .map(|key| self.words.get(key).unwrap_or(key).as_str())
            .collect();
        let pieces = (self.plain())
            .map(|piece| dated(piece, &words, &held).unwrap_or_else(|| piece.clone()))
            .collect();
        Ok(HubKit {
            folder,
            pieces,
            ground: self.ground(Some(season)),
        })
    }

    /// The ground row of `season`, `default` without one.
    fn ground(&self, season: Option<&str>) -> String {
        season
            .and_then(|season| self.seasons.get(season))
            .map_or_else(|| "default".to_owned(), |row| row.ground.clone())
    }

    /// The world definition of the hub of `kit`, its id `id`: the zones of its folder, those of
    /// the first kit by name for one data/hub.yaml lacks.
    #[must_use]
    pub fn definition(&self, id: i64, kit: &HubKit) -> WorldDefinition {
        let world = &self.world;
        let fixed = format!("{FIXED_LAYER}{}{}", kit.folder, self.dated_suffix(kit));
        let zones = (self.zones.get(&kit.folder))
            .or_else(|| self.zones.values().next())
            .map(|zones| zones.iter().map(|zone| zone.zone(&fixed)).collect())
            .unwrap_or_default();
        WorldDefinition {
            id,
            name: world.name.clone(),
            scenario_name: world.scenario_name.clone(),
            seed: 0,
            cell_seeds: CellSeeds::Integer,
            level: NO_ZONE_LEVEL,
            spawn: world.spawn,
            requirement_level: NO_ZONE_LEVEL,
            club: 0,
            map: String::new(),
            tower: None,
            fields: libretrv_world::worlds::adventure2::WorldFields::default(),
            scenario: Scenario {
                name: world.scenario.clone(),
                loot_tables: protocol::GLOBAL_LOOT_TABLES.map(str::to_owned).to_vec(),
                services: (world.services.iter())
                    .map(|[name, kind]| (name.clone(), kind.clone()))
                    .collect(),
                display: world.display.clone(),
                mode: world.mode,
                hex_size: world.hex_size,
                jitter_factor: world.jitter_factor,
                noise_scale: world.noise_scale,
                ring_random: world.ring_random,
                zones,
                combat: 0,
                f13: world.f13,
            },
        }
    }

    /// What `kit`'s first dated piece adds to its plain piece's name (`_november2024`), or
    /// nothing.
    fn dated_suffix<'a>(&self, kit: &'a HubKit) -> &'a str {
        (self.plain().zip(&kit.pieces))
            .find_map(|(plain, piece)| piece.strip_prefix(plain.as_str()).filter(|s| !s.is_empty()))
            .unwrap_or("")
    }

    /// The world services, in order, and what is off for want of their bodies. A component of
    /// the install's file is the schema's defaults without the install or the file.
    #[must_use]
    pub fn services(&self, install: Option<&Install>) -> (Vec<super::ServiceEntity>, Vec<String>) {
        let mut off = Vec::new();
        let services = (self.services.iter())
            .map(|row| {
                off.extend(row.off.clone());
                let mut entity = EntityBuilder::new(row.kind, row.id.cast_signed());
                entity.push_raw(0, own_part(&row.own_name()));
                for component in &row.components {
                    let body = component.body(install).unwrap_or_else(|| {
                        off.push(format!(
                            "{} (no install file)",
                            row.name.as_deref().unwrap_or("")
                        ));
                        default_body(component.wire)
                    });
                    entity.push_raw(component.wire, body);
                }
                super::ServiceEntity {
                    id: row.id,
                    name: row.name.clone(),
                    entity: entity.assemble().into(),
                }
            })
            .collect();
        (services, off)
    }
}

/// The dated piece of `piece` among `held` for one of `words`: `<piece>_<word><year>` or
/// `<piece>_<word>_<year>`, the latest year.
fn dated(piece: &str, words: &[&str], held: &BTreeSet<String>) -> Option<String> {
    let year = |stem: &str| -> Option<u32> {
        let rest = stem.strip_prefix(piece)?.strip_prefix('_')?;
        words.iter().find_map(|word| {
            let year = rest.strip_prefix(word)?;
            let year = year.strip_prefix('_').unwrap_or(year);
            let digits = year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| year.parse().ok()).flatten()
        })
    };
    let years = held.iter().filter_map(|stem| Some((year(stem)?, stem)));
    years.max().map(|(_, stem)| stem.clone())
}

impl ZoneRow {
    /// The zone, `fixed` for the kit's own layer [`FIXED`] in its layers.
    fn zone(&self, fixed: &str) -> Zone {
        let (placement, a, b) = self.rule;
        let placement = match placement {
            PlacementRow::Ring => Placement::Ring,
            PlacementRow::Fixed => Placement::Fixed,
            PlacementRow::Weighted => Placement::Weighted,
            PlacementRow::Scattered => Placement::Scattered,
        };
        Zone {
            rule: ZoneRule {
                placement,
                a,
                b,
                count: 1,
            },
            name: self.name.clone(),
            biome: self.biome.clone(),
            level: self.level,
            lighting: self.lighting.clone(),
            music: self.music.clone(),
            colour: self.colour,
            sprite: self.sprite,
            on_map: self.on_map,
            effects: self.effects.clone(),
            tags: self.tags.clone(),
            key: self.key.clone(),
            two_levels: false,
            dungeon_list: self.dungeon_list.clone(),
            layers: (self.layers.iter())
                .map(|layer| {
                    if layer == FIXED {
                        fixed.to_owned()
                    } else {
                        layer.clone()
                    }
                })
                .collect(),
            loot: self.loot.clone(),
            clouds: self.clouds.clone(),
            unknown: self.unknown,
            invaders: Vec::new(),
            player_effects: self.player_effects.clone(),
            sub_biomes: (Vec::new(), 0),
        }
    }
}

impl ComponentRow {
    /// Its body; `None` for an install file's the install does not give.
    fn body(&self, install: Option<&Install>) -> Option<Vec<u8>> {
        Some(match &self.body {
            BodyRow::Default => default_body(self.wire),
            BodyRow::WorldPermissions => protocol::clubs::world_permissions_body(&[]),
            BodyRow::Challenge => protocol::challenges::service_body(None),
            BodyRow::Atlas => super::atlas_body(),
            BodyRow::DungeonMap => super::dungeon_map_body(&[]),
            BodyRow::Portals => protocol::delves::station::portals_entry(&[]),
            BodyRow::Garden { cap } => {
                let listing = GardenListing {
                    cap: *cap,
                    ..GardenListing::default()
                };
                protocol::garden::garden_service_body(&listing)
            }
            BodyRow::Respawn { rule, at } => {
                let mut body = Body::new(RESPAWN_RULE).expect("in the schema");
                body.set(0, Val::Int(*rule))
                    .and_then(|body| body.set(3, Val::Floats(at.to_vec())))
                    .expect("the rule's fields");
                body.encode()
            }
            BodyRow::Install(file) => {
                let data = install?.read(file).ok()?;
                let binfab::Binfab::Entity { components, .. } = binfab::parse(&data) else {
                    return None;
                };
                let held = components.iter().find(|c| c.kind == self.wire)?;
                held.body().to_vec()
            }
        })
    }
}

/// The schema's defaults of the component `wire`: its body with no field set, an empty object
/// for a component without fields or one the schema lacks.
fn default_body(wire: u64) -> Vec<u8> {
    let body = Body::new(wire)
        .map(|body| body.encode())
        .unwrap_or_default();
    if body.is_empty() {
        return binfab::encode_sections(&[Object { fields: Vec::new() }]);
    }
    body
}

/// A service's 0x0: f0 `name` and f2.
fn own_part(name: &str) -> Vec<u8> {
    let fields = vec![
        Field {
            number: 0,
            value: Value::Bytes(name.as_bytes()),
        },
        Field {
            number: 2,
            value: Value::Varint(zigzag(SERVICE_F2)),
        },
    ];
    binfab::encode_sections(&[Object { fields }])
}

/// The shared entry of the hub of `kit` whose map columns lie at `origins`: the
/// manifest, nearest the spawn first, and a stub for each column, which the hub's model fills.
/// Its services' install files come from `install`. Also what is off for want of data.
pub fn entry_content(
    data: &HubData,
    kit: &HubKit,
    origins: &[[i32; 2]],
    install: Option<&Install>,
) -> Result<(CapturedEntryContent, Vec<String>), String> {
    let plain = |message| Captured {
        message,
        subst: Vec::new(),
    };
    let [sx, _, sz] = data.world.spawn;
    let [ox, oz] = libretrv_world::column_origin(sx, sz);
    let mut origins = origins.to_vec();
    origins.sort_by_key(|&[x, z]| {
        let (dx, dz) = (i64::from(x - ox), i64::from(z - oz));
        (dx * dx + dz * dz, [x, z])
    });
    let manifest: Vec<(i32, i32)> = origins.iter().map(|&[x, z]| (x, z)).collect();
    let mut map_data = vec![plain(protocol::column_manifest(&manifest))];
    let stubs = manifest
        .iter()
        .map(|&(x, z)| plain(crate::world::columns::map_stub(x, z)));
    map_data.extend(stubs);
    // The definition's own id is the world's, eight bytes at an offset the marker finds.
    const MARK: i64 = 0x5EED_0000_7E57_0001;
    let definition = data.definition(MARK, kit);
    let descriptor = protocol::world_data(&definition);
    let world = descriptor.field(1).and_then(|field| field.value.as_bytes());
    let at = world
        .and_then(|bytes| (bytes.windows(8)).position(|w| w == MARK.to_le_bytes()))
        .ok_or("the hub's world definition holds no world id")?;
    let world_data = vec![
        Captured {
            message: descriptor,
            subst: vec![Subst::World(0), Subst::WorldFixed64(1, at)],
        },
        plain(RawMessage::empty(wire::WorldZoneState::TYPE_ID)),
    ];
    let permission = wire::WorldPermissionState {
        account_id: Some(0),
        unknown_1: Some(3),
        unknown_2: Some(3),
        unknown_3: Some(3),
        ..wire::WorldPermissionState::default()
    };
    let (services, off) = data.services(install);
    let ids: Vec<u64> = services.iter().map(|service| service.id).collect();
    let mut loaded = vec![
        Captured {
            message: permission.to_raw(),
            subst: vec![Subst::Account(0)],
        },
        Captured {
            message: protocol::privilege_event(BUILT_OWN, HUB_PRIVILEGE),
            subst: vec![Subst::Entity(0)],
        },
    ];
    loaded.extend(
        services
            .iter()
            .map(|service| plain(service.message().to_raw())),
    );
    let own_line = loaded.len();
    loaded.push(Captured {
        message: RawMessage {
            type_id: wire::WorldLocalPlayerLoaded::TYPE_ID,
            fields: vec![RawField::uint(0, BUILT_OWN)],
        },
        subst: vec![Subst::Entity(0)],
    });
    let mut phases: [Vec<Captured>; 3] = Default::default();
    phases[MAP_DATA] = map_data;
    phases[WORLD_DATA] = world_data;
    phases[PLAYER_LOADED] = loaded;
    let content = CapturedEntryContent::built(phases, own_line, BUILT_OWN, ids)?;
    Ok((content, off))
}

#[cfg(test)]
mod tests;
