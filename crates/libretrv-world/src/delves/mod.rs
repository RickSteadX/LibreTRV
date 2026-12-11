//! The Delves: runs of cavern tiers, one world per run ([`libretrv_store::WorldKind::Delve`], world
//! kind 17 on the wire), made for a private gateway's party or a public queue's group and gone
//! when it ends.
//!
//! Every file of the module map is declared here (plan §1.8), each its unit's: D0a this file and
//! [`refusal`]; D0b the contracts; D0c [`rating`] and [`store`]; D1a/D1b [`ground`]; D2 [`plan`]
//! and [`births`]; D3a-D3c the phases; D4 [`station`]; D5b [`mods`]; D6a-D6c the rewards.
//!
//! This file holds what a delve world is made from, [`DelveOrder`], what it keeps while it runs,
//! [`Delve`], and the delve data, [`DelveData`]: each unit adds the field of its own data file.

pub mod births;
pub mod checkpoint;
pub mod chests;
pub mod coins;
pub mod collect;
pub mod crowd;
pub mod death;
pub mod devices;
pub mod dpd;
pub mod events;
pub mod gateway;
pub mod ground;
pub mod hooks;
pub mod lair;
pub mod later;
pub mod mods;
pub mod monolith;
pub mod objects;
pub mod path;
pub mod plan;
pub mod presence;
pub mod rating;
pub mod record;
pub mod records;
pub mod refusal;
pub mod rooms;
pub mod service;
pub mod shutdown;
pub mod station;
pub mod store;
pub mod timers;
pub mod types;
pub mod vault;
pub mod xp;

use std::sync::LazyLock;

use libretrv_store::{Aabb, AccountId, WorldId};
use serde::Deserialize;

use crate::EntityId;
use crate::data::DataError;

pub use crate::instance::ViewData;
pub use refusal::Refusal;

use crate::DelveKind;

/// data/delves/world.yaml, built into the binary.
const WORLD_YAML: &str = include_str!("../../../../data/delves/world.yaml");
/// data/delves/ground.yaml and fallback_rooms.yaml (D1a), built into the binary.
const GROUND_YAML: &str = include_str!("../../../../data/delves/ground.yaml");
const FALLBACK_ROOMS_YAML: &str = include_str!("../../../../data/delves/fallback_rooms.yaml");
/// data/delves/rooms.yaml (D1c): the dungeon archive's delve rooms, built into the binary.
const ROOMS_YAML: &str = include_str!("../../../../data/delves/rooms.yaml");

