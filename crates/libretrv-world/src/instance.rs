//! A world instance: one hub or adventure world with its players and their health. It holds
//! terrain, saved edits, placed objects, mobs, worn blocks, protected areas and placed
//! cornerstones. It holds the map columns each player holds ([`crate::stream`]), and its store row
//! with the current PvP and protection switches.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use libretrv_content::kiwi::Cell;
use libretrv_store::{
    Aabb, AccountId, AreaId, ObjectId, ProtectedArea, Store, World, WorldId, WorldKind,
};
use tracing::{debug, debug_span, info, trace, warn};

use crate::attack::{self, AttackReach};
use crate::block::Block;
use crate::block_kinds;
use libretrv_content::tables::{DamageInfo, InstaGrower, prefab_key};

use crate::abilities::{Interaction, Prediction};
use crate::ability_entities::{NO_AGGRO, Target};
use crate::class::ClassId;
use crate::columns::{
    COLUMN_CELLS, COLUMN_EDGE, ColumnTerrain, EncodedColumn, block_cell, column_origin,
    index_in_column, is_protected_cell, pos_in_column,
};
use crate::combat::{
    CombatStats, Dice, EngineMelee, HitForm, HitKind, PreferredType, RespawnRefusal,
    SHOT_ORIGIN_SLACK, Strike, StrikeOutcome, class_preferred, shot_hits, strike_reaches,
};
use crate::content::WorldContent;
use crate::cooldowns::{COOLDOWN_COMPONENT, Cooldowns, SILENT};
use crate::cornerstone::{
    self, Content, CornerstoneView, Due, PlacedCornerstone, PlotSpec, PlotView, Plots, Shown,
};
use crate::crafting::Crafting;
use crate::edits::{EditLayer, FlushPolicy};
use crate::effects::{NO_CASTER, Via, has_tag};
use crate::energy::{Energy, EnergyStats};
use crate::error::{EditRejection, RejectReason, WorldError};
use crate::events::{
    BlockChange, EntityId, EntityIds, Outgoing, PlayerView, SessionId, WorldEvent,
};
use crate::garden::{self, GardenEntry};
use crate::geom::{BlockPos, ChunkGeometry, ChunkPos, Position, Rotation};
use crate::guard::{self, BlockPermit, EditCause, EditTarget, PlotPermit, Protection, Rules};
use crate::inventory::Inventory;
use crate::liquids::Liquid;
use crate::loot::LootClock;
use crate::mobs::{Act, MobSeed, MobView, mob_place, settle};
use crate::motion::Blocks;
use crate::objects::{self, MAX_WORLD_OBJECTS, ObjectSpec, ObjectView};
use crate::progress::Progress;
use crate::provisional;
use crate::registry::{MobsSpawned, ToolHits};
use crate::stats::StatSheet;
use crate::stream::{ColumnViews, Heading, MAX_STREAM_RADIUS, StreamSettings};
use crate::terrain::TerrainGenerator;
use crate::wear::BlockTool;

mod hits;
pub(crate) use hits::{
    Broken, Dealer, Hit, HitPath, Landed, Landing, MobDeath, Rolls, Vitals, preferred_type,
};
mod press;
mod sight;
pub use sight::ViewData;
mod sim;
pub(crate) use sim::Sim;
mod rest;
pub(crate) use rest::Keepsake;
pub use rest::Rest;
mod club_garden;
mod sponges;
mod terraform;
pub(crate) use sponges::Soak;

/// Settings of one instance.
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceConfig {
    /// Geometry of the chunks [`Instance::chunk_blocks`] returns (a placeholder,
    /// [`crate::provisional::DEFAULT_CHUNK_EDGE`]).
    pub chunk: ChunkGeometry,
    /// The world's extent: edits outside are refused and nothing is visible there.
    pub bounds: Aabb,
    /// Movement reaches players within this many blocks; `None` reaches the whole instance.
    pub interest_radius: Option<f32>,
    /// The plots cornerstones are placed on (trvd: the hub entry's captured plots), besides those
    /// of an adventure ground's lots ([`crate::AdventureGround::plots`]). A world without plots
    /// takes no cornerstones.
    pub plots: Vec<PlotSpec>,
    /// When block edits are written.
    pub flush: FlushPolicy,
    /// How far outside the bounds a player may move (see [`provisional::MOVEMENT_MARGIN`]).
    pub movement_margin: f32,
    /// Whether the world keeps, for each player that receives map columns
    /// ([`crate::PlayerSeed::columns`]), which of them it holds. This applies when its terrain is
    /// made of map columns ([`Instance::column_terrain`]). A protection switch then sends each
    /// such player every column it holds again. So does its join when the switch changed since its
    /// entry's columns went out ([`crate::stream`]). On by default.
    pub column_views: bool,
    /// With column views, map streaming: the columns past the entry's go to a player as it moves
    /// ([`crate::Registry::columns_due`]). `None`, the default, streams nothing, and every player
    /// then counts as holding every column ([`Instance::has_column`]).
    pub stream: Option<StreamSettings>,
    /// The captured entry's creatures that walk about ([`crate::npcs`]): each one's entity, as the
    /// entry spawns it, and its position there. None by default.
    pub entry_walkers: Vec<(EntityId, [f32; 3])>,
}

impl InstanceConfig {
    /// Defaults for a hub ([`crate::provisional`]).
    pub fn hub() -> Self {
        let (min, max) = provisional::HUB_BOUNDS;
        Self {
            chunk: ChunkGeometry::default(),
            bounds: Aabb::from_corners(min, max),
            interest_radius: Some(provisional::DEFAULT_INTEREST_RADIUS),
            plots: Vec::new(),
            flush: FlushPolicy::default(),
            movement_margin: provisional::MOVEMENT_MARGIN,
            column_views: true,
            stream: None,
            entry_walkers: Vec::new(),
        }
    }

    /// Defaults for an adventure world ([`crate::provisional`]).
    pub fn adventure() -> Self {
        let (min, max) = provisional::ADVENTURE_BOUNDS;
        Self {
            bounds: Aabb::from_corners(min, max),
            ..Self::hub()
        }
    }

    /// Checks the values that have no type-level guarantee.
    pub fn validate(&self) -> Result<(), WorldError> {
        if let Some(radius) = self.interest_radius
            && !(radius.is_finite() && radius >= 0.0)
        {
            return Err(WorldError::InvalidConfig(
                "interest radius must be finite and not negative".into(),
            ));
        }
        if !(self.movement_margin.is_finite() && self.movement_margin >= 0.0) {
            return Err(WorldError::InvalidConfig(
                "movement margin must be finite and not negative".into(),
            ));
        }
        if let Some(stream) = self.stream
            && stream.radius > MAX_STREAM_RADIUS
        {
            return Err(WorldError::InvalidConfig(format!(
                "map streaming's radius must be at most {MAX_STREAM_RADIUS} blocks"
            )));
        }
        Ok(())
    }
}

/// A protected area defined when a world is created (the hub's centre).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitialArea {
    /// The protected box.
    pub bounds: Aabb,
    /// Its label in the store.
    pub label: String,
}

/// Everything an instance needs besides its store row: produced by a [`crate::WorldFactory`].
pub struct InstanceSetup {
    /// Settings.
    pub config: InstanceConfig,
    /// Terrain.
    pub generator: Box<dyn TerrainGenerator>,
    /// Protected areas to define when the world is created (not when it is loaded).
    pub initial_protection: Vec<InitialArea>,
    /// Objects of the server, outside the guard, placed when the world loads holding no placed
    /// object (at its first load, after a reset) and placed anew by a reset of the loaded world.
    pub initial_objects: Vec<crate::objects::ObjectSpec>,
    /// A cave's world's cave ([`crate::geode`]), which the instance keeps; `None` for any other.
    pub geode: Option<Box<crate::geode::Cave>>,
}

impl fmt::Debug for InstanceSetup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstanceSetup")
            .field("config", &self.config)
            .field("generator", &self.generator.profile_id())
            .field("initial_protection", &self.initial_protection)
            .field("initial_objects", &self.initial_objects.len())
            .field("geode", &self.geode.as_ref().map(|cave| cave.letter))
            .finish()
    }
}

/// A player's health while it is in a world ([`crate::Registry::player_health`]), built from the
/// player's vitals and its regeneration clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Health {
    /// Current health, at most `max`.
    pub now: f64,
    /// Its maximum: stat 2 of its stats ([`crate::stats::StatSheet::max_health`]).
    pub max: f64,
    /// When its regeneration's update next sends it (`Instance::regenerate`); `None` before its
    /// first tick in a world, which counts as due.
    pub regen_at: Option<Instant>,
}

impl Health {
    /// Full health of the maximum `max`, with nothing scheduled.
    pub fn full(max: f64) -> Self {
        Self {
            now: max,
            max,
            regen_at: None,
        }
    }
}

/// A player in an instance.
#[derive(Clone, Debug)]
pub(crate) struct Player {
    pub(crate) entity: EntityId,
    pub(crate) account: AccountId,
    pub(crate) name: Option<String>,
    pub(crate) class: ClassId,
    /// Whether it plays its class as a trial, a class it does not own (`crate::class`).
    pub(crate) trial: bool,
    pub(crate) position: Position,
    pub(crate) rotation: Rotation,
    /// Where it comes back after a death or a knockout in an adventure2 world: the arrival of its
    /// own start, picked when it joins (`Instance::arrival_now`). On the official server a respawn
    /// at another slot's age went to the player's own start. `None` elsewhere.
    pub(crate) arrival: Option<Position>,
    /// Its velocity, as its last move gave it ([`crate::Registry::move_player`]): its ally
    /// matches its speed ([`crate::allies`]), and a push carries it on (`Sim::player_hurt`).
    pub(crate) velocity: [f32; 3],
    /// The build bag slot of the block it chose in build mode, the Placeable of its equipment
    /// ([`crate::Registry::choose_block`]): the block a mount of `transformerprefabequipped` lays.
    pub(crate) chosen_block: Option<usize>,
    /// When its last move arrived, when the host said ([`crate::Registry::move_player_at`]): a
    /// throw carries its feet on from there (`crate::ability_entities`).
    pub(crate) moved_at: Option<Instant>,
    /// When its health is next sent ([`Health::regen_at`]); its vitals are its entity's.
    pub(crate) regen_at: Option<Instant>,
    /// When its regeneration last brought its health up to date (`Instance::regenerate`); `None`
    /// while it is dead and before its first tick.
    pub(crate) regen_from: Option<Instant>,
    /// Whether its regeneration moved its health since its last update.
    pub(crate) regen_untold: bool,
    /// When its last death save came, 0x02 f11 (`Sim::wound`); `None` for none since its last
    /// death or its arrival. The exe's value over a transfer is unread.
    pub(crate) last_save: Option<Instant>,
    /// Until when its hit window holds, in which no hit lands on it (`Sim::wound` opens it).
    pub(crate) hit_window: Option<Instant>,
    /// Whether it receives map columns ([`crate::PlayerSeed::columns`]).
    pub(crate) columns: bool,
    /// Its death, while it is dead ([`crate::combat`]), which is exactly while its vitals are at 0:
    /// `Sim::wound` begins it, a transfer carries it and only the respawn ends it.
    pub(crate) death: Option<Death>,
    /// When it last died in this world, kept past its respawn: a floor's clear is flawless for
    /// it when that came before the run's clock started ([`WorldEvent::FloorCleared`]).
    pub(crate) died_at: Option<Instant>,
    /// When the Shots of its last bullets arrived, at most
    /// [`crate::ability_entities::SHOTS_PER_SPACING`], the oldest first.
    pub(crate) last_fired: Vec<Instant>,
    /// Its progress in each class it has any in ([`crate::progress`]); a class without an entry
    /// is at [`Progress::START`].
    pub(crate) progress: BTreeMap<ClassId, Progress>,
    /// The subclass of each class that has one ([`crate::Registry::set_subclass`]).
    pub(crate) subclasses: BTreeMap<ClassId, ClassId>,
    /// When a client last changed a subclass ([`crate::Registry::check_subclass`]): none at its
    /// join, a transfer's too.
    pub(crate) subclass_changed: Option<Instant>,
    /// Its subclass's power rank and level as its passive's tier gates read them
    /// ([`crate::Registry::follow_subclass`]): none until the registry first works it out, and
    /// without a subclass.
    pub(crate) subclass_standing: Option<crate::subclass::Standing>,
    /// What it holds ([`crate::inventory`]).
    pub(crate) inventory: Inventory,
    /// Its stats ([`crate::stats`]).
    pub(crate) stats: StatSheet,
    /// The slot types whose class inventory piece it unbound ([`crate::gear`]).
    pub(crate) unbound: BTreeSet<i64>,
    /// Whether its client is still loading the world: until [`crate::Registry::client_loaded`] no
    /// mob takes it as a target, chases it, swings at it or shoots it (nobody
    /// is hurt before the client has loaded).
    pub(crate) loading: bool,
    /// Its energy ([`crate::energy`]), reached through [`Player::energy`], which regenerates it
    /// first: full at its join (a transfer's too), regenerated at each tick of its
    /// instance, and left as it was at its respawn.
    energy: Energy,
    /// Its cooldowns ([`crate::cooldowns`]): none at its join.
    cooldowns: Cooldowns,
    /// The generator of its predicted shots ([`Prediction`]), seeded with its entity id when it
    /// joins, as the authority seeds its own at its first draw (`FUN_140767360`) and the client
    /// seeds its own.
    prediction: Prediction,
    /// Its interaction ([`crate::abilities`]): none at its join;
    /// a world change and a class switch drop it, and its death ends it.
    interaction: Interaction,
    /// Its ally's entity ([`crate::allies`]): none at its join, a transfer's too.
    pub(crate) ally: Option<EntityId>,
    /// Its familiar ([`crate::allies`]): what its worn bar asks for and what is out.
    pub(crate) familiar: crate::allies::Familiar,
    /// Its companion and the NPC prefab of it ([`crate::welcome_back`]): none at its join.
    pub(crate) companion: Option<(EntityId, String)>,
    /// The items it wears, whose effects it holds while it lives ([`crate::Registry::wear`]): none
    /// at its join, a transfer's too.
    pub(crate) worn: Vec<crate::abilities::Worn>,
    /// The paths of its bar's items ([`crate::Registry::wear`]).
    pub(crate) bar: Vec<String>,
    /// What its held upgrades grant ([`crate::Registry::hold`]): none at its join, a
    /// transfer's too.
    pub(crate) held: crate::progression::Held,
    /// When each boost it runs ends, by its effect's path ([`crate::boosts`]): none at its join.
    pub(crate) boosts: BTreeMap<String, Instant>,
    /// The calendar's effects it wears, the season's and the event's
    /// ([`crate::Registry::put_on_calendar`]): put on again at its respawn.
    pub(crate) calendar: Vec<String>,
    /// The effect showing its rested pool and the pool's end ([`crate::Registry::show_rested`]):
    /// none at its join, put on again at its respawn.
    pub(crate) rested: Option<(String, Instant)>,
    /// The bait it holds ([`crate::baits`]): none at its join, until the host puts back what it
    /// kept.
    pub(crate) bait: Option<crate::baits::HeldBait>,
    /// Its cast while it fishes ([`crate::fishing`]): none at its join, a transfer's too.
    pub(crate) cast: Option<crate::fishing::Cast>,
    /// When each of its Depths catch procs may fire again, by prefab key ([`crate::angler`]):
    /// none at its join, a transfer's too.
    pub(crate) angler_cooling: BTreeMap<String, Instant>,
    /// Its profession skills and its craft ([`crate::crafting`]): no craft at its join.
    pub(crate) crafting: Crafting,
    /// The liquid at its feet as its 0x26 last reported it ([`crate::liquids`]); none when it
    /// joins.
    pub(crate) liquid: Liquid,
    /// The block ids under its feet and at its body as its last move read them, which its 0x310s
    /// hear (`crate::effects`); [`libretrv_content::tables::NO_BLOCK`] for each when it joins.
    pub(crate) blocks: [u16; 2],
    /// The trap cells it touches ([`crate::traps`]): none at its join.
    pub(crate) touching: crate::traps::Touching,
    /// The liquids' cells its box meets ([`crate::liquids`]): none at its join.
    pub(crate) wading: crate::liquids::Wading,
    /// The item and upgrade type its forge window holds a preview of ([`crate::forge`]); none when
    /// it joins, as its entity's 0x126 holds none.
    pub(crate) previewed: Option<(EntityId, i64)>,
    /// Its quick-slot mode from its last `SetMode`, 0 adventure and 1 build
    /// ([`crate::AbilityInput::Mode`]): adventure at its join.
    pub(crate) mode: i64,
    /// What it rides from its last ride heard ([`crate::abilities::AbilityInput::Rode`]): on
    /// foot at its join.
    pub(crate) ride: crate::abilities::Ride,
    /// Its conveyance's riding abilities while it rides and the effects they put on
    /// ([`crate::Registry::ride_abilities`]): none at its join.
    pub(crate) riding: (Vec<String>, Vec<EntityId>),
    /// The effects of the conveyance form it holds and those they put on
    /// ([`crate::Registry::form_effects`]): none at its join.
    pub(crate) form: (Vec<String>, Vec<EntityId>),
    /// The effect that shows its form launcher's cooldown ([`crate::conveyance_forms`]): none at
    /// its join.
    pub(crate) form_timer: Option<EntityId>,
    /// Its 0x5A unfires heard in the air that wait for its landing, each with when it came
    /// (`crate::effects` trigger docs).
    pub(crate) landing: Vec<(EntityId, Instant)>,
    /// Where it last stood, for a fall out of the world ([`crate::void_rescue`]): nowhere at its
    /// join.
    pub(crate) footing: crate::void_rescue::Footing,
    /// The zone whose player effects it wears ([`crate::zone_effects`]): none at its join.
    pub(crate) zone_worn: crate::zone_effects::Worn,
    /// Its explorer state in a world of `explorer.yaml worlds` ([`crate::geode::explorer`]):
    /// none at its join, until the cave's join hook makes it one.
    pub(crate) explorer: Option<crate::geode::explorer::Explorer>,
}

impl Player {
    /// Whether mobs may fight it: alive, and its client done loading the world.
    pub(crate) fn in_play(&self) -> bool {
        self.death.is_none() && !self.loading
    }

    /// Its energy brought up to `now` for a check or a set: regenerated while it lives
    /// (`FUN_1408c2810`: while its health is above 0, which is while it lives), its clock stopped
    /// otherwise ([`crate::energy`]).
    pub(crate) fn energy(&mut self, now: Instant) -> &mut Energy {
        let stats = self.energy_stats();
        let alive = self.death.is_none();
        self.energy.regenerate(now, stats, alive);
        &mut self.energy
    }

    /// Brings its health, `vitals`, up to `now` by its regeneration as its client predicts it
    /// ([`Vitals::regenerate`], with its current HealthRegen).
    pub(crate) fn regenerate(&mut self, vitals: &mut Vitals, now: Instant) {
        if !vitals.alive() {
            self.regen_from = None;
            self.regen_untold = false;
            return;
        }
        let seconds = self.regen_from.map_or(0.0, |from| {
            now.saturating_duration_since(from).as_secs_f64()
        });
        let regen = self.stats.value(crate::stats::HEALTH_REGEN);
        self.regen_untold |= vitals.regenerate(seconds, regen);
        self.regen_from = Some(self.regen_from.map_or(now, |from| from.max(now)));
    }

    /// Its energy as the last regenerate left it, each tick's at least (`Instance::regenerate`):
    /// for a set that has no clock, an effect's end's ([`crate::effects`]).
    pub(crate) fn energy_as_ticked(&mut self) -> &mut Energy {
        &mut self.energy
    }

    /// Its energy brought up to `now` as [`Player::energy`] would, for a test that changes nothing.
    pub(crate) fn energy_at(&self, now: Instant) -> Energy {
        let mut energy = self.energy.clone();
        energy.regenerate(now, self.energy_stats(), self.death.is_none());
        energy
    }

    /// The stats its energy follows, which the energy's sets take: stats 3 and 5 of its sheet,
    /// or N-Charge's 42 and 43 in its hotbar's mode 3 while it explores
    /// ([`EnergyStats::routed`]).
    pub(crate) fn energy_stats(&self) -> EnergyStats {
        EnergyStats::routed(&self.stats, self.mode)
    }

    /// Returns its energy and N-Charge as they are, for a read that changes nothing
    /// ([`crate::geode::ncharge::current`]).
    pub(crate) fn energy_held(&self) -> &Energy {
        &self.energy
    }

    /// Its cooldowns ([`crate::cooldowns`]), which an effect's CanApply reads too
    /// ([`crate::effects`]).
    pub(crate) fn cooldowns(&self) -> &Cooldowns {
        &self.cooldowns
    }

    /// Its cooldowns, to start, tick and complete ([`crate::cooldowns`]).
    pub(crate) fn cooldowns_mut(&mut self) -> &mut Cooldowns {
        &mut self.cooldowns
    }

    /// The generator of its predicted shots, to draw from and seed again ([`Prediction`]).
    pub(crate) fn prediction(&mut self) -> &mut Prediction {
        &mut self.prediction
    }

    /// Its interaction ([`Interaction`]).
    pub(crate) fn interaction(&self) -> &Interaction {
        &self.interaction
    }

    /// Its interaction, to run ([`Interaction`]).
    pub(crate) fn interaction_mut(&mut self) -> &mut Interaction {
        &mut self.interaction
    }
}

/// A dead player's death ([`crate::combat`]): when it died, whether its respawn is allowed and
/// whether its gate was sent as closed until then. It also records whether a tick's effects part
/// has ended what it held, and whether it asked to respawn before that ([`Instance::respawn`]).
/// Last, the tombstone it left, with the players who were sent it, and who killed it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Death {
    pub(crate) at: Instant,
    pub(crate) allowed: bool,
    pub(crate) held: bool,
    pub(crate) ended: bool,
    pub(crate) asked: bool,
    pub(crate) tombstone: Option<(crate::Tombstone, Vec<SessionId>)>,
    pub(crate) killer: EntityId,
}

impl Death {
    /// A death at `at`, its respawn not yet weighed, with no tombstone.
    pub(crate) fn at(at: Instant) -> Self {
        Self {
            at,
            allowed: false,
            held: false,
            ended: false,
            asked: false,
            tombstone: None,
            killer: crate::effects::NO_CASTER,
        }
    }
}

impl Player {
    fn view(&self) -> PlayerView {
        PlayerView {
            entity: self.entity,
            account: self.account,
            name: self.name.clone(),
            class: self.class,
            position: self.position,
            rotation: self.rotation,
            moved_at: self.moved_at,
        }
    }
}

/// Who is joining.
#[derive(Clone, Debug)]
pub(crate) struct Arrival {
    pub(crate) account: AccountId,
    pub(crate) name: Option<String>,
    pub(crate) class: ClassId,
    /// Whether it plays `class` as a trial (`crate::class`): as stored at a join, as it was for a
    /// transfer.
    pub(crate) trial: bool,
    /// The entity id the host chose ([`crate::PlayerSeed::entity`]), else the counter's next.
    pub(crate) entity: Option<EntityId>,
    /// Its health on arrival: full for a join, as it was for a transfer.
    pub(crate) health: Health,
    /// Its death: none at a join, as it was for a transfer.
    pub(crate) death: Option<Death>,
    /// Whether it receives map columns ([`crate::PlayerSeed::columns`]).
    pub(crate) columns: bool,
    /// Its progress in its classes ([`crate::PlayerSeed::progress`]).
    pub(crate) progress: BTreeMap<ClassId, Progress>,
    /// Its subclasses ([`crate::PlayerSeed::subclasses`]).
    pub(crate) subclasses: BTreeMap<ClassId, ClassId>,
    /// What it holds ([`crate::PlayerSeed::inventory`]).
    pub(crate) inventory: Inventory,
    /// Its stats ([`crate::stats`]): built at a join, kept through a transfer.
    pub(crate) stats: StatSheet,
    /// The slot types whose class inventory piece it unbound ([`crate::gear`]): at a join those
    /// its class may not wear, kept through a transfer.
    pub(crate) unbound: BTreeSet<i64>,
    /// Whether its client is still loading the world ([`crate::PlayerSeed::loading`]).
    pub(crate) loading: bool,
    /// Its profession skills and histories ([`crate::PlayerSeed::crafting`]), no craft.
    pub(crate) crafting: Crafting,
}

/// The result of an accepted block edit.
#[derive(Clone, Debug, PartialEq)]
pub struct EditApplied {
    /// The change, or `None` when the position already held the block.
    pub change: Option<BlockChange>,
    /// Where the edit is recorded.
    pub target: EditTarget,
    /// [`WorldEvent::BlocksChanged`] for every other player of the instance; when the block tool
    /// took the block away ([`crate::Registry::break_block`]), after the tool's last hit
    /// ([`WorldEvent::BlockDamaged`]) for every player.
    pub events: Vec<Outgoing>,
}

/// One block an admin stamp changed ([`crate::Registry::admin_stamp`]), with what the world's own
/// edits held there before, so that [`crate::Registry::admin_unstamp`] can put it back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StampedCell {
    /// Where.
    pub pos: BlockPos,
    /// The block the stamp placed.
    pub placed: Block,
    /// The world's edit there before the stamp; `None` when the generated terrain showed.
    pub before: Option<Block>,
    /// The data word that edit's cell carried of its own (a turned or pressed block).
    pub word: Option<u32>,
}

/// What a stamp would do, checked before anything changes.
#[derive(Debug, Default)]
pub(crate) struct StampCheck {
    /// Permitted writes, each with the cell it stamps.
    writes: Vec<(BlockPermit, StampedCell)>,
    /// Positions that already held their block.
    pub(crate) unchanged: usize,
    /// Positions the guard refused, or blocks the catalog does not have.
    pub(crate) refused: usize,
}

impl StampCheck {
    /// How many blocks the stamp changes.
    pub(crate) fn changes(&self) -> usize {
        self.writes.len()
    }
}

/// What taking a stamp back would do, checked before anything changes.
#[derive(Debug, Default)]
pub(crate) struct UnstampCheck {
    /// Positions whose edit goes, so the generated terrain shows again.
    removals: Vec<BlockPos>,
    /// Permitted writes of the block that was there before, with its data word.
    restores: Vec<(BlockPermit, Block, Option<u32>)>,
    /// Positions that no longer hold what the stamp placed; left as they are.
    pub(crate) kept: usize,
    /// Earlier blocks the guard now refuses (a protected area or a cornerstone came since).
    pub(crate) refused: usize,
}

impl UnstampCheck {
    /// How many blocks are put back.
    pub(crate) fn changes(&self) -> usize {
        self.removals.len() + self.restores.len()
    }
}

impl From<ProtectedArea> for Protection {
    fn from(area: ProtectedArea) -> Self {
        Self {
            id: area.id,
            bounds: area.bounds,
            label: area.label,
        }
    }
}

/// The dungeon clears a world keeps until trvd takes them, once a second.
const CLEARS_KEPT: usize = 64;

/// How far from a wild plant's cell a player harvesting it may be, in blocks (the client's own
/// interaction reach is shorter).
const WILD_REACH: f32 = 12.0;

/// The placed object a harvest layer's `object` is shown as: a fixture's id (the negative of its
/// entity id, which the store holds nothing of), the server's.
fn harvest_view(object: &crate::adventure::harvest::HarvestObject) -> ObjectView {
    let [x, y, z] = object.cell;
    let entity = EntityId(object.entity);
    ObjectView {
        id: cornerstone::fixture_id(entity),
        path: object.path.clone(),
        cell: BlockPos::new(x, y, z),
        rotation: object.rotation,
        tilt: 0,
        owner: None,
        entity: Some(entity),
    }
}

/// One loaded world.
pub struct Instance {
    world: World,
    config: InstanceConfig,
    pub(crate) generator: Box<dyn TerrainGenerator>,
    content: Arc<WorldContent>,
    areas: Vec<Protection>,
    edits: EditLayer,
    /// The cells the server changed, never saved ([`crate::traps`]).
    pub(crate) transient: crate::traps::Transient,
    /// The block entities the server set at cells, never saved: the coins taken
    /// ([`crate::minigame::SetBodies`]).
    pub(crate) set_bodies: crate::minigame::SetBodies,
    /// When the mobs next meet the players' spikes ([`crate::traps`]).
    pub(crate) mob_spikes: crate::traps::MobSpikes,
    /// The harvest layers' live entities born and spent ([`crate::live_plants`]).
    pub(crate) live_plants: crate::live_plants::LivePlants,
    /// The converters' cells that go back, in the order they were put ([`crate::converters`]).
    pub(crate) reverts: Vec<crate::converters::Revert>,
    /// The cells converters of the chosen block lay, for the registry to place
    /// ([`crate::Registry::lay_chosen`]).
    pub(crate) laying: Vec<crate::converters::Laying>,
    /// Its FishingService's nibble chance and when it next rises ([`crate::fishing`]).
    pub(crate) nibble: (f32, Option<Instant>),
    /// The liquid flow: its flowed cells, never saved, and the cells due a look ([`crate::flow`]).
    pub(crate) flow: crate::flow::Flow,
    /// The plots and the cornerstones standing on them.
    pub(crate) plots: Plots,
    /// Placed objects, by id, each with the entity id it is shown with once it was shown
    /// ([`ObjectView::entity`]), and the cell each occupies.
    pub(crate) objects: BTreeMap<ObjectId, ObjectView>,
    object_cells: HashMap<BlockPos, ObjectId>,
    /// The placed creatures that walk about ([`crate::npcs`]).
    pub(crate) walkers: crate::npcs::Walkers,
    /// The Origin Portal Potion's open portals ([`crate::town_portal`]).
    pub(crate) town_portals: crate::town_portal::TownPortals,
    /// The cell a player's object holds under it, its item's material (crate::objects): what the
    /// client is shown there and its block tool targets ([`Instance::cell_at`]).
    anchors: HashMap<BlockPos, Cell>,
    /// Unordered pairs (smaller session first) of players within the interest radius.
    in_range: BTreeSet<(SessionId, SessionId)>,
    /// What the hit and effects cascade reads and writes, its players and mobs among it ([`Sim`]).
    pub(crate) sim: Sim,
    /// Which map columns each player holds, and the entries sent before a join
    /// ([`crate::stream`]).
    views: ColumnViews,
    /// The loot cubes in flight and the players' notices due ([`crate::loot`]).
    loot: LootClock,
    /// The woken dungeons ([`crate::dungeon_runs`]).
    pub(crate) runs: crate::dungeon_runs::Runs,
    /// The dungeons cleared since trvd last took them, by kit name and class, at most
    /// [`CLEARS_KEPT`] ([`crate::Registry::take_dungeon_clears`]).
    dungeon_clears: Vec<(String, crate::dungeons::KitClass)>,
    /// What its players have seen of it, in an adventure world ([`crate::explored`]).
    explored: crate::explored::Explored,
    /// The residents of its open ground ([`crate::spawner`]).
    spawner: crate::spawner::Spawner,
    /// When it last ticked: the time its leave's removals take; no wall clock on an event path.
    last_tick: Option<Instant>,
    /// When it was loaded: its age's start, which an adventure2 world's start pick reads
    /// (`Instance::arrival_now`).
    opened: Instant,
    /// How many times it ticked, and those ticks' time on the clock ([`Instance::tick_time`]).
    ticks: (u64, Duration),
    /// How many events its last tick told, the room the next one's list starts with.
    told: usize,
    /// The world health bar's list as last sent ([`WorldEvent::WorldHealthMobs`]).
    world_health: Vec<EntityId>,
    /// Its invasion, if one is on ([`crate::invasions`]).
    pub(crate) invading: Option<crate::invasions::Invading>,
    /// A hub's critters ([`crate::critters`]).
    pub(crate) critters: crate::critters::Critters,
    /// For a club's world, its club and building rights ([`crate::Registry::club_world`]).
    club: Option<ClubWorld>,
    /// A delve's world's run ([`crate::delves`]); `None` in any other world.
    pub(crate) delve: Option<Box<crate::delves::Delve>>,
    /// A cave's world's cave ([`crate::geode`]); `None` in any other world.
    pub(crate) geode: Option<Box<crate::geode::Cave>>,
    /// A club's world's garden (crate::club_garden).
    club_garden: crate::club_garden::ClubGarden,
    /// What a move below the world does ([`crate::void_rescue`]).
    pub(crate) void_rescue: crate::void_rescue::VoidRescue,
    /// The grass and dirt around its players ([`crate::grow`]).
    pub(crate) turf: crate::grow::Turf,
    /// The liquids the mobs' boxes meet ([`crate::liquids`]).
    pub(crate) waders: crate::liquids::Waders,
}

/// What a club's world builds by: its club, as the book named it when the world loaded, the book,
/// its template, whose zones may forbid any change ([`crate::club_world::ClubTemplate::unmodifiable`]),
/// and the zone grid its definition gives the client.
#[derive(Debug, Clone)]
pub(crate) struct ClubWorld {
    pub(crate) club: crate::clubs::ClubId,
    pub(crate) book: crate::clubs::SharedClubs,
    pub(crate) template: crate::club_world::ClubTemplate,
    pub(crate) zones: crate::zones::ZoneLayout,
    /// The entities of its `clubchest` and `officerchest` services ([`crate::chests`]).
    pub(crate) chests: [EntityId; 2],
    /// The entities of its other services ([`Instance::club_world_services`]).
    pub(crate) services: [EntityId; 4],
}

impl fmt::Debug for Instance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Instance")
            .field("world", &self.world.id)
            .field("name", &self.world.name)
            .field("kind", &self.world.kind)
            .field("generator", &self.generator.profile_id())
            .field("areas", &self.areas.len())
            .field("edits", &self.edits.len())
            .field("cornerstones", &self.plots.placed().count())
            .field("objects", &self.objects.len())
            .field("players", &self.sim.players.len())
            .field("mobs", &self.mob_count())
            .finish_non_exhaustive()
    }
}

/// Returns a brain's move as its players are sent it.
fn steered(event: WorldEvent, transforms: bool) -> WorldEvent {
    match event {
        WorldEvent::MobMoved {
            mob,
            yaw,
            look,
            velocity,
            ..
        } if !transforms && velocity[0].hypot(velocity[2]) > 0.0 => WorldEvent::MobSteered {
            mob,
            yaw,
            look,
            velocity,
        },
        event => event,
    }
}

fn pair(a: SessionId, b: SessionId) -> (SessionId, SessionId) {
    if a <= b { (a, b) } else { (b, a) }
}

/// The salts of a dungeon spot's draws of its boss, its mini boss and its mob.
const BOSS_DRAW: u64 = 0xb055;
const MINI_BOSS_DRAW: u64 = 0x313b;
const ENEMY_DRAW: u64 = 0xe4e3;

