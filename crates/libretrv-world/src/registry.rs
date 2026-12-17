//! The registry: every loaded instance, which session is in which, and every operation trvd
//! calls on the world.
//!
//! The registry is the one place that changes instances, so it also keeps the invariants that span
//! them: a session and an account are in at most one world, an account's cornerstone is placed in
//! at most one world, every entity id comes from one counter ([`EntityIds`]), and events never
//! leave the instance they concern. Instances are loaded on demand through a [`WorldFactory`]
//! (which supplies terrain and settings) and the store.
//!
//! It also holds each player's health ([`Registry::player_health`]) and keeps each loaded world's
//! PvP and protection switches in force as the store holds them ([`Registry::set_pvp`],
//! [`Registry::set_protection`]). The simulation runs here too: spawned
//! mobs ([`Registry::spawn_mobs`], [`crate::mobs`]), the hits of a strike
//! ([`Registry::strike`], [`crate::combat`]), and the tick that moves the mobs, lands their
//! swings, heals hurt players and regrows worn blocks ([`Registry::tick`], [`crate::wear`]).
//!
//! Every method that touches the store takes `&mut Store`; trvd holds the store behind its mutex
//! and runs the registry off the async runtime (libretrv-store's crate docs), so blocking SQLite
//! calls are fine here. Time is an input: the methods that need it take `now`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use libretrv_content::tables::{DamageInfo, Modifier, SPROUT_KIND};
use libretrv_store::{
    Aabb, AccountId, Actor, AreaId, AuditRecord, ItemRow, NewObject, NewWorld, ObjectId,
    ProfileMeta, ProtectedArea, Store, StoreError, World, WorldId, WorldKind,
};
use serde_json::{Map, Value};
use tracing::{debug, error, info, warn};

use crate::ability_entities::NO_LOOT;
use crate::block::{Block, BlockCatalog};
use crate::class::ClassId;
use crate::columns::{COLUMN_EDGE, material_cell};
use crate::combat::{Dice, EngineMelee, HitKind, RespawnRefusal, Strike, StrikeOutcome};
use crate::content::WorldContent;
use crate::cornerstone::{self, Content, CornerstoneSettings, LOT_DIMS, PlacedCornerstone, Saving};
use crate::cornerstone_file::LotBuild;
use crate::crafting::Crafting;
use crate::error::{CornerstoneRejection, RejectReason, WorldError};
use crate::events::{BlockChange, EntityId, EntityIds, Outgoing, SessionId, WorldEvent};
use crate::garden::{self, GardenEntry};
use crate::geom::{BlockPos, Position, Rotation};
use crate::guard::{EditCause, EditTarget, Protection};
use crate::instance::{
    Arrival, EditApplied, Health, InitialArea, Instance, InstanceConfig, InstanceSetup, Player,
    Sim, StampedCell,
};
use crate::inventory::{ContainerKind, Inventory, InventoryUpdate, QUICK_SLOTS_KEY, Sweep};
use crate::loot::{ItemStack, LootDrop};
use crate::loot_tags::{Drawn, LootTags, RollAt};
use crate::mobs::{MobSeed, MobView};
use crate::new_start::{self, NewStart};
use crate::objects::{ObjectItem, ObjectSpec, ObjectView};
use crate::pads::Pads;
use crate::progress::{Progress, Track};
use crate::provisional;
use crate::stats::{POWER_RANK, Restat, STAT_COUNT};
use crate::terrain::FlatTerrain;
use crate::tower::Portal;
use crate::voxels::{self, VoxelSet};
use crate::wear::BlockTool;
use crate::worldgen::MATERIAL_BITS;
use crate::worlds::{RECIPE_VERSION, Realm, Recipe, TierRefusal, TierWorld, WorldKey, ZoneLevel};

/// What a [`WorldFactory`] is asked to set up.
#[derive(Clone, Copy, Debug)]
pub struct WorldSpec<'a> {
    /// The world's name.
    pub name: &'a str,
    /// Hub, adventure or a run's.
    pub kind: WorldKind,
    /// Its seed.
    pub seed: Option<i64>,
    /// For the adventure world of a tier, its tier, seed and recipe version ([`TierWorld`]), from
    /// which its zones and ground are made.
    pub tier: Option<TierWorld>,
    /// The dungeons an admin placed in it (`libretrv_store::Worlds::place_dungeon`), which its
    /// ground holds ([`crate::AdventureGround::with_placed`]).
    pub placed: &'a [libretrv_store::PlacedDungeonRow],
    /// For a run's world, its rooms on their pads ([`Registry::open_run`]).
    pub pads: Option<&'a Arc<Pads>>,
    /// For a club's world, the version of the template it was made with
    /// ([`crate::club_world::ClubTemplate`]).
    pub club_template: Option<u32>,
    /// For a club's world, its terraformed zones (`libretrv_store::Worlds::terraforms`), which its
    /// template and ground take ([`crate::terraform::zones_of`]).
    pub terraformed: &'a [libretrv_store::TerraformRow],
    /// For a delve's world, its order ([`Registry::open_delve`]), which its ground is grown from.
    pub delve: Option<&'a crate::delves::DelveOrder>,
}

impl<'a> WorldSpec<'a> {
    /// A world of `kind` named `name` with `seed`, of no tier, no dungeon placed, no pads.
    #[must_use]
    pub fn new(name: &'a str, kind: WorldKind, seed: Option<i64>) -> Self {
        Self {
            name,
            kind,
            seed,
            tier: None,
            placed: &[],
            pads: None,
            club_template: None,
            terraformed: &[],
            delve: None,
        }
    }

    /// The stored world `row`, with no dungeon placed: its tier's world or its club template.
    #[must_use]
    pub fn of_row(row: &'a World) -> Self {
        Self {
            tier: TierWorld::of_row(row),
            club_template: row.recipe.filter(|_| row.kind.is_club()),
            ..Self::new(&row.name, row.kind, row.seed)
        }
    }

    /// The adventure world `made`, of a tier or the Sky Realm, named `name`.
    #[must_use]
    pub fn tier(name: &'a str, made: TierWorld) -> Self {
        let seed = Some(i64::from(made.seed));
        Self {
            tier: Some(made),
            ..Self::new(name, made.kind(), seed)
        }
    }
}

/// Supplies the terrain and settings of a world, when it is created and every time it is loaded.
/// It must give the same terrain for the same world every time (see [`crate::TerrainGenerator`]).
pub trait WorldFactory: Send {
    /// Settings and terrain for `spec`.
    fn setup(&self, spec: &WorldSpec<'_>) -> Result<InstanceSetup, WorldError>;
}

impl<F> WorldFactory for F
where
    F: Fn(&WorldSpec<'_>) -> Result<InstanceSetup, WorldError> + Send,
{
    fn setup(&self, spec: &WorldSpec<'_>) -> Result<InstanceSetup, WorldError> {
        self(spec)
    }
}

/// Terrain and settings for one kind of world in [`FlatWorlds`].
#[derive(Clone, Debug, PartialEq)]
pub struct FlatWorldPlan {
    /// Terrain.
    pub terrain: FlatTerrain,
    /// Settings.
    pub config: InstanceConfig,
    /// Protected areas defined when such a world is created.
    pub initial_protection: Vec<InitialArea>,
}

/// The default factory: flat terrain everywhere, a plaza and a protected centre in the hub
/// ([`crate::provisional`]). The seed is not used.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatWorlds {
    /// Hub worlds.
    pub hub: FlatWorldPlan,
    /// Adventure worlds.
    pub adventure: FlatWorldPlan,
}

impl FlatWorlds {
    /// The defaults, with ground and plaza blocks picked from the palette.
    pub fn new(blocks: &BlockCatalog) -> Result<Self, WorldError> {
        let (min, max) = provisional::HUB_PROTECTED_CENTRE;
        Ok(Self {
            hub: FlatWorldPlan {
                terrain: FlatTerrain::hub(blocks)?,
                config: InstanceConfig::hub(),
                initial_protection: vec![InitialArea {
                    bounds: Aabb::from_corners(min, max),
                    label: provisional::HUB_CENTRE_LABEL.into(),
                }],
            },
            adventure: FlatWorldPlan {
                terrain: FlatTerrain::plain(blocks)?,
                config: InstanceConfig::adventure(),
                initial_protection: Vec::new(),
            },
        })
    }
}

impl WorldFactory for FlatWorlds {
    fn setup(&self, spec: &WorldSpec<'_>) -> Result<InstanceSetup, WorldError> {
        let plan = match spec.kind {
            WorldKind::Hub => &self.hub,
            WorldKind::Adventure => &self.adventure,
            other => {
                return Err(WorldError::InvalidConfig(format!(
                    "{other} worlds are not run as instances"
                )));
            }
        };
        Ok(InstanceSetup {
            config: plan.config.clone(),
            generator: Box::new(plan.terrain.clone()),
            initial_protection: plan.initial_protection.clone(),
            initial_objects: Vec::new(),
            geode: None,
        })
    }
}

/// The event bonuses of the worlds' own rules (trvd's calendar, data/events.yaml `bonuses`):
/// none by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bonuses {
    /// A broken ore gives its own item twice (FACT language row "DOUBLE ORE"; ours, the ore's
    /// own item, not its rolls).
    pub double_ore: bool,
    /// Every weekday's bonus is on, a Bonus Week's: a loot roll of some weekdays holds every day
    /// ([`crate::loot_tags::Roll::days`]; WIKI Bonus Bonanza, every Daily Bonus at once).
    pub every_day: bool,
    /// Each player's piñata roll is drawn twice (FACT "DOUBLE PINATA"; ours, two draws).
    pub double_pinata: bool,
    /// A Marketplace listing takes no fee (OBSERVED S1's `auctionlistingfee_free`).
    pub free_listing: bool,
    /// Every kill's and quest's experience +100 % of its base, beside the ExperienceBoost
    /// modifiers (FACT "+100% Base Experience"; OBSERVED tf: no stat row told, server-side).
    pub bonus_xp: bool,
}

/// Registry settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryOptions {
    /// The actor recorded for the server's own audited writes (creating the hub and its protected
    /// centre). Default: [`Actor::server`].
    pub server: Actor,
    /// The name a hub is made with: the first hub's, and a fresh one's that takes over from an
    /// expired one ([`Registry::renew_hub`]), with a number while another world holds it.
    /// Default: [`provisional::HUB_WORLD_NAME`].
    pub hub_name: String,
    /// With a starter class, classes are owned (libretrv-store's class collection): a player owns
    /// the starter from its first join and the classes granted since ([`Registry::grant_class`]),
    /// and switches only to those. `None`, the default, makes every class available.
    pub starter_class: Option<ClassId>,
    /// The base of the seeds an admin's world of a tier gets without a seed of its own
    /// ([`Registry::admin_create_tier_world`], [`TierWorld::seed_for`]). Default 0.
    pub world_seed: u64,
    /// How long a hub or an adventure world lives from its making (trvd's `world.lifetime`):
    /// past it no newcomer goes there, a fresh world takes them, and it goes once its last player
    /// has left ([`Registry::expired`]). `None`, the default, keeps every world.
    pub world_lifetime: Option<std::time::Duration>,
}

impl Default for RegistryOptions {
    fn default() -> Self {
        Self {
            server: Actor::server(),
            hub_name: provisional::HUB_WORLD_NAME.into(),
            starter_class: None,
            world_seed: 0,
            world_lifetime: None,
        }
    }
}

/// Longest in-game name [`Registry::join`] accepts, as libretrv-store's display names.
const MAX_NAME_CHARS: usize = 64;

/// Who joins a world.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerSeed {
    /// The local account (trvd resolves it from the login; never a Glyph id here).
    pub account: AccountId,
    /// In-game name, shown to the other players; `None` uses the account's display name. Like
    /// libretrv-store's display names it must be 1 to 64 characters, not blank, without `@` (never an
    /// email) and without control characters.
    pub name: Option<String>,
    /// The entity id the player gets, when the host chooses it; `None` takes the registry's next
    /// id ([`EntityIds`]). trvd hands entity ids out at the world login, before the player
    /// enters, from a clone of the registry's counter, so the id is known to the entry messages
    /// and unique across worlds. A chosen id must not be 0 nor held by a player present
    /// ([`WorldError::EntityInUse`]); the registry's own ids continue above the highest chosen
    /// one. Keeping chosen ids unique over the registry's lifetime is the host's job.
    pub entity: Option<EntityId>,
    /// The player's base stats, 0x0E field 0 ([`crate::stats`]): with the modifiers of what it has
    /// they make its stats, its maximum health and its health on arrival
    /// ([`Registry::player_health`]), which must come out finite and above 0
    /// ([`WorldError::InvalidMaxHealth`]), and its power rank ([`Registry::power_rank`]).
    /// [`PlayerSeed::new`] gives the client's constructor array
    /// ([`crate::stats::client_base_stats`]); trvd gives its base stats.
    pub base_stats: [f32; STAT_COUNT],
    /// The base maximum health the host named: by [`PlayerSeed::with_max_health`] or as stat 2 of
    /// [`PlayerSeed::with_base_stats`]'s array, the later one winning (trvd names the maximum
    /// its hub entry's players have). With none, stat 2 of [`PlayerSeed::base_stats`] is the
    /// maximum, and the 0 there of [`PlayerSeed::new`] the data's player's
    /// ([`crate::data::Data::player_base_stats`]).
    pub max_health: Option<f64>,
    /// Modifiers the host grants for what the account has beyond the world's knowledge, each
    /// under its own label ([`crate::stats::Source::Bonuses`]; trvd: the collection bonuses of
    /// the collectables its players own, [`crate::stats::collection_modifiers`]). None by
    /// [`PlayerSeed::new`].
    pub bonuses: Vec<Modifier>,
    /// Modifiers of the collectables the player chose for its bar ([`crate::stats::Source::Chosen`];
    /// trvd: [`crate::stats::chosen_modifiers`] of each). None by [`PlayerSeed::new`].
    pub chosen: Vec<Modifier>,
    /// Modifiers of the account's Patron while it lasts ([`crate::stats::Source::Patron`]). None
    /// by [`PlayerSeed::new`].
    pub patron: Vec<Modifier>,
    /// Modifiers of the day's Daily Bonus ([`crate::stats::Source::DailyBonus`]). None by
    /// [`PlayerSeed::new`].
    pub daily_bonus: Vec<Modifier>,
    /// The modifier of its rested pool's step ([`crate::stats::Source::Rested`]). None by
    /// [`PlayerSeed::new`].
    pub rested: Vec<Modifier>,
    /// The buffs of the primary club's fixtures ([`crate::stats::Source::ClubFixtures`]). None by
    /// [`PlayerSeed::new`].
    pub club_fixtures: Vec<Modifier>,
    /// The player's TRV mastery level ([`crate::progress::Mastery`]), whose power rank its stats
    /// hold ([`crate::stats::Source::Mastery`]); 0, none, by [`PlayerSeed::new`].
    pub mastery: u32,
    /// The player's Geode mastery level, whose power rank and Light its stats hold
    /// ([`crate::stats::Source::GeodeMastery`]); 0, none, by [`PlayerSeed::new`].
    pub geode_mastery: u32,
    /// The player's Battle Level, whose BattleFactor its stats hold
    /// ([`crate::stats::Source::PvpMastery`]); 0, none, by [`PlayerSeed::new`].
    pub pvp_mastery: u32,
    /// The account's privilege level ([`Registry::set_privilege`]); 0, a player's, by
    /// [`PlayerSeed::new`].
    pub privilege: i64,
    /// Whether the player receives map columns (trvd: a player with a map-data connection; a
    /// puppet has none).
    pub columns: bool,
    /// The player's progress in its classes ([`crate::progress`]), from the host's records; a
    /// class it lacks starts at [`Progress::START`]. Empty by [`PlayerSeed::new`].
    pub progress: BTreeMap<ClassId, Progress>,
    /// The subclass of each class that has one ([`Registry::set_subclass`]), from the host's
    /// records. None by [`PlayerSeed::new`].
    pub subclasses: BTreeMap<ClassId, ClassId>,
    /// What the player holds ([`crate::inventory`]), from the host's records; the registry keeps
    /// it from then on ([`Registry::inventory`]). [`Inventory::new`], empty, by
    /// [`PlayerSeed::new`].
    pub inventory: Inventory,
    /// What a new player holds: at a join of an account with no stored item at all, each stack
    /// goes into its container's slot, when that is empty, under a new id (trvd: the starter
    /// class's weapon in its class inventory slot and the generic blocks in the build bag).
    /// None by [`PlayerSeed::new`].
    pub starter_items: Vec<(ContainerKind, usize, ItemStack)>,
    /// Whether the player's client still has to load the world it joins: until the host says it
    /// has ([`Registry::client_loaded`]), no mob fights it (trvd: true for a real client, which
    /// shows a loading screen; a puppet loads nothing). False by [`PlayerSeed::new`].
    pub loading: bool,
    /// The player's profession skills and crafting histories ([`crate::crafting`]), from the
    /// host's records. None by [`PlayerSeed::new`].
    pub crafting: Crafting,
}

/// Checks an in-game name; the error does not repeat it, since a name that fails may be an email.
fn check_name(name: &str) -> Result<(), WorldError> {
    let valid = !name.trim().is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.contains('@')
        && !name.chars().any(char::is_control);
    if valid {
        Ok(())
    } else {
        Err(WorldError::InvalidName)
    }
}

impl PlayerSeed {
    /// A seed with the account's display name, the registry's next entity id and the data's
    /// player's maximum health, receiving map columns.
    pub fn new(account: AccountId) -> Self {
        Self {
            account,
            name: None,
            entity: None,
            base_stats: crate::stats::client_base_stats(),
            max_health: None,
            bonuses: Vec::new(),
            chosen: Vec::new(),
            patron: Vec::new(),
            daily_bonus: Vec::new(),
            rested: Vec::new(),
            club_fixtures: Vec::new(),
            mastery: 0,
            geode_mastery: 0,
            pvp_mastery: 0,
            privilege: 0,
            columns: true,
            progress: BTreeMap::new(),
            subclasses: BTreeMap::new(),
            inventory: Inventory::new(),
            starter_items: Vec::new(),
            loading: false,
            crafting: Crafting::default(),
        }
    }

    /// This seed with the player's crafting (see [`PlayerSeed::crafting`]).
    #[must_use]
    pub fn with_crafting(mut self, crafting: Crafting) -> Self {
        self.crafting = crafting;
        self
    }

    /// This seed with a client that loads the world first, or not (see [`PlayerSeed::loading`]).
    #[must_use]
    pub fn with_loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// This seed with the player's progress in its classes (see [`PlayerSeed::progress`]).
    #[must_use]
    pub fn with_progress(mut self, progress: BTreeMap<ClassId, Progress>) -> Self {
        self.progress = progress;
        self
    }

    /// This seed with the subclasses of its classes (see [`PlayerSeed::subclasses`]).
    #[must_use]
    pub fn with_subclasses(mut self, subclasses: BTreeMap<ClassId, ClassId>) -> Self {
        self.subclasses = subclasses;
        self
    }

    /// This seed receiving map columns or not (see [`PlayerSeed::columns`]).
    #[must_use]
    pub fn with_columns(mut self, columns: bool) -> Self {
        self.columns = columns;
        self
    }

    /// This seed with an entity id the host chose (see [`PlayerSeed::entity`]).
    #[must_use]
    pub fn with_entity(mut self, entity: EntityId) -> Self {
        self.entity = Some(entity);
        self
    }

    /// This seed with a base maximum health of `max` (see [`PlayerSeed::max_health`]).
    #[must_use]
    pub fn with_max_health(mut self, max: f64) -> Self {
        self.max_health = Some(max);
        self
    }

    /// This seed with `base` as its base stats, its stat 2 the maximum health (see
    /// [`PlayerSeed::base_stats`], [`PlayerSeed::max_health`]).
    #[must_use]
    pub fn with_base_stats(mut self, base: [f32; STAT_COUNT]) -> Self {
        self.base_stats = base;
        self.max_health = Some(f64::from(base[crate::stats::MAX_HEALTH]));
        self
    }

    /// This seed with `chosen` (see [`PlayerSeed::chosen`]).
    #[must_use]
    pub fn with_chosen(mut self, chosen: Vec<Modifier>) -> Self {
        self.chosen = chosen;
        self
    }

    /// This seed with `bonuses` (see [`PlayerSeed::bonuses`]).
    #[must_use]
    pub fn with_bonuses(mut self, bonuses: Vec<Modifier>) -> Self {
        self.bonuses = bonuses;
        self
    }

    /// This seed with `patron` (see [`PlayerSeed::patron`]).
    #[must_use]
    pub fn with_patron(mut self, patron: Vec<Modifier>) -> Self {
        self.patron = patron;
        self
    }

    /// This seed with `daily_bonus` (see [`PlayerSeed::daily_bonus`]).
    #[must_use]
    pub fn with_daily_bonus(mut self, daily_bonus: Vec<Modifier>) -> Self {
        self.daily_bonus = daily_bonus;
        self
    }

    /// This seed with `rested` (see [`PlayerSeed::rested`]).
    #[must_use]
    pub fn with_rested(mut self, rested: Vec<Modifier>) -> Self {
        self.rested = rested;
        self
    }

    /// This seed with `club_fixtures` (see [`PlayerSeed::club_fixtures`]).
    #[must_use]
    pub fn with_club_fixtures(mut self, club_fixtures: Vec<Modifier>) -> Self {
        self.club_fixtures = club_fixtures;
        self
    }

    /// This seed at TRV mastery `level` (see [`PlayerSeed::mastery`]).
    #[must_use]
    pub fn with_mastery(mut self, level: u32) -> Self {
        self.mastery = level;
        self
    }

    /// This seed at Geode mastery `level` (see [`PlayerSeed::geode_mastery`]).
    #[must_use]
    pub fn with_geode_mastery(mut self, level: u32) -> Self {
        self.geode_mastery = level;
        self
    }

    /// This seed at Battle Level `level` (see [`PlayerSeed::pvp_mastery`]).
    #[must_use]
    pub fn with_pvp_mastery(mut self, level: u32) -> Self {
        self.pvp_mastery = level;
        self
    }

    /// This seed of an account at privilege level `privilege` (see [`PlayerSeed::privilege`]).
    #[must_use]
    pub fn with_privilege(mut self, privilege: i64) -> Self {
        self.privilege = privilege;
        self
    }

    /// This seed holding `inventory` (see [`PlayerSeed::inventory`]).
    #[must_use]
    pub fn with_inventory(mut self, inventory: Inventory) -> Self {
        self.inventory = inventory;
        self
    }

    /// This seed with a base power rank of `base`, stat 25 of [`PlayerSeed::base_stats`]: its
    /// power rank is that and the power rank modifiers of what it has ([`Registry::power_rank`]).
    /// Officially, and in trvd, the base is 0.
    #[must_use]
    pub fn with_base_power_rank(mut self, base: i64) -> Self {
        self.base_stats[POWER_RANK] = base as f32;
        self
    }

    /// This seed with `items` for a new player (see [`PlayerSeed::starter_items`]).
    #[must_use]
    pub fn with_starter_items(mut self, items: Vec<(ContainerKind, usize, ItemStack)>) -> Self {
        self.starter_items = items;
        self
    }
}

/// What a protection switch changed ([`Registry::set_protection`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProtectionSwitch {
    /// Whether the stored switch changed; an unchanged one writes no audit row.
    pub changed: bool,
    /// The sessions whose map columns go to them again, in the variant now in force, queued for
    /// [`Registry::resend_due`]: every player of the world that receives map columns
    /// ([`PlayerSeed::columns`]), in session order, when the switch in force changed and the world
    /// keeps column views ([`InstanceConfig::column_views`], a terrain of map columns); none
    /// otherwise.
    pub resend: Vec<SessionId>,
}

/// Where a player asks to go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorldTarget {
    /// The hub.
    Hub,
    /// A world by id.
    Id(WorldId),
    /// A world by name.
    Name(String),
}

/// The answer to a world-change request: where the player goes. The client's world change is a
/// reconnect to the new world's address (OBSERVED, docs/flows.md section 7), so trvd carries it
/// out as a [`Registry::leave`] at the old world connection's close and a [`Registry::join`] at
/// the new one's entry; [`Registry::transfer`] does both at once, for tools and tests.
#[derive(Clone, Debug, PartialEq)]
pub struct TransferDecision {
    /// The player's session.
    pub session: SessionId,
    /// Its account.
    pub account: AccountId,
    /// The world it is in.
    pub from: WorldId,
    /// The world it goes to (loaded).
    pub to: WorldId,
    /// The target's kind.
    pub kind: WorldKind,
    /// Where the player will appear.
    pub spawn: Position,
}

/// What was written when a player left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SaveSummary {
    /// The cornerstone revision saved on leave, if the player's cornerstone had changed.
    pub cornerstone_revision: Option<u32>,
    /// Edit cells of the world written.
    pub chunks_written: usize,
    /// Slots of the player's inventory written ([`Registry::flush_due`]).
    pub items_written: usize,
}

/// What [`Registry::break_blocks`] did.
#[derive(Debug)]
pub struct BlocksBroken {
    /// Each block's take, in the batch's order, as [`Registry::edit_block`] answers an edit.
    pub taken: Vec<Result<EditApplied, WorldError>>,
    /// What the blocks that went gave, after every take's events: an ore's cube each, and the
    /// others' items in one inventory change.
    pub events: Vec<Outgoing>,
}

/// The result of a leave. The player is gone whatever `saved` says.
#[derive(Debug)]
pub struct Departure {
    /// The world left.
    pub world: WorldId,
    /// The account that left.
    pub account: AccountId,
    /// Events for the players who stay.
    pub events: Vec<Outgoing>,
    /// The writes made on leave. On error the unsaved data stays in memory and the next flush
    /// retries it.
    pub saved: Result<SaveSummary, WorldError>,
}

/// The result of [`Registry::transfer`].
#[derive(Debug)]
pub struct TransferOutcome {
    /// Leaving the old world (its events go to that world's players).
    pub departure: Departure,
    /// Joining the new one (its events go to that world's players, the newcomer included).
    pub events: Vec<Outgoing>,
}

/// The result of placing a cornerstone.
#[derive(Clone, Debug, PartialEq)]
pub struct CornerstonePlacement {
    /// The world it is placed in.
    pub world: WorldId,
    /// Its volume.
    pub volume: Aabb,
    /// The revision it was loaded from, if any.
    pub revision: Option<u32>,
    /// Edited positions restored from the save.
    pub restored: usize,
    /// Saved positions that could not be restored (block gone from the palette, or outside a
    /// smaller volume).
    pub dropped: usize,
    /// Events for every player present, the owner included.
    pub events: Vec<Outgoing>,
}

/// The result of picking up a cornerstone.
#[derive(Clone, Debug, PartialEq)]
pub struct CornerstoneRemoval {
    /// Its volume.
    pub volume: Aabb,
    /// The revision saved before removal, if it had changed.
    pub revision: Option<u32>,
    /// Events for every player present, the owner included.
    pub events: Vec<Outgoing>,
}

/// The result of an admin reset.
#[derive(Clone, Debug, PartialEq)]
pub struct ResetOutcome {
    /// Edited cells the store discarded.
    pub removed_chunks: usize,
    /// Placed objects the store discarded.
    pub removed_objects: usize,
    /// Reverted blocks and removed objects for the world's players (empty when it is not
    /// loaded).
    pub events: Vec<Outgoing>,
}

/// The result of a player's placement of an object ([`Registry::place_object`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectPlacement {
    /// The object, as stored, with the entity id it is shown with when a player was shown it.
    pub object: ObjectView,
    /// [`crate::WorldEvent::ObjectPlaced`] for every player of the world that holds its column,
    /// the placer included.
    pub events: Vec<Outgoing>,
}

/// The result of a player's removal of its object ([`Registry::remove_object`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectRemoval {
    /// The object that went.
    pub object: ObjectView,
    /// [`crate::WorldEvent::ObjectRemoved`] for every player of the world, the remover included.
    pub events: Vec<Outgoing>,
}

/// The result of [`Registry::admin_place_objects`].
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectsPlaced {
    /// The objects placed, in the order asked.
    pub placed: Vec<ObjectView>,
    /// Objects refused: outside the bounds, protected, in a cornerstone, on a cell that holds a
    /// block or an object, past [`crate::MAX_WORLD_OBJECTS`], or a path or rotation that cannot
    /// be stored.
    pub refused: usize,
    /// The objects for every player of the world that holds their columns.
    pub events: Vec<Outgoing>,
}

/// The result of [`Registry::admin_remove_objects`].
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectsRemoved {
    /// The objects removed.
    pub removed: Vec<ObjectView>,
    /// Ids no object of the world has (any more).
    pub missing: usize,
    /// The removals for every player of the world.
    pub events: Vec<Outgoing>,
}

/// Most blocks one [`Registry::admin_stamp`] places; ours. The castle
/// `e_f_castle_01` has 38,292 voxels; 7 of the 966 `e_` blueprints of 103-455 have
/// more than this.
pub const MAX_STAMP_CELLS: usize = 65_536;

/// The result of an admin stamp.
#[derive(Clone, Debug, PartialEq)]
pub struct StampOutcome {
    /// Blocks changed.
    pub changed: usize,
    /// Positions that already held their block.
    pub unchanged: usize,
    /// Positions refused: outside the world's bounds, inside a protected area or a placed
    /// cornerstone, or a block the catalog does not have.
    pub refused: usize,
    /// What each changed position held before, for [`Registry::admin_unstamp`].
    pub previous: Vec<StampedCell>,
    /// The changed blocks for every player of the world, the admin included.
    pub events: Vec<Outgoing>,
}

/// The result of taking a stamp back.
#[derive(Clone, Debug, PartialEq)]
pub struct UnstampOutcome {
    /// Blocks put back as they were before the stamp.
    pub restored: usize,
    /// Positions changed since the stamp, left as they are.
    pub kept: usize,
    /// Earlier blocks the guard refuses now (a protected area or a cornerstone came since).
    pub refused: usize,
    /// The blocks that look different now, for every player of the world.
    pub events: Vec<Outgoing>,
}

/// The result of [`Registry::spawn_mobs`].
#[derive(Clone, Debug, PartialEq)]
pub struct MobsSpawned {
    /// The world they were born in.
    pub world: WorldId,
    /// The mobs, in spawn order.
    pub mobs: Vec<MobView>,
    /// The players told, in session order: their activations go to them
    /// ([`Registry::activate_mobs`]).
    pub told: Vec<SessionId>,
    /// [`crate::WorldEvent::MobSpawned`] per mob for every player of the world.
    pub events: Vec<Outgoing>,
}

/// The result of [`Registry::despawn_mobs`].
#[derive(Clone, Debug, PartialEq)]
pub struct MobsRemoved {
    /// How many mobs went, the dead ones not yet gone among them.
    pub removed: usize,
    /// [`crate::WorldEvent::MobRemoved`] per mob for every player of the world.
    pub events: Vec<Outgoing>,
}

/// The result of [`Registry::kill_mobs`].
#[derive(Clone, Debug, PartialEq)]
pub struct MobsKilled {
    /// The mobs killed.
    pub killed: Vec<KilledMob>,
    /// Their deaths, for those shown them.
    pub events: Vec<Outgoing>,
}

/// A mob an admin killed ([`Registry::kill_mobs`]).
#[derive(Clone, Debug, PartialEq)]
pub struct KilledMob {
    /// The mob.
    pub entity: crate::EntityId,
    /// Its prefab.
    pub prefab: String,
    /// Whether it was a dungeon's boss.
    pub boss: bool,
    /// Where it fell.
    pub position: [f32; 3],
}

/// The result of one hit of the block tool on blocks ([`Registry::hit_blocks`]) or on placed
/// objects ([`Registry::hit_objects`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolHits {
    /// [`crate::WorldEvent::BlockDamaged`] per block or object hit, in the order asked, for every
    /// player of the world, player by player.
    pub events: Vec<Outgoing>,
    /// What the hit wore out, in the order asked: it goes, as the authority's own tally makes it
    /// go (trvd takes a block away with [`Registry::break_block`], an object as its owner's or
    /// an admin's). An object worn out before is worn out still.
    pub worn_out: Vec<BlockPos>,
}

/// What a flush wrote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlushReport {
    /// Edit cells written.
    pub chunks_written: usize,
    /// Cornerstone revisions saved.
    pub cornerstones_saved: usize,
    /// Slots of players' inventories written.
    pub items_written: usize,
}

/// An account's inventory changes not yet written ([`Registry::flush_due`]): each changed slot's
/// latest row by container and slot, `None` once emptied, and the quick slots when they changed.
/// Another registry takes them over with [`Registry::take_unsaved_items`] and
/// [`Registry::carry_unsaved_items`].
#[derive(Debug, Default)]
pub struct UnsavedItems {
    slots: BTreeMap<(u32, u32), Option<ItemRow>>,
    quick_slots: Option<Value>,
    /// Whether the store refused the slots' last write ([`Registry::write_items`]).
    refused: bool,
}

/// Writes `value` into `account`'s profile `extra` under `key` (the quick slots'
/// [`QUICK_SLOTS_KEY`], the cornerstone settings' [`cornerstone::SETTINGS_KEY`]), keeping its other
/// keys.
fn write_extra(
    store: &mut Store,
    account: AccountId,
    key: &str,
    value: Value,
) -> Result<(), WorldError> {
    let mut meta = store
        .profile()
        .load(account)?
        .meta
        .map(|tracked| tracked.value)
        .unwrap_or_default();
    let mut extra = meta
        .extra
        .take()
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Map::new()));
    if let Some(object) = extra.as_object_mut() {
        object.insert(key.to_owned(), value);
    }
    meta.extra = Some(extra);
    store.profile().upsert_profile_meta_local(account, &meta)?;
    Ok(())
}

/// The revision a pick-up's save wrote, if it had changed.
type Saved = Result<Option<u32>, WorldError>;

/// Every loaded instance and the routing between them.
pub struct Registry {
    content: Arc<WorldContent>,
    factory: Box<dyn WorldFactory>,
    options: RegistryOptions,
    instances: BTreeMap<WorldId, Instance>,
    sessions: HashMap<SessionId, WorldId>,
    hub: Option<WorldId>,
    /// Where each placed cornerstone is.
    cornerstone_hosts: BTreeMap<AccountId, WorldId>,
    /// Cornerstone saves that failed when their owner left, by owner and slot; retried by every
    /// flush and used instead of the slot's latest revision if the owner places it first.
    pending_saves: BTreeMap<(AccountId, u8), Saving>,
    /// Where every entity id comes from.
    ids: EntityIds,
    /// The dice of the strikes' critical and double hits, one for every world; the engine's hits
    /// roll their instance's own ([`crate::combat`]).
    dice: Dice,
    /// The community chests loaded so far and their unsaved slots ([`crate::chests`]).
    pub(crate) chests: crate::chests::Chests,
    /// Whether a hit to 0 kills a player, else knocks it out ([`Registry::set_player_death`]).
    deaths: bool,
    /// What a move below the world does ([`Registry::set_void_rescue`]).
    void_rescue: crate::void_rescue::VoidRescue,
    /// The event bonuses on in every world ([`Registry::set_bonuses`]).
    bonuses: Bonuses,
    /// The yearly events' loot on today ([`Registry::set_holiday_loot`]).
    holiday_loot: Arc<[crate::loot_tags::Roll]>,
    /// A lootbox table drawn as one item instead ([`Registry::set_featured`]).
    pub(crate) featured: Option<(String, String)>,
    /// What the event item cleanup takes from a joining player ([`Registry::set_expired`]).
    expired: Arc<crate::inventory::Expired>,
    /// The item carry limits ([`Registry::set_item_limits`]).
    item_limits: crate::item_limits::ItemLimits,
    /// The accounts of a privilege the carry limits pass ([`Registry::set_privilege`]).
    unlimited: BTreeSet<AccountId>,
    /// Each account's carry limit expansions ([`Registry::set_expansions`]).
    expansions: BTreeMap<AccountId, crate::item_limits::Expansions>,
    /// The titles each account owns and wears, as the host says ([`Registry::set_titles`]).
    titles: BTreeMap<AccountId, crate::requirements::HeldTitles>,
    /// Inventory changes not yet written, by account.
    unsaved_items: BTreeMap<AccountId, UnsavedItems>,
    /// Each class's block of the class and gem inventories ([`Registry::set_class_blocks`]).
    class_blocks: BTreeMap<ClassId, usize>,
    /// The new-account start a fresh account is put on ([`Registry::set_new_start`]).
    new_start: Option<NewStart>,
    /// The wall clock: an instant and its Unix milliseconds ([`Registry::set_wall_clock`]).
    wall: Option<(Instant, i64)>,
    /// Whether the wall clock keeps to the system clock ([`Registry::set_system_clock`]).
    wall_system: bool,
    /// The wall clock's second of the tick's last decay sweep ([`Registry::decay`]).
    pub(crate) decayed: Option<i64>,
    /// The wall clock's period of the tick's last garden sweep ([`Registry::tend_gardens`]).
    garden_swept: Option<i64>,
    /// When the last tick ran ([`Registry::tick`]).
    last_tick: Option<Instant>,
    /// Since when each run's world has had no player ([`Registry::end_idle_runs`]).
    vacant: BTreeMap<WorldId, Instant>,
    /// The initial objects of each loaded world whose setup has them, placed anew by a reset.
    initial_objects: BTreeMap<WorldId, Vec<ObjectSpec>>,
    /// The Shadow Tower stations' portals, opening or open, by world and cell
    /// ([`Registry::begin_portal`]).
    portals: BTreeMap<(WorldId, BlockPos), Portal>,
    /// Each account's Loot Collector records, kept while trvd runs ([`crate::deconstruct`]).
    pub(crate) logs: crate::deconstruct::SharedLogs,
    /// The worlds trvd serves, in this registry or another ([`Registry::share_served`]).
    served: ServedWorlds,
    /// The club book, which names each club's world ([`Registry::share_clubs`]).
    pub(crate) clubs: Option<crate::clubs::SharedClubs>,
    /// The Rally of Heroes of each loaded club world (crate::club_heroes).
    pub(crate) rallies: BTreeMap<WorldId, crate::club_heroes::Rally>,
    /// What players did that the host counts and no event carries ([`Registry::take_acts`]).
    acts: Vec<(SessionId, Act)>,
    /// Each world's trading posts in use ([`crate::trade`]).
    pub(crate) posts: BTreeMap<WorldId, crate::trade::Posts>,
    /// The trade ends a removal of a post or a player made, for the host to send as a frame of
    /// their own before the removal's ([`Registry::take_trade_ends`]).
    pub(crate) trade_ends: Vec<Outgoing>,
}

