//! Terraforming a club's world: a terraformer turns one zone of it into the zone of its objective
//! (docs/flows.md "Terraforming", OBSERVED 2 in the owner's recording of 2026-12-05).
//!
//! The client runs the flow: the player picks a zone on the map, its client sends
//! `SetZoneId (zone key)` once the camera arrives, counts ten seconds down itself, and sends
//! `StartZoneChange ()` (FACT, the terraformer's 0x152). trvd checks the pick here
//! ([`crate::Registry::terraform_site`]); a terraform stores the zone with the item's take, then
//! makes it ([`crate::Registry::terraformed`]): the zone becomes a fixed zone of the objective on
//! its hex ([`ClubTemplate::terraform`]), its ground is made anew from it, and what stood in it
//! goes: the block edits and the objects whose column is the zone's, and the followers there come
//! back under new ids (OBSERVED: the zone's linked portal and the pet despawned, the pet came
//! back). Builds outside the zone stay.
//!
//! Each objective's zone is data/terraforming.yaml's: nine observed templates, the rest ours. The
//! zone's [`Area`], its block columns and the map columns its new ground reaches, goes to the
//! player at its pick and again, made anew, after the terraform.
//!
//! The rules trvd makes (ours unless marked), as [`crate::Registry::terraform_site`] applies them:
//!
//! | Check | Refused with |
//! |---|---|
//! | the player is in a club's world of template 2's land ([`ClubTemplate::terraformable`]) | `NotTerraformable` |
//! | its rank holds Terraform (FACT the permission and the client's own check, `FUN_14029c150`; INFERRED the server's) | `NoPermission` |
//! | the key names a hex of the world's grid within its bounds | `NoZone` |
//! | the item is a terraformer the player holds where a use takes it | `NoTerraformer` |
//! | its objective is one of data/terraforming.yaml's | `UnknownObjective` |
//! | no club fixture stands in the zone (`$TerraformBlockedByFixture`, FACT inst) | `BlockedByFixture` |

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;
use std::time::Instant;

use libretrv_store::{Aabb, AccountId, Store, TerraformRow, WorldId};
use serde::Deserialize;
use tracing::{debug, info, warn};

use crate::club_world::{ClubTemplate, ClubZone};
use crate::clubs::{ClubId, Permission};
use crate::columns::COLUMN_EDGE;
use crate::error::WorldError;
use crate::events::{EntityId, Outgoing, SessionId};
use crate::inventory::ContainerKind;
use crate::worlds::Biome;
use crate::zones::{Hex, Placement, ZoneLayout, ZoneRule};

/// The path a terraformer's objective starts with (FACT inst, the 33 terraformers); the rest is a
/// key of data/terraforming.yaml.
pub const OBJECTIVE_PREFIX: &str = "scenario/objective/home/";

/// The text a fixture in the zone refuses a terraform with (FACT inst: "A placed fixture is
/// blocking this terraform..."; INFERRED that the server sends it).
pub const BLOCKED_BY_FIXTURE: &str = "$TerraformBlockedByFixture";

/// The text a rank without Terraform is refused with (FACT inst, the client's own).
pub const BAD_PERMISSIONS: &str = "$TerraformBadPermissions";

/// The text an objective trvd has no zone of is refused with (FACT inst; INFERRED the server's).
pub const INVALID_OBJECTIVE: &str = "$TerraformInvalidStylingObjective";

/// Why a terraform is refused (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerraformRefusal {
    /// The player is in no world, or in one that is no club's world of template 2's land.
    NotTerraformable,
    /// Its rank in the world's club lacks Terraform.
    NoPermission,
    /// The key names no hex of the world.
    NoZone,
    /// The player holds no such item where a use takes it, or it is no terraformer.
    NoTerraformer,
    /// The terraformer names an objective data/terraforming.yaml lacks.
    UnknownObjective,
    /// A club fixture stands in the zone.
    BlockedByFixture,
}