/// A draw from 0 to below 1 for the dungeon spot `at` with `salt` ([`crate::data::MobDraw`]):
/// the same for the same spot, so a dungeon woken again holds the same mobs.
pub(crate) fn spot_draw(at: [i32; 3], salt: u64) -> f64 {
    let [x, y, z] = at.map(|value| u64::from(value as u32));
    let bits = crate::worldgen::mix(crate::worldgen::mix(x | z << 32) ^ y ^ salt) >> 11;
    bits as f64 / (1u64 << 53) as f64
}

/// The adventure ground `generator`'s terrain is made of, if it is.
fn ground_of(generator: &dyn TerrainGenerator) -> Option<&Arc<crate::AdventureGround>> {
    generator
        .columns()
        .and_then(ColumnTerrain::set)
        .and_then(|set| set.adventure_ground())
}

/// The hub's generated ground behind its plaza, when `generator`'s terrain is that.
fn hub_ground_of(generator: &dyn TerrainGenerator) -> Option<&Arc<crate::Generator>> {
    generator
        .columns()
        .and_then(ColumnTerrain::set)
        .and_then(|set| set.generator())
}

/// The cell `object` holds under it (crate::objects): a player's object (its own or a
/// cornerstone's fixture) of an item with a material. The server's have one only where the client
/// draws the object from it.
fn anchor_of(content: &WorldContent, object: &ObjectView) -> Option<Cell> {
    if object.owner.is_none() {
        content.objects.record(&object.path)?;
    }
    (content.objects).anchor(&object.path, object.rotation, object.tilt)
}

/// The run's rooms on their pads `generator`'s terrain is made of, if it is.
fn pads_of(generator: &dyn TerrainGenerator) -> Option<&Arc<crate::pads::Pads>> {
    let set = generator.columns().and_then(ColumnTerrain::set);
    set.and_then(|set| set.beyond().pads())
}

impl Instance {
    /// The world with its terrain settings recorded as the generator's (`profile_id`), when they
    /// differ from those stored.
    fn settle_profile(
        store: &mut Store,
        mut world: World,
        generator: &dyn TerrainGenerator,
        edits: usize,
        objects: usize,
    ) -> Result<World, WorldError> {
        let profile = generator.profile_id();
        if world.profile_id.as_deref() == Some(profile.as_str()) {
            return Ok(world);
        }
        match world.profile_id.as_deref() {
            Some(stored) if edits > 0 || objects > 0 => warn!(
                world = %world.id,
                stored,
                current = %profile,
                edits,
                objects,
                "the world's terrain settings changed; its stored edits and objects now stand on different terrain"
            ),
            Some(stored) => info!(
                world = %world.id,
                stored,
                current = %profile,
                "the world's terrain settings changed; nothing stored stands on its ground"
            ),
            None => {}
        }
        store.worlds().set_profile(world.id, &profile)?;
        world.profile_id = Some(profile);
        Ok(world)
    }

    /// Loads a world's protected areas, persisted edits and placed objects. Its entity ids come
    /// from `ids`, the registry's.
    pub(crate) fn open(
        store: &mut Store,
        world: World,
        config: InstanceConfig,
        generator: Box<dyn TerrainGenerator>,
        content: Arc<WorldContent>,
        ids: EntityIds,
    ) -> Result<Self, WorldError> {
        if world.kind == WorldKind::Cornerstone {
            return Err(WorldError::UnsupportedKind {
                world: world.id,
                kind: world.kind,
            });
        }
        config.validate()?;
        let spawn = generator.spawn();
        if !spawn.is_finite() || !spawn.is_near(&config.bounds, config.movement_margin) {
            return Err(WorldError::InvalidConfig(format!(
                "spawn point of world {} lies outside its bounds",
                world.id
            )));
        }
        let areas: Vec<Protection> = store
            .worlds()
            .protected_areas(world.id)?
            .into_iter()
            .map(Protection::from)
            .collect();
        let (edits, stats) = EditLayer::load(store, world.id, &content.blocks)?;
        let mut objects = BTreeMap::new();
        let mut object_cells = HashMap::new();
        let mut anchors = HashMap::new();
        for object in store.objects().list(world.id)? {
            let view = ObjectView::from(object);
            object_cells.insert(view.cell, view.id);
            // An object stored before its cell was kept gets it now.
            if let Some(cell) = anchor_of(&content, &view) {
                anchors.insert(view.cell, cell);
            }
            objects.insert(view.id, view);
        }
        let world = Self::settle_profile(store, world, &*generator, stats.edits, objects.len())?;
        info!(
            world = %world.id,
            name = %world.name,
            kind = %world.kind,
            areas = areas.len(),
            edits = stats.edits,
            rows = stats.rows,
            objects = objects.len(),
            "instance loaded"
        );
        // The config's plots, plus those of an adventure ground or the hub's generated ground on
        // their lots.
        let mut specs = config.plots.clone();
        specs.extend(ground_of(&*generator).map_or_else(Vec::new, |ground| ground.plots()));
        specs.extend(hub_ground_of(&*generator).map_or_else(Vec::new, |hub| hub.plots()));
        let plots = Plots::new(world.id, &specs, &areas, &ids);
        let views = ColumnViews::new(config.stream);
        let walkers = crate::npcs::Walkers::with_entry(&config.entry_walkers);
        let spawner =
            crate::spawner::Spawner::with_buried(store.worlds().dead_residents(world.id)?);
        let world_type = crate::converters::world_type(world.kind);
        let sim = Sim::new(
            Arc::clone(&content),
            ids,
            &*generator,
            world.pvp,
            world_type,
        );
        let turf = crate::grow::Turf::new(world.id);
        Ok(Self {
            world,
            config,
            generator,
            content,
            areas,
            edits,
            transient: crate::traps::Transient::default(),
            set_bodies: crate::minigame::SetBodies::default(),
            mob_spikes: crate::traps::MobSpikes::default(),
            live_plants: crate::live_plants::LivePlants::default(),
            reverts: Vec::new(),
            laying: Vec::new(),
            nibble: (0.0, None),
            flow: crate::flow::Flow::default(),
            plots,
            objects,
            object_cells,
            walkers,
            town_portals: crate::town_portal::TownPortals::default(),
            anchors,
            in_range: BTreeSet::new(),
            sim,
            views,
            loot: LootClock::default(),
            runs: crate::dungeon_runs::Runs::default(),
            dungeon_clears: Vec::new(),
            explored: crate::explored::Explored::default(),
            spawner,
            last_tick: None,
            opened: Instant::now(),
            ticks: (0, Duration::ZERO),
            told: 0,
            world_health: Vec::new(),
            invading: None,
            critters: crate::critters::Critters::default(),
            club: None,
            club_garden: crate::club_garden::ClubGarden::default(),
            void_rescue: crate::void_rescue::VoidRescue::default(),
            turf,
            waders: crate::liquids::Waders::default(),
            delve: None,
            geode: None,
        })
    }

    // reads

    /// The world's id.
    pub fn id(&self) -> WorldId {
        self.world.id
    }

    /// The world's store row, with its switches as they are in force now: the store's, kept live
    /// by [`crate::Registry::set_pvp`] and [`crate::Registry::set_protection`].
    pub fn world(&self) -> &World {
        &self.world
    }

    /// Hub or adventure.
    pub fn kind(&self) -> WorldKind {
        self.world.kind
    }

    /// For a club's world, its club, as the book named it when the world loaded.
    pub fn club(&self) -> Option<crate::clubs::ClubId> {
        self.club.as_ref().map(|world| world.club)
    }

    /// A delve's world's run, `None` in any other world.
    pub fn delve(&self) -> Option<&crate::delves::Delve> {
        self.delve.as_deref()
    }

    /// A delve's world's run, to change.
    pub fn delve_mut(&mut self) -> Option<&mut crate::delves::Delve> {
        self.delve.as_deref_mut()
    }

    /// A cave's world's cave, `None` in any other world.
    pub fn geode(&self) -> Option<&crate::geode::Cave> {
        self.geode.as_deref()
    }

    /// A cave's world's cave, to change.
    pub fn geode_mut(&mut self) -> Option<&mut crate::geode::Cave> {
        self.geode.as_deref_mut()
    }

    pub(crate) fn set_club(&mut self, club: Option<ClubWorld>) {
        self.club = club;
    }