/// data/delves/dressing.yaml and the biome rows (D1b), built into the binary.
const DRESSING_YAML: &str = include_str!("../../../../data/delves/dressing.yaml");
const BIOME_YAMLS: [(&str, &str); 25] = [
    (
        "Graveyard",
        include_str!("../../../../data/delves/biomes/Graveyard.yaml"),
    ),
    (
        "Pirate",
        include_str!("../../../../data/delves/biomes/Pirate.yaml"),
    ),
    (
        "Volcano",
        include_str!("../../../../data/delves/biomes/Volcano.yaml"),
    ),
    (
        "Neon",
        include_str!("../../../../data/delves/biomes/Neon.yaml"),
    ),
    (
        "SaurianSwamp",
        include_str!("../../../../data/delves/biomes/SaurianSwamp.yaml"),
    ),
    (
        "Candoria",
        include_str!("../../../../data/delves/biomes/Candoria.yaml"),
    ),
    (
        "FaeWild",
        include_str!("../../../../data/delves/biomes/FaeWild.yaml"),
    ),
    (
        "Outrageous",
        include_str!("../../../../data/delves/biomes/Outrageous.yaml"),
    ),
    (
        "Trovian",
        include_str!("../../../../data/delves/biomes/Trovian.yaml"),
    ),
    (
        "Extreme",
        include_str!("../../../../data/delves/biomes/Extreme.yaml"),
    ),
    (
        "BeeHive",
        include_str!("../../../../data/delves/biomes/BeeHive.yaml"),
    ),
    (
        "Library",
        include_str!("../../../../data/delves/biomes/Library.yaml"),
    ),
    (
        "Amperium",
        include_str!("../../../../data/delves/biomes/Amperium.yaml"),
    ),
    (
        "Toxic",
        include_str!("../../../../data/delves/biomes/Toxic.yaml"),
    ),
    (
        "Terracotta",
        include_str!("../../../../data/delves/biomes/Terracotta.yaml"),
    ),
    (
        "CastleCatastra",
        include_str!("../../../../data/delves/biomes/CastleCatastra.yaml"),
    ),
    (
        "Underwater",
        include_str!("../../../../data/delves/biomes/Underwater.yaml"),
    ),
    (
        "Qbthulhu",
        include_str!("../../../../data/delves/biomes/Qbthulhu.yaml"),
    ),
    (
        "TheDepths",
        include_str!("../../../../data/delves/biomes/TheDepths.yaml"),
    ),
    (
        "Bunfest",
        include_str!("../../../../data/delves/biomes/Bunfest.yaml"),
    ),
    (
        "Thanksgiving",
        include_str!("../../../../data/delves/biomes/Thanksgiving.yaml"),
    ),
    (
        "Sunfest_carys",
        include_str!("../../../../data/delves/biomes/Sunfest_carys.yaml"),
    ),
    (
        "Sunfest_panatea",
        include_str!("../../../../data/delves/biomes/Sunfest_panatea.yaml"),
    ),
    (
        "Sunfest_tysorion",
        include_str!("../../../../data/delves/biomes/Sunfest_tysorion.yaml"),
    ),
    (
        "wolvesDen",
        include_str!("../../../../data/delves/biomes/wolvesDen.yaml"),
    ),
];

/// data/delves/view.yaml (D9), built into the binary.
const VIEW_YAML: &str = include_str!("../../../../data/delves/view.yaml");
/// data/delves/plan.yaml (D2), built into the binary.
const PLAN_YAML: &str = include_str!("../../../../data/delves/plan.yaml");
/// data/delves/path.yaml (D3a).
const PATH_YAML: &str = include_str!("../../../../data/delves/path.yaml");
/// data/delves/mods.yaml (D5b), built into the binary.
const MODS_YAML: &str = include_str!("../../../../data/delves/mods.yaml");
/// data/delves/lair.yaml (D3b).
const LAIR_YAML: &str = include_str!("../../../../data/delves/lair.yaml");
/// data/delves/loot.yaml (D6a).
const LOOT_YAML: &str = include_str!("../../../../data/delves/loot.yaml");
/// data/delves/coins.yaml (D6b).
const COINS_YAML: &str = include_str!("../../../../data/delves/coins.yaml");
/// data/delves/station.yaml (D4).
const STATION_YAML: &str = include_str!("../../../../data/delves/station.yaml");
/// data/delves/run.yaml (D3c).
const RUN_YAML: &str = include_str!("../../../../data/delves/run.yaml");

/// A modifier tag a gateway forces on the run, WORLD_DATA f28 f1 (FACT: the item's 0x3da f1, the
/// gateway's 0x3b4 s1.10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForcedEntry {
    /// The tag (OBSERVED `delve_matchmaker_t2`).
    pub name: String,
    /// Its `KDelveModifierLocation` (FACT; OBSERVED 13 LootTag).
    pub location: i64,
    /// Its `KDelveModifierFrequency` (FACT; OBSERVED 2 Always).
    pub frequency: i64,
}

/// A member's row of WORLD_DATA f28 f3, taken when it queued (gap-1-12 §2.3): the values in the
/// order they travel, which the mode decides (private {Major, Minor}, public {Minor, Major}).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberRow {
    /// The map's key, the member's account.
    pub account: AccountId,
    /// f0: the class it queued with, -1 for no class lock.
    pub class: i64,
    /// f1: a plain varint (DelvePlayerData f9 at entry in public, 0 in private).
    pub plain: u64,
    /// f2: a karma count.
    pub f2: i64,
    /// f3: the other karma count.
    pub f3: i64,
    /// The second f0: the queuing class's power rank.
    pub power_rank: i64,
}