impl TerraformRefusal {
    /// The notice the player is shown, a text key of the install's (FACT the texts); none for a
    /// request its own client never sends.
    #[must_use]
    pub fn notice(self) -> Option<&'static str> {
        match self {
            Self::NoPermission => Some(BAD_PERMISSIONS),
            Self::UnknownObjective => Some(INVALID_OBJECTIVE),
            Self::BlockedByFixture => Some(BLOCKED_BY_FIXTURE),
            Self::NotTerraformable | Self::NoZone | Self::NoTerraformer => None,
        }
    }
}

impl std::fmt::Display for TerraformRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotTerraformable => "not in a club's world that may be terraformed",
            Self::NoPermission => "the rank lacks Terraform",
            Self::NoZone => "no such zone",
            Self::NoTerraformer => "no such terraformer held",
            Self::UnknownObjective => "the terraformer's objective has no zone",
            Self::BlockedByFixture => "a club fixture stands in the zone",
        })
    }
}

impl std::error::Error for TerraformRefusal {}

/// A terraform the player of a session may make ([`crate::Registry::terraform_site`]).
#[derive(Debug, Clone)]
pub struct TerraformSite {
    /// Its world, a club's.
    pub world: WorldId,
    /// That world's club.
    pub club: ClubId,
    /// The player's account.
    pub account: AccountId,
    /// The terraformer's container and slot.
    pub item: (ContainerKind, usize),
    /// The objective, a terraformer's path.
    pub objective: String,
    /// The zone it makes, fixed on the hex picked.
    pub zone: ClubZone,
    /// What it changes.
    pub area: Area,
}

impl TerraformSite {
    /// Its store row.
    #[must_use]
    pub fn row(&self) -> TerraformRow {
        let Hex { q, r } = self.area.hex;
        TerraformRow {
            q,
            r,
            objective: self.objective.clone(),
        }
    }
}

/// What a terraform made ([`crate::Registry::terraformed`]).
#[derive(Debug)]
pub struct Terraformed {
    /// The despawns of the objects that stood in the zone, and the followers there made anew.
    pub events: Vec<Outgoing>,
    /// The world's template now, with its terraformed zones.
    pub template: ClubTemplate,
    /// Each player of the world with a column view, and the area's map columns it holds.
    pub holders: Vec<(SessionId, Vec<[i32; 2]>)>,
    /// How many block edits and objects went.
    pub removed: (usize, usize),
}

/// The block columns a terraform of one hex changes, and the map columns that hold them
/// ([`Area::of`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Area {
    /// The zone's hex.
    pub hex: Hex,
    /// The map columns' origins, nearest the hex's site first: those that hold a block column of
    /// the zone, and those within data/terraforming.yaml's `area_margin` blocks of them, which the
    /// zone's border blend reaches (data/terraforming.yaml), within the world's bounds.
    pub columns: Vec<[i32; 2]>,
}

impl Area {
    /// The area of `hex` in a world of the zone grid `zones` within `bounds`. A block column is the
    /// zone's when its warped cell is the hex, the cell its ground follows; a cell never reaches past
    /// its hex's centre ± 2 hex sizes (FACT, the client's box, `FUN_140953170`). The map columns of
    /// the box are sampled every 4 blocks.
    #[must_use]
    pub fn of(zones: &ZoneLayout, hex: Hex, bounds: &Aabb) -> Self {
        const STEP: i32 = 4;
        let size = zones.hex_size();
        let centre = hex.centre(size);
        let span = |axis: usize| {
            let low = (centre[axis] - 2.0 * size[axis]).floor() as i32;
            let high = (centre[axis] + 2.0 * size[axis]).ceil() as i32;
            (low.div_euclid(COLUMN_EDGE)..=high.div_euclid(COLUMN_EDGE)).map(|at| at * COLUMN_EDGE)
        };
        let mut cell = BTreeSet::new();
        for ox in span(0) {
            for oz in span(1) {
                let samples = (0..COLUMN_EDGE / STEP).flat_map(|i| {
                    (0..COLUMN_EDGE / STEP).map(move |j| [ox + STEP * i + 2, oz + STEP * j + 2])
                });
                if samples
                    .into_iter()
                    .any(|[x, z]| holds_block(zones, hex, x, z))
                {
                    cell.insert([ox, oz]);
                }
            }
        }
        let ring = (table().area_margin + COLUMN_EDGE - 1).div_euclid(COLUMN_EDGE);
        let (min, max) = (bounds.min(), bounds.max());
        let within = |[ox, oz]: [i32; 2]| {
            ox + COLUMN_EDGE > min[0] && ox <= max[0] && oz + COLUMN_EDGE > min[2] && oz <= max[2]
        };
        let mut columns: BTreeSet<[i32; 2]> = BTreeSet::new();
        for &[ox, oz] in &cell {
            for dx in -ring..=ring {
                for dz in -ring..=ring {
                    let origin = [ox + dx * COLUMN_EDGE, oz + dz * COLUMN_EDGE];
                    if within(origin) {
                        columns.insert(origin);
                    }
                }
            }
        }
        let site = zones.site(hex);
        let away = |[ox, oz]: [i32; 2]| {
            let (dx, dz) = (ox as f32 + 8.0 - site[0], oz as f32 + 8.0 - site[1]);
            dx * dx + dz * dz
        };
        let mut columns: Vec<[i32; 2]> = columns.into_iter().collect();
        columns.sort_by(|a, b| away(*a).total_cmp(&away(*b)).then(a.cmp(b)));
        Self { hex, columns }
    }