    /// The building rights of this world, a club's ([`guard::ClubAccess`]).
    fn club_access(&self) -> Option<guard::ClubAccess<'_>> {
        self.club.as_ref().map(|world| guard::ClubAccess {
            club: world.club,
            book: &world.book,
            template: &world.template,
            zones: &world.zones,
        })
    }

    /// The place of `account` in this world's club, `None` outside a club's world (the
    /// requirements' `clubpermission` and `clubmember`, `FUN_14064b9b0`).
    pub(crate) fn club_standing(&self, account: AccountId) -> Option<crate::clubs::Standing> {
        let world = self.club.as_ref()?;
        let book = world.book.read().unwrap_or_else(PoisonError::into_inner);
        book.standing(world.club, account)
    }

    /// Whether this club's world's club has the fixture `prefab` placed and paid at `now` (Unix
    /// ms; [`crate::club_fixtures::Fixtures::is_active`]); false in any other world.
    pub(crate) fn club_fixture_active(&self, prefab: &str, now: i64) -> bool {
        let Some(world) = self.club.as_ref() else {
            return false;
        };
        let book = world.book.read().unwrap_or_else(PoisonError::into_inner);
        (book.club(world.club)).is_some_and(|club| club.fixtures.is_active(prefab, now))
    }

    /// Returns the world services of this world's club chests, in a club's world: the Club Chest's
    /// `clubchest` and the officers' `officerchest` ([`crate::chests`]). `None` elsewhere.
    #[must_use]
    pub fn club_chest_services(&self) -> Option<[(crate::chests::ChestKind, EntityId); 2]> {
        let [club, officer] = self.club.as_ref()?.chests;
        let kinds = crate::chests::ChestKind::CLUBS;
        Some([(kinds[0], club), (kinds[1], officer)])
    }

    /// Returns the world services of a club's world besides its chests: its `clubvault`,
    /// `clubfixtures`, `fixtureservice` and `adventureservice`, in this order (seen in a club's
    /// world but not in a vault club's; trvd's entry sends them only there).
    #[must_use]
    pub fn club_world_services(&self) -> Option<[EntityId; 4]> {
        self.club.as_ref().map(|world| world.services)
    }

    /// The type of this world's club, `None` outside a club's world or once its club is gone.
    #[must_use]
    pub fn club_kind(&self) -> Option<crate::clubs::ClubType> {
        let world = self.club.as_ref()?;
        let book = world.book.read().unwrap_or_else(PoisonError::into_inner);
        book.club(world.club).map(|club| club.kind)
    }

    /// The zone records of this world, a club's, by key, as its `worldpermissions` service shows
    /// them. They are the zones its club changed. For a vault club's world they are every hex
    /// reaching into its bounds at [`crate::clubs::Zone::VAULT`]. It is `None` outside a club's
    /// world.
    #[must_use]
    pub fn club_zones(&self) -> Option<Vec<(u32, crate::clubs::Zone)>> {
        let world = self.club.as_ref()?;
        let book = world.book.read().unwrap_or_else(PoisonError::into_inner);
        let club = book.club(world.club)?;
        if club.kind != crate::clubs::ClubType::Storage {
            return Some(
                club.zones
                    .iter()
                    .map(|(&key, zone)| (key, zone.clone()))
                    .collect(),
            );
        }
        let bounds = &self.config.bounds;
        let hexes = crate::club_world::hexes_within(
            world.zones.hex_size(),
            [bounds.min()[0], bounds.min()[2]],
            [bounds.max()[0], bounds.max()[2]],
        );
        Some(
            (hexes.into_iter())
                .map(|hex| (hex.key(), crate::clubs::Zone::VAULT))
                .collect(),
        )
    }

    /// The instance's settings.
    pub fn config(&self) -> &InstanceConfig {
        &self.config
    }

    /// Where players appear.
    pub fn spawn(&self) -> Position {
        self.generator.spawn()
    }

    /// The world's age at `now`, in seconds since it was loaded: what its clock reads, which an
    /// adventure2 world's start pick takes (`Instance::arrival_now`).
    #[must_use]
    pub fn age_at(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.opened).as_secs_f64()
    }

    /// Where `session`'s player comes back after a death or a knockout in an adventure2 world: its
    /// own start's arrival raised by its file's `respawn_plus`; `None` elsewhere.
    #[must_use]
    pub fn arrival_of(&self, session: SessionId) -> Option<Position> {
        self.sim.players.get(&session)?.arrival
    }

    /// Where a player joining now arrives, and where it comes back after a death. In an adventure2
    /// world it's the start its file's `starts.pick` gives at the world's age. The index is
    /// floor(age / slot) mod the starts (a guess), and the first without a pick. It lands on that
    /// start's arrival column ([`crate::worlds::Recipe::arrival_of`]), standing on the column's
    /// top. This is the fallback while the starts have no pads, and the first start's is the
    /// world's spawn itself. The arrival is then raised by the file's `respawn_plus` (0.1 in the
    /// Cursed Skylands). It's `None` in any other world.
    fn arrival_now(&self) -> Option<(Position, Position)> {
        let ground = ground_of(&*self.generator)?;
        let recipe = ground.recipe();
        let crate::worlds::Realm::Adventure2(key) = recipe.realm else {
            return None;
        };
        let file = key.file();
        let now = self.last_tick.unwrap_or(self.opened);
        let index = file.starts.index(self.age_at(now), recipe.starts().len());
        let at = if index == 0 {
            self.generator.spawn()
        } else {
            // Arrival columns lie well within an i32's blocks.
            let [x, z] = (recipe.arrival_of(ground.world().seed, index)).map(|v| v.floor() as i32);
            let floor = self.generator.columns()?.top_solid_y(x, z).unwrap_or(-1);
            Position::standing_on(BlockPos::new(x, floor, z))
        };
        let plus = file.arrival.respawn_plus.unwrap_or(0.0);
        Some((at, Position::new(at.x, at.y + plus, at.z)))
    }

    /// The block visible at `pos` (see the module notes).
    pub fn block_at(&self, pos: BlockPos) -> Block {
        self.blocks().block_at(pos)
    }

    /// Whether a block or an object may be placed over what stands at `pos`: air, a liquid or
    /// another kind the building tool takes over ([`crate::block_kinds::placed_over`]).
    #[must_use]
    pub fn replaceable(&self, pos: BlockPos) -> bool {
        let block = self.block_at(pos);
        block.is_air()
            || block_cell(&self.content.blocks, block)
                .is_some_and(|cell| crate::block_kinds::placed_over(cell.kind))
    }

    /// The generated terrain at `pos`, ignoring edits and cornerstones.
    pub fn generated_block_at(&self, pos: BlockPos) -> Block {
        if pos.is_in(&self.config.bounds) {
            self.generator.block_at(pos)
        } else {
            Block::Air
        }
    }

    /// The world's own block at `pos`: its persisted edit, else the generated terrain.
    fn world_block_at(&self, pos: BlockPos) -> Block {
        self.blocks().world_block_at(pos)
    }

    /// Every block of `chunk` in the instance's chunk geometry, X fastest, then Z, then Y.
    /// Positions outside the world (or the `i32` range) are air.
    pub fn chunk_blocks(&self, chunk: ChunkPos) -> Vec<Block> {
        let geometry = self.config.chunk;
        (0..geometry.volume())
            .map(|index| {
                geometry
                    .position(chunk, index)
                    .map_or(Block::Air, |pos| self.block_at(pos))
            })
            .collect()
    }

    /// The protected areas in force.
    pub fn protected_areas(&self) -> &[Protection] {
        &self.areas
    }

    /// The protected area containing `pos`, if any.
    pub fn protection_at(&self, pos: BlockPos) -> Option<AreaId> {
        self.areas
            .iter()
            .find(|area| pos.is_in(&area.bounds))
            .map(|area| area.id)
    }

    /// Every player present, in session order.
    pub fn players(&self) -> impl Iterator<Item = (SessionId, PlayerView)> + '_ {
        self.sim
            .players
            .iter()
            .map(|(&session, player)| (session, player.view()))
    }

    /// A player present, by session.
    pub fn player(&self, session: SessionId) -> Option<PlayerView> {
        self.sim.players.get(&session).map(Player::view)
    }

    /// Number of players present.
    pub fn player_count(&self) -> usize {
        self.sim.players.len()
    }

    pub(crate) fn has_account(&self, account: AccountId) -> bool {
        self.sim
            .players
            .values()
            .any(|player| player.account == account)
    }

    /// The placed cornerstones, by their plots' columns.
    pub fn cornerstones(&self) -> impl Iterator<Item = CornerstoneView> + '_ {
        self.plots.placed().map(PlacedCornerstone::view)
    }

    /// The cornerstone of `owner`, if placed here.
    pub fn cornerstone(&self, owner: AccountId) -> Option<CornerstoneView> {
        self.cornerstones().find(|view| view.owner == owner)
    }

    /// The plots, by their lots' columns.
    pub fn plots(&self) -> impl Iterator<Item = PlotView> + '_ {
        self.plots.iter().map(|plot| PlotView {
            id: plot.id,
            spec: plot.spec,
            state: plot.state(),
            owner: plot.cornerstone.as_deref().map(PlacedCornerstone::owner),
            damageable: plot
                .cornerstone
                .as_deref()
                .is_some_and(PlacedCornerstone::damageable),
        })
    }

    /// Every placed object, by id.
    pub fn objects(&self) -> impl Iterator<Item = &ObjectView> + '_ {
        self.objects.values()
    }

    /// The placed object with this id.
    pub fn object(&self, id: ObjectId) -> Option<&ObjectView> {
        self.objects.get(&id)
    }

    /// The placed object standing on `pos`.
    pub fn object_at(&self, pos: BlockPos) -> Option<&ObjectView> {
        self.object_cells
            .get(&pos)
            .and_then(|id| self.objects.get(id))
    }

    /// The record of the object on `pos` that the client draws from its cell
    /// ([`crate::objects::ObjectCatalog::record`]).
    fn record_at(&self, pos: BlockPos) -> Option<&Arc<[u8]>> {
        self.content.objects.record(&self.object_at(pos)?.path)
    }

    /// Number of placed objects.
    pub fn object_count(&self) -> usize {
        self.objects.len()
    }

    /// The spawned mobs as they were born, in spawn order; a dead one counts until it goes
    /// (tuning.yaml's `combat.remove_after_death_ms`).
    pub fn mobs(&self) -> impl Iterator<Item = &MobView> + '_ {
        self.sim.ents.brain.values().map(|mind| &mind.view)
    }

    /// The spawned mob `entity`, as it was born.
    pub fn mob(&self, entity: EntityId) -> Option<&MobView> {
        self.sim.ents.brain.get(&entity).map(|mind| &mind.view)
    }

    /// The prefab of the spawned entity `entity` (a mob, a delve's NPC, an ability's entity), as
    /// [`libretrv_content::tables::prefab_key`] names it; `None` for none spawned.
    #[must_use]
    pub fn spawned_prefab(&self, entity: EntityId) -> Option<&str> {
        let spawned = self.sim.ents.spawned.get(&entity)?;
        (!spawned.prefab.is_empty()).then_some(spawned.prefab.as_str())
    }

    /// Number of spawned mobs, a dead one counting until it goes.
    pub fn mob_count(&self) -> usize {
        self.sim.ents.brain.len()
    }

    /// Number of its open ground's residents awake ([`crate::spawner`]).
    pub fn awake_count(&self) -> usize {
        self.spawner.awake.len()
    }

    /// Number of its map columns whose residents were laid ([`crate::spawner`]).
    pub fn laid_columns(&self) -> usize {
        self.spawner.columns.len()
    }

    /// How many times it ticked, and the time those ticks took on the clock.
    pub fn tick_time(&self) -> (u64, Duration) {
        self.ticks
    }

    /// The damage the block at `pos` has taken from the block tool and still bears (0 when it is
    /// not worn; [`crate::wear`]).
    pub fn block_wear(&self, pos: BlockPos) -> u32 {
        self.sim.wear.damage(pos)
    }

    /// Number of positions with a persisted world edit (saved or not).
    pub fn edit_count(&self) -> usize {
        self.edits.len()
    }

    /// Every persisted world edit (saved or not), in position order, with the block visible there
    /// now (a cornerstone's own edit wins inside its volume).
    pub fn edits(&self) -> Vec<BlockChange> {
        self.edits
            .positions()
            .into_iter()
            .map(|pos| BlockChange {
                pos,
                block: self.block_at(pos),
            })
            .collect()
    }

    /// Whether the block visible at `pos` is the generated terrain's: no world edit holds it and
    /// no cornerstone shows it.
    pub fn is_generated(&self, pos: BlockPos) -> bool {
        self.blocks().is_generated(pos)
    }

    /// The world's terrain as map columns, when it is made of them ([`ColumnTerrain`]: the hub
    /// with a world entry's columns).
    pub fn column_terrain(&self) -> Option<&ColumnTerrain> {
        self.generator.columns()
    }

    /// The cell the client is shown at `pos`.
    pub fn cell_at(&self, pos: BlockPos, open: bool) -> Option<Cell> {
        self.blocks().cell_at(pos, open)
    }

    /// The world's blocks as its players are shown them, in the variant its protection switch puts
    /// in force ([`Instance::cell_at`]): what a body moving here collides with ([`crate::motion`]).
    pub fn blocks(&self) -> Blocks<'_> {
        Blocks::new(
            &self.config.bounds,
            &*self.generator,
            (&self.edits, &self.plots, &self.transient, &self.flow.layer),
            &self.anchors,
            (&self.content.blocks, self.content.data.liquids()),
            self.is_open(),
        )
    }

    /// The blocks its map columns are made of ([`crate::motion::MadeBlocks`]); `None` for a world of
    /// other terrain.
    pub fn made_blocks(&self) -> Option<crate::motion::MadeBlocks> {
        let columns = self.generator.columns()?;
        Some(crate::motion::MadeBlocks(columns.clone()))
    }

    /// Returns the map column at `origin` (a multiple of 16 on both axes) as the client is sent it
    /// now ([`ColumnTerrain::encode_column`]). The world's edits, cornerstones and server changes
    /// are baked in ([`Instance::cell_at`], [`Instance::body_at`]), and a plot's id is set to its
    /// owner.
    pub fn column(
        &self,
        origin: [i32; 2],
        open: bool,
    ) -> Option<Result<EncodedColumn, WorldError>> {
        self.encode_column(origin, open, &self.baked_cells(origin, true))
    }

    /// The map column at `origin` as the entry's map data sends it: [`Instance::column`] without
    /// the world's edits, which follow at the join.
    pub fn entry_column(
        &self,
        origin: [i32; 2],
        open: bool,
    ) -> Option<Result<EncodedColumn, WorldError>> {
        self.encode_column(origin, open, &self.baked_cells(origin, false))
    }

    fn encode_column(
        &self,
        origin: [i32; 2],
        open: bool,
        baked: &[(u32, Cell)],
    ) -> Option<Result<EncodedColumn, WorldError>> {
        let terrain = self.generator.columns()?;
        let lot = self.plots.at(BlockPos::new(origin[0], 0, origin[1]));
        // The block entities of its baked cells: a cornerstone's planted cells (crate::garden),
        // a placed fishing pool (crate::fishing).
        let blocks = &self.content.blocks;
        let mut bodies: Vec<crate::columns::CellBody> = (baked.iter())
            .filter(|(_, cell)| blocks.bodied(cell.kind))
            .filter_map(|&(index, _)| Some((index, self.body_at(pos_in_column(origin, index))?)))
            .collect();
        // The decorations', over the ground's own records (crate::objects).
        for &pos in self.anchors.keys() {
            if let Some(index) = index_in_column(origin, pos)
                && let Some(record) = self.record_at(pos)
            {
                bodies.retain(|&(at, _)| at != index);
                bodies.push((index, Arc::clone(record)));
            }
        }
        // The bodies the server set, over the ground's own records (crate::minigame).
        for (index, body) in self.set_bodies.in_column(origin) {
            bodies.retain(|&(at, _)| at != index);
            bodies.push((index, Arc::clone(body)));
        }
        // A cave's restores to come (crate::geode::clouds, crate::converters).
        let scheduled = self.scheduled_in(origin);
        let beside = self.edits_beside(origin);
        let encoded =
            terrain.encode_column_with(origin, open, baked, (&bodies, &scheduled), &beside);
        Some(encoded.map(|mut column| {
            if let Some(plot) = lot {
                (column.owner, column.apply_owner) = (Some(plot.id.0), true);
            }
            column
        }))
    }

    /// The cells the players built in the columns beside the one at `origin`, which its light
    /// takes in: each column's place about it and its cells ([`Instance::baked_cells`]).
    fn edits_beside(&self, origin: [i32; 2]) -> Vec<(usize, Vec<(u32, Cell)>)> {
        let near = (0..9).filter(|&i| i != 4).filter_map(|i| {
            // Below 9.
            let [x, z] = [i as i32 % 3 - 1, i as i32 / 3 - 1];
            let at = [origin[0] + x * COLUMN_EDGE, origin[1] + z * COLUMN_EDGE];
            let built = (self.plots.at(BlockPos::new(at[0], 0, at[1])))
                .is_some_and(|plot| plot.cornerstone.is_some())
                || !self.edits.positions_in_column(at).is_empty();
            built.then(|| (i, self.baked_cells(at, true)))
        });
        near.collect()
    }

    /// The cells of the positions inside the column at `origin` that the world's edits hold, when
    /// `edits`, a cornerstone shows or the server changed, by column index ([`index_in_column`]),
    /// in index order.
    fn baked_cells(&self, origin: [i32; 2], edits: bool) -> Vec<(u32, Cell)> {
        let blocks = &self.content.blocks;
        // A lot is one column (crate::cornerstone); its cornerstone's cells come in index order.
        let cornerstone = self
            .plots
            .at(BlockPos::new(origin[0], 0, origin[1]))
            .and_then(|plot| plot.cornerstone.as_deref());
        let shown = cornerstone
            .into_iter()
            .flat_map(PlacedCornerstone::shown_cells)
            .filter_map(|(pos, shown)| Some((index_in_column(origin, pos)?, shown.cell(blocks)?)));
        let mut cells: Vec<(u32, Cell)> = shown.collect();
        let edited = if edits {
            self.edits.positions_in_column(origin)
        } else {
            Vec::new()
        };
        // An edit under a cell the cornerstone shows is not seen.
        let unseen = |index: &u32| cells.binary_search_by_key(index, |&(at, _)| at).is_err();
        let mut edited: Vec<(u32, Cell)> = edited
            .into_iter()
            .filter_map(|pos| {
                let index = index_in_column(origin, pos).filter(unseen)?;
                let cell = block_cell(blocks, self.block_at(pos))?;
                let word = self.edits.word(pos);
                Some((index, word.map_or(cell, |data| Cell { data, ..cell })))
            })
            .collect();
        // A cell the server changed, where no edit holds it either (crate::traps).
        let changed = self.transient.in_column(origin).filter(|(index, _)| {
            unseen(index) && self.edits.get(pos_in_column(origin, *index)).is_none()
        });
        edited.extend(changed);
        if !edited.is_empty() {
            cells.extend(edited);
            cells.sort_unstable_by_key(|&(index, _)| index);
        }
        // The cells placed objects hold, over any of them (crate::objects).
        let shown = self.blocks();
        for &pos in self.anchors.keys() {
            let Some(index) = index_in_column(origin, pos) else {
                continue;
            };
            let Some(cell) = shown.base_cell(pos, self.is_open()) else {
                continue;
            };
            match cells.binary_search_by_key(&index, |&(at, _)| at) {
                Ok(at) => cells[at].1 = cell,
                Err(at) => cells.insert(at, (index, cell)),
            }
        }
        // The flowed cells shown over any of them (crate::flow).
        for (index, _) in self.flow.layer.in_column(origin) {
            let Some(entry) = shown.flowed_at(pos_in_column(origin, index)) else {
                continue;
            };
            match cells.binary_search_by_key(&index, |&(at, _)| at) {
                Ok(at) => cells[at].1 = entry.cell,
                Err(at) => cells.insert(at, (index, entry.cell)),
            }
        }
        cells
    }

    /// The cells the world shows in the column at `origin` without its cornerstone, in the
    /// protected variant, by column index: its edits' over the terrain's column, else over its
    /// blocks' cells ([`Instance::cell_at`]).
    fn world_cells(&self, origin: [i32; 2]) -> Vec<Option<Cell>> {
        let terrain = self.generator.columns();
        let column = terrain.and_then(|terrain| terrain.column_data(origin)?.ok());
        let blocks = &self.content.blocks;
        // A column's indices are under 65,536.
        (0..COLUMN_CELLS as u32)
            .map(|index| {
                let pos = pos_in_column(origin, index);
                match (self.edits.get(pos), &column) {
                    (None, Some(column)) => {
                        // Column-local: each is from 0 to 255.
                        let [x, z] = [pos.x - origin[0], pos.z - origin[1]].map(|v| v as usize);
                        column.cell(x, pos.y as usize, z)
                    }
                    (edit, _) => {
                        block_cell(blocks, edit.unwrap_or_else(|| self.generated_block_at(pos)))
                    }
                }
            })
            .collect()
    }

    /// Whether the player of `session` holds the map column of `cell` ([`crate::stream`]). With
    /// map streaming, it holds a column its entry or streaming sent it that has not left its
    /// circle since. It always does where the world streams no columns, and for a player that
    /// receives none ([`crate::PlayerSeed::columns`]). Placed objects reach the players that hold
    /// their column.
    pub fn has_column(&self, session: SessionId, cell: BlockPos) -> bool {
        !self.keeps_views() || self.views.holds(session, column_origin(cell.x, cell.z))
    }

    /// Whether the world keeps which columns its players hold: its terrain is made of map columns
    /// and its settings say so ([`InstanceConfig::column_views`]).
    fn keeps_views(&self) -> bool {
        self.config.column_views && self.generator.columns().is_some()
    }

    /// Returns the column of the plot `lot` when a cornerstone is placed on it
    /// ([`Instance::wake_lot`]).
    pub(crate) fn lot_column(&self, lot: EntityId) -> Option<[i32; 2]> {
        let plot = self.plots.get(lot)?;
        plot.cornerstone.as_ref().map(|_| plot.spec.origin)
    }

    /// Returns the blocks stored by the cornerstone placed on the plot `lot`, with their positions.
    pub(crate) fn lot_stored(&self, lot: EntityId) -> Vec<(BlockPos, Block)> {
        let cornerstone = self
            .plots
            .get(lot)
            .and_then(|plot| plot.cornerstone.as_ref());
        cornerstone.map_or_else(Vec::new, |cornerstone| cornerstone.stored().collect())
    }

    /// Tells every player present but `except` that the world's cells at `changes` changed, and
    /// wakes the liquid flow there ([`Instance::wake_changes`]): the one way a change of the
    /// world's cells goes out, but for the flow's own steps. Nothing for no changes.
    pub(crate) fn tell_changes(
        &mut self,
        changes: Vec<BlockChange>,
        except: Option<SessionId>,
    ) -> Vec<Outgoing> {
        self.tell_replaced(changes, &[], except)
    }

    /// [`Instance::tell_changes`], `were` the blocks the cells showed before, one for each change,
    /// which a batch past the flow's `cells_most` reads ([`Instance::wake_changes`]).
    pub(crate) fn tell_replaced(
        &mut self,
        changes: Vec<BlockChange>,
        were: &[Block],
        except: Option<SessionId>,
    ) -> Vec<Outgoing> {
        if changes.is_empty() {
            return Vec::new();
        }
        let cells: Vec<BlockPos> = changes.iter().map(|change| change.pos).collect();
        self.wake_changes(&cells, were);
        self.club_light_changed(&cells);
        let event = WorldEvent::BlocksChanged(changes);
        match except {
            Some(session) => self.to_others(session, &event),
            None => self.to_all(&event),
        }
    }

    /// The plot whose lot holds `pos`, if one does ([`crate::flow`]'s lot rule).
    pub(crate) fn lot_at(&self, pos: BlockPos) -> Option<EntityId> {
        self.plots.at(pos).map(|plot| plot.id)
    }

    /// Whether the open variant of the map columns is in force: the protection switch is off.
    pub(crate) fn is_open(&self) -> bool {
        !self.world.protection
    }

    /// The origins of the entry's columns, which every player holds from its entry on.
    fn entry_origins(&self) -> Vec<[i32; 2]> {
        self.generator
            .columns()
            .and_then(ColumnTerrain::set)
            .map(|set| set.entry_origins().to_vec())
            .unwrap_or_default()
    }

    /// Returns the map column the player of `session` is in; `[0, 0]` for a player not here.
    fn column_of(&self, session: SessionId) -> [i32; 2] {
        self.sim
            .players
            .get(&session)
            .and_then(|player| player.position.block())
            .map_or([0, 0], |block| column_origin(block.x, block.z))
    }

    /// Number of edit cells waiting to be written.
    pub fn unsaved_cells(&self) -> usize {
        self.edits.dirty_cells()
    }

    pub(crate) fn rules(&self) -> Rules<'_> {
        Rules {
            bounds: &self.config.bounds,
            areas: &self.areas,
            plots: &self.plots,
            club: self.club_access(),
            ground: ground_of(&*self.generator).map(|ground| &**ground),
        }
    }

    fn within_radius(&self, a: Position, b: Position) -> bool {
        match self.config.interest_radius {
            None => true,
            Some(radius) => a.distance_squared(b) <= f64::from(radius) * f64::from(radius),
        }
    }

    pub(crate) fn to_all(&self, event: &WorldEvent) -> Vec<Outgoing> {
        self.sim.to_all(event)
    }

    fn to_others(&self, except: SessionId, event: &WorldEvent) -> Vec<Outgoing> {
        let others = self.sessions().filter(|&to| to != except);
        Outgoing::each(others, event).collect()
    }

    pub(crate) fn account_of(&self, session: SessionId) -> Result<AccountId, WorldError> {
        self.sim
            .players
            .get(&session)
            .map(|player| player.account)
            .ok_or(WorldError::UnknownSession(session))
    }

    pub(crate) fn player_state(&self, session: SessionId) -> Option<&Player> {
        self.sim.players.get(&session)
    }

    /// The player of `session`, to change.
    pub(crate) fn player_mut(&mut self, session: SessionId) -> Option<&mut Player> {
        self.sim.players.get_mut(&session)
    }

    /// The sessions of the players present, in session order.
    pub(crate) fn sessions(&self) -> impl Iterator<Item = SessionId> + '_ {
        self.sim.players.keys().copied()
    }

    /// The shared content tables.
    pub(crate) fn content(&self) -> &Arc<WorldContent> {
        &self.content
    }

    /// The registry's entity ids.
    pub(crate) fn ids(&self) -> &EntityIds {
        &self.sim.ids
    }

    pub(crate) fn loot_waiting(&self) -> impl Iterator<Item = &crate::loot::LootCube> {
        self.loot.waiting()
    }

    /// The loot cubes in flight and the notices due ([`crate::loot`]).
    pub(crate) fn loot_clock(&mut self) -> &mut LootClock {
        &mut self.loot
    }

    // switches

    /// Puts the PvP switch the store holds now in force, the sim's copy with it.
    pub(crate) fn set_pvp(&mut self, on: bool) {
        self.world.pvp = on;
        self.sim.pvp = on;
    }

    /// Puts the protection switch the store holds now in force; returns whether it changed.
    pub(crate) fn set_protection(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.world.protection, on) != on
    }

    // presence

    /// The checks [`Instance::join`] makes, without joining: when they pass, a join of this
    /// session and account succeeds as long as the instance does not change in between.
    pub(crate) fn check_admission(
        &self,
        session: SessionId,
        account: AccountId,
    ) -> Result<(), WorldError> {
        let world = self.world.id;
        if self.sim.players.contains_key(&session) {
            return Err(WorldError::SessionInUse { session, world });
        }
        if self.has_account(account) {
            return Err(WorldError::AccountOnline { account, world });
        }
        if self.sim.ids.exhausted() {
            return Err(WorldError::EntityIdsExhausted(world));
        }
        Ok(())
    }

    pub(crate) fn join(
        &mut self,
        session: SessionId,
        arrival: Arrival,
    ) -> Result<Vec<Outgoing>, WorldError> {
        self.check_admission(session, arrival.account)?;
        let world = self.world.id;
        let entity = match arrival.entity {
            // A host-chosen id: never 0 (the client ignores entity 0), never one a present player
            // holds, and the registry's own ids continue above it, so the two sources cannot
            // collide.
            Some(entity) => {
                if entity.0 < provisional::FIRST_ENTITY_ID
                    || self.sim.ents.session.contains_key(&entity)
                {
                    return Err(WorldError::EntityInUse { world, entity });
                }
                self.sim.ids.skip_past(entity);
                entity
            }
            None => self
                .sim
                .ids
                .try_next()
                .ok_or(WorldError::EntityIdsExhausted(world))?,
        };

        // Its effects stayed in the world it left (crate::effects).
        let arriving = Vitals::arriving(&arrival.health);
        let (stats, vitals) = crate::effects::without_effects(arrival.stats, arriving);
        let energy = Energy::full(EnergyStats::of(&stats));
        let own = self.arrival_now();
        let player = Player {
            entity,
            account: arrival.account,
            name: arrival.name,
            class: arrival.class,
            trial: arrival.trial,
            position: own.map_or_else(|| self.generator.spawn(), |(at, _)| at),
            arrival: own.map(|(_, back)| back),
            rotation: Rotation::default(),
            velocity: [0.0; 3],
            chosen_block: None,
            moved_at: None,
            regen_at: arrival.health.regen_at,
            regen_from: None,
            regen_untold: false,
            last_save: None,
            hit_window: None,
            columns: arrival.columns,
            death: arrival.death,
            died_at: None,
            last_fired: Vec::new(),
            progress: arrival.progress,
            subclasses: arrival.subclasses,
            subclass_changed: None,
            subclass_standing: None,
            inventory: arrival.inventory,
            stats,
            unbound: arrival.unbound,
            loading: arrival.loading,
            energy,
            cooldowns: Cooldowns::new(),
            prediction: Prediction::new(entity.0),
            interaction: Interaction::default(),
            ally: None,
            familiar: crate::allies::Familiar::default(),
            companion: None,
            worn: Vec::new(),
            bar: Vec::new(),
            held: crate::progression::Held::default(),
            boosts: BTreeMap::new(),
            calendar: Vec::new(),
            rested: None,
            bait: None,
            cast: None,
            angler_cooling: BTreeMap::new(),
            crafting: arrival.crafting,
            liquid: Liquid::default(),
            blocks: [libretrv_content::tables::NO_BLOCK; 2],
            touching: crate::traps::Touching::default(),
            wading: crate::liquids::Wading::default(),
            previewed: None,
            mode: 0,
            ride: crate::abilities::Ride::FOOT,
            riding: (Vec::new(), Vec::new()),
            form: (Vec::new(), Vec::new()),
            form_timer: None,
            landing: Vec::new(),
            footing: crate::void_rescue::Footing::default(),
            zone_worn: crate::zone_effects::Worn::default(),
            explorer: None,
        };
        let mut events = vec![Outgoing::new(
            session,
            WorldEvent::Joined {
                world,
                kind: self.world.kind,
                entity,
                position: player.position,
                rotation: player.rotation,
                class: player.class,
            },
        )];
        events.extend(
            self.sim
                .players
                .values()
                .map(|other| Outgoing::new(session, WorldEvent::PlayerSpawned(other.view()))),
        );
        // The effects the players present hold, to the newcomer alone (crate::effects::show).
        events.extend(self.shown_player_effects(session));
        // The placed objects follow the join (`Instance::show_objects`), once the host has sent
        // what a switch during the entry sends again (`crate::stream`).
        events.extend(self.to_all(&WorldEvent::PlayerSpawned(player.view())));
        // Only an interest radius asks who was near ([`Instance::move_player`]).
        let gated = self.config.interest_radius.is_some();
        let near: Vec<SessionId> = self
            .sim
            .players
            .iter()
            .filter(|(_, other)| gated && self.within_radius(player.position, other.position))
            .map(|(&other, _)| other)
            .collect();
        self.in_range
            .extend(near.into_iter().map(|other| pair(session, other)));
        info!(
            world = %world,
            session = %session,
            account = %player.account,
            entity = %entity,
            "player joined"
        );
        let at = player.position.to_array();
        self.sim.add_player(session, player, vitals);
        events.extend(self.sight_at_join(session));
        self.rejoin_vaults(session);
        events.extend(self.explore(session, at, true));
        if arrival.columns && self.keeps_views() {
            let entry = self.entry_origins();
            let sent = self.views.open(session, entity, &entry);
            // Its entry's columns went out in the variant then in force: a switch since (while the
            // player was entering) sends them again.
            if sent.is_some_and(|open| open != self.is_open()) {
                debug!(
                    world = %world,
                    session = %session,
                    "the protection switched while the player entered; its columns go again"
                );
                let here = self.column_of(session);
                self.views.queue_resend(session, here);
            }
        }
        Ok(events)
    }

    /// Removes a player and tells the others. `None` when the session is not here.
    pub(crate) fn remove_player(&mut self, session: SessionId) -> Option<(Player, Vec<Outgoing>)> {
        let mut player = self.sim.take_player(session)?;
        let tombstone = player
            .death
            .as_mut()
            .and_then(|death| death.tombstone.take());
        let mut events = self.tombstone_gone(session, tombstone);
        events.extend(self.sim.drop_effects_of(player.entity));
        self.in_range.retain(|&(a, b)| a != session && b != session);
        self.views.close(session);
        // Its bullets and ability entities go with it (crate::ability_entities).
        events.extend(self.sim.drop_ability_entities_of(player.entity));
        for gone in player.followers() {
            if let Some(gone) = self.sim.ally_gone(gone, self.last_tick) {
                events.extend(self.to_all(&gone));
            }
        }
        events.extend(self.to_all(&WorldEvent::PlayerDespawned {
            entity: player.entity,
        }));
        info!(
            world = %self.world.id,
            session = %session,
            account = %player.account,
            "player left"
        );
        Some((player, events))
    }

    /// The facing of `session`'s player, nothing else ([`crate::Registry::set_facing`]).
    pub(crate) fn set_facing(
        &mut self,
        session: SessionId,
        rotation: Rotation,
    ) -> Result<(), WorldError> {
        if !rotation.is_finite() {
            return Err(WorldError::InvalidPosition(self.world.id));
        }
        let player =
            (self.sim.players.get_mut(&session)).ok_or(WorldError::UnknownSession(session))?;
        player.rotation = rotation;
        Ok(())
    }

    /// [`Instance::step_player`], every other player told by an event of its own.
    pub(crate) fn move_player(
        &mut self,
        session: SessionId,
        position: Position,
        rotation: Rotation,
        velocity: [f32; 3],
        moved_at: Option<Instant>,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let (brought, everyone) =
            self.step_player(session, position, rotation, velocity, moved_at)?;
        let mover = self.sim.players.get(&session).filter(|_| everyone);
        let Some(entity) = mover.map(|mover| mover.entity) else {
            return Ok(brought);
        };
        let moved = WorldEvent::PlayerMoved {
            entity,
            position,
            rotation,
        };
        let mut events = self.to_others(session, &moved);
        events.extend(brought);
        Ok(events)
    }

    /// Moves the player of `session`: what that brought, and whether every other player is to be
    /// told of the move itself. They are without an interest radius, and in a crowd an event for
    /// each would cost more than the move; with one, those in range are told by events here.
    pub(crate) fn step_player(
        &mut self,
        session: SessionId,
        position: Position,
        rotation: Rotation,
        velocity: [f32; 3],
        moved_at: Option<Instant>,
    ) -> Result<(Vec<Outgoing>, bool), WorldError> {
        let world = self.world.id;
        // A fall out of a minigame's map kills, and one out of the world is put back, before the
        // bounds refuse it (crate::void_rescue).
        let at = moved_at.or(self.last_tick);
        if let Some(fell) = self.fall_out_of_map(session, position, at) {
            return Ok((fell, false));
        }
        if let Some(rescued) = self.rescue_from_void(session, position, at) {
            return Ok((rescued, false));
        }
        let valid = position.is_finite()
            && rotation.is_finite()
            && position.is_near(&self.config.bounds, self.config.movement_margin);
        let mover = self
            .sim
            .players
            .get_mut(&session)
            .ok_or(WorldError::UnknownSession(session))?;
        if !valid {
            return Err(WorldError::InvalidPosition(world));
        }
        mover.position = position;
        mover.rotation = rotation;
        mover.velocity = if velocity.iter().all(|v| v.is_finite()) {
            velocity
        } else {
            [0.0; 3]
        };
        mover.moved_at = moved_at;
        let entity = mover.entity;
        let moved = WorldEvent::PlayerMoved {
            entity,
            position,
            rotation,
        };
        let mut events = Vec::new();
        // Without a radius, in range of everyone from its join on.
        let everyone = self.config.interest_radius.is_none();
        if !everyone {
            self.move_in_range(session, position, &moved, &mut events);
        }
        events.extend(self.explore(session, position.to_array(), false));
        self.keep_footing(session);
        if let Some(now) = moved_at.or(self.last_tick) {
            events.extend(self.follow_liquid(session, now));
            events.extend(self.follow_blocks(session, now));
            events.extend(self.follow_touches(session, now));
            events.extend(self.follow_wading(session, now));
            events.extend(self.follow_zone(session, now));
            events.extend(self.fly(session, crate::abilities::Fly::Moved, now));
        }
        trace!(world = %self.world.id, session = %session, "player moved");
        Ok((events, everyone))
    }

    /// Adds to `events` what the move `moved` of `session`'s player to `position` tells where
    /// players see one another within an interest radius alone.
    fn move_in_range(
        &mut self,
        session: SessionId,
        position: Position,
        moved: &WorldEvent,
        events: &mut Vec<Outgoing>,
    ) {
        let others: Vec<(SessionId, WorldEvent, Position)> = self
            .sim
            .players
            .iter()
            .filter(|&(&other, _)| other != session)
            .map(|(&other, player)| {
                let catch_up = WorldEvent::PlayerMoved {
                    entity: player.entity,
                    position: player.position,
                    rotation: player.rotation,
                };
                (other, catch_up, player.position)
            })
            .collect();
        for (other, catch_up, other_position) in others {
            let key = pair(session, other);
            let was_near = self.in_range.contains(&key);
            let is_near = self.within_radius(position, other_position);
            if is_near || was_near {
                // The last update when leaving range shows where the mover went.
                events.push(Outgoing::new(other, moved.clone()));
            }
            if is_near && !was_near {
                // The mover saw nothing of this player while out of range.
                events.push(Outgoing::new(session, catch_up));
                self.in_range.insert(key);
            } else if !is_near && was_near {
                self.in_range.remove(&key);
            }
        }
    }

    /// The cells of an adventure world the player of `session` sees at `at`, in the world's fog
    /// ([`crate::explored`]). The regions that changed go to every player in it. At the
    /// player's `entry` it gets every region the world has seen instead.
    fn explore(&mut self, session: SessionId, at: [f32; 3], entry: bool) -> Vec<Outgoing> {
        let Some(ground) = self.adventure_ground() else {
            return Vec::new();
        };
        let adventure2 = matches!(ground.recipe().realm, crate::worlds::Realm::Adventure2(_));
        let seen = &mut self.explored;
        // An adventure2 world's own reach and first reveal.
        let changed = match (adventure2, entry) {
            (true, true) => seen.reveal_disc(at),
            (true, false) => seen.reveal_within(at, crate::explored::ADVENTURE2_REACH),
            (false, _) => seen.reveal(at),
        };
        let mut events = Vec::new();
        if entry {
            let regions = self.explored.regions();
            if !regions.is_empty() {
                events.push(Outgoing::new(session, WorldEvent::Explored { regions }));
            }
        }
        if !changed.is_empty() {
            let told = self.sessions().filter(|&to| !entry || to != session);
            let event = WorldEvent::Explored { regions: changed };
            events.extend(Outgoing::each(told, &event));
        }
        events
    }

    pub(crate) fn set_class(
        &mut self,
        session: SessionId,
        class: ClassId,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let player = self
            .sim
            .players
            .get_mut(&session)
            .ok_or(WorldError::UnknownSession(session))?;
        if player.class == class {
            return Ok(Vec::new());
        }
        player.class = class;
        let event = WorldEvent::ClassChanged {
            entity: player.entity,
            class,
        };
        debug!(world = %self.world.id, session = %session, class = %class, "class switched");
        Ok(self.to_others(session, &event))
    }

    // blocks

    /// `session`'s player changes the block at `pos` to `block`, a change of `cause`.
    pub(crate) fn edit(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        block: Block,
        cause: EditCause,
    ) -> Result<EditApplied, WorldError> {
        self.edit_worded(session, pos, block, None, cause)
    }

    /// [`Instance::edit`], the new block's cell carrying `word` as its data word where that is
    /// given (a block turned as it was placed, [`Instance::write_word`]).
    pub(crate) fn edit_worded(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        block: Block,
        word: Option<u32>,
        cause: EditCause,
    ) -> Result<EditApplied, WorldError> {
        let editor = self.account_of(session)?;
        let current = self.block_at(pos);
        let before = self.cell_at(pos, self.is_open());
        let reject = |reason| {
            WorldError::EditRejected(EditRejection {
                pos,
                reason,
                current,
            })
        };
        if let Block::Palette(id) = block
            && !self.content.blocks.contains(id)
        {
            return Err(reject(RejectReason::UnknownBlock(id)));
        }
        // A mimic placed becomes a copy of a neighbour (crate::building_blocks); its placer
        // learns of it from its placing's answer, as of any block it places.
        let copy = (cause == EditCause::Place).then(|| self.mimic_copy(pos, block));
        let (block, word) = copy
            .flatten()
            .map_or((block, word), |(copy, word)| (copy, Some(word)));
        let permit = guard::authorize_block(&self.rules(), editor, pos, cause).map_err(reject)?;
        if !block.is_air() && self.object_cells.contains_key(&pos) {
            return Err(reject(RejectReason::Occupied));
        }
        let target = permit.target();
        if current == block {
            return Ok(EditApplied {
                change: None,
                target,
                events: Vec::new(),
            });
        }
        // A garden plant's upkeep entity goes with its cell (crate::garden).
        let lot = (self.plots.at(pos)).and_then(|plot| plot.cornerstone.as_ref());
        let upkeep = lot.and_then(|lot| lot.upkeep_view(pos, &self.content.blocks));
        if !self.write_block(&permit, block) {
            // Unreachable: the permit was issued against the current state.
            warn!(world = %self.world.id, %pos, "authorised edit was not recorded");
            return Ok(EditApplied {
                change: None,
                target,
                events: Vec::new(),
            });
        }
        if word.is_some() {
            self.write_word(&permit, word);
        }
        let change = BlockChange { pos, block };
        debug!(world = %self.world.id, session = %session, %pos, %block, ?target, "block edited");
        let mut events = self.tell_changes(vec![change], Some(session));
        if let Some(upkeep) = upkeep {
            events.extend(self.upkeep_gone(&upkeep));
        }
        events.extend(self.club_plant_edited(pos, editor));
        // A falling trap taken away drops its bomb, in an adventure world alone (crate::traps).
        let drops = block.is_air() && self.kind() == WorldKind::Adventure;
        if let (true, Some(cell), Some(now)) = (drops, before, self.last_tick) {
            events.extend(self.drop_bomb(pos, cell, now));
        }
        Ok(EditApplied {
            change: Some(change),
            target,
            events,
        })
    }

    /// The block and data word a mimic `block` placed at `pos` becomes
    /// ([`crate::building_blocks::mimicked`]). It is the block of the neighbour's cell as it
    /// shows, a converter's or a flow's too, not the block under it. It is `None` for any other
    /// block, or a mimic with nothing to copy or whose copy no block makes.
    fn mimic_copy(&self, pos: BlockPos, block: Block) -> Option<(Block, u32)> {
        let own = block_cell(&self.content.blocks, block)?;
        if own.kind != crate::building_blocks::mimic_kind() {
            return None;
        }
        let open = self.is_open();
        let copy = crate::building_blocks::mimicked(pos, own, |at| self.cell_at(at, open))?;
        let value = copy.data & crate::worldgen::MATERIAL_BITS;
        Some((self.block_of(copy.kind, value)?, copy.data))
    }

    /// Whether `session`'s player may place a block at `pos` ([`Instance::edit`]'s rules, nothing
    /// changed).
    pub(crate) fn may_place(&self, session: SessionId, pos: BlockPos) -> bool {
        let Ok(editor) = self.account_of(session) else {
            return false;
        };
        let allowed = guard::authorize_block(&self.rules(), editor, pos, EditCause::Place);
        allowed.is_ok() && !self.object_cells.contains_key(&pos)
    }

    /// Writes `block` at the cell of `permit` as its target holds it: the world's edit or its lot's
    /// cornerstone's. Whether it was recorded.
    pub(crate) fn write_block(&mut self, permit: &BlockPermit, block: Block) -> bool {
        match permit.target() {
            EditTarget::World => self.edits.apply(permit, block),
            EditTarget::Cornerstone(owner) => (self.plots.of_mut(owner))
                .and_then(|plot| plot.cornerstone.as_mut())
                .is_some_and(|cornerstone| cornerstone.set(permit, block, &self.content.blocks)),
        }
    }

    /// Sets the data word of the solid block written at the cell of `permit` (cell words): the
    /// world edit's or its lot cornerstone's, or back to its material's with `None`. Returns
    /// whether a solid block was there to take it.
    pub(crate) fn write_word(&mut self, permit: &BlockPermit, word: Option<u32>) -> bool {
        let pos = permit.pos();
        match permit.target() {
            EditTarget::World => self.edits.set_word(pos, word),
            EditTarget::Cornerstone(owner) => (self.plots.of_mut(owner))
                .and_then(|plot| plot.cornerstone.as_mut())
                .is_some_and(|lot| lot.set_word(pos, word, &self.content.blocks)),
        }
    }

    /// Plants the seed `seed`, which places `block`, for `session`'s player at `pos` at `planted`
    /// (Unix ms).
    pub(crate) fn plant(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        block: Block,
        (seed, refusals): (&str, i64),
        planted: i64,
    ) -> Result<EditApplied, WorldError> {
        if self.keeps_club_garden() {
            return self.plant_in_club(session, pos, block, (seed, refusals), planted);
        }
        let owner = self.account_of(session)?;
        let permit = guard::authorize_block(&self.rules(), owner, pos, EditCause::Place);
        let own = permit.is_ok_and(|permit| permit.target() == EditTarget::Cornerstone(owner));
        let most = self.content.data.tuning().gardening.max_plants_per_lot;
        let lot = self
            .plots
            .at(pos)
            .and_then(|plot| plot.cornerstone.as_ref());
        let full = lot.is_some_and(|lot| lot.garden().count() >= most);
        if full || !garden::plantable(refusals, own) {
            return Err(self.object_rejection(pos, RejectReason::NotPlantable));
        }
        let applied = self.edit(session, pos, block, EditCause::Place)?;
        if let (Some(_), Some(cornerstone)) = (applied.change, self.cornerstone_mut(owner)) {
            cornerstone.plant(pos, seed, planted);
        }
        Ok(applied)
    }

    /// Returns the seed of the sprout at `pos` in the lot of `session`'s player, or in this club
    /// world's garden (crate::club_garden).
    pub(crate) fn own_sprout(&self, session: SessionId, pos: BlockPos) -> Option<String> {
        if self.keeps_club_garden() {
            return self.club_sprout(pos);
        }
        let entry = self.own_planted(session, pos)?;
        entry.grown.is_none().then(|| entry.seed.clone())
    }

    /// Returns the loot tag of the resource plant grown from a seed at `pos` in the lot of
    /// `session`'s player, which breaking it gives (`prefabs/blocks/plants` f5; crate::garden).
    pub(crate) fn own_grown(&self, session: SessionId, pos: BlockPos) -> Option<String> {
        if self.keeps_club_garden() {
            return self.club_grown_tag(pos);
        }
        let plant = self.own_planted(session, pos)?.grown.as_deref()?;
        let tag = &self.content.plants.plant(plant)?.tag;
        (!tag.is_empty()).then(|| tag.clone())
    }

    /// Returns the planted cell at `pos` in the lot of `session`'s player.
    fn own_planted(&self, session: SessionId, pos: BlockPos) -> Option<&GardenEntry> {
        let owner = self.account_of(session).ok()?;
        let cornerstone = self.plots.at(pos)?.cornerstone.as_ref()?;
        let entry = cornerstone.garden_at(pos)?;
        (cornerstone.owner() == owner).then_some(entry)
    }

    /// The gardens of its standing cornerstones grown to `now`, Unix ms (crate::garden). Each
    /// one's sprouted garden plants' upkeep entities are shown first
    /// ([`Instance::upkeep_shown`]). Then its changed cells go in one change to every player
    /// present. Its garden plants' changed bodies go in one to those that hold its column
    /// ([`Instance::plants_shown`]).
    pub(crate) fn tend_gardens(&mut self, now: i64) -> Vec<Outgoing> {
        let (content, ids) = (&self.content, &self.sim.ids);
        let tended: Vec<_> = (self.plots.placed_mut())
            .map(|cornerstone| cornerstone.tend(now, content, ids))
            .collect();
        let mut events = Vec::new();
        for changes in tended {
            for upkeep in &changes.spawns {
                events.extend(self.upkeep_shown(upkeep));
            }
            if !changes.cells.is_empty() {
                events.extend(self.tell_changes(changes.cells, None));
            }
            events.extend(self.plants_shown(changes.plants, WorldEvent::PlantsChanged));
        }
        events.extend(self.tend_club_garden(now));
        events
    }

    /// The event `shown` of `plants`, garden plants of one lot, for the players present that hold
    /// its column (crate::garden): one that does not is shown their state when the column comes.
    /// Nothing for no plants.
    fn plants_shown(
        &self,
        plants: Vec<(BlockPos, Option<u32>)>,
        shown: fn(Vec<(BlockPos, Option<u32>)>) -> WorldEvent,
    ) -> Vec<Outgoing> {
        match plants.first() {
            Some(&(cell, _)) => self.to_holders(cell, &shown(plants)),
            None => Vec::new(),
        }
    }

    /// Waters, for `session`'s player at `now` (Unix ms) with `source` (a can's item or a riding
    /// ability), the garden plants of its own lot that `reach` meets, by an amount for those whose
    /// upkeep interactive `allowed` names ([`PlacedCornerstone::water`]).
    pub(crate) fn water(
        &mut self,
        session: SessionId,
        source: &str,
        allowed: &[String],
        reach: &garden::Reach,
        now: i64,
    ) -> Vec<Outgoing> {
        if self.keeps_club_garden() {
            return self.club_water(session, source, allowed, reach, now);
        }
        let Ok(owner) = self.account_of(session) else {
            return Vec::new();
        };
        let content = &self.content;
        let lot = (self.plots.of_mut(owner)).and_then(|plot| plot.cornerstone.as_mut());
        let meets = |pos| reach.meets(pos);
        let watered = lot.map(|lot| lot.water(meets, source, allowed, now, content));
        self.plants_shown(watered.unwrap_or_default(), WorldEvent::PlantsWatered)
    }

    /// The upkeep interactives of the garden plants of `session`'s player's own lot whose cell and
    /// upkeep entity `meets` takes, each once ([`PlacedCornerstone::upkeeps`]).
    pub(crate) fn own_upkeeps(
        &self,
        session: SessionId,
        meets: impl Fn(BlockPos, EntityId) -> bool,
    ) -> BTreeSet<String> {
        if self.keeps_club_garden() {
            return self.club_upkeeps(meets);
        }
        let owner = self.account_of(session).ok();
        let lot = (self.plots.placed()).find(|lot| Some(lot.owner()) == owner);
        let blocks = &self.content.blocks;
        lot.map_or_else(BTreeSet::new, |lot| lot.upkeeps(meets, blocks))
    }

    /// Harvests, for `session`'s player at `now` (Unix ms), the ready garden plants of its own lot
    /// that `meets` takes, by cell and upkeep entity, for those whose upkeep interactive `allowed`
    /// names ([`PlacedCornerstone::harvest`]).
    pub(crate) fn harvest(
        &mut self,
        session: SessionId,
        meets: impl Fn(BlockPos, EntityId) -> bool,
        allowed: &[String],
        now: i64,
    ) -> (Vec<garden::Harvested>, Vec<Outgoing>) {
        if self.keeps_club_garden() {
            return self.club_harvest(session, meets, allowed, now);
        }
        let Ok(owner) = self.account_of(session) else {
            return (Vec::new(), Vec::new());
        };
        let content = &self.content;
        let lot = (self.plots.of_mut(owner)).and_then(|plot| plot.cornerstone.as_deref_mut());
        let harvest = |lot: &mut PlacedCornerstone| lot.harvest(meets, allowed, now, content);
        let harvested = lot.map_or_else(Vec::new, harvest);
        let plants = harvested.iter().map(|plant| (plant.pos, Some(plant.state)));
        let shown = (!harvested.is_empty()).then(|| WorldEvent::PlantsHarvested(plants.collect()));
        let events = shown.map_or_else(Vec::new, |shown| self.to_all(&shown));
        (harvested, events)
    }

    /// Uses `session`'s player's Insta-Grower `grower` at `now` (Unix ms) with its feet at `feet`
    /// (crate::garden). Each sprout of the kind it names in the player's own lot whose cell centre
    /// lies within its radius grows at once. It grows as a sweep would grow it. `None` when none
    /// grew.
    pub(crate) fn hasten(
        &mut self,
        session: SessionId,
        feet: [f32; 3],
        grower: &InstaGrower,
        now: i64,
    ) -> Option<Vec<Outgoing>> {
        if self.keeps_club_garden() {
            let hastened = self.club_hasten(feet, grower, now);
            return hastened.then(|| self.tend_gardens(now));
        }
        let owner = self.account_of(session).ok()?;
        let near = |pos: BlockPos| {
            let centre = [pos.x as f32 + 0.5, pos.y as f32 + 0.5, pos.z as f32 + 0.5];
            let gap = [0, 1, 2].map(|axis| centre[axis] - feet[axis]);
            gap.iter().map(|v| v * v).sum::<f32>().sqrt() <= grower.radius
        };
        let content = &self.content;
        let lot = self.plots.of_mut(owner)?.cornerstone.as_mut()?;
        let hastened = lot.hasten(near, grower.kind, now, content);
        (hastened > 0).then(|| self.tend_gardens(now))
    }

    /// A garden plant's upkeep entity `upkeep` (crate::garden) shown, as a placed object is
    /// ([`Instance::add_object`]), to every player present that holds its column; the world does
    /// not hold it as an object.
    fn upkeep_shown(&self, upkeep: &ObjectView) -> Vec<Outgoing> {
        let holders = self
            .sessions()
            .filter(|&to| self.has_column(to, upkeep.cell));
        Outgoing::each(holders, &WorldEvent::ObjectPlaced(upkeep.clone())).collect()
    }

    /// A garden plant's upkeep entity `upkeep` taken away, as a placed object is
    /// ([`Instance::take_object`]), for every player present.
    fn upkeep_gone(&self, upkeep: &ObjectView) -> Vec<Outgoing> {
        self.to_all(&WorldEvent::ObjectRemoved {
            id: upkeep.id,
            cell: upkeep.cell,
            entity: upkeep.entity,
        })
    }

    /// The state of the garden plant at `pos` the client is shown (crate::garden).
    pub fn plant_state(&self, pos: BlockPos) -> Option<u32> {
        let cornerstone = self.plots.at(pos)?.cornerstone.as_ref()?;
        cornerstone.shown(pos)?;
        Some(cornerstone.plant_at(pos)?.0.tending.as_ref()?.state)
    }

    /// Returns the planted cells of `owner`'s cornerstone, if it is placed here (crate::garden).
    pub fn garden_of(&self, owner: AccountId) -> Option<Vec<GardenEntry>> {
        let cornerstone = self.plots.placed().find(|placed| placed.owner() == owner)?;
        Some(cornerstone.garden().cloned().collect())
    }

    /// The block-entity body the cell at `pos` carries to the client, beside the cell
    /// [`Instance::cell_at`] gives. It is one the server set (a coin taken, crate::minigame). Or
    /// it is a cornerstone's planted cell's, as its seed places it or what it grew into carries it
    /// ([`crate::BlockCatalog::body`]). Or it is a garden plant's, naming its upkeep entity and
    /// holding its upkeep (`garden::plant_body`; crate::garden). Else it is the body of the block
    /// shown there, as its item places it (a fishing pool's, crate::fishing).
    pub fn body_at(&self, pos: BlockPos) -> Option<Arc<[u8]>> {
        if let Some(body) = self.set_bodies.get(pos) {
            return Some(Arc::clone(body));
        }
        if let Some(record) = self.record_at(pos) {
            return Some(Arc::clone(record));
        }
        if let Some(body) = self.club_plant_body(pos) {
            return Some(body);
        }
        let cornerstone = self
            .plots
            .at(pos)
            .and_then(|plot| plot.cornerstone.as_ref());
        let Some((cornerstone, entry)) =
            cornerstone.and_then(|lot| Some((lot, lot.garden_at(pos)?)))
        else {
            let id = self.block_at(pos).id()?;
            return self.content.blocks.body(id).cloned();
        };
        let id = cornerstone.shown(pos)?.block().id()?;
        let body = self.content.blocks.body(id)?;
        let plant = cornerstone.plant_at(pos);
        match (plant, &entry.grown, &entry.tending) {
            (Some((_, entity)), Some(grown), Some(tending)) => {
                garden::plant_body(body, entity, grown, tending)
            }
            _ => Some(Arc::clone(body)),
        }
    }

    /// Checks an admin stamp of `cells` (the last block of a position named twice wins): each
    /// block must be air or in the catalog and pass [`guard::authorize_stamp`]; a position that
    /// already shows its block is left alone. Nothing changes.
    pub(crate) fn check_stamp(&self, cells: &[BlockChange]) -> StampCheck {
        let wanted: BTreeMap<BlockPos, Block> =
            cells.iter().map(|cell| (cell.pos, cell.block)).collect();
        let rules = self.rules();
        let mut check = StampCheck::default();
        for (pos, block) in wanted {
            if !self.content.blocks.is_known(block) {
                check.refused += 1;
                continue;
            }
            match guard::authorize_stamp(&rules, pos) {
                Err(_) => check.refused += 1,
                Ok(_) if !block.is_air() && self.object_cells.contains_key(&pos) => {
                    check.refused += 1;
                }
                Ok(_) if self.world_block_at(pos) == block => check.unchanged += 1,
                Ok(permit) => {
                    let cell = StampedCell {
                        pos,
                        placed: block,
                        before: self.edits.get(pos),
                        word: self.edits.word(pos),
                    };
                    check.writes.push((permit, cell));
                }
            }
        }
        check
    }

    /// Carries a checked stamp out: the world's edits take its blocks (written by the next
    /// flush), and every player present learns of them. Returns what changed, for taking it back.
    pub(crate) fn apply_stamp(&mut self, check: StampCheck) -> (Vec<StampedCell>, Vec<Outgoing>) {
        let mut stamped = Vec::with_capacity(check.writes.len());
        for (permit, cell) in check.writes {
            if self.edits.apply(&permit, cell.placed) {
                stamped.push(cell);
            }
        }
        info!(
            world = %self.world.id,
            changed = stamped.len(),
            unchanged = check.unchanged,
            refused = check.refused,
            "blueprint stamped"
        );
        let changes: Vec<BlockChange> = stamped
            .iter()
            .map(|cell| BlockChange {
                pos: cell.pos,
                block: self.block_at(cell.pos),
            })
            .collect();
        let were: Vec<Block> = (stamped.iter())
            .map(|cell| {
                cell.before
                    .unwrap_or_else(|| self.generated_block_at(cell.pos))
            })
            .collect();
        let events = self.tell_replaced(changes, &were, None);
        (stamped, events)
    }

    /// Checks taking back the stamp that changed `cells`. A position that still holds what the
    /// stamp placed gets its earlier edit back (through [`guard::authorize_stamp`]). Or it loses
    /// its edit where the generated terrain showed before. Any other position was edited since
    /// and is kept. Nothing changes.
    pub(crate) fn check_unstamp(&self, cells: &[StampedCell]) -> UnstampCheck {
        let rules = self.rules();
        let mut check = UnstampCheck::default();
        let mut seen = BTreeSet::new();
        for cell in cells {
            if !seen.insert(cell.pos) || self.edits.get(cell.pos) != Some(cell.placed) {
                check.kept += 1;
                continue;
            }
            match cell.before {
                None => check.removals.push(cell.pos),
                Some(block) if self.content.blocks.is_known(block) => {
                    match guard::authorize_stamp(&rules, cell.pos) {
                        Ok(permit) => check.restores.push((permit, block, cell.word)),
                        Err(_) => check.refused += 1,
                    }
                }
                Some(_) => check.refused += 1,
            }
        }
        check
    }

    /// Carries a checked take-back out; every player present learns of the blocks that look
    /// different now. Returns how many were put back.
    pub(crate) fn apply_unstamp(&mut self, check: UnstampCheck) -> (usize, Vec<Outgoing>) {
        let mut changes = Vec::with_capacity(check.changes());
        let mut restored = 0;
        for pos in check.removals {
            let old = self.block_at(pos);
            if self.edits.remove(pos) {
                restored += 1;
                let block = self.block_at(pos);
                if block != old {
                    changes.push((BlockChange { pos, block }, old));
                }
            }
        }
        for (permit, block, word) in check.restores {
            let pos = permit.pos();
            let old = self.block_at(pos);
            if self.edits.apply(&permit, block) {
                self.edits.set_word(pos, word);
                restored += 1;
                if block != old {
                    changes.push((BlockChange { pos, block }, old));
                }
            }
        }
        info!(
            world = %self.world.id,
            restored,
            kept = check.kept,
            refused = check.refused,
            "blueprint stamp taken back"
        );
        changes.sort_unstable_by_key(|(change, _)| change.pos);
        let (changes, were): (Vec<BlockChange>, Vec<Block>) = changes.into_iter().unzip();
        let events = self.tell_replaced(changes, &were, None);
        (restored, events)
    }

    /// Discards every world edit (after the store did) and reverts the blocks for everyone.
    pub(crate) fn reset_edits(&mut self) -> Vec<Outgoing> {
        let positions = self.edits.positions();
        let before: Vec<Block> = positions.iter().map(|&pos| self.block_at(pos)).collect();
        self.edits.clear();
        let (changes, were): (Vec<BlockChange>, Vec<Block>) = positions
            .into_iter()
            .zip(before)
            .filter_map(|(pos, old)| {
                let block = self.block_at(pos);
                (block != old).then_some((BlockChange { pos, block }, old))
            })
            .unzip();
        info!(world = %self.world.id, reverted = changes.len(), "world edits reset");
        self.tell_replaced(changes, &were, None)
    }

    // placed objects

    /// Checks that `editor` (`None` for the server) may place `spec` (crate::objects). It needs a
    /// path, rotation and tilt that can be stored, and the guard's checks. The cell must take a
    /// block ([`Instance::replaceable`]) and hold no object (nor one of `taken`, the cells of a
    /// batch before it). There must be room for another object besides `taken`.
    pub(crate) fn check_object_site(
        &self,
        editor: Option<AccountId>,
        spec: &ObjectSpec,
        taken: &HashSet<BlockPos>,
    ) -> Result<EditTarget, RejectReason> {
        objects::check_object(&spec.path, spec.rotation, spec.tilt)?;
        let target = guard::authorize_object(&self.rules(), editor, spec.cell)?;
        if target != EditTarget::World && crate::chests::is_community_chest(&spec.path) {
            return Err(RejectReason::InvalidObject);
        }
        if self.object_cells.contains_key(&spec.cell)
            || taken.contains(&spec.cell)
            || !self.replaceable(spec.cell)
        {
            return Err(RejectReason::Occupied);
        }
        if self.objects.len() + taken.len() >= MAX_WORLD_OBJECTS {
            return Err(RejectReason::TooManyObjects);
        }
        Ok(target)
    }

    /// Checks that `editor` may remove the object at `pos`: there is one, it is the editor's own,
    /// and the guard lets the editor change the cell. Returns its id.
    pub(crate) fn check_object_removal(
        &self,
        editor: AccountId,
        pos: BlockPos,
    ) -> Result<ObjectId, RejectReason> {
        let object = self.object_at(pos).ok_or(RejectReason::NoObject)?;
        if object.owner != Some(editor) {
            return Err(RejectReason::NotOwner);
        }
        guard::authorize_object(&self.rules(), Some(editor), pos)?;
        Ok(object.id)
    }

    /// The refusal of an object operation or a placement at `pos`, with the block there.
    pub(crate) fn object_rejection(&self, pos: BlockPos, reason: RejectReason) -> WorldError {
        WorldError::EditRejected(EditRejection {
            pos,
            reason,
            current: self.block_at(pos),
        })
    }

    /// Shows a placed object (already stored) to every player present that holds its column
    /// ([`Instance::has_column`]), drawing its entity id now if any player does
    /// ([`ObjectView::entity`]).
    pub(crate) fn add_object(&mut self, mut object: ObjectView) -> (ObjectView, Vec<Outgoing>) {
        debug!(world = %self.world.id, object = %object.id, cell = %object.cell, "object placed");
        self.object_cells.insert(object.cell, object.id);
        let anchor = anchor_of(&self.content, &object);
        if let Some(cell) = anchor {
            self.anchors.insert(object.cell, cell);
        }
        let drawn = self.content.objects.record(&object.path).is_some();
        let shown: Vec<SessionId> = self
            .sessions()
            .filter(|&session| self.has_column(session, object.cell))
            .collect();
        if !shown.is_empty() && object.entity.is_none() && !drawn {
            object.entity = Some(self.sim.ids.next());
        }
        self.objects.insert(object.id, object.clone());
        let mut events = Vec::new();
        if anchor.is_some() {
            // The block of the change is the world's; the cell sent is the one shown.
            let change = BlockChange {
                pos: object.cell,
                block: self.block_at(object.cell),
            };
            let event = WorldEvent::BlocksChanged(vec![change]);
            events.extend(Outgoing::each(shown.iter().copied(), &event));
        }
        if !drawn {
            let event = WorldEvent::ObjectPlaced(object.clone());
            events.extend(Outgoing::each(shown, &event));
        }
        (object, events)
    }

    /// The record of the station at `pos` ([`crate::pads::Station`]) naming its object when `open`,
    /// else as its kit holds it, for every player present that holds its column and in the columns
    /// sent after.
    pub(crate) fn show_station(&mut self, pos: BlockPos, open: bool) -> Vec<Outgoing> {
        let Some(station) = self.pads().and_then(|pads| pads.station(pos)).cloned() else {
            return Vec::new();
        };
        let id = self.object_cells.get(&pos).copied();
        let record = match id.and_then(|id| self.objects.get_mut(&id)) {
            Some(object) if open => {
                let entity = *object.entity.get_or_insert_with(|| self.sim.ids.next());
                station.open_record(entity)
            }
            _ => None,
        };
        let record = record.unwrap_or(station.record);
        self.set_bodies.set(pos, record.into());
        let shown = (self.sessions()).filter(|&session| self.has_column(session, pos));
        let event = WorldEvent::PlantsChanged(vec![(pos, None)]);
        Outgoing::each(shown, &event).collect()
    }

    /// Sets `bits` in the cell the placed object on `pos` shows, for every player present that
    /// holds its column (the change's block is the world's, air, as [`Instance::add_object`]
    /// sends it): a Delve Gateway's used bit ([`crate::objects::ANCHOR_USED`]).
    pub(crate) fn mark_anchor(&mut self, pos: BlockPos, bits: u32) -> Vec<Outgoing> {
        let Some(cell) = self.anchors.get_mut(&pos) else {
            return Vec::new();
        };
        cell.data |= bits;
        let shown: Vec<SessionId> = (self.sessions())
            .filter(|&session| self.has_column(session, pos))
            .collect();
        let change = BlockChange {
            pos,
            block: Block::Air,
        };
        Outgoing::each(shown, &WorldEvent::BlocksChanged(vec![change])).collect()
    }

    /// Shows `cell` on `pos` in place of the world's block, as a placed object's cell is shown, or
    /// the world's block again for `None`. It goes to every player present that holds its column
    /// now. The change's block is the world's, air, as [`Instance::add_object`] sends it. For those
    /// who come later it goes in the column. The Shadow Colosseum's skull's cell
    /// ([`crate::invasions`]).
    pub(crate) fn set_anchor(&mut self, pos: BlockPos, cell: Option<Cell>) -> Vec<Outgoing> {
        let before = match cell {
            Some(cell) => self.anchors.insert(pos, cell),
            None => self.anchors.remove(&pos),
        };
        if before == cell {
            return Vec::new();
        }
        let shown: Vec<SessionId> = (self.sessions())
            .filter(|&session| self.has_column(session, pos))
            .collect();
        let change = BlockChange {
            pos,
            block: Block::Air,
        };
        Outgoing::each(shown, &WorldEvent::BlocksChanged(vec![change])).collect()
    }

    /// Gives the placed object `id` its cell back for [`Instance::object_at`], after another object
    /// was placed on or taken from that cell (crate::club_heroes: a hero stands on its point's
    /// cell).
    pub(crate) fn reclaim_cell(&mut self, id: ObjectId) {
        if let Some(object) = self.objects.get(&id) {
            self.object_cells.insert(object.cell, id);
        }
    }

    /// Returns the entity id the placed object `id` is shown with: the one drawn when a player was
    /// first shown it, otherwise drawn from the registry's ids now, and the same after that while
    /// the object exists. `None` when there is no such object here.
    pub(crate) fn object_entity(&mut self, id: ObjectId) -> Option<EntityId> {
        let ids = &self.sim.ids;
        let object = self.objects.get_mut(&id)?;
        Some(*object.entity.get_or_insert_with(|| ids.next()))
    }

    /// [`WorldEvent::ObjectPlaced`] for the player of `session` of each placed object `pick`
    /// takes, in id order, each with the entity id it is shown with: drawn now when it was never
    /// shown before ([`ObjectView::entity`]).
    fn show_objects_where(
        &mut self,
        session: SessionId,
        pick: impl Fn(&ObjectView) -> bool,
    ) -> Vec<Outgoing> {
        let (ids, walkers) = (&self.sim.ids, &self.walkers);
        let catalog = &self.content.objects;
        self.objects
            .values_mut()
            .filter(|object| pick(object) && catalog.record(&object.path).is_none())
            .flat_map(|object| {
                object.entity.get_or_insert_with(|| ids.next());
                // A walking creature away from home is sent its position (crate::npcs).
                let placed = Outgoing::new(session, WorldEvent::ObjectPlaced(object.clone()));
                std::iter::once(placed).chain(walkers.shown(session, object))
            })
            .collect()
    }

    /// Places `spec`, checked, from `item` as a fixture of `owner`'s cornerstone
    /// ([`crate::cornerstone`]), shown as [`Instance::add_object`] shows an object. `None` when no
    /// cornerstone of `owner` holds its cell.
    pub(crate) fn add_fixture(
        &mut self,
        owner: AccountId,
        spec: ObjectSpec,
        item: Option<String>,
    ) -> Option<(ObjectView, Vec<Outgoing>)> {
        let entity = self.sim.ids.next();
        let cornerstone = self.plots.of_mut(owner)?.cornerstone.as_mut()?;
        let object = cornerstone.add_fixture(spec, item, entity)?;
        Some(self.add_object(object))
    }

    /// The item the fixture `id` was placed from, `Some` for a fixture here.
    pub(crate) fn fixture_item(&self, id: ObjectId) -> Option<Option<String>> {
        let owner = self.objects.get(&id).filter(|o| o.is_fixture())?.owner?;
        let mut placed = self.plots.placed();
        let cornerstone = placed.find(|cornerstone| cornerstone.owner() == owner)?;
        Some(cornerstone.fixture(id)?.item.clone())
    }

    /// Takes a placed object (removed from the store already, a fixture from its cornerstone now)
    /// away for everyone present, with the entity id it was shown with, if it was.
    pub(crate) fn take_object(&mut self, id: ObjectId) -> Option<(ObjectView, Vec<Outgoing>)> {
        let object = self.objects.remove(&id)?;
        if let Some(owner) = object.owner.filter(|_| object.is_fixture())
            && let Some(cornerstone) = self.cornerstone_mut(owner)
        {
            cornerstone.take_fixture(id);
        }
        self.object_cells.remove(&object.cell);
        let held = self.anchors.remove(&object.cell).is_some();
        let entity = object.entity;
        debug!(world = %self.world.id, object = %id, "object removed");
        let mut events = self.to_all(&WorldEvent::ObjectRemoved {
            id,
            cell: object.cell,
            entity,
        });
        // What its cell covered shows again: a removal alone gives back air.
        let block = self.block_at(object.cell);
        if held && !block.is_air() {
            let pos = object.cell;
            let change = WorldEvent::BlocksChanged(vec![BlockChange { pos, block }]);
            let holders = (self.sessions()).filter(|&session| self.has_column(session, pos));
            events.extend(Outgoing::each(holders, &change));
        }
        Some((object, events))
    }

    /// Takes every placed object away (after the store discarded them) for everyone present, but
    /// the cornerstones' fixtures.
    pub(crate) fn clear_objects(&mut self) -> Vec<Outgoing> {
        let world = self.objects.values().filter(|object| !object.is_fixture());
        let ids: Vec<ObjectId> = world.map(|object| object.id).collect();
        ids.into_iter()
            .filter_map(|id| self.take_object(id))
            .flat_map(|(_, events)| events)
            .collect()
    }

    /// [`WorldEvent::PlotShown`] for the player of `session` of each plot whose lot's origin
    /// `pick` takes.
    fn show_plots_where(
        &self,
        session: SessionId,
        pick: impl Fn([i32; 2]) -> bool,
    ) -> Vec<Outgoing> {
        self.plots()
            .filter(|plot| pick(plot.spec.origin))
            .map(|plot| Outgoing::new(session, WorldEvent::PlotShown(plot)))
            .collect()
    }

    /// [`WorldEvent::ObjectPlaced`] for the player of `session` of the upkeep entity of each garden
    /// plant (crate::garden) of the plots whose lot's origin `pick` takes.
    fn show_upkeep_where(
        &self,
        session: SessionId,
        pick: impl Fn([i32; 2]) -> bool,
    ) -> Vec<Outgoing> {
        let blocks = &self.content.blocks;
        let lots = self.plots.standing().filter(|plot| pick(plot.spec.origin));
        let standing = lots.filter_map(|plot| plot.cornerstone.as_ref());
        let upkeep = standing.flat_map(|cornerstone| cornerstone.upkeep_views(blocks));
        let upkeep = upkeep.chain(self.club_upkeep_views(&pick));
        let shown = |upkeep| Outgoing::new(session, WorldEvent::ObjectPlaced(upkeep));
        upkeep.map(shown).collect()
    }

    /// [`WorldEvent::ObjectPlaced`] for the player of `session` of the objects the harvest layers
    /// show in the map columns at `origins` (crate::adventure::harvest). They are each wild
    /// plant's interactive and each harvesting entity whose cell no edit changed. Each entity id
    /// is its cell's own ([`crate::adventure::harvest::wild_entity`]). A live one is the ability
    /// engine's ([`crate::live_plants`]).
    fn show_harvest_in(&self, session: SessionId, origins: &[[i32; 2]]) -> Vec<Outgoing> {
        let Some(ground) = self.adventure_ground() else {
            return Vec::new();
        };
        let objects = origins
            .iter()
            .flat_map(|&origin| ground.harvest_objects(origin));
        let standing = objects.filter(|object| {
            let [x, y, z] = object.cell;
            !object.live && self.edits.get(BlockPos::new(x, y, z)).is_none()
        });
        let shown = |object: crate::adventure::harvest::HarvestObject| {
            Outgoing::new(session, WorldEvent::ObjectPlaced(harvest_view(&object)))
        };
        standing.map(shown).collect()
    }

    /// Handles the player of `session` using the object `entity` that a harvest layer shows.
    pub(crate) fn harvest_wild(
        &mut self,
        session: SessionId,
        entity: EntityId,
    ) -> Option<(BlockPos, String, String, Vec<Outgoing>)> {
        use crate::adventure::harvest::{Form, wild_cell};
        let [x, y, z] = wild_cell(entity.0)?;
        let pos = BlockPos::new(x, y, z);
        let ground = self.adventure_ground()?;
        let grown = ground.harvest_in([x, z], [x, z]);
        let plant = grown.into_iter().find(|grown| grown.at == [x, y, z])?;
        let Form::Wild { tag, .. } = &plant.plant.form else {
            return None;
        };
        let feet = self.sim.players.get(&session)?.position;
        let (dx, dy, dz) = (
            feet.x - x as f32 - 0.5,
            feet.y - y as f32,
            feet.z - z as f32 - 0.5,
        );
        let near = dx * dx + dy * dy + dz * dz <= WILD_REACH * WILD_REACH;
        if !near || self.edits.get(pos).is_some() || Some(ground.cell(x, y, z)) != plant.cell() {
            return None;
        }
        let permit = guard::authorize_stamp(&self.rules(), pos).ok()?;
        if !self.edits.apply(&permit, Block::Air) {
            return None;
        }
        let change = BlockChange {
            pos,
            block: Block::Air,
        };
        let mut events = self.tell_changes(vec![change], None);
        events.extend(self.to_all(&WorldEvent::ObjectRemoved {
            id: cornerstone::fixture_id(entity),
            cell: pos,
            entity: Some(entity),
        }));
        Some((pos, tag.clone(), plant.plant.path.clone(), events))
    }

    /// Returns the loot tag of the generated plant at `pos` whose cell no edit changed, which
    /// breaking it gives (`prefabs/blocks/plants` f5). The plant is a resource plant or a prop of
    /// an adventure's harvest layer (crate::adventure::harvest). Or it is a plant of a delve's
    /// dressing or room ([`crate::delves::ground::DelveGround::plant_at`]).
    pub(crate) fn generated_plant_tag(&self, pos: BlockPos) -> Option<String> {
        if self.edits.get(pos).is_some() {
            return None;
        }
        let plant = match self.adventure_ground() {
            Some(ground) => ground.plant_at(pos.x, pos.y, pos.z),
            None => (self.generator.columns())
                .and_then(ColumnTerrain::set)
                .and_then(|set| set.beyond().delve())
                .and_then(|ground| ground.plant_at(pos.x, pos.y, pos.z)),
        }?;
        let tag = &self.content.plants.plant(&plant)?.tag;
        (!tag.is_empty()).then(|| tag.clone())
    }

    /// The plots and placed objects the player of `session` is shown when it enters, after its
    /// join ([`crate::Registry::show_objects`]): those in the columns it holds, the garden plants'
    /// upkeep entities among them.
    pub(crate) fn show_objects(&mut self, session: SessionId) -> Vec<Outgoing> {
        let held: HashSet<ObjectId> = self
            .objects
            .values()
            .filter(|object| self.has_column(session, object.cell))
            .map(|object| object.id)
            .collect();
        let holds = |[x, z]: [i32; 2]| self.has_column(session, BlockPos::new(x, 0, z));
        let mut events = self.show_plots_where(session, holds);
        events.extend(self.show_upkeep_where(session, holds));
        let columns = if self.keeps_views() {
            self.views.held(session)
        } else {
            Vec::new()
        };
        events.extend(self.show_harvest_in(session, &columns));
        events.extend(self.show_objects_where(session, |object| held.contains(&object.id)));
        // The entry's creatures away from home, whose spawns the entry gave (crate::npcs).
        events.extend(self.walkers.shown_entry(session));
        events
    }

    // map columns (crate::stream)

    /// Records that `entity`'s player was sent the entry's columns in the variant in force
    /// ([`crate::Registry::entry_columns`]), for its join. Returns that variant (whether open);
    /// `None` where the world keeps no column views.
    pub(crate) fn entry_columns(&mut self, entity: EntityId) -> Option<bool> {
        if !self.keeps_views() {
            return None;
        }
        let open = self.is_open();
        if !self.sim.ents.session.contains_key(&entity) {
            self.views.record(entity, open);
        }
        self.settle_loaded(&self.entry_origins());
        Some(open)
    }

    /// Queues every column each player holds to go to it again (a protection switch changed what
    /// is in force), the nearest first. Returns the players queued, in session order: those with
    /// a view.
    pub(crate) fn queue_resends(&mut self) -> Vec<SessionId> {
        if !self.keeps_views() {
            return Vec::new();
        }
        let sessions: Vec<SessionId> = self
            .sim
            .players
            .keys()
            .copied()
            .filter(|&session| self.views.has_view(session))
            .collect();
        for &session in &sessions {
            let here = self.column_of(session);
            self.views.queue_resend(session, here);
        }
        sessions
    }

    /// The client of `entity`'s player reported the draw distance `draw`, in blocks
    /// ([`crate::Registry::set_draw_distance`]): its view takes it, or its join where it has not
    /// joined yet.
    pub(crate) fn set_draw_distance(&mut self, entity: EntityId, draw: u32) {
        if !self.keeps_views() {
            return;
        }
        let joined = self.sim.ents.session.get(&entity).copied();
        if !joined.is_some_and(|session| self.views.set_draw(session, draw)) {
            self.views.record_draw(entity, draw);
        }
    }

    /// The draw distance the client of `session`'s player last reported
    /// ([`crate::Registry::draw_distance`]).
    pub(crate) fn draw_distance(&self, session: SessionId) -> Option<u32> {
        self.views.draw(session)
    }

    /// The player of `session` lacks the map column at `origin` ([`crate::Registry::column_requested`]):
    /// whether it was queued to go again.
    pub(crate) fn column_requested(&mut self, session: SessionId, origin: [i32; 2]) -> bool {
        self.keeps_views() && self.views.request(session, origin)
    }

    /// The next columns the player of `session` is sent again after a protection switch, at most
    /// `budget` ([`crate::Registry::resend_due`]): [`WorldEvent::ColumnsDue`], then the placed
    /// objects in them.
    pub(crate) fn resend_due(&mut self, session: SessionId, budget: usize) -> Vec<Outgoing> {
        let origins = self.views.resend_due(session, budget);
        self.columns_shown(session, origins)
    }

    /// What map streaming sends the player of `session` now, at most `budget` columns
    /// ([`crate::Registry::columns_due`]): [`WorldEvent::ColumnsDue`] and the placed objects in
    /// them, after the columns its client may have dropped were forgotten ([`crate::stream`]).
    pub(crate) fn columns_due(&mut self, session: SessionId, budget: usize) -> Vec<Outgoing> {
        if !self.keeps_views() || !self.views.streams() {
            return Vec::new();
        }
        let player = self.sim.players.get(&session);
        let Some((block, heading)) = player.and_then(|player| {
            let heading = Heading::new(player.rotation.yaw, player.velocity);
            Some((player.position.block()?, heading))
        }) else {
            return Vec::new();
        };
        // With a ground pool, only the columns made already go; the pool makes the others.
        let terrain = self.generator.columns();
        let mut missing = Vec::new();
        let due = self.views.columns_due_ready(
            session,
            [block.x, block.z],
            heading,
            &self.config.bounds,
            budget,
            &mut |origin| terrain.is_none_or(|terrain| terrain.is_ready(origin)),
            &mut missing,
        );
        if let Some(terrain) = terrain {
            terrain.warm(&missing);
        }
        self.columns_shown(session, due)
    }

    /// What a teleport of the player of `session` to `to` sends it at once, at most `budget`
    /// columns ([`crate::Registry::teleport_burst`]): [`WorldEvent::ColumnsDue`] and the placed
    /// objects in them, and whether the ground pool is making more of them.
    pub(crate) fn teleport_burst(
        &mut self,
        session: SessionId,
        to: Position,
        budget: usize,
    ) -> (Vec<Outgoing>, bool) {
        if !self.keeps_views() || !self.views.streams() {
            return (Vec::new(), false);
        }
        let Some(block) = to.block() else {
            return (Vec::new(), false);
        };
        // It stands once there: only its look counts.
        let player = self.sim.players.get(&session);
        let heading = player.map(|player| Heading::looking(player.rotation.yaw));
        let heading = heading.unwrap_or_default();
        let terrain = self.generator.columns();
        let mut missing = Vec::new();
        let due = self.views.teleport_burst(
            session,
            [block.x, block.z],
            heading,
            &self.config.bounds,
            budget,
            &mut |origin| terrain.is_none_or(|terrain| terrain.is_ready(origin)),
            &mut missing,
        );
        if let Some(terrain) = terrain {
            terrain.warm(&missing);
        }
        (self.columns_shown(session, due), !missing.is_empty())
    }

    /// Whether map streaming may still have columns due to the player of `session`
    /// ([`crate::Registry::stream_waits`]).
    pub(crate) fn stream_waits(&self, session: SessionId) -> bool {
        self.keeps_views() && self.views.waits(session)
    }

    /// [`WorldEvent::ColumnsDue`] of `origins` for the player of `session`, in the variant in
    /// force, then the plots, placed objects, dungeon portals ([`Instance::portal_shown`]) and
    /// rewards in them; nothing for no origins.
    fn columns_shown(&mut self, session: SessionId, origins: Vec<[i32; 2]>) -> Vec<Outgoing> {
        if origins.is_empty() {
            return Vec::new();
        }
        self.settle_loaded(&origins);
        let due: HashSet<[i32; 2]> = origins.iter().copied().collect();
        let mut events = vec![Outgoing::new(
            session,
            WorldEvent::ColumnsDue {
                origins,
                open: self.is_open(),
            },
        )];
        events.extend(self.show_plots_where(session, |origin| due.contains(&origin)));
        events.extend(self.show_upkeep_where(session, |origin| due.contains(&origin)));
        let due_origins: Vec<[i32; 2]> = due.iter().copied().collect();
        events.extend(self.show_harvest_in(session, &due_origins));
        events.extend(self.show_objects_where(session, |object| {
            due.contains(&column_origin(object.cell.x, object.cell.z))
        }));
        let props = self.props_by_run().into_iter();
        let portals = props.filter(|(_, prop)| prop.prop.goes_with_column());
        let in_due = |id: &EntityId| {
            let place = self.sim.ents.place.get(id);
            let at = place.map(|place| place.at.map(|v| v.floor() as i32));
            at.is_some_and(|[x, _, z]| due.contains(&column_origin(x, z)))
        };
        let shown = portals.filter(|(id, _)| in_due(id));
        let shown = shown.filter_map(|(id, _)| self.prop_shown(id));
        events.extend(shown.map(|event| Outgoing::new(session, event)));
        let quests = self.kills_in(|origin| due.contains(&origin)).into_iter();
        events.extend(quests.map(|event| Outgoing::new(session, event)));
        events
    }

    pub(crate) fn add_area(&mut self, area: Protection) {
        self.areas.push(area);
    }

    pub(crate) fn remove_area(&mut self, id: AreaId) -> bool {
        let before = self.areas.len();
        self.areas.retain(|area| area.id != id);
        self.areas.len() != before
    }

    /// Writes the unsaved block edits and the residents killed since the last write. Returns
    /// the cells written.
    pub(crate) fn flush(&mut self, store: &mut Store) -> Result<usize, WorldError> {
        let buried = self.write_dead(store).and(self.write_club_garden(store));
        let written = self
            .edits
            .flush(store, self.world.id, &self.content.blocks)?;
        buried.map(|()| written)
    }

    /// Writes the block edits once they are due, and the residents killed since the last
    /// write (rare: one at most each kill, at trvd's timer of about a second).
    pub(crate) fn flush_due(
        &mut self,
        store: &mut Store,
        now: Instant,
    ) -> Result<usize, WorldError> {
        let buried = self.write_dead(store).and(self.write_club_garden(store));
        let written = self.edits.flush_due(
            store,
            self.world.id,
            &self.content.blocks,
            &self.config.flush,
            now,
        )?;
        buried.map(|()| written)
    }

    /// Every resident of the open ground killed lives again ([`crate::spawner`]): a world reset.
    pub(crate) fn revive_residents(&mut self) {
        self.spawner.revive();
    }

    /// Records the residents killed since the last write ([`crate::spawner`]); on error they
    /// stay unsaved.
    fn write_dead(&mut self, store: &mut Store) -> Result<(), WorldError> {
        let count = self.spawner.unsaved().len();
        if count == 0 {
            return Ok(());
        }
        store
            .worlds()
            .bury_residents(self.world.id, self.spawner.unsaved())?;
        self.spawner.saved(count);
        debug!(world = %self.world.id, residents = count, "killed residents written");
        Ok(())
    }

    // spawned mobs (crate::mobs)

    /// Brings `count` mobs of `seed` into being beside the player of `session`, one per offset of
    /// tuning.yaml's `admin_spawn` ([`mob_place`], [`MobSeed::marked`]), shown to every player;
    /// refused, drawing no id, past the world's `world.max_mobs` (`Sim::mobs_held`).
    pub(crate) fn spawn_mobs(
        &mut self,
        session: SessionId,
        seed: &MobSeed,
        count: usize,
        now: Instant,
    ) -> Result<MobsSpawned, WorldError> {
        let (at, facing) = self
            .sim
            .players
            .get(&session)
            .map(|player| (player.position, player.rotation.yaw))
            .ok_or(WorldError::UnknownSession(session))?;
        let held = self.sim.mobs_held(false);
        let data = Arc::clone(&self.content.data);
        let spawn = &data.tuning().admin_spawn;
        let ahead = [facing.sin() * spawn.ahead, 0.0, facing.cos() * spawn.ahead];
        let offsets: &[_] = if seed.walks { &spawn.offsets } else { &[ahead] };
        let count = count.min(offsets.len());
        if held + count > data.tuning().world.max_mobs {
            return Err(WorldError::TooManyMobs {
                world: self.world.id,
                held,
            });
        }
        let mut born = Vec::with_capacity(count);
        for &offset in offsets.iter().take(count) {
            let (position, home, yaw) = mob_place(at, offset);
            let view = self.born(seed, position, home, yaw, now);
            if seed.marked {
                self.sim
                    .mark(view.position, crate::entities::Marked::Mob(view.entity));
            }
            born.push(view);
        }
        let told: Vec<SessionId> = self.sim.players.keys().copied().collect();
        let mut events: Vec<Outgoing> = (born.iter())
            .flat_map(|view| self.birth_told(view, now))
            .collect();
        events.extend(self.tell_world_health());
        debug!(world = %self.world.id, kind = %seed.kind, mobs = born.len(), "mobs spawned");
        Ok(MobsSpawned {
            world: self.world.id,
            mobs: born,
            told,
            events,
        })
    }
}