/// What a delve world is made of (plan D0a): the gateway's or the queue's snapshot at launch,
/// which WORLD_DATA f28 carries unchanged for the whole run.
#[derive(Debug, Clone, PartialEq)]
pub struct DelveOrder {
    /// Public or private.
    pub mode: DelveKind,
    /// The start depth (0x3ac f7 of tier 0).
    pub depth: u32,
    /// The start score, f28 f0: 50·depth, a gateway's s15 when its depth was never changed, or the
    /// public group's score (D8).
    pub score: f32,
    /// Max Floors, f28 f7: the gateway's or the sign's 0x3b4 s1.18.
    pub cap: u32,
    /// The private gateway's entity in its hub, f28 f8; `None` (-1) for a public delve or an
    /// admin's.
    pub gateway: Option<EntityId>,
    /// The hub the order came from, f28 f9.
    pub hub: Option<WorldId>,
    /// The creator, f28 f5: the gateway's placer, or the first member queued.
    pub creator: Option<AccountId>,
    /// Who may enter: the party or the group.
    pub members: Vec<AccountId>,
    /// The gateway's forced modifier tags, f28 f1.
    pub forced: Vec<ForcedEntry>,
    /// The members' rows, f28 f3, in queue order.
    pub ratings: Vec<MemberRow>,
    /// f28 f4: 0.5 in a private delve (OBSERVED), the public group's share (D8).
    pub share: f32,
}

impl DelveOrder {
    /// A private order of `members` at `depth`, its creator the first of them, with no gateway:
    /// the score 50·depth, the data's default cap and share, a row per member with no class lock
    /// and no counts (an admin's `/delve`; D7 fills a gateway's).
    #[must_use]
    pub fn private(data: &WorldData, depth: u32, members: Vec<AccountId>) -> Self {
        let ratings = members
            .iter()
            .map(|&account| MemberRow {
                account,
                class: -1,
                plain: 0,
                f2: 0,
                f3: 0,
                power_rank: 0,
            })
            .collect();
        Self {
            mode: DelveKind::Private,
            depth,
            score: data.creation.score_per_depth * depth as f32,
            cap: data.world.cap,
            gateway: None,
            hub: None,
            creator: members.first().copied(),
            members,
            forced: Vec::new(),
            ratings,
            share: data.creation.private_f4,
        }
    }

    /// The world's bounds (plan §1.2): x from `bounds_x_from` to `region_stride`·(cap + 1), y and
    /// z as the data gives.
    #[must_use]
    pub fn bounds(&self, data: &WorldData) -> Aabb {
        let world = &data.world;
        let regions = i32::try_from(self.cap)
            .unwrap_or(i32::MAX)
            .saturating_add(1);
        let east = world.region_stride.saturating_mul(regions);
        Aabb::from_corners(
            [world.bounds_x_from, world.bounds_y[0], world.bounds_z[0]],
            [east, world.bounds_y[1], world.bounds_z[1]],
        )
    }
}