    /// Whether the block column `(x, z)` is the zone's ([`Area::of`]).
    #[must_use]
    pub fn holds(&self, zones: &ZoneLayout, x: i32, z: i32) -> bool {
        holds_block(zones, self.hex, x, z)
    }
}

/// Whether the block column `(x, z)`'s warped cell is `hex`.
fn holds_block(zones: &ZoneLayout, hex: Hex, x: i32, z: i32) -> bool {
    zones.warped_cell_at(x as f32 + 0.5, z as f32 + 0.5) == hex
}

/// The zone of the objective `path` (a terraformer's, [`OBJECTIVE_PREFIX`] and a key of
/// data/terraforming.yaml, ASCII case ignored) fixed on `hex`; `None` for an objective the data
/// lacks.
#[must_use]
pub fn zone(path: &str, hex: Hex) -> Option<ClubZone> {
    let key = path.strip_prefix(OBJECTIVE_PREFIX)?.to_ascii_lowercase();
    let zone = table().objectives.get(&key)?;
    Some(ClubZone {
        rule: ZoneRule::new(Placement::Fixed, hex.q, hex.r),
        ..*zone
    })
}

/// The zones of a world's stored terraforms ([`zone`]), in their order; a row whose objective the
/// data lacks now is left out, with a warning (its hex keeps the zone it had before).
#[must_use]
pub fn zones_of(rows: &[TerraformRow]) -> Vec<ClubZone> {
    (rows.iter())
        .filter_map(|row| {
            let made = zone(&row.objective, Hex::new(row.q, row.r));
            if made.is_none() {
                warn!(q = row.q, r = row.r, objective = %row.objective, "a terraformed zone of an objective the data lacks; left out");
            }
            made
        })
        .collect()
}

/// Every objective path data/terraforming.yaml holds a zone of.
pub fn objectives() -> impl Iterator<Item = String> {
    (table().objectives.keys()).map(|key| format!("{OBJECTIVE_PREFIX}{key}"))
}

/// Whether the object of prefab `path` is a club fixture, which a terraform of its zone refuses
/// to destroy (data/terraforming.yaml `fixture_prefix`).
#[must_use]
pub fn is_fixture(path: &str) -> bool {
    path.starts_with(&table().fixture_prefix)
}

/// data/terraforming.yaml, read.
struct Table {
    /// Each objective's zone on the origin hex, by its key, lower case.
    objectives: BTreeMap<String, ClubZone>,
    fixture_prefix: String,
    area_margin: i32,
}

/// data/terraforming.yaml.
const TERRAFORMING_YAML: &str = include_str!("../../../data/terraforming.yaml");

/// data/terraforming.yaml's rows (its header comment).
fn table() -> &'static Table {
    static TABLE: LazyLock<Table> = LazyLock::new(|| {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct File {
            objectives: BTreeMap<String, Row>,
            fixture_prefix: String,
            area_margin: i32,
        }
        let file: File = serde_norway::from_str(TERRAFORMING_YAML)
            .unwrap_or_else(|error| panic!("terraforming.yaml: {error}"));
        let objectives = (file.objectives.into_iter())
            .map(|(key, row)| (key.to_ascii_lowercase(), row.zone()))
            .collect();
        Table {
            objectives,
            fixture_prefix: file.fixture_prefix,
            area_margin: file.area_margin.max(0),
        }
    });
    &TABLE
}