impl Sim {
    /// How many mobs it keeps of a Titan's summons (`summoned`), against tuning.yaml's
    /// `world.titan_summons`, or of the others, against its `max_mobs`.
    pub(crate) fn mobs_held(&self, summoned: bool) -> usize {
        let minds = self.ents.brain.values();
        minds.filter(|mind| mind.summoned == summoned).count()
    }

    /// Creates a mob of `seed` born at `position` on its home block `home`, facing `yaw`, kept but
    /// not yet shown.
    pub(crate) fn born(
        &mut self,
        blocks: &Blocks,
        seed: &MobSeed,
        position: [f32; 3],
        mut home: [i32; 3],
        yaw: f32,
        now: Instant,
    ) -> MobView {
        let content = Arc::clone(&self.content);
        // Its boss modifications, the same at its home for its kind at every waking.
        let [x, y, z] = home.map(|v| u64::from(v.cast_unsigned()));
        let kind = (seed.kind.bytes()).fold(0u64, |h, b| h.wrapping_mul(31) ^ u64::from(b));
        let key = crate::worldgen::mix(x ^ (y << 21) ^ (z << 42)) ^ kind;
        let mods = content.data.mob_tiers().mods();
        let layers = content.data.spawn_layers();
        let level = seed.level.and_then(|level| u8::try_from(level).ok());
        let count = level.map_or(0, |level| layers.affix_count(level));
        let drawn = crate::mobs::affixes::draw(mods, &content.prefabs, seed, count, key);
        let tier = (content.data.mob_tiers())
            .level(crate::worlds::ZoneLevel::clamped(level.unwrap_or(0).into()));
        let modded = (!drawn.is_empty()).then(|| {
            let modded = drawn
                .iter()
                .fold(seed.clone(), |seed, (_, row)| seed.modded(row, tier));
            modded.drawn(layers.affix_scale())
        });
        let seed = modded.as_ref().unwrap_or(seed);
        let entity = self.ids.next();
        let ability = self.ids.next();
        let abilities = seed.prefab.as_ref().map_or(0, |prefab| {
            let held = prefab.brain_abilities().len();
            held.min(prefab.slots.unwrap_or(held))
        });
        let slots = (1..abilities).filter_map(|slot| u8::try_from(slot).ok());
        let mut slots: Vec<(u8, EntityId)> = slots.map(|slot| (slot, self.ids.next())).collect();
        let added = match seed.prefab.as_deref() {
            Some(prefab) if abilities > 0 && !drawn.is_empty() => {
                let most = prefab.slots.unwrap_or(abilities);
                crate::mobs::affixes::slots(&drawn, &content.prefabs, (abilities, most))
            }
            _ => Vec::new(),
        };
        slots.extend(added.iter().map(|&(slot, _)| (slot, self.ids.next())));
        let entries = drawn.iter().flat_map(|(_, row)| &row.entries);
        let affixes = (entries.map(|entry| crate::mobs::affixes::AffixEntry {
            effect: self.ids.next(),
            entry: entry.clone(),
            start: now,
        }))
        .collect();
        let position = settle(position, seed.bounds, &seed.ai, blocks);
        {
            home[1] = position[1].floor() as i32;
        }
        let view = MobView {
            entity,
            ability,
            kind: seed.kind.clone(),
            position,
            home,
            yaw,
            velocity: [0.0; 3],
            max_health: seed.max_health,
            health: seed.max_health,
            mods: Vec::new(),
            slots,
            speed: seed.ai.speed,
            told: (seed.told.iter())
                .map(|&stat| (stat, seed.stats.stat(stat)))
                .collect(),
            tags: seed.tags.clone(),
            name: seed.name.clone(),
            level: seed.level,
            owner: seed.owner,
            from: None,
            ai_flags: i64::from(seed.turn_word()),
            scale: seed.scale,
            added,
            affixes,
            delve: seed.delve.clone(),
            team: seed.team,
            stance: seed.stance,
        };
        let birth = crate::entities::Birth::Mob {
            seed,
            view: view.clone(),
            born: now,
        };
        self.ents.spawn(entity, birth);
        if !drawn.is_empty()
            && let Some(mind) = self.ents.brain.get_mut(&entity)
        {
            let at = (&content.prefabs, seed.scale);
            let affixed = crate::mobs::affixes::Affixed::new(&drawn, &view.added, at, now);
            mind.affix = Some(Box::new(affixed));
        }
        view
    }

    /// What the mobs may take: the players in play, then the lures (crate::mobs), then the other
    /// minions they fight ([`Sim::fought`]); and the lures.
    fn quarry(&self) -> (Vec<(EntityId, [f32; 3])>, Vec<EntityId>) {
        let mut players: Vec<(EntityId, [f32; 3])> = self
            .players
            .values()
            .filter(|player| player.in_play() && !self.holds_tag(player.entity, NO_AGGRO))
            .map(|player| (player.entity, player.position.to_array()))
            .collect();
        let lures = self.lures();
        let lured: Vec<EntityId> = lures.iter().map(|&(id, _)| id).collect();
        players.extend(lures);
        players.extend(self.fought_minions(&lured));
        (players, lured)
    }

    /// The Pinnacle's Titan `mob`, born at `now`, takes its target over `blocks` in its birth's
    /// frame, the first valid within its search (crate::mobs): the one it took.
    pub(crate) fn wake_fighting(
        &mut self,
        blocks: &Blocks,
        mob: EntityId,
        now: Instant,
    ) -> Option<EntityId> {
        let (players, lured) = self.quarry();
        let mind = self.ents.brain.get_mut(&mob)?;
        mind.ai.lure(&lured);
        let candidates = mind.ai.candidates(now, mind.ai.search(), &players);
        // Its walks run on what is left at this tick, so none waits.
        self.walks.birth(mob);
        let pick = self
            .first_valid(blocks, mob, candidates, now)
            .unwrap_or(None);
        let mind = self.ents.brain.get_mut(&mob)?;
        mind.ai.offer(now, pick);
        mind.ai.wake_fighting(now)
    }