/// What a delve world keeps while it runs: its order, and when its first tier began. Later units
/// add the run's state here (D0b's service model and schedule, D3a's phase).
#[derive(Debug, Clone, PartialEq)]
pub struct Delve {
    order: DelveOrder,
    /// The world's age in seconds when its first tier began, W0 (0x3ac f13/f14/f4 count from it).
    started_at: f64,
    /// Unix milliseconds of the same instant, DelveTierData f0.
    started_ms: i64,
    /// Whether it takes nobody more (D3c closes it at its end).
    closed: bool,
    /// Its delve_service 0x3AC (D0b, [`service`]).
    service: service::DelveService,
    /// Its delayed steps (D0b, [`later`]).
    later: later::Later,
    /// Which entity each player was first sent, for `first_sent` (D0b's stub, plan §1.4).
    pub(crate) sent: std::collections::BTreeSet<(crate::EntityId, crate::SessionId)>,
    /// The tier region each player stands in, for `on_region_enter` (D0b).
    pub(crate) regions: std::collections::BTreeMap<crate::SessionId, u32>,
    /// Its tiers' plans made so far (D2, [`plan::Plans`]).
    pub(crate) plans: plan::Plans,
    /// The kind of each delve prefab born so far, `None` for one the content lacks
    /// ([`births::spawn`]).
    pub(crate) kinds: std::collections::BTreeMap<String, Option<std::sync::Arc<crate::MobKind>>>,
    /// Its path phase's own state: rooms, devices, crowd and presence (D3a, [`path::PathState`]).
    pub(crate) path: path::PathState,
    /// What its modifiers keep (D5b, [`mods::ModsState`]).
    pub(crate) mods: mods::ModsState,
    /// Its lairs' own state: controllers, triggers, bosses and the timers' tracking (D3b,
    /// [`lair::LairState`]).
    pub(crate) lair: lair::LairState,
    /// Its loot's own state: the vaults' pays waiting, the weeks, the karma (D6a,
    /// [`chests::LootState`]).
    pub(crate) loot: chests::LootState,
    /// Its coins: who took which, the pickups' steps waiting (D6b, [`coins::CoinsState`]).
    pub(crate) coins: coins::CoinsState,
    /// What its stations keep of its players: their zones and prompts, the portal entries (D4,
    /// [`station::StationRunState`]).
    pub(crate) station: station::StationRunState,
    /// The shutdown lines told (D3c, [`shutdown::ShutdownState`]).
    pub(crate) shutdown: shutdown::ShutdownState,
    /// The seats' timer rewrite (D3c, [`dpd::DpdState`]).
    pub(crate) dpd: dpd::DpdState,
    /// The world descriptor's zone level and respawn point as the last blob told them (D10: a
    /// late joiner's, [`Delve::descriptor`]); `None` while the entry's stand.
    descriptor: Option<(i32, [i32; 3])>,
}

impl Delve {
    /// A delve of `order` whose first tier began at world age `started_at`, Unix ms `started_ms`,
    /// its service as its entry writes it ([`service::ServiceState::entry`]).
    #[must_use]
    pub fn new(order: DelveOrder, started_at: f64, started_ms: i64) -> Self {
        let state = service::ServiceState::entry(
            &DelveData::builtin().world,
            &order,
            started_at,
            started_ms,
        );
        let plans = plan::Plans::new(plan::Run::of(&order, 0));
        Self {
            order,
            started_at,
            started_ms,
            closed: false,
            service: service::DelveService::new(state),
            later: later::Later::default(),
            sent: std::collections::BTreeSet::new(),
            regions: std::collections::BTreeMap::new(),
            plans,
            kinds: std::collections::BTreeMap::new(),
            path: path::PathState::default(),
            mods: mods::ModsState::default(),
            lair: lair::LairState::default(),
            loot: chests::LootState::default(),
            coins: coins::CoinsState::default(),
            station: station::StationRunState::default(),
            shutdown: shutdown::ShutdownState::default(),
            dpd: dpd::DpdState::default(),
            descriptor: None,
        }
    }

    /// The world descriptor's zone level and respawn point as the last blob told them, and the
    /// world's clock at `now` (D10): what a player joining later is told after its load, its
    /// entry's WORLD_DATA holding the first tier's; `None` while those stand.
    #[must_use]
    pub fn descriptor(&self, now: std::time::Instant) -> Option<(f64, i32, [i32; 3])> {
        let (level, spawn) = self.descriptor?;
        Some((path::world_s(self, now), level, spawn))
    }