/// An objective's row of data/terraforming.yaml.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    ground: Biome,
    name: Option<String>,
    path: Option<String>,
    music: Option<String>,
    lighting: Option<String>,
    #[serde(default)]
    layers: Vec<String>,
    #[serde(default)]
    loot: Vec<String>,
    colour: Option<u32>,
    sprite: Option<i32>,
    on_map: Option<bool>,
    effects: Option<String>,
    clouds: Option<String>,
}

/// Every zone a terraform makes holds f22 2 (OBSERVED, every terraformed zone).
const F22: i32 = 2;

impl Row {
    /// Its zone on the origin hex: an observed template's fields, or its ground's look (the file's
    /// header). Its strings live as long as the table.
    fn zone(self) -> ClubZone {
        let leak = |text: String| -> &'static str { Box::leak(text.into_boxed_str()) };
        let list = |items: Vec<String>| -> &'static [&'static str] {
            Box::leak(
                items
                    .into_iter()
                    .map(leak)
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
            )
        };
        let look = &self.ground.row().look;
        let sea = self.ground == Biome::Sea;
        let observed = self.path.is_some();
        let pick = |own: Option<String>, ours: &str| leak(own.unwrap_or_else(|| ours.to_owned()));
        ClubZone {
            rule: ZoneRule::new(Placement::Fixed, 0, 0),
            name: pick(self.name, &look.objective),
            path: pick(self.path, &format!("biome/{}", self.ground)),
            music: pick(self.music, &look.music),
            lighting: pick(self.lighting, &look.lighting),
            dungeon_list: "",
            layers: list(self.layers),
            loot: list(self.loot),
            colour: self
                .colour
                .unwrap_or(if observed { 0 } else { look.colour }),
            sprite: self.sprite.unwrap_or(if sea && !observed { 4 } else { 0 }),
            on_map: self.on_map.unwrap_or(observed || !sea),
            effects: match (observed, self.effects) {
                (_, Some(effects)) => leak(effects),
                (true, None) => "",
                (false, None) => leak(look.weather.clone().unwrap_or_default()),
            },
            clouds: match (observed, self.clouds) {
                (_, Some(clouds)) => leak(clouds),
                (true, None) => "",
                (false, None) => leak(look.clouds.clone().unwrap_or_default()),
            },
            f22: F22,
            key: "",
            ground: Some(self.ground),
        }
    }
}

impl crate::Registry {
    /// Whether the player of `session` may terraform the zone `key` (`(r << 16) | (q & 0xFFFF)`,
    /// FACT) of its world with its item `item` now (module docs): the terraform it would make.
    ///
    /// # Errors
    ///
    /// The [`TerraformRefusal`] of the first check that fails.
    pub fn terraform_site(
        &self,
        session: SessionId,
        item: i64,
        key: u32,
    ) -> Result<TerraformSite, TerraformRefusal> {
        let refused = TerraformRefusal::NotTerraformable;
        let (world, instance) = self.located(session).map_err(|_| refused)?;
        let account = (instance.player_state(session)).map(|player| player.account);
        let (Some(account), Some(club)) = (account, instance.club()) else {
            return Err(refused);
        };
        let template = instance.club_template().ok_or(refused)?;
        if !template.terraformable() {
            return Err(refused);
        }
        let permitted = instance.club_book().is_some_and(|book| {
            let book = book
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            book.has(club, account, Permission::Terraform)
        });
        if !permitted {
            return Err(TerraformRefusal::NoPermission);
        }
        let hex = Hex::from_key(key);
        let area = (crate::club_world::holds_zone(key))
            .then(|| instance.terraform_area(hex))
            .flatten()
            .filter(|area| !area.columns.is_empty())
            .ok_or(TerraformRefusal::NoZone)?;
        let inventory = self.inventory(session).ok_or(refused)?;
        let held = u64::try_from(item).ok().map(EntityId);
        let (kind, at, slot) = held
            .and_then(|item| inventory.usable(item))
            .ok_or(TerraformRefusal::NoTerraformer)?;
        let def = self.content().items.get(&slot.item.prefab);
        let objective =
            (def.and_then(|def| def.terraform.clone())).ok_or(TerraformRefusal::NoTerraformer)?;
        let zone = zone(&objective, hex).ok_or(TerraformRefusal::UnknownObjective)?;
        if instance.fixture_in(&area) {
            return Err(TerraformRefusal::BlockedByFixture);
        }
        Ok(TerraformSite {
            world,
            club,
            account,
            item: (kind, at),
            objective,
            zone,
            area,
        })
    }