    /// Returns what every player present is sent about the birth of `view`'s mob.
    pub(crate) fn birth_told(
        &mut self,
        blocks: &Blocks,
        view: &MobView,
        attached: (&[String], EntityId),
        now: Instant,
    ) -> Vec<Outgoing> {
        let held = self.affix_held(view.entity, now);
        let own = self.own_born(view.entity, now);
        let mut view = view.clone();
        if let Some(mind) = self.ents.brain.get(&view.entity) {
            (view.health, view.mods) = (mind.view.health, mind.view.mods.clone());
        }
        let entity = view.entity;
        self.admit_near(entity, view.position);
        let mut events = self.to_all(&WorldEvent::MobSpawned(Box::new(view)));
        for done in [held, own] {
            events.extend(done.events);
            events.extend(self.run_spawns(blocks, done.spawns, now));
        }
        events.extend(self.mob_born(blocks, entity, attached, now));
        events
    }
}

impl Instance {
    /// [`Sim::born`] over the world's blocks.
    pub(crate) fn born(
        &mut self,
        seed: &MobSeed,
        at: [f32; 3],
        home: [i32; 3],
        yaw: f32,
        now: Instant,
    ) -> MobView {
        let (sim, blocks) = self.sim_and_blocks();
        sim.born(&blocks, seed, at, home, yaw, now)
    }

    /// [`Sim::birth_told`] over the world's blocks, the mob's own effects alone.
    pub(crate) fn birth_told(&mut self, view: &MobView, now: Instant) -> Vec<Outgoing> {
        let (sim, blocks) = self.sim_and_blocks();
        sim.birth_told(&blocks, view, (&[], view.entity), now)
    }

    // dungeons (crate::dungeon_runs)