    /// This delve with its tiers drawn from `seed`, its world's ([`plan::TierPlan::of`]).
    #[must_use]
    pub fn with_seed(mut self, seed: i64) -> Self {
        self.plans = plan::Plans::new(plan::Run::of(&self.order, seed));
        self
    }

    /// What it keeps of its stations, portals and players (D4).
    #[must_use]
    pub fn station(&self) -> &station::StationRunState {
        &self.station
    }

    /// The run's seed, its world's.
    #[must_use]
    pub fn seed(&self) -> i64 {
        self.plans.run().seed
    }

    /// Its tiers' plans.
    #[must_use]
    pub fn plans(&self) -> &plan::Plans {
        &self.plans
    }

    /// Its tiers' plans, to make one.
    pub fn plans_mut(&mut self) -> &mut plan::Plans {
        &mut self.plans
    }

    /// The depth its players are told now, 0x3AC f7: the current tier's.
    #[must_use]
    pub fn depth(&self) -> i64 {
        self.service.state().scalars.depth
    }

    /// Its delve_service 0x3AC model.
    #[must_use]
    pub fn service(&self) -> &service::DelveService {
        &self.service
    }

    /// Its delve_service 0x3AC model, to change; the tick flushes what changed
    /// (`hooks::flush_service`).
    pub fn service_mut(&mut self) -> &mut service::DelveService {
        &mut self.service
    }

    /// Its delayed steps.
    #[must_use]
    pub fn later(&self) -> &later::Later {
        &self.later
    }

    /// Its delayed steps, to add to.
    pub fn later_mut(&mut self) -> &mut later::Later {
        &mut self.later
    }

    /// Its order.
    #[must_use]
    pub fn order(&self) -> &DelveOrder {
        &self.order
    }

    /// W0, the world's age when its first tier began.
    #[must_use]
    pub fn started_at(&self) -> f64 {
        self.started_at
    }

    /// The blob of zone level `level`, respawn point `spawn` and clock `clock` to every player
    /// (D3b at path end, D4 at a tier start, D6c at a zone change), kept for a late joiner
    /// ([`Delve::descriptor`]).
    pub(crate) fn blob(
        instance: &mut crate::Instance,
        level: i32,
        spawn: [i32; 3],
        clock: f64,
    ) -> Vec<crate::Outgoing> {
        if let Some(delve) = instance.delve.as_mut() {
            delve.descriptor = Some((level, spawn));
        }
        let blob = crate::WorldEvent::Delve(events::DelveEvent::Blob {
            level,
            spawn,
            clock,
        });
        instance.to_all(&blob)
    }

    /// Unix milliseconds of W0.
    #[must_use]
    pub fn started_ms(&self) -> i64 {
        self.started_ms
    }

    /// Sets when its first tier began, and its service to its entry's state from then: the entry
    /// its players get holds it ([`service::DelveService::reset`]).
    pub fn set_started(&mut self, started_at: f64, started_ms: i64) {
        self.started_at = started_at;
        self.started_ms = started_ms;
        let data = &DelveData::builtin().world;
        let state = service::ServiceState::entry(data, &self.order, started_at, started_ms);
        self.service.reset(state);
    }

    /// Whether it is closed.
    #[must_use]
    pub fn closed(&self) -> bool {
        self.closed
    }

    /// Takes nobody more.
    pub fn close(&mut self) {
        self.closed = true;
    }

    /// Whether `account` may enter: a member of an open delve; [`Refusal::Closed`] once closed or
    /// for anyone else of a private one, [`Refusal::PublicRestriction`] for anyone else of a
    /// public one (FACT keys; ours that a member may come back until the close).
    ///
    /// # Errors
    ///
    /// The refusal.
    pub fn admits(&self, account: AccountId) -> Result<(), Refusal> {
        if self.closed {
            return Err(Refusal::Closed);
        }
        if self.order.members.contains(&account) {
            return Ok(());
        }
        Err(match self.order.mode {
            DelveKind::Private | DelveKind::Challenge => Refusal::Closed,
            DelveKind::Public => Refusal::PublicRestriction,
        })
    }
}