    /// Makes the terraform of `site`, stored already with its item's take
    /// (`libretrv_store::Worlds::terraform`), at `now` (module docs): the world's template takes its
    /// zone and its ground is made anew from the world's stored terraforms; the block edits and the
    /// objects whose column is the zone's go from the store and the world (a store that refuses an
    /// object, one holding items, keeps it, as does a trade post in use), and the followers in its
    /// area come back under new ids.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownWorld`] for a world not loaded; the store's or the factory's error, the
    /// world then as it was.
    pub fn terraformed(
        &mut self,
        store: &mut Store,
        site: &TerraformSite,
        now: Instant,
    ) -> Result<Terraformed, WorldError> {
        let world = site.world;
        let gone = || WorldError::UnknownWorld(world);
        let row = self.instance(world).ok_or_else(gone)?.world().clone();
        let rows = store.worlds().terraforms(world)?;
        let setup = self.setup_of(&crate::WorldSpec {
            terraformed: &rows,
            ..crate::WorldSpec::of_row(&row)
        })?;
        // A chest's emptied slots go first, so that the store sees it empty (crate::chests).
        let (_, failed) = self.chests.flush(store);
        if let Some(error) = failed {
            return Err(error);
        }
        let standing = self
            .instance(world)
            .ok_or_else(gone)?
            .objects_in_zone(&site.area);
        let mut events = Vec::new();
        let mut objects = 0;
        for id in standing {
            // A post in use stays until its trades end (crate::trade).
            let instance = self.instance(world).ok_or_else(gone)?;
            let entity = instance.object(id).and_then(|object| object.entity);
            if entity.is_some_and(|post| self.post_in_use(post)) {
                continue;
            }
            if let Err(error) = store.objects().remove(id) {
                warn!(world = %world, object = %id, %error, "an object in a terraformed zone stays");
                continue;
            }
            self.chests.forget(id);
            let instance = self.instance_mut(world).ok_or_else(gone)?;
            events.extend(
                instance
                    .take_object(id)
                    .into_iter()
                    .flat_map(|(_, gone)| gone),
            );
            objects += 1;
        }
        let instance = self.instance_mut(world).ok_or_else(gone)?;
        let (made, edits) =
            instance.make_terraform(store, site.zone, setup.generator, &site.area, now)?;
        events.extend(made);
        let template = instance.club_template().cloned().ok_or_else(gone)?;
        let holders = instance.area_holders(&site.area);
        let Hex { q, r } = site.area.hex;
        info!(world = %world, q, r, edits, objects, columns = site.area.columns.len(), "a club's zone made anew");
        Ok(Terraformed {
            events,
            template,
            holders,
            removed: (edits, objects),
        })
    }

    /// Of `origins`, the map columns the player of `session` is sent at once, as its world's ground
    /// makes them now (a terraform's [`Area`]): [`crate::WorldEvent::ColumnsDue`] of those the
    /// ground pool has made, then the objects in them, those taken from `origins`; the pool makes the
    /// others, which stay. Nothing for a player in no world or one that keeps no column views, and
    /// `origins` is emptied then.
    pub fn area_columns(
        &mut self,
        session: SessionId,
        origins: &mut Vec<[i32; 2]>,
    ) -> Vec<Outgoing> {
        match self.located_mut(session) {
            Ok(instance) => instance.area_columns(session, origins),
            Err(_) => {
                debug!(session = %session, "a terraform's columns for a player gone; dropped");
                origins.clear();
                Vec::new()
            }
        }
    }
}