    /// The row of data/hub_ground.yaml the hub's generated ground follows, when its terrain is
    /// that ([`crate::hub_ground`]).
    pub(crate) fn hub_ground(&self) -> Option<&'static crate::hub_ground::HubGround> {
        hub_ground_of(&*self.generator).map(|generator| generator.row())
    }

    /// The adventure ground the world's terrain is made of, if it is.
    #[must_use]
    pub fn adventure_ground(&self) -> Option<Arc<crate::AdventureGround>> {
        ground_of(&*self.generator).cloned()
    }

    /// The kills a lair clear pays in an adventure2 world whose file says (its `xp.lair_per_kill`,
    /// [`crate::worlds::adventure2::Adventure2::lair_per_kill`]); `None` elsewhere, where the
    /// tuning's `xp.lair` row pays.
    pub(crate) fn lair_per_kill(&self) -> Option<f64> {
        self.adventure2()?.file().lair_per_kill
    }

    /// The key of the adventure2 world it is, its file's; `None` for any other world.
    pub(crate) fn adventure2(&self) -> Option<crate::worlds::WorldKey> {
        let ground = ground_of(&*self.generator)?;
        match ground.recipe().realm {
            crate::worlds::Realm::Adventure2(key) => Some(key),
            _ => None,
        }
    }

    /// The run's rooms on their pads the world's terrain is made of, if it is.
    #[must_use]
    pub fn pads(&self) -> Option<&Arc<crate::pads::Pads>> {
        pads_of(&*self.generator)
    }

    /// The dungeons cleared since the last call, by kit name and class
    /// ([`crate::Registry::take_dungeon_clears`]).
    pub(crate) fn take_dungeon_clears(&mut self) -> Vec<(String, crate::dungeons::KitClass)> {
        std::mem::take(&mut self.dungeon_clears)
    }

    /// Runs the dungeons' part of the tick ([`crate::dungeon_runs`]): dungeons that players come
    /// near wake (an adventure ground's or a run's rooms), those won are cleared, and those nobody
    /// is near sleep. Every player present is sent what appears and goes.
    fn tick_dungeons(&mut self, now: Instant) -> Vec<Outgoing> {
        let tuning = self.content.data.tuning().dungeons;
        let mut events = self.activate_due(now);
        events.extend(self.tick_hearts(now));
        events.extend(self.remove_broken(now));
        if self.titan_fell() {
            self.runs.next_check = None;
        }
        if self.runs.next_check.is_some_and(|next| now < next) {
            return events;
        }
        self.runs.next_check = Some(now + tuning.check);
        let ground = self.adventure_ground();
        let pads = self.pads().cloned();
        if ground.is_none() && pads.is_none() {
            self.runs.fallen.clear();
            return events;
        }
        let near: Vec<[f32; 3]> = self
            .sim
            .players
            .values()
            .filter(|player| player.death.is_none())
            .map(|player| player.position.to_array())
            .collect();
        // Woken by a player near: within the wake reach, or a mob-less dungeon's standing reach;
        // its teleporters standing from the first time a player comes within the standing reach,
        // whether it wakes or not.
        let standing = self.standing_reach();
        let farthest = tuning.wake_reach.max(tuning.kit_wake_reach).max(standing);
        for at in &near {
            let (x, z) = (at[0].floor() as i32, at[2].floor() as i32);
            let mut covering = Vec::new();
            let nearby = ground
                .iter()
                .flat_map(|ground| ground.dungeons_covering(x, z, farthest));
            for dungeon in nearby {
                if dungeon.covers(x, z, standing) {
                    events.extend(self.stand_teleporters(&dungeon));
                }
                if dungeon.covers(x, z, self.reach_of(ground.as_deref(), &dungeon)) {
                    covering.push((dungeon, None));
                }
            }
            // A run's rooms, not the lobby's.
            if let Some(pads) = &pads {
                let rooms = pads.rooms().iter().take(pads.runs().len()).enumerate();
                let rooms = rooms.filter(|(_, room)| room.covers(x, z, tuning.wake_reach));
                covering.extend(rooms.map(|(pad, room)| (Arc::clone(room), Some(pad))));
            }
            for (dungeon, room) in covering {
                events.extend(self.stand_teleporters(&dungeon));
                if !self.runs.runs.contains_key(&dungeon.origin) {
                    events.extend(self.wake(ground.as_deref(), dungeon, room, now));
                }
            }
        }
        if let Some(ground) = &ground {
            events.extend(self.find_dungeons(ground, &near));
        }
        // Its skulls' waves on, its parts' gates open by their quests, then cleared by its boss's
        // death; asleep when nobody came near for long enough.
        let origins: Vec<[i32; 3]> = self.runs.runs.keys().copied().collect();
        for &origin in &origins {
            events.extend(self.tick_skulls(origin, now));
            events.extend(self.bear_adds(origin, now));
            events.extend(self.end_lesser_quests(origin, now));
            events.extend(self.open_gates(origin));
            events.extend(self.clear_if_won(origin, now));
        }
        self.runs.fallen.clear();
        for origin in origins {
            let reach = match self.runs.runs.get(&origin) {
                Some(run) if run.room.is_none() => self.reach_of(ground.as_deref(), &run.dungeon),
                _ => tuning.wake_reach,
            };
            let Some(run) = self.runs.runs.get_mut(&origin) else {
                continue;
            };
            // A running Dark Heart keeps its lair awake (crate::dark_hearts).
            let running = run.heart.as_ref();
            let running = running.is_some_and(|heart| heart.started.is_some() && !heart.ended);
            let watched = running
                || near.iter().any(|at| {
                    run.dungeon
                        .covers(at[0].floor() as i32, at[2].floor() as i32, reach)
                });
            if watched {
                run.quiet_since = None;
            } else if run.quiet_since.is_none() {
                run.quiet_since = Some(now);
            }
            if run
                .quiet_since
                .is_some_and(|since| now.saturating_duration_since(since) >= tuning.sleep_after)
            {
                events.extend(self.sleep(origin, now));
            }
        }
        events
    }

    /// Adds the dungeons past the world map's first rings near the players at `near` to its list
    /// ([`crate::adventure::AdventureGround::dungeons_near`]), each once, and sends every player
    /// their cells ([`WorldEvent::DungeonsFound`]).
    fn find_dungeons(
        &mut self,
        ground: &crate::AdventureGround,
        near: &[[f32; 3]],
    ) -> Vec<Outgoing> {
        let mut hexes = Vec::new();
        for at in near {
            let (x, z) = (at[0].floor() as i32, at[2].floor() as i32);
            for (hex, dungeon) in ground.dungeons_near(x, z) {
                let found = &mut self.runs.found;
                if found
                    .iter()
                    .any(|(_, known)| known.origin == dungeon.origin)
                {
                    continue;
                }
                debug!(world = %self.world.id, kit = %dungeon.kit.name, ?hex, "a dungeon joins the world map");
                found.push((hex, dungeon));
                if !hexes.contains(&hex) {
                    hexes.push(hex);
                }
            }
        }
        if hexes.is_empty() {
            return Vec::new();
        }
        self.to_all(&WorldEvent::DungeonsFound { hexes })
    }

    /// Places the teleporters of `dungeon`, once while the world lasts, each leading to the next
    /// ([`crate::dungeon_runs::PortalPlan`]), shown as [`Instance::portal_shown`] says.
    fn stand_teleporters(&mut self, dungeon: &crate::dungeons::PlacedDungeon) -> Vec<Outgoing> {
        if !self.runs.teleporters.insert(dungeon.origin) {
            return Vec::new();
        }
        let plan = self.portal_plan(dungeon);
        if !plan.teleporters.is_empty() {
            let ring: Vec<[f32; 3]> = plan.teleporters.iter().map(|portal| portal.at).collect();
            debug!(world = %self.world.id, kit = %dungeon.kit.name, ?ring, "a dungeon's teleporters stand");
        }
        self.stand_portals(dungeon.origin, &plan.teleporters)
    }

    /// Returns the portals of `dungeon` ([`crate::dungeon_runs::PortalPlan::of`]) with its cells
    /// from the world's adventure ground, which keeps them; for a run's room, its run's portals
    /// ([`crate::pads::RoomRun::portals`]); in another world, only the exe's portals.
    fn portal_plan(
        &self,
        dungeon: &crate::dungeons::PlacedDungeon,
    ) -> crate::dungeon_runs::PortalPlan {
        if let Some(ground) = self.adventure_ground() {
            let plan = ground.dungeon_portals(dungeon).as_ref().clone();
            return self.standing_plan(plan, dungeon);
        }
        let pads = self.pads();
        let runs = pads
            .iter()
            .flat_map(|pads| pads.rooms().iter().zip(pads.runs()));
        let mut runs = runs.filter(|(room, _)| room.origin == dungeon.origin);
        match runs.next() {
            Some((_, run)) => run.portals.clone(),
            None => crate::dungeon_runs::PortalPlan::official(dungeon),
        }
    }

    /// Returns `plan`, the portals of `dungeon`, or only the exe's portals where a portal trvd
    /// added, or the place it takes a player, leaves no room to stand in the world's cells as a
    /// player is shown them.
    fn standing_plan(
        &self,
        plan: crate::dungeon_runs::PortalPlan,
        dungeon: &crate::dungeons::PlacedDungeon,
    ) -> crate::dungeon_runs::PortalPlan {
        use crate::dungeon_runs::{Portal, PortalPlan};
        let official = PortalPlan::official(dungeon);
        let open = self.is_open();
        let solid = |x, y, z| {
            let cell = self.cell_at(BlockPos::new(x, y, z), open);
            cell.is_some_and(|cell| cell.is_solid())
        };
        let stands = |at: [f32; 3]| {
            let [x, y, z] = at.map(|v| v.floor() as i32);
            solid(x, y - 1, z) && !solid(x, y, z) && !solid(x, y + 1, z)
        };
        let theirs = |portal: &Portal, list: &[Portal]| list.iter().any(|p| p.at == portal.at);
        let quest = (plan.quest.iter()).filter(|portal| !theirs(portal, &official.quest));
        let teleporters = plan.teleporters.iter();
        let teleporters = teleporters.filter(|portal| !theirs(portal, &official.teleporters));
        let mut ours = quest.chain(teleporters);
        if ours.all(|portal| stands(portal.at) && stands(portal.to)) {
            return plan;
        }
        warn!(world = %self.id(), kit = %dungeon.kit.name, "a portal of ours stands in blocks; the dungeon keeps the exe's");
        official
    }

    /// Places the quest portals of the cleared dungeons again as their clears placed them
    /// ([`crate::dungeon_runs::PortalPlan`]'s portals, each leading to the next), with new ids: a
    /// world stopped while idle and loaded again ([`Instance::come_back`]) lost them with its
    /// entities.
    fn stand_cleared_portals(&mut self) {
        let Some(ground) = self.adventure_ground() else {
            return;
        };
        let cleared: Vec<[i32; 3]> = self.runs.cleared.iter().copied().collect();
        for origin in cleared {
            // In the hex of its root's plug, else among the dungeons near it.
            let [x, _, z] = origin;
            let mine = |dungeon: &&Arc<crate::dungeons::PlacedDungeon>| dungeon.origin == origin;
            let hex = ground.layout().cell_at(x as f32 + 0.5, z as f32 + 0.5);
            let found = ground.dungeons_of(hex).iter().find(mine).cloned();
            let found = found.or_else(|| {
                let near = crate::adventure::dungeons::NEAR_MARGIN;
                ground
                    .dungeons_covering(x, z, near)
                    .iter()
                    .find(mine)
                    .cloned()
            });
            let Some(dungeon) = found else {
                warn!(world = %self.world.id, ?origin, "a cleared dungeon is not on its ground; its quest portals stay down");
                continue;
            };
            let plan = self.portal_plan(&dungeon);
            let told = self.stand_portals(origin, &plan.quest);
            debug_assert!(told.is_empty(), "a world loaded again holds no player");
        }
    }

    /// `portals` of the dungeon at `origin` come into being, each leading where its plan says,
    /// shown as [`Instance::portal_shown`] says.
    fn stand_portals(
        &mut self,
        origin: [i32; 3],
        portals: &[crate::dungeon_runs::Portal],
    ) -> Vec<Outgoing> {
        let mut shown = Vec::new();
        for portal in portals {
            let id = self.sim.ids.next();
            let prop = crate::dungeon_runs::RunProp {
                prop: portal.prop,
                run: crate::dungeon_runs::RunKey::Dungeon(origin),
                partner: Some(portal.to),
            };
            self.spawn_prop(id, prop, portal.at);
            shown.extend(self.portal_shown(id));
        }
        shown
    }

    /// Returns the dungeon portal `id` shown to the players who hold its map column, as a placed
    /// object is ([`Instance::add_object`]).
    fn portal_shown(&self, id: EntityId) -> Vec<Outgoing> {
        let Some(event) = self.prop_shown(id) else {
            return Vec::new();
        };
        let holders = self.sessions().filter(|&to| self.holds_prop(to, id));
        Outgoing::each(holders, &event).collect()
    }

    /// Whether the player of `session` holds the map column the prop `id` is in.
    fn holds_prop(&self, session: SessionId, id: EntityId) -> bool {
        self.sim.ents.place.get(&id).is_some_and(|place| {
            let [x, _, z] = place.at.map(|v| v.floor() as i32);
            self.has_column(session, BlockPos::new(x, 0, z))
        })
    }

    /// The standing reach of a dungeon (tuning.yaml's `dungeons.standing_reach`), within what a
    /// ground keeps of the dungeons near a column.
    fn standing_reach(&self) -> i32 {
        let reach = self.content.data.tuning().dungeons.standing_reach;
        reach.min(crate::adventure::dungeons::NEAR_MARGIN)
    }

    /// Whether mobs are placed at the spots of `dungeon`, of the adventure ground `ground`: as its
    /// biome's row says (`dungeons.mobs` in biomes.yaml; [`crate::dungeon_runs`]), and never in an
    /// outpost or on a trader ship.
    fn crewed(
        &self,
        ground: Option<&crate::AdventureGround>,
        dungeon: &crate::dungeons::PlacedDungeon,
    ) -> bool {
        use crate::dungeons::KitClass;
        if dungeon.class == KitClass::Outpost || dungeon.class.unmapped() {
            return false;
        }
        let [x, _, z] = dungeon.origin;
        let biome =
            ground.and_then(|ground| Some(ground.recipe().zones[ground.zone_at(x, z)?].biome));
        biome.is_none_or(|biome| self.content.data.dungeon_row(biome).mobs)
    }

    /// Returns how near a player must come to wake `dungeon`, of the adventure ground `ground`, and
    /// keep it awake: the wake reach, a gem world kit's own reach, or a mob-less dungeon's standing
    /// reach.
    fn reach_of(
        &self,
        ground: Option<&crate::AdventureGround>,
        dungeon: &crate::dungeons::PlacedDungeon,
    ) -> i32 {
        let tuning = &self.content.data.tuning().dungeons;
        if !self.crewed(ground, dungeon) {
            return self.standing_reach();
        }
        // A gem world's kit wakes before a player gets there, where the capture's crews were
        // already standing (`kit_wake_reach` in tuning.yaml).
        let kits = ground.and_then(|ground| crate::dungeon_runs::kit_book(ground.recipe()));
        if kits.is_some() {
            tuning
                .kit_wake_reach
                .min(crate::adventure::dungeons::NEAR_MARGIN)
        } else {
            tuning.wake_reach
        }
    }

    /// Wakes `dungeon`, of the adventure ground `ground` or the run's room `room`: its boss (unless
    /// it was cleared), elites and mobs spawn, within the world's `max_mobs`.
    fn wake(
        &mut self,
        ground: Option<&crate::AdventureGround>,
        dungeon: Arc<crate::dungeons::PlacedDungeon>,
        room: Option<usize>,
        now: Instant,
    ) -> Vec<Outgoing> {
        use crate::dungeon_runs::{KitPlan, Prop, Roster, Run, stand};
        use crate::dungeons::Spot;
        use crate::mobs::MobRole;
        let origin = dungeon.origin;
        let pads = self.pads().cloned();
        let cells = match (room, ground) {
            (Some(room), _) => pads.as_ref().and_then(|pads| pads.cells(room)).cloned(),
            (None, Some(ground)) => Some(ground.dungeon_cells(&dungeon)),
            (None, None) => None,
        };
        let Some(cells) = cells else {
            return Vec::new();
        };
        let zone = ground.and_then(|ground| Some((ground, ground.zone_at(origin[0], origin[2])?)));
        let biome = zone.map_or(crate::worlds::Biome::Highlands, |(ground, zone)| {
            ground.recipe().zones[zone].biome
        });
        let mut level = ground.map_or(0, |ground| ground.world().tier.get());
        let content = Arc::clone(&self.content);
        let kinds = content.data.biome(biome);
        let mut roster = Roster::of(&dungeon, &self.content.data.tuning().dungeons);
        // A mob-less dungeon: no mob at its spots, its stations placed, and its Dark Heart on its
        // boss spot (crate::dark_hearts).
        let mut heart = None;
        if room.is_none() && !self.crewed(ground, &dungeon) {
            heart = self.raise_heart(origin, &dungeon);
            (roster.boss, roster.elites, roster.enemies) = (None, Vec::new(), Vec::new());
            match ground.map(|ground| ground.dungeon_objects(&dungeon)) {
                Some(Ok(objects)) => self.runs.standing.extend(objects),
                Some(Err(error)) => {
                    warn!(world = %self.world.id, kit = %dungeon.kit.name, %error, "a dungeon's stations do not read");
                }
                None => {}
            }
        }
        let cleared = self.runs.cleared.contains(&origin);
        // A gem world's kit places its own residents and controllers
        // (crate::dungeon_runs::KitPlan).
        let plan = (room.is_none() && self.crewed(ground, &dungeon))
            .then(|| zone.and_then(|(ground, _)| KitPlan::of_ground(ground, &dungeon, biome)))
            .flatten();
        if let Some(plan) = &plan {
            roster.boss = plan.boss.as_ref().map(|controller| controller.at);
            roster.elites = plan.rooms.iter().map(|controller| controller.at).collect();
            roster.enemies = plan.residents.iter().map(|resident| resident.at).collect();
        }
        let live = ground.and_then(|ground| crate::dungeon_runs::kit_book(ground.recipe()));
        let live = live.map(|(_, live)| live).unwrap_or_default();
        let quests = crate::world_quests::WorldQuests::builtin();
        // A gem kit's controller's boss comes from its kill quest alone
        // (crate::dungeon_runs::KitPlan); a dungeon without a plan draws from its biome's `list`.
        let planned = |at: [i32; 3], list: &crate::data::MobDraw, salt| {
            let Some(plan) = &plan else {
                return list.pick(spot_draw(at, salt));
            };
            let quest = plan.controller(at)?.quest.as_deref()?;
            let kill = quests.kill_named(quest, &live)?;
            content.data.by_prefab(&format!("npc/{}", kill.boss))
        };
        let mut chest = Prop::Chest(biome, dungeon.class);
        // The Shadow Colosseum's: the Everdark Vault (crate::invasions).
        if room.is_none() && crate::invasions::colosseum_of(&dungeon).is_some() {
            chest = Prop::InvasionVault;
        }
        // A run room's mobs in turn, otherwise each spot's draw from the biome's lists
        // (biomes.yaml).
        let mut run_mobs = None;
        if let Some(run) = room.and_then(|room| pads.as_ref()?.runs().get(room)) {
            let data = &self.content.data;
            let kinds = run.mobs.iter().filter_map(|mob| data.by_prefab(mob));
            run_mobs = Some(kinds.collect::<Vec<_>>());
            (roster.boss, roster.elites, level) = (None, Vec::new(), run.level);
            if cleared {
                roster.enemies.clear();
            }
            let last = room.and_then(|room| pads.as_ref()?.cleared_by(room));
            chest = last.map_or(Prop::ShadowChest, |_| Prop::Vault);
        }
        // Each with the kind of spot it is at, for its role.
        let large = dungeon.class == crate::dungeons::KitClass::Large;
        let bosses = if large {
            kinds.large_bosses.or(&kinds.bosses)
        } else {
            &kinds.bosses
        };
        let mini_bosses = kinds.mini_bosses.or(&kinds.dungeon_mobs);
        // An adventure dungeon's spots that hold Cursed Skulls in place of a boss (crate::skulls).
        let skull_spots = if let Some(plan) = &plan {
            let zone_tags =
                zone.map_or(&[][..], |(ground, zone)| &ground.recipe().zones[zone].tags);
            self.planned_skulls(&dungeon, plan, zone_tags, &live)
        } else if room.is_none() && ground.is_some() && self.crewed(ground, &dungeon) {
            self.skull_spots(&dungeon, biome, roster.boss, &roster.elites)
        } else {
            Vec::new()
        };
        let skulls_at = |at: [i32; 3]| {
            let spot = skull_spots.iter().find(|(spot, _)| *spot == at);
            spot.map(|(_, skulls)| (skulls.name(false).map(str::to_owned), skulls.mobs(false)))
        };
        let mut wanted: Vec<(MobSeed, [i32; 3], Spot)> = Vec::new();
        // Each boss's quest's adds by its spot, which it bears at its engage (crate::kill_quests).
        let mut adds: HashMap<[i32; 3], Vec<MobSeed>> = HashMap::new();
        let mut add = |kind, at, large| {
            let seeds = crate::kill_quests::add_seeds(&content, kind, level, large);
            adds.insert(at, seeds);
        };
        // The boss and the lesser bosses each spot draws, which their quests name
        // (crate::kill_quests): a cleared dungeon's boss and, in a large one, a lesser boss whose
        // quest ended are not born again.
        let boss_kind = roster
            .boss
            .filter(|&at| skulls_at(at).is_none())
            .and_then(|at| Some((planned(at, bosses, BOSS_DRAW)?, at)));
        // Each boss is affixed from the layers' level, as the open ground's world bosses and
        // quest elites (crate::mobs::affixes). Every official Drowned World boss, a large
        // kit's too, is tagged `dungeon boss` with mods and the * 1.5.
        let layers = self.content.data.spawn_layers();
        // A boss whose kill row names its own chest leaves that chest
        // (crate::kill_quests::own_chest).
        if let Some((kind, _)) = boss_kind {
            let large = MobRole::boss_of(dungeon.class) == MobRole::DungeonBoss;
            chest = crate::kill_quests::own_chest(&content.data, kind, large, chest);
        }
        if let Some((kind, at)) = boss_kind.filter(|_| !cleared) {
            let role = MobRole::boss_of(dungeon.class);
            let seed = self.content.mob_seed(kind, level, role);
            let large = role == MobRole::DungeonBoss;
            let seed = layers.boss_affixed(seed, level);
            wanted.push((seed, at, Spot::Boss));
            add(kind, at, large);
        }
        let mut lesser = Vec::new();
        for &at in roster.elites.iter().filter(|&&at| skulls_at(at).is_none()) {
            let Some(kind) = planned(at, mini_bosses, MINI_BOSS_DRAW) else {
                continue;
            };
            lesser.push((kind, at));
            if large && self.runs.ended.contains(&at) {
                continue;
            }
            let seed = self.content.mob_seed(kind, level, MobRole::MiniBoss);
            wanted.push((layers.boss_affixed(seed, level), at, Spot::Quest));
            add(kind, at, false);
        }
        for (index, &at) in roster.enemies.iter().enumerate() {
            let resident = plan.as_ref().and_then(|plan| plan.residents.get(index));
            let own = resident.and_then(|resident| resident.prefab.as_deref());
            let kind = match (&run_mobs, own) {
                (Some(mobs), _) => mobs.get(index % mobs.len().max(1)).copied(),
                (None, Some(own)) => content.data.by_prefab(&format!("npc/{own}")),
                (None, None) => kinds.dungeon_mobs.pick(spot_draw(at, ENEMY_DRAW)),
            };
            let Some(kind) = kind else { break };
            let seed = match (resident, zone) {
                (Some(resident), Some((ground, zone))) => {
                    let zone = &ground.recipe().zones[zone];
                    self.kit_resident(kind, level, resident.promoted, (large, &zone.tags))
                }
                _ => self.content.mob_seed(kind, level, MobRole::Normal),
            };
            wanted.push((seed, at, Spot::Enemy));
        }
        let max = self.content.data.tuning().world.max_mobs;
        let room_left = max.saturating_sub(self.sim.mobs_held(false));
        // A boss with no room for it waits for a later check: woken without it, the dungeon could
        // never be cleared.
        if room_left == 0 && matches!(wanted.first(), Some((_, _, Spot::Boss))) {
            return Vec::new();
        }
        wanted.truncate(room_left);
        let (mut boss, mut elites) = (None, Vec::new());
        let mut mobs = Vec::new();
        let mut born = Vec::new();
        for (seed, at, spot) in wanted {
            // A kit's resident is placed at its cell's integer corner
            // (crate::dungeon_runs::KitPlan).
            let place = if plan.is_some() && spot == Spot::Enemy {
                at.map(|v| v as f32)
            } else {
                stand(at)
            };
            let view = self.born(&seed, place, at, 0.0, now);
            match spot {
                Spot::Boss => boss = Some(view.entity),
                Spot::Quest => elites.push((at, view.entity)),
                _ => {}
            }
            let seeds = matches!(spot, Spot::Boss | Spot::Quest).then(|| adds.remove(&at));
            if let Some(seeds) = seeds.flatten().filter(|seeds| !seeds.is_empty())
                && let Some(mind) = self.sim.ents.brain.get_mut(&view.entity)
            {
                mind.adds = Some((seeds, None));
            }
            mobs.push(view.entity);
            born.push(view);
        }
        if let Some(mind) = boss.and_then(|boss| self.sim.ents.brain.get_mut(&boss)) {
            mind.boss_of = Some(dungeon.class);
        }
        debug!(world = %self.world.id, kit = %dungeon.kit.name, mobs = mobs.len(), boss = boss.is_some(), "a dungeon woke");
        let mut shown = Vec::new();
        for at in dungeon.stationary_targets() {
            self.sim.mark(at, crate::entities::Marked::Run(origin));
        }
        let room_run = room.and_then(|room| pads.as_ref()?.runs().get(room));
        let raised = room_run.map(|room| self.raise_skulls(origin, &dungeon, room));
        let mut totems = raised.unwrap_or_default();
        let traps = cells
            .traps()
            .iter()
            .map(|&([x, y, z], _)| BlockPos::new(x, y, z));
        let traps: Vec<BlockPos> = traps.collect();
        let shots = self.schedule_shots(&traps, now);
        // Its gates wait on the quest spots whose quests are live: a lesser boss born, Cursed
        // Skulls, or a quest already ended (crate::traps).
        let stands = |at: [i32; 3]| {
            elites.iter().any(|&(spot, _)| spot == at)
                || skulls_at(at).is_some()
                || self.runs.ended.contains(&at)
        };
        let (gates, unborn) = self.gates_of(&dungeon, &cells, room, &roster.elites, &stands);
        // An adventure dungeon's quests, those of a lesser boss not born left out but for an
        // ended one (crate::kill_quests); then its skulls' totems, each naming its spot's quest.
        let quests = if room.is_none() && ground.is_some() {
            use crate::kill_quests::{Born, Foe, Quarry};
            // Its adds come at its engage (crate::kill_quests).
            let with_adds = |boss: Option<EntityId>| {
                boss.map(|boss| Born {
                    boss,
                    adds: Vec::new(),
                })
            };
            let born = |at: [i32; 3]| elites.iter().find(|(spot, _)| *spot == at).map(|e| e.1);
            let skulls = |at: [i32; 3]| {
                let (name, waves) = skulls_at(at)?;
                Some(Quarry {
                    at,
                    foe: Foe::Skulls(name, waves),
                })
            };
            let boss = roster
                .boss
                .and_then(skulls)
                .or(boss_kind.map(|(kind, at)| Quarry {
                    at,
                    foe: Foe::Boss(kind, with_adds(boss)),
                }));
            let killed = lesser.into_iter().map(|(kind, at)| Quarry {
                at,
                foe: Foe::Boss(kind, with_adds(born(at))),
            });
            let ended = |quarry: &Quarry| self.runs.ended.contains(&quarry.at);
            let killed = killed.filter(|quarry| born(quarry.at).is_some() || ended(quarry));
            let skulled = roster.elites.iter().filter_map(|&at| skulls(at));
            let lesser = killed.chain(skulled).collect();
            // A lair's switched traps, which its quest lists (crate::kill_quests).
            let switched = cells
                .traps()
                .iter()
                .map(|&(at, _)| at)
                .filter(|&[x, y, z]| {
                    let cell = cells.at(x, y, z).flatten();
                    cell.is_some_and(|cell| crate::block_kinds::SWITCHED_TRAPS.contains(&cell.kind))
                });
            let switched = switched.collect();
            let quests = self.stand_kills(&dungeon, (chest, switched), boss, lesser);
            let boss_spot = dungeon.boss_spot();
            totems.extend(self.raise_spot_skulls(origin, skull_spots, boss_spot, level));
            quests
        } else {
            Vec::new()
        };
        let mut raised: Vec<EntityId> = totems.iter().map(|totem| totem.prop).collect();
        raised.extend(heart.as_ref().map(|heart| heart.quest.trigger));
        // The Colosseum's skull is placed on its own cell, shown before it (crate::invasions).
        let anchored: Vec<([i32; 3], EntityId)> = (totems.iter())
            .filter(|totem| totem.skulls.invasion.is_some())
            .map(|totem| (totem.at, totem.prop))
            .collect();
        self.runs.runs.insert(
            origin,
            Run {
                dungeon,
                chest,
                room,
                boss,
                mobs,
                totems,
                ended_quests: Vec::new(),
                heart,
                traps,
                gates,
                elites,
                shots,
                quiet_since: None,
            },
        );
        for prop in raised {
            shown.extend(self.shown_with_quest(prop));
        }
        let anchored: Vec<Outgoing> = (anchored.into_iter())
            .flat_map(|(at, skull)| self.stand_skull_cell(at, Some(skull)))
            .collect();
        // Activated a moment after their births, as `!spawn`'s are (40 ms).
        let due = now + crate::dungeon_runs::ACTIVATE_AFTER;
        self.runs
            .activations
            .extend(born.iter().map(|view| (due, view.entity, false)));
        let mut events: Vec<Outgoing> = (born.iter())
            .flat_map(|view| self.birth_told(view, now))
            .collect();
        events.extend(anchored);
        events.extend(shown.iter().flat_map(|event| self.to_all(event)));
        events.extend(quests);
        events.extend(self.clear_traps(&unborn));
        events
    }

    /// The seed of a gem kit's resident of `kind` at zone level `level`
    /// ([`crate::dungeon_runs::KitPlan`]). It is an ordinary mob, or `promoted` one of a world
    /// boss's role, size and tags (data/spawn_layers.yaml `world_boss`, `affixes` from its
    /// level). It has `dungeon` in a Large (`large`) and its zone's tags `zone_tags` before
    /// them. The official catacomb's residents carry [dungeon, undead, undead_flood]. The
    /// promoted's set is added to its zone tags, shadow_knight's own `elite` not twice.
    fn kit_resident(
        &self,
        kind: crate::data::MobId,
        level: u8,
        promoted: bool,
        (large, zone_tags): (bool, &[&'static str]),
    ) -> crate::mobs::MobSeed {
        use crate::spawner::Rank;
        let rank = if promoted {
            Rank::WorldBoss
        } else {
            Rank::Plain
        };
        let birth = self.content.data.spawn_layers().birth(rank, false, level);
        let seed = self.content.mob_seed(kind, level, birth.role);
        let mut seed = seed.drawn(birth.scale);
        let own = self.content.mob_prefab(kind);
        let own: &[String] = own.map_or(&[], |prefab| &prefab.tags);
        let named = |tag: &str| own.iter().any(|own| own.eq_ignore_ascii_case(tag));
        let dungeon = large.then_some(crate::kill_quests::DUNGEON_TAG);
        let tags = dungeon.into_iter().chain(zone_tags.iter().copied());
        for tag in tags.chain(birth.tags) {
            if !named(tag) && !seed.tags.iter().any(|held| held == tag) {
                seed.tags.push(tag.to_owned());
            }
        }
        seed
    }

    /// Returns where a dungeon's portal takes the player of `session` ([`crate::dungeon_runs`]). It
    /// takes it to its next portal's place ([`crate::dungeon_runs::PortalPlan`]). A run's room's
    /// completion portal takes it to the room's exit or arrival. A run's room's open next portal
    /// takes it to the next room's arrival.
    pub(crate) fn portal_use(
        &self,
        session: SessionId,
        named: Option<EntityId>,
    ) -> Option<[f32; 3]> {
        self.portal_trip(session, named).map(|(to, _)| to)
    }

    /// Like [`Instance::portal_use`], and also returns how long after the use its player goes:
    /// `dungeons.teleporter_delay` from tuning.yaml through a teleporter, its `quest_portal_delay`
    /// through a quest portal, and no delay through a run's room's next portal (the sea dragon's
    /// lair).
    pub(crate) fn portal_trip(
        &self,
        session: SessionId,
        named: Option<EntityId>,
    ) -> Option<([f32; 3], Duration)> {
        use crate::dungeon_runs::{Prop, stand};
        let tuning = self.content.data.tuning().dungeons;
        let reach = tuning.portal_reach;
        let delay = |prop: Prop| match prop {
            Prop::Teleporter => tuning.teleporter_delay,
            Prop::Completion | Prop::Outside => tuning.quest_portal_delay,
            _ => Duration::ZERO,
        };
        let player = self.sim.players.get(&session)?;
        if player.death.is_some() {
            return None;
        }
        let at = player.position.to_array();
        let props = match named {
            Some(named) => {
                let found = self.sim.ents.prop.get_key_value(&named);
                found.map(|(&id, &prop)| (id, prop)).into_iter().collect()
            }
            None => self.props_by_run(),
        };
        let props = props
            .into_iter()
            .filter(|(_, prop)| prop.prop.is_portal())
            .filter_map(|(id, prop)| {
                let at = self.sim.ents.place.get(&id)?.at;
                Some((at, (prop.partner?, delay(prop.prop))))
            });
        // A run room's next portal, once open, leads to the next room's arrival.
        let runs = self.pads().map_or(&[][..], |pads| pads.runs());
        let pairs = runs.iter().zip(runs.iter().skip(1));
        let next = pairs.filter_map(|(run, after)| {
            let (closed, open) = run.next.as_ref()?;
            let portal = self.object_at(closed.cell)?;
            let named = named.is_none_or(|named| portal.entity == Some(named));
            let to = (after.arrival, Duration::ZERO);
            (portal.path == *open && named).then(|| (stand(closed.cell.to_array()), to))
        });
        props
            .chain(next)
            .map(|(position, to)| (crate::mobs::distance(at, position), to))
            .filter(|(away, _)| *away <= reach)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, to)| to)
    }

    /// Returns where `run`'s completion portals lead: a run room's exit
    /// ([`crate::pads::RoomRun::exit`]), otherwise [`start_of`].
    fn exit_of_run(&self, run: &crate::dungeon_runs::Run) -> [f32; 3] {
        let room = run.room.and_then(|room| self.pads()?.runs().get(room));
        let start = || crate::dungeon_runs::start_of(&run.dungeon);
        room.map_or_else(start, |room| room.exit)
    }

    /// The next portals of the run's rooms cleared since the last call, closed, each with the
    /// prefab it opens to ([`crate::Registry::open_next_portals`]).
    pub(crate) fn take_opened(&mut self) -> Vec<(ObjectSpec, String)> {
        std::mem::take(&mut self.runs.opened)
    }

    /// Ends, once, the quest of the awake dungeon at `origin` for a mob-less dungeon (the Sky
    /// Realm's Dark Heart).
    pub(crate) fn end_lair_quest(&mut self, origin: [i32; 3]) -> Vec<Outgoing> {
        let Some(run) = self.runs.runs.get(&origin) else {
            return Vec::new();
        };
        if !self.runs.cleared.insert(origin) {
            return Vec::new();
        }
        let dungeon = Arc::clone(&run.dungeon);
        let mut events = self.stand_portals(origin, &self.portal_plan(&dungeon).quest);
        debug!(world = %self.world.id, kit = %dungeon.kit.name, "a dungeon's quest ended");
        let top = crate::dungeon_runs::MarkAt::Top;
        events.extend(self.stamp_end_mark(&dungeon, top));
        events
    }

    /// The stations of the mob-less dungeons woken since the last call
    /// ([`crate::Registry::place_standing_objects`]).
    pub(crate) fn take_standing(&mut self) -> Vec<ObjectSpec> {
        std::mem::take(&mut self.runs.standing)
    }

    /// The spawner's part of the tick ([`crate::spawner`]). The residents killed are gone for
    /// good. Columns new to a living player's stream circle are populated, up to
    /// `populate_per_tick` nearest first ([`Instance::populate_ahead`]). Every spawner `check`
    /// (tuning.yaml), the columns a waking player might reach are populated whole. The awake
    /// residents no living player has been near for long enough go back to sleep. The sleeping
    /// ones a living player came near wake, the nearest first.
    fn tick_spawner(&mut self, now: Instant) -> Vec<Outgoing> {
        use crate::spawner::State;
        let tuning = self.content.data.tuning().spawner;
        let max_mobs = self.content.data.tuning().world.max_mobs;
        // A resident whose mob is gone, not put to sleep, was killed (or taken away); the awake
        // residents alone are looked up, every tick.
        let ents = &self.sim.ents;
        let living = |mob: EntityId| ents.brain.contains_key(&mob) && !ents.dead(mob);
        let killed: Vec<EntityId> = self
            .spawner
            .awake
            .keys()
            .filter(|&&mob| !living(mob))
            .copied()
            .collect();
        for mob in killed {
            self.spawner.killed(mob, now);
        }
        if !self.spawner.take_laid() {
            self.populate_ahead();
        }
        if self.spawner.next_check.is_some_and(|at| now < at) {
            return Vec::new();
        }
        let Some(ground) = self.adventure_ground() else {
            self.spawner.next_check = Some(now + tuning.check);
            return Vec::new();
        };
        let near: Vec<[f32; 3]> = self
            .sim
            .players
            .values()
            .filter(|player| player.death.is_none())
            .map(|player| player.position.to_array())
            .collect();
        // A resident sleeps by the ground plane, so that a player underground keeps the mobs of the
        // ground above it, and wakes in 3D (births within about 64 blocks of the player).
        let flat = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).hypot(a[2] - b[2]);
        let away = |a: [f32; 3], b: [f32; 3]| flat(a, b).hypot(a[1] - b[1]);
        // The columns a waking player might reach get their residents first, whole.
        let reach = (tuning.wake_radius / COLUMN_EDGE as f32).ceil() as i32 + 1;
        let square = |at: &[f32; 3]| {
            let here = column_origin(at[0].floor() as i32, at[2].floor() as i32);
            let row = move |dx| (-reach..=reach).map(move |dz| [dx, dz]);
            let square = (-reach..=reach).flat_map(row);
            square.map(move |[dx, dz]| [here[0] + dx * COLUMN_EDGE, here[1] + dz * COLUMN_EDGE])
        };
        let reached: Vec<[i32; 2]> = near.iter().flat_map(square).collect();
        if self.spawner.waits_for(&reached, now) {
            return Vec::new();
        }
        self.spawner.next_check = Some(now + tuning.check);
        self.spawner.rested(now);
        if let Some(lay) = self.lay_of(reached) {
            self.spawner.lay_now(lay);
        }
        let fresh = std::mem::take(&mut self.spawner.laid);
        let (seed, level) = (u64::from(ground.world().seed), ground.world().tier.get());
        // Those nobody has been near for long enough go back to sleep.
        let mut asleep = Vec::new();
        let brains = &self.sim.ents.brain;
        for (mob, (_, _, since)) in &mut self.spawner.awake {
            let Some(at) = brains.get(mob).map(|mind| mind.ai.position(now)) else {
                continue;
            };
            if near.iter().any(|p| flat(*p, at) <= tuning.sleep_radius) {
                *since = None;
            } else if since.is_none() {
                *since = Some(now);
            } else if since
                .is_some_and(|since| now.saturating_duration_since(since) >= tuning.sleep_after)
            {
                asleep.push((*mob, at));
            }
        }
        let mut events = Vec::new();
        for &(mob, position) in &asleep {
            self.spawner.settle(mob, State::Asleep);
            self.sim.remove_mob(mob, now);
            events.extend(self.to_all(&WorldEvent::MobRemoved { mob, position }));
        }
        // The sleeping ones a player came near wake, the nearest first, up to `awake_per_player`
        // a living player and `awake_cap` in all; a point of the points model births by its rule
        // (crate::spawner::Spawner::wake).
        let day = crate::spawner::world_day(self.age_at(now));
        let mut waking: BTreeMap<([i32; 2], usize), f32> = BTreeMap::new();
        for at in &near {
            let here = column_origin(at[0].floor() as i32, at[2].floor() as i32);
            for dx in -reach..=reach {
                for dz in -reach..=reach {
                    let origin = [here[0] + dx * COLUMN_EDGE, here[1] + dz * COLUMN_EDGE];
                    let Some(column) = self.spawner.columns.get(&origin) else {
                        continue;
                    };
                    for (index, (resident, state)) in column.iter().enumerate() {
                        let home = resident.home.map(|v| v as f32);
                        let distance = away(*at, [home[0] + 0.5, home[1], home[2] + 0.5]);
                        if state.wakes(day) && distance <= tuning.wake_radius {
                            let nearest = waking.entry((origin, index)).or_insert(distance);
                            *nearest = nearest.min(distance);
                        }
                    }
                }
            }
        }
        let mut waking: Vec<_> = waking.into_iter().collect();
        waking.sort_by(|a, b| a.1.total_cmp(&b.1));
        let cap = tuning.awake_cap.min(tuning.awake_per_player * near.len());
        let content = Arc::clone(&self.content);
        let layers = content.data.spawn_layers();
        let mut born = Vec::new();
        let ents = &self.sim.ents;
        let mut creatures: Vec<[f32; 3]> = (ents.brain.iter())
            .filter(|(mob, _)| !ents.dead(**mob))
            .map(|(_, mind)| mind.ai.position(now))
            .collect();
        let bounds = self.config.bounds;
        let open = crate::spawner::OpenGround {
            ground: &ground,
            bounds: &bounds,
        };
        for ((origin, index), _) in waking {
            if self.spawner.awake.len() >= cap || self.sim.mobs_held(false) >= max_mobs {
                break;
            }
            let woken = crate::spawner::Waking {
                seed,
                day,
                creatures: &creatures,
                ground: &open,
                layers,
            };
            let Some(spot) = self.spawner.wake((origin, index), &woken) else {
                continue;
            };
            creatures.push(spot.map(|v| v as f32));
            let Some((resident, _)) = self
                .spawner
                .columns
                .get(&origin)
                .and_then(|column| column.get(index))
                .cloned()
            else {
                continue;
            };
            // Its rank's role, size and tags (a world boss's by its prefab too), and its affixes by
            // its world and home, the same at every waking. Then its zone's tags, always for an
            // official zone. For another zone they come where its biome's rule gives them
            // (`residents` in biomes.yaml).
            let [x, y, z] = resident.home.map(|v| u64::from(v.cast_unsigned()));
            let key = seed ^ crate::worldgen::mix(x ^ (y << 21) ^ (z << 42));
            let own = content.mob_prefab(resident.kind);
            let own: &[String] = own.map_or(&[], |prefab| &prefab.tags);
            let named = |tag: &str| own.iter().any(|own| own.eq_ignore_ascii_case(tag));
            let birth = layers.birth(resident.rank, named(crate::spawner::WORLD_BOSS_TAG), level);
            let mut mob =
                (content.resident_seed(resident.kind, level, birth.role, key)).drawn(birth.scale);
            let zone = ground.zone_at(resident.home[0], resident.home[2]);
            let zone = zone.map(|zone| &ground.recipe().zones[zone]);
            let tagged = |zone: &&crate::worlds::ZoneRecipe| {
                crate::spawner::layered(ground.recipe(), zone)
                    || content.data.biome(zone.biome).residents.zone_tags
            };
            let zone_tags = zone.filter(tagged).map_or(&[][..], |zone| &zone.tags[..]);
            for tag in birth.tags.into_iter().chain(zone_tags.iter().copied()) {
                if !named(tag) && !mob.tags.iter().any(|held| held == tag) {
                    mob.tags.push(tag.to_owned());
                }
            }
            let view = self.born(
                &mob,
                crate::dungeon_runs::stand(spot),
                spot,
                resident.yaw,
                now,
            );
            if let Some(slot) = self
                .spawner
                .columns
                .get_mut(&origin)
                .and_then(|column| column.get_mut(index))
            {
                slot.1 = State::Awake(view.entity);
            }
            self.spawner
                .awake
                .insert(view.entity, (origin, index, None));
            born.push(view);
        }
        if fresh > 0 || !born.is_empty() || !asleep.is_empty() {
            debug!(
                world = %self.world.id,
                populated = fresh,
                woke = born.len(),
                slept = asleep.len(),
                awake = self.spawner.awake.len(),
                "the open ground's residents"
            );
        }
        let due = now + crate::dungeon_runs::ACTIVATE_AFTER;
        self.runs
            .activations
            .extend(born.iter().map(|view| (due, view.entity, false)));
        for view in &born {
            events.extend(self.birth_told(view, now));
        }
        events
    }

    /// Has up to `spawner.populate_per_tick` columns (from tuning.yaml) of the living players'
    /// stream circles laid with their residents ([`crate::spawner::Spawner::lay_ahead`]), ring by
    /// ring across the players, nearest first.
    fn populate_ahead(&mut self) {
        let budget = self.content.data.tuning().spawner.populate_per_tick;
        if budget == 0 || self.adventure_ground().is_none() {
            return;
        }
        let players = self.sim.players.iter();
        let living = players.filter(|(_, player)| player.death.is_none());
        let at = |player: &Player| {
            let [x, _, z] = player.position.to_array();
            column_origin(x.floor() as i32, z.floor() as i32)
        };
        let living = living.map(|(&session, player)| (session, at(player)));
        let laid = &self.spawner.laid_around;
        let due: Vec<(SessionId, [i32; 2])> = living
            .filter(|(s, here)| laid.get(s) != Some(here))
            .collect();
        if due.is_empty() {
            return;
        }
        if self.spawner.circle.is_empty() {
            let radius = self
                .config
                .stream
                .map_or(crate::stream::STREAM_RADIUS, |s| s.radius);
            self.spawner.circle = crate::stream::stream_offsets(radius);
        }
        let mut missing: Vec<[i32; 2]> = Vec::new();
        'rings: for &[dx, dz] in &self.spawner.circle {
            for (_, here) in &due {
                let origin = [here[0] + dx * COLUMN_EDGE, here[1] + dz * COLUMN_EDGE];
                if !self.spawner.columns.contains_key(&origin) && !missing.contains(&origin) {
                    missing.push(origin);
                    if missing.len() == budget {
                        break 'rings;
                    }
                }
            }
        }
        if let Some(lay) = self.lay_of(missing) {
            // The last of them may be on a ground thread: the next call finds whether all are laid.
            self.spawner.lay_ahead(self.generator.columns(), lay);
            return;
        }
        let players = &self.sim.players;
        self.spawner
            .laid_around
            .retain(|session, _| players.contains_key(session));
        self.spawner.laid_around.extend(due);
    }

    /// The laying of those of the columns `origins` that hold no residents yet
    /// ([`crate::spawner::populate`]); `None` for none, and in a club world, whose ground is not an
    /// adventure ground and holds no residents (none in the capture's club worlds).
    fn lay_of(&self, mut origins: Vec<[i32; 2]>) -> Option<crate::spawner::Lay> {
        // A square's columns overlap another's: each is laid once.
        let mut seen = HashSet::new();
        origins.retain(|at| !self.spawner.columns.contains_key(at) && seen.insert(*at));
        if origins.is_empty() || self.world.kind.is_club() {
            return None;
        }
        Some(crate::spawner::Lay {
            origins,
            ground: self.adventure_ground()?,
            content: Arc::clone(&self.content),
            bounds: self.config.bounds,
            spawn: self.generator.spawn().to_array(),
        })
    }

    /// Removes the broken chests whose removal fell due by `now`: a delve's go as its devices go,
    /// sent to the players shown them ([`Instance::remove_device`]).
    fn remove_broken(&mut self, now: Instant) -> Vec<Outgoing> {
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.runs.broken)
            .into_iter()
            .partition(|(at, _, _)| *at <= now);
        self.runs.broken = later;
        due.into_iter()
            .flat_map(|(_, entity, position)| {
                if self.sim.ents.device.contains_key(&entity) {
                    return self.remove_device(entity);
                }
                self.sim.remove_prop(entity);
                self.to_all(&WorldEvent::PropRemoved { entity, position })
            })
            .collect()
    }

    /// The chests broken since the last call ([`Sim::broken`]), whose loot is the caller's to drop:
    /// each one's removal is queued `break_removal` after its break.
    pub(crate) fn take_broken(&mut self) -> Vec<Broken> {
        let removal = self.content.data.tuning().dungeons.break_removal;
        let broken = std::mem::take(&mut self.sim.broken);
        let removals = broken
            .iter()
            .map(|chest| (chest.broke + removal, chest.entity, chest.at));
        self.runs.broken.extend(removals);
        broken
    }

    /// Who shares a quest chest at `at`: in a Shadow Tower run's world every player present,
    /// else every one standing in a placed dungeon that covers it
    /// ([`Instance::players_in_dungeons`]); `None` where neither covers it.
    pub(crate) fn chest_sharers(&self, at: [f32; 3]) -> Option<Vec<SessionId>> {
        if self.pads().is_some_and(|pads| !pads.runs().is_empty()) {
            return Some(self.sim.players.keys().copied().collect());
        }
        let chest = self.dungeons_at(at);
        (!chest.is_empty()).then(|| self.players_in_dungeons(&chest))
    }

    /// The players standing in a placed dungeon of `origins`: who shares its chest, and its clear's
    /// experience.
    pub(crate) fn players_in_dungeons(&self, origins: &[[i32; 3]]) -> Vec<SessionId> {
        let players = self.sim.players.iter();
        let inside = players.filter(|(_, player)| {
            let here = self.dungeons_at(player.position.to_array());
            here.iter().any(|origin| origins.contains(origin))
        });
        inside.map(|(session, _)| *session).collect()
    }

    /// The origins of the placed dungeons whose footprint covers `at`'s column; none off an
    /// adventure ground.
    fn dungeons_at(&self, at: [f32; 3]) -> Vec<[i32; 3]> {
        let Some(ground) = self.adventure_ground() else {
            return Vec::new();
        };
        let (x, z) = (at[0].floor() as i32, at[2].floor() as i32);
        let covering = ground.dungeons_covering(x, z, 0);
        covering.iter().map(|dungeon| dungeon.origin).collect()
    }

    /// Who gets the loot of a chest `by`'s chain broke at `at`: `by`, then the players in play
    /// within `reach` of it, nearest first, of its sharers ([`Instance::chest_sharers`]) where a
    /// dungeon or a run covers it; `most` at most.
    pub(crate) fn chest_looters(
        &self,
        by: SessionId,
        at: [f32; 3],
        (reach, most): (f32, usize),
    ) -> Vec<SessionId> {
        let sharers = self.chest_sharers(at);
        let shares = |session: &SessionId| sharers.as_ref().is_none_or(|all| all.contains(session));
        self.sim.looters(Some(by), at, (reach, most), shares)
    }

    /// The dungeon prop `prop` comes into being at `at` under `id`, drawn by the caller, telling
    /// nobody ([`crate::entities::Birth::Prop`]): its prefab biomes.yaml's, a chest losing
    /// `chest_per_hit` a hit.
    pub(crate) fn spawn_prop(
        &mut self,
        id: EntityId,
        prop: crate::dungeon_runs::RunProp,
        at: [f32; 3],
    ) {
        let data = &self.content.data;
        let prefab = self.content.prefabs.get(data.prop_prefab(prop.prop));
        // A prism's one hit, whatever its prefab's health (born at 1.0); a chest its
        // prefab's.
        let hits = match prop.prop {
            crate::dungeon_runs::Prop::Prism => crate::dark_hearts::PRISM_HITS,
            _ => crate::content::whole_hits(prefab),
        };
        let per_hit = f64::from(data.chest_per_hit());
        let vitals = (prop.prop.breaks() && hits > 0).then_some((f64::from(hits), per_hit));
        let birth = crate::entities::Birth::Prop {
            prefab,
            prop,
            at,
            vitals,
        };
        self.sim.ents.spawn(id, birth);
    }

    /// What a player who comes is shown of the prop `id`: a chest's hits left, 0 for a portal, a
    /// totem's quest. Nothing for a delve device, which its delve's own forms show
    /// ([`crate::delves::events::DelveEvent::Spawn`], the `first_sent` hook).
    pub(crate) fn prop_shown(&self, id: EntityId) -> Option<WorldEvent> {
        let ents = &self.sim.ents;
        let (prop, place) = (ents.prop.get(&id)?, ents.place.get(&id)?);
        if prop.prop.delve_kind().is_some() {
            return None;
        }
        let totem = self.standing(id).map(|(_, totem)| totem.quest);
        let heart = || self.heart_quest(id);
        Some(WorldEvent::PropSpawned {
            entity: id,
            prop: prop.prop,
            position: place.at,
            yaw: place.yaw,
            health: ents.vitals.get(&id).map_or(0, Vitals::hits_left),
            quest: totem.or_else(heart),
            lock: self.lock_of(id).map(Box::new),
        })
    }

    /// [`Instance::prop_shown`] of the prop `id`, then a totem's [`Instance::quest_shown`] or a
    /// Dark Heart's [`Instance::heart_shown`].
    fn shown_with_quest(&self, id: EntityId) -> Vec<WorldEvent> {
        let shown = self.prop_shown(id).into_iter();
        let quest = self.quest_shown(id).into_iter();
        shown.chain(quest).chain(self.heart_shown(id)).collect()
    }

    /// The live props, run by run in their roots' cells' order and each run's in id order (rule 1
    /// of `entities.rs`): the order of their births within a run. A broken chest waiting for its
    /// removal is left out.
    fn props_by_run(&self) -> Vec<(EntityId, crate::dungeon_runs::RunProp)> {
        let ents = &self.sim.ents;
        let live = ents.prop.iter().filter(|&(&id, _)| !ents.dead(id));
        let mut props: Vec<_> = live.map(|(&id, &prop)| (id, prop)).collect();
        props.sort_by_key(|(_, prop)| prop.run);
        props
    }

    /// Returns the activations of the dungeons' mobs due by `now`, for those still kept; each mob's
    /// sheet follows its own activation.
    fn activate_due(&mut self, now: Instant) -> Vec<Outgoing> {
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.runs.activations)
            .into_iter()
            .partition(|(at, ..)| *at <= now);
        self.runs.activations = later;
        let activated: Vec<WorldEvent> = (due.into_iter())
            .filter_map(|(_, mob, fighting)| {
                let mut event = WorldEvent::MobActivated { mob, fighting };
                self.sim.ents.brain.get_mut(&mob)?.sheet.follow(&mut event);
                Some(event)
            })
            .collect();
        self.sim.to_all_each(&activated)
    }

    /// Clears the woken dungeon at `origin` when its boss died, or a run's room once the quest of
    /// its boss spot's skulls has ended ([`crate::skulls`]).
    fn clear_if_won(&mut self, origin: [i32; 3], now: Instant) -> Vec<Outgoing> {
        use crate::dungeon_runs::{Prop, Roster, RunProp, stand};
        let Some(run) = self.runs.runs.get(&origin) else {
            return Vec::new();
        };
        let roster = Roster::of(&run.dungeon, &self.content.data.tuning().dungeons);
        let ended = roster.boss.is_some_and(|at| self.runs.ended.contains(&at));
        let (chest_at, next) = match run.room {
            // Once, after its boss spot's quest has ended (for a Pinnacle, its Titan's quest;
            // crate::skulls).
            Some(_) if self.runs.cleared.contains(&origin) || !ended => return Vec::new(),
            Some(room) => {
                let room = self.pads().and_then(|pads| pads.runs().get(room));
                let next = room.and_then(|room| room.next.clone());
                let exit = self.exit_of_run(run);
                let rewards = |at| room.map_or(stand(at), |room| room.skulls.rewards_at(at));
                (roster.boss.map_or(exit, rewards), next)
            }
            // Once its boss spot's Cursed Skulls ended (crate::skulls), else at its boss's death.
            None if ended && !self.runs.cleared.contains(&origin) => {
                (roster.boss.map_or([0.0; 3], stand), None)
            }
            // Its boss's death settled first, its end after its kill's (Instance::clear_fallen).
            None if (run.boss)
                .is_some_and(|boss| self.sim.mob_deaths.iter().any(|d| d.mob == boss)) =>
            {
                return Vec::new();
            }
            // Its chest stands where its boss was born, wherever that fell.
            None => match self.boss_fell(run.boss, now) {
                Some(fell) => (roster.boss.map_or(fell, stand), None),
                None => return Vec::new(),
            },
        };
        // An adventure dungeon's chest goes at its boss quest's rewards (crate::kill_quests).
        let quest_end = self.end_boss_quest(origin);
        let Some(run) = self.runs.runs.get(&origin) else {
            return Vec::new();
        };
        let chest_at = quest_end
            .as_ref()
            .map_or(chest_at, |(_, granted, _)| *granted);
        let (traps, room, class) = (run.traps.clone(), run.room, run.dungeon.class);
        let run_chest = run.chest;
        let kit = run.dungeon.kit.name.clone();
        let room_run = room.and_then(|room| self.pads()?.runs().get(room));
        // The quest its clear ends, which credits its players (crate::world_quests): an adventure
        // dungeon's boss quest, or a room's boss spot quest.
        let quest = match room_run {
            Some(room_run) => room_run.skulls.name(true).map(str::to_owned),
            None => quest_end.as_ref().and_then(|(name, ..)| name.clone()),
        };
        let chest = run.chest.chest_role();
        let mut props = vec![(run.chest, chest_at, None)];
        if let Some(room_run) = room_run {
            // A run's room: the portals of its clear (crate::pads::RoomRun::portals).
            let portals = room_run.portals.quest.iter();
            props.extend(portals.map(|portal| (portal.prop, portal.at, Some(portal.to))));
        } else if room.is_none() {
            // Its quest portals, each to its next (crate::dungeon_runs::PortalPlan), before its
            // chest.
            let plan = self.portal_plan(&run.dungeon);
            let quest = plan.quest.iter();
            let portals = quest.map(|portal| (portal.prop, portal.at, Some(portal.to)));
            props.splice(0..0, portals);
        }
        self.runs.cleared.insert(origin);
        self.runs.opened.extend(next);
        // Those its clear credits, an adventure dungeon's players in it (a run's room pays its
        // kills' alone).
        let credited: Vec<(SessionId, EntityId)> = if room.is_none() {
            let players = self.players_in_dungeons(&[origin]).into_iter();
            let players = players.filter_map(|session| {
                let player = self.sim.players.get(&session)?.entity;
                Some((session, player))
            });
            players.collect()
        } else {
            Vec::new()
        };
        let zone = crate::worlds::ZoneLevel::clamped(i64::from(self.sim.level));
        let per_kill = self.lair_per_kill();
        let mut events = Vec::new();
        let mut offer = None;
        for (prop, at, partner) in props {
            // Its quest's end and its clear's experience for each player standing in it, which
            // its player-event listeners hear (crate::effects' `listener`), before its chest.
            if prop == run_chest && room.is_none() {
                for &(session, player) in &credited {
                    let done = WorldEvent::QuestCompleted {
                        player,
                        name: quest.clone(),
                        chest,
                    };
                    events.push(Outgoing::new(session, done));
                    events.extend(self.sim.clear_experience(session, zone, class, per_kill));
                }
            }
            let id = self.sim.ids.next();
            let entry = RunProp {
                prop,
                run: crate::dungeon_runs::RunKey::Dungeon(origin),
                partner,
            };
            self.spawn_prop(id, entry, at);
            if prop == Prop::Vault {
                self.lock_vault(id);
            }
            if prop == Prop::InvasionVault {
                self.lock_invasion_vault(id, origin);
                offer = Some(at);
            }
            debug!(world = %self.world.id, ?prop, ?at, "a dungeon's prop");
            if prop.is_portal() {
                events.extend(self.portal_shown(id));
            } else {
                let shown = self.prop_shown(id);
                events.extend(shown.iter().flat_map(|event| self.to_all(event)));
            }
        }
        if let Some(at) = offer {
            events.extend(self.stand_offer(origin, at));
        }
        if let Some((_, _, ended)) = quest_end {
            events.extend(ended);
            events.extend(self.mark_large_end(origin));
        }
        events.extend(self.to_all(&WorldEvent::DungeonsCleared));
        if self.dungeon_clears.len() < CLEARS_KEPT {
            self.dungeon_clears.push((kit, class));
        }
        for (session, player) in credited {
            let done = WorldEvent::DungeonCompleted { player };
            events.push(Outgoing::new(session, done));
            let heard = self.sim.hear_dungeon_done(player, now);
            events.extend(heard.events);
            events.extend(self.run_spawns(heard.spawns, now));
        }
        // A large dungeon's switched traps stay on (seen in the Drowned World: its quest lists
        // none, its end switched none); its gates go.
        let switched = |pos: &BlockPos| {
            let cell = self.cell_at(*pos, false);
            cell.is_some_and(|cell| crate::block_kinds::SWITCHED_TRAPS.contains(&cell.kind))
        };
        let traps: Vec<BlockPos> = if class == crate::dungeons::KitClass::Large {
            traps.into_iter().filter(|pos| !switched(pos)).collect()
        } else {
            traps
        };
        events.extend(self.clear_traps(&traps));
        if let Some(run) = self.runs.runs.get_mut(&origin) {
            run.boss = None;
            debug!(world = %self.world.id, kit = %run.dungeon.kit.name, "a dungeon was cleared");
        }
        // A run's last room, its Pinnacle: the floor is cleared, in the run's time, flawless for
        // each player who did not die since its clock started.
        if let Some((floor, difficulty)) = self.pads().and_then(|pads| pads.cleared_by(room?)) {
            let started = self.runs.started;
            let since = |start| now.saturating_duration_since(start).as_secs_f32();
            let seconds = started.map(since);
            let cleared = WorldEvent::FloorCleared {
                floor,
                difficulty,
                seconds,
                flawless: false,
            };
            for mut out in self.to_all(&cleared) {
                let died = self.sim.players.get(&out.to).and_then(|p| p.died_at);
                if let WorldEvent::FloorCleared { flawless, .. } = &mut out.event {
                    *flawless = died.is_none_or(|died| started.is_some_and(|start| died < start));
                }
                events.push(out);
            }
        }
        // A room's boss spot quest is credited with its clear, after the floor's (stboss:
        // `OnFloorSetCompleted`, then `$Quest_Complete`).
        if room.is_some() {
            events.extend(self.quest_completed(origin, quest.as_deref(), chest));
        }
        events
    }

    /// The woken dungeons whose bosses are among `fallen`, their deaths just settled, cleared now
    /// ([`Instance::clear_if_won`]): an adventure dungeon's end shares its boss's death frame,
    /// after its kill's experience and loot.
    pub(crate) fn clear_fallen(&mut self, fallen: &[EntityId], now: Instant) -> Vec<Outgoing> {
        let runs = self.runs.runs.iter();
        let won = runs.filter(|(_, run)| run.boss.is_some_and(|boss| fallen.contains(&boss)));
        let origins: Vec<[i32; 3]> = won.map(|(&origin, _)| origin).collect();
        let cleared = origins
            .into_iter()
            .map(|origin| self.clear_if_won(origin, now));
        cleared.flatten().collect()
    }

    /// Where what the boss `boss` leaves lies, once it died: `None` while it lives, and for one taken away by
    /// an admin.
    pub(crate) fn boss_fell(&self, boss: Option<EntityId>, now: Instant) -> Option<[f32; 3]> {
        let boss = boss?;
        match self.sim.ents.brain.get(&boss) {
            Some(_) if !self.sim.ents.dead(boss) => None,
            Some(mind) => Some(mind.ai.leaves_at(now)),
            // Gone since its death, or taken away by an admin (then no chest).
            None => {
                let fallen = self.runs.fallen.iter().find(|(mob, _)| *mob == boss);
                fallen.map(|&(_, at)| at)
            }
        }
    }

    /// Whether the dungeon prop `id` is a reward nobody took yet ([`crate::dungeon_runs`]): a chest
    /// with hits left, a vault a member may still open.
    fn unopened(&self, id: EntityId) -> bool {
        use crate::dungeon_runs::Prop;
        match self.sim.ents.prop.get(&id).map(|prop| prop.prop) {
            Some(Prop::Vault | Prop::InvasionVault) => {
                (self.runs.vaults.get(&id)).is_some_and(crate::locks::Vault::waits)
            }
            Some(prop) if prop.is_chest() => self.sim.takes_hits(id),
            _ => false,
        }
    }

    /// Puts the woken dungeon at `origin` to sleep. Its live mobs and its props go, a vault's lock
    /// with them. Its portals and the rewards nobody took yet do not go ([`crate::dungeon_runs`]:
    /// those stay until the world goes, or until taken).
    fn sleep(&mut self, origin: [i32; 3], now: Instant) -> Vec<Outgoing> {
        let Some(run) = self.runs.runs.remove(&origin) else {
            return Vec::new();
        };
        self.sim.unmark(crate::entities::Marked::Run(origin));
        let ours: Vec<EntityId> = self
            .sim
            .ents
            .brain
            .keys()
            .copied()
            .filter(|&mob| run.mobs.contains(&mob) && !self.sim.ents.dead(mob))
            .collect();
        let mut gone = Vec::new();
        for mob in ours {
            if let Some(position) = self.sim.remove_mob(mob, now) {
                gone.push(WorldEvent::MobRemoved { mob, position });
            }
        }
        let props = self.props_by_run().into_iter();
        let props: Vec<(EntityId, _)> = (props.filter(|&(entity, prop)| {
            prop.run == crate::dungeon_runs::RunKey::Dungeon(origin)
                && !prop.prop.is_portal()
                && !self.unopened(entity)
        }))
        .collect();
        for (entity, _) in props {
            self.runs.vaults.remove(&entity);
            if let Some(position) = self.sim.remove_prop(entity) {
                gone.push(WorldEvent::PropRemoved { entity, position });
            }
        }
        // A room's quests go with it; an adventure dungeon's quests stay (crate::kill_quests), and
        // a running wave waits again.
        let totems = run.totems.iter().filter(|_| run.room.is_some());
        let quests = totems.filter(|totem| crate::skulls::unlocked(&run.totems, totem));
        let quests = quests.chain(&run.ended_quests);
        gone.extend(quests.map(|totem| WorldEvent::PropRemoved {
            entity: totem.quest,
            position: crate::dungeon_runs::stand(totem.at),
        }));
        gone.extend(run.heart.as_ref().map(crate::dark_hearts::Heart::gone));
        debug!(world = %self.world.id, kit = %run.dungeon.kit.name, "a dungeon slept");
        let waiting = run
            .totems
            .iter()
            .filter(|totem| run.room.is_none() && totem.wave.is_some());
        let waiting = waiting.flat_map(|totem| {
            let event = crate::skulls::waiting(totem);
            self.column_told(totem.at, &event)
        });
        let mut events: Vec<Outgoing> = waiting.collect();
        events.extend(gone.iter().flat_map(|event| self.to_all(event)));
        let anchored = run
            .totems
            .iter()
            .filter(|totem| totem.skulls.invasion.is_some());
        for totem in anchored {
            events.extend(self.stand_skull_cell(totem.at, None));
        }
        events
    }

    /// Whether the dungeon whose root's plug sits at `origin` was cleared while the world is
    /// loaded ([`crate::dungeon_runs`]).
    #[must_use]
    pub fn dungeon_cleared(&self, origin: [i32; 3]) -> bool {
        self.runs.cleared.contains(&origin)
    }

    /// The dungeons past the world map's first rings that players came near while the world is
    /// loaded, with their hexes, in the order found: the map lists them after
    /// [`crate::AdventureGround::mapped_dungeons`] ([`WorldEvent::DungeonsFound`]).
    #[must_use]
    pub fn found_dungeons(&self) -> &[(crate::zones::Hex, Arc<crate::dungeons::PlacedDungeon>)] {
        &self.runs.found
    }

    /// The props of the woken dungeons and their ended quests, for a player who comes later: the
    /// portals in the columns it holds ([`Instance::portal_shown`]), every other.
    fn show_props(&self, session: SessionId) -> Vec<Outgoing> {
        let shown_to = |&(id, prop): &(EntityId, crate::dungeon_runs::RunProp)| {
            !prop.prop.is_portal() || self.holds_prop(session, id)
        };
        let props = self.props_by_run().into_iter().filter(shown_to);
        let mut shown: Vec<Outgoing> = props
            .flat_map(|(id, _)| self.shown_with_quest(id))
            .chain(self.ended_quests_shown())
            .chain(self.kills_in(|origin| {
                self.has_column(session, BlockPos::new(origin[0], 0, origin[1]))
            }))
            .map(|event| Outgoing::new(session, event))
            .collect();
        // The entry's map lists the first rings alone; the dungeons found since, and the marks
        // of those cleared, come with the whole list again.
        if !self.runs.cleared.is_empty() || !self.runs.found.is_empty() {
            shown.push(Outgoing::new(session, WorldEvent::DungeonsCleared));
        }
        shown
    }

    /// Returns [`WorldEvent::MobActivated`] for each of `mobs` this world still keeps, to each of
    /// `told` still present: per player, the mobs in spawn order.
    pub(crate) fn activate_mobs(&self, mobs: &[EntityId], told: &[SessionId]) -> Vec<Outgoing> {
        let activated: Vec<EntityId> = self
            .sim
            .ents
            .brain
            .keys()
            .copied()
            .filter(|entity| mobs.contains(entity))
            .collect();
        let sights = &self.sim.sights;
        told.iter()
            .copied()
            .filter(|session| self.sim.players.contains_key(session))
            .flat_map(|session| {
                let shown = activated
                    .iter()
                    .filter(move |&&mob| sights.sees(session, mob));
                shown.map(move |&mob| {
                    let event = WorldEvent::MobActivated {
                        mob,
                        fighting: false,
                    };
                    Outgoing::new(session, event)
                })
            })
            .collect()
    }

    /// What a player who comes after its birth is shown at `now` of the live mob `entity`. First
    /// its birth and its activation, and the effects it holds with their entries
    /// ([`crate::effects`]). Then where it is and how it moves, when that is no longer where and
    /// how it was born. Then its AI state when it is not idle, a stunned mob's AI flags and a
    /// fighting shooter's slows. Last, its health when it is hurt and the parts it lost. Nothing
    /// for a mob the world does not keep.
    pub(crate) fn shown_mob(&self, entity: EntityId, now: Instant) -> Vec<WorldEvent> {
        let ents = &self.sim.ents;
        let Some(mind) = ents.brain.get(&entity) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        let mut show = |event| events.push(event);
        // Its spawn carries the mods of the effects it still holds (crate::effects).
        let mut view = mind.view.clone();
        view.mods
            .retain(|(key, _)| mind.sheet.entries().contains_key(key));
        show(WorldEvent::MobSpawned(Box::new(view)));
        show(WorldEvent::MobActivated {
            mob: entity,
            fighting: false,
        });
        // The effects it holds and their entries, before its slows (crate::effects::show).
        for event in self.shown_mob_effects(entity, mind) {
            show(event);
        }
        let position = mind.ai.position(now);
        if mind.ai.moving() || position != mind.view.position {
            show(WorldEvent::MobMoved {
                mob: entity,
                position,
                yaw: mind.ai.yaw(),
                look: mind.ai.look(),
                velocity: mind.ai.velocity(),
            });
        }
        if let Some(state) = mind.ai.shown_state() {
            show(WorldEvent::MobState { mob: entity, state });
        }
        // Its AI flags where they are not its birth's: a stun's bit (its stun
        // and stuneffect came with the effects shown after its activation), a use's
        // `rotate_off`.
        let flags = mind.ai.ai_flags();
        if flags != mind.view.ai_flags {
            show(WorldEvent::MobAiFlags { mob: entity, flags });
        }
        // A fighting shooter's slows, after the chase's state took its walking slow off, each
        // with the sheet's count once it is on, the effects' mods counted (crate::mobs::sheet).
        if let Some((walk, cast)) = mind.ai.shown_slows() {
            if walk.is_some() {
                show(WorldEvent::MobPace {
                    mob: entity,
                    slow: walk,
                    casting: false,
                    size: mind.sheet.size_with(true, false),
                });
            }
            if cast.is_some() {
                show(WorldEvent::MobCast {
                    mob: entity,
                    ability: mind.view.ability,
                    slow: cast,
                    walking: walk.is_some(),
                    size: mind.sheet.size_with(walk.is_some(), true),
                });
            }
        }
        // Its health where it is not its spawn's: hurt, or born with its zone spawn's
        // effects' most.
        let spawned = mind.view.health;
        if let Some(vitals) = ents.vitals.get(&entity).filter(|v| v.now() != spawned) {
            show(WorldEvent::MobHealth {
                mob: entity,
                health: vitals.now(),
            });
        }
        let parts = ents.parts.get(&entity);
        if let Some(lost) = parts.and_then(|parts| parts.shown(entity)) {
            show(lost);
        }
        events
    }

    /// What the player of `session`, who comes after the births, is shown at `now` of each live
    /// mob it is shown (`sight`: those near it at its join). They come in spawn order
    /// ([`Instance::shown_mob`]), each followed by its standing casts. Then come a delve's
    /// devices it is shown ([`Instance::shown_devices`]), the props and the world health bar's
    /// list.
    pub(crate) fn show_mobs(&self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let mut events = Vec::new();
        let ents = &self.sim.ents;
        let shown = (ents.brain.keys().copied())
            .filter(|&id| !ents.dead(id) && self.sim.sights.sees(session, id));
        for mob in shown {
            let mut shown = self.shown_mob(mob, now);
            shown.extend(self.shown_casts(session, mob));
            events.extend(shown.into_iter().map(|event| Outgoing::new(session, event)));
        }
        events.extend(self.shown_devices(session));
        events.extend(self.show_props(session));
        let listed = self.world_health_mobs();
        if !listed.is_empty() {
            events.push(Outgoing::new(
                session,
                WorldEvent::WorldHealthMobs { mobs: listed },
            ));
        }
        events
    }

    /// The live mobs, the dead ones not yet gone among them, whose prefabs are `WorldHealth`, in
    /// spawn order: the world health bar's list.
    fn world_health_mobs(&self) -> Vec<EntityId> {
        let brain = self.sim.ents.brain.iter();
        brain
            .filter(|(_, mind)| mind.world_health)
            .map(|(&mob, _)| mob)
            .collect()
    }

    /// Sends [`WorldEvent::WorldHealthMobs`] to every player present when the list changed since it
    /// was last sent: a birth adds a `WorldHealth` mob, and its removal takes it out (the whole
    /// list each time).
    pub(crate) fn tell_world_health(&mut self) -> Vec<Outgoing> {
        let mobs = self.world_health_mobs();
        if mobs == self.world_health {
            return Vec::new();
        }
        self.world_health.clone_from(&mobs);
        self.to_all(&WorldEvent::WorldHealthMobs { mobs })
    }

    /// Takes every spawned mob away, the dead ones not yet gone among them, and tells every player
    /// present where each was at `now`, after the entities each cast went as at a leave
    /// ([`crate::ability_entities`]). Returns how many there were.
    pub(crate) fn despawn_mobs(&mut self, now: Instant) -> (usize, Vec<Outgoing>) {
        let ids: Vec<EntityId> = self.sim.ents.brain.keys().copied().collect();
        let mut events: Vec<Outgoing> = Vec::new();
        for &mob in &ids {
            events.extend(self.sim.drop_ability_entities_of(mob));
        }
        let mut removed = Vec::new();
        for &mob in &ids {
            if let Some(position) = self.sim.remove_mob(mob, now) {
                removed.push(WorldEvent::MobRemoved { mob, position });
            }
        }
        // To each player those it was shown, player by player.
        let mut told: Vec<Outgoing> = self.sim.to_all_each(&removed);
        told.sort_by_key(|out| out.to);
        events.extend(told);
        events.extend(self.tell_world_health());
        debug!(world = %self.world.id, mobs = ids.len(), "mobs despawned");
        (ids.len(), events)
    }

    /// Kills, for an admin, the live mobs within `reach` blocks of the player of `session` at
    /// `now`, only a dungeon's bosses when `bosses` ([`crate::Registry::kill_mobs`]): each dies as
    /// a hit from the player would kill it ([`Sim::admin_kill`]).
    pub(crate) fn kill_mobs(
        &mut self,
        session: SessionId,
        reach: f32,
        bosses: bool,
        now: Instant,
    ) -> (Vec<crate::KilledMob>, Vec<Outgoing>) {
        let Some(at) = self
            .sim
            .players
            .get(&session)
            .map(|p| p.position.to_array())
        else {
            return (Vec::new(), Vec::new());
        };
        let near: Vec<(EntityId, bool, [f32; 3])> = (self.sim.ents.brain.iter())
            .filter(|(id, _)| !self.sim.ents.dead(**id))
            .map(|(&id, mind)| (id, mind.boss_of.is_some(), mind.ai.position(now)))
            .filter(|&(_, boss, position)| {
                (!bosses || boss) && crate::mobs::distance(at, position) <= reach
            })
            .collect();
        let mut killed = Vec::new();
        let mut events = Vec::new();
        for (mob, boss, position) in near {
            let prefab = (self.sim.ents.spawned.get(&mob))
                .map_or_else(String::new, |own| own.prefab.clone());
            let told = self.sim.admin_kill(mob, session, now);
            if told.is_empty() && !self.sim.ents.dead(mob) {
                continue;
            }
            events.extend(told);
            killed.push(crate::KilledMob {
                entity: mob,
                prefab,
                boss,
                position,
            });
        }
        debug!(world = %self.world.id, killed = killed.len(), "mobs killed by an admin");
        (killed, events)
    }

    // combat (crate::combat)

    /// Sets whether a hit that takes a player to 0 kills it, as by default, or knocks it out
    /// ([`crate::Registry::set_player_death`]), for every hit on a player from now on.
    pub(crate) fn set_deaths(&mut self, on: bool) {
        self.sim.deaths = on;
    }

    /// Sets the client's number of each class ([`crate::Registry::set_class_blocks`]), which a
    /// 0x210's class check reads ([`crate::ability_entities`]).
    pub(crate) fn set_class_numbers(&mut self, numbers: BTreeMap<ClassId, usize>) {
        self.sim.class_numbers = numbers;
    }

    /// A strike of the player of `session` at `now` with the attack `damage` (crate::combat): mobs
    /// in id order with `dice`'s rolls, in PvP the players `sees` accepts, then chests and Cursed
    /// Skulls; one from past [`SHOT_ORIGIN_SLACK`] hits nothing.
    pub(crate) fn strike(
        &mut self,
        session: SessionId,
        strike: Strike,
        (damage, melee): (&DamageInfo, Option<EngineMelee<'_>>),
        now: Instant,
        dice: &mut Dice,
        sees: &dyn Fn(EntityId) -> bool,
    ) -> Result<StrikeOutcome, WorldError> {
        let attacker = self
            .sim
            .players
            .get(&session)
            .ok_or(WorldError::UnknownSession(session))?;
        let (attacker_entity, at) = (attacker.entity, attacker.position.to_array());
        let attacker_class = attacker.class;
        if attacker.death.is_some() {
            debug!(session = %session, "a strike of a dead player; ignored");
            return Ok(StrikeOutcome::default());
        }
        let bonus = self.sim.class_bonus(attacker_class);
        let attacker_stats = CombatStats::of(&attacker.stats).dealing(bonus);
        let strike = match strike {
            Strike::Melee {
                yaw,
                reach,
                ability,
            } => Strike::Melee {
                yaw,
                reach: self.sim.placed(attacker_entity, reach),
                ability,
            },
            other => other,
        };
        // The live mobs and their positions, in id order; none on the players' side.
        let ents = &self.sim.ents;
        let mobs: Vec<(EntityId, [f32; 3])> = ents
            .brain
            .iter()
            .filter(|&(&id, _)| !ents.dead(id) && !ents.players_side(id))
            .map(|(&id, mind)| (id, mind.ai.position(now)))
            .collect();
        // Those near, for the log: where a strike was aimed from and what stood by.
        let near: Vec<(&str, [f32; 3])> = mobs
            .iter()
            .filter(|(_, position)| crate::mobs::distance(at, *position) <= 12.0)
            .map(|(id, position)| (ents.brain[id].view.kind.as_str(), *position))
            .collect();
        trace!(session = %session, ?strike, ?at, ?near, "a strike's reach");
        // And the world's bodies a player's hit takes as a mob (a live plant, crate::live_plants).
        let bodies = (ents.sided.keys())
            .filter(|id| ents.owner.get(id) == Some(&NO_CASTER) && self.sim.is_body(**id))
            .filter_map(|&id| Some((id, ents.place.get(&id)?.at)));
        let mobs: Vec<(EntityId, [f32; 3])> = mobs.into_iter().chain(bodies).collect();
        // In a PvP world, the other players in play the attacker sees are targets too: alive,
        // and done loading the world (`Player::loading`).
        let players: Vec<(EntityId, [f32; 3])> = if self.sim.pvp {
            self.sim
                .players
                .iter()
                .filter(|&(&other, player)| {
                    other != session
                        && player.in_play()
                        && sees(player.entity)
                        && self.sim.rivals(attacker_entity, player.entity)
                })
                .map(|(_, player)| (player.entity, player.position.to_array()))
                .collect()
        } else {
            Vec::new()
        };
        // The props a player's hit takes (`Sim::takes_hits`), in the runs' order
        // (crate::dungeon_runs): a chest with health left, and a run's room's Cursed Skulls not
        // started, which a hit starts (crate::skulls).
        let live_chests: Vec<(EntityId, [f32; 3])> = self
            .props_by_run()
            .into_iter()
            .filter(|&(id, _)| self.sim.takes_hits(id))
            .filter_map(|(id, _)| Some((id, ents.place.get(&id)?.at)))
            .collect();
        let target =
            |&(id, feet): &(EntityId, [f32; 3])| self.sim.target(id, feet, attacker_entity, now);
        let within = |list: &[(EntityId, [f32; 3])], reaches: &dyn Fn(&Target) -> bool| {
            let reached = list.iter().filter(|entry| reaches(&target(entry)));
            reached.map(|(id, _)| *id).collect::<Vec<EntityId>>()
        };
        let (hit, victims, chests) = match strike {
            Strike::Swing { .. } | Strike::Ability | Strike::Melee { .. } => {
                let reaches = |target: &Target| strike_reaches(&strike, at, target);
                (
                    within(&mobs, &reaches),
                    within(&players, &reaches),
                    within(&live_chests, &reaches),
                )
            }
            Strike::Shot { origin, direction } => {
                let [dx, dy, dz] = [origin[0] - at[0], origin[1] - at[1], origin[2] - at[2]];
                if (dx * dx + dy * dy + dz * dz).sqrt() > SHOT_ORIGIN_SLACK {
                    debug!(session = %session, "a shot from away from its shooter; refused");
                    return Ok(StrikeOutcome::default());
                }
                let mob = shot_hits(origin, direction, mobs.iter().map(target));
                let player = shot_hits(origin, direction, players.iter().map(target));
                // A shot stops at the first target along its line, and reaches a chest only when
                // it met no mob or player.
                let (hit, victims) = match (mob, player) {
                    (Some((to_mob, mob)), Some((to_player, _))) if to_mob <= to_player => {
                        (vec![mob], Vec::new())
                    }
                    (_, Some((_, player))) => (Vec::new(), vec![player]),
                    (Some((_, mob)), None) => (vec![mob], Vec::new()),
                    (None, None) => (Vec::new(), Vec::new()),
                };
                let chest = if hit.is_empty() && victims.is_empty() {
                    shot_hits(origin, direction, live_chests.iter().map(target))
                } else {
                    None
                };
                (hit, victims, chest.map(|(_, id)| id).into_iter().collect())
            }
        };
        let kind = HitKind::of(&strike);
        let mut events = Vec::new();
        // A held hit override of the melee's slot type deals its hit in place of the item's,
        // resolved once before any landing, so every target takes it.
        let overridden = (melee.and_then(|melee| melee.slot_type))
            .and_then(|slot| self.sim.hit_override(attacker_entity, slot, damage));
        let damage = overridden.as_ref().map_or(damage, |over| &over.hit);
        let own_hit = overridden.as_ref().or(melee.map(|melee| melee.hit));
        // Each hit's target side is `hits`', on today's path. So a hit of 0 lands as one and type 4
        // stays as it is (crate::combat). But an engine-run melee's takes its class's type, as the
        // exe's both halves do (`FUN_140765e60`, `FUN_1408bfb90`).
        let preferred = preferred_type(&self.content, attacker_class);
        let resolved = melee.and_then(|_| class_preferred(damage, preferred));
        let damage = resolved.as_ref().unwrap_or(damage);
        let dealer = Dealer {
            entity: attacker_entity,
            root: attacker_entity,
            session: Some(session),
            stats: attacker_stats,
            at: Some(at),
            along: None,
            kind,
            preferred,
            path: HitPath::Today,
            by: None,
        };
        let blow = Hit {
            dealer,
            damage: *damage,
            form: HitForm::Direct,
            tags: melee.map_or(&[], |melee| melee.tags),
            spike: false,
        };
        // Today's dealer deals every hit, so each lands; an engine-run melee's then puts on its
        // hit's f16 and f20 as an engine's hit does (`Sim::land_all`); its kills wait for the
        // registry (`Registry::settle_deaths`).
        let reached: Vec<EntityId> = hit.iter().chain(&victims).copied().collect();
        let (sim, blocks) = self.sim_and_blocks();
        events.extend(sim.land_all(
            &blocks,
            (attacker_entity, None),
            (&reached, own_hit),
            (now, 0),
            |sim, target| sim.land(target, &blow, now, Rolls::With(&mut *dice)),
        ));
        // Last the dungeons' props it reached; their landings roll no dice.
        for &chest in &chests {
            if let Some(landing) = self.sim.land(chest, &blow, now, Rolls::With(&mut *dice)) {
                events.extend(landing.events);
            }
        }
        events.extend(self.skulls_struck(now));
        Ok(StrikeOutcome {
            hits: hit.len() + victims.len(),
            events,
        })
    }

    // the tick

    /// The tick at `now` (crate::mobs, crate::combat, crate::wear): mobs, traps ([`crate::traps`]),
    /// ability entities ([`crate::ability_entities`]), healing, regrowth, respawns and
    /// cornerstones, then the interactions ([`crate::abilities`]); timed by
    /// [`Instance::tick_time`].
    pub(crate) fn tick(&mut self, now: Instant) -> Vec<Outgoing> {
        let began = Instant::now();
        let events = self.tick_at(now);
        self.ticks = (self.ticks.0 + 1, self.ticks.1 + began.elapsed());
        events
    }

    fn tick_at(&mut self, now: Instant) -> Vec<Outgoing> {
        self.last_tick = Some(now);
        self.sim.regenerate_players(now);
        // As much room as the last tick took and a little more, so that it seldom moves.
        let mut events = Vec::with_capacity(self.told + self.told / 4);
        events.extend(self.tick_dungeons(now));
        // After the dungeons' look, so that a Pinnacle's wipe takes its dead in its tick.
        events.extend(self.raise_dead(now));
        events.extend(self.tick_spawner(now));
        events.extend(self.tick_critters(now));
        // The dead players' death fires, while their effects are held (crate::effects's `trigger`).
        let mourned = self.sim.tick_deaths(now);
        events.extend(mourned.events);
        events.extend(self.sim.tick_effects(now));
        // That ended what the dead held: their respawns may come (`Instance::respawn`).
        for death in self
            .sim
            .players
            .values_mut()
            .filter_map(|p| p.death.as_mut())
        {
            death.ended = true;
        }
        events.extend(self.sim.tick_fuel(now));
        // The triggers' fires queued since the last tick, then the periodic kinds due, after the
        // ends.
        let mut fired = self.sim.tick_triggers(now);
        fired.spawns.splice(0..0, mourned.spawns);
        events.extend(fired.events);
        // The parts the hits since the last tick took off, with the waves those fires bear, sent
        // after their births (crate::mobs's `parts`).
        let shed = self.sim.shed_parts();
        let periodic = self.sim.tick_periodic(now);
        events.extend(periodic.events);
        let picked = self.sim.tick_pickups(now);
        events.extend(picked.events);
        // The damage over time's ticks and end hits, after the ends.
        let damage = self.sim.tick_damage(now);
        events.extend(damage.events);
        // The mobs and the ability entities move over the world's blocks, borrowed beside the sim;
        // the mobs' step logs under the world, which the sim does not know.
        let mobs_span = debug_span!("mobs", world = %self.world.id);
        let (sim, blocks) = self.sim_and_blocks();
        let fallen = mobs_span.in_scope(|| sim.tick_mobs(&blocks, now, &mut events));
        // After the mobs moved, so that a projectile meets them where they are at this tick.
        // First the spawns that the damage over time's f16 and the fuel tiers' effects asked
        // for. Then the entities' part, which leaves those born at this tick for the next
        // (crate::ability_entities).
        events.extend(sim.run_spawns(&blocks, fired.spawns, now));
        events.extend(shed);
        events.extend(sim.run_spawns(&blocks, periodic.spawns, now));
        events.extend(sim.run_spawns(&blocks, picked.spawns, now));
        events.extend(sim.run_spawns(&blocks, damage.spawns, now));
        let tiered = std::mem::take(&mut sim.fuel.spawns);
        events.extend(sim.run_spawns(&blocks, tiered, now));
        let caught = std::mem::take(&mut sim.effects.spawns);
        events.extend(sim.run_spawns(&blocks, caught, now));
        // The traps' shots, swept at their births over the mobs' current positions (crate::traps).
        events.extend(self.tick_traps(now));
        events.extend(crate::live_plants::tick(self, now));
        let (sim, blocks) = self.sim_and_blocks();
        sim.flights(&blocks, now, &mut events);
        // A dungeon's boss that fell is looked for there ([`Instance::clear_if_won`]).
        self.runs.fallen.extend(fallen);
        events.extend(self.tick_converters(now));
        events.extend(self.tick_walkers(now));
        events.extend(self.tick_town_portals(now));
        events.extend(self.tick_liquids(now));
        // After the effects' ends, so that a copy ended at this tick is given again.
        events.extend(self.tick_wading(now));
        events.extend(self.tick_fishing(now));
        let (sim, blocks) = self.sim_and_blocks();
        events.extend(sim.tick_wearing(&blocks, now));
        events.extend(self.tick_touches(now));
        events.extend(self.tick_mob_spikes(now));
        events.extend(self.tick_vanishing(now));
        events.extend(self.regenerate(now));
        events.extend(self.regrow(now));
        events.extend(self.tick_turf(now));
        events.extend(self.allow_respawns(now));
        events.extend(self.respawn_asked(now));
        events.extend(self.raise_cornerstones(now));
        let present: Vec<SessionId> = self.sim.players.keys().copied().collect();
        events.extend(
            self.loot
                .due(now, &present, &self.content.data.tuning().loot),
        );
        let (sim, blocks) = self.sim_and_blocks();
        events.extend(sim.follow_allies(&blocks, now));
        // After the hits, so that a death ends its interaction.
        events.extend(self.tick_abilities(now));
        // The mobs zone spawns bore activate as a dungeon's do.
        let due = now + crate::dungeon_runs::ACTIVATE_AFTER;
        let born = std::mem::take(&mut self.sim.zone_born).into_iter();
        self.runs
            .activations
            .extend(born.map(|mob| (due, mob, false)));
        // The Cursed Skulls the tick's hits struck start (crate::skulls).
        events.extend(self.skulls_struck(now));
        // The births and removals of the dungeons, the spawner and the deaths due.
        events.extend(self.tell_world_health());
        events.extend(self.sweep_sights(now));
        self.told = events.len();
        events
    }

    /// Updates the dead players' respawn gates at `now` (crate::combat), each sent to that player
    /// alone.
    fn allow_respawns(&mut self, now: Instant) -> Vec<Outgoing> {
        let waits = self.respawn_waits(now);
        let players = self.sim.players.iter();
        let raised = players.filter(|(_, player)| self.sim.in_pinnacle(player.position));
        let raised: BTreeSet<SessionId> = raised.map(|(&session, _)| session).collect();
        let mut told = Vec::new();
        for (&session, player) in &mut self.sim.players {
            let entity = player.entity;
            let death = player.death.as_mut();
            let Some(death) = death.filter(|death| !death.allowed && !raised.contains(&session))
            else {
                continue;
            };
            if !waits.contains(&session) {
                death.allowed = true;
                if death.held {
                    told.push(Outgoing::new(
                        session,
                        WorldEvent::RespawnAllowed { entity },
                    ));
                }
            } else if !death.held {
                death.held = true;
                told.push(Outgoing::new(session, WorldEvent::RespawnHeld { entity }));
            }
        }
        told
    }

    /// The respawns asked before a tick had ended what their dead held. They are carried out at
    /// the end of the tick whose effects' part ended it ([`Instance::respawn`]). One refused by
    /// then (a wave holds it) is dropped, as a refused request is.
    fn respawn_asked(&mut self, now: Instant) -> Vec<Outgoing> {
        let weighed = |death: &Death| death.asked && death.ended;
        let asked: Vec<SessionId> = (self.sim.players.iter())
            .filter(|(_, player)| player.death.as_ref().is_some_and(weighed))
            .map(|(&session, _)| session)
            .collect();
        let mut events = Vec::new();
        for session in asked {
            if let Some(death) = self
                .sim
                .players
                .get_mut(&session)
                .and_then(|p| p.death.as_mut())
            {
                death.asked = false;
            }
            events.extend(self.respawn(session, now).unwrap_or_default());
        }
        events
    }

    /// The players whose respawn would wait at `now`: those a wave holds, a Pinnacle's, and those
    /// dead less than tuning.yaml's `combat.respawn_delay_ms` (0 as the PC server's, seen), in
    /// a delve's world at least its gate (`crate::delves::death::gate`).
    fn respawn_waits(&self, now: Instant) -> BTreeSet<SessionId> {
        let delay = self.content.data.tuning().combat.respawn_delay;
        let delay = crate::delves::death::gate(self).map_or(delay, |gate| gate.max(delay));
        let mut waits = self.held_by_waves();
        for (&session, player) in &self.sim.players {
            let soon = (player.death.as_ref())
                .is_some_and(|death| now.saturating_duration_since(death.at) < delay);
            if soon || self.sim.in_pinnacle(player.position) {
                waits.insert(session);
            }
        }
        waits
    }

    /// The tombstones of the players dead now for `session`'s player, who came after their deaths
    /// ([`WorldEvent::TombstoneShown`]): it is among those told of them from here on.
    pub(crate) fn show_tombstones(&mut self, session: SessionId) -> Vec<Outgoing> {
        let mut shown = Vec::new();
        for player in self.sim.players.values_mut() {
            let victim = player.entity;
            let Some(death) = player.death.as_mut() else {
                continue;
            };
            if let Some((tombstone, told)) = &mut death.tombstone
                && !told.contains(&session)
            {
                told.push(session);
                let event = WorldEvent::TombstoneShown {
                    victim,
                    killer: death.killer,
                    tombstone: *tombstone,
                };
                shown.push(Outgoing::new(session, event));
            }
        }
        shown
    }

    /// Returns the removal of `tombstone`, of `session`'s player, for the players who were sent it
    /// and are still present, except that player, whose own frames carry it
    /// ([`WorldEvent::PlayerRespawned`]), or who left.
    fn tombstone_gone(
        &self,
        session: SessionId,
        tombstone: Option<(crate::Tombstone, Vec<SessionId>)>,
    ) -> Vec<Outgoing> {
        let Some((tombstone, told)) = tombstone else {
            return Vec::new();
        };
        let gone = WorldEvent::TombstoneGone {
            tombstone: tombstone.entity,
            position: tombstone.position,
        };
        let present = told.into_iter().filter(|to| *to != session);
        let present = present.filter(|to| self.sim.players.contains_key(to));
        Outgoing::each(present, &gone).collect()
    }

    /// The respawn of `session`'s dead player (crate::combat) at the world's spawn or its run
    /// room's start. Its worn effects and boosts go on again (`Instance::put_on_worn`,
    /// `Instance::put_on_boosts`) with `combat.respawn_protection`. It's refused while it would
    /// wait ([`Instance::respawn_waits`]), which a death of the tick not yet weighed is asked now.
    pub(crate) fn respawn(
        &mut self,
        session: SessionId,
        now: Instant,
    ) -> Result<Vec<Outgoing>, RespawnRefusal> {
        let player = self.sim.players.get(&session);
        let player = player.ok_or(RespawnRefusal::NotInWorld)?;
        match &player.death {
            None => return Err(RespawnRefusal::Alive),
            Some(death) if !death.allowed && self.respawn_waits(now).contains(&session) => {
                return Err(RespawnRefusal::TooSoon);
            }
            Some(_) => {}
        }
        if !self.sim.ents.vitals.contains_key(&player.entity) {
            return Err(RespawnRefusal::NotInWorld);
        }
        if !player.death.as_ref().is_some_and(|death| death.ended) {
            if let Some(death) = self
                .sim
                .players
                .get_mut(&session)
                .and_then(|p| p.death.as_mut())
            {
                death.asked = true;
            }
            return Ok(Vec::new());
        }
        let player = &self.sim.players[&session];
        // A delve's dead come back at their tier's cleared rooms (`crate::delves::death`).
        let spawn = crate::delves::death::respawn_point(self, session)
            .unwrap_or_else(|| self.sim.comeback(player.entity, player.position));
        let holder = player.entity;
        let mut events = self.live_again(session, Some(spawn), now);
        let content = Arc::clone(self.content());
        let protection = &content.data.tuning().combat.respawn_protection;
        let who = (holder, NO_CASTER, None);
        events.extend(self.apply_effect(who, protection, Via::Applier, now));
        Ok(events)
    }

    /// Brings the dead player of `session` back to life at `spawn` with its maximum health, and
    /// every player present is sent it.
    pub(crate) fn live_again(
        &mut self,
        session: SessionId,
        spawn: Option<Position>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let sim = &mut self.sim;
        let Some(player) = sim.players.get_mut(&session) else {
            return Vec::new();
        };
        let Some(vitals) = sim.ents.vitals.get_mut(&player.entity) else {
            return Vec::new();
        };
        if player.death.is_none() {
            return Vec::new();
        }
        let raised = spawn.is_none();
        let spawn = spawn.unwrap_or(player.position);
        let tombstone = player.death.take().and_then(|death| death.tombstone);
        player.regen_at = None;
        *vitals = Vitals::full(vitals.max);
        player.position = spawn;
        // It is placed at the spawn: a throw there carries nothing of its last run, and it is out
        // of any liquid, whose effect its death ended (crate::liquids).
        player.velocity = [0.0; 3];
        player.moved_at = None;
        let was = std::mem::take(&mut player.liquid);
        player.wading = crate::liquids::Wading::default();
        let entity = player.entity;
        let event = WorldEvent::PlayerRespawned {
            entity,
            health: vitals.max,
            spawn,
            raised,
            tombstone: tombstone.as_ref().map(|(tombstone, _)| *tombstone),
        };
        debug!(player = %entity, raised, "a dead player respawned at the spawn");
        let mut events = self.to_all(&event);
        // Its tombstone goes with it (1/1, in the frame of its teleport), and its 0x26 is
        // reset where it died in a liquid (1/1, a lava death; trvd sends it to every player).
        events.extend(self.tombstone_gone(session, tombstone));
        if was != Liquid::default() {
            let now = Liquid::default();
            events.extend(self.to_all(&WorldEvent::LiquidChanged {
                player: entity,
                was,
                now,
            }));
        }
        // Its worn items go on again, their slot cooldowns started by none (`put_on_worn`).
        events.extend(self.put_on_worn(session, |_| true, false, now));
        events.extend(self.put_on_boosts(session, now));
        events.extend(self.put_on_bait(session, now));
        events.extend(self.put_on_calendar(session, now));
        events.extend(self.put_on_rested(session, now));
        events.extend(self.rewear_zone(session, now));
        events.extend(crate::delves::mods::came_back(self, session, now));
        events
    }
}