/// Every delve data file (`data/delves/`), each unit's under its own field.
#[derive(Debug, Clone, PartialEq)]
pub struct DelveData {
    /// world.yaml (D0a).
    pub world: WorldData,
    /// view.yaml (D9): the column view.
    pub view: ViewData,
    /// plan.yaml (D2).
    pub plan: plan::PlanData,
    /// ground.yaml (D1a).
    pub ground: ground::GroundData,
    /// fallback_rooms.yaml (D1a).
    pub fallback_rooms: ground::fallback::FallbackData,
    /// rooms.yaml (D1c): the dungeon archive's rooms and stamps.
    pub rooms: ground::archive::RoomsData,
    /// path.yaml (D3a).
    pub path: path::PathData,
    /// mods.yaml (D5b): what the modifiers do.
    pub mods: mods::ModsData,
    /// lair.yaml (D3b).
    pub lair: lair::LairData,
    /// loot.yaml (D6a).
    pub loot: chests::LootData,
    /// coins.yaml (D6b).
    pub coins: coins::CoinsData,
    /// station.yaml (D4).
    pub station: station::StationData,
    /// dressing.yaml (D1b).
    pub dressing: ground::dress::DressingData,
    /// `biomes/<key>.yaml` (D1b), one row a biome.
    pub biomes: Vec<ground::dress::BiomeRow>,
    /// run.yaml (D3c): deaths, the shutdown, DelvePlayerData and the experience.
    pub run: dpd::RunData,
}

impl DelveData {
    /// The data files built into the binary.
    ///
    /// # Panics
    ///
    /// Never: [`DelveData::parse`] of them is tested.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<DelveData> =
            LazyLock::new(|| DelveData::parse().expect("built-in delve data"));
        &BUILTIN
    }

    /// The built-in files read.
    ///
    /// # Errors
    ///
    /// A [`DataError`] naming the file that does not parse.
    pub fn parse() -> Result<Self, DataError> {
        let world = serde_norway::from_str(WORLD_YAML)
            .map_err(|error| DataError(format!("delves/world.yaml: {error}")))?;
        let view = serde_norway::from_str(VIEW_YAML)
            .map_err(|error| DataError(format!("delves/view.yaml: {error}")))?;
        let plan = serde_norway::from_str(PLAN_YAML)
            .map_err(|error| DataError(format!("delves/plan.yaml: {error}")))?;
        let ground = serde_norway::from_str(GROUND_YAML)
            .map_err(|error| DataError(format!("delves/ground.yaml: {error}")))?;
        let fallback_rooms = serde_norway::from_str(FALLBACK_ROOMS_YAML)
            .map_err(|error| DataError(format!("delves/fallback_rooms.yaml: {error}")))?;
        let rooms = serde_norway::from_str(ROOMS_YAML)
            .map_err(|error| DataError(format!("delves/rooms.yaml: {error}")))?;
        let path = serde_norway::from_str(PATH_YAML)
            .map_err(|error| DataError(format!("delves/path.yaml: {error}")))?;
        let mods = serde_norway::from_str(MODS_YAML)
            .map_err(|error| DataError(format!("delves/mods.yaml: {error}")))?;
        let lair = serde_norway::from_str(LAIR_YAML)
            .map_err(|error| DataError(format!("delves/lair.yaml: {error}")))?;
        let loot = serde_norway::from_str(LOOT_YAML)
            .map_err(|error| DataError(format!("delves/loot.yaml: {error}")))?;
        let coins = serde_norway::from_str(COINS_YAML)
            .map_err(|error| DataError(format!("delves/coins.yaml: {error}")))?;
        let station = serde_norway::from_str(STATION_YAML)
            .map_err(|error| DataError(format!("delves/station.yaml: {error}")))?;
        let dressing = serde_norway::from_str(DRESSING_YAML)
            .map_err(|error| DataError(format!("delves/dressing.yaml: {error}")))?;
        let run = serde_norway::from_str(RUN_YAML)
            .map_err(|error| DataError(format!("delves/run.yaml: {error}")))?;
        let mut biomes = Vec::with_capacity(BIOME_YAMLS.len());
        for (key, text) in BIOME_YAMLS {
            let row: ground::dress::BiomeRow = serde_norway::from_str(text)
                .map_err(|error| DataError(format!("delves/biomes/{key}.yaml: {error}")))?;
            if row.key != key {
                return Err(DataError(format!(
                    "delves/biomes/{key}.yaml: its key is {}",
                    row.key
                )));
            }
            biomes.push(row);
        }
        Ok(Self {
            world,
            view,
            plan,
            ground,
            fallback_rooms,
            rooms,
            path,
            mods,
            lair,
            loot,
            coins,
            station,
            dressing,
            biomes,
            run,
        })
    }

    /// Every prefab a delve stands a device or a prop as: each kind's own, the path's checkpoint
    /// and monolith, the station and its portal, the lair's props (its NPCs too), the chests,
    /// the vault and its key, the castle plugins' objects, and the deltalith of every deco a tier
    /// can name. The content reads them in (`WorldContent::from_install`) and trvd keeps their
    /// files for the full form, which is the whole prefab (gap-1-2 §2).
    #[must_use]
    pub fn device_prefabs(&self) -> Vec<String> {
        let kinds = devices::DeviceKind::ALL
            .iter()
            .filter_map(|kind| kind.prefab());
        let path = [&self.path.checkpoint.prefab, &self.path.monolith.prefab];
        let station = [&self.station.prefabs.station, &self.station.prefabs.portal];
        let props = (self.lair.props.values()).flat_map(|row| row.npc.iter().chain(&row.prefab));
        let mut prefabs: Vec<String> = (kinds.map(str::to_owned))
            .chain(path.into_iter().chain(station).chain(props).cloned())
            .chain(self.loot.prefabs())
            .chain(self.rooms.objects.keys().cloned())
            .chain((self.plan.every_deco()).map(|deco| self.mods.deltaliths.prefab_of(deco)))
            .collect();
        prefabs.sort_unstable();
        prefabs.dedup();
        prefabs
    }
}