/// A player's act that the host counts and no event carries whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Items of a drop or a credit went into its inventory: the prefab and how many.
    Gained(String, u32),
    /// It threw a piñata, which was born.
    PinataThrown,
    /// A broken piñata's loot was rolled for it.
    PinataLooted,
    /// Its reel landed a catch, a boot too (`crate::fishing`): the catch's prefab.
    Fished(String),
    /// It killed a mob, the kill its own (`Registry::settle_deaths`): the mob's prefab and tags.
    Killed {
        /// The mob's prefab.
        prefab: String,
        /// The mob's tags.
        tags: Vec<String>,
    },
    /// Loot pieces Magic Find tried were dealt to it (`Registry::drop_each`).
    PiecesDealt {
        /// How many.
        pieces: u32,
        /// Those dealt after the last Magic Find raised, when it raised any.
        after_raise: Option<u32>,
    },
    /// An upgrade at the Gem Forge took stats of a gem that counts ([`crate::gems::counts_full`])
    /// to 100 % (`crate::forge`).
    GemStatsFull {
        /// The stats that went to 100 %.
        stats: u32,
        /// Whether the gem's last stat below 100 % went with them.
        whole: bool,
    },
    /// It cleared a floor of a delve at a depth. Nothing notes it before trvd serves the delve
    /// world (type 17), whose floors note it through [`Registry::note_act`].
    DelveCleared {
        /// The delve's kind.
        kind: DelveKind,
        /// The floor's depth.
        depth: u32,
    },
    /// It completed a five-star (rank 5) dungeon, within its time limit or not. Nothing notes it
    /// before trvd serves the five-star dungeons.
    FiveStarCleared {
        /// Whether it beat the time limit (FACT `$Metrics_DungeonsRank5Bonus`, "Rank 5 Dungeons
        /// Completed in Time Limit").
        in_time: bool,
    },
    /// It completed a wave of a five-star dungeon's waves. Nothing notes it before trvd serves
    /// them.
    FiveStarWave {
        /// The wave, from 1.
        wave: u32,
    },
}

/// A delve's kind (FACT, the delve boards' kinds: 0 public, 1 private, 2 challenge).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelveKind {
    /// From the hub's Public Delve Queue.
    Public,
    /// Through a private gateway.
    Private,
    /// The week's Challenge Delve.
    Challenge,
}

/// The worlds trvd serves, each in a registry of its own on a thread of its own: trvd keeps
/// the set and every registry reads it, so that a lobby's portal stays open on a run another
/// registry holds ([`Registry::close_portals`]); and the keepsakes of the worlds stopped idle,
/// which their next load takes back wherever it runs ([`Registry::stop_idle`]). Cheap to clone:
/// the clones share them.
#[derive(Debug, Clone, Default)]
pub struct ServedWorlds {
    served: Arc<std::sync::RwLock<BTreeSet<WorldId>>>,
    kept: Arc<Mutex<BTreeMap<WorldId, crate::instance::Keepsake>>>,
    /// Each account's game day and its finds of the daily loot rolls that day, by item
    /// ([`crate::loot_tags::Roll::daily`]): counted across worlds, forgotten at a restart (ours).
    finds: Arc<Mutex<BTreeMap<AccountId, DayFinds>>>,
}

/// A game day and the finds of the daily loot rolls that day, by item ([`ServedWorlds`]).
type DayFinds = (i64, BTreeMap<String, u32>);

impl ServedWorlds {
    /// `world` is served.
    pub fn insert(&self, world: WorldId) {
        self.write().insert(world);
    }

    /// `world` is no longer served.
    pub fn remove(&self, world: WorldId) {
        self.write().remove(&world);
    }

    /// Whether `world` is served.
    pub fn contains(&self, world: WorldId) -> bool {
        let set = self
            .served
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set.contains(&world)
    }