impl Sim {
    /// Every player's health brought up to `now` by its regeneration ([`Player::regenerate`]),
    /// first in the tick, so that the time since the last counts the stats it had: a change this
    /// tick makes reaches the client at `now`.
    fn regenerate_players(&mut self, now: Instant) {
        for player in self.players.values_mut() {
            if let Some(vitals) = self.ents.vitals.get_mut(&player.entity) {
                player.regenerate(vitals, now);
            }
        }
    }

    /// The mobs' part of the tick over `blocks` ([`Sim::summons_leave`], [`Sim::mob_born`]): every
    /// mob thinks in spawn order with the players where they are at the tick's start, then shots
    /// ([`Sim::mob_shot`]), removals and swings, as the brain store's two walks need. What it
    /// tells goes after `events`; the dead mobs gone are given back, with where what each leaves
    /// lies ([`crate::mobs::Brain::leaves_at`]).
    fn tick_mobs(
        &mut self,
        blocks: &Blocks,
        now: Instant,
        events: &mut Vec<Outgoing>,
    ) -> Vec<(EntityId, [f32; 3])> {
        self.walks.tick();
        self.taken.retain(|_, (until, _)| now < *until);
        if self.ents.brain.is_empty() {
            return Vec::new();
        }
        events.extend(self.summons_leave(now));
        events.extend(self.born_health(now));
        let (players, lured) = self.quarry();
        // Whom each brain that looks for a target at this tick may take, the first valid
        // (Sim::first_valid); one whose walk waits makes no offer.
        let brains: Vec<EntityId> = self.ents.brain.keys().copied().collect();
        for &id in &brains {
            let Some(mind) = self.ents.brain.get_mut(&id) else {
                continue;
            };
            mind.ai.lure(&lured);
            let Some(radius) = mind.ai.picks(now) else {
                continue;
            };
            let candidates = mind.ai.candidates(now, radius, &players);
            if let Ok(pick) = self.first_valid(blocks, id, candidates, now)
                && let Some(mind) = self.ents.brain.get_mut(&id)
            {
                mind.ai.offer(now, pick);
            }
        }
        // Each chaser's path, where due (Sim::route).
        self.route(blocks, &brains, now);
        let taunters = self.taunters(&players);
        let pulls = self.pulls(now);
        // The allies that stand still: slower than the allies' `speed_step` on the ground plane.
        let step = self.content.data.tuning().allies.speed_step;
        let standing: BTreeSet<EntityId> = self
            .players
            .values()
            .filter(|player| player.velocity[0].hypot(player.velocity[2]) <= step)
            .map(|player| player.entity)
            .collect();
        let sessions: Vec<SessionId> = self.players.keys().copied().collect();
        // The mobs that chase each player at the tick's start, in spawn order, which is the order
        // of their entity ids: each gets its place around the player (crate::mobs::surround_offset).
        let mut chasers: BTreeMap<EntityId, Vec<EntityId>> = BTreeMap::new();
        for (&id, mind) in &self.ents.brain {
            if let Some(target) = mind.ai.target() {
                chasers.entry(target).or_default().push(id);
            }
        }
        // Each mob of phases moves on first (crate::mobs::BossWay), so that its sequences'
        // conditions, below, see its phase.
        let ways: Vec<(EntityId, Vec<bool>)> = self
            .ents
            .brain
            .iter()
            .filter_map(|(&id, mind)| {
                let ways = mind.ai.phase_ways()?.iter();
                let holds = ways.map(|way| {
                    (way.condition.as_ref()).is_some_and(|condition| self.meets(id, condition, now))
                });
                Some((id, holds.collect()))
            })
            .collect();
        for (id, holds) in ways {
            if let Some(mind) = self.ents.brain.get_mut(&id)
                && let Some(phase) = mind.ai.step_phase(now, &holds)
            {
                debug!(kind = %mind.view.kind, phase, "a mob's phase");
            }
        }
        // Which of its sequences' conditions hold, for each mob that draws them (`Sim::meets`),
        // with their gates of no shape (`Sim::aim_gate`), where their shapes are
        // (`Sim::gate_anchors`) and their target.
        let holds: Vec<(EntityId, Vec<bool>, _, _)> = self
            .ents
            .brain
            .iter()
            .filter_map(|(&id, mind)| {
                let Some(plan) = mind.ai.plan() else {
                    let moves = mind.ai.moves();
                    if moves.is_empty() {
                        return None;
                    }
                    let gate = |mv: &crate::mobs::BossMove| {
                        let used = mind.uses.ability(usize::from(mv.slot));
                        used.is_none_or(|used| self.gate(blocks, id, used, now))
                    };
                    let gates = match mind.ai.target() {
                        Some(_) => moves.iter().map(gate).collect(),
                        None => Vec::new(),
                    };
                    return Some((id, gates, Vec::new(), None));
                };
                if plan.roster && mind.ai.target().is_none() {
                    return Some((id, Vec::new(), Vec::new(), None));
                }
                let sequences = &plan.sequences;
                let holds = sequences.iter().map(|sequence| {
                    let condition = sequence.condition.as_ref();
                    let first = sequence.first.as_deref();
                    condition.is_none_or(|condition| self.meets(id, condition, now))
                        && (first.and_then(|first| self.content.prefabs.get(first)))
                            .is_none_or(|used| self.aim_gate(blocks, id, used, now))
                });
                let foe = mind.ai.target().and_then(|foe| {
                    let feet = self.at(foe, now)?;
                    Some(self.target(foe, feet, id, now))
                });
                Some((id, holds.collect(), self.gate_anchors(id, now), foe))
            })
            .collect();
        for (id, holds, gates, foe) in holds {
            if let Some(mind) = self.ents.brain.get_mut(&id) {
                mind.ai.hold(holds);
                mind.ai.gates(gates, foe);
            }
        }
        // Whether the gate of each shooter's due shot finds its target (`Sim::gate`).
        let sighted: Vec<(EntityId, bool)> = (self.ents.brain.iter())
            .filter_map(|(&id, mind)| {
                let ability = mind.ai.shot_due(now, self.at(mind.ai.target()?, now)?)?;
                Some((id, self.gate(blocks, id, ability, now)))
            })
            .collect();
        for (id, open) in sighted {
            if let Some(mind) = self.ents.brain.get_mut(&id) {
                mind.ai.sight(now, open);
            }
        }
        let mut told = Vec::new();
        let mut hits = Vec::new();
        let mut shots = Vec::new();
        let mut fires = Vec::new();
        let mut falls = Vec::new();
        // The state changes, for the delve f11 triggers (`Sim::hear_states`).
        let mut states = Vec::new();
        let surround = self.content.data.tuning().ai.surround_radius;
        let steer_transforms = self.content.data.tuning().ai.transform_on_steer;
        // The positions of the live crowding mobs, the neighbours a crowding mob counts
        // (`FUN_14077b610`: by their own f16, none an enemy, the mobs all one side;
        // crate::mobs::crowding), grouped by the crowd-radius square they are in. A crowding mob
        // looks only at the squares around its own, in spawn order as before, so its push is the
        // same.
        let live: Vec<(EntityId, [f32; 3])> = (self.ents.brain.iter())
            .filter(|(_, mind)| mind.ai.crowds())
            .map(|(&id, mind)| (id, mind.ai.position(now)))
            .collect();
        let crowding = self.ents.brain.values().any(|mind| mind.ai.crowds());
        let squares = crate::mobs::CrowdSquares::new(if crowding { &live[..] } else { &[] });
        for (&entity, mind) in &mut self.ents.brain {
            if mind.ai.crowds() {
                let near = squares.near(mind.ai.position(now)).map(|index| live[index]);
                let others = near.filter(|&(id, _)| id != entity);
                mind.ai.crowd(now, others.map(|(_, at)| at));
            }
            let place = mind.ai.target().and_then(|target| {
                let together = chasers.get(&target)?;
                let index = together.iter().position(|&other| other == entity)?;
                crate::mobs::surround_offset(index, together.len(), surround)
            });
            mind.ai.surround(place);
            let stands = mind
                .ai
                .target()
                .is_some_and(|target| standing.contains(&target));
            mind.ai.target_stands(stands);
            mind.ai.lure(&lured);
            mind.ai.taunt(taunters.get(&entity).copied());
            mind.ai
                .pull(pulls.get(&entity).copied().unwrap_or_default());
            // A mob healing at home regenerates its `HealingState`'s HealthRegen, a tenth of it a
            // second (`FUN_1408c2810`). It idles once whole, the first tick its health is full.
            if let Some(since) = mind.healed_at.filter(|_| mind.ai.healing())
                && let Some(vitals) = self.ents.vitals.get_mut(&entity)
                && vitals.alive()
            {
                let seconds = now.saturating_duration_since(since).as_secs_f64();
                let health = vitals.regen(crate::mobs::HEAL_SHARE * seconds * mind.heal_factor());
                mind.healed_at = Some(now);
                if health >= vitals.max {
                    mind.healed_at = None;
                    mind.ai.healed(now);
                    let mut event = WorldEvent::MobHealed {
                        mob: entity,
                        health,
                        size: 0,
                    };
                    mind.sheet.follow(&mut event);
                    told.push(event);
                }
            }
            for act in mind.ai.think(now, &players, blocks) {
                // A `meleeBoss`'s today's move turns and paces as its state plays.
                if let Act::Swing { slot, .. } = act
                    && mind.ai.plan().is_some()
                {
                    mind.play_use(usize::from(slot), now, &self.content.prefabs, false);
                }
                let mut event = match act {
                    Act::Hit { target, power } => {
                        hits.push((entity, target, power));
                        continue;
                    }
                    Act::Shoot { from, velocity } => {
                        shots.push((entity, from, velocity));
                        continue;
                    }
                    Act::Fire { slot } => {
                        fires.push((entity, usize::from(slot)));
                        continue;
                    }
                    Act::Move { .. }
                    | Act::Turn { .. }
                    | Act::Velocity { .. }
                    | Act::Push { .. }
                    | Act::Position { .. }
                    | Act::Placed { .. } => match act.motion(entity) {
                        Some(event) => steered(event, steer_transforms),
                        None => continue,
                    },
                    Act::Pace { slow, casting } => WorldEvent::MobPace {
                        mob: entity,
                        slow,
                        casting,
                        // The sheet's follow, below, writes it.
                        size: 0,
                    },
                    Act::Cast { slow, walking } => WorldEvent::MobCast {
                        mob: entity,
                        ability: mind.view.ability,
                        slow,
                        walking,
                        // The sheet's follow, below, writes it.
                        size: 0,
                    },
                    Act::State(state) => {
                        // An aggro ends a heal, its entry off first.
                        if mind.healed_at.take().is_some() {
                            let mut event = WorldEvent::MobHealing {
                                mob: entity,
                                regen: None,
                                size: 0,
                            };
                            mind.sheet.follow(&mut event);
                            told.push(event);
                        }
                        states.push((entity, state));
                        WorldEvent::MobState { mob: entity, state }
                    }
                    Act::Swing { target, slot } if slot > 0 => {
                        debug!(
                            kind = %mind.view.kind,
                            slot,
                            at = ?mind.ai.position(now),
                            "a mob's move"
                        );
                        WorldEvent::MobAttack {
                            mob: entity,
                            target,
                            slot,
                            touch: mind.first_use(slot, &self.content.prefabs),
                        }
                    }
                    Act::Swing { target, slot } => WorldEvent::MobAttack {
                        mob: entity,
                        target,
                        slot,
                        touch: mind.first_use(slot, &self.content.prefabs),
                    },
                    Act::Use { target, slot } => {
                        mind.begin_use(usize::from(slot), now, &self.content.prefabs);
                        WorldEvent::MobAttack {
                            mob: entity,
                            target: target.unwrap_or(entity),
                            slot,
                            touch: mind.first_use(slot, &self.content.prefabs),
                        }
                    }
                    // Told where its prefab holds the cooldowns' component, as a walker's, its
                    // path lowercase (103-463 capture).
                    Act::Cooled { slot } => {
                        let spawned = self.ents.spawned.get(&entity);
                        let prefab =
                            spawned.and_then(|spawned| self.content.prefabs.get(&spawned.prefab));
                        let tells = prefab.is_some_and(|prefab| prefab.has(COOLDOWN_COMPONENT));
                        let Some(path) = mind.uses.ability(usize::from(slot)).filter(|_| tells)
                        else {
                            continue;
                        };
                        WorldEvent::MobCooled {
                            mob: entity,
                            path: prefab_key(path),
                            effect: false,
                            silent: false,
                        }
                    }
                    Act::Fell => {
                        falls.push(entity);
                        continue;
                    }
                    // Home, it heals by its `HealingState`: twice its most on
                    // HealthRegen.
                    Act::Home => {
                        let Some(vitals) = self.ents.vitals.get(&entity) else {
                            continue;
                        };
                        mind.healed_at = Some(now);
                        WorldEvent::MobHealing {
                            mob: entity,
                            regen: Some((crate::mobs::HEAL_REGEN * vitals.max) as f32),
                            size: 0,
                        }
                    }
                };
                // Its sheet follows the slows its players are sent, and a slow's event takes the
                // sheet's count at that point (crate::mobs::sheet).
                mind.sheet.follow(&mut event);
                told.push(event);
            }
            // Its effects' apply cooldowns that ended, sent as its abilities' are
            // (`WorldEvent::MobCooled`).
            let mut cooled = Vec::new();
            mind.cooling.retain(|path, until| {
                let over = *until <= now;
                if over {
                    cooled.push(path.clone());
                }
                !over
            });
            let spawned = self.ents.spawned.get(&entity);
            let prefab = spawned.and_then(|spawned| self.content.prefabs.get(&spawned.prefab));
            if prefab.is_some_and(|prefab| prefab.has(COOLDOWN_COMPONENT)) {
                let prefabs = &self.content.prefabs;
                told.extend(cooled.into_iter().map(|path| {
                    let tags = prefabs.get(&path).map_or(&[][..], |found| &found.tags);
                    WorldEvent::MobCooled {
                        mob: entity,
                        silent: has_tag(tags, SILENT),
                        path,
                        effect: true,
                    }
                }));
            }
        }
        told.iter().for_each(|event| self.tell(event, events));
        for mob in falls {
            events.extend(self.mob_falls(mob, now));
        }
        // What their states reached since (crate::mobs's `played`).
        events.extend(self.play_mobs(blocks, now));
        for shot in shots {
            events.extend(self.mob_shot(blocks, shot, now));
        }
        for fire in fires {
            events.extend(self.fallback_fire(blocks, fire, now));
        }
        self.hear_states(states);
        // The live mobs' uses under way on the engine (`crate::ability_entities`).
        let using: Vec<EntityId> = self
            .ents
            .brain
            .iter()
            .filter(|(_, mind)| mind.uses.busy() && !mind.ai.dead())
            .map(|(&id, _)| id)
            .collect();
        for mob in using {
            events.extend(self.swing_on(blocks, mob, now));
        }
        // Their boss modifications' parts due (crate::mobs::affixes).
        events.extend(self.tick_affixes(blocks, now));
        let mut removed = Vec::new();
        let mut fallen = Vec::new();
        let due: Vec<EntityId> = self
            .ents
            .brain
            .iter()
            .filter(|(_, mind)| mind.remove_at.is_some_and(|at| at <= now))
            .map(|(&id, _)| id)
            .collect();
        for mob in due {
            let left = (self.ents.brain.get(&mob)).map(|mind| mind.ai.leaves_at(now));
            let Some(position) = self.remove_mob(mob, now) else {
                continue;
            };
            removed.push(WorldEvent::MobRemoved { mob, position });
            fallen.push((mob, left.unwrap_or(position)));
        }
        (removed.iter()).for_each(|event| self.tell(event, events));
        for (mob, target, power) in hits {
            events.extend(self.mob_hits(&sessions, mob, target, power, now));
        }
        fallen
    }