/// data/delves/world.yaml: the delve world (D0a). Its file holds each value's source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct WorldData {
    pub src: String,
    pub world: WorldRow,
    pub timers: Timers,
    pub clock: Clock,
    pub service_defaults: ServiceDefaults,
    pub creation: Creation,
    pub definition: Definition,
    pub scenario: ScenarioRow,
    pub services: Services,
    pub throttle_touch: ThrottleTouch,
}

/// world.yaml `world`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct WorldRow {
    pub wire: i64,
    pub info: WorldInfoFields,
    pub enter_key: String,
    pub display: String,
    pub linger_s: u64,
    pub region_stride: i32,
    pub spawn: [f32; 3],
    pub respawn: [i32; 3],
    pub yaw: f32,
    pub exit_after_ms: [u64; 2],
    pub cap: u32,
    pub members_max: usize,
    pub bounds_y: [i32; 2],
    pub bounds_z: [i32; 2],
    pub bounds_x_from: i32,
}

/// world.yaml `world.info`: NM_WORLD_INFO f5 and f7 of a delve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct WorldInfoFields {
    pub f5: i32,
    pub f7: u32,
}

/// world.yaml `timers`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Timers {
    pub path_s: f64,
    pub boss_s: f64,
    pub shutdown_s: f64,
    pub f4_placeholder_s: f64,
    pub heartbeat_s: f64,
}

/// world.yaml `clock`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Clock {
    pub f1: f64,
    pub base_hour: f64,
    pub s_per_hour: f64,
    pub f4: f64,
}

/// world.yaml `service_defaults`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ServiceDefaults {
    pub f19: (i64, bool, bool, String, String),
    pub f21: f32,
    pub f22: f32,
    pub f11: i64,
    pub f15: bool,
    pub f16: bool,
    pub f18: bool,
    pub rooms_f1: i64,
    pub record: RecordDefaults,
}