    /// Whether `world` stopped idle and waits for its next load, which takes back its keepsake
    /// ([`Registry::stop_idle`]).
    pub fn stopped(&self, world: WorldId) -> bool {
        self.kept().contains_key(&world)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, BTreeSet<WorldId>> {
        self.served
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, BTreeMap<WorldId, crate::instance::Keepsake>> {
        (self.kept.lock()).unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `account`'s finds of the daily loot rolls on game `day`, by item.
    pub(crate) fn finds_on(&self, account: AccountId, day: i64) -> BTreeMap<String, u32> {
        let finds = (self.finds.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        let today = finds.get(&account).filter(|(on, _)| *on == day);
        today.map(|(_, found)| found.clone()).unwrap_or_default()
    }

    /// `account` found `item` of a daily loot roll once more on game `day`.
    pub(crate) fn found(&self, account: AccountId, day: i64, item: &str) {
        let mut finds = (self.finds.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        let (on, found) = finds.entry(account).or_default();
        if *on != day {
            (*on, *found) = (day, BTreeMap::new());
        }
        *found.entry(item.to_owned()).or_default() += 1;
    }
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registry")
            .field("hub", &self.hub)
            .field("instances", &self.instances)
            .field("sessions", &self.sessions.len())
            .field("cornerstones", &self.cornerstone_hosts.len())
            .field("pending_saves", &self.pending_saves.len())
            .finish_non_exhaustive()
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        let cells: usize = self.instances.values().map(Instance::unsaved_cells).sum();
        let cornerstones = self
            .instances
            .values()
            .flat_map(Instance::cornerstones)
            .filter(|cornerstone| cornerstone.unsaved)
            .count();
        if cells > 0
            || cornerstones > 0
            || !self.pending_saves.is_empty()
            || !self.unsaved_items.is_empty()
        {
            warn!(
                cells,
                cornerstones,
                pending = self.pending_saves.len(),
                inventories = self.unsaved_items.len(),
                "world registry dropped with unsaved changes; trvd must call flush_all before shutdown"
            );
        }
    }
}

/// Whether a world of `kind` stops once it has been empty for `world.idle_stop` and comes back as
/// it was ([`Registry::stop_idle`]): an adventure world, the Sky Realm, the Shadow Tower's lobby,
/// a tutorial world.
#[must_use]
pub fn stops_idle(kind: WorldKind) -> bool {
    matches!(
        kind,
        WorldKind::Adventure | WorldKind::SkyRealm | WorldKind::TowerLobby | WorldKind::Tutorial
    )
}

/// Whether `world` is past `lifetime` from its making at the Unix second `now`: only a hub, an
/// adventure world, the Sky Realm or a tutorial world expires; the Shadow Tower's lobby and runs
/// do not.
/// `None` keeps every world.
pub fn world_expired(world: &World, lifetime: Option<std::time::Duration>, now: i64) -> bool {
    let Some(lifetime) = lifetime else {
        return false;
    };
    let lifetime = i64::try_from(lifetime.as_secs()).unwrap_or(i64::MAX);
    matches!(
        world.kind,
        WorldKind::Hub | WorldKind::Adventure | WorldKind::SkyRealm | WorldKind::Tutorial
    ) && world.created_at.unix_timestamp().saturating_add(lifetime) <= now
}

/// The Sky Realm's world name (ours, its scenario's name).
pub const SKY_WORLD_NAME: &str = "skyrealm";

/// A tutorial world's name (ours, its world kind).
pub const TUTORIAL_WORLD_NAME: &str = "tutorial";

/// The geode hub's world name (ours, its portal key).
pub const GEODE_HUB_NAME: &str = "geode_hub";

/// `base`, or `base-<n>` with the lowest `n` from 2 whose name no world holds: a world that takes
/// over from an expired one while that one keeps its players and its name.
fn free_name(store: &mut Store, base: &str) -> Result<String, WorldError> {
    let mut name = base.to_owned();
    let mut n = 1;
    while store.worlds().get_by_name(&name)?.is_some() {
        n += 1;
        name = format!("{base}-{n}");
    }
    Ok(name)
}

/// What an overflow world is made beside ([`Registry::overflow_world`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overflow {
    /// The hub logins go to.
    Hub,
    /// The adventure world of a tier.
    Tier(ZoneLevel),
    /// The Sky Realm.
    Sky,
}

/// Whether `suffix` is one or more `-<n>`, as [`free_name`] appends.
fn numbers(suffix: &str) -> bool {
    let mut parts = suffix.split('-');
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    suffix.len() > 1 && parts.next() == Some("") && parts.all(digits)
}

fn require_admin(actor: Actor, action: &'static str) -> Result<(), WorldError> {
    if actor.is_admin() {
        Ok(())
    } else {
        Err(WorldError::AdminRequired { action, actor })
    }
}

/// One audit row about `world` (libretrv-store's target form, `world:<id>`), its note `note` and
/// `counts`.
fn audit_world(
    store: &mut Store,
    actor: Actor,
    action: &str,
    world: WorldId,
    note: Option<&str>,
    counts: &str,
) -> Result<(), WorldError> {
    let target = format!("world:{}", world.0);
    let note = note.map_or_else(|| counts.to_owned(), |note| format!("{note}; {counts}"));
    store.audit().record(
        actor,
        &AuditRecord {
            action,
            target: Some(&target),
            note: Some(&note),
            ..AuditRecord::default()
        },
    )?;
    Ok(())
}

/// Stores `objects`, a world's initial objects ([`InstanceSetup::initial_objects`]), in `world`
/// as objects of the server, not audited: a cell takes one object, of a path the store keeps, and
/// the others are dropped, counted in the log.
fn store_initial_objects(
    store: &mut Store,
    world: WorldId,
    objects: &[ObjectSpec],
) -> Result<Vec<libretrv_store::PlacedObject>, WorldError> {
    let mut cells = HashSet::new();
    let kept: Vec<NewObject> = objects
        .iter()
        .filter(|spec| crate::objects::check_object(&spec.path, spec.rotation).is_ok())
        .filter(|spec| cells.insert(spec.cell))
        .map(|spec| NewObject {
            path: spec.path.clone(),
            pos: spec.cell.to_array(),
            rotation: spec.rotation,
            owner: None,
            item: None,
        })
        .collect();
    let dropped = objects.len() - kept.len();
    if dropped > 0 {
        warn!(world = %world, dropped, "initial objects left out: a path the store does not keep, or a cell another holds");
    }
    let placed = store.objects().place_all(world, &kept, None)?;
    info!(world = %world, placed = placed.len(), "the world's initial objects are placed");
    Ok(placed)
}

/// Puts back, in one placing, each of `world`'s initial objects `objects` that
/// [`store_initial_objects`] keeps whose cell holds no stored object or one of another path (ours:
/// the lobby's stations stand closed at every load), and turns in place one of its path that
/// faces another way (its content's facing changed:
/// `libretrv_content::blueprint::anchor_object_turns`). A server's object of its path in its
/// block column, in a cell no initial object holds, is the same object at its content's former
/// height, and goes (a shrine's stations were raised a cell over their floor before 2026-12).
fn restore_initial_objects(
    store: &mut Store,
    world: WorldId,
    objects: &[ObjectSpec],
) -> Result<(), WorldError> {
    let stored = store.objects().list(world)?;
    let initial: HashSet<[i32; 3]> = objects.iter().map(|spec| spec.cell.to_array()).collect();
    let mut cells = HashSet::new();
    let kept = objects
        .iter()
        .filter(|spec| crate::objects::check_object(&spec.path, spec.rotation).is_ok())
        .filter(|spec| cells.insert(spec.cell));
    let (mut back, mut gone) = (Vec::new(), HashSet::new());
    for spec in kept {
        let held = stored
            .iter()
            .find(|object| object.pos == spec.cell.to_array());
        if let Some(object) = held.filter(|o| o.path.eq_ignore_ascii_case(&spec.path)) {
            if object.rotation != spec.rotation {
                store.objects().turn(object.id, spec.rotation)?;
            }
            continue;
        }
        let BlockPos { x, z, .. } = spec.cell;
        let moved = stored.iter().find(|object| {
            let [ox, _, oz] = object.pos;
            object.owner.is_none()
                && [ox, oz] == [x, z]
                && object.path.eq_ignore_ascii_case(&spec.path)
                && !initial.contains(&object.pos)
        });
        for object in held.into_iter().chain(moved) {
            if gone.insert(object.id) {
                store.objects().remove(object.id)?;
            }
        }
        back.push(spec.clone());
    }
    if !back.is_empty() {
        store_initial_objects(store, world, &back)?;
    }
    Ok(())
}

/// The object at `cell` of `instance`, the world `world`, goes from the store and the world, and
/// one of `path` stands in its cell in its turn, the server's, shown to every player who holds its
/// column. A store that refuses is logged, the object left, or gone.
fn swap(
    store: &mut Store,
    world: WorldId,
    instance: &mut Instance,
    cell: BlockPos,
    path: &str,
) -> Vec<Outgoing> {
    let Some(old) = instance.object_at(cell) else {
        return Vec::new();
    };
    let (id, rotation) = (old.id, old.rotation);
    if let Err(error) = store.objects().remove(id) {
        warn!(world = %world, %error, "an object stays as it was");
        return Vec::new();
    }
    let mut events: Vec<Outgoing> = instance
        .take_object(id)
        .into_iter()
        .flat_map(|(_, e)| e)
        .collect();
    let new = NewObject {
        path: path.to_owned(),
        pos: cell.to_array(),
        rotation,
        owner: None,
        item: None,
    };
    match store.objects().place(world, &new) {
        Ok(placed) => events.extend(instance.add_object(ObjectView::from(placed)).1),
        Err(error) => warn!(world = %world, %error, "an object is gone"),
    }
    events
}

fn persist_class(store: &mut Store, account: AccountId, class: ClassId) -> Result<(), WorldError> {
    let meta = store
        .profile()
        .load(account)?
        .meta
        .map(|tracked| tracked.value)
        .unwrap_or_default();
    store.profile().upsert_profile_meta_local(
        account,
        &ProfileMeta {
            active_class_id: Some(class.0),
            ..meta
        },
    )?;
    Ok(())
}

impl Registry {
    /// A registry with no instance loaded yet; call [`Registry::ensure_hub`] next. Every entity id
    /// it hands out comes from `ids`; a host that draws ids of its own keeps a clone of it, so
    /// that they share one counter.
    pub fn new(
        content: Arc<WorldContent>,
        factory: Box<dyn WorldFactory>,
        options: RegistryOptions,
        ids: EntityIds,
    ) -> Self {
        Self {
            chests: crate::chests::Chests::new(content.chest_slots()),
            content,
            factory,
            options,
            instances: BTreeMap::new(),
            sessions: HashMap::new(),
            hub: None,
            cornerstone_hosts: BTreeMap::new(),
            pending_saves: BTreeMap::new(),
            ids,
            dice: Dice::default(),
            deaths: true,
            void_rescue: crate::void_rescue::VoidRescue::default(),
            bonuses: Bonuses::default(),
            holiday_loot: Arc::from([]),
            featured: None,
            expired: Arc::default(),
            item_limits: crate::item_limits::ItemLimits::default(),
            unlimited: BTreeSet::new(),
            expansions: BTreeMap::new(),
            titles: BTreeMap::new(),
            unsaved_items: BTreeMap::new(),
            class_blocks: BTreeMap::new(),
            new_start: None,
            wall: None,
            wall_system: false,
            decayed: None,
            garden_swept: None,
            last_tick: None,
            vacant: BTreeMap::new(),
            initial_objects: BTreeMap::new(),
            portals: BTreeMap::new(),
            logs: crate::deconstruct::SharedLogs::default(),
            served: ServedWorlds::default(),
            clubs: None,
            rallies: BTreeMap::new(),
            acts: Vec::new(),
            posts: BTreeMap::new(),
            trade_ends: Vec::new(),
        }
    }

    // reads

    /// The shared content tables.
    pub fn content(&self) -> &Arc<WorldContent> {
        &self.content
    }

    /// The content the worlds opened from now on run with, and the registry reads; an open
    /// world keeps the one it was opened with.
    pub fn set_content(&mut self, content: Arc<WorldContent>) {
        self.content = content;
    }

    /// The counter every entity id comes from ([`EntityIds`]): a [`Registry::commit_held`] change
    /// that adds items takes their ids from it.
    pub fn entity_ids(&self) -> &EntityIds {
        &self.ids
    }

    /// A fresh entity id from the registry's counter, for an entity the host keeps itself
    /// (trvd: the entities a class switch rebuilds).
    pub fn next_entity_id(&self) -> EntityId {
        self.ids.next()
    }

    /// The health of the player of `session`; `None` when it is in no world.
    pub fn player_health(&self, session: SessionId) -> Option<Health> {
        let (_, instance) = self.located(session).ok()?;
        instance.sim.health(session)
    }

    /// The fuel pools of the player of `session`, by rising type ([`crate::fuel`]); empty when it
    /// is in no world.
    pub fn fuel(&self, session: SessionId) -> Vec<(u32, crate::fuel::Pool)> {
        let Ok((_, instance)) = self.located(session) else {
            return Vec::new();
        };
        let entity = instance.player_state(session).map(|player| player.entity);
        entity.map_or_else(Vec::new, |entity| instance.sim.fuel.of(entity).collect())
    }

    /// The entity id the placed object `id` of `world` is shown with ([`ObjectView::entity`]): the
    /// one drawn from the registry's counter when a player was first shown it, else drawn now,
    /// then the same while the object stands; its removal carries it
    /// ([`crate::WorldEvent::ObjectRemoved`]). `None` when the world is not loaded or holds no
    /// such object.
    pub fn object_entity(&mut self, world: WorldId, id: ObjectId) -> Option<EntityId> {
        self.instances.get_mut(&world)?.object_entity(id)
    }

    /// The hub, once [`Registry::ensure_hub`] has run.
    pub fn hub(&self) -> Option<WorldId> {
        self.hub
    }

    /// Keeps the accounts' Loot Collector records in `logs`, shared with trvd's other
    /// registries (one a world), so that they follow a player to another world.
    pub fn share_logs(&mut self, logs: crate::deconstruct::SharedLogs) {
        self.logs = logs;
    }

    /// Reads which worlds trvd serves from `served`, besides those loaded here.
    pub fn share_served(&mut self, served: ServedWorlds) {
        self.served = served;
    }

    /// A player goes into the run's world `run` loaded here through a portal of another
    /// registry's lobby ([`Registry::join_portal`]), or into the club's world `run`: it gets a
    /// fresh `linger`.
    pub fn keep_run(&mut self, run: WorldId) {
        self.vacant.remove(&run);
    }

    /// Reads which club each club's world is of from `clubs`, trvd's one club book.
    pub fn share_clubs(&mut self, clubs: crate::clubs::SharedClubs) {
        self.clubs = Some(clubs);
    }

    /// What the club's world `row` builds by: its live club, the book and its template's zone
    /// grid, with its terraformed zones `terraformed`; `None` for any other world, or one whose
    /// club or template is gone (it then keeps the rules of a world of no club, as its
    /// definition, naming no club, tells the client).
    fn club_world_rights(
        &self,
        row: &World,
        terraformed: &[libretrv_store::TerraformRow],
    ) -> Option<crate::instance::ClubWorld> {
        if !row.kind.is_club() {
            return None;
        }
        let book = self.clubs.as_ref()?;
        let club = self.club_of_world(row.id)?;
        let data = self.content.data.clubs();
        let vault = row.kind == WorldKind::VaultClub;
        let template =
            crate::club_world::ClubTemplate::of(data, row.recipe.unwrap_or_default(), vault);
        let template = template
            .inspect_err(
                |error| warn!(world = %row.id, %error, "a club's world without its template"),
            )
            .ok()?
            .with_terraformed(crate::terraform::zones_of(terraformed));
        Some(crate::instance::ClubWorld {
            club,
            book: Arc::clone(book),
            zones: template.zone_grid(club),
            template,
            chests: [self.ids.next(), self.ids.next()],
            services: std::array::from_fn(|_| self.ids.next()),
        })
    }

    /// The live club whose world `world` is.
    fn club_of_world(&self, world: WorldId) -> Option<crate::clubs::ClubId> {
        let book = self.clubs.as_ref()?.read();
        let book = book.unwrap_or_else(std::sync::PoisonError::into_inner);
        book.club_of_world(world)
    }

    /// Makes `hub` the hub logins and the way home go to, loaded here or not: trvd runs each
    /// world in a registry of its own, the hub's marked in it, and a fresh hub's made after the
    /// expired one ([`Registry::renew_hub`]); `None` once another hub took over, so that the
    /// expired one ends when its last player left ([`Registry::end_expired_worlds`]).
    pub fn set_hub(&mut self, hub: Option<WorldId>) {
        self.hub = hub;
    }

    /// A loaded instance.
    pub fn instance(&self, world: WorldId) -> Option<&Instance> {
        self.instances.get(&world)
    }

    /// Every loaded instance, by world id.
    pub fn instances(&self) -> impl Iterator<Item = &Instance> {
        self.instances.values()
    }

    /// The world a session is in.
    pub fn world_of(&self, session: SessionId) -> Option<WorldId> {
        self.sessions.get(&session).copied()
    }

    /// The world an account is in.
    pub fn world_of_account(&self, account: AccountId) -> Option<WorldId> {
        self.instances
            .values()
            .find(|instance| instance.has_account(account))
            .map(Instance::id)
    }

    /// Number of sessions in any world.
    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    /// What `session`'s player holds ([`crate::inventory`]); `None` when it is in no world. It
    /// comes with the player's seed ([`PlayerSeed::inventory`]) and goes with it from world to
    /// world.
    pub fn inventory(&self, session: SessionId) -> Option<&Inventory> {
        self.player(session).map(|player| &player.inventory)
    }

    /// What reached or left each player's bag since the last call
    /// ([`crate::inventory::Inventory::take_report`]): the one account of its items, which trvd's
    /// world host reads after each job with the job's cause; what a player brings to its join is
    /// none of it. Players whose bags did not change are left out.
    pub fn take_bag_reports(&mut self) -> Vec<(SessionId, crate::inventory::BagReport)> {
        let mut reports = Vec::new();
        for (&session, world) in &self.sessions {
            let instance = self.instances.get_mut(world);
            let Some(player) = instance.and_then(|instance| instance.player_mut(session)) else {
                continue;
            };
            let report = player.inventory.take_report();
            if !report.is_empty() {
                reports.push((session, report));
            }
        }
        reports
    }

    /// Hands `used`, the items used on grant a report of `session`'s player's bag had, back to its
    /// next report, unused yet (`crate::used_on_grant`); nothing for a player in no world.
    pub fn keep_used(&mut self, session: SessionId, used: Vec<crate::loot::ItemStack>) {
        if let Some(player) = self.player_mut(session) {
            player.inventory.keep_used(used);
        }
    }

    /// Puts each account the registry loads holding nothing on `start`
    /// ([`crate::new_start`], [`Registry::on_new_start`]); `None`, the default, keeps every
    /// account on the older start (the seed's layout and starter items).
    pub fn set_new_start(&mut self, start: Option<NewStart>) {
        self.new_start = start;
    }

    /// `session`'s player, when it is in a world.
    pub fn set_class_blocks(&mut self, blocks: BTreeMap<ClassId, usize>) {
        for instance in self.instances.values_mut() {
            instance.set_class_numbers(blocks.clone());
        }
        self.class_blocks = blocks;
    }

    /// Sets the wall clock, by which the crafting histories reset ([`crate::crafting`]): `at` is
    /// `unix_ms`, Unix milliseconds (trvd: the system clock when its host starts). Until it is
    /// set the registry's time stands at the Unix epoch, and no history resets.
    pub fn set_wall_clock(&mut self, at: Instant, unix_ms: i64) {
        self.wall = Some((at, unix_ms));
        self.wall_system = false;
    }

    /// Sets the wall clock to the system clock, `unix_ms` at `at`, which it then keeps to
    /// ([`Registry::follow_system_clock`]).
    pub fn set_system_clock(&mut self, at: Instant, unix_ms: i64) {
        self.set_wall_clock(at, unix_ms);
        self.wall_system = true;
    }

    /// Moves a wall clock set to the system clock ([`Registry::set_system_clock`]) to it again,
    /// `unix_ms` at `now`, once the two are more than a second apart: an [`Instant`] stands still
    /// while the machine sleeps, and the system clock runs on.
    pub fn follow_system_clock(&mut self, now: Instant, unix_ms: i64) {
        if self.wall_system && (self.wall_ms(now) - unix_ms).abs() > 1000 {
            self.wall = Some((now, unix_ms));
        }
    }

    /// The acts noted since the last call, in order ([`Act`]).
    pub fn take_acts(&mut self) -> Vec<(SessionId, Act)> {
        std::mem::take(&mut self.acts)
    }

    /// The biome of the zone `session`'s player stands in, on an adventure ground; `None`
    /// elsewhere (the hub, a club world, a cornerstone's).
    #[must_use]
    pub fn biome_of(&self, session: SessionId) -> Option<crate::worlds::Biome> {
        let instance = self.instance(self.world_of(session)?)?;
        let at = instance.player_state(session)?.position;
        let zone = instance.sim.zone_at([at.x, at.y, at.z])?;
        Some(zone.biome)
    }

    /// The trade ends that a removal of a post or a player made since the last call: a leave, a
    /// world change, a cornerstone picked up or moved, an admin's removal or reset
    /// ([`crate::trade`]). The host sends them as a frame of their own before the removal's
    /// events, since the client's trade window reads its post with no null check.
    pub fn take_trade_ends(&mut self) -> Vec<Outgoing> {
        std::mem::take(&mut self.trade_ends)
    }

    /// The dungeons cleared in every world since the last call, by world, kit name and class:
    /// one each per clear, whoever it paid (trvd's telemetry). A world keeps at most 64.
    pub fn take_dungeon_clears(&mut self) -> Vec<(WorldId, String, crate::dungeons::KitClass)> {
        let mut clears = Vec::new();
        for instance in self.instances.values_mut() {
            let world = instance.id();
            let taken = instance.take_dungeon_clears().into_iter();
            clears.extend(taken.map(|(kit, class)| (world, kit, class)));
        }
        clears
    }

    /// What each club's world's garden did since the last call (crate::club_garden): its world,
    /// its club and the news.
    pub fn take_garden_news(
        &mut self,
    ) -> Vec<(
        WorldId,
        crate::clubs::ClubId,
        crate::club_garden::GardenNews,
    )> {
        let worlds = self.instances.iter_mut();
        let news = worlds.filter_map(|(&world, instance)| {
            let (club, news) = instance.take_garden_news()?;
            Some((world, club, news))
        });
        news.collect()
    }

    /// `session`'s player's client asks at `now` of the club garden plant whose upkeep entity is
    /// `entity` (`TouchGardening`; `Instance::touch_club_plant`). Whether its record changed.
    pub fn touch_gardening(&mut self, session: SessionId, entity: EntityId, now: Instant) -> bool {
        let wall = self.wall_ms(now);
        let instance = self.located_mut(session);
        instance.is_ok_and(|instance| instance.touch_club_plant(session, entity, wall))
    }

    /// Notes `session`'s player's `act` for [`Registry::take_acts`].
    pub fn note_act(&mut self, session: SessionId, act: Act) {
        self.acts.push((session, act));
    }

    /// The wall clock's Unix milliseconds at `now`; 0 without one.
    pub fn wall_ms(&self, now: Instant) -> i64 {
        let Some((at, unix_ms)) = self.wall else {
            return 0;
        };
        let ms = |later: Instant, earlier| {
            i64::try_from(later.saturating_duration_since(earlier).as_millis()).unwrap_or(i64::MAX)
        };
        unix_ms + ms(now, at) - ms(at, now)
    }

    /// The class number of `class`, its block of the class and gem inventories
    /// ([`Registry::set_class_blocks`]).
    pub(crate) fn class_block(&self, class: ClassId) -> usize {
        self.class_blocks
            .get(&class)
            .copied()
            .unwrap_or(class.0 as usize)
    }

    /// `session`'s player, to change.
    pub(crate) fn player_mut(&mut self, session: SessionId) -> Option<&mut Player> {
        let world = self.world_of(session)?;
        self.instances.get_mut(&world)?.player_mut(session)
    }

    pub(crate) fn player(&self, session: SessionId) -> Option<&Player> {
        let (_, instance) = self.located(session).ok()?;
        instance.player_state(session)
    }

    /// The loaded instance of `world`, to change.
    pub(crate) fn instance_mut(&mut self, world: WorldId) -> Option<&mut Instance> {
        self.instances.get_mut(&world)
    }

    pub(crate) fn located(&self, session: SessionId) -> Result<(WorldId, &Instance), WorldError> {
        let world = self
            .world_of(session)
            .ok_or(WorldError::UnknownSession(session))?;
        let instance = self
            .instances
            .get(&world)
            .ok_or(WorldError::UnknownSession(session))?;
        Ok((world, instance))
    }

    pub(crate) fn located_mut(&mut self, session: SessionId) -> Result<&mut Instance, WorldError> {
        let world = self
            .world_of(session)
            .ok_or(WorldError::UnknownSession(session))?;
        self.instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownSession(session))
    }

    fn account_in(&self, session: SessionId) -> Result<(WorldId, AccountId), WorldError> {
        let (world, instance) = self.located(session)?;
        let account = instance
            .player_state(session)
            .map(|player| player.account)
            .ok_or(WorldError::UnknownSession(session))?;
        Ok((world, account))
    }

    // worlds

    /// Loads the hub, the store's newest (the one that took over from the expired ones), creating
    /// it on first start, named after [`RegistryOptions::hub_name`], with the factory's initial
    /// protected areas, audited with [`RegistryOptions::server`]; they are added once per hub, as
    /// the audit log tells, so an area an admin removed stays removed.
    pub fn ensure_hub(&mut self, store: &mut Store) -> Result<WorldId, WorldError> {
        let world = match store.worlds().newest_of_kind(WorldKind::Hub)? {
            Some(world) => {
                self.define_initial_areas_once(store, &world)?;
                world
            }
            None => {
                let name = free_name(store, &self.options.hub_name)?;
                let actor = self.options.server;
                self.create(store, actor, &WorldSpec::new(&name, WorldKind::Hub, None))?
            }
        };
        self.load(store, world.id)?;
        self.hub = Some(world.id);
        Ok(world.id)
    }

    /// Before [`Registry::ensure_hub`] at startup: the store's newest hub, named after
    /// [`RegistryOptions::hub_name`] with numbers appended ("hub-2-2-2", as renewals named hubs
    /// when each took the name of the one before), takes the plain name back while no world holds
    /// it, audited as `world.rename`. One that has expired at the Unix second `now` keeps its
    /// name, so the fresh hub that takes over from it gets the plain one. Returns the hub renamed.
    pub fn restore_hub_name(
        &mut self,
        store: &mut Store,
        now: i64,
    ) -> Result<Option<WorldId>, WorldError> {
        let base = self.options.hub_name.clone();
        let Some(hub) = store.worlds().newest_of_kind(WorldKind::Hub)? else {
            return Ok(None);
        };
        let numbered = hub.name.strip_prefix(base.as_str()).is_some_and(numbers);
        if !numbered || self.expired(&hub, now) || store.worlds().get_by_name(&base)?.is_some() {
            return Ok(None);
        }
        store.worlds().rename(self.options.server, hub.id, &base)?;
        info!(world = %hub.id, from = %hub.name, to = %base, "the hub takes its plain name back");
        Ok(Some(hub.id))
    }

    /// Defines the factory's initial protected areas of an existing world unless any protected
    /// area was ever defined for it (an audited `world.protect` row names it, or one exists).
    fn define_initial_areas_once(
        &mut self,
        store: &mut Store,
        world: &World,
    ) -> Result<(), WorldError> {
        // libretrv-store's audit targets name worlds as `world:<id>` (its audit module docs).
        let target = format!("world:{}", world.id.0);
        // A hub that took over from an expired one has its areas from it (Registry::renew).
        let protected_before =
            store
                .audit()
                .tail(usize::MAX, Some("world."))?
                .iter()
                .any(|entry| {
                    matches!(entry.action.as_str(), "world.protect" | "world.renew")
                        && entry.target.as_deref() == Some(target.as_str())
                });
        if protected_before || !store.worlds().protected_areas(world.id)?.is_empty() {
            return Ok(());
        }
        let setup = self.factory.setup(&WorldSpec::of_row(world))?;
        let actor = self.options.server;
        for area in &setup.initial_protection {
            let id = store
                .worlds()
                .protect(actor, world.id, area.bounds, Some(&area.label))?;
            info!(
                world = %world.id,
                area = %id,
                bounds = %area.bounds,
                "the world had never had a protected area; its initial one is defined (once)"
            );
        }
        Ok(())
    }

    fn create(
        &mut self,
        store: &mut Store,
        actor: Actor,
        spec: &WorldSpec<'_>,
    ) -> Result<World, WorldError> {
        if let Some(tier) = spec.tier {
            tier.recipe()?.validate()?;
        }
        let setup = self.factory.setup(spec)?;
        self.create_with(store, actor, spec, &setup)
    }

    /// Creates the store's row of `spec`'s world, made of `setup`, and its initial protected areas.
    fn create_with(
        &mut self,
        store: &mut Store,
        actor: Actor,
        spec: &WorldSpec<'_>,
        setup: &InstanceSetup,
    ) -> Result<World, WorldError> {
        // A club's world comes with its club (libretrv_store::Clubs::create), and is loaded by
        // Registry::club_world.
        if spec.kind == WorldKind::Cornerstone || spec.kind.is_club() {
            return Err(WorldError::InvalidConfig(format!(
                "{} worlds are not run as instances",
                spec.kind
            )));
        }
        setup.config.validate()?;
        let world = store.worlds().create(
            actor,
            &NewWorld {
                name: spec.name.to_owned(),
                kind: spec.kind,
                seed: spec.seed,
                profile_id: Some(setup.generator.profile_id()),
                tier: spec.tier.and_then(|tier| tier.stored_tier()),
                recipe: spec.tier.and_then(|tier| tier.stored_recipe()),
            },
        )?;
        for area in &setup.initial_protection {
            if let Err(err) =
                store
                    .worlds()
                    .protect(actor, world.id, area.bounds, Some(&area.label))
            {
                error!(
                    world = %world.id,
                    error = %err,
                    "world created without its initial protected area; define it with trvctl world protect"
                );
                return Err(err.into());
            }
        }
        info!(world = %world.id, name = %world.name, kind = %world.kind, %actor, "world created");
        Ok(world)
    }

    /// Creates a world for gameplay (an adventure world behind a portal), audited with
    /// [`RegistryOptions::server`]. It is loaded when a player first goes there.
    pub fn create_world(
        &mut self,
        store: &mut Store,
        name: &str,
        kind: WorldKind,
        seed: Option<i64>,
    ) -> Result<World, WorldError> {
        let actor = self.options.server;
        self.create(store, actor, &WorldSpec::new(name, kind, seed))
    }

    /// `trvctl world create`: like [`Registry::create_world`], audited with the admin actor.
    pub fn admin_create_world(
        &mut self,
        store: &mut Store,
        actor: Actor,
        name: &str,
        kind: WorldKind,
        seed: Option<i64>,
    ) -> Result<World, WorldError> {
        require_admin(actor, "world.create")?;
        self.create(store, actor, &WorldSpec::new(name, kind, seed))
    }

    /// The adventure world of `tier`, loaded: the newest the store holds unless it expired at the
    /// Unix second `now` ([`Registry::expired`]), else one made now from the newest recipe and
    /// `seed` ([`ZoneLevel::world_name`]), keeping an expired one's switches and areas.
    pub fn tier_world(
        &mut self,
        store: &mut Store,
        tier: ZoneLevel,
        now: i64,
        seed: u32,
    ) -> Result<WorldId, WorldError> {
        let newest = store.worlds().by_tier(tier.get())?;
        let world = match newest {
            Some(world) if !self.expired(&world, now) => world.id,
            previous => {
                let made = TierWorld::new(tier, seed);
                let name = free_name(store, &tier.world_name())?;
                let spec = WorldSpec::tier(&name, made);
                let world = self.renew(store, &spec, previous.as_ref())?.id;
                self.drop_stopped(store, previous.as_ref());
                world
            }
        };
        self.load(store, world)?;
        Ok(world)
    }

    /// The Sky Realm, loaded: the newest the store holds unless it expired at the Unix second
    /// `now` ([`Registry::expired`]), else one made now from the newest sky recipe and `seed`
    /// ([`TierWorld::sky`]), named `skyrealm` (with a number while an expired one keeps the
    /// name), keeping an expired one's switches and areas, as [`Registry::tier_world`] does.
    pub fn sky_world(
        &mut self,
        store: &mut Store,
        now: i64,
        seed: u32,
    ) -> Result<WorldId, WorldError> {
        let newest = store.worlds().newest_of_kind(WorldKind::SkyRealm)?;
        let world = match newest {
            Some(world) if !self.expired(&world, now) => world.id,
            previous => {
                let name = free_name(store, SKY_WORLD_NAME)?;
                let spec = WorldSpec::tier(&name, TierWorld::sky(seed));
                let world = self.renew(store, &spec, previous.as_ref())?.id;
                self.drop_stopped(store, previous.as_ref());
                world
            }
        };
        self.load(store, world)?;
        Ok(world)
    }

    /// The adventure2 world `key` of `level`, loaded: the newest the store holds unless it expired
    /// at the Unix second `now`, else one made now from the newest adventure2 recipe and `seed`
    /// ([`TierWorld::adventure2`]), named `<key>-<level>` (with a number while another keeps the
    /// name), keeping an expired one's switches and areas, as [`Registry::sky_world`] does.
    pub fn adventure2_world(
        &mut self,
        store: &mut Store,
        key: WorldKey,
        level: ZoneLevel,
        now: i64,
        seed: u32,
    ) -> Result<WorldId, WorldError> {
        let of_level = |world: &World| {
            let made = TierWorld::of_row(world);
            !world.overflow
                && made
                    .is_some_and(|made| made.realm == Realm::Adventure2(key) && made.tier == level)
        };
        let newest = (store.worlds().list()?.into_iter())
            .filter(of_level)
            .max_by_key(|world| world.id);
        let world = match newest {
            Some(world) if !self.expired(&world, now) => world.id,
            previous => {
                let name = free_name(store, &crate::worlds::adventure2::world_name(key, level))?;
                let spec = WorldSpec::tier(&name, TierWorld::adventure2(key, level, seed));
                let world = self.renew(store, &spec, previous.as_ref())?.id;
                self.drop_stopped(store, previous.as_ref());
                world
            }
        };
        self.load(store, world)?;
        Ok(world)
    }

    /// A tutorial world, loaded: the newest the store holds unless it expired at the Unix second
    /// `now` ([`Registry::expired`]) or `fresh` asks for another (trvd's: the newest is full),
    /// else one made now from the newest tutorial recipe and `seed` ([`TierWorld::tutorial`]),
    /// named `tutorial` (with a number while another world holds the name). An expired one goes
    /// as an expired adventure world does; a full one stays for its players.
    pub fn tutorial_world(
        &mut self,
        store: &mut Store,
        now: i64,
        seed: u32,
        fresh: bool,
    ) -> Result<WorldId, WorldError> {
        let newest = store.worlds().newest_of_kind(WorldKind::Tutorial)?;
        let world = match newest {
            Some(world) if !fresh && !self.expired(&world, now) => world.id,
            previous => {
                let name = free_name(store, TUTORIAL_WORLD_NAME)?;
                let spec = WorldSpec::tier(&name, TierWorld::tutorial(seed));
                let expired = previous.filter(|world| self.expired(world, now));
                let world = self.renew(store, &spec, expired.as_ref())?.id;
                self.drop_stopped(store, expired.as_ref());
                world
            }
        };
        self.load(store, world)?;
        Ok(world)
    }

    /// The expired `previous` a fresh world took over from goes with its rows, as an expired world
    /// does once empty ([`Registry::end_expired_worlds`]), when no registry serves it: one stopped
    /// idle ([`Registry::stop_idle`]).
    fn drop_stopped(&mut self, store: &mut Store, previous: Option<&World>) {
        let Some(previous) = previous else {
            return;
        };
        let world = previous.id;
        if !self.instances.contains_key(&world) && !self.served.contains(world) {
            self.drop_world(store, world);
            info!(world = %world, "an expired world stopped idle ended");
        }
    }

    /// Whether `world` is past [`RegistryOptions::world_lifetime`] at the Unix second `now`
    /// ([`world_expired`]).
    pub fn expired(&self, world: &World, now: i64) -> bool {
        world_expired(world, self.options.world_lifetime, now)
    }

    /// Sets [`RegistryOptions::world_lifetime`].
    pub fn set_world_lifetime(&mut self, lifetime: Option<std::time::Duration>) {
        self.options.world_lifetime = lifetime;
    }

    /// The hub that logins and the way home go to, made anew when it has expired at the Unix
    /// second `now` ([`Registry::expired`]): a hub named after [`RegistryOptions::hub_name`]
    /// (with a number while an expired one keeps that name), with its PvP and protection
    /// switches and its protected areas (audited as `world.renew`), loaded. The expired hub keeps its
    /// players until they leave ([`Registry::end_expired_worlds`]). Returns the new hub, or
    /// `None` when the hub is live.
    pub fn renew_hub(
        &mut self,
        store: &mut Store,
        now: i64,
    ) -> Result<Option<WorldId>, WorldError> {
        let Some(hub) = self.hub else {
            return Err(WorldError::NoHub);
        };
        let previous = store
            .worlds()
            .get(hub)?
            .ok_or(WorldError::UnknownWorld(hub))?;
        if !self.expired(&previous, now) {
            return Ok(None);
        }
        let name = free_name(store, &self.options.hub_name)?;
        let spec = WorldSpec::new(&name, WorldKind::Hub, None);
        let world = self.renew(store, &spec, Some(&previous))?.id;
        self.load(store, world)?;
        self.hub = Some(world);
        info!(world = %world, expired = %hub, "the hub expired; a new one takes the logins");
        Ok(Some(world))
    }

    /// A world made now beside `beside`, the live world of its kind that is full (trvd's players'
    /// cap, the owner's 64 a world): a hub named after [`RegistryOptions::hub_name`], a world of the
    /// tier or a Sky Realm, with a number while another world holds the name, made from `seed`, with
    /// `beside`'s PvP and protection switches and its protected areas (audited as `world.renew`),
    /// marked an overflow world ([`World::overflow`]), loaded. It is never the hub logins go to
    /// ([`Registry::hub`]) nor the newest world of its kind or tier.
    pub fn overflow_world(
        &mut self,
        store: &mut Store,
        beside: WorldId,
        of: Overflow,
        seed: u32,
    ) -> Result<WorldId, WorldError> {
        let full = store
            .worlds()
            .get(beside)?
            .ok_or(WorldError::UnknownWorld(beside))?;
        let world = match of {
            Overflow::Hub => {
                let name = free_name(store, &self.options.hub_name)?;
                let spec = WorldSpec::new(&name, WorldKind::Hub, None);
                self.renew(store, &spec, Some(&full))?
            }
            Overflow::Tier(tier) => {
                let name = free_name(store, &tier.world_name())?;
                let spec = WorldSpec::tier(&name, TierWorld::new(tier, seed));
                self.renew(store, &spec, Some(&full))?
            }
            Overflow::Sky => {
                let name = free_name(store, SKY_WORLD_NAME)?;
                let spec = WorldSpec::tier(&name, TierWorld::sky(seed));
                self.renew(store, &spec, Some(&full))?
            }
        };
        store
            .worlds()
            .mark_overflow(self.options.server, world.id)?;
        self.load(store, world.id)?;
        info!(world = %world.id, full = %beside, "a world opens beside a full one");
        Ok(world.id)
    }

    /// At startup, before the worlds load: the overflow worlds an earlier run left
    /// ([`World::overflow`]) go with their rows, as an empty one goes
    /// ([`Registry::end_overflow`]). Returns them.
    pub fn drop_overflow_worlds(&mut self, store: &mut Store) -> Result<Vec<WorldId>, WorldError> {
        let left = store.worlds().overflow()?;
        for &world in &left {
            self.drop_world(store, world);
            info!(world = %world, "an overflow world of an earlier run ended");
        }
        Ok(left)
    }

    /// Ends `world` when it is an overflow world ([`World::overflow`]) with no player: unloaded
    /// and deleted with its rows, as a run's world is. Whether it ended.
    pub fn end_overflow(&mut self, store: &mut Store, world: WorldId) -> bool {
        let empty = self
            .instances
            .get(&world)
            .is_some_and(|instance| instance.world().overflow && instance.player_count() == 0);
        if empty {
            self.drop_world(store, world);
            info!(world = %world, "an empty overflow world ended");
        }
        empty
    }

    /// Creates `spec`'s world, audited with [`RegistryOptions::server`]. After `previous`, the
    /// world it takes over from, it starts with its PvP and protection switches and its protected
    /// areas in place of the factory's initial ones, so what an admin set stays (audited as
    /// `world.renew`, which also keeps [`Registry::ensure_hub`] from adding the initial areas).
    fn renew(
        &mut self,
        store: &mut Store,
        spec: &WorldSpec<'_>,
        previous: Option<&World>,
    ) -> Result<World, WorldError> {
        let actor = self.options.server;
        let Some(previous) = previous else {
            return self.create(store, actor, spec);
        };
        if let Some(tier) = spec.tier {
            tier.recipe()?.validate()?;
        }
        let mut setup = self.factory.setup(spec)?;
        setup.initial_protection = store
            .worlds()
            .protected_areas(previous.id)?
            .into_iter()
            .map(|area| InitialArea {
                bounds: area.bounds,
                label: area.label.unwrap_or_default(),
            })
            .collect();
        let world = self.create_with(store, actor, spec, &setup)?;
        let note = format!("after #{}", previous.id);
        store
            .worlds()
            .set_pvp(actor, world.id, previous.pvp, Some(&note))?;
        store
            .worlds()
            .set_protection(actor, world.id, previous.protection, Some(&note))?;
        store.audit().record(
            actor,
            &AuditRecord {
                action: "world.renew",
                target: Some(&format!("world:{}", world.id.0)),
                note: Some(&format!(
                    "{} {:?} takes over from #{}",
                    world.kind, world.name, previous.id
                )),
                ..AuditRecord::default()
            },
        )?;
        store
            .worlds()
            .get(world.id)?
            .ok_or(WorldError::UnknownWorld(world.id))
    }

    /// Whether `session`'s player may enter the adventure world of `tier`: its power rank and its
    /// Light as its client computes them ([`Registry::power_rank`], [`Registry::light`]) reach the
    /// tier's ([`ZoneLevel::admits`]), the rule by which the atlas locks the tier. The atlas's join
    /// of a tier asks it before the world change; an admin's move does not. A player whose Light
    /// drops inside the world stays (ours).
    ///
    /// # Errors
    ///
    /// [`TierRefusal::NotInWorld`] for a player in no world; [`TierRefusal::PowerRank`] when its
    /// power rank falls short, else [`TierRefusal::Light`] when its Light does.
    pub fn tier_admission(&self, session: SessionId, tier: ZoneLevel) -> Result<(), TierRefusal> {
        let power_rank = self.power_rank(session).ok_or(TierRefusal::NotInWorld)?;
        // The atlas's `Stat` requirement compares the computed stat itself, not its rounding.
        let light = (self.stats(session))
            .map(|sheet| sheet.value(crate::combat::LIGHT))
            .ok_or(TierRefusal::NotInWorld)?;
        tier.admits(power_rank, light)
    }

    /// The Light of `session`'s player as its client computes it from what it is sent, stat
    /// [`crate::combat::LIGHT`] of its sheet in its context, rounded as the power rank is
    /// ([`StatSheet::integer`]): base 0 and every stat-39 modifier that counts, each source's own
    /// (gear, gems, the ally and food, banners, dragons, Solarion's levels, effects; FACT
    /// `FUN_1408f35b0`). `None` when it is in no world.
    ///
    /// [`StatSheet::integer`]: crate::stats::StatSheet::integer
    #[must_use]
    pub fn light(&self, session: SessionId) -> Option<i64> {
        self.stats(session)
            .map(|sheet| sheet.integer(crate::combat::LIGHT))
    }

    /// `trvctl world create --tier`: makes the unloaded adventure world of `tier` from its newest
    /// recipe and `seed` (else [`TierWorld::seed_for`]'s), named [`ZoneLevel::world_name`], audited
    /// with the admin `actor`.
    ///
    /// # Errors
    ///
    /// [`WorldError::AdminRequired`] for an actor that is not an admin; the store's
    /// `WorldNameTaken` when the tier's name is taken.
    pub fn admin_create_tier_world(
        &mut self,
        store: &mut Store,
        actor: Actor,
        tier: ZoneLevel,
        seed: Option<u32>,
    ) -> Result<World, WorldError> {
        require_admin(actor, "world.create")?;
        let seed = seed.unwrap_or_else(|| TierWorld::seed_for(self.options.world_seed, tier));
        let made = TierWorld::new(tier, seed);
        let name = tier.world_name();
        self.create(store, actor, &WorldSpec::tier(&name, made))
    }

    /// `trvctl world regenerate`: makes an unloaded or empty adventure world anew from `seed`,
    /// and a world of a tier from the newest recipe too. Its block edits and placed objects go,
    /// as they stood on the old ground (libretrv-store's `Worlds::regenerate`, audited as
    /// `world.regenerate`); its protected areas stay. Refused while players are in it; a loaded
    /// world without players is unloaded first and comes back with the new seed when a player
    /// next needs it.
    pub fn admin_regenerate(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        seed: u32,
    ) -> Result<ResetOutcome, WorldError> {
        require_admin(actor, "world.regenerate")?;
        let row = store
            .worlds()
            .get(world)?
            .ok_or(WorldError::UnknownWorld(world))?;
        if row.kind != WorldKind::Adventure {
            return Err(WorldError::InvalidConfig(format!(
                "world {world} is a {} world; only an adventure world is made anew",
                row.kind
            )));
        }
        let recipe = row.tier.map(|_| RECIPE_VERSION);
        if let (Some(tier), Some(version)) = (row.tier.and_then(ZoneLevel::new), recipe) {
            Recipe::of(tier, version)?.validate()?;
        }
        self.unload(store, world)?;
        // What an idle stop kept of the old ground goes with it (Registry::stop_idle).
        self.served.kept().remove(&world);
        let removed = store
            .worlds()
            .regenerate(actor, world, i64::from(seed), recipe)?;
        info!(world = %world, %actor, "world made anew");
        Ok(ResetOutcome {
            removed_chunks: removed.chunks,
            removed_objects: removed.objects,
            events: Vec::new(),
        })
    }

    /// Loads a world if it is not loaded yet.
    pub fn load(&mut self, store: &mut Store, world: WorldId) -> Result<(), WorldError> {
        if self.instances.contains_key(&world) {
            return Ok(());
        }
        let row = store
            .worlds()
            .get(world)?
            .ok_or(WorldError::UnknownWorld(world))?;
        if row.kind == WorldKind::Cornerstone {
            return Err(WorldError::UnsupportedKind {
                world,
                kind: row.kind,
            });
        }
        if let Some(tier) = TierWorld::of_row(&row) {
            tier.recipe()?;
        }
        let placed = store.worlds().placed_dungeons(world)?;
        let terraformed = if row.kind.is_club() {
            store.worlds().terraforms(world)?
        } else {
            Vec::new()
        };
        let setup = self.factory.setup(&WorldSpec {
            placed: &placed,
            terraformed: &terraformed,
            ..WorldSpec::of_row(&row)
        })?;
        self.open(store, row, setup, &terraformed)
    }

    /// The setup the factory makes of `spec` (a terraform's ground made anew,
    /// [`crate::Registry::terraformed`]).
    pub(crate) fn setup_of(&self, spec: &WorldSpec<'_>) -> Result<InstanceSetup, WorldError> {
        self.factory.setup(spec)
    }

    /// Opens the instance of `row`'s world, made of `setup`. A world that holds no placed object,
    /// at its first load and after a reset, gets the setup's initial objects first; one that holds
    /// some gets back each initial object whose cell holds none or another path, and its turn.
    fn open(
        &mut self,
        store: &mut Store,
        row: World,
        setup: InstanceSetup,
        terraformed: &[libretrv_store::TerraformRow],
    ) -> Result<(), WorldError> {
        let world = row.id;
        let club = self.club_world_rights(&row, terraformed);
        if !setup.initial_objects.is_empty() {
            if store.objects().list(world)?.is_empty() {
                store_initial_objects(store, world, &setup.initial_objects)?;
            } else {
                restore_initial_objects(store, world, &setup.initial_objects)?;
            }
            self.initial_objects.insert(world, setup.initial_objects);
        }
        let mut instance = Instance::open(
            store,
            row,
            setup.config,
            setup.generator,
            Arc::clone(&self.content),
            self.ids.clone(),
        )?;
        instance.set_deaths(self.deaths);
        instance.set_void_rescue(self.void_rescue);
        instance.sim.bonus_xp = self.bonuses.bonus_xp;
        instance.set_class_numbers(self.class_blocks.clone());
        instance.set_club(club);
        // A cave's world's cave (crate::geode), made by its setup.
        instance.geode = setup.geode;
        // A club's world's garden (crate::club_garden).
        if instance.keeps_club_garden() {
            instance.load_club_garden(store.worlds().garden(world)?);
        }
        // A world stopped idle comes back as it was (Registry::stop_idle).
        if let Some(kept) = self.served.kept().remove(&world) {
            instance.come_back(kept);
        }
        // The hub's and a cave's loot notices go on the fixed cadence (crate::loot).
        if instance.kind() == WorldKind::Hub || instance.geode.is_some() {
            instance.loot_clock().on_cadence();
        }
        // Its community chests' storage, which their spawns show (crate::chests).
        let chests: Vec<ObjectId> = instance
            .objects()
            .filter(|object| crate::chests::is_community_chest(&object.path))
            .map(|object| object.id)
            .collect();
        for object in chests {
            let tiers = &self.content.gem_tiers;
            if let Err(error) = self.chests.preload(store, object, &self.ids, tiers) {
                warn!(world = %world, object = %object, %error, "a chest's storage could not be read");
            }
        }
        self.instances.insert(world, instance);
        Ok(())
    }

    /// The Shadow Tower's lobby ([`WorldKind::TowerLobby`], [`crate::tower::LOBBY_NAME`]), made
    /// on its first need, audited with [`RegistryOptions::server`], and kept; loaded.
    ///
    /// # Errors
    ///
    /// As [`Registry::tier_world`].
    pub fn lobby_world(&mut self, store: &mut Store) -> Result<WorldId, WorldError> {
        self.kept_world(store, WorldKind::TowerLobby, crate::tower::LOBBY_NAME)
    }

    /// The geode hub ([`WorldKind::GeodeHub`], `GEODE_HUB_NAME`), made on its first need,
    /// audited with [`RegistryOptions::server`], and kept as the lobby is; loaded. Its ground is
    /// the factory's, trvd's captured columns.
    ///
    /// # Errors
    ///
    /// As [`Registry::tier_world`].
    pub fn geode_world(&mut self, store: &mut Store) -> Result<WorldId, WorldError> {
        self.kept_world(store, WorldKind::GeodeHub, GEODE_HUB_NAME)
    }

    /// The one world of `kind`, named `name` when it is made now; loaded.
    fn kept_world(
        &mut self,
        store: &mut Store,
        kind: WorldKind,
        name: &str,
    ) -> Result<WorldId, WorldError> {
        let mut worlds = store.worlds().list()?.into_iter();
        let world = match worlds.find(|world| world.kind == kind) {
            Some(world) => world.id,
            None => {
                let spec = WorldSpec::new(name, kind, None);
                let actor = self.options.server;
                self.create(store, actor, &spec)?.id
            }
        };
        self.load(store, world)?;
        Ok(world)
    }

    /// The world of the live club `club` ([`WorldKind::Club`] or [`WorldKind::VaultClub`], made
    /// with the club), loaded: its template's ground ([`crate::club_world`]), and at its first
    /// load the template's protected areas, once, as a hub's.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidConfig`] for a club the book does not hold, else as
    /// [`Registry::load`].
    pub fn club_world(
        &mut self,
        store: &mut Store,
        club: crate::clubs::ClubId,
    ) -> Result<WorldId, WorldError> {
        let world = {
            let book = self.clubs.as_ref().map(|clubs| {
                clubs
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
            });
            book.and_then(|book| book.club(club).map(|club| club.world))
        }
        .ok_or_else(|| WorldError::InvalidConfig(format!("club {} is not live", club.0)))?;
        let row = store
            .worlds()
            .get(world)?
            .ok_or(WorldError::UnknownWorld(world))?;
        if !row.kind.is_club() {
            return Err(WorldError::InvalidConfig(format!(
                "world {world} is a {} world, not a club's",
                row.kind
            )));
        }
        let fresh = !self.instances.contains_key(&world);
        if fresh {
            self.define_initial_areas_once(store, &row)?;
        }
        self.load(store, world)?;
        if fresh {
            self.raise_rally(world);
        }
        Ok(world)
    }

    /// Unloads the club worlds that have had no player for `linger` at `now`, counted as a run's
    /// world's ([`Registry::end_idle_runs`]), and at once those of a club no longer live: their
    /// edits written, their rows kept. Returns them.
    pub fn end_idle_clubs(
        &mut self,
        store: &mut Store,
        now: Instant,
        linger: std::time::Duration,
    ) -> Vec<WorldId> {
        let mut idle = Vec::new();
        for (&world, instance) in &self.instances {
            if !instance.kind().is_club() {
                continue;
            }
            let since = *self.vacant.entry(world).or_insert(now);
            if instance.player_count() > 0 {
                self.vacant.remove(&world);
            } else {
                idle.push((world, now.saturating_duration_since(since) >= linger));
            }
        }
        let mut ended = Vec::new();
        for (world, lingered) in idle {
            if !lingered && self.club_of_world(world).is_some() {
                continue;
            }
            match self.unload(store, world) {
                Ok(_) => {
                    self.vacant.remove(&world);
                    info!(world = %world, "a club's world unloaded: nobody is in it");
                    ended.push(world);
                }
                Err(error) => warn!(world = %world, %error, "a club's world stays loaded"),
            }
        }
        ended
    }

    /// Makes a world for one run of `pads` and loads it: a [`WorldKind::Run`] named `<label>-<n>`,
    /// the rooms' objects placed ([`Pads::objects`]), gone once its players have
    /// ([`Registry::end_idle_runs`]).
    ///
    /// # Errors
    ///
    /// [`WorldError`] when the factory refuses it, or the store or the instance fails; nothing is
    /// left of it then.
    pub fn open_run(
        &mut self,
        store: &mut Store,
        pads: Pads,
        label: &str,
    ) -> Result<WorldId, WorldError> {
        self.open_pads(store, pads, label, WorldKind::Run)
    }

    /// [`Registry::open_run`] for a world of `kind`: a run's, or a minigame's
    /// ([`WorldKind::Minigame`], its map on pad 0, [`Pads::poi`]).
    ///
    /// # Errors
    ///
    /// As [`Registry::open_run`].
    pub fn open_pads(
        &mut self,
        store: &mut Store,
        pads: Pads,
        label: &str,
        kind: WorldKind,
    ) -> Result<WorldId, WorldError> {
        let mut n = 1u32;
        let name = loop {
            let name = format!("{label}-{n}");
            if store.worlds().get_by_name(&name)?.is_none() {
                break name;
            }
            n += 1;
        };
        let pads = Arc::new(pads);
        let spec = WorldSpec {
            pads: Some(&pads),
            ..WorldSpec::new(&name, kind, None)
        };
        let mut setup = self.factory.setup(&spec)?;
        setup.initial_objects.extend(pads.objects());
        let actor = self.options.server;
        let made = self
            .create_with(store, actor, &spec, &setup)
            .and_then(|row| {
                let world = row.id;
                self.open(store, row, setup, &[]).map(|()| world)
            });
        if made.is_err()
            && let Some(row) = store.worlds().get_by_name(&name)?
        {
            // What was made of it before the error goes with it.
            store.worlds().delete(actor, row.id)?;
        }
        made
    }

    /// Makes the world of one delve of `order` and loads it: a [`WorldKind::Delve`] named
    /// `delve-<n>`, of `seed`, its ground the factory's for the order, its run kept on the
    /// instance ([`Instance::delve`]) from world age `started_at`, Unix ms `started_ms`; gone with
    /// its rows once its players have ([`Registry::end_idle_runs`]).
    ///
    /// # Errors
    ///
    /// As [`Registry::open_run`].
    pub fn open_delve(
        &mut self,
        store: &mut Store,
        order: &crate::delves::DelveOrder,
        seed: i64,
        (started_at, started_ms): (f64, i64),
    ) -> Result<WorldId, WorldError> {
        let mut n = 1u32;
        let name = loop {
            let name = format!("delve-{n}");
            if store.worlds().get_by_name(&name)?.is_none() {
                break name;
            }
            n += 1;
        };
        let spec = WorldSpec {
            delve: Some(order),
            ..WorldSpec::new(&name, WorldKind::Delve, Some(seed))
        };
        let setup = self.factory.setup(&spec)?;
        let actor = self.options.server;
        let made = self
            .create_with(store, actor, &spec, &setup)
            .and_then(|row| {
                let world = row.id;
                self.open(store, row, setup, &[]).map(|()| world)
            });
        match made {
            Ok(world) => {
                if let Some(instance) = self.instances.get_mut(&world) {
                    let delve = crate::delves::Delve::new(order.clone(), started_at, started_ms)
                        .with_seed(seed);
                    instance.delve = Some(Box::new(delve));
                    instance.sim.delve_mods = Some(Box::default());
                    // Its mobs and devices by the column view (D9, plan §1.4; delves only, §3 Q10).
                    let view = &crate::delves::DelveData::builtin().view;
                    instance.sim.sights.columns(view);
                }
                Ok(world)
            }
            Err(error) => {
                if let Some(row) = store.worlds().get_by_name(&name)? {
                    store.worlds().delete(actor, row.id)?;
                }
                Err(error)
            }
        }
    }

    /// The delve run of `world`, none for a world that is no delve's ([`Registry::open_delve`]).
    pub fn delve(&self, world: WorldId) -> Option<&crate::delves::Delve> {
        self.instances.get(&world)?.delve()
    }

    /// The delve run of `world`, to change.
    pub fn delve_mut(&mut self, world: WorldId) -> Option<&mut crate::delves::Delve> {
        self.instances.get_mut(&world)?.delve_mut()
    }

    /// A cave world of cave `letter` and `seed` made and loaded (G1): named
    /// `geode_cave_<letter>-<n>`, the first `n` free, its ground the factory's cave line's, its
    /// mobs and props shown by the column view as a delve's are. A world that could not be loaded
    /// is deleted again.
    ///
    /// # Errors
    ///
    /// [`WorldError`] when the world could not be made or loaded.
    pub fn open_cave(
        &mut self,
        store: &mut Store,
        letter: char,
        seed: i64,
    ) -> Result<WorldId, WorldError> {
        let mut n = 1u32;
        let name = loop {
            let name = format!("geode_cave_{letter}-{n}");
            if store.worlds().get_by_name(&name)?.is_none() {
                break name;
            }
            n += 1;
        };
        let spec = WorldSpec::new(&name, WorldKind::GeodeCave, Some(seed));
        let setup = self.factory.setup(&spec)?;
        let actor = self.options.server;
        let made = self
            .create_with(store, actor, &spec, &setup)
            .and_then(|row| {
                let world = row.id;
                self.open(store, row, setup, &[]).map(|()| world)
            });
        match made {
            Ok(world) => {
                if let Some(instance) = self.instances.get_mut(&world) {
                    let view = &crate::delves::DelveData::builtin().view;
                    instance.sim.sights.columns(view);
                }
                Ok(world)
            }
            Err(error) => {
                if let Some(row) = store.worlds().get_by_name(&name)? {
                    store.worlds().delete(actor, row.id)?;
                }
                Err(error)
            }
        }
    }

    /// Ends the cave worlds without a player made `window` or longer before `now`, but those of
    /// `in_use` (G1; data/geode/world.yaml `placement.join_window_s`): a cave with a player never
    /// ends, an empty one once no player may join it. Returns them.
    pub fn end_idle_caves(
        &mut self,
        store: &mut Store,
        now: Instant,
        window: std::time::Duration,
        in_use: &BTreeSet<WorldId>,
    ) -> Vec<WorldId> {
        let ended: Vec<WorldId> = (self.instances.iter())
            .filter(|&(world, instance)| {
                instance.world().kind == WorldKind::GeodeCave
                    && instance.player_count() == 0
                    && !in_use.contains(world)
                    && instance
                        .geode()
                        .is_none_or(|cave| now.saturating_duration_since(cave.created) >= window)
            })
            .map(|(&world, _)| world)
            .collect();
        for world in &ended {
            self.drop_world(store, *world);
            info!(world = %world, "a cave's world ended");
        }
        ended
    }

    /// Ends the worlds of `kind` (a run's or a minigame's) that have had no player for `linger`
    /// at `now`, counted from the first call that finds one empty since it was made or its last
    /// player left: each is unloaded and deleted with its rows (`libretrv_store::Worlds::delete`,
    /// audited with [`RegistryOptions::server`]). Returns them.
    pub fn end_idle_runs(
        &mut self,
        store: &mut Store,
        now: Instant,
        linger: std::time::Duration,
        kind: WorldKind,
    ) -> Vec<WorldId> {
        let mut ended = Vec::new();
        for (&world, instance) in &self.instances {
            if instance.world().kind != kind {
                continue;
            }
            let since = *self.vacant.entry(world).or_insert(now);
            if instance.player_count() > 0 {
                self.vacant.remove(&world);
            } else if now.saturating_duration_since(since) >= linger {
                ended.push(world);
            }
        }
        for world in &ended {
            self.drop_world(store, *world);
            info!(world = %world, "a run's world ended");
        }
        ended
    }

    /// Ends the hubs and adventure worlds that have expired at the Unix second `now`
    /// ([`Registry::expired`]) and have no player: each is unloaded and deleted with its rows, as a
    /// run's world is. The hub that logins go to stays until [`Registry::renew_hub`] replaces it,
    /// and so does a world of `in_use`, which trvd has sent a player to who has not arrived.
    /// Returns them.
    pub fn end_expired_worlds(
        &mut self,
        store: &mut Store,
        now: i64,
        in_use: &BTreeSet<WorldId>,
    ) -> Vec<WorldId> {
        let ended: Vec<WorldId> = self
            .instances
            .iter()
            .filter(|&(&world, instance)| {
                Some(world) != self.hub
                    && !in_use.contains(&world)
                    && instance.player_count() == 0
                    && self.expired(instance.world(), now)
            })
            .map(|(&world, _)| world)
            .collect();
        for world in &ended {
            self.drop_world(store, *world);
            info!(world = %world, "an expired world ended");
        }
        ended
    }

    /// Unloads `world` with nothing written, its community chests forgotten, and deletes it with
    /// its rows (`libretrv_store::Worlds::delete`, audited with [`RegistryOptions::server`]).
    fn drop_world(&mut self, store: &mut Store, world: WorldId) {
        self.vacant.remove(&world);
        self.served.kept().remove(&world);
        self.initial_objects.remove(&world);
        // No player is left, so no post is in use (Registry::leave ended its trades).
        self.posts.remove(&world);
        if let Some(instance) = self.instances.remove(&world) {
            for object in instance.objects() {
                self.chests.forget(object.id);
            }
        }
        if let Err(error) = store.worlds().delete(self.options.server, world) {
            warn!(world = %world, %error, "a world is gone; its rows stay until trvd starts");
        }
    }

    /// Stops `world`, an adventure world, the Sky Realm or the Shadow Tower's lobby, that trvd
    /// found empty long enough (`world.idle_stop`), when it can come back as it is
    /// (`Instance::stops_whole`) and none of its stations stands open (their portals live here
    /// alone, until their runs end: [`Registry::close_portals`]): its edits written, its keepsake
    /// kept for its next load (`crate::instance`'s rest module), unloaded with its rows kept.
    /// Whether it stopped.
    pub fn stop_idle(&mut self, store: &mut Store, world: WorldId, now: Instant) -> bool {
        let portals = self.has_portals(world);
        let Some(instance) = self.instances.get_mut(&world) else {
            return false;
        };
        let kind = instance.kind();
        if !stops_idle(kind) || portals || instance.player_count() > 0 || !instance.stops_whole(now)
        {
            return false;
        }
        let kept = instance.keepsake();
        match self.unload(store, world) {
            Ok(_) => {
                self.served.kept().insert(world, kept);
                info!(world = %world, %kind, "an idle world stopped; it comes back as it was");
                true
            }
            Err(error) => {
                if let Some(instance) = self.instances.get_mut(&world) {
                    instance.restore(kept);
                }
                warn!(world = %world, %error, "an idle world stays loaded");
                false
            }
        }
    }

    /// Loads `world`, stopped idle ([`Registry::stop_idle`]), again by its id, for what names the
    /// world rather than its tier (an admin's command): from its rows and its keepsake, as its
    /// next visit loads it. A world that has expired at the Unix second `now`
    /// ([`Registry::expired`]) is not loaded: its tier's next visit makes a fresh one.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidConfig`] for a world that did not stop idle or has expired; else as
    /// [`Registry::load`].
    pub fn load_stopped(
        &mut self,
        store: &mut Store,
        world: WorldId,
        now: i64,
    ) -> Result<(), WorldError> {
        if self.instances.contains_key(&world) {
            return Ok(());
        }
        if !self.served.stopped(world) {
            return Err(WorldError::InvalidConfig(format!(
                "world {world} did not stop idle"
            )));
        }
        let row = store
            .worlds()
            .get(world)?
            .ok_or(WorldError::UnknownWorld(world))?;
        if self.expired(&row, now) {
            return Err(WorldError::InvalidConfig(format!(
                "world {world} stopped idle and has expired; its tier's next visit makes a fresh one"
            )));
        }
        self.load(store, world)
    }

    /// Writes a world's edits and unloads it. Refused while players are in it, and for a run's
    /// world. Returns whether it was loaded.
    pub fn unload(&mut self, store: &mut Store, world: WorldId) -> Result<bool, WorldError> {
        let Some(instance) = self.instances.get_mut(&world) else {
            return Ok(false);
        };
        if instance.world().kind == WorldKind::Run {
            // It goes with its run, its port and its rows too (Registry::end_idle_runs).
            return Err(WorldError::InvalidConfig(format!(
                "world {world} is a run's world, which goes only when its run ends"
            )));
        }
        if instance.player_count() > 0 {
            return Err(WorldError::WorldBusy {
                world,
                players: instance.player_count(),
            });
        }
        instance.flush(store)?;
        // Its club's chests are written and let go: its next load reads them (crate::chests).
        if let Some(club) = instance.club() {
            self.chests.release_club(store, club)?;
        }
        self.instances.remove(&world);
        self.initial_objects.remove(&world);
        self.posts.remove(&world);
        info!(world = %world, "instance unloaded");
        Ok(true)
    }

    fn resolve(&self, store: &mut Store, target: &WorldTarget) -> Result<WorldId, WorldError> {
        match target {
            WorldTarget::Hub => self.hub.ok_or(WorldError::NoHub),
            WorldTarget::Id(world) => Ok(*world),
            WorldTarget::Name(name) => {
                if let Some(instance) = self
                    .instances
                    .values()
                    .find(|instance| instance.world().name == *name)
                {
                    return Ok(instance.id());
                }
                store
                    .worlds()
                    .get_by_name(name)?
                    .map(|world| world.id)
                    .ok_or_else(|| WorldError::UnknownWorldName(name.clone()))
            }
        }
    }

    // presence

    /// With a starter class ([`RegistryOptions::starter_class`]): an account that owns no class is
    /// given the starter (a gameplay write), unless it `waits` to pick its own
    /// ([`Registry::starter_waits`]), when it shows the starter owning none; a class it stored
    /// (`stored`) and does not own is a trial it left in, which goes on (INFERRED: the official
    /// progression keeps its active class and owned flags as they were); the default class, not
    /// stored and not owned, gives way to the starter. Without one, `class` as it is. Whether it
    /// gave the starter now, and whether it plays a trial, ride along.
    fn owned_class(
        &self,
        store: &mut Store,
        account: AccountId,
        (class, stored): (ClassId, bool),
        waits: bool,
    ) -> Result<(ClassId, bool, bool), WorldError> {
        let Some(starter) = self.options.starter_class else {
            return Ok((class, false, false));
        };
        let starter_key = &self
            .content
            .classes
            .get(starter)
            .ok_or(WorldError::UnknownClass(starter))?
            .key;
        let owned = store.profile().owned_classes(account)?;
        if owned.is_empty() {
            if waits {
                return Ok((starter, false, false));
            }
            store.profile().grant_class_local(account, starter_key)?;
            return Ok((starter, true, false));
        }
        Ok(if self.owns(&owned, class) {
            (class, false, false)
        } else if stored {
            (class, false, true)
        } else {
            (starter, false, false)
        })
    }

    /// Whether `account`, joining `world`, waits to pick its starter class there rather than be
    /// given the configured one: it is on the new-account start, new accounts begin in the
    /// tutorial ([`NewStart::tutorial`]) and `world` is a tutorial world, where the official class
    /// picker opens (OBSERVED: no class owned at the tutorial's entry, 0x14 f3 true). Elsewhere,
    /// a new account that left the tutorial before its pick is given the starter.
    fn starter_waits(
        &self,
        store: &mut Store,
        account: AccountId,
        world: WorldId,
    ) -> Result<bool, WorldError> {
        if !self.new_start.as_ref().is_some_and(|start| start.tutorial)
            || !new_start::is_new_start(store, account)?
        {
            return Ok(false);
        }
        let kind = store.worlds().get(world)?.map(|world| world.kind);
        Ok(kind == Some(libretrv_store::WorldKind::Tutorial))
    }

    /// Whether classes are owned, a class switch asking for the class's row
    /// ([`RegistryOptions::starter_class`]); without, every class is available.
    #[must_use]
    pub fn classes_owned(&self) -> bool {
        self.options.starter_class.is_some()
    }

    /// Whether `account` owns `class` as a class switch asks it: always without a starter class
    /// (every class available, [`RegistryOptions::starter_class`]), else when its class rows hold
    /// it.
    pub(crate) fn owns_class(
        &self,
        store: &mut Store,
        account: AccountId,
        class: ClassId,
    ) -> Result<bool, WorldError> {
        Ok(self.options.starter_class.is_none()
            || self.owns(&store.profile().owned_classes(account)?, class))
    }

    /// Whether the class keys `owned` hold `class`.
    fn owns(&self, owned: &[String], class: ClassId) -> bool {
        self.content
            .classes
            .get(class)
            .is_some_and(|entry| owned.iter().any(|key| key.eq_ignore_ascii_case(&entry.key)))
    }

    /// Whether `account` is on the new-account start ([`crate::new_start`]): its marker read, or
    /// written at its fresh seed, when it holds nothing ([`new_start::is_fresh`], its unsaved
    /// items written first). Always false without a start ([`Registry::set_new_start`]).
    ///
    /// # Errors
    ///
    /// [`WorldError`] when the store fails.
    pub fn on_new_start(
        &mut self,
        store: &mut Store,
        account: AccountId,
    ) -> Result<bool, WorldError> {
        if self.new_start.is_none() {
            return Ok(false);
        }
        if new_start::is_new_start(store, account)? {
            return Ok(true);
        }
        // An account in a world was loaded before: it holds what its start gave it.
        if self.world_of_account(account).is_some() {
            return Ok(false);
        }
        self.write_items(store, account)?;
        if !new_start::is_fresh(store, account)? {
            return Ok(false);
        }
        let Some(start) = &self.new_start else {
            return Ok(false);
        };
        let marker = serde_json::Value::String(start.version.clone());
        let marks = [(new_start::START_KEY, &marker)];
        match &start.cornerstone {
            // The starter build in the marker's transaction (libretrv_store::Cornerstones::seed).
            Some(build) => {
                let blob = voxels::encode(LOT_DIMS, &build.voxels, &self.content.blocks)
                    .map_err(WorldError::Encode)?;
                let fixtures =
                    (!build.fixtures.is_empty()).then(|| serde_json::json!(build.fixtures));
                let seeded = (blob.as_slice(), fixtures.as_ref());
                let note = "the new-account start's starter build";
                let mut cornerstones = store.cornerstones();
                cornerstones.seed(account, new_start::STARTER_SLOT, seeded, &marks, note)?;
            }
            None => store.profile().set_extras(account, &marks)?,
        }
        info!(account = %account, start = %marker, "a fresh account is put on the new-account start");
        Ok(true)
    }

    /// The size `account`'s bag and geode bag grow to with `count` expansions
    /// ([`NewStart::expanded`], its bags as its `profile_meta` extra records them); `None` for
    /// an account not on the new-account start, whose bags hold 150 already, and for bags at
    /// their largest. A grant of the size writes it in its commit ([`new_start::BAG_SLOTS_KEY`])
    /// and grows the bags ([`Registry::grant_items_with`]).
    ///
    /// # Errors
    ///
    /// [`WorldError`] when the store fails.
    pub fn expanded_bags(
        &mut self,
        store: &mut Store,
        account: AccountId,
        count: u32,
    ) -> Result<Option<usize>, WorldError> {
        if count == 0 || !self.on_new_start(store, account)? {
            return Ok(None);
        }
        let Some(start) = &self.new_start else {
            return Ok(None);
        };
        let extra = store.profile().load(account)?.meta;
        let extra = extra.and_then(|meta| meta.value.extra);
        Ok(start.expanded(start.bag_slots(extra.as_ref()), count))
    }

    /// The active class `account` has stored (`profile_meta.active_class_id`), else the default
    /// class: the class its player joins in.
    ///
    /// # Errors
    ///
    /// [`WorldError`] when the store cannot be read or the class table is empty.
    pub fn stored_class(
        &self,
        store: &mut Store,
        account: AccountId,
    ) -> Result<ClassId, WorldError> {
        Ok(self.chosen_class(store, account)?.0)
    }

    /// [`Registry::stored_class`], and whether the store held it (not the default).
    fn chosen_class(
        &self,
        store: &mut Store,
        account: AccountId,
    ) -> Result<(ClassId, bool), WorldError> {
        let fallback = || {
            self.content
                .classes
                .default_class()
                .map(|class| (class, false))
                .ok_or_else(|| WorldError::InvalidContent("the class table is empty".into()))
        };
        let stored = store
            .profile()
            .load(account)?
            .meta
            .and_then(|meta| meta.value.active_class_id)
            .map(ClassId);
        match stored {
            Some(class) if self.content.classes.contains(class) => Ok((class, true)),
            Some(class) => {
                warn!(account = %account, class = %class, "stored class is not in the class table; using the default class");
                fallback()
            }
            None => fallback(),
        }
    }

    /// `account`'s inventory at its join: `layout`, the seed's, with the stored items over it,
    /// each under a new id from the registry's counter, and the stored quick slots; for an
    /// account with no stored item at all, `starter` in their empty slots, noted for the store.
    /// An account on the new-account start ([`Registry::on_new_start`]) has the start's layout
    /// over `layout` and its starter items in place of `starter`.
    /// The changes a write failed to store when it last left are written first. A stored item
    /// that does not fit the layout stays in the store and out of the inventory
    /// ([`Inventory::fill`]).
    pub(crate) fn stored_inventory(
        &mut self,
        store: &mut Store,
        account: AccountId,
        layout: Inventory,
        starter: &[(ContainerKind, usize, ItemStack)],
    ) -> Result<Inventory, WorldError> {
        self.write_items(store, account)?;
        // An account on the new-account start has its layout and starter items.
        let start = self.on_new_start(store, account)?;
        let (mut layout, starter) = match self.new_start.clone().filter(|_| start) {
            Some(start) => {
                let extra = store.profile().load(account)?.meta;
                let extra = extra.and_then(|meta| meta.value.extra);
                let bag = start.bag_slots(extra.as_ref());
                (start.lay_out(layout, bag), start.starter)
            }
            None => (layout, starter.to_vec()),
        };
        let rows = store.items().load(account)?;
        if rows.is_empty() {
            let mut given = InventoryUpdate::default();
            for (kind, at, stack) in &starter {
                match layout.put_new(*kind, *at, stack, &self.ids) {
                    Ok(update) => given.merge(update),
                    Err(refusal) => {
                        warn!(account = %account, %refusal, "a starter item has no place");
                    }
                }
            }
            self.note_inventory(account, &given, None);
        }
        let refused = layout.fill(rows, &self.ids).len();
        layout.settle(&self.content.gem_tiers);
        if refused > 0 {
            warn!(
                account = %account,
                refused,
                "stored items do not fit the player's inventory; they stay in the store"
            );
        }
        let quick_slots = store
            .profile()
            .load(account)?
            .meta
            .and_then(|meta| meta.value.extra)
            .and_then(|extra| extra.get(QUICK_SLOTS_KEY).cloned());
        if let Some(quick_slots) = quick_slots {
            layout.read_quick_slots(&quick_slots);
        }
        Ok(layout)
    }

    /// Puts a session's player into a world (loading it if needed) with its stored class, else the
    /// default, and full health; it is told of the players, cornerstones and held effects present,
    /// then its objects ([`Registry::show_objects`]).
    pub fn join(
        &mut self,
        store: &mut Store,
        world: WorldId,
        session: SessionId,
        seed: PlayerSeed,
    ) -> Result<Vec<Outgoing>, WorldError> {
        if let Some(name) = &seed.name {
            check_name(name)?;
        }
        if let Some(current) = self.world_of(session) {
            return Err(WorldError::SessionInUse {
                session,
                world: current,
            });
        }
        if let Some(current) = self.world_of_account(seed.account) {
            return Err(WorldError::AccountOnline {
                account: seed.account,
                world: current,
            });
        }
        let account = store
            .accounts()
            .get(seed.account)?
            .ok_or(WorldError::UnknownAccount(seed.account))?;
        if !account.allowed {
            return Err(WorldError::AccountDenied(seed.account));
        }
        // A fresh account goes on the new-account start before its starter class makes it hold
        // something.
        self.on_new_start(store, seed.account)?;
        let class = self.chosen_class(store, seed.account)?;
        let waits = self.starter_waits(store, seed.account, world)?;
        let (class, given, trial) = self.owned_class(store, seed.account, class, waits)?;
        let mut inventory =
            self.stored_inventory(store, seed.account, seed.inventory, &seed.starter_items)?;
        if given {
            // The starter given now comes with its weapon (the seed's class items), in its empty
            // slot: an account that left the tutorial before its pick holds none yet.
            let weapons: Vec<_> = (seed.starter_items.iter())
                .filter(|(kind, ..)| *kind == ContainerKind::Class)
                .cloned()
                .collect();
            let update = crate::grants::put_empty(&mut inventory, &weapons, &self.ids);
            self.note_inventory(seed.account, &update, None);
        }
        // In its world an item that comes into a slot fills the hotbar's current mode.
        (inventory.quick_slots_mut()).fill_from(Arc::clone(&self.content.items));
        let now = self.wall_ms(Instant::now());
        let swept = inventory.decay(&self.content.items, &self.ids, now, Sweep::Join);
        let quick_slots = (!swept.quick_slots.is_empty()).then(|| inventory.quick_slots_json());
        self.note_inventory(seed.account, &swept, quick_slots);
        // The event items whose event ended (trvd's calendar).
        let expired = inventory.expire(&self.content.items, &self.expired);
        if !expired.is_empty() {
            debug!(account = %seed.account, "the event item cleanup took a player's ended event items");
        }
        let quick_slots = (!expired.quick_slots.is_empty()).then(|| inventory.quick_slots_json());
        self.note_inventory(seed.account, &expired, quick_slots);
        // An offer a crash or a full bag left goes back first; a stack that does not fit stays in
        // the Escrow, harmless while no trade is open.
        let (poured, _) = inventory.pour_escrow(&self.content.items, &self.ids, now);
        let quick_slots = (!poured.quick_slots.is_empty()).then(|| inventory.quick_slots_json());
        self.note_inventory(seed.account, &poured, quick_slots);
        // The entry checks the quick slots as the authority's does.
        let checked = inventory.check_quick_slots(&self.content.items);
        let quick_slots = (!checked.quick_slots.is_empty()).then(|| inventory.quick_slots_json());
        self.note_inventory(seed.account, &checked, quick_slots);
        let mut base = seed.base_stats;
        let health = &mut base[crate::stats::MAX_HEALTH];
        let named = seed.max_health.map(|max| max as f32);
        match named {
            Some(max) => *health = max,
            None if *health == 0.0 => {
                *health = self.content.data.player_base_stats()[crate::stats::MAX_HEALTH];
            }
            None => {}
        }
        let base_health = *health;
        let level = seed.progress.get(&class).copied().unwrap_or_default().level;
        let unbound = self.unwearable(class, level, &inventory);
        let mut stats = self.joining_stats(
            &base,
            (seed.bonuses, seed.chosen),
            (class, &seed.subclasses, world),
            &seed.progress,
            (&inventory, &unbound),
        );
        // A trial's sheet lacks the owned class's bit (crate::class).
        stats.set_context(crate::stats::owned_context(stats.context(), !trial));
        for (track, level) in [
            (Track::Trv, seed.mastery),
            (Track::Geode, seed.geode_mastery),
            (Track::Pvp, seed.pvp_mastery),
        ] {
            stats.set(track.source(), self.mastery_source(track, level));
        }
        stats.set(crate::stats::Source::Patron, seed.patron);
        stats.set(crate::stats::Source::DailyBonus, seed.daily_bonus);
        stats.set(crate::stats::Source::Rested, seed.rested);
        stats.set(crate::stats::Source::ClubFixtures, seed.club_fixtures);
        // The gems' Gem Gain from the whole sheet; the own entity carries it (no patch).
        let block = self.class_block(class);
        crate::stats::rebuild_gems(&self.content, block, &mut inventory, &mut stats);
        let max_health = stats.max_health();
        if !(base_health.is_finite() && base_health > 0.0 && max_health > 0.0) {
            return Err(WorldError::InvalidMaxHealth);
        }
        // Its histories as of the last tick, or of the wall clock's setting before any, which its
        // entry shows (crate::crafting).
        let mut crafting = seed.crafting.kept();
        let at = self.last_tick.or(self.wall.map(|(at, _)| at));
        let wall = at.map_or(0, |at| self.wall_ms(at));
        crafting.renew(self.content.recipes.resets(), wall);
        // The items used on grant it holds from before are used at its first report
        // (`crate::used_on_grant`); their emptied slots are written at the next flush.
        let diverted = inventory.divert_held(&self.content.items);
        let quick = (!diverted.quick_slots.is_empty()).then(|| inventory.quick_slots_json());
        self.note_inventory(seed.account, &diverted, quick);
        // What it brings is no news: its bag's reports start from here (`take_bag_reports`).
        inventory.take_report();
        self.load(store, world)?;
        self.set_privilege(seed.account, seed.privilege);
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownWorld(world))?;
        let mut events = instance.join(
            session,
            Arrival {
                account: seed.account,
                name: seed.name.or(account.display_name),
                class,
                trial,
                entity: seed.entity,
                health: Health::full(max_health),
                death: None,
                columns: seed.columns,
                progress: seed.progress,
                subclasses: seed.subclasses,
                inventory,
                stats,
                unbound,
                loading: seed.loading,
                crafting,
            },
        )?;
        self.sessions.insert(session, world);
        // A delve's depth scales its modifiers; the joining sheet starts with none (stats.rs). The
        // depth is the current tier's, 0x3AC f7 (D2).
        if let Some(depth) = self.delve(world).map(crate::delves::Delve::depth) {
            self.set_delve_depth(world, depth);
        }
        events.extend(self.follow_subclass(session, Instant::now()));
        crate::geode::loadout::joining(self, store, session);
        if let Some(instance) = self.instances.get_mut(&world) {
            crate::delves::vault::joined(instance, store, session);
            events.extend(crate::delves::hooks::joined(
                instance,
                session,
                Instant::now(),
            ));
            events.extend(crate::geode::hooks::joined(
                instance,
                session,
                Instant::now(),
            ));
        }
        Ok(events)
    }

    /// [`Registry::join`] into the hub.
    pub fn join_hub(
        &mut self,
        store: &mut Store,
        session: SessionId,
        seed: PlayerSeed,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let hub = self.hub.ok_or(WorldError::NoHub)?;
        self.join(store, hub, session, seed)
    }

    /// Picks up `account`'s cornerstone from `world` when it is placed there (`part_of_move` when a
    /// claim moves it): removes it, then saves it if it changed. A failed save keeps the blob for
    /// the next flush. Returns the cornerstone, the events and the revision saved.
    fn pick_up(
        &mut self,
        store: &mut Store,
        world: WorldId,
        account: AccountId,
        part_of_move: bool,
    ) -> Option<(PlacedCornerstone, Vec<Outgoing>, Saved)> {
        if self.cornerstone_hosts.get(&account) != Some(&world) {
            return None;
        }
        // Its posts' trades end before its fixtures go (crate::trade).
        let fixture = |object: &ObjectView| object.is_fixture() && object.owner == Some(account);
        let ends = self.end_posts_where(world, Instant::now(), fixture);
        self.trade_ends.extend(ends);
        self.cornerstone_hosts.remove(&account);
        let (cornerstone, events) = self
            .instances
            .get_mut(&world)?
            .take_cornerstone(account, part_of_move)?;
        if !cornerstone.is_unsaved() {
            return Some((cornerstone, events, Ok(None)));
        }
        let saved = match cornerstone.saving(&self.content.blocks) {
            Err(err) => {
                error!(account = %account, error = %err, "cornerstone could not be encoded; its unsaved edits are lost");
                Err(WorldError::Encode(err))
            }
            Ok(saving) => match saving.write(store, account) {
                Ok(revision) => {
                    info!(account = %account, revision, "cornerstone saved on leave");
                    Ok(Some(revision))
                }
                Err(err) => {
                    warn!(account = %account, error = %err, "saving the cornerstone failed; it stays in memory and the next flush retries");
                    self.pending_saves.insert((account, saving.slot), saving);
                    Err(err.into())
                }
            },
        };
        Some((cornerstone, events, saved))
    }

    /// Takes a session's player out of its world: the others see it despawn, its cornerstone is
    /// picked up (saved if it changed), and the world's unsaved edits are written. Fails only for
    /// an unknown session; write failures are reported in [`Departure::saved`].
    pub fn leave(
        &mut self,
        store: &mut Store,
        session: SessionId,
    ) -> Result<Departure, WorldError> {
        let world = self
            .world_of(session)
            .ok_or(WorldError::UnknownSession(session))?;
        // Its trade ends first, its offer back in its bag before its rows are written; the host
        // sends the end before the despawn (crate::trade).
        let ends = self.leave_posts(session, Instant::now());
        self.trade_ends.extend(ends);
        let instance = self.instances.get_mut(&world);
        let leaving = instance.map(|instance| {
            let mut events = crate::geode::hooks::leaving(instance, session, Instant::now());
            events.extend(crate::delves::hooks::leaving(
                instance,
                session,
                Instant::now(),
            ));
            events
        });
        let (mut player, mut events) = self
            .instances
            .get_mut(&world)
            .and_then(|instance| instance.remove_player(session))
            .ok_or(WorldError::UnknownSession(session))?;
        events.splice(0..0, leaving.into_iter().flatten());
        let now = self.wall_ms(Instant::now());
        let swept = player
            .inventory
            .decay(&self.content.items, &self.ids, now, Sweep::Leave);
        self.note_inventory(player.account, &swept, None);
        self.sessions.remove(&session);
        self.vacant.remove(&world);
        let picked = self.pick_up(store, world, player.account, false);
        let cornerstone = picked.map_or(Ok(None), |(_, pickup, saved)| {
            events.extend(pickup);
            saved
        });
        let flushed = match self.instances.get_mut(&world) {
            Some(instance) => instance.flush(store),
            None => Ok(0),
        };
        let items = self.write_items(store, player.account);
        if let Err(err) = &items {
            warn!(account = %player.account, error = %err, "writing the player's inventory on leave failed; it stays unsaved");
        }
        let saved = match (cornerstone, flushed) {
            (Ok(cornerstone_revision), Ok(chunks_written)) => Ok(SaveSummary {
                cornerstone_revision,
                chunks_written,
                items_written: 0,
            }),
            (Err(err), Ok(_)) => Err(err),
            (Ok(_), Err(err)) => {
                warn!(world = %world, error = %err, "writing block edits on leave failed; they stay pending");
                Err(err)
            }
            (Err(err), Err(flush_err)) => {
                warn!(world = %world, error = %flush_err, "writing block edits on leave failed; they stay pending");
                Err(err)
            }
        };
        let saved = match (saved, items) {
            (Ok(summary), Ok(items_written)) => Ok(SaveSummary {
                items_written,
                ..summary
            }),
            (Err(err), _) | (Ok(_), Err(err)) => Err(err),
        };
        Ok(Departure {
            world,
            account: player.account,
            events,
            saved,
        })
    }

    /// A player moved or turned, going at `velocity` (trvd: its `MovementUpdate`'s; a velocity
    /// not finite counts as 0). Positions must be finite and within
    /// [`InstanceConfig::movement_margin`] of the world's bounds.
    pub fn move_player(
        &mut self,
        session: SessionId,
        position: Position,
        rotation: Rotation,
        velocity: [f32; 3],
    ) -> Result<Vec<Outgoing>, WorldError> {
        self.moved(session, (position, rotation, velocity), None)
    }

    /// [`Registry::move_player`] by a move that arrived at `arrived`: a throw that arrives after
    /// it leaves from the player carried on along `velocity` (`crate::ability_entities`).
    pub fn move_player_at(
        &mut self,
        session: SessionId,
        position: Position,
        rotation: Rotation,
        velocity: [f32; 3],
        arrived: Instant,
    ) -> Result<Vec<Outgoing>, WorldError> {
        self.moved(session, (position, rotation, velocity), Some(arrived))
    }

    /// The move of [`Registry::move_player`] and [`Registry::move_player_at`], then a delve's move
    /// hooks (`crate::delves::hooks::moved`).
    fn moved(
        &mut self,
        session: SessionId,
        (position, rotation, velocity): (Position, Rotation, [f32; 3]),
        arrived: Option<Instant>,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let instance = self.located_mut(session)?;
        let from = (instance.sim.players.get(&session)).map(|player| player.position.to_array());
        let mut events = instance.move_player(session, position, rotation, velocity, arrived)?;
        let now = arrived.unwrap_or_else(Instant::now);
        events.extend(crate::delves::hooks::moved(instance, session, from, now));
        events.extend(crate::geode::hooks::moved(instance, session, from, now));
        Ok(events)
    }

    /// `session`'s client finished its teleport (trvd's `FinishTeleport`): a delve's hooks
    /// (`crate::delves::hooks::teleported`); nothing in another world.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a session in no world.
    pub fn teleport_finished(
        &mut self,
        session: SessionId,
        now: Instant,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let instance = self.located_mut(session)?;
        let mut events = crate::delves::hooks::teleported(instance, session, now);
        events.extend(crate::geode::hooks::teleported(instance, session, now));
        Ok(events)
    }

    /// `session`'s player landed at `now` after being in the air (trvd's `Actions::landed`): a
    /// cave's hook (`crate::geode::hooks::on_landed`); nothing in another world.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a session in no world.
    pub fn geode_landed(
        &mut self,
        session: SessionId,
        now: Instant,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let instance = self.located_mut(session)?;
        Ok(crate::geode::hooks::landed(instance, session, now))
    }

    /// `session`'s client is told at `now` that it leaves its world, its `WORLD_TRANSFER` going
    /// out next: in a delve's world everything it was shown told gone to it, for the frame after
    /// the transfer, and nothing shown to it after (`Instance::view_left`, gap-2-9 rule 8);
    /// nothing in another world. Its leave comes when its connection ends.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a session in no world.
    pub fn depart(
        &mut self,
        session: SessionId,
        now: Instant,
    ) -> Result<Vec<Outgoing>, WorldError> {
        Ok(self.located_mut(session)?.view_left(session, now))
    }

    /// `session`'s player began an interaction with `entity`, its request `seq`, at `now`: the
    /// delve's hook when `entity` is a delve device (`crate::delves::hooks::on_interact`); `None`
    /// when it is none, or the session is in no world, for the world's own routes.
    pub fn delve_interaction(
        &mut self,
        session: SessionId,
        entity: EntityId,
        seq: i64,
        now: Instant,
    ) -> Option<Vec<Outgoing>> {
        let instance = self.located_mut(session).ok()?;
        if let Some(events) = crate::delves::hooks::interacted(instance, session, entity, seq, now)
        {
            return Some(events);
        }
        crate::geode::hooks::interacted(instance, session, entity, seq, now)
    }

    /// A player turned on the spot: [`Registry::move_player`] at the player's current position, for
    /// a host that learns a facing on its own (the real client's `MovementUpdate` carries none;
    /// docs/research/s1-gameplay-messages.md section 3.1).
    pub fn rotate_player(
        &mut self,
        session: SessionId,
        rotation: Rotation,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let instance = self.located_mut(session)?;
        let (position, velocity, moved_at) = instance
            .player_state(session)
            .map(|player| (player.position, player.velocity, player.moved_at))
            .ok_or(WorldError::UnknownSession(session))?;
        instance.move_player(session, position, rotation, velocity, moved_at)
    }

    /// A player's facing alone, for a host that tells the others of the turn itself (the real
    /// client's `SetInput`): kept for the player's next movement and its arrival elsewhere, with
    /// none of [`Registry::rotate_player`]'s events, which such a host does not send.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a session in no world, [`WorldError::InvalidPosition`]
    /// for a facing that is not finite.
    pub fn set_facing(&mut self, session: SessionId, rotation: Rotation) -> Result<(), WorldError> {
        self.located_mut(session)?.set_facing(session, rotation)
    }

    /// The client of `session`'s player has loaded its world ([`PlayerSeed::loading`]): mobs may
    /// fight it from now on. Returns whether it was still loading.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a session in no world.
    pub fn client_loaded(&mut self, session: SessionId) -> Result<bool, WorldError> {
        self.located_mut(session)?.client_loaded(session)
    }

    /// A player switches class: to any class of the catalog; where classes are owned
    /// ([`RegistryOptions::starter_class`]) one it does not own is a trial (`crate::class`), refused
    /// while it owns none (its starter not yet picked). The class is stored first
    /// (`profile_meta.active_class_id`, keeping the row's other fields), then the others are told;
    /// if the store fails nothing changes. The switch drops the player's interaction and ends,
    /// with their removals, the effects that come from an item of a self-cast the engine began on
    /// it ([`crate::abilities`]), and resets the fuel pools a switch resets and drops the others
    /// of 0x1CC's f1 map ([`crate::fuel`]). The caller then calls [`Registry::switch_cooldowns`]
    /// and [`Registry::wear`].
    pub fn switch_class(
        &mut self,
        store: &mut Store,
        session: SessionId,
        class: ClassId,
    ) -> Result<Vec<Outgoing>, WorldError> {
        Ok(self.switch_class_starting(store, session, class, &[])?.0)
    }

    /// [`Registry::switch_class`], and on a trial's first play of the class (no progress in it
    /// yet) the class at level 1 with `starter`, its starter items at their slots, each in its
    /// slot when that is empty, as the game's `SetClass` does for a class at level 0 (components.md
    /// 0x14, FACT `FUN_1406469c0`); an owned class had them at its grant
    /// ([`Registry::grant_class`]). The slots they changed come too, noted for the flush, for the
    /// switch's own update.
    ///
    /// # Errors
    ///
    /// As [`Registry::switch_class`].
    pub fn switch_class_starting(
        &mut self,
        store: &mut Store,
        session: SessionId,
        class: ClassId,
        starter: &[(ContainerKind, usize, ItemStack)],
    ) -> Result<(Vec<Outgoing>, InventoryUpdate), WorldError> {
        if !self.content.classes.contains(class) {
            return Err(WorldError::UnknownClass(class));
        }
        let (_, instance) = self.located(session)?;
        let player = instance
            .player_state(session)
            .ok_or(WorldError::UnknownSession(session))?;
        if player.class == class {
            return Ok((Vec::new(), InventoryUpdate::default()));
        }
        let account = player.account;
        let fresh = !player.progress.contains_key(&class);
        let trial = match self.options.starter_class {
            Some(_) => {
                let owned = store.profile().owned_classes(account)?;
                if owned.is_empty() {
                    return Err(WorldError::ClassNotOwned(class));
                }
                !self.owns(&owned, class)
            }
            None => false,
        };
        persist_class(store, account, class)?;
        let ids = self.entity_ids().clone();
        let mut started = InventoryUpdate::default();
        if let Some(player) = self.player_mut(session) {
            player.trial = trial;
            if trial && fresh {
                player.progress.insert(class, Progress::START);
                started = crate::grants::put_empty(&mut player.inventory, starter, &ids);
            }
        }
        self.note_inventory(account, &started, None);
        let instance = self.located_mut(session)?;
        let mut events = instance.set_class(session, class)?;
        // The pools its definitions name go back to 0, stamped by the wall clock, as the switch
        // takes no `now` (ours; a pool at 0 waits on no clock).
        let entity = instance.player_state(session).map(|player| player.entity);
        let fuel = entity.map(|entity| instance.sim.switch_fuel(entity, Instant::now()));
        events.extend(fuel.unwrap_or_default());
        // The switch drops the interaction and ends the effects of the self-casts' items it began.
        events.extend(self.leave_class(session));
        // The new class's gear is bound but for what it may not wear, as the switch's 0x84 shows.
        let unbound = self.unwearable_of(session);
        if let Some(player) = self.player_mut(session) {
            player.unbound = unbound;
        }
        events.extend(self.restat(session, Restat::ALL));
        Ok((events, started))
    }

    /// Whether `session`'s player plays its class as a trial (`crate::class`); false for a player
    /// in no world.
    #[must_use]
    pub fn on_trial(&self, session: SessionId) -> bool {
        self.player(session).is_some_and(|player| player.trial)
    }

    /// Grants `class` to the player of `session` (a gameplay write to libretrv-store's class
    /// collection), so that it may switch to it, and puts each of `starter`, the class's starter
    /// items at their slots, in its slot when that is empty: the game's `SetClass` grants them on
    /// the class's first play (components.md 0x14, FACT `FUN_1406469c0`), and a filled slot gets
    /// nothing (ours: no second weapon for an account that holds it). A grant of the class it
    /// plays as a trial ends the trial: its stats take the owned class's bit back, told with the
    /// events (`crate::class`). `None` when the player owned the class before; else what the
    /// starter items changed, noted for the flush and with the events that tell it, which a
    /// caller that tells the change itself leaves out.
    pub fn grant_class(
        &mut self,
        store: &mut Store,
        session: SessionId,
        class: ClassId,
        starter: &[(ContainerKind, usize, ItemStack)],
    ) -> Result<Option<crate::grants::HeldChange>, WorldError> {
        let key = &self
            .content
            .classes
            .get(class)
            .ok_or(WorldError::UnknownClass(class))?
            .key;
        let (_, instance) = self.located(session)?;
        let account = instance
            .player_state(session)
            .ok_or(WorldError::UnknownSession(session))?
            .account;
        if !store.profile().grant_class_local(account, key)? {
            return Ok(None);
        }
        let ids = self.entity_ids().clone();
        let player = self
            .player_mut(session)
            .ok_or(WorldError::UnknownSession(session))?;
        let update = crate::grants::put_empty(&mut player.inventory, starter, &ids);
        let ended = player.trial && player.class == class;
        if ended {
            player.trial = false;
        }
        self.note_inventory(account, &update, None);
        let mut events = self.gear_outcome(session, update.clone(), &[]);
        if ended {
            let what = Restat {
                class: true,
                equipment: false,
            };
            events.extend(self.restat(session, what));
        }
        Ok(Some(crate::grants::HeldChange {
            online: true,
            update,
            events,
        }))
    }

    // blocks

    /// A player places a block (trvd: `SetPlacement`). Refused outside the world's bounds, inside
    /// any protected area, in a plot's column the client's policy closes ([`crate::EditCause`]),
    /// or for a block that is not in the palette
    /// ([`WorldError::EditRejected`] carries the block really there). Accepted world edits are
    /// written by the next flush; edits inside the player's own cornerstone belong to the
    /// cornerstone.
    pub fn edit_block(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        block: Block,
    ) -> Result<EditApplied, WorldError> {
        self.located_mut(session)?
            .edit(session, pos, block, EditCause::Place)
    }

    /// A player places `block`, which its held item `item` places, at `pos` (trvd:
    /// `SetPlacement`), as [`Registry::edit_block`], one `item` leaving its build bag (OBSERVED,
    /// docs/research/drops.md), its cell carrying `word` as its data word where that is given (the
    /// building tool's rotation); refused ([`RejectReason::NotHeld`]) when it holds none.
    ///
    /// # Errors
    ///
    /// As [`Registry::edit_block`].
    pub fn place_held_block(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        block: Block,
        item: &str,
        word: Option<u32>,
    ) -> Result<EditApplied, WorldError> {
        let at = self.held_slot(session, pos, item)?;
        let seed = (self.content.plants.item(item)).filter(|plant| plant.kind == SPROUT_KIND);
        let mut applied = match seed.map(|seed| seed.refusals) {
            Some(refusals) => {
                let planted = self.wall_ms(Instant::now());
                let instance = self.located_mut(session)?;
                instance.plant(session, pos, block, (item, refusals), planted)?
            }
            None => (self.located_mut(session)?).edit_worded(
                session,
                pos,
                block,
                word,
                EditCause::Place,
            )?,
        };
        if applied.change.is_some() {
            let spent = self.spend(session, at);
            applied.events.extend(spent);
            if let Ok(instance) = self.located_mut(session) {
                let placed = instance.placed_block(session, Instant::now());
                applied.events.extend(placed);
            }
        }
        Ok(applied)
    }

    /// `session`'s player chose the block of its build bag slot `at` to place, or put it away
    /// (`None`, leaving build mode): the block its mount lays where it lays the chosen one
    /// (`Registry::lay_chosen`).
    pub fn choose_block(&mut self, session: SessionId, at: Option<usize>) {
        if let Some(player) = self.player_mut(session) {
            player.chosen_block = at;
        }
    }

    /// `session`'s player builds, with the framework item `item` of its build bag placed at `pos`,
    /// the framework whose blocks are `cells` ([`crate::frameworks`]): one `item` leaves the bag
    /// when a block was placed, and the wear of each cell it changed ends. What the players are
    /// told, and the cells that changed.
    ///
    /// # Errors
    ///
    /// [`RejectReason::NotHeld`] when the bag holds no `item`, else as the framework's cells are
    /// refused ([`WorldError::EditRejected`]), nothing placed.
    pub fn build_framework(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        item: &str,
        cells: &[BlockChange],
    ) -> Result<(Vec<Outgoing>, Vec<BlockPos>), WorldError> {
        let at = self.held_slot(session, pos, item)?;
        let (mut events, placed) = (self.located_mut(session)?).build_framework(session, cells)?;
        if !placed.is_empty() {
            events.extend(self.spend(session, at));
        }
        if let Some(world) = self.world_of(session) {
            for &cell in &placed {
                self.forget_wear(world, cell);
            }
        }
        Ok((events, placed))
    }

    /// How many of `item` the build bag of `session`'s player holds, all its slots together: the
    /// count a dragged line of the block is capped by (trvd's `crate::world::build`; INFERRED
    /// that the client's count is the bag's).
    #[must_use]
    pub fn held_count(&self, session: SessionId, item: &str) -> u64 {
        let Ok((_, instance)) = self.located(session) else {
            return 0;
        };
        let bag = instance
            .player_state(session)
            .and_then(|player| player.inventory.container(ContainerKind::Build));
        let slots = bag.into_iter().flat_map(|bag| bag.slots().flatten());
        let held = slots.filter(|slot| slot.item.prefab.eq_ignore_ascii_case(item));
        held.map(|slot| u64::from(slot.count)).sum()
    }

    /// Whether `session`'s player may place a block at `pos` now: the edit's own rules (bounds,
    /// protected areas, cornerstones, a placed object's cell), asked without placing anything, so
    /// that a dragged line is refused whole (trvd's `crate::world::build`).
    #[must_use]
    pub fn may_place(&self, session: SessionId, pos: BlockPos) -> bool {
        self.located(session)
            .is_ok_and(|(_, instance)| instance.may_place(session, pos))
    }

    /// The first of the client's placement rules `rules` (an item's 0x64 section 1 field 4) that
    /// refuses the item at `pos` in the world of `session`'s player, as its bit
    /// ([`crate::placement_rules`]); `None` when none does, or the player is in no world.
    #[must_use]
    pub fn placement_refusal(&self, session: SessionId, pos: BlockPos, rules: i64) -> Option<i64> {
        let (_, instance) = self.located(session).ok()?;
        instance.placement_refusal(pos, rules)
    }

    /// The build bag slot of `session`'s player that a placement at `pos` takes `item` from: the
    /// first that holds it (ours), else the placement's refusal ([`RejectReason::NotHeld`]).
    fn held_slot(
        &self,
        session: SessionId,
        pos: BlockPos,
        item: &str,
    ) -> Result<usize, WorldError> {
        let (_, instance) = self.located(session)?;
        let bag = instance
            .player_state(session)
            .and_then(|player| player.inventory.container(ContainerKind::Build));
        bag.and_then(|bag| {
            bag.slots().position(|slot| {
                slot.as_ref()
                    .is_some_and(|slot| slot.item.prefab.eq_ignore_ascii_case(item))
            })
        })
        .ok_or_else(|| instance.object_rejection(pos, RejectReason::NotHeld))
    }

    /// Takes one of the item in build bag slot `at` from `session`'s player, as a placement does:
    /// noted for the flush and told as any change of its items.
    fn spend(&mut self, session: SessionId, at: usize) -> Vec<Outgoing> {
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let account = player.account;
        let Ok(update) = player.inventory.take(ContainerKind::Build, at, 1) else {
            return Vec::new();
        };
        self.note_inventory(account, &update, None);
        self.gear_outcome(session, update, &[])
    }

    // placed objects

    /// A player places an object spawned from `path` on the block cell `cell`, turned by
    /// `rotation` quarter turns (crate::objects). Refused ([`WorldError::EditRejected`]) outside
    /// the world's bounds, inside a protected area or another player's cornerstone, on a cell
    /// that holds a block or an object, past [`crate::MAX_WORLD_OBJECTS`], or for a path or
    /// rotation that cannot be stored. The object is stored at once (a gameplay write, not
    /// audited; in the player's own cornerstone it is its fixture instead, crate::cornerstone) and
    /// shown to every player of the world that holds its column
    /// ([`Instance::has_column`]), with its entity id drawn when one does ([`ObjectView::entity`]).
    pub fn place_object(
        &mut self,
        store: &mut Store,
        session: SessionId,
        path: &str,
        cell: BlockPos,
        rotation: u8,
    ) -> Result<ObjectPlacement, WorldError> {
        self.put_object(store, session, path, cell, rotation, None)
    }

    /// A player places the object its held item `object` places (trvd: `SetPlacement`), as
    /// [`Registry::place_object`] does, and one of the item leaves its build bag (OBSERVED,
    /// docs/research/drops.md). The object keeps the item, which its owner gets back
    /// ([`Registry::remove_object`]). Refused ([`RejectReason::NotHeld`]) when the bag holds none.
    ///
    /// # Errors
    ///
    /// As [`Registry::place_object`].
    pub fn place_held_object(
        &mut self,
        store: &mut Store,
        session: SessionId,
        object: &ObjectItem,
        cell: BlockPos,
        rotation: u8,
    ) -> Result<ObjectPlacement, WorldError> {
        let at = self.held_slot(session, cell, &object.item)?;
        let item = Some(object.item.as_str());
        let mut placement = self.put_object(store, session, &object.spawn, cell, rotation, item)?;
        let spent = self.spend(session, at);
        placement.events.extend(spent);
        Ok(placement)
    }

    /// [`Registry::place_object`], the object keeping `item`, the one it was placed from.
    fn put_object(
        &mut self,
        store: &mut Store,
        session: SessionId,
        path: &str,
        cell: BlockPos,
        rotation: u8,
        item: Option<&str>,
    ) -> Result<ObjectPlacement, WorldError> {
        let (world, account) = self.account_in(session)?;
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownSession(session))?;
        let spec = ObjectSpec {
            path: path.to_owned(),
            cell,
            rotation,
        };
        let target = instance
            .check_object_site(Some(account), &spec, &HashSet::new())
            .map_err(|reason| instance.object_rejection(cell, reason))?;
        if let EditTarget::Cornerstone(owner) = target {
            let item = item.map(str::to_owned);
            let (object, events) = instance
                .add_fixture(owner, spec, item)
                .ok_or(CornerstoneRejection::NotPlaced)?;
            return Ok(ObjectPlacement { object, events });
        }
        let stored = store.objects().place(
            world,
            &NewObject {
                path: spec.path,
                pos: cell.to_array(),
                rotation,
                owner: Some(account),
                item: item.map(str::to_owned),
            },
        )?;
        let (object, events) = instance.add_object(ObjectView::from(stored));
        Ok(ObjectPlacement { object, events })
    }