    /// Lands the swing of the mob `mob` on the player entity `target`, or on a minion the mobs
    /// fight ([`Sim::fought`]; crate::combat): [`crate::mobs::MobSeed::swing`] through the client's
    /// formula with the mob's stats and the target's, after the target's shields.
    pub(crate) fn mob_hits(
        &mut self,
        sessions: &[SessionId],
        mob: EntityId,
        target: EntityId,
        power: f32,
        now: Instant,
    ) -> Vec<Outgoing> {
        let attacker = self
            .ents
            .brain
            .get(&mob)
            .zip(self.combat_stats(mob))
            .map(|(mind, stats)| (mind.ai.position(now), stats, mind.swing));
        let Some((from, mob_stats, mut swing)) = attacker else {
            return Vec::new();
        };
        // A boss's move trvd lands hits with its power times the boss's swing
        // (crate::mobs::BossMove).
        if power.is_finite() && power > 0.0 && (power - 1.0).abs() > f32::EPSILON {
            swing.health_share *= power;
            swing.factor *= power;
            {
                swing.flat = (swing.flat as f32 * power) as i64;
            }
        }
        let in_play = self.ents.session.get(&target).is_some_and(|session| {
            sessions.contains(session) && self.players.get(session).is_some_and(Player::in_play)
        });
        if !in_play && !self.fought(target) {
            return Vec::new();
        }
        // A swing on a minion by a mob without a damage stat (a seed of base stats) takes at least
        // 1; any other carries the mob's damage stat (6 at level 0, seen). The exe's swing
        // deals the mob's damage stat; the floor of 1 is trvd's.
        let most = self
            .ents
            .vitals
            .get(&target)
            .map_or(0.0, |vitals| vitals.max);
        let stat = mob_stats.damage_stat(&swing).unwrap_or(0.0) * swing.factor;
        if !in_play && stat <= 0.0 && most * f64::from(swing.health_share) < 1.0 {
            swing.flat = swing.flat.max(1);
        }
        // Its hit's target side is `hits`', on today's path (crate::combat).
        let dealer = Dealer {
            entity: mob,
            root: mob,
            session: None,
            stats: mob_stats,
            at: Some(from),
            along: None,
            kind: HitKind::Mob,
            preferred: PreferredType::Classless,
            path: HitPath::Today,
            by: None,
        };
        let blow = Hit {
            dealer,
            damage: swing,
            form: HitForm::Direct,
            tags: &[],
            spike: false,
        };
        // The mob's swing through the client's formula with its stats and the player's: a mob rolls
        // no critical or double hit. Today's dealer deals every hit.
        self.land(target, &blow, now, Rolls::Never)
            .map(|landing| landing.events)
            .unwrap_or_default()
    }
}

impl Instance {
    /// Regenerates every living player's health from its last tick, hit or heal to `now`, as its
    /// client predicts it. That is [`Sim::regenerate_players`] at the tick's start,
    /// `Sim::wound`, `Sim::heal`, and here for what the tick did. So each update lands where the
    /// client already is.
    fn regenerate(&mut self, now: Instant) -> Vec<Outgoing> {
        let period = self.content.data.tuning().combat.regen_period;
        let mut told = Vec::new();
        let sim = &mut self.sim;
        for player in sim.players.values_mut() {
            player.energy(now);
            let Some(vitals) = sim.ents.vitals.get_mut(&player.entity) else {
                continue;
            };
            player.regenerate(vitals, now);
            if player.regen_at.is_some_and(|at| at > now) {
                continue;
            }
            player.regen_at = Some(now + period);
            if std::mem::take(&mut player.regen_untold) {
                told.push(WorldEvent::HealthRegenerated {
                    entity: player.entity,
                    health: vitals.now(),
                    full: vitals.now() >= vitals.max,
                });
            }
        }
        told.iter()
            .flat_map(|event| Outgoing::each(self.sessions(), event))
            .collect()
    }

    /// Heals worn blocks not hit or healed for `wear.regrow_after_ms` (from tuning.yaml) by a step
    /// (`wear.regrow_share` of their maximum; [`crate::wear`]), in position order, and sends the
    /// result to every player present.
    fn regrow(&mut self, now: Instant) -> Vec<Outgoing> {
        let wear = self.content.data.tuning().wear;
        let due = self
            .sim
            .wear
            .regrown(now, wear.regrow_after, wear.regrow_share);
        self.sim
            .players
            .keys()
            .flat_map(|&to| {
                due.iter().map(move |&(pos, damage)| {
                    Outgoing::new(to, WorldEvent::BlockRegrown { pos, damage })
                })
            })
            .collect()
    }

    /// The client of the player of `session` has loaded the world: from now on mobs may fight
    /// it ([`Player::in_play`]). Whether it was still loading.
    pub(crate) fn client_loaded(&mut self, session: SessionId) -> Result<bool, WorldError> {
        let player = self
            .sim
            .players
            .get_mut(&session)
            .ok_or(WorldError::UnknownSession(session))?;
        Ok(std::mem::replace(&mut player.loading, false))
    }

    // block wear (crate::wear)

    /// A hit of `damage` at `now` on the block at `pos`, whose maximum health is `max`: the damage
    /// it does, at most what the block has left.
    pub(crate) fn wear_block(&mut self, pos: BlockPos, max: u32, damage: u32, now: Instant) -> u32 {
        self.sim.wear.hit(pos, max, damage, now)
    }

    /// The block at `pos` was placed or taken away: its wear ends without a regrowth.
    pub(crate) fn forget_wear(&mut self, pos: BlockPos) {
        self.sim.wear.forget(pos);
    }

    /// The maximum health of the block at `pos` when the client lets the block tool `tool` in the
    /// hands of the player entity `hitter` hit it ([`Blocks::tool_max_health`]).
    fn tool_max_health(&self, pos: BlockPos, hitter: EntityId, tool: BlockTool) -> Option<u32> {
        self.blocks().tool_max_health(pos, hitter, tool)
    }

    /// `events` to every player present, player by player, each player's in their order.
    fn each_to_all(&self, events: &[WorldEvent]) -> Vec<Outgoing> {
        self.sim
            .players
            .keys()
            .flat_map(|&to| {
                events
                    .iter()
                    .map(move |event| Outgoing::new(to, event.clone()))
            })
            .collect()
    }

    /// The player entity and the account of the player of `session`.
    fn hitter(&self, session: SessionId) -> Result<(EntityId, AccountId), WorldError> {
        self.sim
            .players
            .get(&session)
            .map(|player| (player.entity, player.account))
            .ok_or(WorldError::UnknownSession(session))
    }

    /// One hit of the block tool `tool` at `now` by the player of `session` on the blocks at
    /// `positions` (crate::wear). Those on a cell without a placed object that the client's gates
    /// let it hit ([`Instance::tool_max_health`], and a club's world's policy) wear down against
    /// their kinds' maxima.
    pub(crate) fn hit_blocks(
        &mut self,
        session: SessionId,
        positions: &[BlockPos],
        tool: BlockTool,
        now: Instant,
    ) -> Result<ToolHits, WorldError> {
        let (hitter, account) = self.hitter(session)?;
        // In a club's world its policy is the client's gate too (crate::guard::ClubAccess).
        let club = self.club_access();
        let cause = EditCause::Damage(tool.damage_type);
        // What the client's gates let the tool hit, and the maximum of each; the wear changes
        // neither, so they are read before the hits are kept.
        let targets: Vec<(BlockPos, u32)> = positions
            .iter()
            .copied()
            .filter(|&pos| self.object_at(pos).is_none() && !self.block_at(pos).is_air())
            .filter(|&pos| club.is_none_or(|club| club.allows(account, pos, cause)))
            .filter_map(|pos| Some((pos, self.tool_max_health(pos, hitter, tool)?)))
            .collect();
        let mut hits = Vec::new();
        let mut worn_out = Vec::new();
        for (pos, max) in targets {
            let Some((hit, worn)) = self.sim.wear.strike(pos, max, tool, hitter, now) else {
                continue;
            };
            hits.push(hit);
            if worn {
                worn_out.push(pos);
            }
        }
        Ok(ToolHits {
            events: self.each_to_all(&hits),
            worn_out,
        })
    }

    /// One hit of an attack of `tool`'s power and damage at `now` by the player of `session` on
    /// the blocks `reach` reaches from its feet (crate::attack). It hits those on a cell without
    /// a placed object whose block the world holds and the client's gates let it hit, as
    /// [`Instance::hit_blocks`] decides them. A dead player hits nothing.
    pub(crate) fn attack_blocks(
        &mut self,
        session: SessionId,
        reach: AttackReach,
        tool: BlockTool,
        now: Instant,
    ) -> Result<ToolHits, WorldError> {
        let player = self
            .sim
            .players
            .get(&session)
            .ok_or(WorldError::UnknownSession(session))?;
        if player.death.is_some() {
            return Ok(ToolHits::default());
        }
        // A converter acts only in the world types its lists let in (`FUN_140623930`): the
        // destroyers in club worlds alone, the harvester everywhere but there.
        if let AttackReach::Converter { converter, .. } = &reach {
            let world = self.sim.world_type;
            if !crate::requirements::world_type_allows(
                &converter.allowed,
                &converter.refused,
                world,
            ) {
                return Ok(ToolHits::default());
            }
        }
        let reach = match reach {
            AttackReach::Melee { yaw, reach } => AttackReach::Melee {
                yaw,
                reach: self.sim.placed(player.entity, reach),
            },
            other => other,
        };
        let feet = player.position;
        let open = self.is_open();
        let standing =
            |pos: BlockPos| self.object_at(pos).is_none() && !self.block_at(pos).is_air();
        let positions = attack::cells(
            &reach,
            feet,
            |pos| standing(pos) && self.cell_at(pos, open).is_some_and(|cell| cell.is_solid()),
            |pos| {
                let AttackReach::Converter { converter, .. } = &reach else {
                    return false;
                };
                // The filter first: it lets few cells through, and the rest asks the ground again.
                let cell = self.cell_at(pos, open);
                cell.is_some_and(|cell| attack::converts(converter, cell.kind, cell.data))
                    && standing(pos)
            },
        );
        debug!(world = %self.world.id, ?reach, cells = positions.len(), "an attack's cells");
        self.hit_blocks(session, &positions, tool, now)
    }

    /// One hit of the block tool `tool` at `now` by the player of `session` on the placed objects
    /// standing on `positions`. It hits those it may take (its own, or any when `takes_any`).
    /// Each wears down against the maximum of the cell it holds (crate::objects,
    /// [`block_kinds::max_health`]). Else it wears against tuning.yaml's `wear.object_max_health`
    /// (crate::wear).
    pub(crate) fn hit_objects(
        &mut self,
        session: SessionId,
        positions: &[BlockPos],
        tool: BlockTool,
        takes_any: bool,
        now: Instant,
    ) -> Result<ToolHits, WorldError> {
        let (hitter, account) = self.hitter(session)?;
        let mut hits = Vec::new();
        let mut worn_out = Vec::new();
        for &pos in positions {
            let takes = self
                .object_at(pos)
                .is_some_and(|object| takes_any || object.owner == Some(account));
            if !takes {
                continue;
            }
            // The maximum of the cell it holds, as the client wears it (crate::objects); an
            // object without one tuning.yaml's.
            let max = self
                .anchors
                .get(&pos)
                .map_or(self.content.data.tuning().wear.object_max_health, |cell| {
                    block_kinds::max_health(cell.kind, block_kinds::variant(cell.data))
                });
            let amount = self.sim.wear.hit(pos, max, tool.damage, now);
            if self.sim.wear.damage(pos) >= max {
                worn_out.push(pos);
            }
            if amount > 0 {
                hits.push(WorldEvent::BlockDamaged {
                    pos,
                    amount,
                    power: tool.power,
                    hitter,
                });
            }
        }
        Ok(ToolHits {
            events: self.each_to_all(&hits),
            worn_out,
        })
    }

    /// The block tool of `tool`'s power in the hands of the player of `session` takes the block at
    /// `pos` away (crate::wear). The edit goes to air. When it applies, the rest of the block's
    /// health goes as one last hit for every player present. Then the end of its wear. A block the
    /// client's gates keep from the tool stays, whatever the client confirms.
    pub(crate) fn break_block(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        tool: BlockTool,
    ) -> Result<EditApplied, WorldError> {
        let (hitter, account) = self.hitter(session)?;
        let cause = EditCause::Damage(tool.damage_type);
        // What the block has left, while it is still there.
        let rest = self
            .tool_max_health(pos, hitter, tool)
            .map(|max| max.saturating_sub(self.sim.wear.damage(pos)));
        if rest.is_none() && !self.block_at(pos).is_air() {
            // The edit's own refusal says more, where there is one.
            let permit = guard::authorize_block(&self.rules(), account, pos, cause);
            let reason = permit.err().unwrap_or(RejectReason::Unbreakable);
            return Err(self.object_rejection(pos, reason));
        }
        let applied = self.edit(session, pos, Block::Air, cause)?;
        if applied.change.is_none() {
            return Ok(applied);
        }
        self.sim.wear.forget(pos);
        let mut events = match rest {
            Some(amount) if amount > 0 => self.to_all(&WorldEvent::BlockDamaged {
                pos,
                amount,
                power: tool.power,
                hitter,
            }),
            _ => Vec::new(),
        };
        events.extend(applied.events);
        Ok(EditApplied { events, ..applied })
    }

    // cornerstones

    /// Checks that `session`'s player may place its cornerstone on `plot`.
    pub(crate) fn cornerstone_site(
        &self,
        session: SessionId,
        plot: EntityId,
    ) -> Result<PlotPermit, WorldError> {
        let (entity, owner) = self.hitter(session)?;
        Ok(guard::authorize_plot(&self.rules(), owner, entity, plot)?)
    }

    /// Places a cornerstone claimed at `now` with its saved content and tells everyone present,
    /// then shows its fixtures as placed objects where their cells are free; its build rises from
    /// the tick on ([`Instance::raise_cornerstones`]).
    pub(crate) fn place_cornerstone(
        &mut self,
        site: PlotPermit,
        content: Content,
        moved_from: Option<EntityId>,
        now: Instant,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let rules = self.rules();
        let permit = guard::authorize_plot(&rules, site.owner(), site.entity(), site.plot())?;
        let plot = permit.plot();
        let bounds = self.config.bounds;
        let origin = permit.lot().origin;
        let world = self.world_cells(origin);
        let world_at = |pos| index_in_column(origin, pos).and_then(|index| world[index as usize]);
        let protected = |pos: BlockPos| rules.areas.iter().any(|area| pos.is_in(&area.bounds));
        let shows = |pos: BlockPos| {
            pos.is_in(&bounds) && !protected(pos) && !world_at(pos).is_some_and(is_protected_cell)
        };
        let blocks = &self.content.blocks;
        let differs = |pos, shown: Shown| cornerstone::differs(world_at(pos), shown.cell(blocks));
        let ground = self.generator.ground();
        let revision = content.revision;
        let ids = &self.sim.ids;
        let cornerstone = PlacedCornerstone::new(permit, content, ground, ids, now, shows, differs);
        let owner = cornerstone.owner();
        let fixtures: Vec<ObjectView> = cornerstone
            .fixture_views()
            .filter(|object| shows(object.cell) && !self.object_cells.contains_key(&object.cell))
            .collect();
        let upkeep: Vec<ObjectView> = cornerstone.upkeep_views(blocks).collect();
        self.plots.stand(plot, cornerstone);
        let mut events = self.to_all(&WorldEvent::CornerstonePlaced {
            plot,
            owner,
            moved_from,
        });
        for object in fixtures {
            events.extend(self.add_object(object).1);
        }
        for upkeep in &upkeep {
            events.extend(self.upkeep_shown(upkeep));
        }
        info!(world = %self.world.id, account = %owner, %plot, ?revision, "cornerstone placed");
        Ok(events)
    }

    /// The claims' replies due by `now` on tuning.yaml's `cornerstones` ([`crate::cornerstone`]),
    /// plot by plot. The layer steps come first, each applied as it goes out and shown to every
    /// player present. Then the plot turns to ready and its chunks are relit, to the players who
    /// hold its column.
    fn raise_cornerstones(&mut self, now: Instant) -> Vec<Outgoing> {
        let timing = self.content.data.tuning().cornerstones;
        let ids: Vec<EntityId> = self.plots.standing().map(|plot| plot.id).collect();
        let mut events = Vec::new();
        for id in ids {
            while let Some(plot) = self.plots.get(id)
                && let Some(cornerstone) = &plot.cornerstone
                && let Some(due) = cornerstone.due(&timing, now)
            {
                let [x, z] = plot.spec.origin;
                let cell = BlockPos::new(x, plot.spec.floor, z);
                let mut changes: Vec<BlockChange> = match due {
                    Due::Step(step) => cornerstone
                        .step_cells(step)
                        .map(|(pos, block)| BlockChange { pos, block })
                        .collect(),
                    _ => Vec::new(),
                };
                changes.sort_unstable_by_key(|change| change.pos);
                // Applied before it is sent, so that the liquid flow wakes on what shows.
                if let Some(cornerstone) = self
                    .plots
                    .get_mut(id)
                    .and_then(|plot| plot.cornerstone.as_mut())
                {
                    cornerstone.advance(due);
                }
                events.extend(match due {
                    Due::Step(_) => self.tell_changes(changes, None),
                    Due::Ready(_) => {
                        info!(world = %self.world.id, plot = %id, "cornerstone ready");
                        let mut ready =
                            self.to_holders(cell, &WorldEvent::CornerstoneReady { plot: id });
                        // It is placed: its liquids flow inside its lot (crate::flow).
                        ready.extend(self.wake_lot(id));
                        ready
                    }
                    Due::Lit(chunk) => {
                        self.to_holders(cell, &WorldEvent::CornerstoneLit { plot: id, chunk })
                    }
                });
            }
        }
        events
    }

    /// `event` for every player present that holds the map column of `cell`.
    pub(crate) fn to_holders(&self, cell: BlockPos, event: &WorldEvent) -> Vec<Outgoing> {
        let holders = self.sessions().filter(|&to| self.has_column(to, cell));
        Outgoing::each(holders, event).collect()
    }

    /// Removes `owner`'s cornerstone, freeing its plot, takes its fixtures and its lot's flowed
    /// cells away, and shows the world beneath to everyone present. `part_of_move` is set when a
    /// claim moves it.
    pub(crate) fn take_cornerstone(
        &mut self,
        owner: AccountId,
        part_of_move: bool,
    ) -> Option<(PlacedCornerstone, Vec<Outgoing>)> {
        let origin = self.plots.of_mut(owner)?.spec.origin;
        // Its lot's flowed cells go with it, shown or not (crate::flow).
        let (_, flowed) = self.unlay_column(origin);
        let (plot, cornerstone) = self.plots.take(owner)?;
        let world = self.world_cells(origin);
        let blocks = &self.content.blocks;
        let mut changes: Vec<(BlockChange, Block)> = cornerstone
            .shown_cells()
            .filter(|&(pos, shown)| {
                let index = index_in_column(origin, pos);
                let now = index.and_then(|index| world[index as usize]);
                cornerstone::differs(now, shown.cell(blocks))
            })
            .map(|(pos, shown)| {
                let block = self.block_at(pos);
                (BlockChange { pos, block }, shown.block())
            })
            .collect();
        let told: HashSet<BlockPos> = changes.iter().map(|(change, _)| change.pos).collect();
        let flowed = flowed.into_iter().filter(|pos| !told.contains(pos));
        changes.extend(flowed.map(|pos| {
            let block = self.block_at(pos);
            (BlockChange { pos, block }, Block::Air)
        }));
        changes.sort_unstable_by_key(|(change, _)| change.pos);
        let (changes, were): (Vec<BlockChange>, Vec<Block>) = changes.into_iter().unzip();
        let mut events = self.to_all(&WorldEvent::CornerstoneRemoved {
            plot,
            owner,
            part_of_move,
        });
        // Before the cells revert: a fixture leaves air on its cell.
        for object in cornerstone.fixture_views() {
            if let Some((_, gone)) = self.take_object(object.id) {
                events.extend(gone);
            }
        }
        for upkeep in cornerstone.upkeep_views(&self.content.blocks) {
            events.extend(self.upkeep_gone(&upkeep));
        }
        events.extend(self.tell_replaced(changes, &were, None));
        info!(world = %self.world.id, account = %owner, "cornerstone removed");
        Some((cornerstone, events))
    }

    pub(crate) fn cornerstone_mut(&mut self, owner: AccountId) -> Option<&mut PlacedCornerstone> {
        self.plots.of_mut(owner)?.cornerstone.as_deref_mut()
    }

    /// Returns the plot `owner`'s cornerstone is placed on, and the slot it saves into.
    pub(crate) fn cornerstone_plot(&self, owner: AccountId) -> Option<(EntityId, u8)> {
        let mut plots = self.plots.standing();
        plots.find_map(|plot| {
            let cornerstone = plot.cornerstone.as_ref()?;
            (cornerstone.owner() == owner).then(|| (plot.id, cornerstone.slot()))
        })
    }

    /// Makes `owner`'s cornerstone here damageable or not and tells every player present. Does
    /// nothing when no cornerstone is placed here or it already is in that state.
    pub(crate) fn set_cornerstone_damage(
        &mut self,
        owner: AccountId,
        damageable: bool,
    ) -> Vec<Outgoing> {
        let Some(plot) = self.plots.of_mut(owner) else {
            return Vec::new();
        };
        let changed = plot
            .cornerstone
            .as_mut()
            .is_some_and(|cornerstone| cornerstone.set_damageable(damageable));
        if !changed {
            return Vec::new();
        }
        let event = WorldEvent::CornerstoneDamage {
            plot: plot.id,
            owner,
            damageable,
        };
        self.to_all(&event)
    }

    pub(crate) fn cornerstones_mut(&mut self) -> impl Iterator<Item = &mut PlacedCornerstone> {
        self.plots.placed_mut()
    }
}