/// world.yaml `service_defaults.record`: DelveTierData's.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct RecordDefaults {
    pub f4: i64,
    pub f8: f32,
    pub f10: f32,
}

/// world.yaml `creation`: WORLD_DATA f28's fixed fields.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Creation {
    pub f6: i64,
    pub f10: i64,
    pub private_f4: f32,
    pub score_per_depth: f32,
    pub types: CreationTypes,
}

/// world.yaml `creation.types`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CreationTypes {
    pub public: i64,
    pub private: i64,
}

impl CreationTypes {
    /// The wire value of a delve of `kind`, its `KDelveCreationType` (FACT): WORLD_DATA f28 f2
    /// and 0x3ac f12. A challenge delve's is UNKNOWN (never captured): ours, the private one's.
    #[must_use]
    pub fn of(self, kind: DelveKind) -> i64 {
        match kind {
            DelveKind::Public => self.public,
            DelveKind::Private | DelveKind::Challenge => self.private,
        }
    }
}

/// world.yaml `definition`: the world definition's fixed fields.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Definition {
    pub f1: i64,
    pub f13: bool,
    pub f25: i64,
    pub f19: i64,
    pub f24: [i64; 3],
    pub f27_f0: i64,
}

/// world.yaml `scenario`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ScenarioRow {
    pub name: String,
    pub loot_tables: Vec<String>,
    pub ring_random: bool,
    pub hex: [f32; 2],
    pub f7: [f32; 2],
    pub f9: i64,
    pub jitter: f32,
    pub f21: i64,
    pub f23: bool,
    pub f29: bool,
    pub services: Vec<(String, String)>,
    pub tiers: Vec<String>,
    pub zone: ZoneRow,
}

/// world.yaml `scenario.zone`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ZoneRow {
    pub biome: String,
    pub placement: i64,
    pub count: i64,
    pub lighting: String,
    pub layers: Vec<String>,
    pub colour: u32,
    pub sprite: i64,
    pub on_map: bool,
    pub tags: Vec<String>,
    pub clouds: String,
    pub f22: i64,
    pub key: String,
}

/// world.yaml `services`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Services {
    pub respawn: RespawnService,
    pub delve_service: ServiceComponent,
    pub dropped: Vec<String>,
}

/// world.yaml `services.respawn`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct RespawnService {
    pub component: u64,
    pub rule: i64,
    pub countdown_s: f64,
    pub release: f64,
}

/// world.yaml `services.delve_service`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ServiceComponent {
    pub component: u64,
}

/// world.yaml `throttle_touch`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ThrottleTouch {
    pub private_before_s: f64,
    pub public_before_s: f64,
    pub level: f32,
    pub list_len: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The built-in file reads, and a private order of depth 23 is run 1's (gap-1-12 §2.2): score
    /// 1150, cap 77, share 0.5, its bounds 78 regions east.
    #[test]
    fn the_data_reads_and_an_order_takes_its_defaults() {
        let data = &DelveData::parse().unwrap().world;
        assert_eq!(data.world.wire, 17);
        assert_eq!(data.scenario.loot_tables.len(), 9);
        let order = DelveOrder::private(data, 23, vec![AccountId(7)]);
        assert_eq!(order.score, 1150.0);
        assert_eq!((order.cap, order.share), (77, 0.5));
        assert_eq!(order.creator, Some(AccountId(7)));
        let bounds = order.bounds(data);
        assert_eq!(bounds.min(), [-16, 0, -784]);
        assert_eq!(bounds.max(), [832 * 78, 256, 832]);
        let delve = Delve::new(order, 0.0, 0);
        assert_eq!(delve.admits(AccountId(7)), Ok(()));
        assert_eq!(delve.admits(AccountId(8)), Err(Refusal::Closed));
    }
}