    /// A player takes its own object at `cell` away. Refused ([`WorldError::EditRejected`]) when
    /// none stands there, when it is not the player's, or where the guard refuses the player an
    /// edit (outside the bounds, protected, another's cornerstone). Removed from the store at once
    /// (not audited) and from every player's view. The item it was placed from comes back at
    /// `now` as its cube ([`Registry::drop_loot`]): an object is an entity, so the client draws no
    /// cube of its own (ours). Admins take any object with [`Registry::admin_remove_objects`],
    /// which gives nothing.
    pub fn remove_object(
        &mut self,
        store: &mut Store,
        session: SessionId,
        cell: BlockPos,
        now: Instant,
    ) -> Result<ObjectRemoval, WorldError> {
        let (world, account) = self.account_in(session)?;
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownSession(session))?;
        let id = instance
            .check_object_removal(account, cell)
            .map_err(|reason| instance.object_rejection(cell, reason))?;
        // A post in use stays until its trades end (crate::trade).
        let entity = instance.object(id).and_then(|object| object.entity);
        if entity.is_some_and(|post| self.post_in_use(post)) {
            return Err(crate::trade::TradeRefusal::PostInUse.into());
        }
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownSession(session))?;
        let item = match instance.fixture_item(id) {
            Some(item) => item,
            None => {
                // A chest's emptied slots go first, so that the store sees it empty
                // (crate::chests).
                let (_, failed) = self.chests.flush(store);
                if let Some(error) = failed {
                    return Err(error);
                }
                let removed = store.objects().remove(id)?;
                self.chests.forget(id);
                removed.item
            }
        };
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownSession(session))?;
        let (object, mut events) = instance
            .take_object(id)
            .ok_or(WorldError::UnknownSession(session))?;
        if let Some(item) = item {
            let drop = LootDrop {
                owner: session,
                at: Position::centre_of(cell),
                items: vec![ItemStack::new(item, 1)],
            };
            match self.drop_loot(world, drop, now) {
                Ok(outcome) => events.extend(outcome.events),
                Err(error) => warn!(%session, %error, "a picked-up object's item failed"),
            }
        }
        Ok(ObjectRemoval { object, events })
    }

    /// The plots and placed objects of `session`'s player's world it is shown when it enters:
    /// [`crate::WorldEvent::PlotShown`] per plot, then [`crate::WorldEvent::ObjectPlaced`] per
    /// object in its columns, in id order ([`ObjectView::entity`]).
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world.
    pub fn show_objects(&mut self, session: SessionId) -> Result<Vec<Outgoing>, WorldError> {
        Ok(self.located_mut(session)?.show_objects(session))
    }

    // map columns (crate::stream)

    /// trvd's map-data connection sends the entry's map columns of `world` to the player of
    /// `entity` before it joins: the variant they go out in, whether open (the protection switch
    /// in force now), which the registry records for the player's join, so that a switch before
    /// the join sends the player its columns again ([`crate::stream`]). `None`, and nothing
    /// recorded, where the world is not loaded or keeps no column views.
    pub fn entry_columns(&mut self, world: WorldId, entity: EntityId) -> Option<bool> {
        self.instances.get_mut(&world)?.entry_columns(entity)
    }

    /// The next map columns the player of `session` is sent again after a protection switch
    /// ([`Registry::set_protection`]) or a switch while it entered ([`Registry::join`]), at most
    /// `budget` of them, nearest first: [`crate::WorldEvent::ColumnsDue`] in the variant in force,
    /// then [`crate::WorldEvent::ObjectPlaced`] per placed object in them. A column it no longer
    /// holds is left out. Nothing when nothing is queued, `budget` is 0 or the player is in no
    /// world. trvd asks for these before [`Registry::columns_due`].
    pub fn resend_due(&mut self, session: SessionId, budget: usize) -> Vec<Outgoing> {
        self.located_mut(session)
            .map(|instance| instance.resend_due(session, budget))
            .unwrap_or_default()
    }

    /// The client of `entity`'s player in `world` reported its draw distance, `draw` blocks
    /// (`0x0E7F02AC` f0, FACT): map streaming sends it columns within that distance and forgets a
    /// column only once the client may have dropped it ([`crate::stream`]). Before the player
    /// joins, its join takes it. Nothing where the world is not loaded or keeps no column views.
    pub fn set_draw_distance(&mut self, world: WorldId, entity: EntityId, draw: u32) {
        if let Some(instance) = self.instances.get_mut(&world) {
            instance.set_draw_distance(entity, draw);
        }
    }

    /// The player of `session` lacks the map column at `origin` (`WORLD_COLUMN_REQUEST`, FACT,
    /// docs/research/protocol-map/world.md section 2.4): a column it holds is queued first for
    /// [`Registry::resend_due`]; returns whether it was ([`crate::stream`]).
    pub fn column_requested(&mut self, session: SessionId, origin: [i32; 2]) -> bool {
        if origin.iter().any(|v| v.rem_euclid(COLUMN_EDGE) != 0) {
            return false;
        }
        self.located_mut(session)
            .is_ok_and(|instance| instance.column_requested(session, origin))
    }

    /// What map streaming sends the player of `session` now ([`crate::stream`]): the columns due,
    /// nearest first, at most `budget` ([`crate::WorldEvent::ColumnsDue`]), then their objects; a
    /// `budget` of 0 sends none and only forgets the columns its client may have dropped (trvd
    /// calls with every movement update, so that no position goes unseen). A trade or listing of
    /// the player's at a placed post whose column it no longer holds is cancelled then
    /// (`crate::trade`; ours).
    pub fn columns_due(&mut self, session: SessionId, budget: usize) -> Vec<Outgoing> {
        let mut events = self
            .located_mut(session)
            .map(|instance| instance.columns_due(session, budget))
            .unwrap_or_default();
        events.extend(self.leave_posts_out_of_view(session, Instant::now()));
        events
    }

    /// The player of `session` was sent `TeleportTo (to)`: the map columns around `to` it lacks,
    /// nearest first in the official square spiral, at most `budget`
    /// ([`crate::WorldEvent::ColumnsDue`]), then their objects, to go out at once whatever the
    /// stream's pacing (`crate::stream`, "Teleports"), and whether the ground pool is making more
    /// of the first `budget` it lacks, which a later call sends. Until it is reported near `to`, a
    /// position its client sent before it took the teleport forgets none of them. Nothing for a
    /// player in no world, a world that streams nothing or a `budget` of 0.
    pub fn teleport_burst(
        &mut self,
        session: SessionId,
        to: Position,
        budget: usize,
    ) -> (Vec<Outgoing>, bool) {
        self.located_mut(session)
            .map(|instance| instance.teleport_burst(session, to, budget))
            .unwrap_or_default()
    }

    /// Whether map streaming may still have columns due to the player of `session`
    /// ([`crate::stream`]): its last [`Registry::columns_due`] left some unsent (the ground pool
    /// had not made them yet, or they were past its budget), or had no budget where it stood
    /// then. A column the pool makes goes at the next call, so trvd calls again at every think
    /// while this holds, not only with a movement update; false before the first call, for a
    /// player in no world and in a world that streams nothing.
    pub fn stream_waits(&self, session: SessionId) -> bool {
        self.located(session)
            .is_ok_and(|(_, instance)| instance.stream_waits(session))
    }

    // spawned mobs (crate::mobs)

    /// Brings `count` mobs of `seed`'s kind into being at `now` beside the player of `session`
    /// (trvd: an admin's `!spawn`), one per offset of tuning.yaml's `admin_spawn`
    /// ([`crate::mobs::mob_place`]), told to every player ([`crate::WorldEvent::MobSpawned`]).
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidMaxHealth`] for a seed whose health is not finite and above 0,
    /// [`WorldError::UnknownSession`] for a player in no world, [`WorldError::TooManyMobs`] when
    /// the world would keep more than its `world.max_mobs`; no id is drawn then.
    pub fn spawn_mobs(
        &mut self,
        session: SessionId,
        seed: MobSeed,
        count: usize,
        now: Instant,
    ) -> Result<MobsSpawned, WorldError> {
        if !(seed.max_health.is_finite() && seed.max_health > 0.0) {
            return Err(WorldError::InvalidMaxHealth);
        }
        self.located_mut(session)?
            .spawn_mobs(session, &seed, count, now)
    }

    /// The mobs `mobs` of `world` may act now (trvd: their activation, sent 40 ms after their
    /// births): [`crate::WorldEvent::MobActivated`] of each the world still keeps, to each of
    /// `told` ([`MobsSpawned::told`]) still in it. A player who entered since was shown the mobs
    /// activated already ([`Registry::show_mobs`]). Nothing for a world not loaded.
    pub fn activate_mobs(
        &self,
        world: WorldId,
        mobs: &[EntityId],
        told: &[SessionId],
    ) -> Vec<Outgoing> {
        self.instances
            .get(&world)
            .map(|instance| instance.activate_mobs(mobs, told))
            .unwrap_or_default()
    }

    /// The live mobs of the world of `session`'s player as a newcomer is shown them at `now`, in
    /// spawn order: those it is shown, the ones near it at its join (tuning.yaml's
    /// `world.mob_view_enter`; the others as it comes near them), each its birth
    /// ([`crate::WorldEvent::MobSpawned`]), activation, effects, then its move, state and health
    /// where they differ.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world.
    pub fn show_mobs(&self, session: SessionId, now: Instant) -> Result<Vec<Outgoing>, WorldError> {
        let (_, instance) = self.located(session)?;
        Ok(instance.show_mobs(session, now))
    }

    /// Takes every spawned mob of the world of `session`'s player away (trvd: `!despawn`), the
    /// dead ones not yet gone among them, and tells every player of it where each was at `now`
    /// ([`crate::WorldEvent::MobRemoved`]).
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world.
    pub fn despawn_mobs(
        &mut self,
        session: SessionId,
        now: Instant,
    ) -> Result<MobsRemoved, WorldError> {
        let (removed, events) = self.located_mut(session)?.despawn_mobs(now);
        Ok(MobsRemoved { removed, events })
    }

    /// An admin's kill of `session`'s living player at `now`: all its health taken by no one's
    /// hit, never saved, then its death or knockout as a hit's (a fall out of a map's,
    /// `Sim::fall_out`), every player present told.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world.
    pub fn kill_player(
        &mut self,
        session: SessionId,
        now: Instant,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let instance = self.located_mut(session)?;
        let alive = (instance.sim.players.get(&session)).is_some_and(|p| p.death.is_none());
        Ok(if alive {
            instance.sim.fall_out(session, now)
        } else {
            Vec::new()
        })
    }

    /// An admin's kill (`trvctl mob kill`): the live mobs within `reach` blocks of `session`'s
    /// player, a dungeon's bosses alone when `bosses`, each dying as a hit of the player's would
    /// kill it, a boss's dungeon cleared at its next check as by any other kill.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world.
    pub fn kill_mobs(
        &mut self,
        session: SessionId,
        reach: f32,
        bosses: bool,
        now: Instant,
    ) -> Result<MobsKilled, WorldError> {
        let (killed, events) = self
            .located_mut(session)?
            .kill_mobs(session, reach, bosses, now);
        Ok(MobsKilled { killed, events })
    }

    // combat (crate::combat)

    /// A strike of `session`'s player at `now` with the attack `damage` ([`crate::combat`]; `None`
    /// hits as [`crate::combat::unknown_attack`]): the mobs in spawn order, in PvP the players
    /// `sees` accepts, then the chests ([`StrikeOutcome::events`]).
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world.
    pub fn strike(
        &mut self,
        session: SessionId,
        strike: Strike,
        damage: Option<&DamageInfo>,
        now: Instant,
        sees: &dyn Fn(EntityId) -> bool,
    ) -> Result<StrikeOutcome, WorldError> {
        self.strike_with(session, strike, (damage, None), now, sees)
    }

    /// [`Registry::strike`] of an engine-run melee `melee`: each mob and player it lands on takes
    /// its hit's f16 and the attacker its f20 once, as an engine's hit
    /// ([`crate::ability_entities`]), and a hit override the attacker holds for its slot type
    /// deals its own hit in place of the item's.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world.
    pub fn strike_with(
        &mut self,
        session: SessionId,
        strike: Strike,
        (damage, melee): (Option<&DamageInfo>, Option<EngineMelee<'_>>),
        now: Instant,
        sees: &dyn Fn(EntityId) -> bool,
    ) -> Result<StrikeOutcome, WorldError> {
        let damage = damage.copied().unwrap_or_else(|| {
            let combat = &self.content.data.tuning().combat;
            crate::combat::unknown_attack(HitKind::of(&strike), combat)
        });
        let world = self
            .world_of(session)
            .ok_or(WorldError::UnknownSession(session))?;
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownSession(session))?;
        let damage = (&damage, melee);
        let mut outcome = instance.strike(session, strike, damage, now, &mut self.dice, sees)?;
        outcome.events.extend(self.settle_deaths(world, now));
        let restat = self.restat_level_ups(&outcome.events);
        outcome.events.extend(restat);
        let dropped = self.drop_broken_chests(world, now);
        outcome.events.extend(dropped);
        outcome.events.extend(self.drop_broken_pinatas(world, now));
        Ok(outcome)
    }

    /// The loot of the dungeon chests broken in `world` since the last call
    /// ([`Instance::take_broken`]), one roll of the registry's dice each: each of its looters
    /// ([`Instance::chest_looters`], within its prefab's 0x4E f19, loot.yaml's `near`) gets its
    /// own pieces ([`crate::drops::of_chest`]) and its own roll
    /// of the prefab's tags at its run's difficulty or Normal's ([`crate::loot_tags`]), both at
    /// the world's zone level or a run's room's floor's, in its dungeon's biome, falling where the
    /// chest stood; then the
    /// player whose chain broke it is told it broke one. A delve's castle plugin chest pays so, by
    /// its own prefab ([`crate::delves::objects`]); the delve's other chests pay their own way.
    pub(crate) fn drop_broken_chests(&mut self, world: WorldId, now: Instant) -> Vec<Outgoing> {
        let Some(instance) = self.instances.get_mut(&world) else {
            return Vec::new();
        };
        let broken = instance.take_broken();
        if broken.is_empty() {
            return Vec::new();
        }
        // A delve's chests are its own (crate::delves::chests), but a castle plugin's, which pays
        // as a dungeon chest of its prefab (crate::delves::objects).
        let plugin =
            crate::dungeon_runs::Prop::Delve(crate::delves::devices::DeviceKind::PluginChest);
        let (delve, broken): (Vec<_>, Vec<_>) = (broken.into_iter()).partition(|chest| {
            matches!(chest.prop, crate::dungeon_runs::Prop::Delve(_)) && chest.prop != plugin
        });
        let paid = self.pay_delve_chests(world, delve, now);
        let Some(instance) = self.instances.get_mut(&world) else {
            return paid;
        };
        let content = Arc::clone(&self.content);
        let near = content.data.loot().near;
        let difficulty = instance.pads().and_then(|pads| pads.difficulty());
        let difficulty = difficulty.map_or(0, |difficulty| difficulty as usize);
        let chests: Vec<_> = (broken.into_iter())
            .map(|chest| {
                let (by, at, prop) = (chest.by, chest.at, chest.prop);
                // A plugin chest's prefab is its device's.
                let device = instance.sim.ents.device.get(&chest.entity);
                let path = device.map_or(content.data.prop_prefab(prop), |device| &device.prefab);
                let prefab = content.prefabs.get(path);
                let loot = prefab.and_then(|prefab| prefab.loot);
                let reach = loot.map_or(near.reach, |loot| loot.reach);
                let looters = instance.chest_looters(by, at, (reach, near.most));
                let fell = Fell {
                    source: crate::loot_tags::Source::Chest,
                    tags: prefab.map_or(&[][..], |prefab| &prefab.tags),
                    loot,
                    at,
                    roll_at: (difficulty, zone_at(instance, at)),
                    biome: prop.chest_biome(),
                };
                (by, prop, fell, looters)
            })
            .collect();
        let mut events = paid;
        for (by, prop, fell, looters) in chests {
            let at = fell.at;
            events.extend(self.drop_each(world, &fell, &looters, now, "a dungeon chest's"));
            if let Some(role) = prop.chest_role() {
                let biome = prop.chest_biome();
                let broken = crate::WorldEvent::ChestBroken { role, at, biome };
                events.push(Outgoing::new(by, broken));
            }
        }
        events
    }

    /// The game weekdays on at `now` for loot rolls (a bit each, Monday's the lowest): today's,
    /// every one in a Bonus Week ([`Bonuses::every_day`]); and whether the player of `session` is
    /// a Patron, whose daily rolls and Daily Bonus are the larger.
    pub(crate) fn loot_days(&self, session: SessionId, now: Instant) -> (u8, bool) {
        let today = u8::try_from(crate::crafting::weekday(self.wall_ms(now))).unwrap_or(0);
        let days = if self.bonuses.every_day {
            0x7F
        } else {
            1 << today
        };
        let patron = self
            .player(session)
            .is_some_and(|player| !player.stats.holds(crate::stats::Source::Patron, &[]));
        (days, patron)
    }

    /// The loot of `fell` for each of `looters`, one roll of the registry's dice in all: its own
    /// pieces ([`crate::drops::piece_count`], [`crate::drops::of_chest`], for its class and by its
    /// Magic Find), its own roll of the tags ([`crate::loot_tags`]), of the tables its loot
    /// modifiers add ([`crate::boosts`], the Drop Booster's), of the events' on today
    /// ([`Registry::set_holiday_loot`]) and its upgrades' Vaults
    /// ([`crate::gearcraft::dungeon_bonus`]), falling where `fell` stands; a failure is logged as
    /// `source`'s.
    fn drop_each(
        &mut self,
        world: WorldId,
        fell: &Fell<'_>,
        looters: &[SessionId],
        now: Instant,
        source: &str,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let gear = &content.data.loot().gear;
        let ((difficulty, level), seed) = (fell.roll_at, self.dice.roll());
        let Some(kind) = self.instances.get(&world).map(Instance::kind) else {
            return Vec::new();
        };
        // A gem world's own gem boxes (data/loot.yaml `gem_box_colours`).
        let gem_world = self.instances.get(&world).and_then(Instance::adventure2);
        let floor = fell.loot.map_or(0, |loot| loot.floor);
        // The biome a piece fell in, for its look: a chest's own, else the ground's under it.
        let [x, y, z] = fell.at;
        let under = Position::new(x, y, z).block();
        let ground = (self.instances.get(&world)).zip(under);
        let biome =
            (fell.biome).or_else(|| ground.and_then(|(instance, at)| biome_of(instance, at)));
        let pieces_at = crate::drops::PiecesAt {
            kind,
            level,
            floor,
            biome,
            source: Some(fell.source),
        };
        let game_day = crate::crafting::game_day(self.wall_ms(now));
        let mut events = Vec::new();
        for (turn, &looter) in (1..).zip(looters) {
            let seed = crate::worldgen::mix(seed ^ turn);
            let count = fell
                .loot
                .map_or(0, |loot| crate::drops::piece_count(&loot, gear, seed));
            let wearer = self.wearer(looter).ok();
            let magic_find = self.player(looter).map_or(0.0, |player| {
                player.stats.value(crate::drops::MAGIC_FIND_STAT)
            });
            let pieces = wearer.as_ref().map(|wearer| {
                let seed = seed.rotate_left(13);
                crate::drops::of_chest(&content, pieces_at, (wearer, magic_find), count, seed)
            });
            let (pieces, raised): (Vec<ItemStack>, Vec<bool>) =
                pieces.unwrap_or_default().into_iter().unzip();
            if let Ok(dealt @ 1..) = u32::try_from(raised.len()) {
                let last = raised.iter().rposition(|&raised| raised);
                let after = last.and_then(|last| u32::try_from(raised.len() - 1 - last).ok());
                let after_raise = after;
                self.acts.push((
                    looter,
                    Act::PiecesDealt {
                        pieces: dealt,
                        after_raise,
                    },
                ));
            }
            // The looter's day of the daily rolls, counted across worlds (`ServedWorlds::finds_on`).
            let account = self.player(looter).map(|player| player.account);
            let found = account.map(|account| self.served.finds_on(account, game_day));
            let (days, patron) = self.loot_days(looter, now);
            let at_level = RollAt {
                wearer: wearer.as_ref(),
                biome: fell.biome,
                days,
                finds: found.as_ref().map(|found| (found, patron)),
                source: Some(fell.source),
                patron,
                world: gem_world.map(WorldKey::as_str),
                ..RollAt::new(difficulty, level)
            };
            let tables = &content.loot_tags;
            let tagged = tables.roll(fell.tags, at_level, seed.rotate_left(31), &content);
            if let Some(account) = account {
                for item in &tagged.daily {
                    self.served.found(account, game_day, item);
                }
            }
            let looter_entity = self.player(looter).map(|player| player.entity);
            let instance = self.instances.get(&world);
            let added = (instance.zip(looter_entity))
                .map(|(instance, entity)| instance.modifier_tables(entity, fell.tags))
                .unwrap_or_default();
            let modified = tables.roll(&added, at_level, seed.rotate_left(53), &content);
            let holiday = Arc::clone(&self.holiday_loot);
            let holiday =
                LootTags::roll_each(&holiday[..], at_level, seed.rotate_left(59), &content);
            let raised = (raised.iter().enumerate())
                .filter_map(|(at, &raised)| raised.then_some(at))
                .collect();
            // A dungeon chest's Gearcrafter's Vaults by the looter's upgrades.
            let route = content.data.vault_route();
            let subject = crate::gearcraft::Subject::of(self, looter, route);
            let held = self.player(looter).map(|player| &player.held.effects);
            let bonus = subject.zip(held).map(|(subject, held)| {
                let seed = seed.rotate_left(47);
                crate::gearcraft::dungeon_bonus(&content, (&subject, held), fell.tags, seed)
            });
            let drawn = Drawn {
                items: [
                    pieces,
                    tagged.items,
                    modified.items,
                    holiday.items,
                    bonus.unwrap_or_default(),
                ]
                .concat(),
                raised,
                ..tagged
            };
            events.extend(self.drop_drawn(world, looter, fell.at, drawn, now, source));
        }
        events
    }

    /// The mobs dead in `world` since the last call, each settled once for its killer wherever it
    /// stands and for the players in play within its prefab's 0x4E f19 (loot.yaml's `near.reach`
    /// for a prefab with none), nearest first, loot.yaml's `near.most` in all ([`Sim::looters`]):
    /// each one's kill experience at the zone level where it fell (`Sim::kill_experience`), or a
    /// fixed mob's own (mob_tiers.yaml), the kill the killer's alone (`Sim::kills_of`), none for a
    /// mob whose kill pays nothing ([`crate::kill_quests::pays`]); then, but for a `noloot` mob, a mob whose prefab
    /// has no 0x4E and a mob of a Shadow Tower run's room (its waves and vault give its loot), each
    /// one's loot ([`Registry::drop_each`]). A thrown piñata is its killer's alone, experience
    /// only: its loot is [`Registry::drop_broken_pinatas`]'.
    pub(crate) fn settle_deaths(&mut self, world: WorldId, now: Instant) -> Vec<Outgoing> {
        let Some(instance) = self.instances.get_mut(&world) else {
            return Vec::new();
        };
        let deaths = std::mem::take(&mut instance.sim.mob_deaths);
        let content = Arc::clone(&self.content);
        let near = &content.data.loot().near;
        let mut events = Vec::new();
        let mut drops = Vec::new();
        let mut kill_acts = Vec::new();
        for death in &deaths {
            let prefab = content.prefabs.get(&death.prefab);
            let loot = prefab.and_then(|prefab| prefab.loot);
            let reach = loot.map_or(near.reach, |loot| loot.reach);
            let killer = (death.killer).filter(|killer| instance.sim.players.contains_key(killer));
            let sharers = if death.pinata {
                killer.into_iter().collect()
            } else {
                (instance.sim).looters(killer, death.at, (reach, near.most), |_| true)
            };
            let kills = Sim::kills_of(death);
            if let Some(killer) = killer.filter(|_| kills > 0 && !death.pinata) {
                let killed = Act::Killed {
                    prefab: death.prefab.clone(),
                    tags: death.tags.clone(),
                };
                kill_acts.push((killer, killed));
            }
            let row = (content.data.by_prefab(&death.prefab)).map(|kind| content.data.mob(kind));
            let paid = crate::kill_quests::pays(row, &death.tags);
            if kills > 0 && paid {
                let zone = ZoneLevel::clamped(zone_of(instance, death.at).map_or(0, i64::from));
                let fixed = content.data.mob_tiers().fixed(&death.prefab);
                let fixed = fixed.and_then(|fixed| fixed.experience);
                for &sharer in &sharers {
                    let own = if Some(sharer) == killer { kills } else { 0 };
                    let gained = match fixed {
                        Some(official) => instance.sim.fixed_experience(sharer, official, own),
                        // A delve's own amounts (crate::delves::xp).
                        None if instance.delve.is_some() => {
                            let (mob, prefab) = (death.mob, &death.prefab);
                            crate::delves::xp::kill(instance, sharer, mob, prefab, zone.get(), own)
                        }
                        None => instance.sim.kill_experience(sharer, zone, death.boss, own),
                    };
                    events.extend(gained);
                }
            }
            let room = instance.pads().and_then(|pads| pads.run_at(death.at[0]));
            let lootless = (death.tags.iter()).any(|tag| tag.eq_ignore_ascii_case(NO_LOOT));
            let Some(loot) = loot.filter(|_| room.is_none() && !lootless && !death.pinata) else {
                continue;
            };
            // The ground's biome where it fell, which a roll's `biomes` read (crate::loot_tags).
            let [x, y, z] = death.at;
            let ground = Position::new(x, y, z).block();
            let fell = Fell {
                source: crate::loot_tags::Source::Kill,
                tags: &death.tags,
                loot: Some(loot),
                at: death.at,
                roll_at: (0, zone_at(instance, death.at)),
                biome: ground.and_then(|at| biome_of(instance, at)),
            };
            drops.push((fell, sharers));
        }
        self.acts.extend(kill_acts);
        for (fell, looters) in drops {
            events.extend(self.drop_each(world, &fell, &looters, now, "a mob's"));
        }
        // A dungeon whose boss fell ends now, after the kill's own (Instance::clear_fallen).
        let bosses: Vec<EntityId> = (deaths.iter())
            .filter(|death| death.boss.is_some())
            .map(|death| death.mob)
            .collect();
        if let Some(instance) = self
            .instances
            .get_mut(&world)
            .filter(|_| !bosses.is_empty())
        {
            events.extend(instance.clear_fallen(&bosses, now));
        }
        // A delve's hook, after the kill's own events (crate::delves::hooks).
        let delve = self.instances.get_mut(&world);
        if let Some(instance) = delve.filter(|instance| instance.delve.is_some()) {
            for death in &deaths {
                let killed = crate::delves::hooks::on_mob_death;
                events.extend(killed(instance, death.mob, death.killer, now));
            }
            events.extend(self.delve_kill_drops(world, &deaths, now));
        }
        // A cave's hook, after the kill's own events (crate::geode::hooks).
        if let Some(instance) = self.instances.get_mut(&world) {
            let mobs: Vec<_> = deaths
                .iter()
                .map(|death| (death.mob, death.killer))
                .collect();
            events.extend(crate::geode::hooks::mobs_died(instance, &mobs, now));
        }
        events
    }

    /// Who a quest chest that `session`'s chain broke at `at` credits (ours): `session`, then the
    /// chest's other sharers: in a Shadow Tower run's world every other player present, else every
    /// other one standing in a placed dungeon that covers it.
    #[must_use]
    pub fn chest_credited(&self, session: SessionId, at: [f32; 3]) -> Vec<SessionId> {
        let instance = self
            .world_of(session)
            .and_then(|world| self.instance(world));
        let sharers = instance.and_then(|instance| instance.chest_sharers(at));
        let others = sharers
            .into_iter()
            .flatten()
            .filter(|other| *other != session);
        std::iter::once(session).chain(others).collect()
    }

    /// The loot of the piñatas broken in `world` since the last call ([`crate::lootbox`]): one
    /// roll of the registry's dice each, its cubes at the centre of the block it broke in (OBSERVED
    /// pinatas §5.1, 106 of 106), for the other players in play within its reach, then for its
    /// thrower while it is in the world (OBSERVED 118 of 118: the others first, the thrower last).
    /// The others come in the world's player order (INFERRED, its join order), a random `others`
    /// of them in a random order when more stand near (INFERRED §5.2, 20 of 118 with a ninth
    /// player near).
    pub(crate) fn drop_broken_pinatas(&mut self, world: WorldId, now: Instant) -> Vec<Outgoing> {
        let Some(instance) = self.instances.get_mut(&world) else {
            return Vec::new();
        };
        let broken = std::mem::take(&mut instance.sim.broken_pinatas);
        let thrown = std::mem::take(&mut instance.sim.thrown_pinatas);
        self.acts
            .extend(thrown.into_iter().map(|by| (by, Act::PinataThrown)));
        let content = Arc::clone(&self.content);
        let others = content.lootboxes.pinata_others();
        let near_reach = content.data.loot().near.reach;
        let broken: Vec<_> = (broken.into_iter())
            .map(|(pinata, at)| {
                let reach = pinata.reach.unwrap_or(near_reach);
                let near = instance
                    .sim
                    .players_near(Position::new(at[0], at[1], at[2]), reach);
                let mut near: Vec<SessionId> = (near.into_iter())
                    .filter(|session| *session != pinata.thrower)
                    .collect();
                near.sort_unstable();
                let thrower = instance.sim.players.contains_key(&pinata.thrower);
                (pinata, at, near, thrower)
            })
            .collect();
        let mut events = Vec::new();
        for (pinata, at, mut near, thrower) in broken {
            let seed = self.dice.roll();
            if near.len() > others {
                let mut dice = crate::gear::Dice(seed);
                for i in 0..others {
                    let left = i64::try_from(near.len() - i).unwrap_or(1);
                    near.swap(i, i + usize::try_from(dice.below(left)).unwrap_or(0));
                }
                near.truncate(others);
            }
            let thrower = thrower.then_some((pinata.thrower, true));
            let rolling = near
                .into_iter()
                .map(|session| (session, false))
                .chain(thrower);
            // `drop_drawn` lifts it half a block.
            let at = [at[0].floor() + 0.5, at[1].floor(), at[2].floor() + 0.5];
            for (turn, (session, own)) in (1..).zip(rolling) {
                self.acts.push((session, Act::PinataLooted));
                let book = &content.lootboxes;
                let mut drawn = book.roll_pinata(&content, &pinata, own, seed ^ turn);
                if self.bonuses.double_pinata {
                    // A second draw ([`Bonuses::double_pinata`]).
                    let again = book.roll_pinata(&content, &pinata, own, seed ^ turn ^ 0xD0B1_E000);
                    let offset = drawn.items.len();
                    drawn
                        .raised
                        .extend(again.raised.iter().map(|at| at + offset));
                    drawn.items.extend(again.items);
                    drawn.found.extend(again.found);
                }
                events.extend(self.drop_drawn(world, session, at, drawn, now, "a piñata's"));
            }
        }
        events
    }

    /// What the sponges thrown in `world` took at its tick ([`crate::instance::Soak`]): their
    /// block change, then each thrower's blocks into its inventory with no cube.
    fn soak_sponges(&mut self, world: WorldId, now: Instant) -> Vec<Outgoing> {
        let Some(instance) = self.instances.get_mut(&world) else {
            return Vec::new();
        };
        let (mut events, given) = instance.soak();
        for (thrower, items) in given {
            match self.credit_loot(world, thrower, items, now) {
                Ok(outcome) => events.extend(outcome.events),
                Err(error) => warn!(%thrower, %error, "a sponge's liquid failed"),
            }
        }
        events
    }

    /// What `tags` roll (data/loot_tags.yaml) dropped for the player of `owner` at the centre of
    /// the cell `pos` of `world` ([`Registry::drop_drawn`]): a garden plant's harvest, half a
    /// block over its upkeep entity, a grown resource plant's break (crate::garden) or a wild
    /// plant's harvest, each a plant's loot to the Daily Bonus.
    fn drop_tags(
        &mut self,
        world: WorldId,
        owner: SessionId,
        pos: BlockPos,
        tags: &[String],
        now: Instant,
        source: &str,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let at = [pos.x as f32 + 0.5, pos.y as f32, pos.z as f32 + 0.5];
        let instance = self.instances.get(&world);
        let wearer = self.wearer(owner).ok();
        let (days, patron) = self.loot_days(owner, now);
        let roll_at = RollAt {
            wearer: wearer.as_ref(),
            days,
            patron,
            source: Some(crate::loot_tags::Source::Plant),
            ..RollAt::new(0, instance.map_or(1, |instance| zone_at(instance, at)))
        };
        let drawn = content
            .loot_tags
            .roll(tags, roll_at, self.dice.roll(), &content);
        self.drop_drawn(world, owner, at, drawn, now, source)
    }

    /// `drawn`'s items dropped for the player of `owner` half a block above `at` in `world`
    /// ([`Registry::drop_loot`], its pieces Magic Find raised told as such), then its finds told
    /// to it ([`crate::WorldEvent::ItemFound`]); a failure is logged as `source`'s.
    pub(crate) fn drop_drawn(
        &mut self,
        world: WorldId,
        owner: SessionId,
        at: [f32; 3],
        drawn: Drawn,
        now: Instant,
        source: &str,
    ) -> Vec<Outgoing> {
        if drawn.items.is_empty() {
            return Vec::new();
        }
        let at = Position::new(at[0], at[1] + 0.5, at[2]);
        let drop = crate::loot::LootDrop {
            owner,
            at,
            items: drawn.items,
        };
        let mut events = match self.drop_found_loot(world, drop, &drawn.raised, now) {
            Ok(dropped) => dropped.events,
            Err(error) => {
                warn!(session = %owner, %error, "{source} loot failed");
                return Vec::new();
            }
        };
        let found = drawn.found.into_iter().map(crate::WorldEvent::ItemFound);
        events.extend(found.map(|event| Outgoing { to: owner, event }));
        events
    }

    /// One roll of the registry's dice, a loot draw's seed (the delve's, `crate::delves::chests`).
    pub(crate) fn loot_seed(&mut self) -> u64 {
        self.dice.roll()
    }

    /// The waves' loot due in `world` since the last call ([`crate::skulls`]): each player's rolls
    /// drawn with one roll of the registry's dice, dropped for it where the mob fell.
    fn drop_wave_loot(&mut self, world: WorldId, now: Instant) -> Vec<Outgoing> {
        let Some(instance) = self.instances.get_mut(&world) else {
            return Vec::new();
        };
        let due = instance.take_wave_loot();
        let roll_at = |loot: &crate::skulls::WaveLoot| {
            RollAt::new(loot.difficulty as usize, zone_at(instance, loot.at))
        };
        let due: Vec<_> = due.into_iter().map(|loot| (roll_at(&loot), loot)).collect();
        let mut events = Vec::new();
        for (at, loot) in due {
            let wearer = self.wearer(loot.owner).ok();
            let (days, patron) = self.loot_days(loot.owner, now);
            let at = RollAt {
                wearer: wearer.as_ref(),
                days,
                patron,
                source: Some(crate::loot_tags::Source::Wave),
                ..at
            };
            let roll = crate::loot_tags::LootTags::roll_each;
            let drawn = roll(&loot.rolls, at, self.dice.roll(), &self.content);
            events.extend(self.drop_drawn(world, loot.owner, loot.at, drawn, now, "a wave's"));
        }
        events
    }

    /// The player of `session` uses its item `item`, a key, at `now` with its interaction
    /// `counter` ([`crate::locks`]): whether a vault within reach takes it; trvd cancels the use
    /// when none does.
    pub fn use_key(
        &mut self,
        session: SessionId,
        item: EntityId,
        counter: i64,
        now: Instant,
    ) -> bool {
        let world = self.world_of(session);
        let instance = world.and_then(|world| self.instances.get_mut(&world));
        instance.is_some_and(|instance| instance.use_key(session, item, counter, now))
    }

    /// The client of `session` ended its interaction `counter` at `now` (`EndOrQueueInteraction`):
    /// whether a vault's opening it began with it ends with nothing, its key kept ([`crate::locks`]).
    pub fn end_key(&mut self, session: SessionId, counter: i64, now: Instant) -> bool {
        let world = self.world_of(session);
        let instance = world.and_then(|world| self.instances.get_mut(&world));
        instance.is_some_and(|instance| instance.end_key(session, counter, now))
    }

    /// The vaults' openings due by `now` in `world` ([`crate::locks`]): for each member through,
    /// its key's change, then its loot item's tags rolled with one roll of the registry's dice
    /// ([`crate::loot_tags`]), a gear row giving the item's 0x4E f7 pieces that
    /// its class wears, and dropped for it where the vault stands, then its floor's souls.
    fn open_vaults(&mut self, world: WorldId, now: Instant) -> Vec<Outgoing> {
        let Some(instance) = self.instances.get_mut(&world) else {
            return Vec::new();
        };
        let (mut events, through) = instance.tick_locks(now);
        let through: Vec<_> = (through.into_iter())
            .map(|opened| (zone_at(instance, opened.at), opened))
            .collect();
        for (zone, opened) in through {
            let crate::locks::Opened { session, at, .. } = opened;
            let event = crate::WorldEvent::VaultOpened {
                floor: opened.floor,
                difficulty: opened.difficulty,
                souls: opened.souls,
                souls_per_week: opened.souls_per_week,
                at,
            };
            let souls = Outgoing { to: session, event };
            let delve = opened.delve.then_some((opened.vault, opened.owner));
            self.note_inventory(opened.account, &opened.taken, opened.quick_slots);
            events.extend(self.gear_outcome(session, opened.taken, &[]));
            // A delve's vault pays its own (crate::delves::vault).
            if let Some((vault, owner)) = delve {
                events.extend(self.delve_vault_opened(world, session, (vault, owner), now));
                continue;
            }
            let item = self.content.prefabs.get(&opened.loot);
            let tags = item.map(|item| item.tags.as_slice()).unwrap_or_default();
            // Its loot item's 0x4E f7 pieces, 7 (FACT), one without.
            let pieces = item
                .and_then(|item| item.loot)
                .map_or(1, |loot| loot.count as u32);
            let wearer = self.wearer(session).ok();
            let (days, patron) = self.loot_days(session, now);
            let roll_at = RollAt {
                pieces: pieces.max(1),
                wearer: wearer.as_ref(),
                days,
                patron,
                source: Some(crate::loot_tags::Source::Vault),
                ..RollAt::new(opened.difficulty as usize, zone)
            };
            let drawn = self
                .content
                .loot_tags
                .roll(tags, roll_at, self.dice.roll(), &self.content);
            events.extend(self.drop_drawn(world, session, at, drawn, now, "a vault's"));
            events.push(souls);
        }
        events
    }

    /// The next portals of the run's rooms cleared since the last call open
    /// ([`crate::dungeon_runs`]): each closed one goes from the store and its world, and the open
    /// one stands in its cell, the server's, shown to every player who holds its column. trvd
    /// calls it after each tick. A store that refuses is logged, the portal left closed, or gone.
    pub fn open_next_portals(&mut self, store: &mut Store) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for (&world, instance) in &mut self.instances {
            for (closed, open) in instance.take_opened() {
                events.extend(swap(store, world, instance, closed.cell, &open));
            }
        }
        events
    }

    /// The end of the quest of the awake dungeon at `origin` of `world`, a mob-less one's
    /// ([`crate::dungeon_runs::end_marks`]): its completion portals and its quest marker, once.
    /// Nothing for a world not loaded, a dungeon not awake or one whose quest ended.
    pub fn end_dungeon_quest(&mut self, world: WorldId, origin: [i32; 3]) -> Vec<Outgoing> {
        let Some(instance) = self.instances.get_mut(&world) else {
            return Vec::new();
        };
        instance.end_lair_quest(origin)
    }

    /// The stations of the mob-less dungeons woken since the last call
    /// ([`crate::dungeon_runs`]), each stored and shown as an object of the server where no
    /// object stands yet, so that a dungeon woken again places none twice. A store that refuses
    /// is logged and the station left out.
    pub fn place_standing_objects(&mut self, store: &mut Store) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for (&world, instance) in &mut self.instances {
            for spec in instance.take_standing() {
                let valid = crate::objects::check_object(&spec.path, spec.rotation).is_ok();
                if !valid || instance.object_at(spec.cell).is_some() {
                    continue;
                }
                let new = NewObject {
                    path: spec.path.clone(),
                    pos: spec.cell.to_array(),
                    rotation: spec.rotation,
                    owner: None,
                    item: None,
                };
                match store.objects().place(world, &new) {
                    Ok(placed) => events.extend(instance.add_object(ObjectView::from(placed)).1),
                    Err(error) => warn!(world = %world, %error, "a dungeon's station is left out"),
                }
            }
        }
        events
    }

    /// An object of `spec` stands in `world` for the server where none does yet, past the guard
    /// (a gameplay write, not audited), shown to every player who holds its column: the hub's
    /// minigame portal while its challenge runs. A store that refuses is logged and nothing stands.
    pub fn stand_object(
        &mut self,
        store: &mut Store,
        world: WorldId,
        spec: &ObjectSpec,
    ) -> Vec<Outgoing> {
        let Some(instance) = self.instances.get_mut(&world) else {
            return Vec::new();
        };
        let valid = crate::objects::check_object(&spec.path, spec.rotation).is_ok();
        if !valid || instance.object_at(spec.cell).is_some() {
            return Vec::new();
        }
        let new = NewObject {
            path: spec.path.clone(),
            pos: spec.cell.to_array(),
            rotation: spec.rotation,
            owner: None,
            item: None,
        };
        match store.objects().place(world, &new) {
            Ok(placed) => instance.add_object(ObjectView::from(placed)).1,
            Err(error) => {
                warn!(world = %world, %error, "a server's object is left out");
                Vec::new()
            }
        }
    }

    /// The server's objects of `world` whose prefab `of` takes go from the store and the world
    /// (a gameplay write, not audited), taken from every player's view. A store that refuses is
    /// logged and the object stays.
    pub fn take_objects(
        &mut self,
        store: &mut Store,
        world: WorldId,
        of: impl Fn(&str) -> bool,
    ) -> Vec<Outgoing> {
        let Some(instance) = self.instances.get_mut(&world) else {
            return Vec::new();
        };
        let ids: Vec<ObjectId> = (instance.objects())
            .filter(|object| object.owner.is_none() && !object.is_fixture() && of(&object.path))
            .map(|object| object.id)
            .collect();
        let mut events = Vec::new();
        for id in ids {
            if let Err(error) = store.objects().remove(id) {
                warn!(world = %world, %error, "a server's object stays");
                continue;
            }
            events.extend(
                instance
                    .take_object(id)
                    .into_iter()
                    .flat_map(|(_, gone)| gone),
            );
        }
        events
    }

    /// The object at `cell` of `world` goes from the store and the world, and one of `path`
    /// stands in its cell in its turn, the server's, shown to every player who holds its column.
    /// A store that refuses is logged, the object left, or gone.
    pub fn swap_object(
        &mut self,
        store: &mut Store,
        world: WorldId,
        cell: BlockPos,
        path: &str,
    ) -> Vec<Outgoing> {
        let Some(instance) = self.instances.get_mut(&world) else {
            return Vec::new();
        };
        swap(store, world, instance, cell, path)
    }

    /// The portal, opening or open, of the station at `cell` of `world`.
    #[must_use]
    pub fn portal(&self, world: WorldId, cell: BlockPos) -> Option<&Portal> {
        self.portals.get(&(world, cell))
    }

    /// Whether a station of `world` has a portal, opening or open ([`Registry::portal`]).
    #[must_use]
    pub fn has_portals(&self, world: WorldId) -> bool {
        let first = (world, BlockPos::new(i32::MIN, i32::MIN, i32::MIN));
        let mut portals = self.portals.range(first..);
        portals.next().is_some_and(|(&(at, _), _)| at == world)
    }

    /// The station at `cell` of the world `session`'s player is in, the lobby or a run's Pinnacle
    /// ([`crate::pads::Pads::with_stations`]), begins to open `portal`: that world, or `None` when
    /// it has no station there or the station is open or opening.
    pub fn begin_portal(
        &mut self,
        session: SessionId,
        cell: BlockPos,
        portal: Portal,
    ) -> Option<WorldId> {
        let world = self.world_of(session)?;
        let pads = self.instances.get(&world)?.pads();
        let station = pads.is_some_and(|pads| pads.station(cell).is_some());
        let key = (world, cell);
        let free = station && !self.portals.contains_key(&key);
        free.then(|| {
            self.portals.insert(key, portal);
            world
        })
    }

    /// The portal opening at `cell` of `world` opens on the run's world `run`, its object swapped
    /// for `open` ([`Registry::swap_object`]); without a run it goes, the station closed.
    pub fn open_portal(
        &mut self,
        store: &mut Store,
        world: WorldId,
        cell: BlockPos,
        run: Option<WorldId>,
        open: &str,
    ) -> Vec<Outgoing> {
        let key = (world, cell);
        match (run, self.portals.get_mut(&key)) {
            (Some(run), Some(portal)) => portal.run = Some(run),
            _ => {
                self.portals.remove(&key);
                return Vec::new();
            }
        }
        self.swap_object(store, world, cell, open)
    }

    /// The run's world the open portal at `cell` of `session`'s world takes `account` into, and
    /// whether it does: a member, or while it has fewer than `party` members, then one.
    pub fn join_portal(
        &mut self,
        session: SessionId,
        cell: BlockPos,
        account: AccountId,
        party: usize,
    ) -> Option<(WorldId, bool)> {
        let world = self.world_of(session)?;
        let portal = self.portals.get_mut(&(world, cell))?;
        let run = portal.run?;
        let room = portal.members.contains(&account) || portal.members.len() < party;
        if room {
            portal.members.insert(account);
            self.vacant.remove(&run);
        }
        Some((run, room))
    }

    /// `/kick` in the run's world `run` by its opener `opener` (the name, without regard to case):
    /// `account` is no longer a member of the open portal on it, so that it enters again only
    /// while the run has room. `None` when no portal here opens on `run`, `Some(false)` when its
    /// opener is another.
    pub fn drop_member(&mut self, run: WorldId, opener: &str, account: AccountId) -> Option<bool> {
        let mut portals = self.portals.values_mut();
        let portal = portals.find(|portal| portal.run == Some(run))?;
        if !portal.opener.eq_ignore_ascii_case(opener) {
            return Some(false);
        }
        portal.members.remove(&account);
        Some(true)
    }

    /// The open portals whose run's world is gone close: each goes, its object
    /// swapped back for its station's closed prefab ([`Registry::swap_object`]); so does one whose
    /// own world, a Pinnacle's run, ended.
    pub fn close_portals(&mut self, store: &mut Store) -> Vec<Outgoing> {
        let gone =
            |world: &WorldId| !self.instances.contains_key(world) && !self.served.contains(*world);
        let ended = self.portals.iter();
        let ended = ended
            .filter(|((world, _), portal)| gone(world) || portal.run.is_some_and(|run| gone(&run)));
        let ended: Vec<(WorldId, BlockPos)> = ended.map(|(&key, _)| key).collect();
        let mut events = Vec::new();
        for (world, cell) in ended {
            let Some(portal) = self.portals.remove(&(world, cell)) else {
                continue;
            };
            info!(world = %world, floor = portal.floor, "a Shadow Tower station closes, its run ended");
            events.extend(self.swap_object(store, world, cell, &portal.closed));
        }
        events
    }

    /// The liquid flow of `world` at `cells` run to rest at once ([`Instance::flow_to_rest`]): the
    /// cells that changed, none for a world not open.
    pub fn flow_to_rest(&mut self, world: WorldId, cells: &[BlockPos]) -> Vec<BlockPos> {
        let instance = self.instances.get_mut(&world);
        instance
            .map(|instance| instance.flow_to_rest(cells))
            .unwrap_or_default()
    }

    /// The player of `session` pressed the block at `cell`, an LED, a Numbers, an Instrument or
    /// a Music Note block (`crate::instance`'s presses): its cell's new data word kept and told to
    /// every player present; where the player may not build there, its cell as shown sent to that
    /// player again, nothing changed. `None` where no such block shows there.
    pub fn press_block(&mut self, session: SessionId, cell: BlockPos) -> Option<Vec<Outgoing>> {
        let world = self.world_of(session)?;
        self.instances.get_mut(&world)?.press_block(session, cell)
    }

    /// The player of `session` pressed the liquid source at `cell` at `now` ([`crate::flow`]):
    /// turned off or on, its cell told to every player present; where the player may not build
    /// there, its cell as shown sent to that player again, nothing changed. `None` where no source
    /// shows there.
    pub fn press_source(
        &mut self,
        session: SessionId,
        cell: BlockPos,
        now: Instant,
    ) -> Option<Vec<Outgoing>> {
        let world = self.world_of(session)?;
        self.instances
            .get_mut(&world)?
            .press_source(session, cell, now)
    }

    /// Where a dungeon's completion portal, teleporter or a run's room's open next portal takes the
    /// player of `session` ([`crate::dungeon_runs`]): the portal `named`, or without one the
    /// nearest, within tuning.yaml's `dungeons.portal_reach`; `None` when no portal is in reach (or
    /// the player is in no world, or dead).
    #[must_use]
    pub fn portal_use(&self, session: SessionId, named: Option<EntityId>) -> Option<[f32; 3]> {
        let world = self.world_of(session)?;
        self.instances.get(&world)?.portal_use(session, named)
    }

    /// [`Registry::portal_use`], with how long after the use the player goes: tuning.yaml's
    /// `dungeons.teleporter_delay` through a teleporter, its `quest_portal_delay` through a quest
    /// portal (OBSERVED, the sea dragon's lair; INFERRED every dungeon's), none through a run's
    /// room's next portal.
    #[must_use]
    pub fn portal_trip(
        &self,
        session: SessionId,
        named: Option<EntityId>,
    ) -> Option<([f32; 3], std::time::Duration)> {
        let world = self.world_of(session)?;
        self.instances.get(&world)?.portal_trip(session, named)
    }

    /// The Loot key or an interaction of the player of `session` at `now` at a run's room's or an
    /// adventure dungeon's Cursed Skulls ([`crate::skulls`]): the waves of the totem `named`, or
    /// without one of the nearest, that may start within tuning.yaml's `dungeons.interact_reach`
    /// begin, their mobs told to every player there; `None` when none does (or the player is in no
    /// world, or dead).
    pub fn use_skulls(
        &mut self,
        session: SessionId,
        named: Option<EntityId>,
        now: Instant,
    ) -> Option<Vec<Outgoing>> {
        let world = self.world_of(session)?;
        self.instances
            .get_mut(&world)?
            .use_skulls(session, named, now)
    }

    /// Whether a hit that takes a player to 0 kills it, as it does by default, or knocks it out
    /// ([`crate::combat`]; trvd's `world.player_death`).
    pub fn set_player_death(&mut self, on: bool) {
        self.deaths = on;
        // Every world's hits read it, an effect's that lands between two ticks among them.
        for instance in self.instances.values_mut() {
            instance.set_deaths(on);
        }
    }

    /// The event bonuses on in every world from now on ([`Bonuses`]).
    pub fn set_bonuses(&mut self, bonuses: Bonuses) {
        self.bonuses = bonuses;
        for instance in self.instances.values_mut() {
            instance.sim.bonus_xp = bonuses.bonus_xp;
        }
    }

    /// The rolls every mob's death and dungeon chest's break gives each of its looters from now
    /// on beside its own (`Registry::drop_each`): the yearly events' on today (data/events.yaml
    /// `loot`, the official `LootTable_GlobalHoliday`'s place); none by default.
    pub fn set_holiday_loot(&mut self, rolls: Vec<crate::loot_tags::Roll>) {
        self.holiday_loot = rolls.into();
    }

    /// The yearly events' loot on ([`Registry::set_holiday_loot`]).
    #[must_use]
    pub fn holiday_loot(&self) -> &[crate::loot_tags::Roll] {
        &self.holiday_loot
    }

    /// What the event item cleanup takes from each player at its join from now on
    /// ([`crate::inventory::Inventory::expire`]): nothing by default.
    pub fn set_expired(&mut self, expired: Arc<crate::inventory::Expired>) {
        self.expired = expired;
    }

    /// The event bonuses on ([`Registry::set_bonuses`]).
    #[must_use]
    pub fn bonuses(&self) -> Bonuses {
        self.bonuses
    }

    /// From now on a lockbox's `table:` row naming `featured`'s table gives its item instead, one
    /// of it (trvd's Chaos Chest week, the table `chaos_featured_current`); `None` draws every
    /// table as the file has it.
    pub fn set_featured(&mut self, featured: Option<(String, String)>) {
        self.featured = featured;
    }

    /// What a move below the world does in every world from now on ([`crate::void_rescue`];
    /// trvd's `world.void_rescue`): by default the player is put back where it last stood.
    pub fn set_void_rescue(&mut self, rescue: crate::void_rescue::VoidRescue) {
        self.void_rescue = rescue;
        for instance in self.instances.values_mut() {
            instance.set_void_rescue(rescue);
        }
    }

    /// The item carry limits a trade and a Marketplace buy keep from now on
    /// ([`crate::item_limits`]; trvd's: the hub entry's `ItemRestrictionService`).
    pub fn set_item_limits(&mut self, limits: crate::item_limits::ItemLimits) {
        self.item_limits = limits;
    }

    /// The item carry limits ([`Registry::set_item_limits`]).
    #[must_use]
    pub fn item_limits(&self) -> &crate::item_limits::ItemLimits {
        &self.item_limits
    }

    /// `account`'s privilege level from now on: one of [`crate::item_limits::UNLIMITED_PRIVILEGE`]
    /// or more passes every carry limit, as its client lets it (trvd: an admin's
    /// `account.privilege`; [`PlayerSeed::privilege`] at a join).
    pub fn set_privilege(&mut self, account: AccountId, privilege: i64) {
        if privilege >= crate::item_limits::UNLIMITED_PRIVILEGE {
            self.unlimited.insert(account);
        } else {
            self.unlimited.remove(&account);
        }
    }

    /// The titles `account` owns and wears from now on, which its requirements test (trvd: the
    /// store's titles, at a join and at each change).
    pub fn set_titles(&mut self, account: AccountId, titles: crate::requirements::HeldTitles) {
        self.titles.insert(account, titles);
    }

    /// The titles `account` owns and wears ([`Registry::set_titles`]); none before the host said.
    pub(crate) fn titles_of(&self, account: AccountId) -> &crate::requirements::HeldTitles {
        self.titles
            .get(&account)
            .unwrap_or(&crate::requirements::NO_TITLES)
    }

    /// Whether `account` passes the carry limits ([`Registry::set_privilege`]).
    pub(crate) fn unlimited(&self, account: AccountId) -> bool {
        self.unlimited.contains(&account)
    }

    /// `account`'s carry limit expansions from now on (trvd: the host's records at a join, and
    /// each grant's change; [`crate::item_limits`]).
    pub fn set_expansions(
        &mut self,
        account: AccountId,
        expansions: crate::item_limits::Expansions,
    ) {
        self.expansions.insert(account, expansions);
    }

    /// `account`'s carry limit expansions ([`Registry::set_expansions`]); `None` before the host
    /// said.
    #[must_use]
    pub fn expansions_of(&self, account: AccountId) -> Option<&crate::item_limits::Expansions> {
        self.expansions.get(&account)
    }

    /// What `account`'s expansion adds to `prefab`'s carry limit ([`Registry::set_expansions`]);
    /// 0 before the host said.
    #[must_use]
    pub fn expansion(&self, account: AccountId, prefab: &str) -> u32 {
        let expansions = self.expansions.get(&account);
        let expansion = expansions.and_then(|e| e.get(&prefab.to_ascii_lowercase()));
        expansion.copied().unwrap_or(0)
    }

    /// How many more of `prefab` `session`'s player may take by its carry limit
    /// ([`crate::item_limits`]): its stacks and its listings counted, its expansion added; `None`
    /// for an item without a limit, an account past the limits or a player in no world.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when its listings do not read.
    pub fn carry_room(
        &self,
        store: &mut Store,
        session: SessionId,
        prefab: &str,
    ) -> Result<Option<u64>, StoreError> {
        let Some(player) = self.player(session) else {
            return Ok(None);
        };
        if self.item_limits.limit(prefab).is_none() || self.unlimited(player.account) {
            return Ok(None);
        }
        let held = crate::item_limits::held(store, player.account, &player.inventory, prefab)?;
        let expansion = self.expansion(player.account, prefab);
        Ok(self.item_limits.room(prefab, held, expansion))
    }

    /// The respawn of `session`'s dead player ([`crate::combat`]): back at its world's spawn with
    /// its most health, [`crate::WorldEvent::PlayerRespawned`] to every player there, then its worn
    /// items' effects on again at `now` ([`Registry::wear`]). Refused while it lives, before its
    /// respawn is allowed, or when it is in no world.
    pub fn respawn(
        &mut self,
        session: SessionId,
        now: Instant,
    ) -> Result<Vec<Outgoing>, RespawnRefusal> {
        let world = self.world_of(session).ok_or(RespawnRefusal::NotInWorld)?;
        self.instances
            .get_mut(&world)
            .ok_or(RespawnRefusal::NotInWorld)?
            .respawn(session, now)
    }

    /// `session`'s player's click on the icon of its effect `effect` (`Instance::click_off`): what
    /// that tells every player of its world; nothing when it is in no world.
    pub fn click_off(&mut self, session: SessionId, effect: i64) -> Vec<Outgoing> {
        // The id's eight bytes as they are.
        let id = EntityId(effect as u64);
        self.located_mut(session)
            .map(|instance| instance.click_off(session, id))
            .unwrap_or_default()
    }

    /// `session`'s player's progress in its classes ([`crate::progress`]): every class it has any
    /// in; `None` when it is in no world.
    pub fn player_progress(&self, session: SessionId) -> Option<BTreeMap<ClassId, Progress>> {
        let (_, instance) = self.located(session).ok()?;
        instance
            .player_state(session)
            .map(|player| player.progress.clone())
    }

    /// `official` class experience for `session`'s player's active class, an objective's (the
    /// golden thread's steps): boosted and slowed as a quest's end is (`Sim::fixed_experience`),
    /// with a level up's new stats; nothing for a player in no world.
    pub fn grant_experience(&mut self, session: SessionId, official: f64) -> Vec<Outgoing> {
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let mut events = instance.sim.fixed_experience(session, official, 0);
        let restat = self.restat_level_ups(&events);
        events.extend(restat);
        events
    }

    /// `times` lair clears' class experience for `session`'s player at `zone` (an adventure's
    /// completion, data/adventures.yaml `experience`; `Sim::lair_experience`), with a level up's
    /// new stats; nothing for a player in no world.
    pub fn grant_lair_experience(
        &mut self,
        session: SessionId,
        zone: Option<crate::worlds::ZoneLevel>,
        times: f64,
    ) -> Vec<Outgoing> {
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let mut events = instance.sim.lair_experience(session, zone, times);
        let restat = self.restat_level_ups(&events);
        events.extend(restat);
        events
    }

    /// Sets `session`'s player's progress in `class` (an admin's change, trvd's `xp.grant` and
    /// `level.set`; [`crate::progress::ProgressChange`]).
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world.
    pub fn set_class_progress(
        &mut self,
        session: SessionId,
        class: ClassId,
        progress: Progress,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let player = self
            .player_mut(session)
            .ok_or(WorldError::UnknownSession(session))?;
        let before = player.progress.get(&class).copied().unwrap_or_default();
        player.progress.insert(class, progress);
        // The active class's level, or its subclass's, which gives its rows by its own level.
        let shown = player.class == class || player.subclasses.get(&player.class) == Some(&class);
        if shown && before.level != progress.level {
            Ok(self.restat(
                session,
                Restat {
                    class: true,
                    equipment: false,
                },
            ))
        } else {
            Ok(Vec::new())
        }
    }

    /// Whether `session`'s player is dead ([`crate::combat`]); `false` when it is in no world.
    pub fn is_dead(&self, session: SessionId) -> bool {
        self.located(session)
            .ok()
            .and_then(|(_, instance)| instance.player_state(session))
            .is_some_and(|player| player.death.is_some())
    }

    // the tick

    /// trvd's tick, every [`crate::mobs::TICK`]: in every loaded world the mobs, the ability
    /// entities ([`crate::ability_entities`]), healing and regrowth, then the players' interactions
    /// ([`crate::abilities`]), level ups, loot, crafts ([`crate::crafting`]) and gardens, in that
    /// order.
    pub fn tick(&mut self, now: Instant) -> Vec<Outgoing> {
        self.last_tick = Some(now);
        let mut events: Vec<Outgoing> = self
            .instances
            .values_mut()
            .flat_map(|instance| instance.tick(now))
            .collect();
        let worlds: Vec<WorldId> = self.instances.keys().copied().collect();
        for &world in &worlds {
            events.extend(self.settle_deaths(world, now));
        }
        let restat = self.restat_level_ups(&events);
        events.extend(restat);
        for world in worlds {
            events.extend(self.drop_broken_chests(world, now));
            events.extend(self.drop_broken_pinatas(world, now));
            events.extend(self.soak_sponges(world, now));
            events.extend(self.land_catches(world, now));
            events.extend(self.drop_wave_loot(world, now));
            events.extend(self.open_vaults(world, now));
            events.extend(self.delve_loot_due(world, now));
            events.extend(self.delve_coins_due(world, now));
            events.extend(crate::geode::gather::due(self, world, now));
            events.extend(self.lay_chosen(world));
            if let Some(instance) = self.instances.get_mut(&world) {
                // The cave's first: the delve's lets the noted deaths go.
                events.extend(crate::geode::hooks::tick(instance, now));
                events.extend(crate::delves::hooks::tick(instance, now));
            }
        }
        events.extend(self.craft_resets(now));
        events.extend(self.craft_due(now));
        events.extend(self.tend_gardens(now));
        events
    }

    /// When its worlds must think next ([`crate::Rest`]): busy while one of them is
    /// (`Instance::rest`) or acts or trade ends wait for the host; else until the earliest
    /// cornerstone reply and the first gardens' sweep (`Registry::tend_gardens`) that grows a
    /// standing garden.
    pub fn rest(&self, now: Instant) -> crate::Rest {
        use crate::Rest;
        if !self.acts.is_empty() || !self.trade_ends.is_empty() {
            return Rest::Busy;
        }
        let mut rest = Rest::Until(None);
        for instance in self.instances.values() {
            rest = rest.and(instance.rest());
            if rest == Rest::Busy {
                return rest;
            }
        }
        // The next sweep, now when this period's has not run, else the next period's start; a
        // garden due later grows at the first period's start at or after its due.
        let sweep = self.content.data.tuning().gardening.sweep_ms.max(1);
        let wall = self.wall_ms(now);
        let period = wall.div_euclid(sweep);
        let next = if self.garden_swept == Some(period) {
            (period + 1) * sweep
        } else {
            wall
        };
        let grows = |due: i64| {
            if due <= next {
                next
            } else {
                due.div_euclid(sweep) * sweep + if due.rem_euclid(sweep) == 0 { 0 } else { sweep }
            }
        };
        let dues = self.instances.values().flat_map(Instance::garden_dues);
        let swept = dues.map(grows).min().map(|at| {
            let ms = u64::try_from(at.saturating_sub(wall)).unwrap_or(0);
            now + std::time::Duration::from_millis(ms)
        });
        rest.until(swept)
    }

    /// Its adventure worlds let go of their ground's caches (`Instance::shed`), each made again
    /// the same when read again: what resting worlds give back (`world.shed_on_rest`).
    pub fn shed(&self) {
        self.instances.values().for_each(Instance::shed);
    }

    /// Whether anything waits for [`Registry::flush_due`]: a world's edit, killed resident or
    /// cornerstone, a pending save, a player's items or a community chest's slots.
    pub fn unsaved(&self) -> bool {
        self.instances.values().any(Instance::unsaved)
            || !self.pending_saves.is_empty()
            || !self.unsaved_items.is_empty()
            || self.chests.is_unsaved()
    }

    /// The cells `world`'s converters of the chosen block laid this tick, each placed by its
    /// player as it places a block of its build bag ([`Registry::place_held_block`]): the block's
    /// material value under the converter's turn and flags (as trvd's building tool keeps the
    /// material's value under its own bits), the item's placement rules checked first
    /// ([`crate::placement_rules`]), one of the chosen item spent, and its player told too, its
    /// client having placed nothing (the prefab is the server's, `UseServerPrefab`); a refused
    /// cell lays nothing, and an empty bag stops it.
    fn lay_chosen(&mut self, world: WorldId) -> Vec<Outgoing> {
        let Some(instance) = self.instances.get_mut(&world) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for laying in std::mem::take(&mut instance.laying) {
            let session = laying.session;
            let Some(player) = self.player(session) else {
                continue;
            };
            let bag = player.inventory.container(ContainerKind::Build);
            let chosen = player.chosen_block.and_then(|at| bag?.get(at));
            let Some(item) = chosen.map(|slot| slot.item.prefab.clone()) else {
                continue;
            };
            let Some(id) = self.content.blocks.item_block(&item) else {
                continue;
            };
            let material = self.content.blocks.material(id);
            let Some(cell) = material.and_then(material_cell) else {
                continue;
            };
            let rules = (self.content.items.get(&item)).map_or(0, |def| def.placement_rules);
            if let Some(rule) = self.placement_refusal(session, laying.pos, rules) {
                debug!(rule, "a chosen block refused by its placement rules");
                continue;
            }
            let word = (cell.data & MATERIAL_BITS) | (laying.bits & !MATERIAL_BITS);
            let word = (word != cell.data).then_some(word);
            let block = Block::Palette(id);
            match self.place_held_block(session, laying.pos, block, &item, word) {
                Ok(applied) => {
                    if let Some(change) = applied.change {
                        let own = WorldEvent::BlocksChanged(vec![change]);
                        events.push(Outgoing::new(session, own));
                    }
                    events.extend(applied.events);
                }
                Err(refusal) => debug!(?refusal, "a chosen block not laid"),
            }
        }
        events
    }

    /// The standing cornerstones' gardens grown to the wall clock at `now` (crate::garden), once
    /// every tuning.yaml's `gardening.sweep_ms` of it.
    fn tend_gardens(&mut self, now: Instant) -> Vec<Outgoing> {
        let wall = self.wall_ms(now);
        let period = wall.div_euclid(self.content.data.tuning().gardening.sweep_ms.max(1));
        if self.garden_swept.replace(period) == Some(period) {
            return Vec::new();
        }
        let tended = |instance: &mut Instance| instance.tend_gardens(wall);
        self.instances.values_mut().flat_map(tended).collect()
    }

    /// The restats of the players `events` tell of a level up of their own
    /// ([`Registry::restat_levels`], each once): the levels a kill made outside a strike gave, an
    /// effect's hit's or a bullet's or an explosion's
    /// ([`crate::ability_entities`]), at the tick or at an ability input, restatted after the events
    /// as a strike's are.
    pub(crate) fn restat_level_ups(&mut self, events: &[Outgoing]) -> Vec<Outgoing> {
        let told: BTreeSet<SessionId> = events
            .iter()
            .filter(|out| {
                matches!(out.event, crate::WorldEvent::ExperienceGained { levels, .. } if levels > 0)
            })
            .map(|out| out.to)
            .collect();
        let mut restats = Vec::new();
        for session in told {
            restats.extend(self.restat_levels(session, events));
        }
        restats
    }

    // block wear (crate::wear)

    /// A hit of the block tool at `now` on the block at `pos` of `world`, of `damage`, against the
    /// block's maximum health `max`, both as trvd works them out: the damage it does, at most
    /// what the block has left (0 when it is worn out, `damage` is 0 or the world is not loaded).
    /// The block starts to heal tuning.yaml's `wear.regrow_after_ms` after its last hit, in steps
    /// ([`crate::wear`]), unless it goes first.
    pub fn wear_block(
        &mut self,
        world: WorldId,
        pos: BlockPos,
        max: u32,
        damage: u32,
        now: Instant,
    ) -> u32 {
        self.instances
            .get_mut(&world)
            .map_or(0, |instance| instance.wear_block(pos, max, damage, now))
    }

    /// The block at `pos` of `world` was placed or taken away, or an object took its cell: its
    /// wear ends without a regrowth.
    pub fn forget_wear(&mut self, world: WorldId, pos: BlockPos) {
        if let Some(instance) = self.instances.get_mut(&world) {
            instance.forget_wear(pos);
        }
    }

    /// One hit of the block tool `tool` at `now` by `session`'s player on the blocks at `positions`
    /// ([`crate::wear`], [`ToolHits`]), through the client's gates (FACT,
    /// docs/research/protocol-map/mining.md section 2.2); objects go to [`Registry::hit_objects`].
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world.
    pub fn hit_blocks(
        &mut self,
        session: SessionId,
        positions: &[BlockPos],
        tool: BlockTool,
        now: Instant,
    ) -> Result<ToolHits, WorldError> {
        self.located_mut(session)?
            .hit_blocks(session, positions, tool, now)
    }

    /// One hit of an attack at `now` by the player of `session` on the blocks `reach` reaches
    /// (crate::attack, [`crate::attack::converter_tool`]), decided as [`Registry::hit_blocks`];
    /// what wears out is the caller's to take away ([`Registry::break_block`]).
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world.
    pub fn attack_blocks(
        &mut self,
        session: SessionId,
        reach: crate::attack::AttackReach,
        tool: BlockTool,
        now: Instant,
    ) -> Result<ToolHits, WorldError> {
        self.located_mut(session)?
            .attack_blocks(session, reach, tool, now)
    }

    /// One hit of the block tool `tool` at `now` by the player of `session` on the placed objects
    /// on `positions` it may take (any when `takes_any`), worn against tuning.yaml's
    /// `wear.object_max_health` ([`ToolHits`]).
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world.
    pub fn hit_objects(
        &mut self,
        session: SessionId,
        positions: &[BlockPos],
        tool: BlockTool,
        takes_any: bool,
        now: Instant,
    ) -> Result<ToolHits, WorldError> {
        self.located_mut(session)?
            .hit_objects(session, positions, tool, takes_any, now)
    }

    /// The block tool of `tool`'s power in the hands of the player of `session` takes the block at
    /// `pos` away, an edit to air ([`Registry::edit_block`]), the rest of its health told as one
    /// last hit ([`crate::WorldEvent::BlockDamaged`]).
    ///
    /// # Errors
    ///
    /// As [`Registry::edit_block`].
    pub fn break_block(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        tool: BlockTool,
        now: Instant,
    ) -> Result<EditApplied, WorldError> {
        let mut broken = self.break_blocks(session, &[(pos, tool)], now)?;
        let mut applied = broken.taken.remove(0)?;
        applied.events.append(&mut broken.events);
        Ok(applied)
    }

    /// The blocks `worn`, each with the tool that took it, go for the player of `session` at
    /// `now`, each as [`Registry::break_block`] takes one; their drops follow ([`crate::drops`],
    /// [`Registry::credit_loot`]), one that fails logged.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world.
    pub fn break_blocks(
        &mut self,
        session: SessionId,
        worn: &[(BlockPos, BlockTool)],
        now: Instant,
    ) -> Result<BlocksBroken, WorldError> {
        let world = self
            .world_of(session)
            .ok_or(WorldError::UnknownSession(session))?;
        let mut taken = Vec::with_capacity(worn.len());
        let (mut ores, mut credit, mut grown) = (Vec::new(), Vec::new(), Vec::new());
        for &(pos, tool) in worn {
            let (cell, seed, tag, applied) = {
                let instance = self.located_mut(session)?;
                let cell = instance.cell_at(pos, instance.is_open());
                let seed = instance.own_sprout(session, pos);
                let tag = (instance.own_grown(session, pos))
                    .or_else(|| instance.generated_plant_tag(pos));
                (cell, seed, tag, instance.break_block(session, pos, tool))
            };
            if let (
                Some(cell),
                Ok(EditApplied {
                    change: Some(_), ..
                }),
            ) = (cell, &applied)
            {
                let biome = (seed.is_none() && tag.is_none())
                    .then(|| {
                        self.instance(world)
                            .and_then(|instance| biome_of(instance, pos))
                    })
                    .flatten();
                let (days, patron) = self.loot_days(session, now);
                let at = RollAt {
                    days,
                    patron,
                    ..RollAt::new(0, 0)
                };
                let dice = &mut self.dice;
                let content = &self.content;
                let mut items = crate::drops::of_break(cell, biome, content, at, || dice.roll());
                if self.bonuses.double_ore {
                    // The ore's own item twice ([`Bonuses::double_ore`]).
                    let ore_items = &self.content.data.loot().blocks.ore_items;
                    let own = crate::drops::of_ore(cell, &self.content.items, ore_items);
                    items.extend(own);
                }
                if !items.is_empty() {
                    let at = Position::centre_of(pos);
                    ores.push(crate::loot::LootDrop {
                        owner: session,
                        at,
                        items,
                    });
                }
                if let Some(item) = crate::drops::block_item(cell, &self.content.blocks) {
                    debug!(%session, ?pos, item, "a broken block gives its item");
                    credit.push(ItemStack::new(item, 1));
                }
                credit.extend(seed.map(|seed| ItemStack::new(seed, 1)));
                grown.extend(tag.map(|tag| (pos, tag)));
            }
            taken.push(applied);
        }
        let mut events = Vec::new();
        for (pos, tag) in grown {
            events.extend(self.drop_tags(world, session, pos, &[tag], now, "a grown plant's"));
        }
        for drop in ores {
            match self.drop_loot(world, drop, now) {
                Ok(outcome) => events.extend(outcome.events),
                Err(error) => warn!(%session, %error, "a broken ore's drop failed"),
            }
        }
        if !credit.is_empty() {
            match self.credit_loot(world, session, credit, now) {
                Ok(outcome) => events.extend(outcome.events),
                Err(error) => warn!(%session, %error, "a broken block's item failed"),
            }
        }
        Ok(BlocksBroken { taken, events })
    }

    // cornerstones

    /// The player's claim of the plot `plot` at `now`: its cornerstone placed there from its
    /// selected slot's latest revision ([`CornerstoneSettings`]), turned to
    /// [`crate::PlotSpec::facing`], picked up first from elsewhere; an unreadable save refuses it
    /// ([`WorldError::CorruptCornerstone`]).
    pub fn claim_plot(
        &mut self,
        store: &mut Store,
        session: SessionId,
        plot: EntityId,
        now: Instant,
    ) -> Result<CornerstonePlacement, WorldError> {
        let (world, owner) = self.account_in(session)?;
        let (_, instance) = self.located(session)?;
        let site = instance.cornerstone_site(session, plot)?;
        let volume = site.band();
        let moved_from = instance
            .plots()
            .find(|view| view.owner == Some(owner))
            .map(|view| view.id);
        let settings = CornerstoneSettings::load(store, owner)?;
        let mut events = Vec::new();
        let mut content = match self.pick_up(store, world, owner, true) {
            Some((taken, removed, saved)) => {
                events = removed;
                // A failed save leaves it pending; the content goes along unsaved.
                let (revision, unsaved) = match saved {
                    Ok(written) => (written.or(taken.revision()), false),
                    Err(_) => (taken.revision(), true),
                };
                let slot = taken.slot();
                Content {
                    settings: CornerstoneSettings { slot, ..settings },
                    revision,
                    unsaved,
                    ..taken.into_content()
                }
            }
            None => self.saved_content(store, owner, settings)?,
        };
        // Its garden caught up to the wall clock before its build rises (crate::garden).
        let wall = self.wall_ms(now);
        let (voxels, garden) = (&mut content.voxels, &mut content.garden);
        content.unsaved |= garden::grow(voxels, garden, owner, wall, &self.content).changed();
        let (slot, revision, restored, dropped) = (
            content.settings.slot,
            content.revision,
            content.voxels.len(),
            content.dropped,
        );
        let instance = self.located_mut(session)?;
        events.extend(instance.place_cornerstone(site, content, moved_from, now)?);
        self.cornerstone_hosts.insert(owner, world);
        self.pending_saves.remove(&(owner, slot));
        Ok(CornerstonePlacement {
            world,
            volume,
            revision,
            restored,
            dropped,
            events,
        })
    }

    /// The content `owner`'s cornerstone is placed with in the slot `settings` selects: a failed
    /// save's of that slot, else the slot's latest revision's, else none; with its revision,
    /// whether it is unsaved and how many cells and fixtures could not be restored.
    fn saved_content(
        &self,
        store: &mut Store,
        owner: AccountId,
        settings: CornerstoneSettings,
    ) -> Result<Content, WorldError> {
        let slot = settings.slot;
        let (content, fixtures, revision, unsaved) = match self.pending_saves.get(&(owner, slot)) {
            Some(saving) => {
                let content =
                    voxels::decode(&saving.blob, &self.content.blocks).map_err(|source| {
                        WorldError::CorruptCornerstone {
                            account: owner,
                            revision: 0,
                            source,
                        }
                    })?;
                (content, saving.fixtures.clone(), None, true)
            }
            None => match store.cornerstones().latest(owner, slot)? {
                Some(saved) => {
                    let content = voxels::decode(&saved.voxel_blob, &self.content.blocks).map_err(
                        |source| WorldError::CorruptCornerstone {
                            account: owner,
                            revision: saved.revision,
                            source,
                        },
                    )?;
                    (content, saved.fixtures, Some(saved.revision), false)
                }
                None => (
                    VoxelSet {
                        dims: LOT_DIMS,
                        ..VoxelSet::default()
                    },
                    None,
                    None,
                    false,
                ),
            },
        };
        let unresolved = content.unresolved;
        let (voxels, words, outside) = cornerstone::fit(content, LOT_DIMS);
        let (fixtures, garden, unfit) = cornerstone::fixtures_of(fixtures.as_ref(), &voxels);
        if unresolved + outside + unfit > 0 {
            warn!(
                account = %owner,
                unresolved,
                outside,
                unfit,
                "part of the saved cornerstone could not be restored"
            );
        }
        Ok(Content {
            voxels,
            words,
            fixtures,
            garden,
            settings,
            revision,
            unsaved,
            dropped: unresolved + outside + unfit,
        })
    }

    /// `owner`'s garden (crate::garden): its standing cornerstone's (true), else its selected slot's
    /// as [`Registry::claim_plot`] would place it now, caught up to the wall clock, unsaved (false).
    pub fn garden_of(
        &self,
        store: &mut Store,
        owner: AccountId,
    ) -> Result<(Vec<GardenEntry>, bool), WorldError> {
        let world = self.cornerstone_hosts.get(&owner);
        let standing = world.and_then(|world| self.instances.get(world)?.garden_of(owner));
        if let Some(garden) = standing {
            return Ok((garden, true));
        }
        let settings = CornerstoneSettings::load(store, owner)?;
        let mut saved = self.saved_content(store, owner, settings)?;
        let wall = self.wall_ms(Instant::now());
        let (voxels, garden) = (&mut saved.voxels, &mut saved.garden);
        garden::grow(voxels, garden, owner, wall, &self.content);
        Ok((saved.garden.into_values().collect(), false))
    }

    /// `session`'s player waters at `now` with `source` (a can's item or a riding ability) what
    /// `reach` meets of its own lot's garden plants (crate::garden): a
    /// [`crate::WorldEvent::PlantsWatered`] to the players that hold its column. Empty when none
    /// took the water.
    pub fn water(
        &mut self,
        session: SessionId,
        source: &str,
        reach: &garden::Reach,
        now: Instant,
    ) -> Vec<Outgoing> {
        let wall = self.wall_ms(now);
        let allowed = self.upkeep_met(session, |pos, _| reach.meets(pos));
        let instance = self.located_mut(session);
        let water = |i: &mut Instance| i.water(session, source, &allowed, reach, wall);
        instance.map_or_else(|_| Vec::new(), water)
    }

    /// The upkeep interactives of the garden plants of `session`'s player's own lot whose cell and
    /// upkeep entity `meets` takes whose interaction requirements (0x1DE) it meets, which take its
    /// waterings by an amount and its harvest (FACT `FUN_140680f50`, the usable check
    /// `FUN_14067f520`; crate::garden): in the hub and adventure worlds each but the ally
    /// habitats'. Only the plants reached are tested, as the client tests the one it uses.
    fn upkeep_met(
        &self,
        session: SessionId,
        meets: impl Fn(BlockPos, EntityId) -> bool,
    ) -> Vec<String> {
        let Ok((_, instance)) = self.located(session) else {
            return Vec::new();
        };
        // As the upkeep table keys them, which watering and harvesting look them up by.
        let met = |path: String| {
            let upkeep = self.content.plants.upkeep(&path)?;
            let met = self.meets(
                session,
                &upkeep.requirements,
                (&|_| None, &|_| false, &|_| false),
                0,
            );
            met.then(|| upkeep.path.clone())
        };
        let reached = instance.own_upkeeps(session, meets);
        reached.into_iter().filter_map(met).collect()
    }

    /// `session`'s player harvests at `now` what `meets` takes of its own lot's ready garden
    /// plants, by cell and upkeep entity (crate::garden): the one whose upkeep entity it used (the
    /// Loot key), or those a harvesting riding ability reaches, each whose upkeep's requirements it
    /// meets (`Registry::upkeep_met`: the Loot key's usable check tests them, FACT `FUN_14067f520`
    /// to `FUN_140748210`; the mount's held to the same, ours). Each shows its new state to every
    /// player present, then its harvest tag's rolls and its plant item's tags' (0xD4) fall for the
    /// player half a block over its upkeep entity, at its cell's centre. `None` when none was
    /// harvested.
    pub fn harvest(
        &mut self,
        session: SessionId,
        meets: impl Fn(BlockPos, EntityId) -> bool,
        now: Instant,
    ) -> Option<Vec<Outgoing>> {
        let (world, wall) = (self.world_of(session)?, self.wall_ms(now));
        let allowed = self.upkeep_met(session, &meets);
        let instance = self.instances.get_mut(&world)?;
        let (harvested, mut events) = instance.harvest(session, meets, &allowed, wall);
        if harvested.is_empty() {
            return None;
        }
        let content = Arc::clone(&self.content);
        for plant in harvested {
            let item = content.items.get(&plant.plant);
            let tags = [&[plant.tag][..], item.map_or(&[][..], |def| &def.tags)].concat();
            events.extend(self.drop_tags(world, session, plant.pos, &tags, now, "a harvest's"));
        }
        Some(events)
    }

    /// The prefab of the interactive of the wild plant `entity` names in `session`'s player's world
    /// (crate::adventure::harvest), whose `interacted` objectives a begin on it moves; `None` for
    /// any other entity or a plant gone.
    #[must_use]
    pub fn wild_interactive(&self, session: SessionId, entity: EntityId) -> Option<String> {
        use crate::adventure::harvest::{Form, wild_cell};
        let world = self.world_of(session)?;
        let [x, y, z] = wild_cell(entity.0)?;
        let ground = self.instance(world)?.adventure_ground()?;
        let grown = ground.harvest_in([x, z], [x, z]);
        let plant = grown.into_iter().find(|plant| plant.at == [x, y, z])?;
        match &plant.plant.form {
            Form::Wild { interactive, .. } => Some(interactive.clone()),
            _ => None,
        }
    }

    /// `session`'s player used the object `entity` a harvest layer shows at `now`
    /// (crate::adventure::harvest): a wild plant's interactive whose requirements it meets
    /// harvests it (`Instance::harvest_wild`), its harvest tag's rolls and its plant item's
    /// tags' (0xD4) falling for the player at its cell, as a garden plant's harvest. `None` for any
    /// other entity, a plant gone or a requirement unmet.
    pub fn harvest_wild(
        &mut self,
        session: SessionId,
        entity: EntityId,
        now: Instant,
    ) -> Option<Vec<Outgoing>> {
        let world = self.world_of(session)?;
        // Its interactive's interaction requirements (0x1DE), as a garden plant's harvest tests
        // them (`Registry::upkeep_met`; the client's usable check, FACT `FUN_14067f520`).
        let interactive = self.wild_interactive(session, entity)?;
        let upkeep = self.content.plants.upkeep(&interactive);
        if upkeep.is_some_and(|upkeep| {
            !self.meets(
                session,
                &upkeep.requirements,
                (&|_| None, &|_| false, &|_| false),
                0,
            )
        }) {
            return None;
        }
        let instance = self.instances.get_mut(&world)?;
        let (pos, tag, plant, mut events) = instance.harvest_wild(session, entity)?;
        let content = Arc::clone(&self.content);
        let item = content.items.get(&plant);
        let tags = [&[tag][..], item.map_or(&[][..], |def| &def.tags)].concat();
        events.extend(self.drop_tags(world, session, pos, &tags, now, "a wild plant's"));
        Some(events)
    }

    /// `session`'s player's hold of its item `path` was full at `now`: a watering can (0x3AE)
    /// waters what its box about the player meets of its own lot's garden plants, the box its whole
    /// size, centred on the feet plus its offset turned by the player's facing; the
    /// Insta-Grower (0x1C6) grows each sprout of its lot within its radius. `None` when the item is
    /// neither or nothing took it, which then is not used up.
    pub fn finish_hold(
        &mut self,
        session: SessionId,
        path: &str,
        now: Instant,
    ) -> Option<Vec<Outgoing>> {
        let content = Arc::clone(&self.content);
        let def = content.items.get(path)?;
        let player = self.player(session)?;
        let p = player.position;
        let (feet, yaw) = ([p.x, p.y, p.z], player.rotation.yaw);
        let most = content.data.tuning().gardening.max_sweep_steps;
        let wall = self.wall_ms(now);
        if let Some(can) = def.watering {
            let reach = garden::Reach::swept(feet, feet, can.offset, yaw, can.size, most);
            let allowed = self.upkeep_met(session, |pos, _| reach.meets(pos));
            let instance = self.located_mut(session).ok()?;
            let events = instance.water(session, path, &allowed, &reach, wall);
            return (!events.is_empty()).then_some(events);
        }
        let instance = self.located_mut(session).ok()?;
        instance.hasten(session, feet, def.insta_grower.as_ref()?, wall)
    }

    /// Moves every time of `owner`'s standing garden `ms` back (crate::garden; `garden.age`): its
    /// next sweep grows what is due then. Returns how many plants it holds.
    ///
    /// # Errors
    ///
    /// [`CornerstoneRejection::NotPlaced`] when its cornerstone stands in no world.
    pub fn age_garden(&mut self, owner: AccountId, ms: i64) -> Result<usize, WorldError> {
        let world = self.cornerstone_hosts.get(&owner).copied();
        let instance = world.and_then(|world| self.instances.get_mut(&world));
        let cornerstone = instance.and_then(|instance| instance.cornerstone_mut(owner));
        let cornerstone = cornerstone.ok_or(CornerstoneRejection::NotPlaced)?;
        Ok(cornerstone.age_garden(ms))
    }

    /// Saves `cornerstone` into its slot: over its claim's own revision once it has one, else as a
    /// new revision (the store keeps a slot's newest 20). Returns the revision.
    fn save_placed(
        store: &mut Store,
        blocks: &BlockCatalog,
        cornerstone: &mut PlacedCornerstone,
    ) -> Result<u32, WorldError> {
        let saving = cornerstone.saving(blocks).map_err(WorldError::Encode)?;
        let revision = saving.write(store, cornerstone.owner())?;
        cornerstone.mark_saved(revision);
        Ok(revision)
    }

    /// Saves the player's placed cornerstone, as [`Registry::flush_due`] does once it changed,
    /// and returns the revision number.
    pub fn save_cornerstone(
        &mut self,
        store: &mut Store,
        session: SessionId,
    ) -> Result<u32, WorldError> {
        let (world, owner) = self.account_in(session)?;
        let blocks = &self.content.blocks;
        let cornerstone = self
            .instances
            .get_mut(&world)
            .and_then(|instance| instance.cornerstone_mut(owner))
            .ok_or(CornerstoneRejection::NotPlaced)?;
        let revision = Self::save_placed(store, blocks, cornerstone)?;
        info!(account = %owner, revision, "cornerstone saved");
        Ok(revision)
    }

    /// Picks up the player's cornerstone: saves it if it changed (a failed save leaves it
    /// placed), then removes it from the world.
    pub fn remove_cornerstone(
        &mut self,
        store: &mut Store,
        session: SessionId,
    ) -> Result<CornerstoneRemoval, WorldError> {
        let (world, owner) = self.account_in(session)?;
        let blocks = &self.content.blocks;
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownSession(session))?;
        let cornerstone = instance
            .cornerstone_mut(owner)
            .ok_or(CornerstoneRejection::NotPlaced)?;
        let revision = if cornerstone.is_unsaved() {
            Some(Self::save_placed(store, blocks, cornerstone)?)
        } else {
            None
        };
        // Its posts' trades end before its fixtures go (crate::trade).
        let fixture = |object: &ObjectView| object.is_fixture() && object.owner == Some(owner);
        let ends = self.end_posts_where(world, Instant::now(), fixture);
        self.trade_ends.extend(ends);
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownSession(session))?;
        let (taken, events) = instance
            .take_cornerstone(owner, false)
            .ok_or(CornerstoneRejection::NotPlaced)?;
        self.cornerstone_hosts.remove(&owner);
        Ok(CornerstoneRemoval {
            volume: taken.volume(),
            revision,
            events,
        })
    }

    /// The player's cornerstone settings change to `settings` (trvd: its slot events) and are
    /// stored in its profile.
    pub fn set_cornerstone_settings(
        &mut self,
        store: &mut Store,
        session: SessionId,
        settings: CornerstoneSettings,
        now: Instant,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let (world, owner) = self.account_in(session)?;
        if usize::from(settings.slot) >= cornerstone::SLOTS {
            return Err(CornerstoneRejection::NoSlot(settings.slot).into());
        }
        let stored = serde_json::to_value(settings).expect("two plain fields serialize");
        write_extra(store, owner, cornerstone::SETTINGS_KEY, stored)?;
        let instance = self.located_mut(session)?;
        let mut events = instance.set_cornerstone_damage(owner, settings.damageable);
        let standing = instance.cornerstone_plot(owner);
        if let Some((plot, _)) = standing.filter(|&(_, slot)| slot != settings.slot) {
            if let Some((_, removed, _)) = self.pick_up(store, world, owner, false) {
                events.extend(removed);
            }
            events = self.claim_again(store, session, plot, events, now);
        }
        Ok(events)
    }

    /// Clears the player's cornerstone slot `slot` (trvd: `ClearCornerstone`): a new, empty
    /// revision (the older ones stay), the slot's name back to the client's default, and a failed
    /// save of it dropped. A cornerstone of that slot standing in its world is picked up first
    /// (saved if it changed) and claims its plot again at `now`, empty. A slot from
    /// [`cornerstone::SLOTS`] on is refused.
    pub fn clear_cornerstone_slot(
        &mut self,
        store: &mut Store,
        session: SessionId,
        slot: u8,
        now: Instant,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let (world, owner) = self.account_in(session)?;
        if usize::from(slot) >= cornerstone::SLOTS {
            return Err(CornerstoneRejection::NoSlot(slot).into());
        }
        let (_, instance) = self.located(session)?;
        let standing = instance
            .cornerstone_plot(owner)
            .filter(|&(_, of)| of == slot);
        let mut events = Vec::new();
        if standing.is_some()
            && let Some((_, removed, _)) = self.pick_up(store, world, owner, false)
        {
            events = removed;
        }
        self.pending_saves.remove(&(owner, slot));
        let empty = voxels::encode(LOT_DIMS, &BTreeMap::new(), &self.content.blocks)
            .map_err(WorldError::Encode)?;
        let revision = store.cornerstones().save(owner, slot, None, &empty, None)?;
        store.cornerstones().set_name(owner, slot, None)?;
        info!(account = %owner, slot, revision, "cornerstone slot cleared");
        if let Some((plot, _)) = standing {
            events = self.claim_again(store, session, plot, events, now);
        }
        Ok(events)
    }

    /// `trvctl cornerstone import`: `build` ([`crate::cornerstone_file::CornerstoneFile::build`])
    /// becomes a new revision of `account`'s `slot`, its selected slot without one, the older
    /// revisions kept, audited by the store as `cornerstone.import` with `actor`, which must be an
    /// admin, and `note`; the next claim of the slot raises it as any saved build. Refused for a
    /// slot from [`cornerstone::SLOTS`] on, while that slot's cornerstone stands in a world, and
    /// while a failed save of it waits for the next flush. Returns the slot and the revision.
    pub fn import_cornerstone(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        slot: Option<u8>,
        build: &LotBuild,
        note: &str,
    ) -> Result<(u8, u32), WorldError> {
        require_admin(actor, "cornerstone.import")?;
        let slot = match slot {
            Some(slot) => slot,
            None => CornerstoneSettings::load(store, account)?.slot,
        };
        let standing = self
            .cornerstone_hosts
            .get(&account)
            .and_then(|world| self.instances.get(world)?.cornerstone_plot(account));
        let refusal = if usize::from(slot) >= cornerstone::SLOTS {
            Some(CornerstoneRejection::NoSlot(slot))
        } else if standing.is_some_and(|(_, of)| of == slot) {
            Some(CornerstoneRejection::Standing(slot))
        } else if self.pending_saves.contains_key(&(account, slot)) {
            Some(CornerstoneRejection::SavePending(slot))
        } else {
            None
        };
        if let Some(refusal) = refusal {
            return Err(refusal.into());
        }
        let blob = voxels::encode(LOT_DIMS, &build.voxels, &self.content.blocks)
            .map_err(WorldError::Encode)?;
        let fixtures = (!build.fixtures.is_empty()).then(|| serde_json::json!(build.fixtures));
        let mut cornerstones = store.cornerstones();
        let revision = cornerstones.import(actor, account, slot, &blob, fixtures.as_ref(), note)?;
        info!(account = %account, slot, revision, "cornerstone imported");
        Ok((slot, revision))
    }

    /// `events`, then those of the player's claim of `plot` at `now`; a refusal is logged and its
    /// cornerstone stays picked up.
    fn claim_again(
        &mut self,
        store: &mut Store,
        session: SessionId,
        plot: EntityId,
        mut events: Vec<Outgoing>,
        now: Instant,
    ) -> Vec<Outgoing> {
        match self.claim_plot(store, session, plot, now) {
            Ok(placed) => events.extend(placed.events),
            Err(error) => {
                warn!(%session, %plot, %error, "the cornerstone could not claim its plot again");
            }
        }
        events
    }

    // world change

    /// Decides where a world-change request (portal, hub button) sends the player, loading the
    /// target. Nothing moves yet; see [`TransferDecision`].
    pub fn request_world_change(
        &mut self,
        store: &mut Store,
        session: SessionId,
        target: &WorldTarget,
    ) -> Result<TransferDecision, WorldError> {
        let (from, account) = self.account_in(session)?;
        let to = self.resolve(store, target)?;
        if to == from {
            return Err(WorldError::AlreadyInWorld(from));
        }
        self.load(store, to)?;
        let instance = self
            .instances
            .get(&to)
            .ok_or(WorldError::UnknownWorld(to))?;
        Ok(TransferDecision {
            session,
            account,
            from,
            to,
            kind: instance.kind(),
            spawn: instance.spawn(),
        })
    }

    /// Carries out a decision in one step for the same session: leaves the old world (with its
    /// saves, as [`Registry::leave`]) and joins the new one with the same class, name, health and
    /// death.
    pub fn transfer(
        &mut self,
        store: &mut Store,
        decision: &TransferDecision,
    ) -> Result<TransferOutcome, WorldError> {
        let session = decision.session;
        let (current, account) = self.account_in(session)?;
        if current != decision.from || account != decision.account {
            return Err(WorldError::StaleTransfer {
                session,
                expected: decision.from,
            });
        }
        if decision.to == current {
            return Err(WorldError::AlreadyInWorld(current));
        }
        // Load and check the target first, so a failure leaves the player where it is and the
        // join after the leave cannot fail.
        self.load(store, decision.to)?;
        self.instances
            .get(&decision.to)
            .ok_or(WorldError::UnknownWorld(decision.to))?
            .check_admission(session, account)?;
        // The interaction is dropped and its cast modifiers removed before the stats carry over;
        // the old world's players see the player go, so the stats change is not sent.
        let _ = self.drop_interaction(session);
        // Its trade ends before its inventory goes along, its offer back in its bag (crate::trade).
        let ends = self.leave_posts(session, Instant::now());
        self.trade_ends.extend(ends);
        let (_, instance) = self.located(session)?;
        let player = instance
            .player_state(session)
            .cloned()
            .ok_or(WorldError::UnknownSession(session))?;
        let health = instance
            .sim
            .health(session)
            .ok_or(WorldError::UnknownSession(session))?;
        let departure = self.leave(store, session)?;
        let target = self
            .instances
            .get_mut(&decision.to)
            .ok_or(WorldError::UnknownWorld(decision.to))?;
        // A transfer takes the registry's next entity id: trvd's world change is a leave and a
        // join instead (docs/flows.md section 7), each connection with its own id.
        let mut events = target.join(
            session,
            Arrival {
                account: player.account,
                name: player.name,
                class: player.class,
                trial: player.trial,
                entity: None,
                health,
                // Its tombstone stays behind, gone with its leave.
                death: (player.death).map(|death| crate::instance::Death {
                    asked: false,
                    tombstone: None,
                    ..death
                }),
                columns: player.columns,
                progress: player.progress,
                subclasses: player.subclasses,
                inventory: player.inventory,
                // Its rescaler stays behind, as its client's stats component does.
                stats: {
                    let mut stats = player.stats;
                    stats.rescale(None);
                    stats
                },
                unbound: player.unbound,
                // A transfer within the registry moves no client (trvd's world change is a
                // leave and a join).
                loading: false,
                // Its craft ended with the leave (crate::crafting).
                crafting: player.crafting.kept(),
            },
        )?;
        events.extend(target.show_objects(session));
        self.sessions.insert(session, decision.to);
        events.extend(self.follow_subclass(session, Instant::now()));
        info!(session = %session, from = %decision.from, to = %decision.to, "player transferred");
        Ok(TransferOutcome { departure, events })
    }

    // persistence

    fn retry_pending_saves(
        &mut self,
        store: &mut Store,
        report: &mut FlushReport,
        failure: &mut Option<WorldError>,
    ) {
        let keys: Vec<(AccountId, u8)> = self.pending_saves.keys().copied().collect();
        for (account, slot) in keys {
            let Some(saving) = self.pending_saves.get(&(account, slot)) else {
                continue;
            };
            match saving.write(store, account) {
                Ok(revision) => {
                    self.pending_saves.remove(&(account, slot));
                    report.cornerstones_saved += 1;
                    info!(account = %account, revision, "pending cornerstone saved");
                }
                Err(err) => {
                    warn!(account = %account, error = %err, "saving a pending cornerstone failed again");
                    failure.get_or_insert(err.into());
                }
            }
        }
    }

    /// trvd's timer: writes each world's edits once they are due ([`crate::FlushPolicy`]),
    /// saves each placed cornerstone changed since a call saw it the policy's delay ago, retries
    /// cornerstone saves that failed, and writes every inventory change since the last call
    /// (trvd calls it each second, so a change is stored within about one; a player's leave
    /// and [`Registry::flush_all`] write them too). Every write is tried; the first error
    /// is returned and what failed stays pending.
    pub fn flush_due(
        &mut self,
        store: &mut Store,
        now: Instant,
    ) -> Result<FlushReport, WorldError> {
        self.flush(store, Some(now))
    }

    /// Writes the unsaved slots of the chests no loaded world reaches ([`crate::chests`]); a
    /// world's own go with its players' ([`Registry::write_world_items`]).
    fn write_chests(&mut self, store: &mut Store, failure: &mut Option<WorldError>) {
        let reached: BTreeSet<crate::chests::Storage> = (self.instances.values())
            .flat_map(|instance| crate::grants::holders(instance).1)
            .collect();
        let (_, failed) = (self.chests).flush_where(store, |key| !reached.contains(key));
        if let Some(error) = failed {
            failure.get_or_insert(error);
        }
    }

    /// Writes everything unsaved: every world's edits, every placed cornerstone that changed
    /// (the cornerstones stay placed), the pending saves and the inventory changes. Call it on
    /// shutdown. Every write is tried; the first error is returned.
    pub fn flush_all(&mut self, store: &mut Store) -> Result<FlushReport, WorldError> {
        self.flush(store, None)
    }

    /// [`Registry::flush_due`] at `due`, or [`Registry::flush_all`] with `None`.
    fn flush(
        &mut self,
        store: &mut Store,
        due: Option<Instant>,
    ) -> Result<FlushReport, WorldError> {
        let mut report = FlushReport::default();
        let mut failure = None;
        let blocks = &self.content.blocks;
        for instance in self.instances.values_mut() {
            let (world, delay) = (instance.id(), instance.config().flush.delay);
            let written = match due {
                Some(now) => instance.flush_due(store, now),
                None => instance.flush(store),
            };
            match written {
                Ok(written) => report.chunks_written += written,
                Err(err) => {
                    warn!(world = %world, error = %err, "writing block edits failed; they stay pending");
                    failure.get_or_insert(err);
                }
            }
            for cornerstone in instance.cornerstones_mut() {
                let saving = match due {
                    Some(now) => cornerstone.save_due(delay, now),
                    None => cornerstone.is_unsaved(),
                };
                if !saving {
                    continue;
                }
                let owner = cornerstone.owner();
                match Self::save_placed(store, blocks, cornerstone) {
                    Ok(_) => report.cornerstones_saved += 1,
                    Err(err) if due.is_some() => {
                        warn!(%world, error = %err, "saving a cornerstone failed; it stays unsaved");
                        failure.get_or_insert(err);
                    }
                    Err(err) => {
                        warn!(world = %world, account = %owner, error = %err, "saving a cornerstone failed");
                        failure.get_or_insert(err);
                    }
                }
            }
        }
        self.retry_pending_saves(store, &mut report, &mut failure);
        // Each world's players and chests in one transaction (crate::grants), then whatever no
        // world holds: an account that left, a chest of no loaded world.
        let worlds: Vec<WorldId> = self.instances.keys().copied().collect();
        for world in worlds {
            let (written, failed) = self.write_world_items(store, world);
            report.items_written += written;
            if let Some(error) = failed {
                failure.get_or_insert(error);
            }
        }
        self.write_all_items(store, &mut report, &mut failure);
        self.write_chests(store, &mut failure);
        failure.map_or(Ok(report), Err)
    }

    /// Notes `update`, a change of `account`'s inventory, for the next write
    /// ([`Registry::flush_due`]); `quick_slots` is the inventory's quick slots as the store keeps
    /// them ([`Inventory::quick_slots_json`]) when the update changed them, else, for an update
    /// that changed them, those of its player's inventory in its world.
    pub(crate) fn note_inventory(
        &mut self,
        account: AccountId,
        update: &InventoryUpdate,
        quick_slots: Option<Value>,
    ) {
        if update.is_empty() {
            return;
        }
        let quick_slots = quick_slots.or_else(|| {
            let session = self.session_of(account)?;
            let inventory = self
                .inventory(session)
                .filter(|_| !update.quick_slots.is_empty());
            inventory.map(Inventory::quick_slots_json)
        });
        let unsaved = self.unsaved_items.entry(account).or_default();
        let (filled, emptied) = update.rows();
        for row in filled {
            unsaved.slots.insert((row.container, row.slot), Some(row));
        }
        for slot in emptied {
            unsaved.slots.insert(slot, None);
        }
        if quick_slots.is_some() {
            unsaved.quick_slots = quick_slots;
        }
    }

    /// `account`'s slots noted and not yet written, by container and slot, `None` once emptied.
    pub(crate) fn unsaved_slots(
        &self,
        account: AccountId,
    ) -> Option<&BTreeMap<(u32, u32), Option<ItemRow>>> {
        self.unsaved_items
            .get(&account)
            .map(|unsaved| &unsaved.slots)
            .filter(|slots| !slots.is_empty())
    }

    /// Whether the store refused `account`'s noted slots at their last write: a row it keeps
    /// refusing would fail every [`Registry::commit_held`] that names them.
    pub(crate) fn slots_refused(&self, account: AccountId) -> bool {
        (self.unsaved_items.get(&account)).is_some_and(|unsaved| unsaved.refused)
    }

    /// Forgets `account`'s noted slots, which another write stored ([`Registry::commit_held`]);
    /// its noted quick slots stay.
    pub(crate) fn mark_slots_written(&mut self, account: AccountId) {
        if let Some(unsaved) = self.unsaved_items.get_mut(&account) {
            unsaved.slots.clear();
            if unsaved.quick_slots.is_none() {
                self.unsaved_items.remove(&account);
            }
        }
    }

    /// Notes `account`'s quick slots, as the store keeps them, for the next write.
    pub(crate) fn note_quick_slots(&mut self, account: AccountId, quick_slots: Value) {
        self.unsaved_items.entry(account).or_default().quick_slots = Some(quick_slots);
    }

    /// Writes `account`'s unsaved inventory changes and returns the slots written; what fails
    /// stays unsaved for the next attempt.
    ///
    /// # Errors
    ///
    /// [`WorldError::Store`] when the write fails.
    pub fn write_items(
        &mut self,
        store: &mut Store,
        account: AccountId,
    ) -> Result<usize, WorldError> {
        let Some(unsaved) = self.unsaved_items.get_mut(&account) else {
            return Ok(0);
        };
        let written = unsaved.slots.len();
        if written > 0 {
            let mut filled = Vec::new();
            let mut emptied = Vec::new();
            for (slot, row) in &unsaved.slots {
                match row {
                    Some(row) => filled.push(row.clone()),
                    None => emptied.push(*slot),
                }
            }
            if let Err(error) = store.items().write(account, &filled, &emptied) {
                unsaved.refused = true;
                return Err(error.into());
            }
            unsaved.slots.clear();
            unsaved.refused = false;
        }
        if let Some(quick_slots) = unsaved.quick_slots.clone() {
            write_extra(store, account, QUICK_SLOTS_KEY, quick_slots)?;
            unsaved.quick_slots = None;
        }
        self.unsaved_items.remove(&account);
        Ok(written)
    }

    /// Writes every account's unsaved inventory changes that its world's write left (an account
    /// in no world, one whose slots were refused), each alone, noting the first failure.
    fn write_all_items(
        &mut self,
        store: &mut Store,
        report: &mut FlushReport,
        failure: &mut Option<WorldError>,
    ) {
        let accounts: Vec<AccountId> = self.unsaved_items.keys().copied().collect();
        for account in accounts {
            match self.write_items(store, account) {
                Ok(written) => report.items_written += written,
                Err(err) => {
                    warn!(account = %account, error = %err, "writing inventory changes failed; they stay unsaved");
                    failure.get_or_insert(err);
                }
            }
        }
    }

    /// Forgets `account`'s inventory changes not yet written: trvd calls it before an admin
    /// resets the profile, which they must not outlive. Returns whether there were any.
    pub fn discard_unsaved_items(&mut self, account: AccountId) -> bool {
        self.unsaved_items.remove(&account).is_some()
    }

    /// Whether `account` has inventory changes not yet written.
    pub fn holds_unsaved_items(&self, account: AccountId) -> bool {
        self.unsaved_items.contains_key(&account)
    }

    /// Takes `account`'s inventory changes not yet written out of this registry, for another to
    /// write ([`Registry::carry_unsaved_items`]): a player that left this registry's worlds for good.
    pub fn take_unsaved_items(&mut self, account: AccountId) -> Option<UnsavedItems> {
        self.unsaved_items.remove(&account)
    }

    /// Takes over `items`, `account`'s changes another registry did not write, newer than any
    /// this one holds of it; the next write stores them.
    pub fn carry_unsaved_items(&mut self, account: AccountId, items: UnsavedItems) {
        let held = self.unsaved_items.entry(account).or_default();
        held.slots.extend(items.slots);
        held.quick_slots = items.quick_slots.or(held.quick_slots.take());
        held.refused |= items.refused;
    }

    // switches

    /// Turns PvP on or off for `world`: stored first (audited as `world.pvp`), then in force in the
    /// loaded instance ([`Instance::world`]). Returns whether it changed; an unchanged switch
    /// writes no audit row.
    ///
    /// # Errors
    ///
    /// [`WorldError::Store`] when the world does not exist or the write fails; nothing changes
    /// then.
    pub fn set_pvp(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        on: bool,
        note: Option<&str>,
    ) -> Result<bool, WorldError> {
        let changed = store.worlds().set_pvp(actor, world, on, note)?;
        if let Some(instance) = self.instances.get_mut(&world) {
            instance.set_pvp(on);
        }
        Ok(changed)
    }

    /// Puts PvP in force for `world`, or ends it, without storing the switch: a PvP match's play
    /// (trvd's `pvp`), whose world goes with the match. Nothing for a world not loaded.
    pub fn hold_pvp(&mut self, world: WorldId, on: bool) {
        if let Some(instance) = self.instances.get_mut(&world) {
            instance.set_pvp(on);
        }
    }

    /// The player or mob whose chain the entity `entity` of `world` is (a turret's bullet its
    /// player's), `entity` itself for any other: who a kill counts for.
    #[must_use]
    pub fn hitter_of(&self, world: WorldId, entity: EntityId) -> EntityId {
        self.instances.get(&world).map_or(entity, |instance| {
            crate::ability_entities::root_of(&instance.sim.ents, entity)
        })
    }

    /// Sets the block-entity body of the cell at `pos` of `world` to `body` while the world is
    /// loaded: every column sent after carries it (`minigame::SetBodies`). Whether the
    /// world is loaded.
    pub fn set_body(&mut self, world: WorldId, pos: BlockPos, body: Arc<[u8]>) -> bool {
        let instance = self.instances.get_mut(&world);
        instance
            .map(|instance| instance.set_bodies.set(pos, body))
            .is_some()
    }

    /// Puts `session`'s player on the side `side` of a PvP match, or on none: its team's players
    /// do not hurt it, and its knockouts and respawns take it to the side's spawns
    /// ([`crate::minigame::Side`]).
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world.
    pub fn set_side(
        &mut self,
        session: SessionId,
        side: Option<crate::minigame::Side>,
    ) -> Result<(), WorldError> {
        let instance = self.located_mut(session)?;
        let entity = (instance.sim.players.get(&session))
            .map(|player| player.entity)
            .ok_or(WorldError::UnknownSession(session))?;
        match side {
            Some(side) => instance.sim.sides.insert(entity, side),
            None => instance.sim.sides.remove(&entity),
        };
        Ok(())
    }

    /// Turns the official protection of `world` on or off as [`Registry::set_pvp`] turns PvP
    /// (audited as `world.protection`).
    ///
    /// # Errors
    ///
    /// As [`Registry::set_pvp`].
    pub fn set_protection(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        on: bool,
        note: Option<&str>,
    ) -> Result<ProtectionSwitch, WorldError> {
        let changed = store.worlds().set_protection(actor, world, on, note)?;
        let mut resend = Vec::new();
        if let Some(instance) = self.instances.get_mut(&world)
            && instance.set_protection(on)
        {
            resend = instance.queue_resends();
        }
        Ok(ProtectionSwitch { changed, resend })
    }

    // admin

    /// `trvctl world protect`: defines a protected area (audited by the store as
    /// `world.protect` with `actor`, which must be an admin) and enforces it at once if the world
    /// is loaded. Edits already inside the area stay; new ones are refused.
    pub fn admin_protect(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        bounds: Aabb,
        label: Option<&str>,
    ) -> Result<AreaId, WorldError> {
        require_admin(actor, "world.protect")?;
        let id = store.worlds().protect(actor, world, bounds, label)?;
        if let Some(instance) = self.instances.get_mut(&world) {
            instance.add_area(Protection {
                id,
                bounds,
                label: label.map(str::to_owned),
            });
        }
        Ok(id)
    }

    /// `trvctl world unprotect`: removes a protected area (audited as `world.unprotect`) and
    /// lifts it at once if its world is loaded.
    pub fn admin_unprotect(
        &mut self,
        store: &mut Store,
        actor: Actor,
        area: AreaId,
    ) -> Result<ProtectedArea, WorldError> {
        require_admin(actor, "world.unprotect")?;
        let removed = store.worlds().unprotect(actor, area)?;
        if let Some(instance) = self.instances.get_mut(&removed.world_id) {
            instance.remove_area(area);
        }
        Ok(removed)
    }

    /// Stamps blocks into a loaded world through the guard, at most [`MAX_STAMP_CELLS`], none
    /// inside a placed cornerstone, after one audit row, `world.stamp` with `actor` and `note`; if
    /// that cannot be written, nothing changes.
    ///
    /// # Errors
    ///
    /// [`WorldError::StampTooLarge`], [`WorldError::UnknownWorld`] when the world is not loaded,
    /// [`WorldError::Store`] when the audit row cannot be written.
    pub fn admin_stamp(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        cells: &[BlockChange],
        note: Option<&str>,
    ) -> Result<StampOutcome, WorldError> {
        if cells.len() > MAX_STAMP_CELLS {
            return Err(WorldError::StampTooLarge {
                cells: cells.len(),
                max: MAX_STAMP_CELLS,
            });
        }
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownWorld(world))?;
        let check = instance.check_stamp(cells);
        let counts = format!(
            "{} changed, {} unchanged, {} refused",
            check.changes(),
            check.unchanged,
            check.refused
        );
        audit_world(store, actor, "world.stamp", world, note, &counts)?;
        let (unchanged, refused) = (check.unchanged, check.refused);
        let (previous, events) = instance.apply_stamp(check);
        Ok(StampOutcome {
            changed: previous.len(),
            unchanged,
            refused,
            previous,
            events,
        })
    }

    /// Takes back a stamp of [`Registry::admin_stamp`] from its `previous` cells: each position
    /// that still holds what the stamp placed gets the world's earlier edit back, through the
    /// guard, or shows the generated terrain again where it did before; positions edited since
    /// are kept. Audited as `world.unstamp` like the stamp.
    ///
    /// # Errors
    ///
    /// As [`Registry::admin_stamp`].
    pub fn admin_unstamp(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        previous: &[StampedCell],
        note: Option<&str>,
    ) -> Result<UnstampOutcome, WorldError> {
        if previous.len() > MAX_STAMP_CELLS {
            return Err(WorldError::StampTooLarge {
                cells: previous.len(),
                max: MAX_STAMP_CELLS,
            });
        }
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownWorld(world))?;
        let check = instance.check_unstamp(previous);
        let counts = format!(
            "{} restored, {} kept, {} refused",
            check.changes(),
            check.kept,
            check.refused
        );
        audit_world(store, actor, "world.unstamp", world, note, &counts)?;
        let (kept, refused) = (check.kept, check.refused);
        let (restored, events) = instance.apply_unstamp(check);
        Ok(UnstampOutcome {
            restored,
            kept,
            refused,
            events,
        })
    }

    /// Places objects in a loaded world for an admin (a blueprint stamp's, trvd's `!stamp`)
    /// through the guard as a stamp's blocks, each on a cell of air and no object, stored with
    /// `owner` and one audit row, `world.place_objects`, in one transaction.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownWorld`] when the world is not loaded, [`WorldError::Store`] when the
    /// store fails (nothing is placed then).
    pub fn admin_place_objects(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        objects: &[ObjectSpec],
        owner: Option<AccountId>,
        note: Option<&str>,
    ) -> Result<ObjectsPlaced, WorldError> {
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownWorld(world))?;
        let mut taken = HashSet::new();
        let mut wanted = Vec::new();
        for spec in objects {
            if instance.check_object_site(None, spec, &taken).is_ok() {
                taken.insert(spec.cell);
                wanted.push(NewObject {
                    path: spec.path.clone(),
                    pos: spec.cell.to_array(),
                    rotation: spec.rotation,
                    owner,
                    item: None,
                });
            }
        }
        let refused = objects.len() - wanted.len();
        let counts = format!("{} placed, {refused} refused", wanted.len());
        if wanted.is_empty() {
            audit_world(store, actor, "world.place_objects", world, note, &counts)?;
            return Ok(ObjectsPlaced {
                placed: Vec::new(),
                refused,
                events: Vec::new(),
            });
        }
        let target = format!("world:{}", world.0);
        let note = note.map_or_else(|| counts.clone(), |note| format!("{note}; {counts}"));
        let record = AuditRecord {
            action: "world.place_objects",
            target: Some(&target),
            note: Some(&note),
            ..AuditRecord::default()
        };
        let stored = store
            .objects()
            .place_all(world, &wanted, Some((actor, &record)))?;
        let mut placed = Vec::with_capacity(stored.len());
        let mut events = Vec::new();
        for object in stored.into_iter().map(ObjectView::from) {
            let (object, shown) = instance.add_object(object);
            events.extend(shown);
            placed.push(object);
        }
        info!(world = %world, placed = placed.len(), refused, "objects placed for an admin");
        Ok(ObjectsPlaced {
            placed,
            refused,
            events,
        })
    }

    /// Removes objects of a loaded world for an admin (trvd's `!pickup`, `!unstamp`, an admin's
    /// block tool), whoever placed them: those of `ids` the world holds go from the store with one
    /// audit row, `world.remove_objects` with `actor`, `note` and the counts, in one transaction,
    /// then from every player's view. The caller vouches for the actor.
    ///
    /// # Errors
    ///
    /// As [`Registry::admin_place_objects`].
    pub fn admin_remove_objects(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        ids: &[ObjectId],
        note: Option<&str>,
    ) -> Result<ObjectsRemoved, WorldError> {
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownWorld(world))?;
        let mut seen = HashSet::new();
        let present: Vec<ObjectId> = ids
            .iter()
            .copied()
            .filter(|id| instance.object(*id).is_some() && seen.insert(*id))
            .collect();
        let missing = ids.len() - present.len();
        // A cornerstone's fixtures are not the store's; they leave their cornerstone.
        let stored: Vec<ObjectId> = present
            .iter()
            .copied()
            .filter(|&id| !instance.object(id).is_some_and(ObjectView::is_fixture))
            .collect();
        let counts = format!("{} removed, {missing} missing", present.len());
        let target = format!("world:{}", world.0);
        let note = note.map_or_else(|| counts.clone(), |note| format!("{note}; {counts}"));
        let record = AuditRecord {
            action: "world.remove_objects",
            target: Some(&target),
            note: Some(&note),
            ..AuditRecord::default()
        };
        let (_, failed) = self.chests.flush(store);
        if let Some(error) = failed {
            return Err(error);
        }
        store
            .objects()
            .remove_all(&stored, Some((actor, &record)))?;
        for id in &stored {
            self.chests.forget(*id);
        }
        // The posts' trades end before they go (crate::trade).
        let ends =
            self.end_posts_where(world, Instant::now(), |object| present.contains(&object.id));
        self.trade_ends.extend(ends);
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownWorld(world))?;
        let mut removed = Vec::with_capacity(present.len());
        let mut events = Vec::new();
        for id in present {
            if let Some((object, gone)) = instance.take_object(id) {
                removed.push(object);
                events.extend(gone);
            }
        }
        info!(world = %world, removed = removed.len(), missing, "objects removed for an admin");
        Ok(ObjectsRemoved {
            removed,
            missing,
            events,
        })
    }

    /// `trvctl world reset`: discards every block edit and placed object of a world (audited as
    /// `world.reset`), unsaved edits included, and reverts the blocks and takes the objects away
    /// for the players in it; its killed residents live again ([`crate::spawner`]), and its initial
    /// objects stand anew ([`InstanceSetup::initial_objects`]). Protected areas and cornerstones
    /// stay.
    pub fn admin_reset(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
    ) -> Result<ResetOutcome, WorldError> {
        require_admin(actor, "world.reset")?;
        let removed = store.worlds().reset(actor, world)?;
        let mut events = Vec::new();
        // The posts' trades end before they go (crate::trade).
        let ends = self.end_posts_where(world, Instant::now(), |object| !object.is_fixture());
        self.trade_ends.extend(ends);
        if let Some(instance) = self.instances.get_mut(&world) {
            // The chests went with their objects, what they held with them.
            for object in instance.objects() {
                self.chests.forget(object.id);
            }
            events.extend(instance.reset_edits());
            events.extend(instance.clear_objects());
            instance.revive_residents();
            // Its fresh state holds its initial objects (Registry::open).
            if let Some(initial) = self.initial_objects.get(&world) {
                for object in store_initial_objects(store, world, initial)? {
                    events.extend(instance.add_object(ObjectView::from(object)).1);
                }
            }
        }
        Ok(ResetOutcome {
            removed_chunks: removed.chunks,
            removed_objects: removed.objects,
            events,
        })
    }
}

/// What drops loot where it broke or fell ([`Registry::drop_each`]): its prefab's tags and 0x4E,
/// where, the difficulty and zone level its tags roll at, and a dungeon chest's biome.
struct Fell<'a> {
    /// What fell, a mob or a chest, which the Daily Bonus reads.
    source: crate::loot_tags::Source,
    tags: &'a [String],
    loot: Option<libretrv_content::tables::LootSpec>,
    at: [f32; 3],
    roll_at: (usize, u8),
    biome: Option<crate::worlds::Biome>,
}

/// The biome of the block `pos` of `instance`, an adventure world's or the Sky Realm's.
fn biome_of(instance: &Instance, pos: BlockPos) -> Option<crate::worlds::Biome> {
    let ground = instance.adventure_ground()?;
    let zone = ground.zone_at(pos.x, pos.z)?;
    Some(ground.recipe().zones[zone].biome)
}

/// The zone level loot rolls at for what falls at `at` in `instance`: [`zone_of`]'s, else 1
/// (ours).
fn zone_at(instance: &Instance, at: [f32; 3]) -> u8 {
    zone_of(instance, at).unwrap_or(1)
}

/// The zone level of `at` in `instance`: a Shadow Tower run's room's floor's, at most the highest
/// zone level as the install's floor sets may name more, else the adventure world's, else a delve
/// tier region's planned one; `None` in any other world, whose kills count Novice's.
fn zone_of(instance: &Instance, at: [f32; 3]) -> Option<u8> {
    let room = instance.pads().and_then(|pads| pads.run_at(at[0]));
    let room = room.map(|room| room.level.min(ZoneLevel::MAX.get()));
    let world = instance
        .adventure_ground()
        .map(|ground| ground.world().tier.get());
    // A delve's: its tier region's zone level (D6a).
    let delve = instance.delve().and_then(|delve| {
        let plan = delve.plans.made(crate::delves::types::region_of(at[0]))?;
        u8::try_from(plan.level.min(u32::from(ZoneLevel::MAX.get()))).ok()
    });
    room.or(world).or(delve)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::BlockKey;
    use crate::class::ClassCatalog;
    use crate::inventory::{QuickSlotChange, QuickSlotMode};
    use crate::test_rig::{class, flat_hit};

    fn registry(store: &mut Store) -> Registry {
        registry_with(store, std::convert::identity)
    }

    /// [`registry`]'s, its content changed by `change`.
    fn registry_with(
        store: &mut Store,
        change: impl FnOnce(WorldContent) -> WorldContent,
    ) -> Registry {
        let blocks =
            BlockCatalog::from_keys([BlockKey::path("placeable/block/textured/stone_01")]).unwrap();
        let content = Arc::new(change(WorldContent::new(
            blocks,
            ClassCatalog::from_classes(&[class("knight")]).unwrap(),
        )));
        let factory = FlatWorlds::new(&content.blocks).unwrap();
        let mut registry = Registry::new(
            content,
            Box::new(factory),
            RegistryOptions::default(),
            EntityIds::new(1),
        );
        registry.ensure_hub(store).unwrap();
        registry
    }

    /// A chest no dungeon or run covers, as the Cursed Skulls' in an open world, gives its breaker
    /// and each player in play within its reach their own pieces, and nobody farther.
    #[test]
    fn a_chest_no_dungeon_covers_gives_its_breaker_and_each_player_near_their_own_pieces() {
        use crate::{WorldEvent, data::Data, dungeon_runs::Prop};
        use libretrv_content::tables::{
            Equip, Gear, ItemCatalog, ItemDef, LootSpec, Prefab, Prefabs,
        };
        use libretrv_content::tables::{item_type, prefab_key, slot_type};
        let chest = Prefab {
            path: prefab_key(Data::builtin().prop_prefab(Prop::QuestChest)),
            loot: Some(LootSpec {
                count: 2.0,
                floor: 0,
                reach: 45.0,
            }),
            ..Prefab::default()
        };
        let hat = ItemDef {
            category: "Equipment".into(),
            name_key: "$prefabs_loot_hat_zq_name".into(),
            item_type: item_type::HAT,
            equip: Some(Equip {
                slot_type: slot_type::HAT,
                modifiers: Vec::new(),
                power_rank_key: 0,
                class: -1,
            }),
            gear: Some(Gear {
                level_requirement: 0,
                upgrades: 0,
                level: 0,
                rolls: Vec::new(),
                effects: String::new(),
                bound: true,
            }),
            ..ItemDef::new("equipment/zq_hat")
        };
        let mut store = Store::open_in_memory().unwrap();
        let mut registry = registry_with(&mut store, |content| {
            let content = content.with_prefabs(Prefabs::from_prefabs([chest]));
            content.with_items(ItemCatalog::from_items(vec![hat]))
        });
        let hub = registry.hub().unwrap();
        let mut entities = Vec::new();
        // The breaker at the chest, one 10 blocks off and one 60.
        for (session, off) in [(1, 0.0), (2, 10.0), (3, 60.0)] {
            let account = allowed(&mut store, &format!("test-glyph-000{session}"), "Player");
            let joined =
                registry.join_hub(&mut store, SessionId(session), PlayerSeed::new(account));
            joined.unwrap();
            let player = registry.player(SessionId(session)).unwrap();
            let Position { x, y, z } = player.position;
            entities.push(player.entity);
            let to = Position::new(x + off, y, z);
            let moved = registry.move_player(SessionId(session), to, Rotation::default(), [0.0; 3]);
            moved.unwrap();
        }
        let at = registry.player(SessionId(1)).unwrap().position.to_array();
        let now = Instant::now();
        let instance = registry.instances.get_mut(&hub).unwrap();
        instance.sim.broken.push(crate::instance::Broken {
            entity: EntityId(9_999),
            prop: Prop::QuestChest,
            by: SessionId(1),
            broke: now,
            at,
        });
        let told = registry.drop_broken_chests(hub, now);
        let pieces = |owner| {
            let spawned = told.iter().filter(|outgoing| {
                matches!(&outgoing.event, WorldEvent::LootSpawned(cube)
                    if outgoing.to == SessionId(1) && cube.owner == owner)
            });
            spawned.count()
        };
        assert_eq!(
            entities.into_iter().map(pieces).collect::<Vec<_>>(),
            [2, 2, 0]
        );
    }

    /// An open portal takes its members back in, and a newcomer while it has fewer than `party`
    /// (WIKI: at most 8 go in).
    #[test]
    fn an_open_portal_takes_its_members_back_and_newcomers_up_to_its_party() {
        let mut store = Store::open_in_memory().unwrap();
        let alice = allowed(&mut store, "test-glyph-0001", "Alice");
        let mut registry = registry(&mut store);
        registry
            .join_hub(&mut store, SessionId(1), PlayerSeed::new(alice))
            .unwrap();
        let hub = registry.hub().unwrap();
        let cell = BlockPos::new(0, 0, 0);
        let portal = Portal {
            run: Some(hub),
            floor: 1,
            difficulty: crate::tower::Difficulty::Normal,
            levels: [1, 1],
            opener: String::new(),
            members: BTreeSet::new(),
            closed: String::new(),
        };
        registry.portals.insert((hub, cell), portal);
        let mut join = |account| {
            let joined = registry.join_portal(SessionId(1), cell, account, 2);
            joined.map(|(_, room)| room)
        };
        let [bob, carol] = [AccountId(alice.0 + 1), AccountId(alice.0 + 2)];
        assert_eq!(join(alice), Some(true));
        assert_eq!(join(bob), Some(true));
        assert_eq!(join(carol), Some(false), "the party is full");
        assert_eq!(join(alice), Some(true), "a member comes back");
    }

    /// An empty world that stops idle, as the Shadow Tower's lobby does, stays while a station of
    /// it stands open on a run, so the run's members can still come back through it; with no
    /// station open it stops. (The flat factory makes no lobby; an adventure world stands in.)
    #[test]
    fn an_empty_world_with_a_station_open_on_a_run_does_not_stop_idle() {
        let mut store = Store::open_in_memory().unwrap();
        let mut registry = registry(&mut store);
        let lobby = registry
            .tier_world(&mut store, crate::worlds::ZoneLevel::NOVICE, 0, 1)
            .unwrap();
        let run = registry.hub().unwrap();
        let portal = Portal {
            run: Some(run),
            floor: 1,
            difficulty: crate::tower::Difficulty::Normal,
            levels: [1, 1],
            opener: String::new(),
            members: BTreeSet::new(),
            closed: String::new(),
        };
        registry
            .portals
            .insert((lobby, BlockPos::new(0, 0, 0)), portal);
        let now = Instant::now();
        assert!(!registry.stop_idle(&mut store, lobby, now));
        assert!(registry.instance(lobby).is_some());
        registry.portals.clear();
        assert!(registry.stop_idle(&mut store, lobby, now));
    }

    #[test]
    fn quick_slots_are_written_into_the_profile_and_read_at_the_join() {
        let mut store = Store::open_in_memory().unwrap();
        let admin = Actor::Admin { uid: 1000, pid: 1 };
        let account = store
            .accounts()
            .allow(admin, "test-glyph-0001", Some("Alice"))
            .unwrap()
            .id;
        // trvd keeps its players' chosen collectables in the same `extra`.
        store
            .profile()
            .upsert_profile_meta_local(
                account,
                &ProfileMeta {
                    active_class_id: None,
                    extra: Some(json!({ "collections": { "2": "zq_mount" } })),
                },
            )
            .unwrap();
        // A block in the block bag's first slot (global 200), which the Build mode takes.
        let block = libretrv_content::tables::ItemDef {
            category: "Blocks".into(),
            stackable: true,
            components: vec![0x00, 0x62, 0x68, 0x64],
            ..libretrv_content::tables::ItemDef::new("placeable/block/textured/stone_01")
        };
        let items = libretrv_content::tables::ItemCatalog::from_items(vec![block]);
        let mut registry = registry_with(&mut store, |content| content.with_items(items));
        registry
            .join_hub(&mut store, SessionId(1), PlayerSeed::new(account))
            .unwrap();
        let stone = [ItemStack::new("placeable/block/textured/stone_01", 1)];
        registry
            .grant_items(&mut store, account, &stone, &[])
            .unwrap();
        let mut changed = Inventory::new();
        changed.quick_slots_mut().set(QuickSlotMode::Build, 2, 200);
        let update = InventoryUpdate {
            changes: Vec::new(),
            quick_slots: vec![QuickSlotChange {
                mode: QuickSlotMode::Build,
                index: 2,
                global: 200,
            }],
        };
        registry.note_inventory(account, &update, Some(changed.quick_slots_json()));
        registry.flush_due(&mut store, Instant::now()).unwrap();
        let extra = store
            .profile()
            .load(account)
            .unwrap()
            .meta
            .unwrap()
            .value
            .extra
            .unwrap();
        assert_eq!(extra[QUICK_SLOTS_KEY]["1"][2], json!(200));
        assert_eq!(
            extra["collections"]["2"],
            json!("zq_mount"),
            "other keys stay"
        );
        // They come back at the next join.
        registry.leave(&mut store, SessionId(1)).unwrap();
        registry
            .join_hub(&mut store, SessionId(2), PlayerSeed::new(account))
            .unwrap();
        let inventory = registry.inventory(SessionId(2)).unwrap();
        assert_eq!(inventory.quick_slots().of(QuickSlotMode::Build)[2], 200);
    }

    /// An allowed account named `name`, with a made-up Glyph id.
    fn allowed(store: &mut Store, glyph: &str, name: &str) -> AccountId {
        let admin = Actor::Admin { uid: 1000, pid: 1 };
        store.accounts().allow(admin, glyph, Some(name)).unwrap().id
    }

    /// A seed with made-up energy stats: a maximum of 80 and 4 a second.
    fn energetic(account: AccountId) -> PlayerSeed {
        let mut seed = PlayerSeed::new(account);
        seed.base_stats[crate::stats::MAX_ENERGY] = 80.0;
        seed.base_stats[crate::stats::ENERGY_REGEN] = 40.0;
        seed
    }

    /// `seed`'s base stats with stat 5 EnergyRegen at `regen`.
    fn with_regen(seed: &PlayerSeed, regen: f32) -> crate::stats::StatSheet {
        let mut base = seed.base_stats;
        base[crate::stats::ENERGY_REGEN] = regen;
        crate::stats::StatSheet::new(base)
    }

    #[test]
    fn a_join_brings_full_energy_no_cooldowns_and_a_generator_seeded_with_the_entity_id() {
        use crate::abilities::Prediction;
        use crate::energy::EnergyRule;

        let mut store = Store::open_in_memory().unwrap();
        let alice = allowed(&mut store, "test-glyph-0002", "Alice");
        let mut registry = registry(&mut store);
        // Host-chosen entity ids, unlike the session numbers, so that a generator seeded with
        // the session would show.
        let (first, second) = (EntityId(5_001), EntityId(7_003));
        registry
            .join_hub(
                &mut store,
                SessionId(1),
                energetic(alice).with_entity(first),
            )
            .unwrap();
        let now = Instant::now();
        let player = registry.player_mut(SessionId(1)).unwrap();
        assert_eq!(player.entity, first);
        assert_eq!(player.energy(now).integer(), 80);
        assert!(player.cooldowns().is_empty());
        let draws: Vec<u64> = (0..4).map(|_| player.prediction().next_u64()).collect();
        let mut seeded = Prediction::new(first.0);
        assert_eq!(draws, (0..4).map(|_| seeded.next_u64()).collect::<Vec<_>>());
        let mut by_session = Prediction::new(1);
        assert_ne!(
            draws,
            (0..4).map(|_| by_session.next_u64()).collect::<Vec<_>>()
        );
        // Spent and cooling down before the leave.
        let stats = player.energy_stats();
        let spent = player
            .energy(now)
            .spend(50.0, EnergyRule::NotBelowZero, stats);
        assert_eq!(spent.changed(), Some(30));
        let started = player
            .cooldowns_mut()
            .start("abilities/test/crash", 2.0, "", "", 1, false);
        assert!(started.is_some());
        // A new join, after a leave, starts afresh under its new entity id.
        registry.leave(&mut store, SessionId(1)).unwrap();
        registry
            .join_hub(
                &mut store,
                SessionId(2),
                energetic(alice).with_entity(second),
            )
            .unwrap();
        let player = registry.player_mut(SessionId(2)).unwrap();
        assert_eq!(player.entity, second);
        assert_eq!(player.energy(now).integer(), 80);
        assert!(player.cooldowns().is_empty());
        let mut seeded = Prediction::new(second.0);
        let mut by_session = Prediction::new(2);
        let draw = player.prediction().next_u64();
        assert_eq!(draw, seeded.next_u64());
        assert_ne!(draw, by_session.next_u64());
    }

    #[test]
    fn energy_regenerates_at_each_tick_and_stays_while_dead_and_after_the_respawn() {
        use std::time::Duration;

        use crate::energy::EnergyRule;

        let mut store = Store::open_in_memory().unwrap();
        let alice = allowed(&mut store, "test-glyph-0003", "Alice");
        let mut registry = registry(&mut store);
        let seed = energetic(alice);
        registry
            .join_hub(&mut store, SessionId(1), seed.clone())
            .unwrap();
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let player = registry.player_mut(SessionId(1)).unwrap();
        let stats = player.energy_stats();
        let spent = player
            .energy(t0)
            .spend(70.0, EnergyRule::NotBelowZero, stats);
        assert_eq!(spent.changed(), Some(10));
        // Alive, the tick at 1 s brings the 4 of its second. Stat 5 then falls to 0: the ticks
        // after it add nothing, and the second before it stays counted at 4 a second, which a
        // read at 3 s alone, without the tick, would have counted at 0.
        registry.tick(at(1));
        let player = registry.player_mut(SessionId(1)).unwrap();
        player.stats = with_regen(&seed, 0.0);
        registry.tick(at(2));
        let player = registry.player_mut(SessionId(1)).unwrap();
        assert_eq!(player.energy(at(3)).integer(), 14);
        // Dead, killed by a second player's hits, a save and, a hit window on, a death, nothing
        // comes back, whatever stat 5 is.
        player.stats = with_regen(&seed, 40.0);
        let bob = allowed(&mut store, "test-glyph-0004", "Bob");
        registry
            .join_hub(&mut store, SessionId(2), PlayerSeed::new(bob))
            .unwrap();
        let (admin, hub) = (Actor::Admin { uid: 1000, pid: 1 }, registry.hub().unwrap());
        registry
            .set_pvp(&mut store, admin, hub, true, None)
            .unwrap();
        let lethal = flat_hit(1_000_000);
        let now = at(3);
        let window = crate::data::Data::builtin().tuning().combat.hit_window;
        for at in [now - window, now] {
            registry
                .strike(SessionId(2), Strike::Ability, Some(&lethal), at, &|_| true)
                .unwrap();
        }
        registry.tick(at(4));
        registry.tick(at(8));
        let player = registry.player_mut(SessionId(1)).unwrap();
        assert_eq!(player.energy(at(8)).integer(), 14);
        // The respawn leaves it so, and it regenerates from the next tick on.
        registry.respawn(SessionId(1), at(8)).unwrap();
        registry.tick(at(9));
        registry.tick(at(11));
        let player = registry.player_mut(SessionId(1)).unwrap();
        assert_eq!(player.energy(at(11)).integer(), 22);
    }
}
